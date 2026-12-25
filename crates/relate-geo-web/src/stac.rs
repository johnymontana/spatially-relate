//! Browser HTTP, operation accounting and per-worker cache for release indexes.
use crate::remote::{self, Traffic};
use geo::Rect;
use relate_geo_io::remote::stac::{parse, Collection, Index};
use serde_json::json;
use std::{cell::RefCell, collections::BTreeMap, rc::Rc};

thread_local! {
    static CACHE: RefCell<BTreeMap<String,Rc<Index>>> = const { RefCell::new(BTreeMap::new()) };
}

async fn lookup(collection: Collection<'_>, traffic: &Traffic) -> Result<Rc<Index>, String> {
    let release = collection.release;
    if let Some(found) = CACHE.with(|c| c.borrow().get(release).cloned()) {
        return Ok(found);
    }
    let url = collection.index_url();
    let data = remote::fetch_all(&url, traffic).await?;
    let parsed = Rc::new(parse(data, release)?);
    CACHE.with(|c| {
        let mut cache = c.borrow_mut();
        if cache.len() >= 2 {
            cache.pop_first();
        }
        cache.insert(release.to_owned(), parsed.clone());
    });
    Ok(parsed)
}

pub(crate) async fn urls(
    path: &str,
    clip: Option<Rect<f64>>,
    traffic: &Traffic,
) -> Result<Vec<(String, String)>, String> {
    if let Some(collection) = Collection::from_path(path) {
        match lookup(collection, traffic)
            .await
            .and_then(|index| collection.select(&index, clip))
        {
            Ok(selection) => {
                traffic.tell("index", selection.report)?;
                return Ok(selection.urls);
            }
            Err(reason) => {
                traffic.tell(
                    "index",
                    json!({"prefix":collection.prefix,"fallback":reason}),
                )?;
            }
        }
    }
    remote::parquet_urls(path, traffic).await
}
