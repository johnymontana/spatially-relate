//! The CSV reader: one geometry column as WKT, or a lon/lat column pair.
//! Header sniffing covers the everyday spellings (`wkt`/`geom`/`geometry`;
//! `lon`/`lng`/`longitude`/`x` + `lat`/`latitude`/`y`);
//! [`ReadOptions::wkt_column`], `lon_column` and `lat_column` override.
//!
//! Typing is per value and conservative: a cell is a number only when its
//! text round-trips exactly, so `02134`, `1e3`, `+5`, ` 7` and `1.50` stay
//! strings while `7`, `-3.5` and `1.0` are numbers. A type override
//! ([`ReadOptions::types`]) forces a column. The geometry columns are not
//! properties; empty cells are no property at all. A CSV declares no CRS.

use geo::{Coord, Geometry, Point, Rect};
use relate_geo::model::Feature;
use relate_geo::wkt_io;
use serde_json::{Map, Value};
use std::io::{self, BufRead};

use crate::{
    bad_record, Column, ColumnType, FeatureIter, FeatureSource, Input, ReadOptions, ReadStats,
    Schema,
};

const WKT_NAMES: &[&str] = &["wkt", "geom", "geometry", "the_geom"];
const LON_NAMES: &[&str] = &["lon", "lng", "longitude", "x", "long"];
const LAT_NAMES: &[&str] = &["lat", "latitude", "y"];

/// Which columns carry the geometry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GeomColumns {
    Wkt(usize),
    LonLat { lon: usize, lat: usize },
}

pub struct CsvSource {
    input: Input,
    opts: ReadOptions,
    stats: ReadStats,
}

/// The csv reader over a boxed input (file or in-memory buffer).
type CsvReader = csv::Reader<Box<dyn BufRead>>;

impl CsvSource {
    pub fn new(path: impl Into<std::path::PathBuf>, opts: &ReadOptions) -> Self {
        Self {
            input: Input::Path(path.into()),
            opts: opts.clone(),
            stats: ReadStats::default(),
        }
    }

    /// A CSV document held in memory (see [`crate::open_bytes`]).
    pub fn from_bytes(bytes: Vec<u8>, opts: &ReadOptions) -> Self {
        Self {
            input: Input::Bytes(bytes.into()),
            opts: opts.clone(),
            stats: ReadStats::default(),
        }
    }

    fn reader(&self) -> io::Result<(CsvReader, Vec<String>)> {
        let mut rdr = csv::Reader::from_reader(self.input.reader()?);
        let mut headers: Vec<String> = rdr
            .headers()
            .map_err(csv_err)?
            .iter()
            .map(|s| s.to_string())
            .collect();
        if let Some(first) = headers.first_mut() {
            if let Some(stripped) = first.strip_prefix('\u{feff}') {
                *first = stripped.to_string();
            }
        }
        Ok((rdr, headers))
    }

    /// Resolve the geometry columns from the options or header sniffing.
    fn columns(&self, headers: &[String]) -> io::Result<GeomColumns> {
        let exact = |name: &str| headers.iter().position(|h| h == name);
        let find = |names: &[&str]| {
            headers
                .iter()
                .position(|h| names.iter().any(|n| h.eq_ignore_ascii_case(n)))
        };
        let missing = |flag: &str, c: &str| {
            invalid(format!(
                "{flag} '{c}' is not a column of the CSV (columns: {})",
                headers.join(", ")
            ))
        };
        if let Some(c) = &self.opts.wkt_column {
            return exact(c)
                .map(GeomColumns::Wkt)
                .ok_or_else(|| missing("--wkt-column", c));
        }
        if self.opts.lon_column.is_some() || self.opts.lat_column.is_some() {
            let lon = match &self.opts.lon_column {
                Some(c) => Some(exact(c).ok_or_else(|| missing("--lon-column", c))?),
                None => find(LON_NAMES),
            };
            let lat = match &self.opts.lat_column {
                Some(c) => Some(exact(c).ok_or_else(|| missing("--lat-column", c))?),
                None => find(LAT_NAMES),
            };
            return match (lon, lat) {
                (Some(lon), Some(lat)) => Ok(GeomColumns::LonLat { lon, lat }),
                _ => Err(invalid(
                    "both --lon-column and --lat-column are needed (or a header with lon/lat \
                     spellings)",
                )),
            };
        }
        if let Some(w) = find(WKT_NAMES) {
            return Ok(GeomColumns::Wkt(w));
        }
        match (find(LON_NAMES), find(LAT_NAMES)) {
            (Some(lon), Some(lat)) => Ok(GeomColumns::LonLat { lon, lat }),
            _ => Err(invalid(format!(
                "no geometry columns: expected a WKT column (wkt/geom/geometry) or lon/lat \
                 columns (columns: {}). A table with no geometry sets properties on \
                 features already stored: geo-import <file> --attach --key <column>",
                headers.join(", ")
            ))),
        }
    }
}

fn geometry(
    cols: &GeomColumns,
    record: &csv::StringRecord,
) -> Result<Option<Geometry<f64>>, String> {
    match cols {
        GeomColumns::Wkt(i) => {
            let w = record.get(*i).unwrap_or("").trim();
            if w.is_empty() {
                return Ok(None);
            }
            wkt_io::parse(w).map(Some).map_err(|e| e.to_string())
        }
        GeomColumns::LonLat { lon, lat } => {
            let (lo, la) = (
                record.get(*lon).unwrap_or("").trim(),
                record.get(*lat).unwrap_or("").trim(),
            );
            if lo.is_empty() || la.is_empty() {
                return Ok(None);
            }
            let num = |s: &str, what: &str| {
                s.parse::<f64>()
                    .ok()
                    .filter(|v| v.is_finite())
                    .ok_or_else(|| format!("bad {what} '{s}'"))
            };
            let (x, y) = (num(lo, "longitude")?, num(la, "latitude")?);
            Ok(Some(Geometry::Point(Point(Coord { x, y }))))
        }
    }
}

fn invalid(text: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, text.into())
}

/// A csv error as a stream error: an I/O failure is fatal, anything else
/// (a ragged or non-UTF-8 record) is one bad record.
fn csv_err(e: csv::Error) -> io::Error {
    let text = e.to_string();
    match e.into_kind() {
        csv::ErrorKind::Io(io) => io::Error::other(io.to_string()),
        _ => bad_record(text),
    }
}

/// A CSV cell as a value: a number only when the text is exactly how that
/// number is written back (so identifiers such as `02134` survive).
pub fn csv_value(s: &str) -> Value {
    if let Ok(i) = s.parse::<i64>() {
        if i.to_string() == s {
            return Value::from(i);
        }
    }
    if let Ok(f) = s.parse::<f64>() {
        if f.is_finite() {
            if let Some(n) = serde_json::Number::from_f64(f) {
                // "1.5" (Display) or "1.0" (the JSON spelling of a float).
                if format!("{f}") == s || n.to_string() == s {
                    return Value::Number(n);
                }
            }
        }
    }
    Value::String(s.to_string())
}

/// One data row of a table: its 1-based line and its typed, non-empty cells.
pub type TableRow = (u64, Map<String, Value>);

/// A CSV file read as a plain table, with no geometry column: the header,
/// then each row's cells typed like a feature's properties ([`csv_value`],
/// or the column's type in `types`). A row that cannot be read is one
/// error and the stream carries on; a failure of the file itself ends it.
pub fn table(
    path: &std::path::Path,
    types: &std::collections::BTreeMap<String, ColumnType>,
) -> io::Result<(Vec<String>, impl Iterator<Item = io::Result<TableRow>>)> {
    let source = CsvSource::new(path, &ReadOptions::default());
    let (rdr, headers) = source.reader()?;
    let plan: Vec<Option<ColumnType>> = headers.iter().map(|h| types.get(h).copied()).collect();
    let names = headers.clone();
    let mut records = rdr.into_records();
    let mut done = false;
    let rows = std::iter::from_fn(move || {
        if done {
            return None;
        }
        let rec = match records.next()? {
            Ok(r) => r,
            Err(e) => {
                let e = csv_err(e);
                done = !crate::is_record_error(&e);
                return Some(Err(e));
            }
        };
        let line = rec.position().map(|p| p.line()).unwrap_or(0);
        let mut cells = Map::new();
        for ((name, ty), cell) in names.iter().zip(&plan).zip(rec.iter()) {
            if cell.is_empty() {
                continue;
            }
            let value = match ty {
                Some(t) => match t.from_text(cell) {
                    Ok(v) => v,
                    Err(e) => {
                        return Some(Err(bad_record(format!(
                            "line {line}: column '{name}': {e}"
                        ))))
                    }
                },
                None => csv_value(cell),
            };
            cells.insert(name.clone(), value);
        }
        Some(Ok((line, cells)))
    });
    Ok((headers, rows))
}

impl FeatureSource for CsvSource {
    fn schema(&mut self) -> io::Result<Schema> {
        let (_, headers) = self.reader()?;
        let cols = self.columns(&headers)?;
        let columns = headers
            .iter()
            .enumerate()
            .filter(|(i, _)| !is_geometry_column(&cols, *i))
            .map(|(_, name)| Column {
                name: name.clone(),
                ty: self.opts.types.get(name).copied(),
            })
            .collect();
        Ok(Schema {
            format: "CSV",
            columns,
            crs: self.opts.assume_crs.clone(),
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
        let (rdr, headers) = self.reader()?;
        let cols = self.columns(&headers)?;
        // Per column: skip it (geometry, or outside the projection hint),
        // or how to type it.
        let plan: Vec<Option<Option<ColumnType>>> = headers
            .iter()
            .enumerate()
            .map(|(i, h)| {
                if is_geometry_column(&cols, i) || !self.opts.wants(h) {
                    None
                } else {
                    Some(self.opts.types.get(h).copied())
                }
            })
            .collect();
        self.stats = ReadStats {
            files: 1,
            ..ReadStats::default()
        };
        let stats = &mut self.stats;
        let mut records = rdr.into_records();
        let mut done = false;
        let iter = std::iter::from_fn(move || loop {
            if done {
                return None;
            }
            let rec = match records.next()? {
                Ok(r) => r,
                Err(e) => {
                    let e = csv_err(e);
                    if !crate::is_record_error(&e) {
                        done = true;
                    } else {
                        stats.rows_scanned += 1;
                    }
                    return Some(Err(e));
                }
            };
            stats.rows_scanned += 1;
            let line = rec.position().map(|p| p.line()).unwrap_or(0);
            let geom = match geometry(&cols, &rec) {
                Ok(Some(g)) => g,
                Ok(None) => {
                    stats.rows_without_geometry += 1;
                    continue;
                }
                Err(e) => return Some(Err(bad_record(format!("line {line}: {e}")))),
            };
            let mut props = Map::new();
            for ((name, plan), cell) in headers.iter().zip(&plan).zip(rec.iter()) {
                let Some(ty) = plan else { continue };
                if cell.is_empty() {
                    continue;
                }
                let value = match ty {
                    Some(t) => match t.from_text(cell) {
                        Ok(v) => v,
                        Err(e) => {
                            return Some(Err(bad_record(format!(
                                "line {line}: column '{name}': {e}"
                            ))))
                        }
                    },
                    None => csv_value(cell),
                };
                props.insert(name.clone(), value);
            }
            return Some(Ok(Feature {
                key: String::new(),
                geometry: geom,
                props,
            }));
        });
        Ok(Box::new(iter))
    }

    fn stats(&self) -> ReadStats {
        self.stats.clone()
    }
}

fn is_geometry_column(cols: &GeomColumns, i: usize) -> bool {
    match cols {
        GeomColumns::Wkt(w) => *w == i,
        GeomColumns::LonLat { lon, lat } => *lon == i || *lat == i,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::io::Write;

    fn tmp_csv(text: &str) -> tempfile::NamedTempFile {
        let mut f = tempfile::Builder::new().suffix(".csv").tempfile().unwrap();
        f.write_all(text.as_bytes()).unwrap();
        f
    }

    fn read(text: &str, opts: &ReadOptions) -> Vec<io::Result<Feature>> {
        let f = tmp_csv(text);
        let mut src = CsvSource::new(f.path(), opts);
        let rows: Vec<_> = src.features().unwrap().collect();
        rows
    }

    #[test]
    fn lon_lat_sniffing() {
        let rows = read(
            "name,lon,lat\npioneer,-122.67,45.52\n",
            &ReadOptions::default(),
        );
        let p = rows[0].as_ref().unwrap();
        assert_eq!(p.props["name"], "pioneer");
        assert_eq!(p.key, "", "a CSV has no native id");
        assert!(matches!(p.geometry, Geometry::Point(_)));
        assert!(
            !p.props.contains_key("lon") && !p.props.contains_key("lat"),
            "geometry columns are not properties"
        );
    }

    #[test]
    fn wkt_column() {
        let rows = read(
            "id,geom\n1,\"POLYGON((0 0,1 0,1 1,0 1,0 0))\"\n",
            &ReadOptions::default(),
        );
        let p = rows[0].as_ref().unwrap();
        assert_eq!(p.props["id"], json!(1));
        assert!(!p.props.contains_key("geom"));
        assert!(matches!(p.geometry, Geometry::Polygon(_)));
    }

    /// The review's F-22: `02134` must not become 2134.
    #[test]
    fn only_round_tripping_text_is_a_number() {
        for s in [
            "02134",
            "1e3",
            "+5",
            " 7",
            "7 ",
            "1.50",
            ".5",
            "5.",
            "0x10",
            "NaN",
            "inf",
            "1_000",
            "12345678901234567890",
            "-",
            "",
        ] {
            assert_eq!(csv_value(s), json!(s), "{s:?} must stay a string");
        }
        assert_eq!(csv_value("7"), json!(7));
        assert_eq!(csv_value("-3.5"), json!(-3.5));
        assert_eq!(csv_value("0"), json!(0));
        assert_eq!(csv_value("1.0"), json!(1.0));
        assert_eq!(csv_value("-122.6775"), json!(-122.6775));
        assert_eq!(
            csv_value("9007199254740993"),
            json!(9007199254740993i64),
            "integers are exact, not floats"
        );
    }

    #[test]
    fn typing_is_per_value_and_overridable() {
        let text = "zip,pop,open,lon,lat\n02134,5000,yes,1,2\n97201,n/a,no,3,4\n,7,,5,6\n";
        let rows = read(text, &ReadOptions::default());
        let a = rows[0].as_ref().unwrap();
        assert_eq!(a.props["zip"], json!("02134"));
        assert_eq!(a.props["pop"], json!(5000));
        let b = rows[1].as_ref().unwrap();
        assert_eq!(b.props["zip"], json!(97201), "per value, not per column");
        assert_eq!(b.props["pop"], json!("n/a"));
        let c = rows[2].as_ref().unwrap();
        assert!(!c.props.contains_key("zip"), "an empty cell is no property");

        let opts = ReadOptions {
            types: crate::parse_types("zip:string,open:bool,pop:int").unwrap(),
            ..Default::default()
        };
        let rows = read(text, &opts);
        assert_eq!(rows[0].as_ref().unwrap().props["zip"], json!("02134"));
        assert_eq!(rows[0].as_ref().unwrap().props["open"], json!(true));
        // A cell that cannot be the forced type is one bad record.
        let err = rows[1].as_ref().unwrap_err();
        assert!(crate::is_record_error(err));
        assert!(err.to_string().contains("column 'pop'"), "{err}");
        assert_eq!(rows[2].as_ref().unwrap().props["pop"], json!(7));
    }

    #[test]
    fn the_projection_hint_drops_columns() {
        let opts = ReadOptions {
            columns: Some(vec!["name".into()]),
            ..Default::default()
        };
        let rows = read("name,kind,lon,lat\na,b,1,2\n", &opts);
        let f = rows[0].as_ref().unwrap();
        assert_eq!(f.props.len(), 1);
        assert_eq!(f.props["name"], "a");
    }

    #[test]
    fn a_bad_row_is_one_error_and_the_stream_carries_on() {
        let f = tmp_csv("name,lon,lat\na,1,2\nb,east,2\nc,1,2,extra\n,,\nd,3,4\n");
        let mut src = CsvSource::new(f.path(), &ReadOptions::default());
        let rows: Vec<_> = src.features().unwrap().collect();
        assert_eq!(rows.len(), 4);
        assert!(rows[0].is_ok());
        let e = rows[1].as_ref().unwrap_err();
        assert!(crate::is_record_error(e));
        assert!(e.to_string().contains("line 3"), "{e}");
        assert!(crate::is_record_error(rows[2].as_ref().unwrap_err()));
        assert_eq!(rows[3].as_ref().unwrap().props["name"], "d");
        let stats = src.stats();
        assert_eq!(stats.rows_scanned, 5);
        assert_eq!(stats.rows_without_geometry, 1);
    }

    #[test]
    fn the_stream_is_lazy() {
        // Ten thousand rows; taking one must not read the rest.
        let mut text = String::from("n,lon,lat\n");
        for i in 0..10_000 {
            text.push_str(&format!("{i},1,2\n"));
        }
        let f = tmp_csv(&text);
        let mut src = CsvSource::new(f.path(), &ReadOptions::default());
        let first = src.features().unwrap().next().unwrap().unwrap();
        assert_eq!(first.props["n"], json!(0));
        assert_eq!(src.stats().rows_scanned, 1);
    }

    #[test]
    fn a_table_needs_no_geometry_and_types_its_cells() {
        let f =
            tmp_csv("\u{feff}GEOID,pop,name,zip\n06001,1682353,Alameda,94501\n06003,,Alpine,\n");
        let types = crate::parse_types("GEOID:string").unwrap();
        let (headers, rows) = table(f.path(), &types).unwrap();
        assert_eq!(headers, ["GEOID", "pop", "name", "zip"]);
        let rows: Vec<TableRow> = rows.map(Result::unwrap).collect();
        assert_eq!(rows[0].0, 2);
        assert_eq!(
            rows[0].1["GEOID"], "06001",
            "a forced string keeps its zero"
        );
        assert_eq!(rows[0].1["pop"], 1682353);
        assert_eq!(rows[0].1["zip"], 94501);
        assert_eq!(
            rows[1].1.len(),
            2,
            "an empty cell is no value: {:?}",
            rows[1].1
        );
    }

    #[test]
    fn schema_and_bom() {
        let f = tmp_csv("\u{feff}name,kind,wkt\na,b,POINT(1 2)\n");
        let mut src = CsvSource::new(f.path(), &ReadOptions::default());
        let schema = src.schema().unwrap();
        assert_eq!(schema.column_names(), ["name", "kind"]);
        assert_eq!(schema.crs, None, "a CSV declares no CRS");
        let row = src.features().unwrap().next().unwrap().unwrap();
        assert_eq!(row.props["name"], "a");
    }

    #[test]
    fn a_named_column_that_is_missing_refuses() {
        let f = tmp_csv("name,lon,lat\na,1,2\n");
        let opts = ReadOptions {
            wkt_column: Some("shape".into()),
            ..Default::default()
        };
        let mut src = CsvSource::new(f.path(), &opts);
        let err = src.features().err().unwrap();
        assert!(err.to_string().contains("--wkt-column 'shape'"), "{err}");
    }
}
