//! Synthetic OpenStreetMap PBF fixtures: a minimal PBF *writer* and the
//! two networks the tests import. Test support only: the package itself
//! never writes PBF.
//!
//! This file uses nothing but `std`, on purpose: the package's unit
//! tests compile it as a module, `examples/osm-fixture.rs` and
//! `tests/e2e/tests/osm.rs` include it by path, and none of them needs a
//! dependency for it. Nothing here is OpenStreetMap data; every node, way
//! and relation is invented.
//!
//! # The format, as far as a fixture needs it
//!
//! A PBF file is a sequence of *file blocks*. Each is
//!
//! ```text
//! u32 (big endian)  length of the BlobHeader that follows
//! BlobHeader        protobuf: type ("OSMHeader" | "OSMData"), datasize
//! Blob              protobuf: the payload, raw or in a zlib stream
//! ```
//!
//! The first blob holds a `HeaderBlock`; every later one a
//! `PrimitiveBlock`: a string table (index 0 is always the empty string)
//! and `PrimitiveGroup`s of nodes, ways or relations that refer to it by
//! index. Node ids and coordinates, way node references and relation
//! member ids are delta coded. Coordinates are integers in units of
//! `granularity` nanodegrees; the default granularity of 100 makes one
//! unit 1e-7 degrees.
//!
//! Protobuf itself is two wire types here: varints (type 0) and
//! length-delimited bytes (type 2). Each field starts with the varint
//! `(field_number << 3) | wire_type`. Signed fields declared `sint64`
//! are zigzag coded first; a `packed` repeated field is one
//! length-delimited field holding the varints back to back.

use std::collections::HashMap;
use std::path::Path;

/// A tag list.
pub type Tags = Vec<(String, String)>;

fn tags(pairs: &[(&str, &str)]) -> Tags {
    pairs
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect()
}

#[derive(Debug, Clone, PartialEq)]
pub struct Node {
    pub id: i64,
    pub lon: f64,
    pub lat: f64,
    pub tags: Tags,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Way {
    pub id: i64,
    pub refs: Vec<i64>,
    pub tags: Tags,
}

/// What a relation member points at (the values are the wire's).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MemberKind {
    Node = 0,
    Way = 1,
    Relation = 2,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Member {
    pub kind: MemberKind,
    pub id: i64,
    pub role: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Relation {
    pub id: i64,
    pub members: Vec<Member>,
    pub tags: Tags,
}

/// An OSM document: written in this order (nodes, ways, relations), each
/// list in the order given.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Osm {
    pub nodes: Vec<Node>,
    pub ways: Vec<Way>,
    pub relations: Vec<Relation>,
}

/// How to lay the document out in blocks.
#[derive(Debug, Clone, Copy)]
pub struct Layout {
    /// `DenseNodes` (what every real extract uses) or plain `Node`s.
    pub dense: bool,
    /// Entities per `PrimitiveBlock`. Real writers use 8000.
    pub block: usize,
    /// Wrap each blob in a zlib stream (`Blob.zlib_data`), as real
    /// extracts do, instead of storing it raw (`Blob.raw`). The stream
    /// uses stored blocks only, so nothing is actually compressed.
    pub zlib: bool,
}

impl Default for Layout {
    fn default() -> Self {
        Self {
            dense: true,
            block: 8000,
            zlib: false,
        }
    }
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

    /// The document as PBF bytes in the default layout.
    pub fn to_pbf(&self) -> Vec<u8> {
        self.to_pbf_with(Layout::default())
    }

    /// The document as PBF bytes. The output depends only on the document
    /// and the layout, so a committed fixture can be checked against it.
    pub fn to_pbf_with(&self, layout: Layout) -> Vec<u8> {
        let block = layout.block.max(1);
        let mut out = Vec::new();
        put_blob(
            &mut out,
            "OSMHeader",
            &header_block(layout.dense),
            layout.zlib,
        );
        for chunk in self.nodes.chunks(block) {
            let mut strings = Strings::new();
            let group = if layout.dense {
                dense_group(chunk, &mut strings)
            } else {
                node_group(chunk, &mut strings)
            };
            put_blob(
                &mut out,
                "OSMData",
                &primitive_block(&strings, &group),
                layout.zlib,
            );
        }
        for chunk in self.ways.chunks(block) {
            let mut strings = Strings::new();
            let group = way_group(chunk, &mut strings);
            put_blob(
                &mut out,
                "OSMData",
                &primitive_block(&strings, &group),
                layout.zlib,
            );
        }
        for chunk in self.relations.chunks(block) {
            let mut strings = Strings::new();
            let group = relation_group(chunk, &mut strings);
            put_blob(
                &mut out,
                "OSMData",
                &primitive_block(&strings, &group),
                layout.zlib,
            );
        }
        out
    }

    pub fn write(&self, path: &Path) -> std::io::Result<()> {
        std::fs::write(path, self.to_pbf())
    }
}

// ---- protobuf primitives -------------------------------------------------

/// A base-128 varint: seven bits per byte, low group first, the high bit
/// set on every byte but the last.
fn put_varint(out: &mut Vec<u8>, mut v: u64) {
    while v >= 0x80 {
        out.push((v as u8 & 0x7f) | 0x80);
        v >>= 7;
    }
    out.push(v as u8);
}

/// Zigzag: small magnitudes of either sign become small unsigned numbers
/// (0, -1, 1, -2 … map to 0, 1, 2, 3 …). Used by every `sint64` field.
fn zigzag(v: i64) -> u64 {
    ((v << 1) ^ (v >> 63)) as u64
}

const VARINT: u64 = 0;
const BYTES: u64 = 2;

/// A varint field.
fn put_uint(out: &mut Vec<u8>, field: u64, v: u64) {
    put_varint(out, (field << 3) | VARINT);
    put_varint(out, v);
}

/// A length-delimited field: bytes, a string, or a nested message.
fn put_bytes(out: &mut Vec<u8>, field: u64, bytes: &[u8]) {
    put_varint(out, (field << 3) | BYTES);
    put_varint(out, bytes.len() as u64);
    out.extend_from_slice(bytes);
}

/// A packed repeated field.
fn put_packed(out: &mut Vec<u8>, field: u64, values: impl IntoIterator<Item = u64>) {
    let mut buf = Vec::new();
    for v in values {
        put_varint(&mut buf, v);
    }
    put_bytes(out, field, &buf);
}

/// The differences between consecutive values (the first against zero),
/// zigzag coded: the "DELTA coded" `sint64` columns of the format.
fn deltas(values: impl IntoIterator<Item = i64>) -> Vec<u64> {
    let mut prev = 0i64;
    values
        .into_iter()
        .map(|v| {
            let d = v - prev;
            prev = v;
            zigzag(d)
        })
        .collect()
}

// ---- file framing --------------------------------------------------------

/// One file block: the header's length, the `BlobHeader`
/// (`type` = 1, `datasize` = 3), then the `Blob`: the payload's size in
/// `raw_size` (= 2) and the payload itself, either as it is in `raw`
/// (= 1) or as a zlib stream in `zlib_data` (= 3).
fn put_blob(out: &mut Vec<u8>, kind: &str, payload: &[u8], zlib: bool) {
    let mut blob = Vec::new();
    if zlib {
        put_uint(&mut blob, 2, payload.len() as u64);
        put_bytes(&mut blob, 3, &zlib_stored(payload));
    } else {
        put_bytes(&mut blob, 1, payload);
        put_uint(&mut blob, 2, payload.len() as u64);
    }
    let mut header = Vec::new();
    put_bytes(&mut header, 1, kind.as_bytes());
    put_uint(&mut header, 3, blob.len() as u64);
    out.extend_from_slice(&(header.len() as u32).to_be_bytes());
    out.extend_from_slice(&header);
    out.extend_from_slice(&blob);
}

/// A valid zlib stream (RFC 1950) that stores `data` without compressing
/// it: the two-byte header, DEFLATE "stored" blocks (RFC 1951: a final
/// flag, then the length and its complement, little endian, then up to
/// 65,535 bytes verbatim), and the Adler-32 checksum, big endian.
fn zlib_stored(data: &[u8]) -> Vec<u8> {
    let mut out = vec![0x78, 0x01];
    let mut chunks = data.chunks(0xffff).peekable();
    if chunks.peek().is_none() {
        out.extend_from_slice(&[1, 0, 0, 0xff, 0xff]);
    }
    while let Some(chunk) = chunks.next() {
        let len = chunk.len() as u16;
        out.push(u8::from(chunks.peek().is_none()));
        out.extend_from_slice(&len.to_le_bytes());
        out.extend_from_slice(&(!len).to_le_bytes());
        out.extend_from_slice(chunk);
    }
    let (mut a, mut b) = (1u32, 0u32);
    for byte in data {
        a = (a + u32::from(*byte)) % 65_521;
        b = (b + a) % 65_521;
    }
    out.extend_from_slice(&((b << 16) | a).to_be_bytes());
    out
}

/// `HeaderBlock`: `required_features` = 4, `writingprogram` = 16.
fn header_block(dense: bool) -> Vec<u8> {
    let mut h = Vec::new();
    put_bytes(&mut h, 4, b"OsmSchema-V0.6");
    if dense {
        put_bytes(&mut h, 4, b"DenseNodes");
    }
    put_bytes(&mut h, 16, b"spatially-relate synthetic fixture");
    h
}

/// A block's string table, in first-use order.
struct Strings {
    list: Vec<String>,
    index: HashMap<String, u64>,
}

impl Strings {
    fn new() -> Self {
        Self {
            list: vec![String::new()],
            index: HashMap::new(),
        }
    }

    fn id(&mut self, s: &str) -> u64 {
        if let Some(i) = self.index.get(s) {
            return *i;
        }
        let i = self.list.len() as u64;
        self.list.push(s.to_string());
        self.index.insert(s.to_string(), i);
        i
    }
}

/// `PrimitiveBlock`: `stringtable` = 1 (a `StringTable` whose `s` = 1
/// repeats), `primitivegroup` = 2. Granularity and offsets keep their
/// defaults (100 nanodegrees, no offset).
fn primitive_block(strings: &Strings, group: &[u8]) -> Vec<u8> {
    let mut table = Vec::new();
    for s in &strings.list {
        put_bytes(&mut table, 1, s.as_bytes());
    }
    let mut block = Vec::new();
    put_bytes(&mut block, 1, &table);
    put_bytes(&mut block, 2, group);
    block
}

/// Degrees to the block's coordinate unit (1e-7 degrees).
fn units(degrees: f64) -> i64 {
    (degrees * 1e7).round() as i64
}

/// A group of `DenseNodes` (`PrimitiveGroup.dense` = 2): three delta
/// coded columns, `id` = 1, `lat` = 8, `lon` = 9, and `keys_vals` = 10,
/// which lists each node's `key value` string ids followed by a 0.
fn dense_group(nodes: &[Node], strings: &mut Strings) -> Vec<u8> {
    let mut dense = Vec::new();
    put_packed(&mut dense, 1, deltas(nodes.iter().map(|n| n.id)));
    put_packed(&mut dense, 8, deltas(nodes.iter().map(|n| units(n.lat))));
    put_packed(&mut dense, 9, deltas(nodes.iter().map(|n| units(n.lon))));
    if nodes.iter().any(|n| !n.tags.is_empty()) {
        let mut kv = Vec::new();
        for n in nodes {
            for (k, v) in &n.tags {
                kv.push(strings.id(k));
                kv.push(strings.id(v));
            }
            kv.push(0);
        }
        put_packed(&mut dense, 10, kv);
    }
    let mut group = Vec::new();
    put_bytes(&mut group, 2, &dense);
    group
}

/// The parallel `keys` = 2 and `vals` = 3 string-id columns every
/// non-dense element carries.
fn put_tags(out: &mut Vec<u8>, t: &Tags, strings: &mut Strings) {
    if t.is_empty() {
        return;
    }
    let keys: Vec<u64> = t.iter().map(|(k, _)| strings.id(k)).collect();
    let vals: Vec<u64> = t.iter().map(|(_, v)| strings.id(v)).collect();
    put_packed(out, 2, keys);
    put_packed(out, 3, vals);
}

/// A group of plain `Node`s (`PrimitiveGroup.nodes` = 1): `id` = 1
/// (sint64), tags, `lat` = 8, `lon` = 9 (sint64, not delta coded).
fn node_group(nodes: &[Node], strings: &mut Strings) -> Vec<u8> {
    let mut group = Vec::new();
    for n in nodes {
        let mut m = Vec::new();
        put_uint(&mut m, 1, zigzag(n.id));
        put_tags(&mut m, &n.tags, strings);
        put_uint(&mut m, 8, zigzag(units(n.lat)));
        put_uint(&mut m, 9, zigzag(units(n.lon)));
        put_bytes(&mut group, 1, &m);
    }
    group
}

/// A group of `Way`s (`PrimitiveGroup.ways` = 3): `id` = 1 (int64, plain
/// varint), tags, `refs` = 8 (delta coded).
fn way_group(ways: &[Way], strings: &mut Strings) -> Vec<u8> {
    let mut group = Vec::new();
    for w in ways {
        let mut m = Vec::new();
        put_uint(&mut m, 1, w.id as u64);
        put_tags(&mut m, &w.tags, strings);
        put_packed(&mut m, 8, deltas(w.refs.iter().copied()));
        put_bytes(&mut group, 3, &m);
    }
    group
}

/// A group of `Relation`s (`PrimitiveGroup.relations` = 4): `id` = 1,
/// tags, and three parallel columns: `roles_sid` = 8, `memids` = 9
/// (delta coded) and `types` = 10.
fn relation_group(relations: &[Relation], strings: &mut Strings) -> Vec<u8> {
    let mut group = Vec::new();
    for r in relations {
        let mut m = Vec::new();
        put_uint(&mut m, 1, r.id as u64);
        put_tags(&mut m, &r.tags, strings);
        let roles: Vec<u64> = r.members.iter().map(|x| strings.id(&x.role)).collect();
        put_packed(&mut m, 8, roles);
        put_packed(&mut m, 9, deltas(r.members.iter().map(|x| x.id)));
        put_packed(&mut m, 10, r.members.iter().map(|x| x.kind as u64));
        put_bytes(&mut group, 4, &m);
    }
    group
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
