//! A small WKB → `geo::Geometry` decoder shared by the GeoPackage and
//! GeoParquet readers. Handles ISO WKB (types 1–7, with the 1000/2000/3000
//! Z/M offsets) and EWKB (the Z, M and SRID flag bits in the type word),
//! in both byte orders. Z/M ordinates are read and dropped; only x/y
//! survive (the convention is 2-D).
//!
//! The input is untrusted. Every count is checked against the bytes that
//! remain before anything is allocated (a 9-byte input cannot ask for
//! gigabytes), nesting is capped at [`MAX_DEPTH`], and every failure is an
//! error, never a panic.

use geo::{Coord, Geometry, LineString, MultiLineString, MultiPoint, MultiPolygon, Point, Polygon};
use std::io;

/// The deepest a geometry may nest (collections inside collections).
pub const MAX_DEPTH: usize = 32;

const EWKB_Z: u32 = 0x8000_0000;
const EWKB_M: u32 = 0x4000_0000;
const EWKB_SRID: u32 = 0x2000_0000;

/// The fewest bytes any geometry occupies: byte order, type word, and a
/// count (an empty collection) — a point is longer still.
const MIN_GEOMETRY_BYTES: usize = 9;
/// The fewest bytes a ring or line occupies: its point count.
const MIN_RING_BYTES: usize = 4;

fn bad(text: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, text.into())
}

struct Reader<'a> {
    buf: &'a [u8],
    pos: usize,
    little: bool,
}

impl<'a> Reader<'a> {
    fn new(buf: &'a [u8]) -> Self {
        Self {
            buf,
            pos: 0,
            little: true,
        }
    }

    fn remaining(&self) -> usize {
        self.buf.len() - self.pos
    }

    fn take<const N: usize>(&mut self) -> io::Result<[u8; N]> {
        let end = self
            .pos
            .checked_add(N)
            .filter(|e| *e <= self.buf.len())
            .ok_or_else(|| bad("WKB: truncated input"))?;
        let mut out = [0u8; N];
        out.copy_from_slice(&self.buf[self.pos..end]);
        self.pos = end;
        Ok(out)
    }

    fn u8(&mut self) -> io::Result<u8> {
        Ok(self.take::<1>()?[0])
    }

    fn u32(&mut self) -> io::Result<u32> {
        let b = self.take::<4>()?;
        Ok(if self.little {
            u32::from_le_bytes(b)
        } else {
            u32::from_be_bytes(b)
        })
    }

    fn f64(&mut self) -> io::Result<f64> {
        let b = self.take::<8>()?;
        Ok(if self.little {
            f64::from_le_bytes(b)
        } else {
            f64::from_be_bytes(b)
        })
    }

    fn coord(&mut self, dims: usize) -> io::Result<Coord<f64>> {
        let x = self.f64()?;
        let y = self.f64()?;
        for _ in 2..dims {
            self.f64()?; // drop Z/M ordinates
        }
        Ok(Coord { x, y })
    }

    /// A count of items that each need at least `min_bytes`: refused
    /// when the input cannot possibly hold that many.
    fn count(&mut self, min_bytes: usize, what: &str) -> io::Result<usize> {
        let n = self.u32()? as usize;
        if n > self.remaining() / min_bytes {
            return Err(bad(format!(
                "WKB: {what} count {n} exceeds what {} remaining bytes can hold",
                self.remaining()
            )));
        }
        Ok(n)
    }
}

/// Encode a geometry as little-endian, two-dimensional ISO WKB.
pub fn to_wkb(g: &Geometry<f64>) -> Vec<u8> {
    let mut out = Vec::new();
    write_geometry(&mut out, g);
    out
}

fn put_header(out: &mut Vec<u8>, code: u32) {
    out.push(1);
    out.extend(code.to_le_bytes());
}

fn put_count(out: &mut Vec<u8>, n: usize) {
    out.extend((n as u32).to_le_bytes());
}

fn put_coords<'a>(out: &mut Vec<u8>, coords: impl ExactSizeIterator<Item = &'a geo::Coord<f64>>) {
    put_count(out, coords.len());
    for c in coords {
        out.extend(c.x.to_le_bytes());
        out.extend(c.y.to_le_bytes());
    }
}

fn put_polygon(out: &mut Vec<u8>, p: &geo::Polygon<f64>) {
    put_header(out, 3);
    put_count(out, 1 + p.interiors().len());
    put_coords(out, p.exterior().0.iter());
    for ring in p.interiors() {
        put_coords(out, ring.0.iter());
    }
}

fn put_line(out: &mut Vec<u8>, l: &geo::LineString<f64>) {
    put_header(out, 2);
    put_coords(out, l.0.iter());
}

fn put_point(out: &mut Vec<u8>, p: &geo::Point<f64>) {
    put_header(out, 1);
    out.extend(p.x().to_le_bytes());
    out.extend(p.y().to_le_bytes());
}

fn write_geometry(out: &mut Vec<u8>, g: &Geometry<f64>) {
    match g {
        Geometry::Point(p) => put_point(out, p),
        Geometry::Line(l) => put_line(out, &geo::LineString::from(*l)),
        Geometry::LineString(l) => put_line(out, l),
        Geometry::Polygon(p) => put_polygon(out, p),
        Geometry::Rect(r) => put_polygon(out, &r.to_polygon()),
        Geometry::Triangle(t) => put_polygon(out, &t.to_polygon()),
        Geometry::MultiPoint(m) => {
            put_header(out, 4);
            put_count(out, m.0.len());
            m.0.iter().for_each(|p| put_point(out, p));
        }
        Geometry::MultiLineString(m) => {
            put_header(out, 5);
            put_count(out, m.0.len());
            m.0.iter().for_each(|l| put_line(out, l));
        }
        Geometry::MultiPolygon(m) => {
            put_header(out, 6);
            put_count(out, m.0.len());
            m.0.iter().for_each(|p| put_polygon(out, p));
        }
        Geometry::GeometryCollection(c) => {
            put_header(out, 7);
            put_count(out, c.0.len());
            c.0.iter().for_each(|g| write_geometry(out, g));
        }
    }
}

/// Parse one WKB or EWKB geometry from the front of `bytes`.
pub fn parse_wkb(bytes: &[u8]) -> io::Result<Geometry<f64>> {
    let mut r = Reader::new(bytes);
    geometry(&mut r, 0)
}

/// The byte order, base type (1–7) and ordinate count of a geometry
/// header; the EWKB SRID, when present, is read and dropped (the
/// container — GeoPackage header, GeoParquet metadata — carries the CRS).
fn header(r: &mut Reader<'_>) -> io::Result<(u32, usize)> {
    r.little = match r.u8()? {
        0 => false,
        1 => true,
        other => return Err(bad(format!("WKB: bad byte order {other}"))),
    };
    let raw = r.u32()?;
    let flags = raw & (EWKB_Z | EWKB_M | EWKB_SRID);
    let code = raw & !(EWKB_Z | EWKB_M | EWKB_SRID);
    // ISO: 1000 = Z, 2000 = M, 3000 = ZM on top of the base type.
    let (iso, base) = (code / 1000, code % 1000);
    if iso > 3 || !(1..=7).contains(&base) {
        return Err(bad(format!("WKB: unsupported geometry type {raw}")));
    }
    let has_z = flags & EWKB_Z != 0 || iso == 1 || iso == 3;
    let has_m = flags & EWKB_M != 0 || iso == 2 || iso == 3;
    if flags & EWKB_SRID != 0 {
        r.u32()?;
    }
    Ok((base, 2 + usize::from(has_z) + usize::from(has_m)))
}

fn geometry(r: &mut Reader<'_>, depth: usize) -> io::Result<Geometry<f64>> {
    if depth > MAX_DEPTH {
        return Err(bad(format!(
            "WKB: geometries nest deeper than {MAX_DEPTH} levels"
        )));
    }
    let (base, dims) = header(r)?;
    match base {
        1 => Ok(Geometry::Point(Point(r.coord(dims)?))),
        2 => Ok(Geometry::LineString(line_string(r, dims)?)),
        3 => Ok(Geometry::Polygon(polygon(r, dims)?)),
        4 => {
            let n = r.count(MIN_GEOMETRY_BYTES, "multipoint")?;
            let mut pts = Vec::with_capacity(n);
            for _ in 0..n {
                match geometry(r, depth + 1)? {
                    Geometry::Point(p) => pts.push(p),
                    other => return Err(member("multipoint", &other)),
                }
            }
            Ok(Geometry::MultiPoint(MultiPoint(pts)))
        }
        5 => {
            let n = r.count(MIN_GEOMETRY_BYTES, "multilinestring")?;
            let mut lines = Vec::with_capacity(n);
            for _ in 0..n {
                match geometry(r, depth + 1)? {
                    Geometry::LineString(ls) => lines.push(ls),
                    other => return Err(member("multilinestring", &other)),
                }
            }
            Ok(Geometry::MultiLineString(MultiLineString(lines)))
        }
        6 => {
            let n = r.count(MIN_GEOMETRY_BYTES, "multipolygon")?;
            let mut polys = Vec::with_capacity(n);
            for _ in 0..n {
                match geometry(r, depth + 1)? {
                    Geometry::Polygon(p) => polys.push(p),
                    other => return Err(member("multipolygon", &other)),
                }
            }
            Ok(Geometry::MultiPolygon(MultiPolygon(polys)))
        }
        _ => {
            let n = r.count(MIN_GEOMETRY_BYTES, "collection")?;
            // Members are pushed as they decode: a collection's declared
            // count reserves nothing up front.
            let mut geoms = Vec::new();
            for _ in 0..n {
                geoms.push(geometry(r, depth + 1)?);
            }
            Ok(Geometry::GeometryCollection(geo::GeometryCollection(geoms)))
        }
    }
}

fn member(of: &str, got: &Geometry<f64>) -> io::Error {
    bad(format!(
        "WKB: {of} member is {}",
        relate_geo::wkt_io::geom_type_name(got)
    ))
}

fn line_string(r: &mut Reader<'_>, dims: usize) -> io::Result<LineString<f64>> {
    let n = r.count(8 * dims, "point")?;
    let mut coords = Vec::with_capacity(n);
    for _ in 0..n {
        coords.push(r.coord(dims)?);
    }
    Ok(LineString(coords))
}

fn polygon(r: &mut Reader<'_>, dims: usize) -> io::Result<Polygon<f64>> {
    let n = r.count(MIN_RING_BYTES, "ring")?;
    if n == 0 {
        return Ok(Polygon::new(LineString(vec![]), vec![]));
    }
    let exterior = line_string(r, dims)?;
    let mut interiors = Vec::new();
    for _ in 1..n {
        interiors.push(line_string(r, dims)?);
    }
    Ok(Polygon::new(exterior, interiors))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every geometry type survives encode then parse.
    #[test]
    fn what_is_encoded_parses_back() {
        for wkt in [
            "POINT(1 2)",
            "LINESTRING(0 0,1 1,2 0)",
            "POLYGON((0 0,4 0,4 4,0 4,0 0),(1 1,1 2,2 2,2 1,1 1))",
            "MULTIPOINT((0 0),(1 1))",
            "MULTILINESTRING((0 0,1 1),(2 2,3 3))",
            "MULTIPOLYGON(((0 0,1 0,1 1,0 0)),((5 5,6 5,6 6,5 5)))",
            "GEOMETRYCOLLECTION(POINT(1 2),LINESTRING(0 0,1 1))",
        ] {
            let g = relate_geo::wkt_io::parse(wkt).unwrap();
            assert_eq!(parse_wkb(&to_wkb(&g)).unwrap(), g, "{wkt}");
        }
    }

    fn le_point(x: f64, y: f64) -> Vec<u8> {
        let mut b = vec![1u8];
        b.extend(1u32.to_le_bytes());
        b.extend(x.to_le_bytes());
        b.extend(y.to_le_bytes());
        b
    }

    #[test]
    fn little_endian_point() {
        let g = parse_wkb(&le_point(-122.5, 45.5)).unwrap();
        let Geometry::Point(p) = g else {
            panic!("point expected");
        };
        assert_eq!((p.x(), p.y()), (-122.5, 45.5));
    }

    #[test]
    fn big_endian_linestring() {
        let mut b = vec![0u8];
        b.extend(2u32.to_be_bytes());
        b.extend(2u32.to_be_bytes());
        b.extend(0f64.to_be_bytes());
        b.extend(0f64.to_be_bytes());
        b.extend(1f64.to_be_bytes());
        b.extend(2f64.to_be_bytes());
        let g = parse_wkb(&b).unwrap();
        let Geometry::LineString(ls) = g else {
            panic!("linestring expected");
        };
        assert_eq!(ls.0.len(), 2);
        assert_eq!(ls.0[1], Coord { x: 1.0, y: 2.0 });
    }

    #[test]
    fn iso_z_drops_the_third_ordinate() {
        let mut b = vec![1u8];
        b.extend(1001u32.to_le_bytes()); // POINT Z
        b.extend(1f64.to_le_bytes());
        b.extend(2f64.to_le_bytes());
        b.extend(3f64.to_le_bytes());
        let g = parse_wkb(&b).unwrap();
        let Geometry::Point(p) = g else {
            panic!("point expected");
        };
        assert_eq!((p.x(), p.y()), (1.0, 2.0));
    }

    #[test]
    fn polygon_with_a_hole() {
        let mut b = vec![1u8];
        b.extend(3u32.to_le_bytes());
        b.extend(2u32.to_le_bytes()); // two rings
        let rings: [Vec<(f64, f64)>; 2] = [
            vec![(0.0, 0.0), (4.0, 0.0), (4.0, 4.0), (0.0, 0.0)],
            vec![(1.0, 1.0), (2.0, 1.0), (1.0, 1.0)],
        ];
        for ring in rings {
            b.extend((ring.len() as u32).to_le_bytes());
            for (x, y) in ring {
                b.extend(x.to_le_bytes());
                b.extend(y.to_le_bytes());
            }
        }
        let g = parse_wkb(&b).unwrap();
        let Geometry::Polygon(p) = g else {
            panic!("polygon expected");
        };
        assert_eq!(p.exterior().0.len(), 4);
        assert_eq!(p.interiors().len(), 1);
    }

    fn hex(s: &str) -> Vec<u8> {
        let s: String = s.chars().filter(|c| !c.is_whitespace()).collect();
        (0..s.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap())
            .collect()
    }

    /// PostGIS `ST_AsEWKB('SRID=4326;POINT(-122.5 45.5)')`.
    #[test]
    fn ewkb_with_an_srid() {
        let g = parse_wkb(&hex("0101000020E61000000000000000A05EC00000000000C04640")).unwrap();
        let Geometry::Point(p) = g else {
            panic!("point expected");
        };
        assert_eq!((p.x(), p.y()), (-122.5, 45.5));
    }

    #[test]
    fn ewkb_z_m_and_srid_flags_drop_the_extra_ordinates() {
        // LINESTRING ZM, SRID 3857, big-endian: flags 0xE0000000 | 2.
        let mut b = vec![0u8];
        b.extend(0xE000_0002u32.to_be_bytes());
        b.extend(3857u32.to_be_bytes());
        b.extend(2u32.to_be_bytes());
        for ord in [1.0f64, 2.0, 30.0, 40.0, 5.0, 6.0, 70.0, 80.0] {
            b.extend(ord.to_be_bytes());
        }
        let Geometry::LineString(ls) = parse_wkb(&b).unwrap() else {
            panic!("linestring expected");
        };
        assert_eq!(
            ls.0,
            vec![Coord { x: 1.0, y: 2.0 }, Coord { x: 5.0, y: 6.0 }]
        );
        // EWKB members inside a multi carry their own flags.
        let mut m = vec![1u8];
        m.extend((EWKB_SRID | 4).to_le_bytes());
        m.extend(4326u32.to_le_bytes());
        m.extend(1u32.to_le_bytes());
        m.push(1);
        m.extend((EWKB_Z | 1).to_le_bytes());
        for ord in [7.0f64, 8.0, 9.0] {
            m.extend(ord.to_le_bytes());
        }
        let Geometry::MultiPoint(mp) = parse_wkb(&m).unwrap() else {
            panic!("multipoint expected");
        };
        assert_eq!((mp.0[0].x(), mp.0[0].y()), (7.0, 8.0));
    }

    #[test]
    fn iso_m_and_zm() {
        for (code, extra) in [(2001u32, 1usize), (3001, 2)] {
            let mut b = vec![1u8];
            b.extend(code.to_le_bytes());
            b.extend(1f64.to_le_bytes());
            b.extend(2f64.to_le_bytes());
            for _ in 0..extra {
                b.extend(99f64.to_le_bytes());
            }
            let Geometry::Point(p) = parse_wkb(&b).unwrap() else {
                panic!("point expected");
            };
            assert_eq!((p.x(), p.y()), (1.0, 2.0));
            // One ordinate short is a truncation, not a shifted read.
            assert!(parse_wkb(&b[..b.len() - 8]).is_err());
        }
    }

    /// The review's F-40: nine bytes asking for four billion points.
    #[test]
    fn an_oversized_count_is_refused_before_allocating() {
        // LINESTRING with 0xFFFFFFFF points and no payload.
        let line = hex("01 02000000 FFFFFFFF");
        assert_eq!(line.len(), 9);
        let err = parse_wkb(&line).unwrap_err();
        assert!(err.to_string().contains("count 4294967295"), "{err}");
        // The same for rings, multi members and collection members.
        for blob in [
            "01 03000000 FFFFFFFF",
            "01 04000000 FFFFFF7F",
            "01 05000000 00000001",
            "01 06000000 FFFFFFFF",
            "01 07000000 FFFFFFFF",
            // A polygon whose one ring claims more points than follow.
            "01 03000000 01000000 00001000 0000000000000000 0000000000000000",
        ] {
            assert!(parse_wkb(&hex(blob)).is_err(), "{blob}");
        }
    }

    #[test]
    fn truncated_blobs_are_errors() {
        // A valid polygon, cut at every length.
        let full = hex("01 03000000 01000000 04000000 \
             0000000000000000 0000000000000000 \
             000000000000F03F 0000000000000000 \
             000000000000F03F 000000000000F03F \
             0000000000000000 0000000000000000");
        assert!(parse_wkb(&full).is_ok());
        for cut in 0..full.len() {
            assert!(parse_wkb(&full[..cut]).is_err(), "cut at {cut}");
        }
    }

    #[test]
    fn nesting_is_capped() {
        // Collections nested `levels` deep around one point.
        let nested = |levels: usize| {
            let mut b = Vec::new();
            for _ in 0..levels {
                b.push(1u8);
                b.extend(7u32.to_le_bytes());
                b.extend(1u32.to_le_bytes());
            }
            b.extend(le_point(1.0, 2.0));
            b
        };
        assert!(parse_wkb(&nested(MAX_DEPTH)).is_ok());
        let err = parse_wkb(&nested(MAX_DEPTH + 1)).unwrap_err();
        assert!(err.to_string().contains("nest deeper"), "{err}");
        // Far past the cap: an error, not a stack overflow.
        assert!(parse_wkb(&nested(200_000)).is_err());
    }

    #[test]
    fn rejects_truncation_and_garbage() {
        assert!(parse_wkb(&[1, 1, 0]).is_err());
        assert!(parse_wkb(&[3, 0, 0, 0, 0]).is_err());
        let mut b = vec![1u8];
        b.extend(99u32.to_le_bytes());
        assert!(parse_wkb(&b).is_err());
        // ISO offsets past ZM, and a zero type, are not geometry types.
        for code in [0u32, 8, 4001, 1000, 1008] {
            let mut b = vec![1u8];
            b.extend(code.to_le_bytes());
            b.extend([0u8; 32]);
            assert!(parse_wkb(&b).is_err(), "type {code}");
        }
        assert!(parse_wkb(&[]).is_err());
    }
}
