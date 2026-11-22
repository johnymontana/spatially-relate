//! One window over one stream of features (no session).
//!
//! `--bbox`, `--offset` and `--max-rows` mean the same thing for every
//! theme: the features of the source that pass the bbox test, in the
//! source's order, are numbered from 0, and a run takes `--max-rows` of
//! them starting at `--offset`. The reader makes a directory of part
//! files one stream, so the numbering runs across files, and a sequence
//! of windows that follows each run's `nextOffset` writes exactly what
//! one unwindowed run writes.

use geo::{BoundingRect, Rect};
use relate_geo::Feature;
use relate_geo_io::{is_record_error, rects_intersect, FeatureIter};
use serde_json::Value;

/// Whether a feature is inside `--bbox`: its bounding box and the flag's
/// share at least a point.
pub fn in_bbox(f: &Feature, bbox: Option<&Rect<f64>>) -> bool {
    match bbox {
        None => true,
        Some(b) => f
            .geometry
            .bounding_rect()
            .is_some_and(|r| rects_intersect(&r, b)),
    }
}

/// One record the window did not write.
#[derive(Debug, Clone, PartialEq)]
pub struct Skip {
    /// Rows the window had yielded before it.
    pub emitted_before: u64,
    /// Whether it holds an ordinal (a feature that passed the bbox test
    /// and then could not be stored) or not (a record the reader could
    /// not decode at all).
    pub counted: bool,
    pub reason: String,
}

/// The windowed stream: an iterator of rows a session write pulls from.
///
/// `select` decides which features belong to the theme at all (beyond
/// the bbox); `row` turns a selected feature into its row, or says why
/// it cannot be stored.
pub struct Windowed<'a, S, R> {
    features: FeatureIter<'a>,
    bbox: Option<Rect<f64>>,
    offset: u64,
    limit: Option<u64>,
    select: S,
    row: R,
    /// Selected features seen so far, from the top of the source.
    pub counted: u64,
    pub emitted: u64,
    pub outside_bbox: u64,
    pub skips: Vec<Skip>,
    /// The source failed: the stream ended early.
    pub fatal: Option<String>,
    /// The window filled and at least one more selected feature follows.
    pub more: bool,
    done: bool,
}

impl<'a, S, R> Windowed<'a, S, R>
where
    S: FnMut(&Feature) -> bool,
    R: FnMut(Feature) -> Result<Value, String>,
{
    pub fn new(
        features: FeatureIter<'a>,
        bbox: Option<Rect<f64>>,
        offset: u64,
        limit: Option<u64>,
        select: S,
        row: R,
    ) -> Self {
        Self {
            features,
            bbox,
            offset,
            limit,
            select,
            row,
            counted: 0,
            emitted: 0,
            outside_bbox: 0,
            skips: Vec::new(),
            fatal: None,
            more: false,
            done: false,
        }
    }

    /// The next feature that belongs to the theme and passes the bbox
    /// test. A record the reader could not decode is noted (when the
    /// window has started) and passed over.
    fn next_selected(&mut self, report: bool) -> Option<Feature> {
        loop {
            match self.features.next()? {
                Ok(f) => {
                    if !(self.select)(&f) {
                        continue;
                    }
                    if !in_bbox(&f, self.bbox.as_ref()) {
                        self.outside_bbox += 1;
                        continue;
                    }
                    return Some(f);
                }
                Err(e) if is_record_error(&e) => {
                    if report && self.counted >= self.offset {
                        self.skips.push(Skip {
                            emitted_before: self.emitted,
                            counted: false,
                            reason: e.to_string(),
                        });
                    }
                }
                Err(e) => {
                    self.fatal = Some(e.to_string());
                    return None;
                }
            }
        }
    }

    /// Where the next window starts when this one stopped short of the
    /// end of the source: after the rows the host took (`rows_sent` of
    /// those this window yielded) and the skipped records among them.
    pub fn resume_after(&self, rows_sent: u64) -> u64 {
        let skipped = self
            .skips
            .iter()
            .filter(|s| s.counted && s.emitted_before < rows_sent)
            .count() as u64;
        self.offset + rows_sent + skipped
    }
}

impl<S, R> Iterator for Windowed<'_, S, R>
where
    S: FnMut(&Feature) -> bool,
    R: FnMut(Feature) -> Result<Value, String>,
{
    type Item = Value;

    fn next(&mut self) -> Option<Value> {
        loop {
            if self.done {
                return None;
            }
            // A full window looks one feature ahead, so the last window
            // of a source ends `complete` rather than promising a
            // continuation that would find nothing.
            if self
                .limit
                .is_some_and(|l| self.counted.saturating_sub(self.offset) >= l)
            {
                self.more = self.next_selected(false).is_some();
                self.done = true;
                return None;
            }
            let Some(f) = self.next_selected(true) else {
                self.done = true;
                return None;
            };
            let ordinal = self.counted;
            self.counted += 1;
            if ordinal < self.offset {
                continue;
            }
            match (self.row)(f) {
                Ok(row) => {
                    self.emitted += 1;
                    return Some(row);
                }
                Err(reason) => self.skips.push(Skip {
                    emitted_before: self.emitted,
                    counted: true,
                    reason,
                }),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use geo::{Coord, Geometry, Point};
    use serde_json::json;
    use std::io;

    fn feat(i: usize) -> io::Result<Feature> {
        Ok(Feature::new(
            format!("f{i}"),
            Geometry::Point(Point::new(i as f64, 0.0)),
        ))
    }

    fn bad(i: usize) -> io::Result<Feature> {
        Err(relate_geo_io::bad_record(format!("row {i}: not WKB")))
    }

    fn row(f: Feature) -> Result<Value, String> {
        if f.key == "f3" {
            Err("feature 'f3': cannot be stored".into())
        } else {
            Ok(json!(f.key))
        }
    }

    type Source = Vec<io::Result<Feature>>;

    /// Ten features; a record that does not decode after f1; f3 decodes
    /// and cannot be stored.
    fn source() -> Source {
        let mut v: Source = (0..10).map(feat).collect();
        v.insert(2, bad(2));
        v
    }

    fn window(
        source: Source,
        bbox: Option<Rect<f64>>,
        offset: u64,
        limit: Option<u64>,
    ) -> (Vec<Value>, Vec<Skip>, bool, u64) {
        let mut w = Windowed::new(
            Box::new(source.into_iter()),
            bbox,
            offset,
            limit,
            |_: &Feature| true,
            row,
        );
        let rows: Vec<Value> = w.by_ref().collect();
        (rows, w.skips.clone(), w.more, w.counted)
    }

    #[test]
    fn an_unwindowed_run_takes_everything_and_reports_both_skips() {
        let (rows, skips, more, counted) = window(source(), None, 0, None);
        assert_eq!(rows.len(), 9);
        assert_eq!(counted, 10);
        assert!(!more);
        assert_eq!(skips.len(), 2);
        assert!(!skips[0].counted && skips[0].emitted_before == 2);
        assert!(skips[1].counted && skips[1].emitted_before == 3);
    }

    /// F-32: windows that follow `nextOffset` write what one run writes,
    /// and report each skipped record exactly once.
    #[test]
    fn a_sequence_of_windows_equals_one_run() {
        for size in 1..=11u64 {
            let (mut offset, mut rows, mut skips, mut runs) = (0u64, Vec::new(), 0usize, 0);
            loop {
                let (r, s, more, counted) = window(source(), None, offset, Some(size));
                rows.extend(r);
                skips += s.len();
                runs += 1;
                assert!(runs < 20);
                if !more {
                    break;
                }
                assert_eq!(counted, offset + size, "a full window stops on its limit");
                offset = counted;
            }
            let all = window(source(), None, 0, None).0;
            assert_eq!(rows, all, "window size {size}");
            assert_eq!(skips, 2, "window size {size}");
            assert_eq!(runs, 10u64.div_ceil(size), "no empty last window ({size})");
        }
    }

    #[test]
    fn the_bbox_is_applied_before_the_numbering() {
        let bbox = Rect::new(Coord { x: 4.5, y: -1.0 }, Coord { x: 8.5, y: 1.0 });
        let (rows, _, more, counted) = window(source(), Some(bbox), 1, Some(2));
        assert_eq!(rows, [json!("f6"), json!("f7")]);
        assert!(more, "f8 follows");
        assert_eq!(counted, 3);
        let (rows, _, more, _) = window(source(), Some(bbox), 3, Some(2));
        assert_eq!(rows, [json!("f8")]);
        assert!(!more);
    }

    #[test]
    fn select_narrows_the_theme_before_the_numbering() {
        let mut w = Windowed::new(
            Box::new(source().into_iter()),
            None,
            1,
            Some(2),
            |f: &Feature| matches!(f.key.as_str(), "f0" | "f5" | "f6" | "f9"),
            row,
        );
        let rows: Vec<Value> = w.by_ref().collect();
        assert_eq!(rows, [json!("f5"), json!("f6")]);
        assert!(w.more);
    }

    /// A store that fills mid-window took only some of the rows: the
    /// next window starts after those, and after the skipped records
    /// that lay among them.
    #[test]
    fn a_stopped_write_resumes_after_what_landed() {
        let mut w = Windowed::new(
            Box::new(source().into_iter()),
            None,
            1,
            None,
            |_: &Feature| true,
            row,
        );
        let rows: Vec<Value> = w.by_ref().collect();
        assert_eq!(rows[0], "f1");
        // f1, f2 landed (f3 was skipped after them, f4 did not land).
        assert_eq!(w.resume_after(2), 3);
        // f1, f2, f4 landed: past the skipped f3.
        assert_eq!(w.resume_after(3), 5);
    }

    #[test]
    fn a_source_failure_ends_the_stream() {
        let mut source: Source = (0..3).map(feat).collect();
        source.push(Err(io::Error::other("disk gone")));
        source.push(feat(4));
        let mut w = Windowed::new(
            Box::new(source.into_iter()),
            None,
            0,
            None,
            |_: &Feature| true,
            row,
        );
        assert_eq!(w.by_ref().count(), 3);
        assert_eq!(w.fatal.as_deref(), Some("disk gone"));
    }
}
