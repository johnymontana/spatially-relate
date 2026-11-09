//! The GPX reader: tracks become one `LineString` feature per track (all
//! segments concatenated), routes become `LineString` features, waypoints
//! become `Point` features. GPX is always WGS 84 lon/lat.

use geo::{Coord, Geometry, LineString, Point, Rect};
use relate_geo::model::Feature;
use serde_json::{Map, Value};
use std::fs::File;
use std::io::{self, BufReader};
use std::path::PathBuf;

use crate::{in_clip, FeatureSource, Schema, Window};

pub struct GpxSource {
    path: PathBuf,
}

impl GpxSource {
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self { path: path.into() }
    }

    fn load(&self) -> io::Result<Vec<Feature>> {
        let gpx = gpx::read(BufReader::new(File::open(&self.path)?))
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e.to_string()))?;
        let mut out = Vec::new();
        for (i, track) in gpx.tracks.iter().enumerate() {
            let coords: Vec<Coord<f64>> = track
                .segments
                .iter()
                .flat_map(|seg| seg.points.iter().map(|w| w.point().0))
                .collect();
            if coords.is_empty() {
                continue;
            }
            let geom = Geometry::LineString(LineString(coords));
            let mut props = Map::new();
            put(&mut props, "name", &track.name);
            put(&mut props, "type", &track.type_);
            put(&mut props, "desc", &track.description);
            let key = track.name.clone().unwrap_or_else(|| i.to_string());
            out.push(Feature {
                key,
                geometry: geom,
                props,
            });
        }
        for (i, route) in gpx.routes.iter().enumerate() {
            if route.points.is_empty() {
                continue;
            }
            let geom = Geometry::LineString(route.linestring());
            let mut props = Map::new();
            put(&mut props, "name", &route.name);
            put(&mut props, "type", &route.type_);
            put(&mut props, "desc", &route.description);
            let key = route.name.clone().unwrap_or_else(|| i.to_string());
            out.push(Feature {
                key,
                geometry: geom,
                props,
            });
        }
        for wpt in &gpx.waypoints {
            let geom = Geometry::Point(Point(wpt.point().0));
            let mut props = Map::new();
            put(&mut props, "name", &wpt.name);
            put(&mut props, "desc", &wpt.description);
            if let Some(ele) = wpt.elevation {
                if let Some(n) = serde_json::Number::from_f64(ele) {
                    props.insert("ele".into(), Value::Number(n));
                }
            }
            let key = wpt
                .name
                .clone()
                .unwrap_or_else(|| Feature::content_key(&geom));
            out.push(Feature {
                key,
                geometry: geom,
                props,
            });
        }
        Ok(out)
    }
}

fn put(props: &mut Map<String, Value>, name: &str, value: &Option<String>) {
    if let Some(v) = value {
        props.insert(name.into(), Value::String(v.clone()));
    }
}

impl FeatureSource for GpxSource {
    fn schema(&mut self) -> io::Result<Schema> {
        Ok(Schema {
            props: vec!["name".into(), "type".into(), "desc".into(), "ele".into()],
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
        let feats = self.load()?;
        let window = window.clone();
        let mut seen = 0usize;
        let mut emitted = 0usize;
        let iter = feats.into_iter().filter_map(move |f| {
            if !in_clip(&f, &window) {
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
            Some(Ok(f))
        });
        Ok(Box::new(iter))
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
  <rte><name>scenic</name>
    <rtept lat="45.52" lon="-122.67"></rtept>
    <rtept lat="45.60" lon="-122.60"></rtept>
  </rte>
</gpx>"#;

    fn tmp_gpx() -> tempfile::NamedTempFile {
        let mut f = tempfile::NamedTempFile::new().unwrap();
        f.write_all(GPX.as_bytes()).unwrap();
        f
    }

    #[test]
    fn tracks_routes_waypoints() {
        let f = tmp_gpx();
        let mut src = GpxSource::new(f.path());
        assert_eq!(src.schema().unwrap().srid, Some(4326));
        let rows: Vec<_> = src.read(&Window::default()).unwrap().collect();
        assert_eq!(rows.len(), 3);

        let track = rows[0].as_ref().unwrap();
        assert_eq!(track.key, "morning loop");
        assert_eq!(track.props["type"], "run");
        let Geometry::LineString(ls) = &track.geometry else {
            panic!("track must be one LineString");
        };
        assert_eq!(ls.0.len(), 4, "segments concatenated");

        let route = rows[1].as_ref().unwrap();
        assert_eq!(route.key, "scenic");
        assert!(matches!(route.geometry, Geometry::LineString(_)));

        let wpt = rows[2].as_ref().unwrap();
        assert_eq!(wpt.key, "pioneer");
        assert_eq!(wpt.props["desc"], "courthouse");
        assert_eq!(wpt.props["ele"], Value::from(12.5));
        let Geometry::Point(p) = &wpt.geometry else {
            panic!("waypoint must be a point");
        };
        assert_eq!((p.x(), p.y()), (-122.67, 45.52));
    }

    #[test]
    fn window_clips() {
        let f = tmp_gpx();
        let mut src = GpxSource::new(f.path());
        // Only the route's tail fits this clip; the track stays below it
        // and the waypoint below that.
        let clip = Window::parse_bbox("-122.62,45.58,-122.58,45.62").unwrap();
        let rows: Vec<_> = src
            .read(&Window {
                bbox: Some(clip),
                offset: 0,
                limit: None,
            })
            .unwrap()
            .collect();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].as_ref().unwrap().key, "scenic");
    }
}
