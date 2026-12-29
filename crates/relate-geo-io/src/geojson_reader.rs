//! The GeoJSON reader: a `FeatureCollection` streamed one feature at a
//! time (a bare `Feature` or geometry is read whole — it is one feature).
//! The feature `id` is the native key; every property is carried through,
//! nested values included.
//!
//! GeoJSON is WGS 84 lon/lat (RFC 7946). A legacy `"crs"` member that
//! appears before `"features"` (GDAL writes it there for projected data)
//! is honoured, and one that cannot be understood is an error rather than
//! a silent lon/lat.
//!
//! Streaming works by scanning the top-level object for its `features`
//! array and slicing out one feature's bytes at a time (a string-aware
//! bracket matcher), so memory is one feature, and a feature that is not
//! valid GeoJSON is one bad record: the stream stays in step and carries
//! on with the next.

use geo::{Geometry, Rect};
use relate_geo::crs::Crs;
use relate_geo::model::Feature;
use serde_json::Value;
use std::io::{self, BufRead};

use crate::{bad_record, fatal, FeatureIter, FeatureSource, Input, ReadOptions, ReadStats, Schema};

pub struct GeoJsonSource {
    input: Input,
    opts: ReadOptions,
    stats: ReadStats,
}

impl GeoJsonSource {
    pub fn new(path: impl Into<std::path::PathBuf>, opts: &ReadOptions) -> Self {
        Self {
            input: Input::Path(path.into()),
            opts: opts.clone(),
            stats: ReadStats::default(),
        }
    }

    /// A GeoJSON document held in memory (see [`crate::open_bytes`]).
    pub fn from_bytes(bytes: Vec<u8>, opts: &ReadOptions) -> Self {
        Self {
            input: Input::Bytes(bytes.into()),
            opts: opts.clone(),
            stats: ReadStats::default(),
        }
    }

    fn scanner(&self) -> io::Result<Scanner<Box<dyn BufRead>>> {
        Ok(Scanner::new(self.input.reader()?))
    }
}

/// What the top-level object said before its `features` array (or in
/// full, when it has none).
#[derive(Debug, Default)]
struct Preamble {
    /// The `type` member, when it was seen.
    ty: Option<String>,
    /// The legacy `crs` member, when it was seen.
    crs: Option<Value>,
    /// Whether the scan stopped at the start of a `features` array.
    at_features: bool,
}

/// A byte-level JSON scanner: enough to walk the top-level object and
/// slice out whole values without parsing them.
struct Scanner<R: BufRead> {
    r: R,
}

/// The most a captured preamble member (`type`, `crs`) may weigh.
const PREAMBLE_CAP: usize = 1 << 16;

impl<R: BufRead> Scanner<R> {
    fn new(r: R) -> Self {
        Self { r }
    }

    fn peek(&mut self) -> io::Result<Option<u8>> {
        Ok(self.r.fill_buf()?.first().copied())
    }

    fn bump(&mut self) {
        self.r.consume(1);
    }

    fn skip_ws(&mut self) -> io::Result<Option<u8>> {
        loop {
            match self.peek()? {
                Some(b) if b.is_ascii_whitespace() => self.bump(),
                // A UTF-8 byte-order mark at the top of the file.
                Some(0xEF) | Some(0xBB) | Some(0xBF) => self.bump(),
                other => return Ok(other),
            }
        }
    }

    fn expect(&mut self, want: u8) -> io::Result<()> {
        match self.skip_ws()? {
            Some(b) if b == want => {
                self.bump();
                Ok(())
            }
            Some(b) => Err(fatal(format!(
                "not GeoJSON: expected '{}', found '{}'",
                want as char, b as char
            ))),
            None => Err(fatal("not GeoJSON: the file ends early")),
        }
    }

    /// Read one JSON value starting at the next non-space byte. Its raw
    /// bytes go to `out` when given (up to `cap`; beyond that the value
    /// is still consumed and `false` is returned).
    fn value(&mut self, mut out: Option<&mut Vec<u8>>, cap: usize) -> io::Result<bool> {
        const ENDS_EARLY: &str = "not GeoJSON: the file ends inside a value";
        if self.skip_ws()?.is_none() {
            return Err(fatal(ENDS_EARLY));
        }
        let mut fits = true;
        let mut depth = 0usize;
        let mut in_string = false;
        let mut escaped = false;
        let mut total = 0usize;
        loop {
            let buf = self.r.fill_buf()?;
            if buf.is_empty() {
                // A bare scalar may end with the file.
                if depth == 0 && !in_string && total > 0 {
                    return Ok(fits);
                }
                return Err(fatal(ENDS_EARLY));
            }
            let mut used = 0usize;
            let mut done = false;
            for &b in buf {
                if in_string {
                    used += 1;
                    if escaped {
                        escaped = false;
                    } else if b == b'\\' {
                        escaped = true;
                    } else if b == b'"' {
                        in_string = false;
                        if depth == 0 {
                            done = true;
                            break;
                        }
                    }
                    continue;
                }
                match b {
                    b'"' => {
                        in_string = true;
                        used += 1;
                    }
                    b'{' | b'[' => {
                        depth += 1;
                        used += 1;
                    }
                    b'}' | b']' => {
                        if depth == 0 {
                            // The end of the enclosing container closes a
                            // bare scalar; it is not ours to consume.
                            done = true;
                            break;
                        }
                        depth -= 1;
                        used += 1;
                        if depth == 0 {
                            done = true;
                            break;
                        }
                    }
                    b',' | b':' if depth == 0 => {
                        done = true;
                        break;
                    }
                    b if depth == 0 && b.is_ascii_whitespace() => {
                        done = true;
                        break;
                    }
                    _ => used += 1,
                }
            }
            if let Some(o) = out.as_deref_mut() {
                if fits && o.len().saturating_add(used) <= cap {
                    o.extend_from_slice(&buf[..used]);
                } else {
                    fits = false;
                }
            }
            let stopped_at = buf.get(used).copied();
            total += used;
            self.r.consume(used);
            if done {
                if total == 0 {
                    // Nothing that could start a value: do not spin on it.
                    return Err(fatal(format!(
                        "not GeoJSON: unexpected '{}'",
                        stopped_at.map(|b| b as char).unwrap_or('?')
                    )));
                }
                return Ok(fits);
            }
        }
    }

    /// Walk the top-level object up to its `features` array.
    fn preamble(&mut self) -> io::Result<Preamble> {
        let mut pre = Preamble::default();
        self.expect(b'{')?;
        let mut key = Vec::new();
        let mut val = Vec::new();
        loop {
            match self.skip_ws()? {
                Some(b'}') => {
                    self.bump();
                    return Ok(pre);
                }
                Some(b',') => {
                    self.bump();
                    continue;
                }
                Some(b'"') => {}
                Some(b) => {
                    return Err(fatal(format!(
                        "not GeoJSON: expected a member name, found '{}'",
                        b as char
                    )))
                }
                None => return Err(fatal("not GeoJSON: the file ends early")),
            }
            key.clear();
            self.value(Some(&mut key), PREAMBLE_CAP)?;
            let name: String = serde_json::from_slice(&key).unwrap_or_default();
            self.expect(b':')?;
            match name.as_str() {
                "features" => {
                    if self.skip_ws()? == Some(b'[') {
                        self.bump();
                        pre.at_features = true;
                        return Ok(pre);
                    }
                    self.value(None, 0)?;
                }
                "type" | "crs" => {
                    val.clear();
                    if self.value(Some(&mut val), PREAMBLE_CAP)? {
                        let v: Option<Value> = serde_json::from_slice(&val).ok();
                        if name == "type" {
                            pre.ty = v.and_then(|v| v.as_str().map(str::to_string));
                        } else {
                            pre.crs = v;
                        }
                    }
                }
                _ => {
                    self.value(None, 0)?;
                }
            }
        }
    }

    /// The raw bytes of the next element of the `features` array, or
    /// `false` at its end.
    fn next_feature(&mut self, out: &mut Vec<u8>) -> io::Result<bool> {
        out.clear();
        loop {
            match self.skip_ws()? {
                Some(b',') => self.bump(),
                Some(b']') => {
                    self.bump();
                    return Ok(false);
                }
                Some(_) => {
                    self.value(Some(out), usize::MAX)?;
                    return Ok(true);
                }
                None => return Err(fatal("not GeoJSON: the file ends inside 'features'")),
            }
        }
    }
}

/// The CRS a legacy `crs` member names. JSON `null` is "unknown".
fn legacy_crs(crs: &Value) -> io::Result<Option<Crs>> {
    if crs.is_null() {
        return Ok(None);
    }
    let name = crs["properties"]["name"].as_str().unwrap_or("");
    let upper = name.to_uppercase();
    if upper.contains("CRS84") || upper.ends_with("EPSG::4326") || upper == "EPSG:4326" {
        return Ok(Some(Crs::Wgs84));
    }
    // urn:ogc:def:crs:EPSG::3857, urn:ogc:def:crs:EPSG:6.3:26910, EPSG:3857
    if upper.contains("EPSG") {
        if let Some(code) = upper
            .rsplit(':')
            .next()
            .and_then(|c| c.parse::<i64>().ok())
            .filter(|c| *c > 0)
        {
            return Ok(Some(Crs::from_epsg(Some(code))));
        }
    }
    Err(io::Error::new(
        io::ErrorKind::InvalidData,
        format!(
            "the GeoJSON declares a coordinate system this reader does not recognise ({}); \
             pass --srid <EPSG code>",
            if name.is_empty() {
                crs.to_string()
            } else {
                name.to_string()
            }
        ),
    ))
}

fn feature_from(bytes: &[u8]) -> Result<Option<Feature>, String> {
    let f: geojson::Feature = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
    one(f)
}

fn one(f: geojson::Feature) -> Result<Option<Feature>, String> {
    let Some(g) = f.geometry else {
        return Ok(None); // a feature without geometry is not spatial
    };
    let geometry = Geometry::try_from(&g).map_err(|e| e.to_string())?;
    let key = match f.id {
        Some(geojson::feature::Id::String(s)) => s,
        Some(geojson::feature::Id::Number(n)) => n.to_string(),
        None => String::new(),
    };
    Ok(Some(Feature {
        key,
        geometry,
        props: f.properties.unwrap_or_default(),
    }))
}

fn project(mut f: Feature, opts: &ReadOptions) -> Feature {
    if let Some(cols) = &opts.columns {
        f.props.retain(|k, _| cols.iter().any(|c| c == k));
    }
    f.props.retain(|_, v| !v.is_null());
    f
}

/// The list a GBFS feed carries and the member that identifies each entry:
/// `station_information` has `data.stations` keyed on `station_id`,
/// `free_bike_status` has `data.bikes` (`bike_id`) and `vehicle_status`
/// has `data.vehicles` (`vehicle_id`). A feed has no top-level `type`, so
/// it cannot be taken for GeoJSON.
fn gbfs_list(doc: &Value) -> Option<(&Vec<Value>, &'static str)> {
    if doc.get("type").is_some() {
        return None;
    }
    let data = doc.get("data")?.as_object()?;
    [
        ("stations", "station_id"),
        ("bikes", "bike_id"),
        ("vehicles", "vehicle_id"),
    ]
    .into_iter()
    .find_map(|(list, id)| Some((data.get(list)?.as_array()?, id)))
}

/// One GBFS entry as a point feature: its id is the key and every other
/// member a property. An entry with no position (a docked vehicle, or a
/// `station_status` row) has no geometry.
fn gbfs_feature(row: Value, id: &str) -> Result<Option<Feature>, String> {
    let Value::Object(mut props) = row else {
        return Err("not an object".into());
    };
    let (Some(lon), Some(lat)) = (props.remove("lon"), props.remove("lat")) else {
        return Ok(None);
    };
    let (Some(lon), Some(lat)) = (lon.as_f64(), lat.as_f64()) else {
        return Err("lat and lon are not numbers".into());
    };
    let key = match props.remove(id) {
        Some(Value::String(s)) => s,
        Some(Value::Number(n)) => n.to_string(),
        _ => String::new(),
    };
    props.retain(|_, v| !v.is_null());
    Ok(Some(Feature {
        key,
        geometry: geo::Geometry::Point(geo::Point::new(lon, lat)),
        props,
    }))
}

impl FeatureSource for GeoJsonSource {
    fn schema(&mut self) -> io::Result<Schema> {
        let crs = match &self.opts.assume_crs {
            Some(c) => Some(c.clone()),
            None => {
                let pre = self.scanner()?.preamble()?;
                match &pre.crs {
                    Some(c) => legacy_crs(c)?,
                    None => Some(Crs::Wgs84),
                }
            }
        };
        Ok(Schema {
            format: "GeoJSON",
            crs,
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
        let mut scanner = self.scanner()?;
        let pre = scanner.preamble()?;
        self.stats = ReadStats {
            files: 1,
            ..ReadStats::default()
        };
        let opts = &self.opts;
        let stats = &mut self.stats;
        if !pre.at_features {
            // Not a streamable collection: a bare Feature or geometry (one
            // feature, read whole), or a collection with no features.
            if pre.ty.as_deref() == Some("FeatureCollection") {
                return Ok(Box::new(std::iter::empty()));
            }
            let doc: Value = serde_json::from_reader(self.input.reader()?)
                .map_err(|e| fatal(format!("not GeoJSON: {e}")))?;
            if let Some((list, id)) = gbfs_list(&doc) {
                // A GBFS feed: stations or vehicles with `lat` and `lon`.
                let rows = list.clone();
                return Ok(Box::new(rows.into_iter().filter_map(move |row| {
                    stats.rows_scanned += 1;
                    match gbfs_feature(row, id) {
                        Ok(Some(f)) => Some(Ok(project(f, opts))),
                        Ok(None) => {
                            stats.rows_without_geometry += 1;
                            None
                        }
                        Err(e) => Some(Err(bad_record(format!(
                            "{} {}: {e}",
                            id.trim_end_matches("_id"),
                            stats.rows_scanned
                        )))),
                    }
                })));
            }
            let doc: geojson::GeoJson =
                serde_json::from_value(doc).map_err(|e| fatal(format!("not GeoJSON: {e}")))?;
            let feats = match doc {
                geojson::GeoJson::FeatureCollection(fc) => fc.features,
                geojson::GeoJson::Feature(f) => vec![f],
                geojson::GeoJson::Geometry(g) => vec![geojson::Feature {
                    bbox: None,
                    geometry: Some(g),
                    id: None,
                    properties: None,
                    foreign_members: None,
                }],
            };
            return Ok(Box::new(feats.into_iter().filter_map(move |f| {
                stats.rows_scanned += 1;
                match one(f) {
                    Ok(Some(f)) => Some(Ok(project(f, opts))),
                    Ok(None) => {
                        stats.rows_without_geometry += 1;
                        None
                    }
                    Err(e) => Some(Err(bad_record(format!(
                        "feature {}: {e}",
                        stats.rows_scanned
                    )))),
                }
            })));
        }
        let mut buf = Vec::new();
        let mut done = false;
        Ok(Box::new(std::iter::from_fn(move || loop {
            if done {
                return None;
            }
            match scanner.next_feature(&mut buf) {
                Ok(true) => {}
                Ok(false) => {
                    done = true;
                    return None;
                }
                Err(e) => {
                    done = true;
                    return Some(Err(e));
                }
            }
            stats.rows_scanned += 1;
            let n = stats.rows_scanned;
            match feature_from(&buf) {
                Ok(Some(f)) => return Some(Ok(project(f, opts))),
                Ok(None) => stats.rows_without_geometry += 1,
                Err(e) => return Some(Err(bad_record(format!("feature {n}: {e}")))),
            }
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
    use std::io::Write;

    fn tmp_geojson(text: &str) -> tempfile::NamedTempFile {
        let mut f = tempfile::Builder::new()
            .suffix(".geojson")
            .tempfile()
            .unwrap();
        f.write_all(text.as_bytes()).unwrap();
        f
    }

    fn read(text: &str) -> Vec<io::Result<Feature>> {
        let f = tmp_geojson(text);
        let mut src = GeoJsonSource::new(f.path(), &ReadOptions::default());
        let rows: Vec<_> = src.features().unwrap().collect();
        rows
    }

    #[test]
    fn reads_a_feature_collection() {
        let rows = read(
            r#"{"type":"FeatureCollection","features":[
              {"type":"Feature","id":"a","properties":{"name":"one"},
               "geometry":{"type":"Point","coordinates":[-122.67,45.52]}},
              {"type":"Feature","properties":{"name":"two","n":2,"gone":null},
               "geometry":{"type":"Point","coordinates":[-122.68,45.53]}}
            ]}"#,
        );
        assert_eq!(rows.len(), 2);
        let a = rows[0].as_ref().unwrap();
        assert_eq!(a.key, "a");
        assert_eq!(a.props["name"], "one");
        let b = rows[1].as_ref().unwrap();
        assert_eq!(b.key, "", "no id: the importer's key policy decides");
        assert!(!b.props.contains_key("gone"), "null is no property");
    }

    #[test]
    fn readers_no_longer_apply_key_or_props() {
        // The property the importer will use as the key is still there.
        let rows = read(
            r#"{"type":"Feature","properties":{"parcel_id":"R123","junk":1,
                 "nested":{"a":[1,2]}},
             "geometry":{"type":"Point","coordinates":[0,0]}}"#,
        );
        let f0 = rows[0].as_ref().unwrap();
        assert_eq!(f0.key, "");
        assert_eq!(f0.props["parcel_id"], "R123");
        assert_eq!(f0.props["junk"], 1);
        assert_eq!(f0.props["nested"], json!({"a": [1, 2]}));
    }

    #[test]
    fn members_before_and_after_features_do_not_confuse_the_scan() {
        // A top-level bbox array and a name holding brackets come first;
        // strings hold braces and escaped quotes; `type` comes last.
        let rows = read(
            r#"{"bbox":[-180,-90,180,90],"name":"odd [name] {x}",
              "features":[
               {"type":"Feature","id":1,"properties":{"note":"a \"quoted\" } ] string"},
                "geometry":{"type":"Point","coordinates":[1,2]}} ,
               {"type":"Feature","id":2,"properties":{},
                "geometry":{"type":"LineString","coordinates":[[0,0],[1,1]]}}
              ],
              "type":"FeatureCollection"}"#,
        );
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].as_ref().unwrap().key, "1");
        assert_eq!(
            rows[0].as_ref().unwrap().props["note"],
            "a \"quoted\" } ] string"
        );
        assert_eq!(rows[1].as_ref().unwrap().key, "2");
    }

    #[test]
    fn a_gbfs_feed_reads_as_points_keyed_on_its_ids() {
        let rows = read(
            r#"{"last_updated":1700000000,"ttl":60,"version":"2.3","data":{"stations":[
              {"station_id":"hub-1","name":"Main & 1st","lat":45.52,"lon":-122.67,
               "capacity":15,"rental_methods":["key","creditcard"],"address":null},
              {"station_id":"hub-2","name":"Virtual","capacity":0},
              {"station_id":"hub-3","name":"Bad","lat":"north","lon":-122.6},
              {"station_id":7,"name":"Numbered","lat":45.5,"lon":-122.6}
            ]}}"#,
        );
        assert_eq!(rows.len(), 3, "an entry with no position is not a feature");
        let a = rows[0].as_ref().unwrap();
        assert_eq!(a.key, "hub-1");
        assert_eq!(
            a.geometry,
            geo::Geometry::Point(geo::Point::new(-122.67, 45.52))
        );
        assert_eq!(a.props["capacity"], 15);
        assert_eq!(a.props["rental_methods"][1], "creditcard");
        assert!(!a.props.contains_key("lat") && !a.props.contains_key("address"));
        assert!(rows[1]
            .as_ref()
            .unwrap_err()
            .to_string()
            .contains("station 3"));
        assert_eq!(rows[2].as_ref().unwrap().key, "7");
        // Free-floating vehicles, under either name.
        let rows = read(
            r#"{"data":{"bikes":[{"bike_id":"b9","lat":1.0,"lon":2.0,"is_reserved":false}]}}"#,
        );
        assert_eq!(rows[0].as_ref().unwrap().key, "b9");
        // A GeoJSON object with a `data` member is still GeoJSON.
        let rows = read(r#"{"type":"Point","coordinates":[3,4],"data":{"stations":[]}}"#);
        assert_eq!(rows.len(), 1);
    }

    #[test]
    fn empty_collections_and_bare_geometries() {
        assert!(read(r#"{"type":"FeatureCollection","features":[]}"#).is_empty());
        assert!(read(r#"{"type":"FeatureCollection"}"#).is_empty());
        let rows = read(r#"{"type":"Point","coordinates":[3,4]}"#);
        assert_eq!(rows.len(), 1);
        assert!(matches!(
            rows[0].as_ref().unwrap().geometry,
            Geometry::Point(_)
        ));
    }

    #[test]
    fn one_bad_feature_is_one_error_and_the_stream_stays_in_step() {
        let f = tmp_geojson(
            r#"{"type":"FeatureCollection","features":[
              {"type":"Feature","id":"a","properties":{},"geometry":{"type":"Point","coordinates":[0,0]}},
              {"type":"Feature","id":"bad","properties":{},"geometry":{"type":"Point","coordinates":"nope"}},
              {"type":"Feature","id":"null-geom","properties":{},"geometry":null},
              42,
              {"type":"Feature","id":"c","properties":{},"geometry":{"type":"Point","coordinates":[9,9]}}
            ]}"#,
        );
        let mut src = GeoJsonSource::new(f.path(), &ReadOptions::default());
        let rows: Vec<_> = src.features().unwrap().collect();
        assert_eq!(rows.len(), 4);
        assert_eq!(rows[0].as_ref().unwrap().key, "a");
        let e = rows[1].as_ref().unwrap_err();
        assert!(crate::is_record_error(e), "{e}");
        assert!(e.to_string().starts_with("feature 2:"), "{e}");
        assert!(crate::is_record_error(rows[2].as_ref().unwrap_err()));
        assert_eq!(rows[3].as_ref().unwrap().key, "c");
        let stats = src.stats();
        assert_eq!(stats.rows_scanned, 5);
        assert_eq!(stats.rows_without_geometry, 1);
    }

    #[test]
    fn a_truncated_file_is_fatal_after_what_was_read() {
        let rows = read(
            r#"{"type":"FeatureCollection","features":[
              {"type":"Feature","id":"a","properties":{},"geometry":{"type":"Point","coordinates":[0,0]}},
              {"type":"Feature","id":"b","properties":{},"geometry":{"type":"Poi"#,
        );
        assert_eq!(rows.len(), 2);
        assert!(rows[0].is_ok());
        assert!(!crate::is_record_error(rows[1].as_ref().unwrap_err()));
    }

    #[test]
    fn the_stream_is_lazy() {
        let mut text = String::from(r#"{"type":"FeatureCollection","features":["#);
        for i in 0..20_000 {
            if i > 0 {
                text.push(',');
            }
            text.push_str(&format!(
                r#"{{"type":"Feature","id":{i},"properties":{{"n":{i}}},"geometry":{{"type":"Point","coordinates":[1,2]}}}}"#
            ));
        }
        text.push_str("]}");
        let f = tmp_geojson(&text);
        let mut src = GeoJsonSource::new(f.path(), &ReadOptions::default());
        let mut it = src.features().unwrap();
        assert_eq!(it.next().unwrap().unwrap().key, "0");
        assert_eq!(it.next().unwrap().unwrap().key, "1");
        drop(it);
        assert_eq!(src.stats().rows_scanned, 2, "nothing was read ahead");
    }

    /// Whatever bytes arrive, the stream ends: no panic, no spinning on
    /// a byte it cannot consume.
    fn terminates(bytes: &[u8]) {
        let mut f = tempfile::Builder::new()
            .suffix(".geojson")
            .tempfile()
            .unwrap();
        f.write_all(bytes).unwrap();
        let mut src = GeoJsonSource::new(f.path(), &ReadOptions::default());
        let _ = src.schema();
        let n = match src.features() {
            Ok(it) => it.take(bytes.len() + 2).count(),
            Err(_) => 0,
        };
        assert!(n <= bytes.len() + 1, "more items than bytes: a loop");
    }

    #[test]
    fn hostile_documents_end_the_stream() {
        for doc in [
            "",
            "{",
            "[",
            "}",
            r#"{"features":"#,
            r#"{"features":[}"#,
            r#"{"features":[,,,]}"#,
            r#"{"features":[}}}}"#,
            r#"{"features":[:::]}"#,
            r#"{"features":[1 2 3"#,
            r#"{"features":["unterminated"#,
            r#"{"features":[{"a":"\"#,
            r#"{"type":"FeatureCollection","features":[{}{}{}]}"#,
            r#"{"type" "FeatureCollection"}"#,
            r#"{"a":1,,,"features":[]}"#,
        ] {
            terminates(doc.as_bytes());
        }
        // A byte-order mark before the document is not an error.
        let mut bom = vec![0xEF, 0xBB, 0xBF];
        bom.extend(br#"{"type":"FeatureCollection","features":[]}"#);
        terminates(&bom);
    }

    proptest::proptest! {
        #![proptest_config(proptest::prelude::ProptestConfig::with_cases(600))]

        #[test]
        fn json_shaped_noise_ends_the_stream(
            tail in proptest::collection::vec(
                proptest::sample::select(br#"{}[]":,\ 0a.-ntf"#.to_vec()),
                0..200,
            ),
            in_features in proptest::bool::ANY,
        ) {
            let mut bytes = if in_features {
                br#"{"type":"FeatureCollection","features":["#.to_vec()
            } else {
                Vec::new()
            };
            bytes.extend(tail);
            terminates(&bytes);
        }
    }

    #[test]
    fn crs_is_wgs84_unless_a_legacy_member_says_otherwise() {
        let schema = |text: &str| {
            let f = tmp_geojson(text);
            GeoJsonSource::new(f.path(), &ReadOptions::default()).schema()
        };
        assert_eq!(
            schema(r#"{"type":"FeatureCollection","features":[]}"#)
                .unwrap()
                .crs,
            Some(Crs::Wgs84)
        );
        let legacy = |name: &str| {
            format!(
                r#"{{"type":"FeatureCollection","crs":{{"type":"name","properties":{{"name":"{name}"}}}},"features":[]}}"#
            )
        };
        assert_eq!(
            schema(&legacy("urn:ogc:def:crs:EPSG::32610")).unwrap().crs,
            Some(Crs::Epsg(32610))
        );
        assert_eq!(
            schema(&legacy("urn:ogc:def:crs:OGC:1.3:CRS84"))
                .unwrap()
                .crs,
            Some(Crs::Wgs84)
        );
        let err = schema(&legacy("urn:x-private:grid")).unwrap_err();
        assert!(err.to_string().contains("--srid"), "{err}");
        // The caller's assertion wins and the unreadable member is not consulted.
        let f = tmp_geojson(&legacy("urn:x-private:grid"));
        let opts = ReadOptions {
            assume_crs: Some(Crs::Epsg(2269)),
            ..Default::default()
        };
        assert_eq!(
            GeoJsonSource::new(f.path(), &opts).schema().unwrap().crs,
            Some(Crs::Epsg(2269))
        );
    }
}
