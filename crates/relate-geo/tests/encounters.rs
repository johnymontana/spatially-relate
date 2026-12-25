use relate_geo::{
    crossing::{Crossing, Finding, Structure, Topology, Vertical},
    overlay::{coverage, Kind, Overlay},
};
use serde_json::{json, Value};

fn input() -> Overlay {
    serde_json::from_str(include_str!("../../../fixtures/terrain/overlay.json")).unwrap()
}

#[test]
fn holes_contacts_union_and_windows() {
    let rows = input().run().unwrap();
    let forest: Vec<_> = rows
        .iter()
        .filter(|r| r.target == "forest")
        .map(|r| (r.kind, r.start_m, r.end_m))
        .collect();
    assert_eq!(
        forest,
        [
            (Kind::Entry, 10., 10.),
            (Kind::Inside, 10., 30.),
            (Kind::Exit, 30., 30.),
            (Kind::Entry, 40., 40.),
            (Kind::Inside, 40., 80.),
            (Kind::Exit, 80., 80.)
        ]
    );
    assert_eq!(coverage(&rows).unwrap(), 60.);
    for (target, kind, m) in [
        ("river", Kind::Crossing, 50.),
        ("wall", Kind::Boundary, 60.),
        ("tangent", Kind::Touch, 5.),
    ] {
        let hits: Vec<_> = rows.iter().filter(|r| r.target == target).collect();
        assert_eq!(hits.len(), 1);
        assert_eq!((hits[0].kind, hits[0].start_m), (kind, m));
    }
    let mut cursor = input().cursor().unwrap();
    let mut chunked = vec![];
    loop {
        let next = cursor.advance(1).unwrap();
        chunked.extend(next.rows);
        if next.complete {
            break;
        }
    }
    assert_eq!(chunked, rows);
}

#[test]
fn direction_repeated_visits_and_antimeridian() {
    let mut query = input();
    query.routes[0].geom = "LINESTRING(100 0,0 0)".into();
    let rows = query.run().unwrap();
    assert!(rows
        .iter()
        .any(|r| r.kind == Kind::Entry && r.start_m == 20.));
    assert!(rows
        .iter()
        .any(|r| r.kind == Kind::Inside && r.start_m == 20. && r.end_m == 60.));
    let mut query = input();
    query.routes[0].geom = "LINESTRING(0 0,100 0,0 0)".into();
    let rows = query.run().unwrap();
    let visits: Vec<_> = rows
        .iter()
        .filter(|r| r.target == "river")
        .map(|r| (r.occurrence, r.start_m))
        .collect();
    assert_eq!(visits, [(0, 50.), (1, 150.)]);
    let mut query = input();
    query.routes[0].frame = "WGS84".into();
    assert!(query.run().unwrap_err().to_string().contains("mixed"));
    let mut query = input();
    query.routes[0].frame = "WGS84".into();
    query.routes[0].geom = "LINESTRING(179 0,-179 0)".into();
    assert!(query
        .run()
        .unwrap_err()
        .to_string()
        .contains("antimeridian"));
    let mut query = input();
    query.routes[0].frame = "WGS84".into();
    query.routes[0].geom = "LINESTRING(0 0,0.001 0)".into();
    query.targets.truncate(1);
    query.targets[0].frame = "WGS84".into();
    query.targets[0].geom = "LINESTRING(0.0005 -1,0.0005 1)".into();
    let rows = query.run().unwrap();
    assert!((rows[0].start_m - 55.659745).abs() < 1e-5);
}

fn example() -> Value {
    serde_json::from_str(include_str!("../../../fixtures/terrain/crossing.json")).unwrap()
}
fn evaluate(v: Value) -> relate_geo::crossing::Assessment {
    serde_json::from_value::<Crossing>(v)
        .unwrap()
        .assess()
        .unwrap()
}

#[test]
fn bridge_assertions_are_local_and_reversible() {
    let a = evaluate(example());
    assert_eq!(a.topology, Topology::Unknown);
    assert_eq!(
        a.structures,
        [Finding::Unknown, Finding::Known(Structure::Bridge)]
    );
    assert_eq!(a.vertical, Vertical::SecondAbove);
    let mut v = example();
    v["pair"] = json!(["river", "s"]);
    v["reverse"] = json!(true);
    let reversed = evaluate(v.clone());
    assert_eq!(a.vertical, reversed.vertical);
    assert_eq!(reversed.occurrence, 7);
    assert_eq!(reversed.at_m, 70.);
    assert_eq!(reversed.window_m, [65., 75.]);
    v["atM"] = json!(55);
    let next = evaluate(v);
    assert!(next.applied.is_empty());
    assert_eq!(next.structures, [Finding::Unknown, Finding::Unknown]);
    assert_eq!(next.vertical, Vertical::Unknown);
}

#[test]
fn topology_requires_authority_levels_do_not_create_structure() {
    let mut v = example();
    for a in v["assertions"].as_array_mut().unwrap() {
        a["elevation"] = Value::Null;
        a["structure"] = Value::Null;
        a["vertex"] = json!({"authority":"osm:r1","key":"42"});
        a["level"] = json!({"system":"osm:layer","value":0});
    }
    let junction = evaluate(v.clone());
    assert_eq!(junction.topology, Topology::Connected);
    assert_eq!(junction.vertical, Vertical::Same);
    v["assertions"][0]["vertex"]["key"] = json!("43");
    v["assertions"][0]["level"]["value"] = json!(1);
    let stacked = evaluate(v.clone());
    assert_eq!(stacked.topology, Topology::Separate);
    assert_eq!(stacked.vertical, Vertical::SecondAbove);
    assert_eq!(stacked.structures, [Finding::Unknown, Finding::Unknown]);
    v["assertions"][0]["level"]["system"] = json!("unrelated");
    v["assertions"][0]["structure"] = json!("ford");
    v["assertions"][1]["structure"] = json!("culvert");
    let ford = evaluate(v.clone());
    assert_eq!(ford.vertical, Vertical::Unknown);
    assert_eq!(
        ford.structures,
        [
            Finding::Known(Structure::Culvert),
            Finding::Known(Structure::Ford)
        ]
    );
    let mut other = v["assertions"][0].clone();
    other["id"] = json!("other");
    other["structure"] = json!("bridge");
    v["assertions"].as_array_mut().unwrap().push(other);
    let conflict = evaluate(v);
    assert_eq!(conflict.structures[1], Finding::Conflict);
    assert!(!conflict.warnings.is_empty());
}
