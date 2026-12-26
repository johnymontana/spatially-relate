//! Synthetic OpenStreetMap PBF fixtures: a minimal PBF *writer* and the
//! two networks the tests import. Test support only.
//!
//! This file uses nothing but `std`, on purpose: the package's unit
//! tests compile it as a module, `examples/osm-fixture.rs` and
//! `tests/e2e/tests/osm.rs` include it by path, and none of them needs a
//! dependency for it. Nothing here is OpenStreetMap data; every node, way
//! and relation is invented.
//!
use std::path::Path;
#[path = "encoding.rs"]
pub(crate) mod encoding;
pub use encoding::*;

fn tags(pairs: &[(&str, &str)]) -> Tags {
    pairs
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect()
}

impl Osm {
    pub fn node(&mut self, id: i64, lon: f64, lat: f64, t: &[(&str, &str)]) {
        self.nodes.push(Node {
            id,
            lon,
            lat,
            tags: tags(t),
        });
    }

    pub fn way(&mut self, id: i64, refs: &[i64], t: &[(&str, &str)]) {
        self.ways.push(Way {
            id,
            refs: refs.to_vec(),
            tags: tags(t),
        });
    }

    pub fn relation(&mut self, id: i64, members: &[(MemberKind, i64, &str)], t: &[(&str, &str)]) {
        self.relations.push(Relation {
            id,
            members: members
                .iter()
                .map(|(kind, id, role)| Member {
                    kind: *kind,
                    id: *id,
                    role: role.to_string(),
                })
                .collect(),
            tags: tags(t),
        });
    }

    pub fn write(&self, path: &Path) -> std::io::Result<()> {
        std::fs::write(path, self.to_pbf())
    }
}

// ---- the networks --------------------------------------------------------

/// The contract network: one small town that exercises every rule of the
/// network contract. Nodes sit on a 0.001-degree lattice whose origin is
/// (-122.680, 45.520); `(x, y)` below are lattice steps east and north.
///
/// ```text
///  y=3   20 ── 21 ── 22                     motorway (w105), on its own
///
///  y=2   11 ── 12 ══ 13                     Elm St (w107), steps (w106)
///         │           ┆
///  y=1    1 ── 2 ──── 3 ──── 4 ──── 5 ⟲ 31 ── 33 ┄┄ 14
///                     │      │
///  y=0    6 ── 7 ──── 8 ──── 9
/// ```
///
/// | Way | Nodes | Tags | Tests |
/// | --- | --- | --- | --- |
/// | w100 Main Street | 1 2 3 | residential, `maxspeed=30 mph` | two-way; 2 is a shape point |
/// | w110 Main Street | 3 4 5 | residential, `maxspeed=50` | split at 4, where w102 meets it mid-way |
/// | w101 Oak Avenue | 8 3 | residential, `oneway=yes` | one-way |
/// | w102 Pine Lane | 4 9 | residential, `oneway=-1` | traffic runs 9 to 4 |
/// | w103 | 3 13 | footway | no cars, no bikes |
/// | w106 | 13 12 | steps | feet only |
/// | w107 Elm Street | 12 11 1 | residential, `oneway=yes`, `oneway:bicycle=no` | bikes both ways |
/// | w108 | 5 30 31 32 5 | tertiary, `junction=roundabout` | implied one-way, a closed way |
/// | w109 East Road | 31 33 | tertiary | joins the roundabout mid-way |
/// | w104 | 33 14 | service, `access=private` | not routable, not written |
/// | w111 South Street | 6 7 8 9 | residential | split at 8 |
/// | w105 | 20 21 22 | motorway, `maxspeed=DE:motorway` | cars only, implied one-way |
///
/// Relations: `r900 no_left_turn` (w101 via 3 to w100), `r901
/// only_straight_on` (w100 via 3 to w110), `r902` a
/// `restriction:conditional`, `r903` a `no_u_turn` whose via is a way.
///
/// Tagged nodes: three default places (a cafe, a bakery, a viewpoint),
/// a `historic=memorial` (a place only with `--tags historic`), and a
/// `highway=traffic_signals` on junction 3 (never a place).
pub fn contract() -> Osm {
    let mut osm = Osm::default();
    let at = |x: f64, y: f64| (-122.680 + 0.001 * x, 45.520 + 0.001 * y);
    let lattice: &[(i64, f64, f64)] = &[
        (1, 0.0, 1.0),
        (2, 1.0, 1.0),
        (4, 3.0, 1.0),
        (5, 4.0, 1.0),
        (6, 0.0, 0.0),
        (7, 1.0, 0.0),
        (8, 2.0, 0.0),
        (9, 3.0, 0.0),
        (11, 0.0, 2.0),
        (12, 1.0, 2.0),
        (13, 2.0, 2.0),
        (14, 7.0, 1.0),
        (20, 0.0, 3.0),
        (21, 1.0, 3.0),
        (22, 2.0, 3.0),
        (30, 4.5, 0.5),
        (31, 5.0, 1.0),
        (32, 4.5, 1.5),
        (33, 6.0, 1.0),
    ];
    for (id, x, y) in lattice {
        let (lon, lat) = at(*x, *y);
        osm.node(*id, lon, lat, &[]);
    }
    let (lon, lat) = at(2.0, 1.0);
    osm.node(3, lon, lat, &[("highway", "traffic_signals")]);
    let (lon, lat) = at(1.5, 1.2);
    osm.node(
        40,
        lon,
        lat,
        &[
            ("amenity", "cafe"),
            ("name", "Corner Cafe"),
            ("key", "a source tag named like the merge key"),
        ],
    );
    let (lon, lat) = at(2.5, 0.8);
    osm.node(41, lon, lat, &[("shop", "bakery"), ("name", "Oak Bakery")]);
    let (lon, lat) = at(4.5, 1.0);
    osm.node(42, lon, lat, &[("tourism", "viewpoint")]);
    let (lon, lat) = at(0.5, 2.2);
    osm.node(
        43,
        lon,
        lat,
        &[("historic", "memorial"), ("name", "Elm Memorial")],
    );
    osm.nodes.sort_by_key(|n| n.id);

    osm.way(
        100,
        &[1, 2, 3],
        &[
            ("highway", "residential"),
            ("name", "Main Street"),
            ("maxspeed", "30 mph"),
        ],
    );
    osm.way(
        101,
        &[8, 3],
        &[
            ("highway", "residential"),
            ("name", "Oak Avenue"),
            ("width", "narrow"),
            ("surface", "unknown_shale"),
            ("oneway", "yes"),
        ],
    );
    osm.way(
        102,
        &[4, 9],
        &[
            ("highway", "residential"),
            ("name", "Pine Lane"),
            ("width", "4.25 m"),
            ("tunnel", "yes"),
            ("oneway", "-1"),
        ],
    );
    osm.way(103, &[3, 13], &[("highway", "footway")]);
    osm.way(
        104,
        &[33, 14],
        &[("highway", "service"), ("access", "private")],
    );
    osm.way(
        105,
        &[20, 21, 22],
        &[("highway", "motorway"), ("maxspeed", "DE:motorway")],
    );
    osm.way(106, &[13, 12], &[("highway", "steps")]);
    osm.way(
        107,
        &[12, 11, 1],
        &[
            ("highway", "residential"),
            ("name", "Elm Street"),
            ("oneway", "yes"),
            ("oneway:bicycle", "no"),
        ],
    );
    osm.way(
        108,
        &[5, 30, 31, 32, 5],
        &[("highway", "tertiary"), ("junction", "roundabout")],
    );
    osm.way(
        109,
        &[31, 33],
        &[("highway", "tertiary"), ("name", "East Road")],
    );
    osm.way(
        110,
        &[3, 4, 5],
        &[
            ("highway", "residential"),
            ("name", "Main Street"),
            ("maxspeed", "50"),
            ("surface", "cobblestone"),
            ("smoothness", "good"),
            ("width", "18 ft"),
            ("tracktype", "grade1"),
            ("lanes", "3"),
            ("lanes:forward", "2"),
            ("lanes:backward", "1"),
            ("bridge", "yes"),
            ("layer", "1"),
            ("incline", "4%"),
            ("ref", "A1"),
            ("key", "way-key"),
            ("geom", "way-geom"),
        ],
    );
    osm.way(
        111,
        &[6, 7, 8, 9],
        &[("highway", "residential"), ("name", "South Street")],
    );

    use MemberKind::{Node as N, Way as W};
    osm.relation(
        900,
        &[(W, 101, "from"), (N, 3, "via"), (W, 100, "to")],
        &[("type", "restriction"), ("restriction", "no_left_turn")],
    );
    osm.relation(
        901,
        &[(W, 100, "from"), (N, 3, "via"), (W, 110, "to")],
        &[("type", "restriction"), ("restriction", "only_straight_on")],
    );
    osm.relation(
        902,
        &[(W, 101, "from"), (N, 3, "via"), (W, 110, "to")],
        &[
            ("type", "restriction"),
            (
                "restriction:conditional",
                "no_right_turn @ (Mo-Fr 07:00-09:00)",
            ),
        ],
    );
    osm.relation(
        903,
        &[(W, 100, "from"), (W, 110, "via"), (W, 100, "to")],
        &[("type", "restriction"), ("restriction", "no_u_turn")],
    );
    osm
}

/// What the contract network holds once imported with the defaults
/// (`--network all`): the numbers the tests pin.
pub mod contract_facts {
    /// Ways selected (every way but the private service road).
    pub const WAYS: u64 = 11;
    /// Junctions: way ends and shared nodes. Shape points 2, 7, 11, 21,
    /// 30 and 32 are not junctions; 14 belongs only to the private road.
    pub const JUNCTIONS: &[i64] = &[1, 3, 4, 5, 6, 8, 9, 12, 13, 20, 22, 31, 33];
    /// `SEGMENT` relationships: two per piece, except the motorway (one).
    pub const SEGMENTS: u64 = 27;
}

/// An `n` by `n` street grid for the window and memory tests.
///
/// Junction `(x, y)` is node `1 + y * n + x`; every edge between
/// neighbouring junctions also has one shape node in its middle, so
/// simplification has something to do. Ways are deliberately *not*
/// aligned with the junctions:
///
/// - each row is cut into ways two edges long, starting at an offset that
///   alternates by row, so the middle of each such way is a crossing;
/// - each column is cut into ways three edges long, staggered by column.
///
/// So almost every crossing is an interior node of at least one way, and
/// the way it has to be split for lies far away in the file (rows are
/// written first, then columns). A window that only looked at its own
/// ways would miss most of the splits. Every seventh way is one-way.
pub fn grid(n: usize) -> Osm {
    assert!(n >= 2);
    let step = 0.001;
    let (lon0, lat0) = (-122.70, 45.50);
    let junction = |x: usize, y: usize| (1 + y * n + x) as i64;
    // Shape nodes are numbered after the junctions: first the ones on
    // horizontal edges, then the ones on vertical edges.
    let base = (n * n) as i64;
    let h_shape = |x: usize, y: usize| base + 1 + (y * (n - 1) + x) as i64;
    let v_shape = |x: usize, y: usize| base + 1 + (n * (n - 1)) as i64 + (x * (n - 1) + y) as i64;

    let mut osm = Osm::default();
    for y in 0..n {
        for x in 0..n {
            osm.node(
                junction(x, y),
                lon0 + step * x as f64,
                lat0 + step * y as f64,
                &[],
            );
        }
    }
    for y in 0..n {
        for x in 0..n - 1 {
            osm.node(
                h_shape(x, y),
                lon0 + step * (x as f64 + 0.5),
                lat0 + step * y as f64 + 0.00005,
                &[],
            );
        }
    }
    for x in 0..n {
        for y in 0..n - 1 {
            osm.node(
                v_shape(x, y),
                lon0 + step * x as f64 + 0.00005,
                lat0 + step * (y as f64 + 0.5),
                &[],
            );
        }
    }

    let mut way_id = 1_000i64;
    let mut emit = |osm: &mut Osm, refs: Vec<i64>, name: String| {
        let mut t = vec![("highway", "residential"), ("name", name.as_str())];
        if way_id % 7 == 0 {
            t.push(("oneway", "yes"));
        }
        osm.way(way_id, &refs, &t);
        way_id += 1;
    };
    // Rows: runs of up to two edges.
    for y in 0..n {
        let mut x = 0;
        let mut len = if y % 2 == 0 { 2 } else { 1 };
        while x < n - 1 {
            let end = (x + len).min(n - 1);
            let mut refs = vec![junction(x, y)];
            for e in x..end {
                refs.push(h_shape(e, y));
                refs.push(junction(e + 1, y));
            }
            emit(&mut osm, refs, format!("Row {y}"));
            x = end;
            len = 2;
        }
    }
    // Columns: runs of up to three edges.
    for x in 0..n {
        let mut y = 0;
        let mut len = 1 + x % 3;
        while y < n - 1 {
            let end = (y + len).min(n - 1);
            let mut refs = vec![junction(x, y)];
            for e in y..end {
                refs.push(v_shape(x, e));
                refs.push(junction(x, e + 1));
            }
            emit(&mut osm, refs, format!("Column {x}"));
            y = end;
            len = 3;
        }
    }
    osm
}
