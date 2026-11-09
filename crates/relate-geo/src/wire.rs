//! Relate's wire-JSON point codec (plan §5 `wire`): `read_cypher` returns
//! points as coordinate-key objects with an `srid`/`crs` marker
//! (`relate-model/src/wire.rs`): geographic
//! `{"srid","crs","longitude","latitude"[,"height"]}`, cartesian
//! `{"srid","crs","x","y"[,"z"]}`.

use geo::Coord;
use serde_json::{json, Value};

/// Decode a wire-JSON point to lon/lat degrees. Geographic SRIDs (4326,
/// 4979) read `longitude`/`latitude`; cartesian SRIDs read `x`/`y`.
/// `None` for anything that is not a point object.
pub fn decode_point(v: &Value) -> Option<Coord<f64>> {
    let obj = v.as_object()?;
    if let (Some(lon), Some(lat)) = (
        obj.get("longitude").and_then(Value::as_f64),
        obj.get("latitude").and_then(Value::as_f64),
    ) {
        return Some(Coord { x: lon, y: lat });
    }
    if let (Some(x), Some(y)) = (
        obj.get("x").and_then(Value::as_f64),
        obj.get("y").and_then(Value::as_f64),
    ) {
        return Some(Coord { x, y });
    }
    None
}

/// Whether a wire-JSON value looks like a point at all (both possible
/// spellings), for cheap column detection.
pub fn is_point(v: &Value) -> bool {
    decode_point(v).is_some()
}

/// The parameter map for `point(row.loc)`-style statements — but the
/// convention passes `lon`/`lat` scalars and calls
/// `point({longitude: row.lon, latitude: row.lat})`; this helper encodes
/// that inner map.
pub fn point_param(lon: f64, lat: f64) -> Value {
    json!({"longitude": lon, "latitude": lat})
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_the_geographic_form() {
        let v = json!({"srid": 4326, "crs": "wgs-84", "longitude": -122.67, "latitude": 45.52});
        let c = decode_point(&v).unwrap();
        assert_eq!(
            c,
            Coord {
                x: -122.67,
                y: 45.52
            }
        );
    }

    #[test]
    fn decodes_the_cartesian_form() {
        let v = json!({"srid": 7203, "crs": "cartesian", "x": 1.0, "y": 2.0});
        assert_eq!(decode_point(&v).unwrap(), Coord { x: 1.0, y: 2.0 });
    }

    #[test]
    fn rejects_non_points() {
        assert!(decode_point(&json!("POINT(1 2)")).is_none());
        assert!(decode_point(&json!({"longitude": 1.0})).is_none());
        assert!(decode_point(&json!(null)).is_none());
    }
}
