//! The GeoJSON writer: stored-convention rows (or any geometry + props)
//! back to a FeatureCollection — `geo-export --format geojson` and the
//! round-trip acceptance tests build on it.

use geo::Geometry;
use relate_geo::model::Feature;
use std::io::{self, Write};

/// Write features as a GeoJSON FeatureCollection (RFC 7946, lon/lat).
pub fn write_feature_collection<W: Write>(
    w: &mut W,
    features: impl Iterator<Item = Feature>,
) -> io::Result<()> {
    let fc = geojson::FeatureCollection {
        bbox: None,
        foreign_members: None,
        features: features
            .map(|f| geojson::Feature {
                bbox: None,
                geometry: Some((&f.geometry).into()),
                id: Some(geojson::feature::Id::String(f.key)),
                properties: Some(f.props.into_iter().collect()),
                foreign_members: None,
            })
            .collect(),
    };
    let gj = geojson::GeoJson::from(fc);
    serde_json::to_writer(&mut *w, &gj).map_err(io::Error::other)?;
    w.write_all(b"\n")
}

/// Convert a stored `geom` WKT string plus props into a feature (the
/// exporter's read shape).
pub fn feature_from_stored(
    key: &str,
    geom_wkt: &str,
    props: serde_json::Map<String, serde_json::Value>,
) -> io::Result<Feature> {
    let geometry: Geometry<f64> = relate_geo::wkt_io::parse(geom_wkt)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e.to_string()))?;
    Ok(Feature {
        key: key.to_string(),
        geometry,
        props,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip() {
        let g: Geometry<f64> = relate_geo::wkt_io::parse("POINT(-122.67 45.52)").unwrap();
        let mut props = serde_json::Map::new();
        props.insert("name".into(), serde_json::json!("pioneer square"));
        let f = Feature {
            key: "a".into(),
            geometry: g,
            props,
        };
        let mut buf = Vec::new();
        write_feature_collection(&mut buf, vec![f].into_iter()).unwrap();
        let text = String::from_utf8(buf).unwrap();
        assert!(text.contains("FeatureCollection"), "{text}");
        assert!(text.contains("pioneer square"));
        assert!(text.contains("-122.67"));
    }
}
