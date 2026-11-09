//! The CSV reader: one geometry column as WKT, or a lon/lat column pair.
//! Header sniffing covers the everyday spellings (`wkt`/`geom`/`geometry`;
//! `lon`/`lng`/`longitude`/`x` + `lat`/`latitude`/`y`); the flags
//! `--wkt-column`, `--lon-column`, `--lat-column` override (plan §6.1).

use geo::{Coord, Geometry, Point, Rect};
use relate_geo::model::Feature;
use relate_geo::wkt_io;
use serde_json::{Map, Value};
use std::fs::File;
use std::io;
use std::path::PathBuf;

use crate::{in_clip, FeatureSource, Schema, Window};

const WKT_NAMES: &[&str] = &["wkt", "geom", "geometry", "the_geom"];
const LON_NAMES: &[&str] = &["lon", "lng", "longitude", "x", "long"];
const LAT_NAMES: &[&str] = &["lat", "latitude", "y"];

/// Which columns carry the geometry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GeomColumns {
    Wkt(String),
    LonLat { lon: String, lat: String },
}

pub struct CsvSource {
    path: PathBuf,
    wkt_column: Option<String>,
    lon_column: Option<String>,
    lat_column: Option<String>,
    key_prop: Option<String>,
    props_allow: Vec<String>,
}

impl CsvSource {
    pub fn new(
        path: impl Into<PathBuf>,
        wkt_column: Option<String>,
        lon_column: Option<String>,
        lat_column: Option<String>,
        key_prop: Option<String>,
        props_allow: Vec<String>,
    ) -> Self {
        Self {
            path: path.into(),
            wkt_column,
            lon_column,
            lat_column,
            key_prop,
            props_allow,
        }
    }

    /// Resolve the geometry columns from flags or header sniffing.
    fn columns(&self, headers: &[String]) -> io::Result<GeomColumns> {
        let has = |name: &str| headers.iter().any(|h| h.eq_ignore_ascii_case(name));
        let find = |names: &[&str]| {
            headers
                .iter()
                .find(|h| names.iter().any(|n| h.eq_ignore_ascii_case(n)))
                .cloned()
        };
        if let Some(c) = &self.wkt_column {
            if !has(c) {
                return Err(bad(format!(
                    "--wkt-column '{c}' is not a column of the CSV"
                )));
            }
            return Ok(GeomColumns::Wkt(c.clone()));
        }
        if self.lon_column.is_some() || self.lat_column.is_some() {
            let lon = self.lon_column.clone().or_else(|| find(LON_NAMES));
            let lat = self.lat_column.clone().or_else(|| find(LAT_NAMES));
            return match (lon, lat) {
                (Some(lon), Some(lat)) => Ok(GeomColumns::LonLat { lon, lat }),
                _ => Err(bad("both --lon-column and --lat-column are needed (or a header with lon/lat spellings)")),
            };
        }
        if let Some(w) = find(WKT_NAMES) {
            return Ok(GeomColumns::Wkt(w));
        }
        match (find(LON_NAMES), find(LAT_NAMES)) {
            (Some(lon), Some(lat)) => Ok(GeomColumns::LonLat { lon, lat }),
            _ => Err(bad(
                "no geometry columns: expected a WKT column (wkt/geom/geometry) or lon/lat columns",
            )),
        }
    }

    fn geometry(
        cols: &GeomColumns,
        record: &csv::StringRecord,
        headers: &[String],
    ) -> io::Result<Option<Geometry<f64>>> {
        let cell = |name: &str| -> Option<&str> {
            headers
                .iter()
                .position(|h| h == name)
                .and_then(|i| record.get(i))
        };
        match cols {
            GeomColumns::Wkt(c) => {
                let w = cell(c).unwrap_or("").trim();
                if w.is_empty() {
                    return Ok(None);
                }
                wkt_io::parse(w).map(Some).map_err(|e| bad(e.to_string()))
            }
            GeomColumns::LonLat { lon, lat } => {
                let (lo, la) = (
                    cell(lon).unwrap_or("").trim(),
                    cell(lat).unwrap_or("").trim(),
                );
                if lo.is_empty() || la.is_empty() {
                    return Ok(None);
                }
                let x: f64 = lo
                    .parse()
                    .map_err(|_| bad(format!("bad longitude '{lo}'")))?;
                let y: f64 = la
                    .parse()
                    .map_err(|_| bad(format!("bad latitude '{la}'")))?;
                Ok(Some(Geometry::Point(Point(Coord { x, y }))))
            }
        }
    }
}

fn bad(text: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, text.into())
}

impl FeatureSource for CsvSource {
    fn schema(&mut self) -> io::Result<Schema> {
        let mut rdr = csv::Reader::from_reader(File::open(&self.path)?);
        let headers = rdr.headers()?.iter().map(|s| s.to_string()).collect();
        Ok(Schema {
            props: headers,
            srid: Some(4326),
        })
    }

    fn bbox_hint(&self) -> Option<Rect> {
        None
    }

    fn read(
        &mut self,
        window: &Window,
    ) -> io::Result<Box<dyn Iterator<Item = io::Result<Feature>> + '_>> {
        let mut rdr = csv::Reader::from_reader(File::open(&self.path)?);
        let headers: Vec<String> = rdr.headers()?.iter().map(|s| s.to_string()).collect();
        let cols = self.columns(&headers)?;
        let window = window.clone();
        let key_prop = self.key_prop.clone();
        let allow = self.props_allow.clone();
        let mut seen = 0usize;
        let mut emitted = 0usize;
        let iter = rdr.into_records().filter_map(move |rec| {
            let rec = match rec {
                Ok(r) => r,
                Err(e) => return Some(Err(io::Error::new(io::ErrorKind::InvalidData, e))),
            };
            let geom = match Self::geometry(&cols, &rec, &headers) {
                Ok(Some(g)) => g,
                Ok(None) => return None,
                Err(e) => return Some(Err(e)),
            };
            let mut props = Map::new();
            for (h, v) in headers.iter().zip(rec.iter()) {
                if !allow.is_empty() && !allow.iter().any(|a| a == h) {
                    continue;
                }
                props.insert(h.clone(), csv_value(v));
            }
            let key = key_prop
                .as_ref()
                .and_then(|k| {
                    props.get(k.as_str()).and_then(|v| match v {
                        Value::String(s) => Some(s.clone()),
                        Value::Number(n) => Some(n.to_string()),
                        _ => None,
                    })
                })
                .unwrap_or_else(|| Feature::content_key(&geom));
            if let Some(kp) = &key_prop {
                props.remove(kp);
            }
            let feat = Feature {
                key,
                geometry: geom,
                props,
            };
            if !in_clip(&feat, &window) {
                return None;
            }
            seen += 1;
            if seen <= window.offset {
                return None;
            }
            if let Some(limit) = window.limit {
                if emitted >= limit {
                    return None;
                }
            }
            emitted += 1;
            Some(Ok(feat))
        });
        Ok(Box::new(iter))
    }
}

/// CSV cells are strings; keep numbers as numbers so Cypher types are
/// useful (`POPULATION` reads as an integer, not a string).
fn csv_value(s: &str) -> Value {
    if s.is_empty() {
        return Value::Null;
    }
    if let Ok(i) = s.parse::<i64>() {
        return Value::from(i);
    }
    if let Ok(f) = s.parse::<f64>() {
        if let Some(n) = serde_json::Number::from_f64(f) {
            return Value::Number(n);
        }
    }
    Value::String(s.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn tmp_csv(text: &str) -> tempfile::NamedTempFile {
        let mut f = tempfile::NamedTempFile::new().unwrap();
        f.write_all(text.as_bytes()).unwrap();
        f
    }

    #[test]
    fn lon_lat_sniffing() {
        let f = tmp_csv("name,lon,lat\npioneer,-122.67,45.52\n");
        let mut src = CsvSource::new(f.path(), None, None, None, None, vec![]);
        let rows: Vec<_> = src.read(&Window::default()).unwrap().collect();
        let p = rows[0].as_ref().unwrap();
        assert_eq!(p.props["name"], "pioneer");
        assert!(matches!(p.geometry, Geometry::Point(_)));
    }

    #[test]
    fn wkt_column() {
        let f = tmp_csv("id,geom\n1,\"POLYGON((0 0,1 0,1 1,0 1,0 0))\"\n");
        let mut src = CsvSource::new(f.path(), None, None, None, Some("id".into()), vec![]);
        let rows: Vec<_> = src.read(&Window::default()).unwrap().collect();
        let p = rows[0].as_ref().unwrap();
        assert_eq!(p.key, "1");
        assert!(matches!(p.geometry, Geometry::Polygon(_)));
    }

    #[test]
    fn numbers_stay_numbers() {
        let f = tmp_csv("name,pop,lon,lat\na,5000,-122.67,45.52\n");
        let mut src = CsvSource::new(f.path(), None, None, None, None, vec![]);
        let rows: Vec<_> = src.read(&Window::default()).unwrap().collect();
        assert_eq!(rows[0].as_ref().unwrap().props["pop"], Value::from(5000));
    }
}
