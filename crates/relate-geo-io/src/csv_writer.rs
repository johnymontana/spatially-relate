//! The CSV writer for `geo-export`: a `key` column, a `geom` column
//! (WKT at the stored precision), then one column per property, streamed
//! one row at a time.
//!
//! The header is fixed before the first row, so the caller names the
//! property columns up front. A property that is not among them is not
//! written; [`CsvWriter::dropped`] lists such names so the caller can say
//! so once.
//!
//! Cells: strings verbatim, numbers as their JSON text (`42`, `12.5`),
//! booleans as `true`/`false`, lists and objects as JSON text, null and
//! absent as an empty cell.

use geo::Geometry;
use relate_geo::wkt_io;
use serde_json::{Map, Value};
use std::collections::BTreeSet;
use std::io::{self, Write};

/// The two columns every export starts with.
pub const FIXED_COLUMNS: [&str; 2] = ["key", "geom"];

/// A streaming CSV writer.
pub struct CsvWriter<W: Write> {
    wtr: csv::Writer<W>,
    columns: Vec<String>,
    dropped: BTreeSet<String>,
    written: u64,
}

impl<W: Write> CsvWriter<W> {
    /// Start a file: writes the header `key,geom,<columns>`. `key` and
    /// `geom` among `columns` are ignored (they are already there), and
    /// so are repeats.
    pub fn new(w: W, columns: &[String]) -> io::Result<Self> {
        let mut cols: Vec<String> = Vec::with_capacity(columns.len());
        for c in columns {
            if !FIXED_COLUMNS.contains(&c.as_str()) && !cols.contains(c) {
                cols.push(c.clone());
            }
        }
        let mut wtr = csv::Writer::from_writer(w);
        wtr.write_record(
            FIXED_COLUMNS
                .iter()
                .copied()
                .chain(cols.iter().map(String::as_str)),
        )?;
        Ok(Self {
            wtr,
            columns: cols,
            dropped: BTreeSet::new(),
            written: 0,
        })
    }

    /// The property columns, in header order.
    pub fn columns(&self) -> &[String] {
        &self.columns
    }

    /// Write one row. `key` fills the `key` column (empty when `None`);
    /// a `key` entry in `props` is not written twice.
    pub fn write(
        &mut self,
        key: Option<&str>,
        geometry: &Geometry<f64>,
        props: &Map<String, Value>,
    ) -> io::Result<()> {
        for name in props.keys() {
            if !FIXED_COLUMNS.contains(&name.as_str())
                && !self.columns.contains(name)
                && !self.dropped.contains(name)
            {
                self.dropped.insert(name.clone());
            }
        }
        self.wtr.write_field(key.unwrap_or(""))?;
        self.wtr.write_field(wkt_io::to_wkt(geometry))?;
        for c in &self.columns {
            self.wtr.write_field(cell(props.get(c)))?;
        }
        self.wtr.write_record(None::<&[u8]>)?;
        self.written += 1;
        Ok(())
    }

    /// Rows written so far (the header excluded).
    pub fn written(&self) -> u64 {
        self.written
    }

    /// Property names that were offered but are not in the header.
    pub fn dropped(&self) -> Vec<String> {
        self.dropped.iter().cloned().collect()
    }

    /// Flush and hand the writer back.
    pub fn finish(self) -> io::Result<W> {
        self.wtr
            .into_inner()
            .map_err(|e| io::Error::other(e.to_string()))
    }
}

/// One property as a cell.
pub fn cell(v: Option<&Value>) -> String {
    match v {
        None | Some(Value::Null) => String::new(),
        Some(Value::String(s)) => s.clone(),
        Some(Value::Number(n)) => n.to_string(),
        Some(Value::Bool(b)) => b.to_string(),
        Some(other) => serde_json::to_string(other).unwrap_or_default(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use relate_geo::wkt_io::parse;
    use serde_json::json;

    fn props(v: Value) -> Map<String, Value> {
        v.as_object().cloned().unwrap()
    }

    fn cols(names: &[&str]) -> Vec<String> {
        names.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn rows_follow_the_header() {
        let mut w = CsvWriter::new(Vec::new(), &cols(&["name", "key", "pop", "name"])).unwrap();
        assert_eq!(w.columns(), ["name", "pop"]);
        w.write(
            Some("a"),
            &parse("POINT(1 2)").unwrap(),
            &props(json!({"key": "a", "name": "one", "pop": 5000})),
        )
        .unwrap();
        w.write(
            Some("b"),
            &parse("LINESTRING(0 0,1 1)").unwrap(),
            &props(json!({"name": "two"})),
        )
        .unwrap();
        assert_eq!(w.written(), 2);
        assert!(w.dropped().is_empty());
        let text = String::from_utf8(w.finish().unwrap()).unwrap();
        let mut lines = text.lines();
        assert_eq!(lines.next().unwrap(), "key,geom,name,pop");
        assert_eq!(lines.next().unwrap(), "a,POINT(1 2),one,5000");
        assert_eq!(lines.next().unwrap(), "b,\"LINESTRING(0 0,1 1)\",two,");
        assert!(lines.next().is_none());
    }

    #[test]
    fn values_keep_their_types_as_text() {
        let mut w = CsvWriter::new(
            Vec::new(),
            &cols(&["zip", "floors", "height", "open", "tags", "note"]),
        )
        .unwrap();
        w.write(
            None,
            &parse("POINT(1 2)").unwrap(),
            &props(
                json!({"zip": "02134", "floors": 42, "height": 12.0, "open": true,
                          "tags": ["a", "b,c"], "note": "said \"hi\", left"}),
            ),
        )
        .unwrap();
        let text = String::from_utf8(w.finish().unwrap()).unwrap();
        let mut rdr = csv::Reader::from_reader(text.as_bytes());
        let rec = rdr.records().next().unwrap().unwrap();
        let got: Vec<&str> = rec.iter().collect();
        assert_eq!(
            got,
            [
                "",
                "POINT(1 2)",
                "02134",
                "42",
                "12.0",
                "true",
                "[\"a\",\"b,c\"]",
                "said \"hi\", left"
            ]
        );
    }

    #[test]
    fn a_property_outside_the_header_is_reported_not_written() {
        let mut w = CsvWriter::new(Vec::new(), &cols(&["name"])).unwrap();
        for _ in 0..3 {
            w.write(
                Some("a"),
                &parse("POINT(1 2)").unwrap(),
                &props(json!({"name": "x", "late": 1, "later": 2})),
            )
            .unwrap();
        }
        assert_eq!(w.dropped(), ["late", "later"]);
        let text = String::from_utf8(w.finish().unwrap()).unwrap();
        assert_eq!(text.lines().next().unwrap(), "key,geom,name");
        assert!(!text.contains("late"));
    }

    #[test]
    fn a_header_alone_is_a_valid_file() {
        let w = CsvWriter::new(Vec::new(), &[]).unwrap();
        let text = String::from_utf8(w.finish().unwrap()).unwrap();
        assert_eq!(text, "key,geom\n");
    }
}
