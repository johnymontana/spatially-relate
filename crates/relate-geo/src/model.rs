//! The `Feature` type and the geometry-as-properties encoder (plan §3.1):
//! one geometry in, the `loc`/`geom`/`geomType`/`bbox`/measures property
//! set out. Every package writes this shape; every package reads it.

use geo::orient::{Direction, Orient};
use geo::{
    Centroid, Contains, Coord, Euclidean, Geometry, InteriorPoint, InterpolatableLine, LineString,
    Point, Polygon,
};
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};

use crate::error::{Error, Result};
use crate::longitude::{cover, lay_out, lay_out_line, Cover};
use crate::space::Space;
use crate::wkt_io;

/// Property names the convention owns (`docs/conventions.md`). A source
/// column with one of these names would overwrite the convention's own
/// value — a column called `key` would replace the merge key and make
/// every re-run create duplicates — so imports rename it `src_<name>`.
pub const RESERVED_PROPS: &[&str] = &[
    "key",
    "loc",
    "geom",
    "geomType",
    "bbox",
    "srid",
    "sourceSrid",
    "lengthM",
    "areaM2",
    "perimeterM",
];

/// Whether `name` is a convention property (including `h3r<res>`).
pub fn is_reserved_prop(name: &str) -> bool {
    RESERVED_PROPS.contains(&name)
        || name
            .strip_prefix("h3r")
            .is_some_and(|r| !r.is_empty() && r.bytes().all(|b| b.is_ascii_digit()))
}

/// Rename reserved property names to `src_<name>` in place, returning
/// the original names that were renamed (for a warning).
pub fn sanitize_props(props: &mut Map<String, Value>) -> Vec<String> {
    let clashing: Vec<String> = props
        .keys()
        .filter(|k| is_reserved_prop(k))
        .cloned()
        .collect();
    for name in &clashing {
        if let Some(v) = props.remove(name) {
            props.insert(format!("src_{name}"), v);
        }
    }
    clashing
}

/// Whether a value can be stored as a property as it is: a scalar, or a
/// list of scalars of one kind (the store takes neither maps, nested
/// lists, mixed lists nor nulls inside lists).
pub fn storable(v: &Value) -> bool {
    match v {
        Value::String(_) | Value::Bool(_) | Value::Number(_) => true,
        Value::Array(items) => {
            let kind = |x: &Value| match x {
                Value::String(_) => 1,
                Value::Bool(_) => 2,
                Value::Number(_) => 3,
                _ => 0,
            };
            let first = items.first().map(kind).unwrap_or(1);
            first != 0 && items.iter().all(|x| kind(x) == first)
        }
        Value::Null | Value::Object(_) => false,
    }
}

/// JSON used as text in a property or feature key. Relate 1.7 enables
/// serde_json's `preserve_order` feature in native builds. Keep the same
/// sorted object keys as earlier imports and wasm, including inside lists.
pub fn sorted_json(mut value: Value) -> String {
    value.sort_all_objects();
    value.to_string()
}

/// Apply `--props` and make every value storable. A nested value becomes
/// a JSON string (and is noted in `json_props`), or with `flatten` an
/// object's fields are lifted one level to `parent_child` (deeper values
/// become JSON strings in turn). `--props` may name a source property or,
/// with `flatten`, a lifted `parent_child` one.
pub fn stored_props(
    props: Map<String, Value>,
    keep: &[String],
    flatten: bool,
    json_props: &mut std::collections::BTreeSet<String>,
) -> Map<String, Value> {
    let wanted = |name: &str| keep.is_empty() || keep.iter().any(|k| k == name);
    let mut out = Map::new();
    let mut put = |name: String, v: Value, json_props: &mut std::collections::BTreeSet<String>| {
        if v.is_null() || out.contains_key(&name) {
            return;
        }
        if storable(&v) {
            out.insert(name, v);
        } else {
            json_props.insert(name.clone());
            out.insert(name, Value::String(sorted_json(v)));
        }
    };
    let mut lifted: Vec<(String, Value)> = Vec::new();
    for (name, v) in props {
        match v {
            Value::Object(fields) if flatten => {
                let whole = wanted(&name);
                for (child, cv) in fields {
                    let lifted_name = format!("{name}_{child}");
                    if whole || wanted(&lifted_name) {
                        lifted.push((lifted_name, cv));
                    }
                }
            }
            v if wanted(&name) => put(name, v, json_props),
            _ => {}
        }
    }
    // A real property wins over a lifted one of the same name.
    for (name, v) in lifted {
        put(name, v, json_props);
    }
    out.sort_keys();
    out
}

/// One source feature: a stable key, a WGS 84 geometry, and the source
/// properties. Readers set `key` to the format's own feature id when it
/// has one and leave it empty otherwise; [`Feature::resolve_key`] then
/// applies the one key policy every importer shares.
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

    /// Settle the feature's key, in order: the `key_column` property when
    /// one is named (an error if this feature lacks it); else the
    /// format's own id; else a content hash of the geometry and the
    /// properties. Call this before any property filter drops the key
    /// column.
    pub fn resolve_key(&mut self, key_column: Option<&str>) -> Result<()> {
        if let Some(col) = key_column {
            let v = self.props.get(col).ok_or_else(|| {
                Error::msg(format!(
                    "a feature has no '{col}' property to use as its key"
                ))
            })?;
            self.key = match v {
                Value::String(s) => s.clone(),
                Value::Null => {
                    return Err(Error::msg(format!(
                        "a feature's '{col}' property is null; it cannot be the key"
                    )))
                }
                other => sorted_json(other.clone()),
            };
            if self.key.is_empty() {
                return Err(Error::msg(format!(
                    "a feature's '{col}' property is empty; it cannot be the key"
                )));
            }
        } else if self.key.is_empty() {
            self.key = Self::content_key_with(&self.geometry, &self.props);
        }
        Ok(())
    }

    /// A stable key from geometry alone: SHA-256 of the canonical WKT
    /// (stored precision, rings oriented and rotated to start at their
    /// smallest vertex, so winding and ring start do not change the key).
    pub fn content_key(geometry: &Geometry<f64>) -> String {
        Self::content_key_with(geometry, &Map::new())
    }

    /// A stable key from geometry and properties, so two distinct
    /// features with identical geometry (stacked points, say) do not
    /// collapse onto one node.
    pub fn content_key_with(geometry: &Geometry<f64>, props: &Map<String, Value>) -> String {
        let mut h = Sha256::new();
        h.update(wkt_io::to_wkt(&canonical(geometry)).as_bytes());
        if !props.is_empty() {
            h.update(b"\n");
            h.update(sorted_json(Value::Object(props.clone())).as_bytes());
        }
        let digest = h.finalize();
        let mut s = String::with_capacity(64);
        for b in digest {
            s.push_str(&format!("{b:02x}"));
        }
        s
    }
}

/// Validate and normalise a WGS 84 geometry for storage: every coordinate
/// finite and in range, polygon rings oriented per RFC 7946 (exterior
/// counter-clockwise, holes clockwise), rectangles and triangles as
/// polygons. Stored `geom` and the measures are computed from this form,
/// so a file's winding convention never changes what is stored.
pub fn normalize(geom: &Geometry<f64>) -> Result<Geometry<f64>> {
    normalize_in(geom, Space::Geographic)
}

/// [`normalize`] in a space: a local frame has no longitude and latitude
/// range to be outside of, so only finiteness is checked there.
pub fn normalize_in(geom: &Geometry<f64>, space: Space) -> Result<Geometry<f64>> {
    use geo::CoordsIter;
    for c in geom.coords_iter() {
        if !c.x.is_finite() || !c.y.is_finite() {
            return Err(Error::msg("geometry has a non-finite coordinate"));
        }
        if space == Space::Geographic && (c.y.abs() > 90.0 + 1e-9 || c.x.abs() > 180.0 + 1e-9) {
            return Err(Error::msg(format!(
                "coordinate ({}, {}) is outside lon ±180 / lat ±90 — is the source in another \
                 CRS? pass --srid",
                c.x, c.y
            )));
        }
    }
    Ok(oriented(geom))
}

fn oriented(geom: &Geometry<f64>) -> Geometry<f64> {
    match geom {
        Geometry::Polygon(p) => Geometry::Polygon(p.orient(Direction::Default)),
        Geometry::MultiPolygon(mp) => Geometry::MultiPolygon(mp.orient(Direction::Default)),
        Geometry::Rect(r) => Geometry::Polygon(r.to_polygon().orient(Direction::Default)),
        Geometry::Triangle(t) => Geometry::Polygon(t.to_polygon().orient(Direction::Default)),
        Geometry::GeometryCollection(gc) => Geometry::GeometryCollection(geo::GeometryCollection(
            gc.0.iter().map(oriented).collect(),
        )),
        other => other.clone(),
    }
}

/// The canonical form content keys hash: oriented, with every ring
/// rotated to start at its lexicographically smallest vertex.
fn canonical(geom: &Geometry<f64>) -> Geometry<f64> {
    fn rotate(ring: &LineString<f64>) -> LineString<f64> {
        let n = ring.0.len();
        if n < 4 || ring.0.first() != ring.0.last() {
            return ring.clone();
        }
        let open = &ring.0[..n - 1];
        let start = open
            .iter()
            .enumerate()
            .min_by(|a, b| a.1.x.total_cmp(&b.1.x).then(a.1.y.total_cmp(&b.1.y)))
            .map(|(i, _)| i)
            .unwrap_or(0);
        let mut out: Vec<Coord<f64>> = open[start..]
            .iter()
            .chain(&open[..start])
            .copied()
            .collect();
        out.push(out[0]);
        LineString(out)
    }
    fn poly(p: &Polygon<f64>) -> Polygon<f64> {
        Polygon::new(
            rotate(p.exterior()),
            p.interiors().iter().map(rotate).collect(),
        )
    }
    match oriented(geom) {
        Geometry::Polygon(p) => Geometry::Polygon(poly(&p)),
        Geometry::MultiPolygon(mp) => {
            Geometry::MultiPolygon(geo::MultiPolygon(mp.0.iter().map(poly).collect()))
        }
        other => other,
    }
}

/// The representative point of a geometry: the point itself; a line's
/// midpoint by length; a polygon's centroid, falling back to an interior
/// point when the centroid falls outside (plan §3.1).
pub fn representative_point(geom: &Geometry<f64>) -> Result<Point<f64>> {
    point_of(geom, false)
}

/// The same point for a feature that covers every longitude. Its parts
/// have no common cut, so the one that gives the point is laid out alone.
fn representative_point_around(geom: &Geometry<f64>) -> Result<Point<f64>> {
    let p = point_of(geom, true)?;
    let turns = ((p.x() - 180.) / 360.).ceil().max(0.);
    Ok(Point::new(p.x() - 360. * turns, p.y()))
}

fn point_of(geom: &Geometry<f64>, around: bool) -> Result<Point<f64>> {
    let line_midpoint = |l: &LineString<f64>| {
        if around {
            line_midpoint(&lay_out_line(l))
        } else {
            line_midpoint(l)
        }
    };
    let polygon_point = |p: &geo::Polygon<f64>| {
        if around {
            polygon_point(&lay_out(p))
        } else {
            polygon_point(p)
        }
    };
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
        // The largest part represents the whole. Each part is measured
        // once: comparing with `max_by` re-measured the running maximum
        // at every step, which is quadratic work on a country with
        // thousands of islands.
        Geometry::MultiLineString(mls) => mls
            .0
            .iter()
            .map(|l| (crate::measure::geodesic_length_m(l), l))
            .max_by(|a, b| a.0.total_cmp(&b.0))
            .and_then(|(_, l)| line_midpoint(l))
            .ok_or_else(|| Error::EmptyGeometry("multilinestring".into())),
        Geometry::MultiPolygon(mp) => {
            mp.0.iter()
                .map(|p| (crate::measure::geodesic_area_m2(p), p))
                .max_by(|a, b| a.0.total_cmp(&b.0))
                .map(|(_, p)| polygon_point(p))
                .ok_or_else(|| Error::EmptyGeometry("multipolygon".into()))
        }
        Geometry::GeometryCollection(gc) => {
            gc.0.iter()
                .find_map(|g| point_of(g, around).ok())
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
    /// Encode `geom` (already WGS 84) at the stored precision, after
    /// [`normalize`]: out-of-range coordinates refuse, rings are oriented.
    pub fn encode(geom: &Geometry<f64>) -> Result<Self> {
        Self::encode_in(geom, Space::Geographic)
    }

    /// Encode `geom` in a space. In a local frame the coordinates are
    /// metres: there is no range to check and no antimeridian, the
    /// measures are planar, and the stored precision is a millimetre.
    /// `lon`/`lat` then hold the representative point's x and y.
    pub fn encode_in(geom: &Geometry<f64>, space: Space) -> Result<Self> {
        use geo::BoundingRect;
        let geom = &normalize_in(geom, space)?;
        let rect = geom
            .bounding_rect()
            .ok_or_else(|| Error::EmptyGeometry(wkt_io::geom_type_name(geom).into()))?;
        let cover = match space {
            Space::Geographic => cover(geom, rect),
            Space::Planar => Cover::Written,
        };
        let (rep, rect, east_wrap) = match cover {
            Cover::Shifted(shifted, r) => {
                let p = representative_point(&shifted)?;
                let lon = if p.x() > 180.0 { p.x() - 360.0 } else { p.x() };
                (Point::new(lon, p.y()), r, 360.)
            }
            Cover::Every(r) => (representative_point_around(geom)?, r, 0.),
            Cover::Written => (representative_point(geom)?, rect, 0.),
        };
        let m = space.measures(geom);
        Ok(Self {
            lon: space.round(rep.x()),
            lat: space.round(rep.y()),
            geom: space.to_wkt(geom),
            geom_type: wkt_io::geom_type_name(geom),
            bbox: [
                space.round(rect.min().x),
                space.round(rect.min().y),
                space.round(rect.max().x - east_wrap),
                space.round(rect.max().y),
            ],
            length_m: m.length_m,
            area_m2: m.area_m2,
            perimeter_m: m.perimeter_m,
        })
    }

    /// The row object the import statement consumes: the geometry fields,
    /// the caller's extra properties under `props` (reserved names
    /// renamed, see [`sanitize_props`]), and the optional H3 cells
    /// precomputed by the caller under `h3`. `sourceSrid` is written only
    /// when the source was not already WGS 84.
    pub fn row(
        &self,
        key: &str,
        source_srid: Option<i64>,
        mut props: Map<String, Value>,
        h3: Map<String, Value>,
    ) -> Value {
        sanitize_props(&mut props);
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
        if let Some(s) = source_srid.filter(|s| *s != crate::crs::WGS84 && *s != 0) {
            row.insert("sourceSrid".into(), json!(s));
        }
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
    fn reserved_props_are_renamed_not_dropped() {
        let s = StoredGeometry::encode(&parse("POINT(1 2)").unwrap()).unwrap();
        let mut props = Map::new();
        props.insert("key".into(), json!("hijack"));
        props.insert("geom".into(), json!("x"));
        props.insert("h3r9".into(), json!("y"));
        props.insert("h3resolution".into(), json!("kept"));
        props.insert("name".into(), json!("ok"));
        let row = s.row("k1", Some(4326), props, Map::new());
        assert_eq!(row["key"], "k1");
        assert_eq!(row["props"]["src_key"], "hijack");
        assert_eq!(row["props"]["src_geom"], "x");
        assert_eq!(row["props"]["src_h3r9"], "y");
        assert_eq!(row["props"]["h3resolution"], "kept");
        assert_eq!(row["props"]["name"], "ok");
        assert!(row["props"].get("key").is_none());
        // 4326 is not a "source" SRID worth recording.
        assert!(row.get("sourceSrid").is_none());
    }

    #[test]
    fn stored_rings_are_oriented_and_measured_alike() {
        let cw = StoredGeometry::encode(&parse("POLYGON((0 0,0 1,1 1,1 0,0 0))").unwrap()).unwrap();
        let ccw =
            StoredGeometry::encode(&parse("POLYGON((0 0,1 0,1 1,0 1,0 0))").unwrap()).unwrap();
        assert_eq!(
            cw.geom, ccw.geom,
            "one stored form whatever the source winding"
        );
        assert_eq!(cw.area_m2, ccw.area_m2);
        assert!(cw.area_m2.unwrap() < 2.0e10);
    }

    /// The review's F-54: a polygon drawn across the antimeridian.
    #[test]
    fn antimeridian_geometries_get_a_narrow_box_and_a_local_centre() {
        // Taveuni-sized: 0.2° wide across ±180.
        let g =
            parse("POLYGON((179.9 -17,-179.9 -17,-179.9 -16.8,179.9 -16.8,179.9 -17))").unwrap();
        let s = StoredGeometry::encode(&g).unwrap();
        assert!(
            s.lon.abs() > 179.8,
            "the centre is on the date line, not at 0: {}",
            s.lon
        );
        assert_eq!(
            s.bbox,
            [179.9, -17.0, -179.9, -16.8],
            "west > east marks the crossing"
        );
        let area = s.area_m2.unwrap();
        assert!(area > 4.0e8 && area < 5.5e8, "{area}");
        // Two parts either side of the line (split properly) too.
        let mp = parse("MULTIPOLYGON(((179 0,180 0,180 1,179 1,179 0)),((-180 0,-179 0,-179 1,-180 1,-180 0)))").unwrap();
        let s = StoredGeometry::encode(&mp).unwrap();
        assert_eq!(s.bbox, [179.0, 0.0, -179.0, 1.0]);
        // A genuinely wide geometry (it passes through longitude 0) is
        // left alone.
        let wide = parse("LINESTRING(-100 10,0 10,100 10)").unwrap();
        let s = StoredGeometry::encode(&wide).unwrap();
        assert_eq!(s.bbox, [-100.0, 10.0, 100.0, 10.0]);
        assert_eq!(s.lon, 0.0);
    }

    #[test]
    fn out_of_range_coordinates_refuse() {
        // Web-mercator metres read as degrees.
        let err = StoredGeometry::encode(&parse("POINT(-13656274 5703157)").unwrap())
            .err()
            .expect("must refuse");
        assert!(err.to_string().contains("--srid"), "{err}");
        assert!(normalize(&Geometry::Point(Point::new(f64::NAN, 1.0))).is_err());
    }

    #[test]
    fn content_keys_ignore_winding_and_ring_start() {
        let a = parse("POLYGON((0 0,1 0,1 1,0 1,0 0))").unwrap();
        let b = parse("POLYGON((1 1,1 0,0 0,0 1,1 1))").unwrap(); // clockwise, other start
        assert_eq!(Feature::content_key(&a), Feature::content_key(&b));
        // Properties tell stacked features apart.
        let p = parse("POINT(1 2)").unwrap();
        let mut m1 = Map::new();
        m1.insert("name".into(), json!("cafe"));
        let mut m2 = Map::new();
        m2.insert("name".into(), json!("bank"));
        assert_ne!(
            Feature::content_key_with(&p, &m1),
            Feature::content_key_with(&p, &m2)
        );
    }

    #[test]
    fn nested_object_order_does_not_change_feature_keys_or_stored_text() {
        let p = parse("POINT(1 2)").unwrap();
        let a = json!({"z": 0, "a": [{"y": 2, "x": 1}, {"b": 0}]});
        let b = json!({"a": [{"x": 1, "y": 2}, {"b": 0}], "z": 0});
        let props = a.as_object().unwrap();
        assert_eq!(
            Feature::content_key_with(&p, props),
            Feature::content_key_with(&p, b.as_object().unwrap())
        );
        let stored = stored_props(props.clone(), &[], false, &mut Default::default());
        assert_eq!(stored["a"], r#"[{"x":1,"y":2},{"b":0}]"#);
    }

    #[test]
    fn the_key_policy() {
        let g = parse("POINT(1 2)").unwrap();
        let mut f = Feature::new("", g.clone());
        f.props.insert("id".into(), json!("02134"));
        f.props.insert("n".into(), json!(7));
        let mut by_col = f.clone();
        by_col.resolve_key(Some("id")).unwrap();
        assert_eq!(by_col.key, "02134");
        let mut by_num = f.clone();
        by_num.resolve_key(Some("n")).unwrap();
        assert_eq!(by_num.key, "7");
        assert!(f.clone().resolve_key(Some("missing")).is_err());
        let mut native = Feature::new("fid-1", g.clone());
        native.resolve_key(None).unwrap();
        assert_eq!(native.key, "fid-1");
        let mut hashed = f.clone();
        hashed.resolve_key(None).unwrap();
        assert_eq!(hashed.key.len(), 64);
    }

    #[test]
    fn content_keys_are_stable() {
        let g = parse("POINT(1 2)").unwrap();
        assert_eq!(Feature::content_key(&g), Feature::content_key(&g));
        let h = parse("POINT(1 3)").unwrap();
        assert_ne!(Feature::content_key(&g), Feature::content_key(&h));
    }

    #[test]
    fn a_geometry_in_a_local_frame_is_stored_in_metres() {
        // A 20 m by 8 m room, well outside any longitude and latitude.
        let room = wkt_io::parse("POLYGON((200 100,220 100,220 108,200 108,200 100))").unwrap();
        assert!(StoredGeometry::encode(&room).is_err(), "not WGS 84");
        let s = StoredGeometry::encode_in(&room, Space::Planar).unwrap();
        assert_eq!((s.lon, s.lat), (210.0, 104.0));
        assert_eq!(s.bbox, [200.0, 100.0, 220.0, 108.0]);
        assert_eq!(s.area_m2, Some(160.0));
        assert_eq!(s.perimeter_m, Some(56.0));
        assert_eq!(s.geom, "POLYGON((200 100,220 100,220 108,200 108,200 100))");
        // Millimetres are kept; anything finer is rounded away.
        let p = wkt_io::parse("POINT(12.34567 -3.00049)").unwrap();
        let s = StoredGeometry::encode_in(&p, Space::Planar).unwrap();
        assert_eq!((s.lon, s.lat), (12.346, -3.0));
        assert_eq!(s.geom, "POINT(12.346 -3)");
        // A clockwise ring is still reoriented, and still measures its inside.
        let cw = wkt_io::parse("POLYGON((0 0,0 4,10 4,10 0,0 0))").unwrap();
        let s = StoredGeometry::encode_in(&cw, Space::Planar).unwrap();
        assert_eq!(s.area_m2, Some(40.0));
        assert!(s.geom.starts_with("POLYGON((0 0,10 0"), "{}", s.geom);
    }
}
