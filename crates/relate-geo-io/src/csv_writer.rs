//! The CSV writer for `geo-export`: `key,geom` plus the union of all
//! prop keys as columns, geometries as WKT via `relate_geo::wkt_io`.

use relate_geo::model::Feature;
use relate_geo::wkt_io;
use serde_json::Value;
use std::io::{self, Write};

/// Write features as CSV: a header of `key,geom,<union of prop keys>`,
/// then one row per feature. Prop values render as their scalar text;
/// arrays/objects render as JSON, nulls as empty cells.
pub fn write_csv<W: Write>(w: W, features: impl IntoIterator<Item = Feature>) -> io::Result<()> {
    let mut wtr = csv::Writer::from_writer(w);
    let feats: Vec<Feature> = features.into_iter().collect();
    let mut columns: Vec<String> = Vec::new();
    for f in &feats {
        for k in f.props.keys() {
            // `key` is already the first column.
            if k != "key" && !columns.contains(k) {
                columns.push(k.clone());
            }
        }
    }
    let mut header = vec!["key".to_string(), "geom".to_string()];
    header.extend(columns.iter().cloned());
    wtr.write_record(&header)?;
    for f in &feats {
        let mut row = vec![f.key.clone(), wkt_io::to_wkt(&f.geometry)];
        row.extend(columns.iter().map(|c| cell(f.props.get(c))));
        wtr.write_record(&row)?;
    }
    wtr.flush()
}

fn cell(v: Option<&Value>) -> String {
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
    use serde_json::Map;

    #[test]
    fn writes_union_columns() {
        let mut f1 = Feature::new("a", parse("POINT(1 2)").unwrap());
        f1.props.insert("name".into(), Value::from("one"));
        f1.props.insert("pop".into(), Value::from(5000));
        let mut p2 = Map::new();
        p2.insert("name".into(), Value::from("two"));
        let f2 = Feature {
            key: "b".into(),
            geometry: parse("LINESTRING(0 0,1 1)").unwrap(),
            props: p2,
        };
        let mut buf = Vec::new();
        write_csv(&mut buf, vec![f1, f2]).unwrap();
        let text = String::from_utf8(buf).unwrap();
        let mut lines = text.lines();
        assert_eq!(lines.next().unwrap(), "key,geom,name,pop");
        assert_eq!(lines.next().unwrap(), "a,POINT(1 2),one,5000");
        assert_eq!(lines.next().unwrap(), "b,\"LINESTRING(0 0,1 1)\",two,");
    }
}
