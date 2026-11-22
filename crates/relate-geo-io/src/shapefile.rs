//! The Shapefile reader: `.shp` + `.dbf` (+ `.shx`, `.prj`) via the
//! `shapefile` crate, one record at a time.
//!
//! * **CRS** comes from the `.prj` sidecar through
//!   [`relate_geo::crs::crs_from_prj`]: no sidecar is "undeclared"; a
//!   sidecar that cannot be understood is an error naming `--srid`.
//! * **Polygons.** A shapefile polygon is a bag of rings, clockwise for
//!   an exterior and counter-clockwise for a hole, in any order. Each hole
//!   is assigned to the smallest exterior that contains it (not to
//!   "whichever exterior came before it"); one exterior makes a `Polygon`,
//!   several a `MultiPolygon`. Winding is normalised later, at encode time.
//! * **Attributes** keep their DBF types. A `Numeric` field declared with
//!   no decimals is an integer (so an id column reads `5000`, not
//!   `5000.0`); null values are no property.
//! * There is no native feature id.

use geo::coordinate_position::{CoordPos, CoordinatePosition};
use geo::{BoundingRect, Coord, Geometry, LineString, MultiPolygon, Polygon, Rect};
use relate_geo::crs::Crs;
use relate_geo::model::Feature;
use serde_json::{Map, Value};
use shapefile::dbase::{self, FieldValue, Record};
use shapefile::{PolygonRing, Shape, ShapeReader};
use std::collections::HashMap;
use std::fs::File;
use std::io::{self, BufReader, Cursor, Read};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::{
    bad_record, fatal, Column, ColumnType, FeatureIter, FeatureSource, ReadOptions, ReadSeek,
    ReadStats, Schema,
};

/// A file or an in-memory cursor behind the readers, boxed.
type DynReader = Box<dyn ReadSeek>;

/// An opened shapefile: with its attribute table, or (no `.dbf`) shapes
/// alone.
enum Opened {
    Full(Box<shapefile::Reader<DynReader, DynReader>>),
    ShapesOnly(Box<ShapeReader<DynReader>>),
}

/// The shapefile's own files: a `.shp` path (its sidecars found beside
/// it), or the whole set held in memory (see [`ShapefileSource::from_bytes`]).
enum ShpInput {
    Path(PathBuf),
    Bytes {
        shp: Arc<[u8]>,
        shx: Option<Arc<[u8]>>,
        dbf: Option<Arc<[u8]>>,
        prj: Option<Arc<[u8]>>,
    },
}

pub struct ShapefileSource {
    input: ShpInput,
    opts: ReadOptions,
    stats: ReadStats,
    opened: Option<Opened>,
}

/// One DBF field as its header declares it.
struct DbfField {
    name: String,
    ty: dbase::FieldType,
    decimals: u8,
}

impl ShapefileSource {
    pub fn new(path: impl Into<PathBuf>, opts: &ReadOptions) -> Self {
        Self {
            input: ShpInput::Path(path.into()),
            opts: opts.clone(),
            stats: ReadStats::default(),
            opened: None,
        }
    }

    /// A shapefile held in memory (see [`crate::open_bytes`]): the `.shp`
    /// bytes, and its sidecars as named buffers matched on the extension
    /// either case — `.shx` (the index, for the feature count), `.dbf`
    /// (the attributes) and `.prj` (the CRS). Other names are ignored.
    pub fn from_bytes(shp: Vec<u8>, sidecars: Vec<(String, Vec<u8>)>, opts: &ReadOptions) -> Self {
        let take = |ext: &str| {
            sidecars
                .iter()
                .find(|(name, _)| {
                    name.rsplit('.')
                        .next()
                        .is_some_and(|e| e.eq_ignore_ascii_case(ext))
                })
                .map(|(_, bytes)| Arc::from(&bytes[..]))
        };
        Self {
            input: ShpInput::Bytes {
                shp: shp.into(),
                shx: take("shx"),
                dbf: take("dbf"),
                prj: take("prj"),
            },
            opts: opts.clone(),
            stats: ReadStats::default(),
            opened: None,
        }
    }

    /// The `.dbf` attribute table, when the input has one.
    fn dbf(&self) -> io::Result<Option<dbase::Reader<DynReader>>> {
        let cursor = |bytes: &Arc<[u8]>| -> DynReader { Box::new(Cursor::new(bytes.clone())) };
        match &self.input {
            ShpInput::Path(path) => {
                let dbf = sidecar(path, "dbf");
                if !dbf.is_file() {
                    return Ok(None);
                }
                let file = File::open(&dbf)
                    .map_err(|e| fatal(format!("cannot read {}: {e}", dbf.display())))?;
                dbase::Reader::new(Box::new(BufReader::new(file)) as DynReader)
                    .map(Some)
                    .map_err(|e| fatal(format!("cannot read the .dbf: {e}")))
            }
            ShpInput::Bytes { dbf: Some(dbf), .. } => dbase::Reader::new(cursor(dbf))
                .map(Some)
                .map_err(|e| fatal(format!("cannot read the .dbf: {e}"))),
            ShpInput::Bytes { dbf: None, .. } => Ok(None),
        }
    }

    /// The `.shp` shapes, with the `.shx` index when the input has one.
    fn shapes(&self) -> io::Result<ShapeReader<DynReader>> {
        match &self.input {
            ShpInput::Path(path) => {
                let open = |p: &Path| -> io::Result<DynReader> {
                    Ok(Box::new(BufReader::new(File::open(p).map_err(|e| {
                        fatal(format!("cannot read {}: {e}", p.display()))
                    })?)))
                };
                // What `ShapeReader::from_path` does: the `.shx` beside the
                // `.shp`, when there is one, feeds the feature count.
                let shx = path.with_extension("shx");
                let reader = if shx.is_file() {
                    ShapeReader::with_shx(open(path)?, open(&shx)?)
                } else {
                    ShapeReader::new(open(path)?)
                };
                reader.map_err(shape_err)
            }
            ShpInput::Bytes { shp, shx, .. } => {
                let shp: DynReader = Box::new(Cursor::new(shp.clone()));
                let reader = match shx {
                    Some(shx) => ShapeReader::with_shx(shp, Box::new(Cursor::new(shx.clone()))),
                    None => ShapeReader::new(shp),
                };
                reader.map_err(shape_err)
            }
        }
    }

    fn open(&self) -> io::Result<Opened> {
        match self.dbf()? {
            Some(table) => Ok(Opened::Full(Box::new(shapefile::Reader::new(
                self.shapes()?,
                table,
            )))),
            None => Ok(Opened::ShapesOnly(Box::new(self.shapes()?))),
        }
    }

    /// The `.prj` sidecar's CRS: `None` when there is no sidecar, an
    /// error when there is one that cannot be understood.
    fn prj_crs(&self) -> io::Result<Option<Crs>> {
        let found: Option<(String, String)> = match &self.input {
            ShpInput::Path(path) => {
                let prj = sidecar(path, "prj");
                if !prj.is_file() {
                    None
                } else {
                    let text = std::fs::read_to_string(&prj)
                        .map_err(|e| fatal(format!("cannot read {}: {e}", prj.display())))?;
                    Some((prj.display().to_string(), text))
                }
            }
            ShpInput::Bytes { prj, .. } => prj.as_ref().map(|b| {
                (
                    "the .prj sidecar".to_string(),
                    String::from_utf8_lossy(b).into_owned(),
                )
            }),
        };
        let Some((name, text)) = found else {
            return Ok(None);
        };
        relate_geo::crs::crs_from_prj(&text)
            .map(Some)
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, format!("{name}: {e}")))
    }

    /// The DBF field descriptors, in file order.
    fn dbf_fields(&self) -> io::Result<Vec<DbfField>> {
        let (table, decimals) = match &self.input {
            ShpInput::Path(path) => {
                let dbf = sidecar(path, "dbf");
                if !dbf.is_file() {
                    return Ok(Vec::new());
                }
                let file = File::open(&dbf)
                    .map_err(|e| fatal(format!("cannot read {}: {e}", dbf.display())))?;
                let decimals = dbf_decimals(File::open(&dbf)?).unwrap_or_default();
                let table = dbase::Reader::new(Box::new(BufReader::new(file)) as DynReader)
                    .map_err(|e| fatal(format!("cannot read {}: {e}", dbf.display())))?;
                (table, decimals)
            }
            ShpInput::Bytes { dbf: Some(dbf), .. } => {
                let decimals = dbf_decimals(Cursor::new(dbf.clone())).unwrap_or_default();
                let table = dbase::Reader::new(Box::new(Cursor::new(dbf.clone())) as DynReader)
                    .map_err(|e| fatal(format!("cannot read the .dbf: {e}")))?;
                (table, decimals)
            }
            ShpInput::Bytes { dbf: None, .. } => return Ok(Vec::new()),
        };
        Ok(table
            .fields()
            .iter()
            .enumerate()
            .map(|(i, f)| DbfField {
                name: f.name().to_string(),
                ty: f.field_type(),
                decimals: decimals.get(i).copied().unwrap_or(u8::MAX),
            })
            .collect())
    }
}

/// The sidecar of a `.shp` with the same stem, matching the case of the
/// extension on disk (`.dbf` or `.DBF`).
fn sidecar(shp: &Path, ext: &str) -> PathBuf {
    let lower = shp.with_extension(ext);
    if lower.is_file() {
        return lower;
    }
    let upper = shp.with_extension(ext.to_ascii_uppercase());
    if upper.is_file() {
        upper
    } else {
        lower
    }
}

/// The decimal count of each field, read from the DBF header (the dbase
/// crate does not expose it): 32 bytes of file header, then one 32-byte
/// descriptor per field (byte 17 holds the decimals) up to a 0x0D.
fn dbf_decimals(r: impl Read) -> io::Result<Vec<u8>> {
    let mut f = BufReader::new(r);
    let mut header = [0u8; 32];
    f.read_exact(&mut header)?;
    let mut out = Vec::new();
    let mut desc = [0u8; 32];
    // A DBF holds at most 255 fields (2046 in some dialects).
    while out.len() < 4096 {
        if f.read_exact(&mut desc[..1]).is_err() || desc[0] == 0x0D {
            break;
        }
        if f.read_exact(&mut desc[1..]).is_err() {
            break;
        }
        out.push(desc[17]);
    }
    Ok(out)
}

fn shape_err(e: shapefile::Error) -> io::Error {
    fatal(format!("shapefile: {e}"))
}

fn field_type(f: &DbfField) -> Option<ColumnType> {
    use dbase::FieldType as T;
    Some(match f.ty {
        T::Character | T::Memo | T::Date | T::DateTime => ColumnType::String,
        T::Numeric if f.decimals == 0 => ColumnType::Int,
        T::Numeric | T::Float | T::Currency | T::Double => ColumnType::Float,
        T::Integer => ColumnType::Int,
        T::Logical => ColumnType::Bool,
    })
}

/// DBF values keep their types; nulls are no property. `integer` marks a
/// Numeric field declared without decimals.
fn field_value(v: &FieldValue, integer: bool) -> Option<Value> {
    let float = |f: f64| serde_json::Number::from_f64(f).map(Value::Number);
    match v {
        FieldValue::Character(s) => s.clone().map(Value::String),
        FieldValue::Numeric(n) => n.and_then(|n| {
            if integer && n.fract() == 0.0 && n.abs() < 9.0e15 {
                Some(Value::from(n as i64))
            } else {
                float(n)
            }
        }),
        FieldValue::Logical(b) => b.map(Value::Bool),
        FieldValue::Float(f) => f.and_then(|f| float(f64::from(f))),
        FieldValue::Integer(i) => Some(Value::from(*i)),
        FieldValue::Currency(f) | FieldValue::Double(f) => float(*f),
        FieldValue::Memo(s) => Some(Value::String(s.clone())),
        // dbase formats these via FieldValue's Display impl.
        FieldValue::Date(Some(_)) | FieldValue::DateTime(_) => Some(Value::String(v.to_string())),
        FieldValue::Date(None) => None,
    }
}

/// A shape as a geometry; `None` for the null shape.
fn shape_geometry(shape: Shape) -> Result<Option<Geometry<f64>>, String> {
    fn lines<P>(parts: Vec<Vec<P>>) -> Geometry<f64>
    where
        Coord<f64>: From<P>,
    {
        let mut lines: Vec<LineString<f64>> = parts
            .into_iter()
            .map(|p| LineString(p.into_iter().map(Coord::from).collect()))
            .filter(|l| l.0.len() >= 2)
            .collect();
        if lines.len() == 1 {
            Geometry::LineString(lines.remove(0))
        } else {
            Geometry::MultiLineString(geo::MultiLineString(lines))
        }
    }
    fn points<P>(pts: Vec<P>) -> Geometry<f64>
    where
        Coord<f64>: From<P>,
    {
        let mut pts: Vec<geo::Point<f64>> = pts
            .into_iter()
            .map(|p| geo::Point(Coord::from(p)))
            .collect();
        if pts.len() == 1 {
            Geometry::Point(pts.remove(0))
        } else {
            Geometry::MultiPoint(geo::MultiPoint(pts))
        }
    }
    fn rings<P>(rings: Vec<PolygonRing<P>>) -> Vec<Vec<Coord<f64>>>
    where
        Coord<f64>: From<P>,
    {
        rings
            .into_iter()
            .map(|r| r.into_inner().into_iter().map(Coord::from).collect())
            .collect()
    }
    let geom = match shape {
        Shape::NullShape => return Ok(None),
        Shape::Point(p) => Geometry::Point(geo::Point(Coord::from(p))),
        Shape::PointM(p) => Geometry::Point(geo::Point(Coord::from(p))),
        Shape::PointZ(p) => Geometry::Point(geo::Point(Coord::from(p))),
        Shape::Polyline(l) => lines(l.into_inner()),
        Shape::PolylineM(l) => lines(l.into_inner()),
        Shape::PolylineZ(l) => lines(l.into_inner()),
        Shape::Polygon(p) => assemble_rings(rings(p.into_inner())),
        Shape::PolygonM(p) => assemble_rings(rings(p.into_inner())),
        Shape::PolygonZ(p) => assemble_rings(rings(p.into_inner())),
        Shape::Multipoint(m) => points(m.into_inner()),
        Shape::MultipointM(m) => points(m.into_inner()),
        Shape::MultipointZ(m) => points(m.into_inner()),
        Shape::Multipatch(m) => {
            let mut mp = MultiPolygon::<f64>::try_from(m).map_err(|e| e.to_string())?;
            if mp.0.len() == 1 {
                Geometry::Polygon(mp.0.remove(0))
            } else {
                Geometry::MultiPolygon(mp)
            }
        }
    };
    let empty = match &geom {
        Geometry::MultiLineString(m) => m.0.is_empty(),
        Geometry::MultiPoint(m) => m.0.is_empty(),
        Geometry::MultiPolygon(m) => m.0.is_empty(),
        _ => false,
    };
    Ok((!empty).then_some(geom))
}

/// Twice the signed area of a closed ring (positive = counter-clockwise).
fn signed_area2(ring: &[Coord<f64>]) -> f64 {
    ring.windows(2)
        .map(|w| w[0].x * w[1].y - w[1].x * w[0].y)
        .sum()
}

/// Build polygons from a shapefile's bag of rings: clockwise rings are
/// exteriors, counter-clockwise rings are holes, and each hole goes to
/// the smallest exterior that contains it. A hole no exterior contains
/// (or a file with no clockwise ring at all) becomes its own polygon
/// rather than being dropped.
pub fn assemble_rings(rings: Vec<Vec<Coord<f64>>>) -> Geometry<f64> {
    struct Ext {
        poly: Polygon<f64>,
        bbox: Option<Rect<f64>>,
        area: f64,
        holes: Vec<LineString<f64>>,
    }
    let mut exteriors: Vec<Ext> = Vec::new();
    let mut holes: Vec<LineString<f64>> = Vec::new();
    let ext = |ring: Vec<Coord<f64>>, area: f64| {
        let poly = Polygon::new(LineString(ring), vec![]);
        Ext {
            bbox: poly.bounding_rect(),
            poly,
            area: area.abs(),
            holes: Vec::new(),
        }
    };
    for mut ring in rings {
        if ring.len() < 3 {
            continue;
        }
        if ring.first() != ring.last() {
            ring.push(ring[0]);
        }
        let area = signed_area2(&ring);
        if area == 0.0 || !area.is_finite() {
            continue; // a degenerate ring bounds nothing
        }
        if area < 0.0 {
            exteriors.push(ext(ring, area));
        } else {
            holes.push(LineString(ring));
        }
    }
    for hole in holes {
        let hole_box = hole.bounding_rect();
        let home = exteriors
            .iter_mut()
            .filter(|e| match (&e.bbox, &hole_box) {
                (Some(eb), Some(hb)) => {
                    eb.min().x <= hb.min().x
                        && eb.min().y <= hb.min().y
                        && eb.max().x >= hb.max().x
                        && eb.max().y >= hb.max().y
                }
                _ => false,
            })
            .filter(|e| ring_inside(&hole, &e.poly))
            .min_by(|a, b| a.area.total_cmp(&b.area));
        match home {
            Some(e) => e.holes.push(hole),
            // An orphan: keep its area as a polygon of its own.
            None => {
                let area = signed_area2(&hole.0);
                exteriors.push(ext(hole.0, area));
            }
        }
    }
    let mut polys: Vec<Polygon<f64>> = exteriors
        .into_iter()
        .map(|e| {
            let (exterior, _) = e.poly.into_inner();
            Polygon::new(exterior, e.holes)
        })
        .collect();
    if polys.len() == 1 {
        Geometry::Polygon(polys.remove(0))
    } else {
        Geometry::MultiPolygon(MultiPolygon(polys))
    }
}

/// Whether `ring` lies inside `poly` (an exterior without holes): no
/// vertex outside, judged on the first vertex that is not on the
/// boundary.
fn ring_inside(ring: &LineString<f64>, poly: &Polygon<f64>) -> bool {
    for c in &ring.0 {
        match poly.coordinate_position(c) {
            CoordPos::Inside => return true,
            CoordPos::Outside => return false,
            CoordPos::OnBoundary => {}
        }
    }
    // Every vertex is on the boundary (a hole tracing the exterior).
    true
}

impl FeatureSource for ShapefileSource {
    fn schema(&mut self) -> io::Result<Schema> {
        let crs = match &self.opts.assume_crs {
            Some(c) => Some(c.clone()),
            None => self.prj_crs()?,
        };
        let shapes = self.shapes()?;
        let header = shapes.header();
        let (min, max) = (header.bbox.min, header.bbox.max);
        let extent = (min.x.is_finite()
            && min.y.is_finite()
            && max.x.is_finite()
            && max.y.is_finite()
            && min.x <= max.x
            && min.y <= max.y)
            .then(|| Rect::new(Coord { x: min.x, y: min.y }, Coord { x: max.x, y: max.y }));
        let feature_count = shapes.shape_count().ok().map(|n| n as u64);
        let columns = self
            .dbf_fields()?
            .iter()
            .map(|f| Column {
                name: f.name.clone(),
                ty: field_type(f),
            })
            .collect();
        Ok(Schema {
            format: "Shapefile",
            columns,
            crs,
            feature_count,
            extent,
            ..Schema::default()
        })
    }

    fn set_clip(&mut self, clip: Option<Rect<f64>>) {
        self.opts.clip = clip;
    }

    fn set_columns(&mut self, columns: Option<Vec<String>>) {
        self.opts.columns = columns;
    }

    fn features(&mut self) -> io::Result<FeatureIter<'_>> {
        // Which Numeric fields are integers, and which fields are wanted.
        let fields = self.dbf_fields()?;
        let integer: HashMap<String, bool> = fields
            .iter()
            .map(|f| (f.name.clone(), f.decimals == 0))
            .collect();
        let opened = self.open()?;
        self.stats = ReadStats {
            files: 1,
            ..ReadStats::default()
        };
        let Self {
            opts,
            stats,
            opened: slot,
            ..
        } = self;
        type Pair = Result<(Shape, Option<Record>), shapefile::Error>;
        let mut pairs: Box<dyn Iterator<Item = Pair> + '_> = match slot.insert(opened) {
            Opened::Full(reader) => Box::new(
                reader
                    .iter_shapes_and_records()
                    .map(|r| r.map(|(s, rec)| (s, Some(rec)))),
            ),
            Opened::ShapesOnly(reader) => {
                Box::new(reader.iter_shapes().map(|r| r.map(|s| (s, None))))
            }
        };
        let mut done = false;
        Ok(Box::new(std::iter::from_fn(move || loop {
            if done {
                return None;
            }
            let (shape, record) = match pairs.next()? {
                Ok(pair) => pair,
                Err(e) => {
                    // The record stream cannot be trusted past a read
                    // failure (without an index it loses its place).
                    done = true;
                    return Some(Err(fatal(format!(
                        "shapefile record {}: {e}",
                        stats.rows_scanned + 1
                    ))));
                }
            };
            stats.rows_scanned += 1;
            let n = stats.rows_scanned;
            let geometry = match shape_geometry(shape) {
                Ok(Some(g)) => g,
                Ok(None) => {
                    stats.rows_without_geometry += 1;
                    continue;
                }
                Err(e) => return Some(Err(bad_record(format!("shapefile record {n}: {e}")))),
            };
            let mut props = Map::new();
            for (name, value) in record.into_iter().flatten() {
                if !opts.wants(&name) {
                    continue;
                }
                let int = integer.get(&name).copied().unwrap_or(false);
                if let Some(v) = field_value(&value, int) {
                    props.insert(name, v);
                }
            }
            return Some(Ok(Feature {
                key: String::new(),
                geometry,
                props,
            }));
        })))
    }

    fn stats(&self) -> ReadStats {
        self.stats.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use shapefile::dbase::{FieldValue, Record, TableWriterBuilder};

    fn tmp_dir() -> tempfile::TempDir {
        tempfile::tempdir().unwrap()
    }

    const WGS84_PRJ: &str = r#"GEOGCS["GCS_WGS_1984",DATUM["D_WGS_1984",SPHEROID["WGS_1984",6378137.0,298.257223563]],PRIMEM["Greenwich",0.0],UNIT["Degree",0.0174532925199433]]"#;
    const UTM10_PRJ: &str = r#"PROJCS["WGS_1984_UTM_Zone_10N",GEOGCS["GCS_WGS_1984",DATUM["D_WGS_1984",SPHEROID["WGS_1984",6378137.0,298.257223563]],PRIMEM["Greenwich",0.0],UNIT["Degree",0.0174532925199433]],PROJECTION["Transverse_Mercator"],PARAMETER["False_Easting",500000.0],PARAMETER["False_Northing",0.0],PARAMETER["Central_Meridian",-123.0],PARAMETER["Scale_Factor",0.9996],PARAMETER["Latitude_Of_Origin",0.0],UNIT["Meter",1.0]]"#;

    /// A two-record point shapefile with `name` and `pop` DBF fields.
    fn write_fixture(dir: &std::path::Path, prj: Option<&str>) -> PathBuf {
        let path = dir.join("cities.shp");
        let table = TableWriterBuilder::new()
            .add_character_field("name".try_into().unwrap(), 32)
            .add_numeric_field("pop".try_into().unwrap(), 12, 0)
            .add_numeric_field("ratio".try_into().unwrap(), 12, 3);
        let mut writer = shapefile::Writer::from_path(&path, table).unwrap();
        let mut rec1 = Record::default();
        rec1.insert("name".into(), FieldValue::Character(Some("one".into())));
        rec1.insert("pop".into(), FieldValue::Numeric(Some(5000.0)));
        rec1.insert("ratio".into(), FieldValue::Numeric(Some(2.0)));
        writer
            .write_shape_and_record(&shapefile::Point::new(-122.67, 45.52), &rec1)
            .unwrap();
        let mut rec2 = Record::default();
        rec2.insert("name".into(), FieldValue::Character(Some("two".into())));
        rec2.insert("pop".into(), FieldValue::Numeric(None));
        rec2.insert("ratio".into(), FieldValue::Numeric(Some(0.125)));
        writer
            .write_shape_and_record(&shapefile::Point::new(9.0, 9.0), &rec2)
            .unwrap();
        drop(writer);
        if let Some(prj) = prj {
            std::fs::write(dir.join("cities.prj"), prj).unwrap();
        }
        path
    }

    fn rows(src: &mut ShapefileSource) -> Vec<io::Result<Feature>> {
        src.features().unwrap().collect()
    }

    #[test]
    fn reads_points_and_props() {
        let dir = tmp_dir();
        let path = write_fixture(dir.path(), Some(WGS84_PRJ));
        let mut src = ShapefileSource::new(&path, &ReadOptions::default());
        let schema = src.schema().unwrap();
        assert_eq!(schema.crs, Some(Crs::Wgs84));
        assert_eq!(schema.column_names(), ["name", "pop", "ratio"]);
        assert_eq!(schema.columns[1].ty, Some(ColumnType::Int));
        assert_eq!(schema.columns[2].ty, Some(ColumnType::Float));
        assert_eq!(schema.feature_count, Some(2));
        let extent = schema.extent.unwrap();
        assert_eq!((extent.min().x, extent.max().x), (-122.67, 9.0));

        let rows = rows(&mut src);
        assert_eq!(rows.len(), 2);
        let a = rows[0].as_ref().unwrap();
        assert_eq!(a.key, "", "a shapefile has no native id");
        assert_eq!(a.props["name"], "one");
        assert_eq!(
            a.props["pop"],
            json!(5000),
            "a Numeric field without decimals is an integer"
        );
        assert_eq!(a.props["ratio"], json!(2.0));
        assert!(a.props["ratio"].is_f64());
        assert!(matches!(a.geometry, Geometry::Point(_)));
        let b = rows[1].as_ref().unwrap();
        assert!(
            !b.props.contains_key("pop"),
            "a null DBF value is no property"
        );
        assert_eq!(src.stats().rows_scanned, 2);
    }

    /// The review's F-15: the CRS is what the `.prj` says, an Esri UTM
    /// `.prj` is not lon/lat, and an unreadable one is an error.
    #[test]
    fn the_prj_decides_the_crs() {
        let dir = tmp_dir();
        let path = write_fixture(dir.path(), None);
        let schema = |opts: &ReadOptions| ShapefileSource::new(&path, opts).schema();
        assert_eq!(
            schema(&ReadOptions::default()).unwrap().crs,
            None,
            "no .prj: undeclared, not assumed"
        );
        std::fs::write(dir.path().join("cities.prj"), UTM10_PRJ).unwrap();
        let crs = schema(&ReadOptions::default()).unwrap().crs.unwrap();
        assert!(matches!(crs, Crs::Proj(_)), "{crs:?}");
        std::fs::write(dir.path().join("cities.prj"), "LOCAL_CS[\"Site grid\"]").unwrap();
        let err = schema(&ReadOptions::default()).unwrap_err();
        assert!(err.to_string().contains("--srid"), "{err}");
        // With the caller's CRS the sidecar is not consulted.
        let opts = ReadOptions {
            assume_crs: Some(Crs::Epsg(32610)),
            ..Default::default()
        };
        assert_eq!(schema(&opts).unwrap().crs, Some(Crs::Epsg(32610)));
        assert_eq!(rows(&mut ShapefileSource::new(&path, &opts)).len(), 2);
    }

    #[test]
    fn records_stream_one_at_a_time() {
        let dir = tmp_dir();
        let path = dir.path().join("many.shp");
        let table = TableWriterBuilder::new().add_numeric_field("n".try_into().unwrap(), 8, 0);
        let mut writer = shapefile::Writer::from_path(&path, table).unwrap();
        for i in 0..5000 {
            let mut rec = Record::default();
            rec.insert("n".into(), FieldValue::Numeric(Some(f64::from(i))));
            writer
                .write_shape_and_record(&shapefile::Point::new(f64::from(i), 1.0), &rec)
                .unwrap();
        }
        drop(writer);
        let mut src = ShapefileSource::new(&path, &ReadOptions::default());
        {
            let mut it = src.features().unwrap();
            assert_eq!(it.next().unwrap().unwrap().props["n"], json!(0));
            assert_eq!(it.next().unwrap().unwrap().props["n"], json!(1));
        }
        assert_eq!(src.stats().rows_scanned, 2, "nothing was read ahead");
        assert_eq!(src.features().unwrap().count(), 5000);
    }

    fn sq(x0: f64, y0: f64, x1: f64, y1: f64, clockwise: bool) -> Vec<Coord<f64>> {
        let mut r = vec![
            Coord { x: x0, y: y0 },
            Coord { x: x1, y: y0 },
            Coord { x: x1, y: y1 },
            Coord { x: x0, y: y1 },
            Coord { x: x0, y: y0 },
        ];
        if clockwise {
            r.reverse();
        }
        r
    }

    #[test]
    fn holes_go_to_the_exterior_that_contains_them() {
        // Two exteriors, then the hole of the FIRST one: "the last
        // exterior before it" would be the wrong owner.
        let a = sq(0.0, 0.0, 10.0, 10.0, true);
        let b = sq(20.0, 0.0, 30.0, 10.0, true);
        let hole_a = sq(2.0, 2.0, 4.0, 4.0, false);
        let Geometry::MultiPolygon(mp) = assemble_rings(vec![a.clone(), b.clone(), hole_a.clone()])
        else {
            panic!("two exteriors make a MultiPolygon");
        };
        assert_eq!(mp.0.len(), 2);
        assert_eq!(
            mp.0[0].interiors().len(),
            1,
            "the hole belongs to the first"
        );
        assert_eq!(mp.0[1].interiors().len(), 0);

        // A hole listed before its exterior still finds it.
        let Geometry::Polygon(p) = assemble_rings(vec![hole_a.clone(), a.clone()]) else {
            panic!("one exterior makes a Polygon");
        };
        assert_eq!(p.interiors().len(), 1);

        // An island inside a hole: the island's own hole goes to the
        // island (the smallest container), not to the outer ring.
        let island = sq(2.5, 2.5, 3.5, 3.5, true);
        let pond = sq(2.8, 2.8, 3.2, 3.2, false);
        let Geometry::MultiPolygon(mp) = assemble_rings(vec![a, hole_a, island, pond]) else {
            panic!("outer + island");
        };
        assert_eq!(mp.0.len(), 2);
        assert_eq!(mp.0[0].interiors().len(), 1);
        assert_eq!(mp.0[1].interiors().len(), 1);
        assert_eq!(mp.0[1].interiors()[0].0[0], Coord { x: 2.8, y: 2.8 });
    }

    #[test]
    fn odd_ring_sets_lose_nothing() {
        // All counter-clockwise (a file that ignores the winding rule):
        // each ring is kept as a polygon.
        let g = assemble_rings(vec![sq(0.0, 0.0, 1.0, 1.0, false)]);
        assert!(matches!(g, Geometry::Polygon(_)));
        let Geometry::MultiPolygon(mp) = assemble_rings(vec![
            sq(0.0, 0.0, 1.0, 1.0, false),
            sq(5.0, 5.0, 6.0, 6.0, false),
        ]) else {
            panic!("two orphans");
        };
        assert_eq!(mp.0.len(), 2);
        // Degenerate rings bound nothing; an unclosed ring is closed.
        let Geometry::Polygon(p) = assemble_rings(vec![
            vec![Coord { x: 0.0, y: 0.0 }, Coord { x: 1.0, y: 1.0 }],
            vec![
                Coord { x: 0.0, y: 0.0 },
                Coord { x: 0.0, y: 1.0 },
                Coord { x: 1.0, y: 1.0 },
            ],
        ]) else {
            panic!("one polygon");
        };
        assert_eq!(p.exterior().0.len(), 4);
    }

    #[test]
    fn polygon_shapes_read_through_the_ring_assembly() {
        let dir = tmp_dir();
        let path = dir.path().join("poly.shp");
        let mut writer = shapefile::Writer::from_path(&path, TableWriterBuilder::new()).unwrap();
        let pts = |ring: Vec<Coord<f64>>| -> Vec<shapefile::Point> {
            ring.into_iter()
                .map(|c| shapefile::Point::new(c.x, c.y))
                .collect()
        };
        let polygon = shapefile::Polygon::with_rings(vec![
            PolygonRing::Outer(pts(sq(0.0, 0.0, 10.0, 10.0, true))),
            PolygonRing::Outer(pts(sq(20.0, 0.0, 30.0, 10.0, true))),
            PolygonRing::Inner(pts(sq(2.0, 2.0, 4.0, 4.0, false))),
        ]);
        writer
            .write_shape_and_record(&polygon, &Record::default())
            .unwrap();
        let single = shapefile::Polygon::new(PolygonRing::Outer(pts(sq(0.0, 0.0, 1.0, 1.0, true))));
        writer
            .write_shape_and_record(&single, &Record::default())
            .unwrap();
        drop(writer);

        let mut src = ShapefileSource::new(&path, &ReadOptions::default());
        let rows = rows(&mut src);
        assert_eq!(rows.len(), 2);
        let Geometry::MultiPolygon(mp) = &rows[0].as_ref().unwrap().geometry else {
            panic!("two exteriors");
        };
        assert_eq!(mp.0[0].interiors().len(), 1);
        assert_eq!(mp.0[1].interiors().len(), 0);
        assert!(
            matches!(rows[1].as_ref().unwrap().geometry, Geometry::Polygon(_)),
            "a single ring is a Polygon, not a MultiPolygon of one"
        );
    }

    #[test]
    fn a_shapefile_without_a_dbf_still_reads() {
        let dir = tmp_dir();
        let path = write_fixture(dir.path(), None);
        std::fs::remove_file(dir.path().join("cities.dbf")).unwrap();
        let mut src = ShapefileSource::new(&path, &ReadOptions::default());
        assert!(src.schema().unwrap().columns.is_empty());
        let rows = rows(&mut src);
        assert_eq!(rows.len(), 2);
        assert!(rows[0].as_ref().unwrap().props.is_empty());
    }
}
