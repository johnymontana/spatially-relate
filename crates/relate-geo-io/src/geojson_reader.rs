//! The GeoJSON reader: a `FeatureCollection` (or a bare `Feature` or
//! geometry), feature `id` or an explicit property as the merge key, all
//! properties carried through. GeoJSON is always WGS 84 lon/lat (RFC
//! 7946), so no reprojection applies unless `--srid` overrides.

use geo::{Geometry, Rect};
use relate_geo::model::Feature;
use serde_json::{Map, Value};
use std::fs::File;
use std::io::{self, BufReader};
use std::path::PathBuf;

use crate::{in_clip, FeatureSource, Schema, Window};

pub struct GeoJsonSource {
    path: PathBuf,
    /// The property to use as the merge key (`--key`), falling back to the
    /// feature's `id`, then to a content hash.
    key_prop: Option<String>,
    /// The property allow-list (`--props`); empty means all.
    props_allow: Vec<String>,
}

impl GeoJsonSource {
    pub fn new(
        path: impl Into<PathBuf>,
        key_prop: Option<String>,
        props_allow: Vec<String>,
    ) -> Self {
        Self {
            path: path.into(),
            key_prop,
            props_allow,
        }
    }

    fn load(&mut self) -> io::Result<geojson::GeoJson> {
        let f = File::open(&self.path)?;
        geojson::GeoJson::from_reader(BufReader::new(f))
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e.to_string()))
    }

    fn features(&mut self) -> io::Result<Vec<geojson::Feature>> {
        Ok(match self.load()? {
            geojson::GeoJson::FeatureCollection(fc) => fc.features,
            geojson::GeoJson::Feature(f) => vec![f],
            geojson::GeoJson::Geometry(g) => vec![geojson::Feature {
                bbox: g.bbox.clone(),
                geometry: Some(g),
                id: None,
                properties: None,
                foreign_members: None,
            }],
        })
    }

    fn keep_props(&self, props: Option<Map<String, Value>>) -> Map<String, Value> {
        let props = props.unwrap_or_default();
        if self.props_allow.is_empty() {
            return props;
        }
        props
            .into_iter()
            .filter(|(k, _)| self.props_allow.iter().any(|a| a == k))
            .collect()
    }

    fn one(&self, f: geojson::Feature) -> io::Result<Option<Feature>> {
        let Some(g) = f.geometry else {
            return Ok(None); // a feature without geometry is not spatial
        };
        let geom = Geometry::try_from(&g)
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e.to_string()))?;
        let mut props = self.keep_props(f.properties);
        let key = self
            .key_prop
            .as_ref()
            .and_then(|k| props.get(k).and_then(value_key))
            .or_else(|| f.id.as_ref().and_then(id_key))
            .unwrap_or_else(|| Feature::content_key(&geom));
        if let Some(kp) = &self.key_prop {
            props.remove(kp);
        }
        Ok(Some(Feature {
            key,
            geometry: geom,
            props,
        }))
    }
}

fn id_key(id: &geojson::feature::Id) -> Option<String> {
    match id {
        geojson::feature::Id::String(s) => Some(s.clone()),
        geojson::feature::Id::Number(n) => Some(n.to_string()),
    }
}

fn value_key(v: &Value) -> Option<String> {
    match v {
        Value::String(s) => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    }
}

impl FeatureSource for GeoJsonSource {
    fn schema(&mut self) -> io::Result<Schema> {
        let feats = self.features()?;
        let mut props = Vec::new();
        for f in &feats {
            if let Some(p) = &f.properties {
                for k in p.keys() {
                    if !props.contains(k) {
                        props.push(k.clone());
                    }
                }
            }
        }
        Ok(Schema {
            props,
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
        let feats = self.features()?;
        let window = window.clone();
        let mut seen = 0usize;
        let mut emitted = 0usize;
        let iter = feats.into_iter().filter_map(move |f| {
            // offset/limit count against clipped features, so a windowed
            // resume with the same --bbox continues exactly.
            match self.one(f) {
                Ok(Some(feat)) if in_clip(&feat, &window) => {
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
                }
                Ok(_) => None,
                Err(e) => Some(Err(e)),
            }
        });
        Ok(Box::new(iter))
    }
}

/// Read a whole GeoJSON source into memory (tests and small fixtures).
#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn tmp_geojson(text: &str) -> tempfile::NamedTempFile {
        let mut f = tempfile::NamedTempFile::new().unwrap();
        f.write_all(text.as_bytes()).unwrap();
        f
    }

    #[test]
    fn reads_a_feature_collection() {
        let f = tmp_geojson(
            r#"{"type":"FeatureCollection","features":[
              {"type":"Feature","id":"a","properties":{"name":"one"},
               "geometry":{"type":"Point","coordinates":[-122.67,45.52]}},
              {"type":"Feature","properties":{"name":"two","n":2},
               "geometry":{"type":"Point","coordinates":[-122.68,45.53]}}
            ]}"#,
        );
        let mut src = GeoJsonSource::new(f.path(), None, vec![]);
        let rows: Vec<_> = src.read(&Window::default()).unwrap().collect();
        assert_eq!(rows.len(), 2);
        let a = rows[0].as_ref().unwrap();
        assert_eq!(a.key, "a");
        assert_eq!(a.props["name"], "one");
        let b = rows[1].as_ref().unwrap();
        assert_eq!(b.key.len(), 64); // sha-256 content key
    }

    #[test]
    fn key_prop_and_allow_list() {
        let f = tmp_geojson(
            r#"{"type":"Feature","properties":{"parcel_id":"R123","junk":1},
             "geometry":{"type":"Point","coordinates":[0,0]}}"#,
        );
        let mut src =
            GeoJsonSource::new(f.path(), Some("parcel_id".into()), vec!["parcel_id".into()]);
        let rows: Vec<_> = src.read(&Window::default()).unwrap().collect();
        let f0 = rows[0].as_ref().unwrap();
        assert_eq!(f0.key, "R123");
        assert!(f0.props.is_empty(), "key prop is consumed, junk filtered");
    }

    #[test]
    fn window_clips_and_pages() {
        let f = tmp_geojson(
            r#"{"type":"FeatureCollection","features":[
              {"type":"Feature","id":"a","properties":{},"geometry":{"type":"Point","coordinates":[0,0]}},
              {"type":"Feature","id":"b","properties":{},"geometry":{"type":"Point","coordinates":[1,1]}},
              {"type":"Feature","id":"c","properties":{},"geometry":{"type":"Point","coordinates":[9,9]}}
            ]}"#,
        );
        let clip = Window::parse_bbox("-1,-1,2,2").unwrap();
        let w = Window {
            bbox: Some(clip),
            offset: 1,
            limit: None,
        };
        let mut src = GeoJsonSource::new(f.path(), None, vec![]);
        let rows: Vec<_> = src.read(&w).unwrap().collect();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].as_ref().unwrap().key, "b");
    }
}
