//! Native transport for the same release index used by the browser.
use super::{parse, Collection, Index, MAX_BYTES};
use crate::remote::{fetch, source::Entry, Ask, Class, Traffic, Verb};
use geo::Rect;
use serde_json::json;
use std::{
    collections::BTreeMap,
    io,
    sync::{Arc, Mutex},
};

type Cache = Mutex<BTreeMap<String, Arc<Index>>>;

fn lookup(release: &str, url: &str, traffic: &Traffic, cache: &Cache) -> io::Result<Arc<Index>> {
    if let Some(index) = cache.lock().unwrap().get(release).cloned() {
        return Ok(index);
    }
    let reply = fetch(
        &Ask {
            verb: Verb::Get,
            url,
            range: None,
            if_range: None,
            max_body: MAX_BYTES as u64,
            follow: false,
        },
        traffic,
        Class::Index,
    )?;
    if reply.status != 200 {
        return Err(io::Error::other(format!("STAC HTTP {}", reply.status)));
    }
    if reply.truncated {
        return Err(io::Error::other("STAC index too large"));
    }
    let parsed = Arc::new(parse(reply.body.into(), release).map_err(io::Error::other)?);
    let mut cached = cache.lock().unwrap();
    if cached.len() >= 2 {
        cached.pop_first();
    }
    cached.insert(release.to_owned(), parsed.clone());
    Ok(parsed)
}

pub(in crate::remote) fn select(
    collection: Collection<'_>,
    clip: Rect<f64>,
    traffic: &Traffic,
) -> io::Result<Option<Vec<Entry>>> {
    static CACHE: Cache = Mutex::new(BTreeMap::new());
    let result = lookup(collection.release, &collection.index_url(), traffic, &CACHE);
    candidates(collection, clip, traffic, result)
}

fn candidates(
    collection: Collection<'_>,
    clip: Rect<f64>,
    traffic: &Traffic,
    index: io::Result<Arc<Index>>,
) -> io::Result<Option<Vec<Entry>>> {
    let selection = index.and_then(|index| {
        collection
            .select(&index, Some(clip))
            .map_err(io::Error::other)
    });
    let (report, entries) = match selection {
        Ok(s) => (
            s.report,
            Some(
                s.urls
                    .into_iter()
                    .map(|(name, url)| Entry { name, url })
                    .collect(),
            ),
        ),
        // A missing hint can fall back. Explicit user limits still apply.
        Err(e)
            if matches!(
                e.kind(),
                io::ErrorKind::FileTooLarge | io::ErrorKind::Interrupted
            ) =>
        {
            return Err(e)
        }
        Err(e) => (
            json!({"prefix":collection.prefix,"fallback":e.to_string()}),
            None,
        ),
    };
    traffic.indexes.lock().unwrap().push(report);
    Ok(entries)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::remote::{source::RemoteSource, test_server::Server};
    use crate::{FeatureSource, ReadOptions};
    use std::sync::atomic::Ordering;

    const INDEX: &[u8] = include_bytes!("../../../../../fixtures/overture/collections.parquet");
    const DATA: &[u8] = include_bytes!("../../../../../fixtures/overture/buildings.parquet");
    const BUILDINGS: &str =
        "s3://overturemaps-us-west-2/release/2000-01-01.0/theme=buildings/type=building/";

    #[test]
    fn index_selection_precedes_footers_and_matches_a_full_listing() {
        let server = Server::start();
        let cache = Cache::default();
        let traffic = Arc::new(Traffic::default());
        let collection = Collection::from_path(BUILDINGS).unwrap();
        let clip = Rect::new((-122.69, 45.51), (-122.67, 45.53));
        server.put("/collections.parquet", INDEX.to_vec());
        let query = || {
            lookup(
                collection.release,
                &server.url("/collections.parquet"),
                &traffic,
                &cache,
            )
        };
        let entries = candidates(collection, clip, &traffic, query())
            .unwrap()
            .unwrap();
        assert_eq!(
            entries.iter().map(|e| e.name.as_str()).collect::<Vec<_>>(),
            ["a.parquet", "d.parquet"]
        );
        let all = collection.select(&query().unwrap(), None).unwrap();
        assert_eq!(server.requests(), 1, "one index fetch per release");
        let outside = include_bytes!("../../../../../fixtures/adversarial/places.parquet");
        for letter in ["a", "d"] {
            server.put(&format!("/{letter}.parquet"), DATA.to_vec());
        }
        for letter in ["b", "c"] {
            server.put(&format!("/{letter}.parquet"), outside.to_vec());
        }
        // Substitute the loopback origin only after validating every AWS
        // URL. The real range reader drives the requests from here.
        let read = |mut entries: Vec<Entry>, traffic| {
            for entry in &mut entries {
                entry.url = server.url(&format!("/{}", entry.name));
            }
            let opts = ReadOptions {
                clip: Some(clip),
                ..ReadOptions::default()
            };
            let mut source = RemoteSource::new(BUILDINGS.into(), entries, &opts, traffic);
            source.schema().unwrap();
            let keys = source
                .features()
                .unwrap()
                .map(|f| f.unwrap().key)
                .collect::<Vec<_>>();
            (keys, source.stats().to_json())
        };
        let (selected, stats) = read(entries, traffic);
        assert!(!selected.is_empty());
        assert_eq!(stats["indexBytes"], INDEX.len());
        assert_eq!(stats["indexes"][0]["skippedFooters"], 2);
        assert_eq!(stats["indexes"][0]["candidates"], 2);
        assert_eq!(stats["footerRequests"], 2);
        assert!(!server
            .log()
            .iter()
            .any(|line| line.contains("/b.parquet") || line.contains("/c.parquet")));
        let (unpruned, _) = read(
            all.urls
                .into_iter()
                .map(|(name, url)| Entry { name, url })
                .collect(),
            Arc::new(Traffic::default()),
        );
        assert_eq!(selected, unpruned);
    }

    #[test]
    fn disjoint_collection_needs_no_schema_probe_and_dependencies_use_their_own_extent() {
        let traffic = Arc::new(Traffic::default());
        let path =
            "s3://overturemaps-us-west-2/release/2000-01-01.0/theme=transportation/type=connector/";
        let collection = Collection::from_path(path).unwrap();
        let index = Arc::new(parse(INDEX.to_vec(), collection.release).unwrap());
        let clip = Rect::new((-123., 45.), (-122.99, 45.01));
        let entries = candidates(collection, clip, &traffic, Ok(index.clone()))
            .unwrap()
            .unwrap();
        assert!(entries.is_empty());
        let opts = ReadOptions {
            clip: Some(clip),
            ..ReadOptions::default()
        };
        let mut source = RemoteSource::new(path.into(), entries, &opts, traffic.clone());
        assert_eq!(source.schema().unwrap().feature_count, Some(0));
        assert_eq!(source.features().unwrap().count(), 0);
        assert_eq!(source.stats().requests, 0);
        let expanded = Rect::new((-123., 45.), (-122.67, 45.53));
        let dependencies = candidates(collection, expanded, &traffic, Ok(index))
            .unwrap()
            .unwrap();
        assert_eq!(dependencies[0].name, "b.parquet");
    }

    #[test]
    fn index_failures_fall_back_except_on_cancellation_or_exhausted_budget() {
        let server = Server::start();
        let collection = Collection::from_path(BUILDINGS).unwrap();
        let clip = Rect::new((-123., 45.), (-122., 46.));
        let traffic = Traffic::default();
        let cache = Cache::default();
        server.put("/corrupt", b"corrupt".to_vec());
        server.put("/schema", DATA.to_vec());
        for path in ["/missing", "/corrupt", "/schema"] {
            let result = lookup(collection.release, &server.url(path), &traffic, &cache);
            assert!(candidates(collection, clip, &traffic, result)
                .unwrap()
                .is_none());
        }
        let reports = traffic.indexes.lock().unwrap();
        assert_eq!(reports.len(), 3);
        assert!(reports.iter().all(|r| r["fallback"].is_string()));
        drop(reports);
        assert_eq!(
            traffic.index_bytes.load(Ordering::Relaxed),
            server.body_bytes()
        );
        for kind in [io::ErrorKind::FileTooLarge, io::ErrorKind::Interrupted] {
            let error = candidates(collection, clip, &traffic, Err(kind.into())).unwrap_err();
            assert_eq!(error.kind(), kind);
        }
    }
}
