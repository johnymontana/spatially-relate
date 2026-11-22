//! The street-network arc builder: the one place a `SEGMENT`
//! relationship row is assembled, so every importer writes the network
//! contract of `docs/conventions.md` identically.
//!
//! The contract: one `SEGMENT` relationship per direction of travel that
//! any mode may use. `(a)-[:SEGMENT]->(b)` means "you can travel from a
//! to b", with `foot`, `bike` and `car` saying who can. A two-way street
//! is two relationships; a one-way street still has a reverse
//! relationship if people may walk against the traffic.

use geo::{BoundingRect, LineString};
use serde_json::{json, Map, Value};

use crate::measure;
use crate::profile::{normalize_class, Access};
use crate::wkt_io;

/// One piece of a way or segment between two junctions, with who may use
/// it in each direction.
#[derive(Debug, Clone)]
pub struct Piece<'a> {
    /// The source feature's key (an OSM way key, an Overture GERS id).
    pub source_key: &'a str,
    /// This piece's ordinal within the source feature.
    pub piece: usize,
    /// The junction keys at the line's start and end.
    pub from: &'a str,
    pub to: &'a str,
    /// The geometry, start to end, in WGS 84.
    pub line: &'a LineString<f64>,
    /// The road class (normalised here).
    pub class: &'a str,
    /// `road`, `rail` or `water`.
    pub subtype: &'a str,
    /// Access in the digitised direction (`from` → `to`).
    pub forward: Access,
    /// Access against it (`to` → `from`).
    pub backward: Access,
    /// The source marked the feature one-way for vehicles.
    pub oneway: bool,
    pub maxspeed_kph: Option<f64>,
    pub name: Option<&'a str>,
    /// Source-specific extra properties, copied to both arcs.
    pub extra: Map<String, Value>,
}

/// The arc rows for one piece: none, one or two, each
/// `{key, from, to, props}` for `statements::network::merge_segment`.
/// The reverse arc's geometry is reversed, so `geom` always runs in the
/// direction of travel.
pub fn arc_rows(p: &Piece<'_>) -> Vec<Value> {
    let mut out = Vec::with_capacity(2);
    if p.line.0.len() < 2 || p.from == p.to && p.line.0.len() < 3 {
        return out;
    }
    let length_m = measure::geodesic_length_m(p.line);
    let class = normalize_class(p.class);
    let mut push = |dir: &str, from: &str, to: &str, access: Access, line: &LineString<f64>| {
        if !access.any() {
            return;
        }
        let mut props = p.extra.clone();
        props.insert("sourceKey".into(), json!(p.source_key));
        props.insert("lengthM".into(), json!(length_m));
        props.insert("class".into(), json!(class));
        props.insert("subtype".into(), json!(p.subtype));
        props.insert("foot".into(), json!(access.foot));
        props.insert("bike".into(), json!(access.bike));
        props.insert("car".into(), json!(access.car));
        props.insert("oneway".into(), json!(p.oneway));
        if let Some(v) = p.maxspeed_kph {
            props.insert("maxspeedKph".into(), json!(v));
        }
        if let Some(n) = p.name {
            props.insert("name".into(), json!(n));
        }
        props.insert(
            "geom".into(),
            json!(wkt_io::to_wkt(&geo::Geometry::LineString(line.clone()))),
        );
        if let Some(r) = line.bounding_rect() {
            props.insert(
                "bbox".into(),
                json!([
                    wkt_io::round(r.min().x),
                    wkt_io::round(r.min().y),
                    wkt_io::round(r.max().x),
                    wkt_io::round(r.max().y)
                ]),
            );
        }
        out.push(json!({
            "key": format!("{}/{}/{dir}", p.source_key, p.piece),
            "from": from,
            "to": to,
            "props": props,
        }));
    };
    push("f", p.from, p.to, p.forward, p.line);
    let mut reversed = p.line.clone();
    reversed.0.reverse();
    push("r", p.to, p.from, p.backward, &reversed);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use geo::Coord;

    fn line() -> LineString<f64> {
        LineString(vec![
            Coord {
                x: -122.68,
                y: 45.52,
            },
            Coord {
                x: -122.679,
                y: 45.52,
            },
        ])
    }

    fn piece<'a>(line: &'a LineString<f64>, forward: Access, backward: Access) -> Piece<'a> {
        Piece {
            source_key: "w1",
            piece: 0,
            from: "a",
            to: "b",
            line,
            class: "residential",
            subtype: "road",
            forward,
            backward,
            oneway: false,
            maxspeed_kph: Some(40.0),
            name: Some("SW Main St"),
            extra: Map::new(),
        }
    }

    #[test]
    fn a_two_way_street_is_two_arcs() {
        let l = line();
        let rows = arc_rows(&piece(&l, Access::ALL, Access::ALL));
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0]["key"], "w1/0/f");
        assert_eq!(
            (&rows[0]["from"], &rows[0]["to"]),
            (&json!("a"), &json!("b"))
        );
        assert_eq!(rows[1]["key"], "w1/0/r");
        assert_eq!(
            (&rows[1]["from"], &rows[1]["to"]),
            (&json!("b"), &json!("a"))
        );
        // The reverse arc's geometry runs b -> a.
        assert_eq!(
            rows[0]["props"]["geom"],
            "LINESTRING(-122.68 45.52,-122.679 45.52)"
        );
        assert_eq!(
            rows[1]["props"]["geom"],
            "LINESTRING(-122.679 45.52,-122.68 45.52)"
        );
        assert_eq!(rows[0]["props"]["lengthM"], rows[1]["props"]["lengthM"]);
        assert_eq!(rows[0]["props"]["maxspeedKph"], 40.0);
        assert_eq!(rows[0]["props"]["name"], "SW Main St");
    }

    #[test]
    fn a_one_way_street_keeps_a_walkable_reverse() {
        let l = line();
        let against = Access {
            foot: true,
            bike: false,
            car: false,
        };
        let mut p = piece(&l, Access::ALL, against);
        p.oneway = true;
        let rows = arc_rows(&p);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0]["props"]["car"], true);
        assert_eq!(rows[1]["props"]["car"], false);
        assert_eq!(rows[1]["props"]["foot"], true);
        assert_eq!(rows[1]["props"]["oneway"], true);
    }

    #[test]
    fn a_direction_nobody_may_use_is_not_written() {
        let l = line();
        let rows = arc_rows(&piece(&l, Access::ALL, Access::NONE));
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0]["key"], "w1/0/f");
        assert!(arc_rows(&piece(&l, Access::NONE, Access::NONE)).is_empty());
    }

    #[test]
    fn classes_are_normalised() {
        let l = line();
        let mut p = piece(&l, Access::ALL, Access::NONE);
        p.class = "primary_link";
        assert_eq!(arc_rows(&p)[0]["props"]["class"], "primary");
    }
}
