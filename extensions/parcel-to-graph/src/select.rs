//! Which parcels a run reads: the areas, the box and the polygon, and the
//! `--offset`/`--max-rows` window over what passes them (no session).
//!
//! Parcels that pass the selection are numbered from 0 in release order,
//! across files. A run takes `--max-rows` of them from `--offset`, so a
//! sequence of windows that follows each run's `nextOffset` writes what
//! one full run writes.

use crate::contract::Area;
use crate::source::Part;
use geo::{BoundingRect, Geometry, Intersects, MultiPolygon, Rect, Validation};
use relate_geo::Feature;
use relate_geo_io::{is_record_error, rects_intersect};
use serde_json::Value;
use std::io;

/// Skip reasons kept word for word (the run record keeps the first 20).
const KEPT_REASONS: usize = 24;

/// What `--area`, `--bbox` and `--polygon` ask for. A parcel passes when
/// it is in any of the areas, and in the box, and in the polygon.
#[derive(Debug, Clone, Default)]
pub struct Selection {
    pub areas: Vec<Area>,
    pub bbox: Option<Rect<f64>>,
    /// Each with its bounds. Shapes of one file may overlap.
    pub polygons: Vec<(Rect<f64>, MultiPolygon<f64>)>,
    /// The box that row groups are pruned on.
    pub clip: Option<Rect<f64>>,
}

impl Selection {
    pub fn new(
        areas: Vec<Area>,
        bbox: Option<Rect<f64>>,
        polygons: Vec<MultiPolygon<f64>>,
    ) -> Result<Self, String> {
        let polygons = polygons
            .into_iter()
            .map(|p| {
                let bounds = p.bounding_rect().ok_or("--polygon must not be empty")?;
                let wgs84 = bounds.min().x >= -180.0
                    && bounds.max().x <= 180.0
                    && bounds.min().y >= -90.0
                    && bounds.max().y <= 90.0;
                if !wgs84 || !p.is_valid() {
                    return Err(
                        "--polygon needs valid rings in WGS 84 longitude and latitude".to_string(),
                    );
                }
                Ok((bounds, p))
            })
            .collect::<Result<Vec<_>, String>>()?;
        let around = polygons.iter().map(|(b, _)| *b).reduce(|a, b| {
            let low = geo::coord! { x: a.min().x.min(b.min().x), y: a.min().y.min(b.min().y) };
            let high = geo::coord! { x: a.max().x.max(b.max().x), y: a.max().y.max(b.max().y) };
            Rect::new(low, high)
        });
        // With both, a parcel must meet each, so either box may prune.
        let clip = around.or(bbox);
        Ok(Self {
            areas,
            bbox,
            polygons,
            clip,
        })
    }

    /// The boxes that whatever holds a selected parcel must meet.
    pub fn boxes(&self) -> Vec<Rect<f64>> {
        // Without a polygon the clip is the box itself.
        let around = self.clip.filter(|_| !self.polygons.is_empty());
        self.bbox.into_iter().chain(around).collect()
    }

    /// The columns the selection reads.
    pub fn columns(&self) -> impl Iterator<Item = &'static str> + '_ {
        self.areas.iter().map(|a| a.kind.column.as_str())
    }

    pub fn is_empty(&self) -> bool {
        self.areas.is_empty() && self.bbox.is_none() && self.polygons.is_empty()
    }

    pub fn passes(&self, f: &Feature) -> bool {
        let in_area = self.areas.is_empty()
            || self.areas.iter().any(|a| {
                f.props.get(&a.kind.column).and_then(Value::as_str) == Some(a.code.as_str())
            });
        if !in_area {
            return false;
        }
        if self.bbox.is_none() && self.polygons.is_empty() {
            return true;
        }
        let Some(bounds) = f.geometry.bounding_rect() else {
            return false;
        };
        self.bbox.is_none_or(|b| rects_intersect(&bounds, &b))
            && (self.polygons.is_empty()
                || self
                    .polygons
                    .iter()
                    .any(|(b, p)| rects_intersect(&bounds, b) && p.intersects(&f.geometry)))
    }
}

/// The polygons of a `--polygon` value: WKT, GeoJSON text, or a file
/// that holds either.
pub fn polygons(value: &str) -> Result<Vec<MultiPolygon<f64>>, String> {
    let text = value.trim();
    let looks_inline = |t: &str| t.starts_with('{') || t.to_ascii_uppercase().contains("POLYGON");
    if looks_inline(text) && !std::path::Path::new(text).is_file() {
        return shapes(text).map_err(|e| format!("--polygon: {e}"));
    }
    let read = std::fs::read_to_string(text).map_err(|e| {
        format!("--polygon '{text}': {e} (pass WKT, or a file of GeoJSON or WKT polygons)")
    })?;
    shapes(read.trim()).map_err(|e| format!("--polygon '{text}': {e}"))
}

fn shapes(text: &str) -> Result<Vec<MultiPolygon<f64>>, String> {
    let geometries: Vec<Geometry<f64>> = if text.starts_with('{') {
        let doc: geojson::GeoJson = text.parse().map_err(|e| format!("not GeoJSON: {e}"))?;
        let found: Vec<geojson::Geometry> = match doc {
            geojson::GeoJson::Geometry(g) => vec![g],
            geojson::GeoJson::Feature(f) => f.geometry.into_iter().collect(),
            geojson::GeoJson::FeatureCollection(c) => {
                c.features.into_iter().filter_map(|f| f.geometry).collect()
            }
        };
        found
            .into_iter()
            .map(|g| {
                // The repository's mark for coordinates in a local frame.
                let frame = g.foreign_members.as_ref().and_then(|m| m.get("frame"));
                if frame.is_some_and(|f| f != "WGS84") {
                    return Err("the polygon is in a local frame, not WGS 84".to_string());
                }
                Geometry::try_from(g).map_err(|e| format!("not a polygon: {e}"))
            })
            .collect::<Result<_, _>>()?
    } else {
        vec![relate_geo::wkt_io::parse(text).map_err(|e| e.to_string())?]
    };
    if geometries.is_empty() {
        return Err("no polygon in it".into());
    }
    geometries
        .into_iter()
        .map(|g| match g {
            Geometry::Polygon(p) => Ok(MultiPolygon(vec![p])),
            Geometry::MultiPolygon(p) => Ok(p),
            _ => Err("only Polygon and MultiPolygon shapes select parcels".to_string()),
        })
        .collect()
}

/// Source records left out, in the order met.
#[derive(Debug, Default, PartialEq)]
pub struct Skips {
    pub reasons: Vec<String>,
    /// How many more there were than `reasons`.
    pub unlisted: u64,
}

impl Skips {
    fn add(&mut self, reason: String) {
        if self.reasons.len() < KEPT_REASONS {
            self.reasons.push(reason);
        } else {
            self.unlisted += 1;
        }
    }
}

type Stream<'a> = Box<dyn Iterator<Item = (usize, io::Result<Feature>)> + 'a>;

/// The parcels of one window, each with the index of its part.
pub struct Windowed<'a> {
    stream: Stream<'a>,
    selection: &'a Selection,
    offset: u64,
    limit: Option<u64>,
    strict: bool,
    /// Parcels that passed the selection so far, from the top of the source.
    pub counted: u64,
    /// The skips since [`Self::take_skips`].
    skips: Skips,
    /// Skips met while looking past the window, which the next run
    /// reports if there is one.
    beyond: Skips,
    /// The run must stop with this error.
    pub fatal: Option<String>,
    /// The window filled, and at least one more parcel follows.
    pub more: bool,
    done: bool,
}

impl<'a> Windowed<'a> {
    pub fn new(
        parts: &'a mut [Part],
        selection: &'a Selection,
        offset: u64,
        limit: Option<u64>,
        strict: bool,
    ) -> Self {
        let many = parts.len() > 1;
        let stream = parts.iter_mut().enumerate().flat_map(move |(i, part)| {
            let Part { name, file, .. } = part;
            let name: &str = name;
            // A message names its part only when there are several.
            let tell = move |e: io::Error| {
                if many {
                    io::Error::new(e.kind(), format!("{name}: {e}"))
                } else {
                    e
                }
            };
            let features: Stream<'a> = match file.features() {
                Ok(features) => Box::new(features.map(move |f| (i, f.map_err(tell)))),
                Err(e) => Box::new(std::iter::once((i, Err(tell(e))))),
            };
            features
        });
        Self::over(Box::new(stream), selection, offset, limit, strict)
    }

    fn over(
        stream: Stream<'a>,
        selection: &'a Selection,
        offset: u64,
        limit: Option<u64>,
        strict: bool,
    ) -> Self {
        Self {
            stream,
            selection,
            offset,
            limit,
            strict,
            counted: 0,
            skips: Skips::default(),
            beyond: Skips::default(),
            fatal: None,
            more: false,
            done: false,
        }
    }

    /// Note a record that could not be read or stored. Under `--strict`
    /// it ends the run.
    pub fn reject(&mut self, reason: String) {
        if self.strict {
            self.fatal = Some(format!("{reason} (--strict)"));
            self.done = true;
        } else {
            self.skips.add(reason);
        }
    }

    pub fn take_skips(&mut self) -> Skips {
        std::mem::take(&mut self.skips)
    }

    /// The ordinal the next parcel of the window has or is waiting for.
    pub fn cursor(&self) -> u64 {
        self.counted.max(self.offset)
    }

    /// The next parcel that passes the selection. A record that cannot be
    /// decoded has no ordinal: it is noted once the window has begun. One
    /// met while looking past the window's end is the next run's to note.
    fn pull(&mut self, looking_ahead: bool) -> Option<(usize, Feature)> {
        while !self.done {
            match self.stream.next()? {
                (part, Ok(f)) => {
                    if self.selection.passes(&f) {
                        return Some((part, f));
                    }
                }
                (_, Err(e)) if is_record_error(&e) => {
                    if looking_ahead {
                        self.beyond.add(e.to_string());
                    } else if self.counted >= self.offset {
                        self.reject(e.to_string());
                    }
                }
                (_, Err(e)) => {
                    self.fatal = Some(e.to_string());
                    return None;
                }
            }
        }
        None
    }
}

impl Iterator for Windowed<'_> {
    type Item = (usize, Feature);

    fn next(&mut self) -> Option<(usize, Feature)> {
        loop {
            if self.done {
                return None;
            }
            let taken = self.counted.saturating_sub(self.offset);
            if self.limit.is_some_and(|l| taken >= l) {
                self.more = self.pull(true).is_some();
                self.done = true;
                if !self.more && self.fatal.is_none() {
                    // No run follows that would report these.
                    let beyond = std::mem::take(&mut self.beyond);
                    for reason in beyond.reasons {
                        self.reject(reason);
                        if self.fatal.is_some() {
                            return None;
                        }
                    }
                    self.skips.unlisted += beyond.unlisted;
                }
                return None;
            }
            let Some(found) = self.pull(false) else {
                self.done = true;
                return None;
            };
            self.counted += 1;
            if self.counted > self.offset {
                return Some(found);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::contract::parse_area;
    use geo::Point;
    use serde_json::json;

    fn parcel(i: usize, county: &str) -> io::Result<Feature> {
        let mut f = Feature::new(format!("p{i}"), Geometry::Point(Point::new(i as f64, 0.0)));
        f.props.insert("area_county".into(), json!(county));
        Ok(f)
    }

    /// Ten parcels, a record that does not decode after p1 and after p9.
    fn stream() -> Stream<'static> {
        let mut all: Vec<io::Result<Feature>> = (0..10)
            .map(|i| parcel(i, if i % 3 == 0 { "99003" } else { "99001" }))
            .collect();
        all.insert(2, Err(relate_geo_io::bad_record("row 2: not WKB")));
        all.push(Err(relate_geo_io::bad_record("row 11: not WKB")));
        Box::new(all.into_iter().map(|f| (0, f)))
    }

    fn keys(w: &mut Windowed) -> Vec<String> {
        w.map(|(_, f)| f.key).collect()
    }

    #[test]
    fn windows_follow_on_and_report_a_bad_record_once() {
        for areas in [vec![], vec![parse_area("us/county/99001").unwrap()]] {
            let selection = Selection::new(areas, None, vec![]).unwrap();
            let all = keys(&mut Windowed::over(stream(), &selection, 0, None, false));
            for size in 1..=11 {
                let (mut offset, mut got, mut skipped) = (0, Vec::new(), 0);
                loop {
                    let mut w = Windowed::over(stream(), &selection, offset, Some(size), false);
                    got.extend(keys(&mut w));
                    skipped += w.take_skips().reasons.len();
                    if !w.more {
                        break;
                    }
                    offset = w.counted;
                }
                assert_eq!((&got, skipped), (&all, 2), "window size {size}");
            }
        }
    }

    #[test]
    fn strict_stops_at_the_first_bad_record() {
        let selection = Selection::default();
        let mut w = Windowed::over(stream(), &selection, 0, None, true);
        assert_eq!(keys(&mut w), ["p0", "p1"]);
        assert!(w.fatal.unwrap().contains("not WKB (--strict)"));
        // … and at one that only ends the source, which no run follows.
        let mut w = Windowed::over(stream(), &selection, 9, Some(1), true);
        assert_eq!(keys(&mut w), ["p9"]);
        assert!(w.fatal.unwrap().contains("row 11"));
    }

    #[test]
    fn a_source_failure_ends_the_stream() {
        let selection = Selection::default();
        let items: Vec<(usize, io::Result<Feature>)> = vec![
            (0, parcel(0, "1")),
            (1, Err(io::Error::other("disk gone"))),
            (1, parcel(1, "1")),
        ];
        let mut w = Windowed::over(Box::new(items.into_iter()), &selection, 0, None, false);
        assert_eq!(keys(&mut w), ["p0"]);
        assert_eq!(w.fatal.as_deref(), Some("disk gone"));
    }

    #[test]
    fn the_selections_combine() {
        let areas = vec![
            parse_area("us/county/99001").unwrap(),
            parse_area("us/county/99003").unwrap(),
        ];
        let bbox = Rect::new((0.5, -1.0), (8.0, 1.0));
        let shape = "MULTIPOLYGON(((2 -1,4.5 -1,4.5 1,2 1,2 -1)),((7.5 -1,9 -1,9 1,7.5 1,7.5 -1)))";
        let s = Selection::new(areas[..1].to_vec(), Some(bbox), polygons(shape).unwrap()).unwrap();
        let got = keys(&mut Windowed::over(stream(), &s, 0, None, false));
        assert_eq!(got, ["p2", "p4", "p8"]);
        // Two areas are a union; the clip covers the whole shape.
        let s = Selection::new(areas, None, polygons(shape).unwrap()).unwrap();
        let got = keys(&mut Windowed::over(stream(), &s, 0, None, false));
        assert_eq!(got, ["p2", "p3", "p4", "p8", "p9"]);
        assert_eq!(s.clip.unwrap(), Rect::new((2.0, -1.0), (9.0, 1.0)));
    }

    #[test]
    fn a_polygon_is_wkt_geojson_or_a_file_of_either() {
        let wkt = "POLYGON((0 0,1 0,1 1,0 1,0 0))";
        let geometry = json!({"type": "Polygon", "coordinates": [[[0,0],[1,0],[1,1],[0,1],[0,0]]]});
        let feature = json!({"type": "Feature", "properties": {}, "geometry": geometry});
        let collection = json!({"type": "FeatureCollection", "features": [feature, feature]});
        assert_eq!(polygons(wkt), polygons(&geometry.to_string()));
        let dir = tempfile::tempdir().unwrap();
        for (text, n) in [
            (wkt.to_string(), 1),
            (feature.to_string(), 1),
            (collection.to_string(), 2),
        ] {
            // A file whose own name says polygon is still a file.
            let path = dir.path().join("polygon.txt");
            std::fs::write(&path, text).unwrap();
            assert_eq!(polygons(path.to_str().unwrap()).unwrap().len(), n);
        }
        let framed =
            json!({"type":"Polygon","coordinates":[[[0,0],[1,0],[1,1],[0,0]]],"frame":"lab"});
        for bad in [
            "POINT(0 0)",
            "no-such-file.geojson",
            r#"{"type":"FeatureCollection","features":[]}"#,
            &framed.to_string(),
        ] {
            assert!(polygons(bad).unwrap_err().contains("--polygon"), "{bad}");
        }
        for invalid in [
            "POLYGON((0 0,1 1,1 0,0 1,0 0))",
            "POLYGON((0 0,200 0,200 1,0 0))",
        ] {
            let shapes = polygons(invalid).unwrap();
            assert!(Selection::new(vec![], None, shapes).is_err(), "{invalid}");
        }
    }
}
