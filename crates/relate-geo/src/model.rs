//! The `Feature` type and the geometry-as-properties encoder (plan §3.1):
//! one geometry in, the `loc`/`geom`/`geomType`/`bbox`/measures property
//! set out. Every package writes this shape; every package reads it.

use geo::{
    Centroid, Contains, Coord, Euclidean, Geometry, InteriorPoint, InterpolatableLine, LineString,
    Point,
};
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};

use crate::error::{Error, Result};
use crate::measure;
use crate::wkt_io;

/// One source feature: a stable key, a WGS 84 geometry, and the source
/// properties the caller chose to keep.
#[derive(Debug, Clone)]
pub struct Feature {
    pub key: String,
    pub geometry: Geometry<f64>,
    pub props: Map<String, Value>,
}

impl Feature {
    pub fn new(key: impl Into<String>, geometry: Geometry<f64>) -> Self {
        Self {
            key: key.into(),
            geometry,
            props: Map::new(),
        }
    }

    /// Derive a stable key when the source has none: SHA-256 of the
    /// canonical (stored-precision) WKT (plan §3.3).
    pub fn content_key(geometry: &Geometry<f64>) -> String {
        let mut h = Sha256::new();
        h.update(wkt_io::to_wkt(geometry).as_bytes());
        let digest = h.finalize();
        let mut s = String::with_capacity(64);
        for b in digest {
            s.push_str(&format!("{b:02x}"));
        }
        s
    }
}

/// The representative point of a geometry: the point itself; a line's
/// midpoint by length; a polygon's centroid, falling back to an interior
/// point when the centroid falls outside (plan §3.1).
pub fn representative_point(geom: &Geometry<f64>) -> Result<Point<f64>> {
    match geom {
        Geometry::Point(p) => Ok(*p),
        Geometry::LineString(ls) => {
            line_midpoint(ls).ok_or_else(|| Error::EmptyGeometry("linestring".into()))
        }
        Geometry::Line(l) => Ok(Point((l.start + l.end) / 2.0)),
        Geometry::Polygon(p) => Ok(polygon_point(p)),
        Geometry::MultiPoint(mp) => {
            mp.0.first()
                .copied()
                .ok_or_else(|| Error::EmptyGeometry("multipoint".into()))
        }
        Geometry::MultiLineString(mls) => mls
            .0
            .iter()
            .max_by(|a, b| {
                crate::measure::geodesic_length_m(a)
                    .total_cmp(&crate::measure::geodesic_length_m(b))
            })
            .and_then(line_midpoint)
            .ok_or_else(|| Error::EmptyGeometry("multilinestring".into())),
        Geometry::MultiPolygon(mp) => mp
            .0
            .iter()
            .max_by(|a, b| {
                crate::measure::geodesic_area_m2(a).total_cmp(&crate::measure::geodesic_area_m2(b))
            })
            .map(polygon_point)
            .ok_or_else(|| Error::EmptyGeometry("multipolygon".into())),
        Geometry::GeometryCollection(gc) => {
            gc.0.iter()
                .find_map(|g| representative_point(g).ok())
                .ok_or_else(|| Error::EmptyGeometry("collection".into()))
        }
        Geometry::Rect(r) => Ok(polygon_point(&r.to_polygon())),
        Geometry::Triangle(t) => Ok(polygon_point(&t.to_polygon())),
    }
}

fn line_midpoint(ls: &LineString<f64>) -> Option<Point<f64>> {
    ls.point_at_ratio_from_start(&Euclidean, 0.5)
}

fn polygon_point(p: &geo::Polygon<f64>) -> Point<f64> {
    match p.centroid() {
        Some(c) if p.contains(&c) => c,
        _ => p
            .interior_point()
            .or_else(|| p.centroid())
            .unwrap_or_else(|| Point(p.exterior().0.first().copied().unwrap_or(Coord::zero()))),
    }
}

/// The §3.1 property set for one geometry, as a `write_cypher` row.
pub struct StoredGeometry {
    pub lon: f64,
    pub lat: f64,
    pub geom: String,
    pub geom_type: &'static str,
    pub bbox: [f64; 4],
    pub length_m: Option<f64>,
    pub area_m2: Option<f64>,
    pub perimeter_m: Option<f64>,
}

impl StoredGeometry {
    /// Encode `geom` (already WGS 84) at the stored precision.
    pub fn encode(geom: &Geometry<f64>) -> Result<Self> {
        use geo::BoundingRect;
        let rep = representative_point(geom)?;
        let rect = geom
            .bounding_rect()
            .ok_or_else(|| Error::EmptyGeometry(wkt_io::geom_type_name(geom).into()))?;
        let m = measure::measures(geom);
        Ok(Self {
            lon: wkt_io::round(rep.x()),
            lat: wkt_io::round(rep.y()),
            geom: wkt_io::to_wkt(geom),
            geom_type: wkt_io::geom_type_name(geom),
            bbox: [
                wkt_io::round(rect.min().x),
                wkt_io::round(rect.min().y),
                wkt_io::round(rect.max().x),
                wkt_io::round(rect.max().y),
            ],
            length_m: m.length_m,
            area_m2: m.area_m2,
            perimeter_m: m.perimeter_m,
        })
    }

    /// The row object the import statement consumes: the geometry fields,
    /// the caller's extra properties under `props`, and the optional H3
    /// cells precomputed by the caller under `h3`.
    pub fn row(
        &self,
        key: &str,
        source_srid: Option<i64>,
        props: Map<String, Value>,
        h3: Map<String, Value>,
    ) -> Value {
        let mut row = Map::new();
        row.insert("key".into(), Value::String(key.to_string()));
        row.insert("lon".into(), json!(self.lon));
        row.insert("lat".into(), json!(self.lat));
        row.insert("geom".into(), Value::String(self.geom.clone()));
        row.insert("geomType".into(), Value::String(self.geom_type.into()));
        row.insert(
            "bbox".into(),
            Value::Array(self.bbox.iter().map(|v| json!(v)).collect()),
        );
        match source_srid {
            Some(s) => row.insert("sourceSrid".into(), json!(s)),
            None => None,
        };
        if let Some(v) = self.length_m {
            row.insert("lengthM".into(), json!(v));
        }
        if let Some(v) = self.area_m2 {
            row.insert("areaM2".into(), json!(v));
        }
        if let Some(v) = self.perimeter_m {
            row.insert("perimeterM".into(), json!(v));
        }
        row.insert("props".into(), Value::Object(props));
        if !h3.is_empty() {
            row.insert("h3".into(), Value::Object(h3));
        }
        Value::Object(row)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wkt_io::parse;

    #[test]
    fn point_rep_is_itself() {
        let s = StoredGeometry::encode(&parse("POINT(-122.676 45.523)").unwrap()).unwrap();
        assert_eq!((s.lon, s.lat), (-122.676, 45.523));
        assert_eq!(s.geom_type, "Point");
        assert_eq!(s.bbox, [-122.676, 45.523, -122.676, 45.523]);
        assert!(s.length_m.is_none() && s.area_m2.is_none());
    }

    #[test]
    fn line_rep_is_the_midpoint() {
        let s = StoredGeometry::encode(&parse("LINESTRING(0 0,2 0)").unwrap()).unwrap();
        assert_eq!((s.lon, s.lat), (1.0, 0.0));
        assert!(s.length_m.unwrap() > 200_000.0);
    }

    #[test]
    fn crescent_polygon_lands_inside() {
        // A crescent whose centroid falls outside the polygon.
        let g = parse("POLYGON((0 0,4 0,4 4,0 4,0 0),(1 1,3 1,3 3,1 3,1 1))").unwrap();
        let rep = representative_point(&g).unwrap();
        let inside = matches!(&g, Geometry::Polygon(p) if p.contains(&rep));
        assert!(inside, "representative {rep:?} must be inside");
    }

    #[test]
    fn the_row_carries_the_convention() {
        let s = StoredGeometry::encode(&parse("POINT(1 2)").unwrap()).unwrap();
        let row = s.row("k1", Some(3857), Map::new(), Map::new());
        assert_eq!(row["key"], "k1");
        assert_eq!(row["geom"], "POINT(1 2)");
        assert_eq!(row["bbox"], json!([1.0, 2.0, 1.0, 2.0]));
        assert_eq!(row["sourceSrid"], 3857);
    }

    #[test]
    fn content_keys_are_stable() {
        let g = parse("POINT(1 2)").unwrap();
        assert_eq!(Feature::content_key(&g), Feature::content_key(&g));
        let h = parse("POINT(1 3)").unwrap();
        assert_ne!(Feature::content_key(&g), Feature::content_key(&h));
    }
}
