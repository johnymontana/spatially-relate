//! The theme runners, and what they share: opening a source, bounding a
//! geometry's size, and reporting a write that stopped.

pub mod divisions;
pub mod features;
pub mod transportation;

use geo::{Geometry, Rect};
use relate_geo::simplify::{enforce_vertex_cap, simplify_m};
use relate_geo::StoredGeometry;
use relate_geo_io::{Crs, FeatureSource, ReadOptions, Schema};
use serde_json::{Map, Value};
use std::path::{Path, PathBuf};

use crate::source_err;

/// The most text one geometry may take. A `write_cypher` call carries at
/// most 8 MiB; a row that would not fit even alone is skipped by name
/// instead of failing the run.
const MAX_GEOM_BYTES: usize = 6 * 1024 * 1024;

/// Open `path` through the one reader door, with the bbox as its clip
/// hint (row groups outside it are never read) and `columns` as its
/// projection, and check the data is what Overture publishes: WGS 84.
pub fn open(
    path: &Path,
    bbox: Option<Rect<f64>>,
    columns: Option<Vec<String>>,
) -> Result<(Box<dyn FeatureSource>, Schema), String> {
    let options = ReadOptions {
        columns,
        clip: bbox,
        ..Default::default()
    };
    let mut source = relate_geo_io::open(path, &options).map_err(|e| source_err(path, e))?;
    if bbox.is_none() && relate_geo_io::is_remote(path) {
        // The reader refuses to stream a remote source without a clip.
        // Hear that from it now, before every footer of a release is
        // fetched to describe a source that will not be read.
        drop(source.features().map_err(|e| source_err(path, e))?);
    }
    let schema = source.schema().map_err(|e| source_err(path, e))?;
    check_wgs84(&schema, &path.display().to_string())?;
    Ok((source, schema))
}

/// One input of a theme — a `type=…` directory of a release, a file, a
/// directory of part files — opened afresh for every pass over it.
///
/// The themes that take several passes ([`divisions`],
/// [`transportation`]) read through this, so a caller with its own
/// reader drives the same passes: the browser bridge fetches a pass's
/// byte ranges first and answers `open` from them, and the junction
/// table, the arcs and the hierarchy are built by the code below either
/// way.
pub trait Input {
    /// How the input is named in messages, the run record and the
    /// headline.
    fn label(&self) -> String;

    /// A new source over the input, with `clip` as the reader's hint and
    /// `columns` as its projection ([`open`]'s arguments), and its
    /// schema, checked to be WGS 84.
    fn open(
        &mut self,
        clip: Option<Rect<f64>>,
        columns: Option<Vec<String>>,
    ) -> Result<(Box<dyn FeatureSource>, Schema), String>;
}

/// A path as an [`Input`]: whatever [`relate_geo_io::open`] reads.
pub struct PathInput(pub PathBuf);

impl Input for PathInput {
    fn label(&self) -> String {
        self.0.display().to_string()
    }

    fn open(
        &mut self,
        clip: Option<Rect<f64>>,
        columns: Option<Vec<String>>,
    ) -> Result<(Box<dyn FeatureSource>, Schema), String> {
        open(&self.0, clip, columns)
    }
}

/// A read of `input` that failed, named (see [`source_err`]).
pub fn input_err(input: &dyn Input, e: impl std::fmt::Display) -> String {
    source_err(Path::new(&input.label()), e)
}

/// Overture publishes WGS 84; a file in anything else is geo-import's
/// job (`--srid`). The caller names the source in the error.
pub fn check_wgs84(schema: &Schema, label: &str) -> Result<(), String> {
    if let Some(crs) = schema.crs.as_ref().filter(|c| **c != Crs::Wgs84) {
        return Err(format!(
            "{label} is in {}; Overture data is WGS 84 (use geo-import for other GeoParquet \
             files)",
            crs.label()
        ));
    }
    Ok(())
}

/// The columns of `wanted` the source has (a projection may only name
/// columns that exist).
pub fn present_columns(schema: &Schema, wanted: &[&str]) -> Vec<String> {
    wanted
        .iter()
        .filter(|w| schema.has_column(w) != Some(false))
        .map(|w| w.to_string())
        .collect()
}

/// The stored row of one feature: simplify when asked, hold to the
/// vertex cap, encode. `Err` names the feature and why it cannot be
/// stored; the caller skips and counts it.
pub fn feature_row(
    what: &str,
    key: &str,
    geometry: &Geometry<f64>,
    props: Map<String, Value>,
    simplify_tolerance_m: f64,
    max_vertices: usize,
) -> Result<Value, String> {
    if key.is_empty() {
        return Err(format!("a {what} without an id"));
    }
    let named = |e: String| format!("{what} '{key}': {e}");
    let geometry = simplify_m(geometry, simplify_tolerance_m);
    let geometry =
        enforce_vertex_cap(&geometry, key, max_vertices).map_err(|e| named(e.to_string()))?;
    let stored = StoredGeometry::encode(&geometry).map_err(|e| named(e.to_string()))?;
    if stored.geom.len() > MAX_GEOM_BYTES {
        return Err(named(format!(
            "its geometry is {} MiB of WKT, more than one write can carry; lower \
             --max-vertices or set --simplify-m",
            stored.geom.len() / (1024 * 1024)
        )));
    }
    Ok(stored.row(key, None, props, Map::new()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use relate_geo::wkt_io::parse;
    use serde_json::json;

    #[test]
    fn a_row_carries_the_convention_and_the_props() {
        let g = parse("POLYGON((0 0,0.001 0,0.001 0.001,0 0.001,0 0))").unwrap();
        let mut props = Map::new();
        props.insert("name".into(), json!("Block"));
        props.insert("key".into(), json!("a source column called key"));
        let row = feature_row("building", "b1", &g, props, 0.0, 50_000).unwrap();
        assert_eq!(row["key"], "b1");
        assert_eq!(row["geomType"], "Polygon");
        assert!(row["areaM2"].as_f64().unwrap() > 10_000.0);
        assert_eq!(row["props"]["name"], "Block");
        // F-02: a source column cannot replace the merge key.
        assert_eq!(row["props"]["src_key"], "a source column called key");
        assert!(row["props"].get("key").is_none());
    }

    /// A country is a mainland and thousands of islands. Its row must
    /// take a moment, not minutes (the encoder re-measures the largest
    /// part seen so far for every part after it).
    #[test]
    fn a_multipolygon_of_many_parts_is_stored_quickly_and_whole() {
        let ring = |cx: f64, cy: f64, r: f64, n: usize| -> String {
            let pts: Vec<String> = (0..=n)
                .map(|i| {
                    let a = (i % n) as f64 * std::f64::consts::TAU / n as f64;
                    format!("{} {}", cx + r * a.cos(), cy + r * a.sin())
                })
                .collect();
            format!("(({}))", pts.join(","))
        };
        // The mainland first, as the sources have it: 40,000 vertices,
        // then 4,000 islands.
        let mut parts = vec![ring(0.0, 40.0, 5.0, 40_000)];
        for i in 0..4_000 {
            let (col, line) = ((i % 100) as f64, (i / 100) as f64);
            parts.push(ring(10.0 + col * 0.1, 30.0 + line * 0.1, 0.02, 8));
        }
        let country = parse(&format!("MULTIPOLYGON({})", parts.join(","))).unwrap();
        let started = std::time::Instant::now();
        let row = feature_row("division", "tl", &country, Map::new(), 0.0, 0).unwrap();
        let took = started.elapsed();
        assert!(
            took < std::time::Duration::from_secs(20),
            "one country took {took:?}"
        );
        assert_eq!(row["geomType"], "MultiPolygon");
        // Nothing was dropped: every part is in the WKT.
        let wkt = row["geom"].as_str().unwrap();
        assert_eq!(wkt.matches("((").count(), 4_001);
        assert!(row["areaM2"].as_f64().unwrap() > 7.0e11);
        // The representative point is in the mainland.
        let (lon, lat) = (row["lon"].as_f64().unwrap(), row["lat"].as_f64().unwrap());
        assert!(lon.abs() < 1.0 && (lat - 40.0).abs() < 1.0, "{lon} {lat}");
    }

    #[test]
    fn what_cannot_be_stored_is_named() {
        let g = parse("POINT(0 0)").unwrap();
        let e = feature_row("place", "", &g, Map::new(), 0.0, 0).unwrap_err();
        assert_eq!(e, "a place without an id");
        let off = parse("POINT(200 95)").unwrap();
        let e = feature_row("place", "p9", &off, Map::new(), 0.0, 0).unwrap_err();
        assert!(e.starts_with("place 'p9': "), "{e}");
        // A ring that cannot be brought under the cap is refused by name.
        let ring: Vec<String> = (0..=400)
            .map(|i| {
                let a = f64::from(i) * std::f64::consts::TAU / 400.0;
                format!("{} {}", 10.0 * a.cos(), 10.0 * a.sin())
            })
            .collect();
        let circle = parse(&format!("POLYGON(({},{}))", ring.join(","), ring[0])).unwrap();
        let e = feature_row("division", "d1", &circle, Map::new(), 0.0, 2).unwrap_err();
        assert!(e.starts_with("division 'd1': "), "{e}");
        assert!(feature_row("division", "d1", &circle, Map::new(), 0.0, 50).is_ok());
    }
}
