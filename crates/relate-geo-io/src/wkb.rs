//! A small WKB → `geo::Geometry` decoder shared by the GeoPackage and
//! GeoParquet readers. Handles ISO WKB (types 1–7, optional Z/M) and the
//! EWKB high-bit flags (Z/M/SRID), both endiannesses. Z/M ordinates are
//! read and dropped; only lon/lat survive (the convention is 2-D WGS 84).

use geo::{Coord, Geometry, LineString, MultiLineString, MultiPoint, MultiPolygon, Point, Polygon};
use std::io;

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

    fn take(&mut self, n: usize) -> io::Result<&'a [u8]> {
        if self.buf.len() - self.pos < n {
            return Err(bad("WKB: truncated input"));
        }
        let s = &self.buf[self.pos..self.pos + n];
        self.pos += n;
        Ok(s)
    }

    fn u8(&mut self) -> io::Result<u8> {
        Ok(self.take(1)?[0])
    }

    fn u32(&mut self) -> io::Result<u32> {
        let b = self.take(4)?;
        Ok(if self.little {
            u32::from_le_bytes(b.try_into().unwrap())
        } else {
            u32::from_be_bytes(b.try_into().unwrap())
        })
    }

    fn f64(&mut self) -> io::Result<f64> {
        let b = self.take(8)?;
        Ok(if self.little {
            f64::from_le_bytes(b.try_into().unwrap())
        } else {
            f64::from_be_bytes(b.try_into().unwrap())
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
}

/// Parse one WKB geometry from the front of `bytes`.
pub fn parse_wkb(bytes: &[u8]) -> io::Result<Geometry<f64>> {
    let mut r = Reader::new(bytes);
    geometry(&mut r)
}

fn geometry(r: &mut Reader<'_>) -> io::Result<Geometry<f64>> {
    let order = r.u8()?;
    r.little = match order {
        0 => false,
        1 => true,
        other => return Err(bad(format!("WKB: bad byte order {other}"))),
    };
    let raw = r.u32()?;
    // ISO Z/M are encoded as 1000/2000/3000 offsets; EWKB sets high bits.
    let iso = raw / 1000;
    let dims = 2
        + usize::from(raw & 0x8000_0000 != 0 || iso == 1 || iso == 3)
        + usize::from(raw & 0x4000_0000 != 0 || iso >= 2);
    if raw & 0x2000_0000 != 0 {
        r.u32()?; // EWKB SRID — the header (GPKG) or schema carries the CRS
    }
    match raw % 1000 {
        1 => Ok(Geometry::Point(Point(r.coord(dims)?))),
        2 => Ok(Geometry::LineString(line_string(r, dims)?)),
        3 => Ok(Geometry::Polygon(polygon(r, dims)?)),
        4 => {
            let n = r.u32()? as usize;
            let mut pts = Vec::with_capacity(n);
            for _ in 0..n {
                match geometry(r)? {
                    Geometry::Point(p) => pts.push(p),
                    other => {
                        return Err(bad(format!(
                            "WKB: multipoint member is {}",
                            wkt_name(&other)
                        )))
                    }
                }
            }
            Ok(Geometry::MultiPoint(MultiPoint(pts)))
        }
        5 => {
            let n = r.u32()? as usize;
            let mut lines = Vec::with_capacity(n);
            for _ in 0..n {
                match geometry(r)? {
                    Geometry::LineString(ls) => lines.push(ls),
                    other => {
                        return Err(bad(format!(
                            "WKB: multilinestring member is {}",
                            wkt_name(&other)
                        )))
                    }
                }
            }
            Ok(Geometry::MultiLineString(MultiLineString(lines)))
        }
        6 => {
            let n = r.u32()? as usize;
            let mut polys = Vec::with_capacity(n);
            for _ in 0..n {
                match geometry(r)? {
                    Geometry::Polygon(p) => polys.push(p),
                    other => {
                        return Err(bad(format!(
                            "WKB: multipolygon member is {}",
                            wkt_name(&other)
                        )))
                    }
                }
            }
            Ok(Geometry::MultiPolygon(MultiPolygon(polys)))
        }
        7 => {
            let n = r.u32()? as usize;
            let mut geoms = Vec::with_capacity(n);
            for _ in 0..n {
                geoms.push(geometry(r)?);
            }
            Ok(Geometry::GeometryCollection(geo::GeometryCollection(geoms)))
        }
        other => Err(bad(format!("WKB: unsupported geometry type {other}"))),
    }
}

fn line_string(r: &mut Reader<'_>, dims: usize) -> io::Result<LineString<f64>> {
    let n = r.u32()? as usize;
    let mut coords = Vec::with_capacity(n);
    for _ in 0..n {
        coords.push(r.coord(dims)?);
    }
    Ok(LineString(coords))
}

fn polygon(r: &mut Reader<'_>, dims: usize) -> io::Result<Polygon<f64>> {
    let n = r.u32()? as usize;
    if n == 0 {
        return Ok(Polygon::new(LineString(vec![]), vec![]));
    }
    let exterior = line_string(r, dims)?;
    let mut interiors = Vec::with_capacity(n - 1);
    for _ in 1..n {
        interiors.push(line_string(r, dims)?);
    }
    Ok(Polygon::new(exterior, interiors))
}

fn wkt_name(g: &Geometry<f64>) -> &'static str {
    relate_geo::wkt_io::geom_type_name(g)
}

#[cfg(test)]
mod tests {
    use super::*;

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

    #[test]
    fn rejects_truncation_and_garbage() {
        assert!(parse_wkb(&[1, 1, 0]).is_err());
        assert!(parse_wkb(&[3, 0, 0, 0, 0]).is_err());
        let mut b = vec![1u8];
        b.extend(99u32.to_le_bytes());
        assert!(parse_wkb(&b).is_err());
    }
}
