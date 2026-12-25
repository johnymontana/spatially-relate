//! The GPX reader: each track is one feature — a `LineString` when it has
//! one segment, a `MultiLineString` when it has several, so a pause in
//! recording (a new `<trkseg>`) stays a gap instead of becoming a straight
//! line across it. Routes are `LineString`s, waypoints are `Point`s. GPX
//! is always WGS 84 lon/lat and has no feature ids.
//!
//! The `gpx` crate parses the document as a whole; features are then
//! handed out one at a time by consuming that document, so there is never
//! a second copy.

use geo::{Coord, Geometry, LineString, MultiLineString, Point, Rect};
use relate_geo::crs::Crs;
use relate_geo::model::Feature;
use serde_json::{Map, Value};
use std::io;

use crate::{
    fatal, Column, ColumnType, FeatureIter, FeatureSource, Input, ReadOptions, ReadStats, Schema,
};

pub struct GpxSource {
    input: Input,
    opts: ReadOptions,
    stats: ReadStats,
}

impl GpxSource {
    pub fn new(path: impl Into<std::path::PathBuf>, opts: &ReadOptions) -> Self {
        Self {
            input: Input::Path(path.into()),
            opts: opts.clone(),
            stats: ReadStats::default(),
        }
    }

    /// A GPX document held in memory (see [`crate::open_bytes`]).
    pub fn from_bytes(bytes: Vec<u8>, opts: &ReadOptions) -> Self {
        Self {
            input: Input::Bytes(bytes.into()),
            opts: opts.clone(),
            stats: ReadStats::default(),
        }
    }
}

fn put(props: &mut Map<String, Value>, opts: &ReadOptions, name: &str, value: Option<String>) {
    if let Some(v) = value {
        if opts.wants(name) {
            props.insert(name.into(), Value::String(v));
        }
    }
}

/// Track matcher input. Preserve even one-sample parts so every index
/// still refers to the source. Never hand document metadata or parser
/// errors containing private input to the caller.
pub fn track_parts(bytes: &[u8]) -> io::Result<Vec<LineString>> {
    let doc = gpx::read(bytes).map_err(|_| fatal("invalid GPX track"))?;
    let mut parts = vec![];
    for track in doc.tracks {
        for segment in track.segments {
            parts.push(LineString(
                segment.points.iter().map(|p| p.point().0).collect(),
            ));
        }
    }
    for route in doc.routes {
        parts.push(route.linestring());
    }
    Ok(parts)
}

/// A track's segments as a geometry: segments of fewer than two points
/// are not lines and are dropped; `None` when nothing is left.
fn track_geometry(segments: Vec<gpx::TrackSegment>) -> Option<Geometry<f64>> {
    let mut lines: Vec<LineString<f64>> = segments
        .into_iter()
        .map(|seg| {
            LineString(
                seg.points
                    .iter()
                    .map(|w| w.point().0)
                    .collect::<Vec<Coord<f64>>>(),
            )
        })
        .filter(|l| l.0.len() >= 2)
        .collect();
    match lines.len() {
        0 => None,
        1 => Some(Geometry::LineString(lines.remove(0))),
        _ => Some(Geometry::MultiLineString(MultiLineString(lines))),
    }
}

impl FeatureSource for GpxSource {
    fn schema(&mut self) -> io::Result<Schema> {
        let col = |name: &str, ty| Column {
            name: name.into(),
            ty: Some(ty),
        };
        Ok(Schema {
            format: "GPX",
            columns: vec![
                col("kind", ColumnType::String),
                col("name", ColumnType::String),
                col("type", ColumnType::String),
                col("desc", ColumnType::String),
                col("ele", ColumnType::Float),
                col("time", ColumnType::String),
            ],
            crs: Some(self.opts.assume_crs.clone().unwrap_or(Crs::Wgs84)),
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
        let doc = gpx::read(self.input.reader()?).map_err(|e| fatal(format!("not GPX: {e}")))?;
        self.stats = ReadStats {
            files: 1,
            ..ReadStats::default()
        };
        // One shared counter for the three kinds, each consumed in turn.
        let stats = std::cell::RefCell::new(&mut self.stats);
        let opts = &self.opts;
        let gpx::Gpx {
            tracks,
            routes,
            waypoints,
            ..
        } = doc;
        let stats = std::rc::Rc::new(stats);
        let (s1, s2, s3) = (stats.clone(), stats.clone(), stats);
        let tracks = tracks.into_iter().filter_map(move |track| {
            let mut stats = s1.borrow_mut();
            stats.rows_scanned += 1;
            let Some(geometry) = track_geometry(track.segments) else {
                stats.rows_without_geometry += 1;
                return None;
            };
            let mut props = Map::new();
            put(&mut props, opts, "kind", Some("track".into()));
            put(&mut props, opts, "name", track.name);
            put(&mut props, opts, "type", track.type_);
            put(&mut props, opts, "desc", track.description);
            Some(Ok(Feature {
                key: String::new(),
                geometry,
                props,
            }))
        });
        let routes = routes.into_iter().filter_map(move |route| {
            let mut stats = s2.borrow_mut();
            stats.rows_scanned += 1;
            if route.points.len() < 2 {
                stats.rows_without_geometry += 1;
                return None;
            }
            let geometry = Geometry::LineString(route.linestring());
            let mut props = Map::new();
            put(&mut props, opts, "kind", Some("route".into()));
            put(&mut props, opts, "name", route.name);
            put(&mut props, opts, "type", route.type_);
            put(&mut props, opts, "desc", route.description);
            Some(Ok(Feature {
                key: String::new(),
                geometry,
                props,
            }))
        });
        let waypoints = waypoints.into_iter().map(move |wpt| {
            s3.borrow_mut().rows_scanned += 1;
            let geometry = Geometry::Point(Point(wpt.point().0));
            let mut props = Map::new();
            put(&mut props, opts, "kind", Some("waypoint".into()));
            if let Some(ele) = wpt.elevation.and_then(serde_json::Number::from_f64) {
                if opts.wants("ele") {
                    props.insert("ele".into(), Value::Number(ele));
                }
            }
            let time = wpt.time.and_then(|t| t.format().ok());
            put(&mut props, opts, "name", wpt.name);
            put(&mut props, opts, "type", wpt.type_);
            put(&mut props, opts, "desc", wpt.description);
            put(&mut props, opts, "time", time);
            Ok(Feature {
                key: String::new(),
                geometry,
                props,
            })
        });
        Ok(Box::new(tracks.chain(routes).chain(waypoints)))
    }

    fn stats(&self) -> ReadStats {
        self.stats.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    const GPX: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<gpx version="1.1" creator="test" xmlns="http://www.topografix.com/GPX/1/1">
  <wpt lat="45.52" lon="-122.67"><name>pioneer</name><desc>courthouse</desc><ele>12.5</ele></wpt>
  <trk><name>morning loop</name><type>run</type>
    <trkseg>
      <trkpt lat="45.52" lon="-122.67"></trkpt>
      <trkpt lat="45.53" lon="-122.68"></trkpt>
    </trkseg>
    <trkseg>
      <trkpt lat="45.54" lon="-122.69"></trkpt>
      <trkpt lat="45.55" lon="-122.70"></trkpt>
    </trkseg>
  </trk>
  <trk><name>one piece</name>
    <trkseg>
      <trkpt lat="45.50" lon="-122.60"></trkpt>
      <trkpt lat="45.51" lon="-122.61"></trkpt>
    </trkseg>
    <trkseg><trkpt lat="45.90" lon="-122.90"></trkpt></trkseg>
  </trk>
  <trk><name>nothing recorded</name><trkseg></trkseg></trk>
  <rte><name>scenic</name>
    <rtept lat="45.52" lon="-122.67"></rtept>
    <rtept lat="45.60" lon="-122.60"></rtept>
  </rte>
</gpx>"#;

    fn tmp_gpx() -> tempfile::NamedTempFile {
        let mut f = tempfile::Builder::new().suffix(".gpx").tempfile().unwrap();
        f.write_all(GPX.as_bytes()).unwrap();
        f
    }

    #[test]
    fn tracks_routes_waypoints() {
        let f = tmp_gpx();
        let mut src = GpxSource::new(f.path(), &ReadOptions::default());
        assert_eq!(src.schema().unwrap().crs, Some(Crs::Wgs84));
        let rows: Vec<_> = src.features().unwrap().collect();
        assert_eq!(rows.len(), 4);

        let track = rows[0].as_ref().unwrap();
        assert_eq!(track.key, "", "GPX has no feature ids");
        assert_eq!(track.props["name"], "morning loop");
        assert_eq!(track.props["type"], "run");
        assert_eq!(track.props["kind"], "track");

        let route = rows[2].as_ref().unwrap();
        assert_eq!(route.props["name"], "scenic");
        assert_eq!(route.props["kind"], "route");
        assert!(matches!(route.geometry, Geometry::LineString(_)));

        let wpt = rows[3].as_ref().unwrap();
        assert_eq!(wpt.props["name"], "pioneer");
        assert_eq!(wpt.props["desc"], "courthouse");
        assert_eq!(wpt.props["ele"], Value::from(12.5));
        let Geometry::Point(p) = &wpt.geometry else {
            panic!("waypoint must be a point");
        };
        assert_eq!((p.x(), p.y()), (-122.67, 45.52));

        let stats = src.stats();
        assert_eq!(stats.rows_scanned, 5);
        assert_eq!(stats.rows_without_geometry, 1, "the empty track");
    }

    /// Review §8.9: a pause between segments is a gap, not a straight
    /// line from where recording stopped to where it resumed.
    #[test]
    fn track_segments_stay_separate() {
        let f = tmp_gpx();
        let mut src = GpxSource::new(f.path(), &ReadOptions::default());
        let rows: Vec<_> = src.features().unwrap().collect();
        let Geometry::MultiLineString(mls) = &rows[0].as_ref().unwrap().geometry else {
            panic!("two segments must be a MultiLineString");
        };
        assert_eq!(mls.0.len(), 2);
        assert_eq!(mls.0[0].0.len(), 2);
        assert_eq!(
            mls.0[1].0[0],
            Coord {
                x: -122.69,
                y: 45.54
            }
        );
        // One real segment plus a one-point stub: a plain LineString.
        let Geometry::LineString(ls) = &rows[1].as_ref().unwrap().geometry else {
            panic!("one usable segment is a LineString");
        };
        assert_eq!(ls.0.len(), 2);
    }

    #[test]
    fn features_are_handed_out_lazily() {
        let f = tmp_gpx();
        let mut src = GpxSource::new(f.path(), &ReadOptions::default());
        {
            let mut it = src.features().unwrap();
            assert!(it.next().unwrap().is_ok());
        }
        assert_eq!(src.stats().rows_scanned, 1);
    }
}
