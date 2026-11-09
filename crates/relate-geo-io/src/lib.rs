//! `relate-geo-io` — format readers and writers (plan §5). One
//! [`FeatureSource`] trait; the readers ship behind cargo features so a
//! package links only what it reads.

pub mod csv_wkt;
pub mod csv_writer;
#[cfg(feature = "flatgeobuf")]
pub mod flatgeobuf;
pub mod geojson_reader;
pub mod geojson_writer;
#[cfg(feature = "geopackage")]
pub mod geopackage;
#[cfg(feature = "geoparquet")]
pub mod geoparquet;
#[cfg(feature = "gpx")]
pub mod gpx;
#[cfg(feature = "shapefile")]
pub mod shapefile;
#[cfg(any(feature = "geopackage", feature = "geoparquet"))]
pub mod wkb;

use geo::Rect;
use relate_geo::model::Feature;
use std::io;

/// A read window (plan §3.3): bbox clip, offset, limit. Every reader
/// honours it so a run that would exceed its budget can be resumed.
#[derive(Debug, Clone, Default)]
pub struct Window {
    pub bbox: Option<Rect<f64>>,
    pub offset: usize,
    pub limit: Option<usize>,
}

impl Window {
    /// Parse a `--bbox minLon,minLat,maxLon,maxLat` flag value.
    pub fn parse_bbox(s: &str) -> Result<Rect<f64>, String> {
        let parts: Vec<&str> = s.split(',').collect();
        if parts.len() != 4 {
            return Err(format!(
                "--bbox expects minLon,minLat,maxLon,maxLat, got '{s}'"
            ));
        }
        let n = |p: &str| {
            p.trim()
                .parse::<f64>()
                .map_err(|e| format!("--bbox number '{p}': {e}"))
        };
        let (minx, miny) = (n(parts[0])?, n(parts[1])?);
        let (maxx, maxy) = (n(parts[2])?, n(parts[3])?);
        if minx > maxx || miny > maxy {
            return Err(format!("--bbox min exceeds max in '{s}'"));
        }
        Ok(Rect::new(
            geo::Coord { x: minx, y: miny },
            geo::Coord { x: maxx, y: maxy },
        ))
    }
}

/// What a source can tell about itself before the rows stream (plan §5):
/// property names and the source CRS, so the importer can reproject.
#[derive(Debug, Clone, Default)]
pub struct Schema {
    /// Property names in source order.
    pub props: Vec<String>,
    /// The source's EPSG code when the format declares one.
    pub srid: Option<i64>,
}

/// One format reader (plan §5). `read` streams features through the
/// window; `bbox_hint` lets an importer plan its windows.
pub trait FeatureSource {
    fn schema(&mut self) -> io::Result<Schema>;
    fn bbox_hint(&self) -> Option<Rect<f64>>;
    fn read(
        &mut self,
        window: &Window,
    ) -> io::Result<Box<dyn Iterator<Item = io::Result<Feature>> + '_>>;
}

/// Whether a feature's bbox falls inside the window's bbox clip.
pub(crate) fn in_clip(f: &Feature, window: &Window) -> bool {
    let Some(clip) = &window.bbox else {
        return true;
    };
    use geo::BoundingRect;
    let Some(r) = f.geometry.bounding_rect() else {
        return false;
    };
    !(r.max().x < clip.min().x
        || r.min().x > clip.max().x
        || r.max().y < clip.min().y
        || r.min().y > clip.max().y)
}
