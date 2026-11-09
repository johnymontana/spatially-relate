//! CRS handling (plan §5 `crs`): everything stored is WGS 84 (SRID 4326,
//! lon/lat order); the importer reprojects on the way in and records the
//! source CRS as `sourceSrid` metadata, never as stored coordinates.
//!
//! Reprojection uses `proj4rs` with `crs-definitions` EPSG → proj4 strings.
//! Datum grid shifts are out of scope (the pure-Rust price; the optional
//! Python package covers PROJ-grade work).

use geo::{Coord, Geometry};

use crate::error::{Error, Result};

/// The one stored SRID.
pub const WGS84: i64 = 4326;

/// Reproject a geometry from `source_epsg` to WGS 84. Identity for 4326
/// (and for `None`, which asserts the source is already lon/lat).
#[cfg(feature = "proj")]
pub fn to_wgs84(geom: &Geometry<f64>, source_epsg: Option<i64>) -> Result<Geometry<f64>> {
    let Some(epsg) = source_epsg else {
        return Ok(geom.clone());
    };
    if epsg == WGS84 || epsg == 0 {
        return Ok(geom.clone());
    }
    let code = u16::try_from(epsg)
        .map_err(|_| Error::Crs(format!("EPSG:{epsg} is out of the CRS table's range")))?;
    let def = crs_definitions::from_code(code)
        .ok_or_else(|| Error::Crs(format!("EPSG:{epsg} is not in the embedded CRS table")))?;
    let from = proj4rs::Proj::from_proj_string(def.proj4)
        .map_err(|e| Error::Crs(format!("EPSG:{epsg}: {e:?}")))?;
    let to = proj4rs::Proj::from_proj_string("+proj=longlat +datum=WGS84 +no_defs")
        .map_err(|e| Error::Crs(format!("EPSG:4326: {e:?}")))?;
    let mut out = geom.clone();
    map_coords(&mut out, &mut |c| {
        let mut p = (c.x, c.y);
        proj4rs::transform::transform(&from, &to, &mut p)
            .map_err(|e| Error::Crs(format!("EPSG:{epsg}: {e:?}")))?;
        Ok(Coord {
            x: p.0.to_degrees(),
            y: p.1.to_degrees(),
        })
    })?;
    Ok(out)
}

/// Without the `proj` feature only 4326 passes through.
#[cfg(not(feature = "proj"))]
pub fn to_wgs84(geom: &Geometry<f64>, source_epsg: Option<i64>) -> Result<Geometry<f64>> {
    match source_epsg {
        None | Some(WGS84) | Some(0) => Ok(geom.clone()),
        Some(epsg) => Err(Error::Crs(format!(
            "EPSG:{epsg}: this build has no reprojection support (feature 'proj')"
        ))),
    }
}

/// Apply `f` to every coordinate of a geometry.
pub fn map_coords<F>(geom: &mut Geometry<f64>, f: &mut F) -> Result<()>
where
    F: FnMut(Coord<f64>) -> Result<Coord<f64>>,
{
    use geo::Geometry::*;

    fn map_ls<F>(ls: &mut geo::LineString<f64>, f: &mut F) -> Result<()>
    where
        F: FnMut(Coord<f64>) -> Result<Coord<f64>>,
    {
        for c in &mut ls.0 {
            *c = f(*c)?;
        }
        Ok(())
    }

    fn map_poly<F>(p: &mut geo::Polygon<f64>, f: &mut F) -> Result<()>
    where
        F: FnMut(Coord<f64>) -> Result<Coord<f64>>,
    {
        let mut err = None;
        p.exterior_mut(|ls| {
            if let Err(e) = map_ls(ls, f) {
                err = Some(e);
            }
        });
        if let Some(e) = err {
            return Err(e);
        }
        p.interiors_mut(|rings| {
            for ls in rings.iter_mut() {
                if let Err(e) = map_ls(ls, f) {
                    err = Some(e);
                    return;
                }
            }
        });
        if let Some(e) = err {
            return Err(e);
        }
        Ok(())
    }

    match geom {
        Point(p) => *p = geo::Point(f(p.0)?),
        LineString(ls) => map_ls(ls, f)?,
        Polygon(p) => map_poly(p, f)?,
        MultiPoint(mp) => {
            for p in &mut mp.0 {
                *p = geo::Point(f(p.0)?);
            }
        }
        MultiLineString(mls) => {
            for ls in &mut mls.0 {
                map_ls(ls, f)?;
            }
        }
        MultiPolygon(mp) => {
            for p in &mut mp.0 {
                map_poly(p, f)?;
            }
        }
        GeometryCollection(gc) => {
            for g in &mut gc.0 {
                map_coords(g, f)?;
            }
        }
        Rect(r) => {
            let mut g = Polygon(r.to_polygon());
            map_coords(&mut g, f)?;
            *geom = g;
        }
        Triangle(t) => {
            let mut g = Polygon(t.to_polygon());
            map_coords(&mut g, f)?;
            *geom = g;
        }
        Line(l) => {
            l.start = f(l.start)?;
            l.end = f(l.end)?;
        }
    }
    Ok(())
}

/// Best-effort `.prj` (WKT1) → EPSG heuristic (plan §5): substring rules
/// for the common cases, otherwise a refusal that names the file.
pub fn epsg_from_prj(prj: &str) -> Result<i64> {
    let s = prj.to_uppercase();
    if s.contains("WGS_1984") || s.contains("WGS 84") || s.contains("WGS84") {
        return Ok(4326);
    }
    if s.contains("WEB_MERCATOR")
        || s.contains("PSEUDO-MERCATOR")
        || s.contains("PSEUDO_MERCATOR")
        || s.contains("MERCATOR_AUXILIARY_SPHERE")
    {
        return Ok(3857);
    }
    if s.contains("NAD_1983") || s.contains("NAD83") {
        return Ok(4269);
    }
    if s.contains("NAD_1927") || s.contains("NAD27") {
        return Ok(4267);
    }
    if s.contains("OSGB") || s.contains("BRITISH_NATIONAL_GRID") {
        return Ok(27700);
    }
    if s.contains("ETRS89") {
        return Ok(4258);
    }
    Err(Error::Crs(
        "cannot guess an EPSG code from this .prj; pass --srid".into(),
    ))
}

/// The UTM zone EPSG covering a lon/lat point (326xx north / 327xx south).
pub fn utm_epsg(lon: f64, lat: f64) -> i64 {
    let zone = ((lon + 180.0) / 6.0).floor() as i64 + 1;
    let zone = zone.clamp(1, 60);
    if lat >= 0.0 {
        32600 + zone
    } else {
        32700 + zone
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wkt_io::parse;

    #[test]
    fn wgs84_is_identity() {
        let g = parse("POINT(1 2)").unwrap();
        assert_eq!(to_wgs84(&g, Some(4326)).unwrap(), g);
        assert_eq!(to_wgs84(&g, None).unwrap(), g);
    }

    #[cfg(feature = "proj")]
    #[test]
    fn web_mercator_round_trips() {
        // EPSG:3857 origin-ish: (0, 0) ↔ lon/lat (0, 0).
        let g = parse("POINT(0 0)").unwrap();
        let out = to_wgs84(&g, Some(3857)).unwrap();
        let geo::Geometry::Point(p) = out else {
            panic!("point expected");
        };
        assert!(p.x().abs() < 1e-9 && p.y().abs() < 1e-9);
    }

    #[cfg(feature = "proj")]
    #[test]
    fn web_mercator_known_point() {
        // Portland, OR in EPSG:3857 metres.
        let lon = -122.6765f64;
        let lat = 45.5231f64;
        let x = lon.to_radians() * 6_378_137.0;
        let y = lat.to_radians().tan().asinh() * 6_378_137.0;
        let g = parse(&format!("POINT({x} {y})")).unwrap();
        let out = to_wgs84(&g, Some(3857)).unwrap();
        let geo::Geometry::Point(p) = out else {
            panic!("point expected");
        };
        assert!((p.x() - lon).abs() < 1e-4, "{} vs {lon}", p.x());
        assert!((p.y() - lat).abs() < 1e-4, "{} vs {lat}", p.y());
    }

    #[test]
    fn prj_sniffing() {
        assert_eq!(
            epsg_from_prj(r#"GEOGCS["GCS_WGS_1984",DATUM["D_WGS_1984"]]"#).unwrap(),
            4326
        );
        assert_eq!(
            epsg_from_prj(r#"PROJCS["WGS_84_Pseudo_Mercator"]"#).unwrap(),
            3857
        );
        assert!(epsg_from_prj("GEOGCS[\"GCS_Airy_1830\"]").is_err());
    }

    #[test]
    fn utm_zones() {
        assert_eq!(utm_epsg(-122.67, 45.52), 32610); // Portland
        assert_eq!(utm_epsg(151.2, -33.86), 32756); // Sydney
    }
}
