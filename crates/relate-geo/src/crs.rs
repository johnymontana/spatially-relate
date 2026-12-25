//! CRS handling (plan §5 `crs`): everything stored is WGS 84 (SRID 4326,
//! lon/lat order); the importer reprojects on the way in and records the
//! source CRS as `sourceSrid` metadata, never as stored coordinates.
//!
//! Reprojection uses `proj4rs` with `crs-definitions` EPSG → proj4 strings,
//! and `proj4wkt` to read a `.prj` that carries no authority code. Datum
//! grid shifts are out of scope (the pure-Rust price; the optional Python
//! package covers PROJ-grade work).

use geo::{Coord, Geometry};

use crate::error::{Error, Result};

/// The one stored SRID.
pub const WGS84: i64 = 4326;

/// A source coordinate reference system.
#[derive(Debug, Clone, PartialEq)]
pub enum Crs {
    /// WGS 84 lon/lat: nothing to do.
    Wgs84,
    /// An EPSG code from the embedded table.
    Epsg(i64),
    /// A proj string (what a `.prj` without an authority code becomes).
    Proj(String),
}

impl Crs {
    /// The CRS a flag or a format's declared EPSG code names; `None`, `0`
    /// and `4326` are WGS 84.
    pub fn from_epsg(code: Option<i64>) -> Self {
        match code {
            None | Some(0) | Some(WGS84) => Self::Wgs84,
            Some(c) => Self::Epsg(c),
        }
    }

    /// The EPSG code, when the CRS is known by one.
    pub fn epsg(&self) -> Option<i64> {
        match self {
            Self::Wgs84 => Some(WGS84),
            Self::Epsg(c) => Some(*c),
            Self::Proj(_) => None,
        }
    }

    /// A short label for messages.
    pub fn label(&self) -> String {
        match self {
            Self::Wgs84 => "EPSG:4326".into(),
            Self::Epsg(c) => format!("EPSG:{c}"),
            Self::Proj(p) => p.clone(),
        }
    }
}

/// A reusable transformation from one source CRS to WGS 84. Build it once
/// per import; building the projection per feature is what made
/// reprojection slow.
pub struct Transformer {
    #[cfg(feature = "proj")]
    label: String,
    #[cfg(feature = "proj")]
    inner: Option<ProjPair>,
}

#[cfg(feature = "proj")]
struct ProjPair {
    from: proj4rs::Proj,
    to: proj4rs::Proj,
    /// The source is geographic (degrees on file, radians inside proj4rs).
    geographic: bool,
}

#[cfg(feature = "proj")]
fn projection_definition(code: u16) -> Option<&'static str> {
    static DEFINITIONS: &[(u16, &str)] = include!(concat!(env!("OUT_DIR"), "/epsg.rs"));
    let i = DEFINITIONS
        .binary_search_by_key(&code, |entry| entry.0)
        .ok()?;
    Some(DEFINITIONS[i].1)
}

#[cfg(all(test, feature = "proj"))]
#[test]
fn embedded_table_matches_the_full_epsg_domain() {
    for code in u16::MIN..=u16::MAX {
        assert_eq!(
            projection_definition(code),
            crs_definitions::from_code(code).map(|d| d.proj4),
            "EPSG:{code}"
        );
    }
}

impl Transformer {
    /// The transformer for `crs`.
    #[cfg(feature = "proj")]
    pub fn new(crs: &Crs) -> Result<Self> {
        let label = crs.label();
        let def = match crs {
            Crs::Wgs84 => {
                return Ok(Self { label, inner: None });
            }
            Crs::Epsg(epsg) => {
                let code = u16::try_from(*epsg).map_err(|_| {
                    Error::Crs(format!("EPSG:{epsg} is out of the CRS table's range"))
                })?;
                projection_definition(code)
                    .ok_or_else(|| {
                        Error::Crs(format!("EPSG:{epsg} is not in the embedded CRS table"))
                    })?
                    .to_string()
            }
            Crs::Proj(p) => p.clone(),
        };
        let from = proj4rs::Proj::from_proj_string(&def)
            .map_err(|e| Error::Crs(format!("{label}: {e:?}")))?;
        let to = proj4rs::Proj::from_proj_string("+proj=longlat +datum=WGS84 +no_defs")
            .map_err(|e| Error::Crs(format!("EPSG:4326: {e:?}")))?;
        let geographic = from.is_latlong();
        Ok(Self {
            label,
            inner: Some(ProjPair {
                from,
                to,
                geographic,
            }),
        })
    }

    /// Without the `proj` feature only WGS 84 passes through.
    #[cfg(not(feature = "proj"))]
    pub fn new(crs: &Crs) -> Result<Self> {
        match crs {
            Crs::Wgs84 => Ok(Self {}),
            other => Err(Error::Crs(format!(
                "{}: this build has no reprojection support (feature 'proj')",
                other.label()
            ))),
        }
    }

    /// Whether the source is already WGS 84.
    pub fn is_identity(&self) -> bool {
        #[cfg(feature = "proj")]
        {
            self.inner.is_none()
        }
        #[cfg(not(feature = "proj"))]
        {
            true
        }
    }

    /// One source coordinate to WGS 84 lon/lat degrees.
    pub fn coord(&self, c: Coord<f64>) -> Result<Coord<f64>> {
        #[cfg(feature = "proj")]
        if let Some(pair) = &self.inner {
            // proj4rs works in radians for geographic systems on both
            // sides. A geographic source (NAD83, say) arrives in degrees
            // and must be converted first; feeding it degrees is what
            // sent Portland to latitude 2608.
            let mut p = if pair.geographic {
                (c.x.to_radians(), c.y.to_radians())
            } else {
                (c.x, c.y)
            };
            proj4rs::transform::transform(&pair.from, &pair.to, &mut p)
                .map_err(|e| Error::Crs(format!("{}: {e:?}", self.label)))?;
            return Ok(Coord {
                x: p.0.to_degrees(),
                y: p.1.to_degrees(),
            });
        }
        Ok(c)
    }

    /// A geometry to WGS 84.
    pub fn to_wgs84(&self, geom: &Geometry<f64>) -> Result<Geometry<f64>> {
        if self.is_identity() {
            return Ok(geom.clone());
        }
        let mut out = geom.clone();
        map_coords(&mut out, &mut |c| self.coord(c))?;
        Ok(out)
    }

    /// The source-CRS bounding box of a WGS 84 rectangle, for a cheap
    /// pre-filter before reprojection: its edges are densified and sent
    /// through the inverse transformation. `None` when any point fails
    /// to invert (then the caller skips the pre-filter). The exact clip
    /// test always runs on reprojected coordinates.
    pub fn rect_from_wgs84(&self, rect: &geo::Rect<f64>) -> Option<geo::Rect<f64>> {
        if self.is_identity() {
            return Some(*rect);
        }
        #[cfg(feature = "proj")]
        {
            let pair = self.inner.as_ref()?;
            const STEPS: usize = 16;
            let (min, max) = (rect.min(), rect.max());
            let mut xs = (f64::INFINITY, f64::NEG_INFINITY);
            let mut ys = (f64::INFINITY, f64::NEG_INFINITY);
            for i in 0..=STEPS {
                let t = i as f64 / STEPS as f64;
                let lon = min.x + (max.x - min.x) * t;
                let lat = min.y + (max.y - min.y) * t;
                for (x, y) in [(lon, min.y), (lon, max.y), (min.x, lat), (max.x, lat)] {
                    let mut p = (x.to_radians(), y.to_radians());
                    proj4rs::transform::transform(&pair.to, &pair.from, &mut p).ok()?;
                    let (px, py) = if pair.geographic {
                        (p.0.to_degrees(), p.1.to_degrees())
                    } else {
                        p
                    };
                    if !px.is_finite() || !py.is_finite() {
                        return None;
                    }
                    xs = (xs.0.min(px), xs.1.max(px));
                    ys = (ys.0.min(py), ys.1.max(py));
                }
            }
            // A small margin: the densified edge is not the true extreme.
            let (mx, my) = ((xs.1 - xs.0) * 0.01, (ys.1 - ys.0) * 0.01);
            Some(geo::Rect::new(
                Coord {
                    x: xs.0 - mx,
                    y: ys.0 - my,
                },
                Coord {
                    x: xs.1 + mx,
                    y: ys.1 + my,
                },
            ))
        }
        #[cfg(not(feature = "proj"))]
        {
            None
        }
    }
}

/// Reproject a geometry from `source_epsg` to WGS 84. Identity for 4326
/// (and for `None`, which asserts the source is already lon/lat). A
/// convenience over [`Transformer`]; importers build the transformer once.
pub fn to_wgs84(geom: &Geometry<f64>, source_epsg: Option<i64>) -> Result<Geometry<f64>> {
    Transformer::new(&Crs::from_epsg(source_epsg))?.to_wgs84(geom)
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

/// Read a `.prj` (WKT1) file into a [`Crs`], structurally:
///
/// 1. An `AUTHORITY["EPSG","<code>"]` for the whole CRS (the last one in
///    the text) wins.
/// 2. Otherwise the top-level keyword decides. `PROJCS` is a projected
///    system and is converted to a proj string; it is never mistaken for
///    its underlying datum (the earlier substring sniffing read every
///    `WGS_1984_UTM_Zone_*` file as plain lon/lat). `GEOGCS` is matched
///    against the common datums.
/// 3. Anything else is an error that tells the user to pass `--srid`. An
///    unrecognised `.prj` is never treated as lon/lat.
pub fn crs_from_prj(prj: &str) -> Result<Crs> {
    let text = prj.trim();
    let upper = text.to_uppercase();
    let unknown = || {
        Error::Crs(
            "the .prj file is not a recognised coordinate system; pass --srid <EPSG code>".into(),
        )
    };
    // The CRS's own authority is the last AUTHORITY clause, directly
    // before the closing brackets.
    if let Some(code) = trailing_epsg(&upper) {
        return Ok(Crs::from_epsg(Some(code)));
    }
    let keyword: String = upper
        .chars()
        .take_while(|c| c.is_ascii_alphabetic() || *c == '_')
        .collect();
    match keyword.as_str() {
        "GEOGCS" | "GEOGCRS" => {
            let has = |n: &str| upper.contains(n);
            if has("WGS_1984") || has("WGS 84") || has("WGS84") {
                Ok(Crs::Wgs84)
            } else if has("NAD_1983") || has("NAD83") || has("NORTH_AMERICAN_1983") {
                Ok(Crs::Epsg(4269))
            } else if has("NAD_1927") || has("NAD27") || has("NORTH_AMERICAN_1927") {
                Ok(Crs::Epsg(4267))
            } else if has("ETRS_1989") || has("ETRS89") {
                Ok(Crs::Epsg(4258))
            } else if has("GDA_1994") || has("GDA94") {
                Ok(Crs::Epsg(4283))
            } else {
                proj_from_wkt(text).ok_or_else(unknown)
            }
        }
        "PROJCS" | "PROJCRS" => {
            if upper.contains("MERCATOR_AUXILIARY_SPHERE")
                || upper.contains("PSEUDO-MERCATOR")
                || upper.contains("PSEUDO_MERCATOR")
                || upper.contains("WEB_MERCATOR")
            {
                return Ok(Crs::Epsg(3857));
            }
            proj_from_wkt(text).ok_or_else(unknown)
        }
        _ => Err(unknown()),
    }
}

/// The EPSG code of a trailing `AUTHORITY["EPSG","n"]]` clause.
fn trailing_epsg(upper: &str) -> Option<i64> {
    let compact: String = upper.chars().filter(|c| !c.is_whitespace()).collect();
    let rest = compact.strip_suffix("]]")?;
    let start = rest.rfind("AUTHORITY[\"EPSG\",")?;
    let tail = &rest[start + "AUTHORITY[\"EPSG\",".len()..];
    let digits = tail.trim_matches('"');
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    digits.parse().ok()
}

#[cfg(feature = "proj")]
fn proj_from_wkt(wkt: &str) -> Option<Crs> {
    let proj = proj4wkt::wkt_to_projstring(wkt).ok()?;
    // Only accept what proj4rs can actually build.
    proj4rs::Proj::from_proj_string(&proj).ok()?;
    Some(Crs::Proj(proj))
}

#[cfg(not(feature = "proj"))]
fn proj_from_wkt(_wkt: &str) -> Option<Crs> {
    None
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

    fn point(g: Geometry<f64>) -> geo::Point<f64> {
        let geo::Geometry::Point(p) = g else {
            panic!("point expected");
        };
        p
    }

    /// The review's F-14: NAD83 lon/lat is degrees, and must come out
    /// within a couple of metres of where it went in.
    #[cfg(feature = "proj")]
    #[test]
    fn geographic_sources_are_degrees() {
        let g = parse("POINT(-122.6765 45.5231)").unwrap();
        for epsg in [4269, 4258] {
            let p = point(to_wgs84(&g, Some(epsg)).unwrap());
            assert!((p.x() + 122.6765).abs() < 1e-4, "EPSG:{epsg}: {p:?}");
            assert!((p.y() - 45.5231).abs() < 1e-4, "EPSG:{epsg}: {p:?}");
        }
    }

    #[cfg(feature = "proj")]
    #[test]
    fn utm_known_point() {
        // Portland in UTM zone 10N, computed independently: the central
        // meridian is -123°, so the point lies ~25 km east of 500 km.
        let t = Transformer::new(&Crs::Epsg(32610)).unwrap();
        let c = t
            .coord(Coord {
                x: 525_260.0,
                y: 5_041_100.0,
            })
            .unwrap();
        assert!((c.x + 122.6765).abs() < 0.01, "{c:?}");
        assert!((c.y - 45.5231).abs() < 0.01, "{c:?}");
    }

    #[test]
    fn prj_authority_wins() {
        let prj = r#"PROJCS["NAD83 / UTM zone 10N",GEOGCS["NAD83",DATUM["North_American_Datum_1983",SPHEROID["GRS 1980",6378137,298.257222101,AUTHORITY["EPSG","7019"]],AUTHORITY["EPSG","6269"]],PRIMEM["Greenwich",0],UNIT["degree",0.0174532925199433],AUTHORITY["EPSG","4269"]],PROJECTION["Transverse_Mercator"],PARAMETER["latitude_of_origin",0],PARAMETER["central_meridian",-123],PARAMETER["scale_factor",0.9996],PARAMETER["false_easting",500000],PARAMETER["false_northing",0],UNIT["metre",1],AUTHORITY["EPSG","26910"]]"#;
        assert_eq!(crs_from_prj(prj).unwrap(), Crs::Epsg(26910));
    }

    #[test]
    fn prj_geographic_datums() {
        assert_eq!(
            crs_from_prj(r#"GEOGCS["GCS_WGS_1984",DATUM["D_WGS_1984",SPHEROID["WGS_1984",6378137.0,298.257223563]],PRIMEM["Greenwich",0.0],UNIT["Degree",0.0174532925199433]]"#).unwrap(),
            Crs::Wgs84
        );
        assert_eq!(
            crs_from_prj(r#"GEOGCS["GCS_North_American_1983",DATUM["D_North_American_1983",SPHEROID["GRS_1980",6378137.0,298.257222101]],PRIMEM["Greenwich",0.0],UNIT["Degree",0.0174532925199433]]"#).unwrap(),
            Crs::Epsg(4269)
        );
        assert_eq!(
            crs_from_prj(
                r#"PROJCS["WGS_1984_Web_Mercator_Auxiliary_Sphere",GEOGCS["GCS_WGS_1984"]]"#
            )
            .unwrap(),
            Crs::Epsg(3857)
        );
    }

    /// The review's F-15: an Esri UTM `.prj` names WGS 1984 as its datum
    /// and must not be read as lon/lat.
    #[cfg(feature = "proj")]
    #[test]
    fn prj_projected_systems_are_not_their_datum() {
        let utm = r#"PROJCS["WGS_1984_UTM_Zone_10N",GEOGCS["GCS_WGS_1984",DATUM["D_WGS_1984",SPHEROID["WGS_1984",6378137.0,298.257223563]],PRIMEM["Greenwich",0.0],UNIT["Degree",0.0174532925199433]],PROJECTION["Transverse_Mercator"],PARAMETER["False_Easting",500000.0],PARAMETER["False_Northing",0.0],PARAMETER["Central_Meridian",-123.0],PARAMETER["Scale_Factor",0.9996],PARAMETER["Latitude_Of_Origin",0.0],UNIT["Meter",1.0]]"#;
        let crs = crs_from_prj(utm).unwrap();
        assert!(matches!(crs, Crs::Proj(_)), "{crs:?}");
        let via_prj = Transformer::new(&crs).unwrap();
        let via_epsg = Transformer::new(&Crs::Epsg(32610)).unwrap();
        let xy = Coord {
            x: 525_260.0,
            y: 5_041_100.0,
        };
        let (a, b) = (via_prj.coord(xy).unwrap(), via_epsg.coord(xy).unwrap());
        assert!(
            (a.x - b.x).abs() < 1e-6 && (a.y - b.y).abs() < 1e-6,
            "{a:?} vs {b:?}"
        );

        // Oregon North State Plane in international feet (EPSG:2269).
        let spcs = r#"PROJCS["NAD_1983_StatePlane_Oregon_North_FIPS_3601_Feet_Intl",GEOGCS["GCS_North_American_1983",DATUM["D_North_American_1983",SPHEROID["GRS_1980",6378137.0,298.257222101]],PRIMEM["Greenwich",0.0],UNIT["Degree",0.0174532925199433]],PROJECTION["Lambert_Conformal_Conic"],PARAMETER["False_Easting",8202099.737532808],PARAMETER["False_Northing",0.0],PARAMETER["Central_Meridian",-120.5],PARAMETER["Standard_Parallel_1",44.33333333333334],PARAMETER["Standard_Parallel_2",46.0],PARAMETER["Latitude_Of_Origin",43.66666666666666],UNIT["Foot",0.3048]]"#;
        let crs = crs_from_prj(spcs).unwrap();
        assert!(matches!(crs, Crs::Proj(_)), "{crs:?}");
        let via_prj = Transformer::new(&crs).unwrap();
        let via_epsg = Transformer::new(&Crs::Epsg(2269)).unwrap();
        let xy = Coord {
            x: 7_645_000.0,
            y: 683_000.0,
        };
        let (a, b) = (via_prj.coord(xy).unwrap(), via_epsg.coord(xy).unwrap());
        assert!(
            (a.x - b.x).abs() < 1e-5 && (a.y - b.y).abs() < 1e-5,
            "{a:?} vs {b:?}"
        );
        // And it lands in Oregon, not at the origin.
        assert!(
            a.x < -121.0 && a.x > -124.5 && a.y > 44.0 && a.y < 46.5,
            "{a:?}"
        );
    }

    #[test]
    fn an_unknown_prj_refuses() {
        let err = crs_from_prj("LOCAL_CS[\"Arbitrary\"]").unwrap_err();
        assert!(err.to_string().contains("--srid"), "{err}");
        assert!(crs_from_prj("").is_err());
    }

    #[cfg(feature = "proj")]
    #[test]
    fn a_wgs84_box_maps_into_the_source_crs() {
        let t = Transformer::new(&Crs::Epsg(32610)).unwrap();
        let rect = geo::Rect::new(
            Coord {
                x: -122.70,
                y: 45.50,
            },
            Coord {
                x: -122.64,
                y: 45.54,
            },
        );
        let src = t.rect_from_wgs84(&rect).unwrap();
        // The Portland test point (in UTM metres) is inside it.
        assert!(
            src.min().x < 525_260.0 && src.max().x > 525_260.0,
            "{src:?}"
        );
        assert!(
            src.min().y < 5_041_100.0 && src.max().y > 5_041_100.0,
            "{src:?}"
        );
        // Identity for WGS 84 itself.
        let id = Transformer::new(&Crs::Wgs84).unwrap();
        assert_eq!(id.rect_from_wgs84(&rect).unwrap(), rect);
    }

    #[test]
    fn utm_zones() {
        assert_eq!(utm_epsg(-122.67, 45.52), 32610); // Portland
        assert_eq!(utm_epsg(151.2, -33.86), 32756); // Sydney
    }
}
