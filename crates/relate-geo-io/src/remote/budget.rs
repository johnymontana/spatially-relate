//! One transfer allowance and one set of counters for an import, including
//! release resolution, index lookups, listings, suffixes and data requests.
use super::{
    entries, fetch, parallel, releases_counted, shown, source::RemoteSource, status_error,
    supply::Supply, Ask, Class, RangeReader, Reach, Traffic, Verb, DEFAULT_TAIL, WORKERS,
};
use crate::{FeatureSource, ReadOptions, ReadStats};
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

    /// The same, for requests that go no further than `reach` says.
    pub fn reaching(max_transfer_bytes: Option<u64>, reach: Reach) -> Self {
        Self {
            traffic: Arc::new(Traffic {
                max_transfer_bytes,
                reach,
                ..Traffic::default()
            }),
            metadata_bytes: 0,
        }
    }

    /// The same, answered by `supply` instead of the network.
    pub fn supplied(max_transfer_bytes: Option<u64>, reach: Reach, supply: Arc<Supply>) -> Self {
        Self {
            traffic: Arc::new(Traffic {
                max_transfer_bytes,
                reach,
                supply: Some(supply),
                ..Traffic::default()
            }),
            metadata_bytes: 0,
        }
    }

    /// A small file whole, or `None` when the server says that it is not
    /// there: 404, or the 403 of a bucket that hides what is missing. One
    /// larger than `max` bytes is an error, and is not read out.
    pub fn whole(&mut self, url: &str, max: u64) -> io::Result<Option<Vec<u8>>> {
        let before = self.network_bytes();
        let reply = fetch(
            &Ask {
                verb: Verb::Get,
                if_range: None,
                url,
                range: None,
                max_body: max,
                follow: true,
            },
            &self.traffic,
            Class::Listing,
        );
        self.metadata_bytes += self.network_bytes() - before;
        let reply = reply?;
        match reply.status {
            200 if reply.truncated => Err(io::Error::other(format!(
                "{}: larger than the {max} bytes that such a file may have",
                shown(url)
            ))),
            200 => Ok(Some(reply.body.into())),
            403 | 404 => Ok(None),
            _ => Err(status_error(url, &reply)),
        }
    }

    /// Open objects by URL, a few at a time, each with a guess at how long
    /// its footer is. A guess of the whole object reads it in one request.
    pub fn objects(&mut self, wanted: Vec<(String, u64)>) -> io::Result<Vec<RangeReader>> {
        let before = self.network_bytes();
        let opened = parallel(wanted, WORKERS, |_, (url, tail)| {
            RangeReader::open_counted(url, tail, self.traffic.clone())
        });
        self.metadata_bytes += self.network_bytes() - before;
        opened
    }

    /// What the network has cost so far.
    pub fn stats(&self) -> ReadStats {
        let load = |a: &std::sync::atomic::AtomicU64| a.load(Ordering::Relaxed);
        ReadStats {
            requests: load(&self.traffic.requests),
            bytes_fetched: load(&self.traffic.bytes),
            reused_bytes: load(&self.traffic.reused),
            footer_requests: load(&self.traffic.footer_requests),
            footer_bytes: load(&self.traffic.footer_bytes),
            ..ReadStats::default()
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
