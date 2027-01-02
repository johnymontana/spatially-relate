//! One remote GeoParquet object that is opened once and read in a few
//! passes: its footer first, then its columns a bounded batch of row
//! groups at a time. The caller can weigh the read before it starts.

use super::RangeReader;
use crate::geoparquet::{DataPlan, GeoparquetSource, Rows};
use crate::{is_record_error, Feature, FeatureIter, FeatureSource, ReadOptions, ReadStats, Schema};
use geo::Rect;
use std::collections::VecDeque;
use std::io;

/// Compressed bytes of column chunks held at once. A larger row group is
/// a batch of its own.
const BATCH_BYTES: u64 = 64 * 1024 * 1024;

/// A [`GeoparquetSource`] over a [`RangeReader`] which fetches what a pass
/// decodes ahead of the decoder, and drops each batch after use.
pub struct ObjectSource {
    source: GeoparquetSource<RangeReader>,
    reader: RangeReader,
    groups: Option<Vec<usize>>,
    stats: ReadStats,
}

impl ObjectSource {
    /// `label` names the object in messages.
    pub fn new(label: impl Into<String>, reader: RangeReader, opts: &ReadOptions) -> Self {
        let opened = reader.clone();
        Self {
            source: GeoparquetSource::from_opener(label, move || Ok(opened.clone()), opts),
            reader,
            groups: None,
            stats: ReadStats::default(),
        }
    }

    /// The footer's answers. Its own passes fetch nothing ahead.
    pub fn footer(&mut self) -> &mut GeoparquetSource<RangeReader> {
        &mut self.source
    }

    /// Read only these row groups (`None`: all).
    pub fn set_row_groups(&mut self, groups: Option<Vec<usize>>) {
        self.source.set_row_groups(groups.clone());
        self.groups = groups;
    }

    /// The batches of a pass, each the read that it is.
    fn batches(&mut self) -> io::Result<VecDeque<DataPlan>> {
        let result = self.cut();
        self.source.set_row_groups(self.groups.clone());
        result
    }

    fn cut(&mut self) -> io::Result<VecDeque<DataPlan>> {
        self.source.set_row_groups(self.groups.clone());
        let groups = self.source.data_plan()?.groups;
        let mut cut: Vec<(Vec<usize>, u64)> = Vec::new();
        for group in groups {
            self.source.set_row_groups(Some(vec![group]));
            let bytes = self.source.data_plan()?.bytes();
            match cut.last_mut() {
                Some((batch, held)) if *held + bytes <= BATCH_BYTES => {
                    batch.push(group);
                    *held += bytes;
                }
                _ => cut.push((vec![group], bytes)),
            }
        }
        cut.into_iter()
            .map(|(batch, _)| {
                self.source.set_row_groups(Some(batch));
                self.source.data_plan()
            })
            .collect()
    }

    /// The bytes a pass will ask the server for, the gaps between wanted
    /// ranges included, before retries and disk cache hits. An object that
    /// arrived whole with its footer costs nothing more.
    pub fn transfer_bytes(&mut self) -> io::Result<u64> {
        // The footer is parsed before its bytes go.
        let batches = self.batches()?;
        self.reader.release();
        Ok(batches
            .iter()
            .map(|b| self.reader.transfer_bytes(&b.ranges))
            .sum())
    }

    /// Ask for everything a pass reads, and keep none of it. With a
    /// [`super::supply::Supply`] this names what is still to be fetched.
    pub fn request_all(&mut self) -> io::Result<()> {
        let batches = self.batches()?;
        self.reader.release();
        let mut waiting = None;
        for batch in &batches {
            match self.reader.prefetch(&batch.ranges) {
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => waiting = Some(e),
                other => other?,
            }
            self.reader.release();
        }
        waiting.map_or(Ok(()), Err)
    }

    fn open_next(&mut self, batch: &DataPlan) -> io::Result<Rows> {
        self.reader.release();
        self.reader.prefetch(&batch.ranges)?;
        self.source.set_row_groups(Some(batch.groups.clone()));
        self.source.rows()
    }

    /// Take over what the batch that just ended counted.
    fn settle(&mut self) {
        let done = self.source.stats();
        self.stats.rows_scanned += done.rows_scanned;
        self.stats.rows_without_geometry += done.rows_without_geometry;
        self.stats.rows_clipped += done.rows_clipped;
        let read = self.stats.row_groups_read.unwrap_or(0) + done.row_groups_read.unwrap_or(0);
        self.stats.row_groups_read = Some(read);
        self.reader.release();
    }
}

impl FeatureSource for ObjectSource {
    fn schema(&mut self) -> io::Result<Schema> {
        self.source.schema()
    }

    fn set_clip(&mut self, clip: Option<Rect<f64>>) {
        self.source.set_clip(clip);
    }

    fn set_columns(&mut self, columns: Option<Vec<String>>) {
        self.source.set_columns(columns);
    }

    fn features(&mut self) -> io::Result<FeatureIter<'_>> {
        let total = self.source.data_plan()?.row_groups;
        self.stats = ReadStats {
            files: 1,
            row_groups_total: Some(total),
            row_groups_read: Some(0),
            ..ReadStats::default()
        };
        let batches = self.batches()?;
        Ok(Box::new(Batches {
            object: self,
            batches,
            rows: None,
        }))
    }

    /// The rows and row groups of the last pass. The network's cost is the
    /// [`super::budget::Budget`]'s to tell, which several objects share.
    fn stats(&self) -> ReadStats {
        self.stats.clone()
    }
}

struct Batches<'a> {
    object: &'a mut ObjectSource,
    batches: VecDeque<DataPlan>,
    rows: Option<Rows>,
}

impl Iterator for Batches<'_> {
    type Item = io::Result<Feature>;

    fn next(&mut self) -> Option<Self::Item> {
        loop {
            if let Some(rows) = &mut self.rows {
                match rows.next() {
                    Some(item) => return Some(item),
                    None => {
                        self.rows = None;
                        self.object.settle();
                    }
                }
            }
            let batch = self.batches.pop_front()?;
            match self.object.open_next(&batch) {
                Ok(rows) => self.rows = Some(rows),
                Err(e) => {
                    self.batches.clear();
                    // A failed fetch is the source's, whatever its kind.
                    return Some(Err(if is_record_error(&e) {
                        io::Error::other(e.to_string())
                    } else {
                        e
                    }));
                }
            }
        }
    }
}

impl Drop for Batches<'_> {
    fn drop(&mut self) {
        if self.rows.take().is_some() {
            self.object.settle();
        }
        let groups = self.object.groups.clone();
        self.object.source.set_row_groups(groups);
    }
}

#[cfg(test)]
mod tests {
    use super::super::{budget::Budget, test_server::Server, Reach};
    use super::*;

    const PLACES: &str = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../fixtures/adversarial/places.parquet"
    );

    fn keys(source: &mut dyn FeatureSource) -> Vec<String> {
        source.features().unwrap().map(|f| f.unwrap().key).collect()
    }

    #[test]
    fn an_object_reads_as_the_file_and_costs_what_was_planned() {
        let bytes = std::fs::read(PLACES).unwrap();
        let server = Server::start();
        server.put("/a.parquet", bytes);
        let clip = Rect::new((-122.9505, 44.9), (-122.9005, 45.1));
        let opts = ReadOptions {
            clip: Some(clip),
            ..ReadOptions::default()
        };
        let want = keys(&mut GeoparquetSource::new(PLACES, &opts));
        assert_eq!(want.len(), 50);

        let mut budget = Budget::reaching(None, Reach::Machine);
        // A short guess: the footer takes a second request, and no data
        // comes with it.
        let reader = budget
            .objects(vec![(server.url("/a.parquet"), 64)])
            .unwrap()
            .remove(0);
        assert!(reader.whole().is_none());
        let before = budget.network_bytes();
        assert_eq!(budget.metadata_bytes(), before);
        let mut object = ObjectSource::new("a", reader, &opts);
        let planned = object.transfer_bytes().unwrap();
        assert!(planned > 0);
        assert_eq!(budget.network_bytes(), before, "planning fetches nothing");
        assert_eq!(keys(&mut object), want);
        assert_eq!(budget.network_bytes() - before, planned);
        let stats = object.stats();
        assert_eq!(
            (stats.row_groups_read, stats.row_groups_total),
            (Some(1), Some(4))
        );

        // Restricted to another row group, nothing is left.
        object.set_row_groups(Some(vec![0]));
        assert_eq!(object.transfer_bytes().unwrap(), 0);
        assert!(keys(&mut object).is_empty());
        let boxes = [clip, Rect::new((-122.97, 44.0), (-122.94, 46.0))];
        assert_eq!(object.footer().row_groups_meeting(&boxes).unwrap(), [1]);
    }

    #[test]
    fn a_whole_file_is_there_or_missing_or_too_large() {
        let server = Server::start();
        server.put("/x.json", b"{}".to_vec());
        server.forbid("/hidden.json");
        let mut budget = Budget::reaching(Some(1000), Reach::Machine);
        let mut get = |path: &str, max| budget.whole(&server.url(path), max);
        assert_eq!(get("/x.json", 2).unwrap().unwrap(), b"{}");
        assert!(get("/none.json", 2).unwrap().is_none());
        assert!(get("/hidden.json", 2).unwrap().is_none());
        assert!(get("/x.json", 1)
            .unwrap_err()
            .to_string()
            .contains("larger"));
    }

    #[test]
    fn a_redirect_is_not_followed_when_none_may_be() {
        let server = Server::start();
        let target = server.url("/there.json");
        server.headers(&format!("Location: {target}\r\n"));
        server.put("/there.json", b"{}".to_vec());
        server.redirect("/moved.json");
        for reach in [Reach::Host, Reach::Machine] {
            let mut near = Budget::reaching(None, reach);
            let e = near.whole(&server.url("/moved.json"), 9).unwrap_err();
            assert!(e.to_string().contains("redirects"), "{e}");
        }
        assert!(!server.log().iter().any(|l| l.contains("/there.json")));
        let mut any = Budget::reaching(None, Reach::Any);
        assert!(any.whole(&server.url("/moved.json"), 9).unwrap().is_some());
    }
}
