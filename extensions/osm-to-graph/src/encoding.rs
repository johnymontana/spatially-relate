//! In-memory PBF encoding shared by bounded XML imports and fixtures.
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

/// A tag list.
pub type Tags = Vec<(String, String)>;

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
