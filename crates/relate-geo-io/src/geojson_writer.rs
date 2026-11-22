//! The GeoJSON writer: features streamed to a `FeatureCollection`
//! (RFC 7946) or to newline-delimited GeoJSON, one feature at a time.
//! Nothing is held back: a feature is on the writer when `write` returns,
//! so an export of any size needs the memory of one feature.
//!
//! Each feature is written as `{"type":"Feature","id":…,"geometry":…,
//! "properties":…}`; property values are written as the JSON they are
//! (numbers as numbers, booleans as booleans, lists as arrays).
//! Coordinates are written with the shortest text that reads back to the
//! same number, so a geometry parsed from stored WKT re-encodes to the
//! same WKT after a round trip.

use geo::Geometry;
use serde_json::{Map, Value};
use std::io::{self, Write};

/// How the features are framed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Framing {
    /// One `FeatureCollection` object (`.geojson`).
    Collection,
    /// One feature per line, no enclosing object (`.geojsonl`, GeoJSON
    /// Text Sequences without the record separator).
    Lines,
}

/// A streaming GeoJSON writer. Call [`Self::write`] per feature and
/// [`Self::finish`] once; a collection is not valid JSON until then.
pub struct GeoJsonWriter<W: Write> {
    w: W,
    framing: Framing,
    written: u64,
}

impl<W: Write> GeoJsonWriter<W> {
    /// Start a document (writes the collection's opening for
    /// [`Framing::Collection`]).
    pub fn new(mut w: W, framing: Framing) -> io::Result<Self> {
        if framing == Framing::Collection {
            w.write_all(b"{\"type\":\"FeatureCollection\",\"features\":[")?;
        }
        Ok(Self {
            w,
            framing,
            written: 0,
        })
    }

    /// Write one feature. `id` becomes the feature's `id` member when
    /// given; `props` its `properties`.
    pub fn write(
        &mut self,
        id: Option<&str>,
        geometry: &Geometry<f64>,
        props: &Map<String, Value>,
    ) -> io::Result<()> {
        match self.framing {
            Framing::Collection => {
                self.w
                    .write_all(if self.written == 0 { b"\n" } else { b",\n" })?
            }
            Framing::Lines => {}
        }
        self.w.write_all(b"{\"type\":\"Feature\"")?;
        if let Some(id) = id {
            self.w.write_all(b",\"id\":")?;
            serde_json::to_writer(&mut self.w, id).map_err(io::Error::other)?;
        }
        self.w.write_all(b",\"geometry\":")?;
        let geometry: geojson::Geometry = geometry.into();
        serde_json::to_writer(&mut self.w, &geometry).map_err(io::Error::other)?;
        self.w.write_all(b",\"properties\":")?;
        serde_json::to_writer(&mut self.w, props).map_err(io::Error::other)?;
        self.w.write_all(b"}")?;
        if self.framing == Framing::Lines {
            self.w.write_all(b"\n")?;
        }
        self.written += 1;
        Ok(())
    }

    /// Features written so far.
    pub fn written(&self) -> u64 {
        self.written
    }

    /// Close the document, flush, and hand the writer back.
    pub fn finish(mut self) -> io::Result<W> {
        if self.framing == Framing::Collection {
            self.w.write_all(b"\n]}\n")?;
        }
        self.w.flush()?;
        Ok(self.w)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use relate_geo::wkt_io::{parse, to_wkt};
    use serde_json::json;

    fn props(v: Value) -> Map<String, Value> {
        v.as_object().cloned().unwrap()
    }

    #[test]
    fn a_collection_is_valid_geojson_with_typed_properties() {
        let mut w = GeoJsonWriter::new(Vec::new(), Framing::Collection).unwrap();
        w.write(
            Some("a"),
            &parse("POINT(-122.67 45.52)").unwrap(),
            &props(
                json!({"name": "pioneer \"square\"", "floors": 42, "open": true,
                          "height": 12.5, "tags": ["a", "b"]}),
            ),
        )
        .unwrap();
        w.write(
            None,
            &parse("POLYGON((0 0,1 0,1 1,0 1,0 0),(0.2 0.2,0.2 0.4,0.4 0.4,0.2 0.2))").unwrap(),
            &Map::new(),
        )
        .unwrap();
        assert_eq!(w.written(), 2);
        let text = String::from_utf8(w.finish().unwrap()).unwrap();
        let v: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(v["type"], "FeatureCollection");
        let f = &v["features"];
        assert_eq!(f.as_array().unwrap().len(), 2);
        assert_eq!(f[0]["type"], "Feature");
        assert_eq!(f[0]["id"], "a");
        assert_eq!(f[0]["geometry"]["type"], "Point");
        assert_eq!(f[0]["geometry"]["coordinates"], json!([-122.67, 45.52]));
        assert_eq!(f[0]["properties"]["floors"], json!(42));
        assert_eq!(f[0]["properties"]["open"], json!(true));
        assert_eq!(f[0]["properties"]["height"], json!(12.5));
        assert_eq!(f[0]["properties"]["tags"], json!(["a", "b"]));
        assert_eq!(f[0]["properties"]["name"], "pioneer \"square\"");
        assert!(f[1].get("id").is_none(), "no id member without a key");
        assert_eq!(f[1]["properties"], json!({}));
        assert_eq!(f[1]["geometry"]["coordinates"][1][1], json!([0.2, 0.4]));
        // The reader of this crate takes it back.
        let gj: geojson::GeoJson = text.parse().unwrap();
        assert!(matches!(gj, geojson::GeoJson::FeatureCollection(_)));
    }

    #[test]
    fn an_empty_collection_is_still_valid() {
        let w = GeoJsonWriter::new(Vec::new(), Framing::Collection).unwrap();
        let text = String::from_utf8(w.finish().unwrap()).unwrap();
        let v: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(v, json!({"type": "FeatureCollection", "features": []}));
    }

    #[test]
    fn lines_are_one_feature_each() {
        let mut w = GeoJsonWriter::new(Vec::new(), Framing::Lines).unwrap();
        for i in 0..3 {
            w.write(
                Some(&format!("k{i}")),
                &parse(&format!("LINESTRING(0 0,{i} 1)")).unwrap(),
                &props(json!({"n": i})),
            )
            .unwrap();
        }
        let text = String::from_utf8(w.finish().unwrap()).unwrap();
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines.len(), 3);
        for (i, line) in lines.iter().enumerate() {
            let v: Value = serde_json::from_str(line).unwrap();
            assert_eq!(v["type"], "Feature");
            assert_eq!(v["id"], format!("k{i}"));
            assert_eq!(v["properties"]["n"], json!(i));
        }
    }

    /// Stored WKT → GeoJSON coordinates → WKT is the identity.
    #[test]
    fn coordinates_survive_the_round_trip() {
        let wkt =
            "POLYGON((-122.678 45.518,-122.6770001 45.518,-122.677 45.5190123,-122.678 45.518))";
        let mut w = GeoJsonWriter::new(Vec::new(), Framing::Lines).unwrap();
        w.write(None, &parse(wkt).unwrap(), &Map::new()).unwrap();
        let text = String::from_utf8(w.finish().unwrap()).unwrap();
        let f: geojson::Feature = text.trim().parse().unwrap();
        let back: Geometry<f64> = f.geometry.unwrap().try_into().unwrap();
        assert_eq!(to_wkt(&back), wkt);
    }
}
