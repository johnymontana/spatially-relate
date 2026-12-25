//! One transfer allowance and one set of counters for an import, including
//! release resolution, index lookups, listings, suffixes and data requests.
use super::{entries, releases_counted, source::RemoteSource, RangeReader, Traffic, DEFAULT_TAIL};
use crate::{FeatureSource, ReadOptions};
use geo::Rect;
use serde_json::{json, Value};
use std::{
    io,
    sync::{atomic::Ordering, Arc},
};

/// An index may exclude every file. Preserve the reader's empty schema
/// without opening an unrelated file or repeating the listing.
pub fn empty_source(label: &str, opts: &ReadOptions) -> Box<dyn FeatureSource> {
    Box::new(RemoteSource::new(
        label.to_owned(),
        vec![],
        opts,
        Arc::default(),
    ))
}

pub struct Budget {
    traffic: Arc<Traffic>,
    metadata_bytes: u64,
}

impl Budget {
    pub fn new(max_transfer_bytes: Option<u64>) -> Self {
        Self {
            traffic: Arc::new(Traffic {
                max_transfer_bytes,
                ..Traffic::default()
            }),
            metadata_bytes: 0,
        }
    }

    pub fn latest(&mut self) -> io::Result<String> {
        let before = self.network_bytes();
        let id = releases_counted(&self.traffic)?
            .pop()
            .ok_or_else(|| io::Error::other("no Overture release"))?;
        self.metadata_bytes += self.network_bytes() - before;
        Ok(id)
    }

    /// Keep all readers on the same transfer allowance, including when
    /// several types or the two passes of a network import are selected.
    pub fn open(&mut self, url: &str, clip: Rect<f64>) -> io::Result<Vec<(String, RangeReader)>> {
        let before = self.network_bytes();
        let objects = entries(url, Some(clip), &self.traffic)?;
        let mut readers = Vec::new();
        for entry in objects {
            let reader = RangeReader::open_counted(entry.url, DEFAULT_TAIL, self.traffic.clone())?;
            readers.push((entry.name, reader));
        }
        self.metadata_bytes += self.network_bytes() - before;
        Ok(readers)
    }

    pub fn metadata_bytes(&self) -> u64 {
        self.metadata_bytes
    }

    pub fn network_bytes(&self) -> u64 {
        self.traffic.bytes.load(Ordering::Relaxed)
    }

    pub fn report(&self) -> Value {
        json!({
            "networkBytes": self.network_bytes(),
            "metadataBytes": self.metadata_bytes,
            "reusedBytes": self.traffic.reused.load(Ordering::Relaxed),
            "indexBytes": self.traffic.index_bytes.load(Ordering::Relaxed),
            "indexes": self.traffic.indexes.lock().unwrap_or_else(|e| e.into_inner()).clone()
        })
    }
}
