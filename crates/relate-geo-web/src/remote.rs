//! Remote reads in the browser: GeoParquet over HTTP range requests
//! through the JS `fetch` API, and Overture part-file listing against
//! the public bucket's REST interface (ADR 0014).
//!
//! There is no socket and no `ureq` on wasm32, and `fetch` is async while
//! Parquet's [`ChunkReader`] is sync — so a read runs in two phases:
//!
//! 1. **Fetch.** The tail of every object (its footer, nearly always),
//!    then — from those footers, with the clip and the projection set —
//!    the byte ranges the decode will ask for
//!    ([`GeoparquetSource::data_ranges`]), merged into few requests
//!    ([`plan_requests`]) and fetched a few at a time. S3 listings are
//!    plain `ListObjectsV2` GETs, parsed by the same code the native
//!    reader uses.
//! 2. **Stream.** The sync decode over a [`FetchReader`], a sparse cache
//!    that answers every read from fetched ranges and refuses a miss.
//!    Nothing else is requested; an object is never downloaded whole.
//!
//! A release's `type=…` directory is many part files ([`Directory`]):
//! their footers are read a few at a time and only the parts the clip
//! touches are kept, so a theme of a hundred multi-megabyte footers does
//! not sit parsed in the tab. The several-pass themes also count the
//! bytes they plan to fetch against a bound ([`Budget`],
//! [`MAX_READ_BYTES`]) and refuse an area past it before fetching any.
//!
//! The full-read guard is the CLI's own: a remote import without a bbox
//! clip is refused with one sentence (the Overture envelope's, the
//! geo-import envelope's), unless `--allow-full-remote` says otherwise.
//! Public buckets only — requests are anonymous.

use bytes::Bytes;
use futures_util::StreamExt;
use js_sys::{Function, Promise, Reflect};
use parquet::errors::{ParquetError, Result as ParquetResult};
use parquet::file::reader::{ChunkReader, Length};
use relate_geo_io::remote as io_remote;
use relate_geo_io::{FeatureIter, FeatureSource, ReadOptions, ReadStats, Schema};
use serde_json::{json, Value};
use std::io;
use std::ops::Range;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use wasm_bindgen::{JsCast, JsValue};
use wasm_bindgen_futures::JsFuture;

/// Requests in flight at once.
const PARALLEL: usize = 8;
/// Attempts per request (connection errors, 5xx and 429 are retried).
const ATTEMPTS: u32 = 3;

// ---------------------------------------------------------------------------
// Traffic accounting
// ---------------------------------------------------------------------------

/// What a run's requests cost, for the summary's reader stats.
#[derive(Debug, Default)]
pub(crate) struct Traffic {
    control: Option<JsValue>,
    requests: AtomicU64,
    bytes: AtomicU64,
    footer_requests: AtomicU64,
    footer_bytes: AtomicU64,
}

impl Traffic {
    pub(crate) fn for_db(db: &JsValue) -> Self {
        Self {
            control: Reflect::get(db, &"spatialControl".into())
                .ok()
                .filter(JsValue::is_function),
            ..Self::default()
        }
    }

    pub(crate) fn tell(&self, event: &str, data: Value) -> Result<JsValue, String> {
        let Some(control) = &self.control else {
            return Ok(JsValue::UNDEFINED);
        };
        control
            .unchecked_ref::<Function>()
            .call2(&JsValue::UNDEFINED, &event.into(), &data.to_string().into())
            .map_err(|e| js_text(&e))
    }

    pub(crate) fn checkpoint(&self) -> Result<(), String> {
        self.tell("ready", Value::Null).map(|_| ())
    }

    fn request(&self, footer: bool) {
        self.requests.fetch_add(1, Ordering::Relaxed);
        if footer {
            self.footer_requests.fetch_add(1, Ordering::Relaxed);
        }
    }

    fn received(&self, footer: bool, n: usize) {
        self.bytes.fetch_add(n as u64, Ordering::Relaxed);
        if footer {
            self.footer_bytes.fetch_add(n as u64, Ordering::Relaxed);
        }
    }

    fn fold(&self, stats: &mut ReadStats) {
        stats.requests = self.requests.load(Ordering::Relaxed);
        stats.bytes_fetched = self.bytes.load(Ordering::Relaxed);
        stats.footer_requests = self.footer_requests.load(Ordering::Relaxed);
        stats.footer_bytes = self.footer_bytes.load(Ordering::Relaxed);
    }
}

// ---------------------------------------------------------------------------
// The fetch layer
// ---------------------------------------------------------------------------

/// A JS error as text.
fn js_text(v: &JsValue) -> String {
    v.as_string().unwrap_or_else(|| format!("{v:?}"))
}

/// The global `fetch(url, init)`, whatever the JS runtime is.
fn fetch_fn() -> Result<Function, String> {
    Reflect::get(&js_sys::global(), &JsValue::from_str("fetch"))
        .ok()
        .and_then(|f| f.dyn_into::<Function>().ok())
        .ok_or_else(|| "this JS runtime has no global fetch()".to_string())
}

/// `setTimeout`, as a future (the retry back-off; wasm has no clocks).
async fn sleep(ms: u32) {
    let _ = JsFuture::from(Promise::new(&mut |resolve_fn, _| {
        let global = js_sys::global();
        if let Ok(set) = Reflect::get(&global, &JsValue::from_str("setTimeout"))
            .and_then(|f| f.dyn_into::<Function>())
        {
            let _ = set.call2(&JsValue::NULL, &resolve_fn, &ms.into());
        }
    }))
    .await;
}

/// One HTTP exchange, as far as this module cares.
struct Reply {
    status: u16,
    content_range: Option<String>,
    body: Vec<u8>,
}

async fn fetch_once(url: &str, range: Option<&str>, follow: bool) -> Result<Reply, String> {
    let fetch = fetch_fn()?;
    let init = js_sys::Object::new();
    Reflect::set(
        &init,
        &JsValue::from_str("method"),
        &JsValue::from_str("GET"),
    )
    .map_err(|e| js_text(&e))?;
    // The default, "same-origin", can send cookies for an app-hosted
    // upload. The command contract calls for anonymous reads everywhere.
    Reflect::set(&init, &"credentials".into(), &"omit".into()).map_err(|e| js_text(&e))?;
    if !follow {
        Reflect::set(&init, &"redirect".into(), &"error".into()).map_err(|e| js_text(&e))?;
    }
    let headers = js_sys::Object::new();
    if let Some(range) = range {
        Reflect::set(&headers, &JsValue::from_str("Range"), &range.into())
            .map_err(|e| js_text(&e))?;
    }
    Reflect::set(&init, &JsValue::from_str("headers"), &headers.into()).map_err(|e| js_text(&e))?;
    let response = JsFuture::from(Promise::unchecked_from_js(
        fetch
            .call2(&JsValue::NULL, &url.into(), &init.into())
            .map_err(|e| format!("fetch(): {}", js_text(&e)))?,
    ))
    .await
    .map_err(|e| format!("await fetch: {}", js_text(&e)))?;
    let status = Reflect::get(&response, &JsValue::from_str("status"))
        .map_err(|e| format!("status: {}", js_text(&e)))?
        .as_f64()
        .unwrap_or_default() as u16;
    let headers = Reflect::get(&response, &JsValue::from_str("headers"))
        .map_err(|e| format!("headers: {}", js_text(&e)))?;
    let header = |name: &str| -> Option<String> {
        Reflect::get(&headers, &JsValue::from_str("get"))
            .ok()?
            .dyn_into::<Function>()
            .ok()?
            .call1(&headers, &name.into())
            .ok()?
            .as_string()
    };
    let content_range = header("content-range");
    let array_buffer = Reflect::get(&response, &JsValue::from_str("arrayBuffer"))
        .and_then(|f| f.dyn_into::<Function>())
        .map_err(|e| format!("array_buffer fn: {}", js_text(&e)))?;
    let buffer = JsFuture::from(Promise::unchecked_from_js(
        array_buffer
            .call0(&response)
            .map_err(|e| format!("array_buffer(): {}", js_text(&e)))?,
    ))
    .await
    .map_err(|e| format!("await array_buffer: {}", js_text(&e)))?;
    let body = js_sys::Uint8Array::new(&buffer).to_vec();
    Ok(Reply {
        status,
        content_range,
        body,
    })
}

/// One GET with retries: up to [`ATTEMPTS`] attempts, backing off, on
/// connection errors and on 5xx / 429 replies. Every attempt is counted.
async fn get(
    url: &str,
    range: Option<String>,
    traffic: &Traffic,
    footer: bool,
) -> Result<Reply, String> {
    exchange(url, range, traffic, footer, None).await
}

/// The same. `strict` is for a file of a host that the user named: no
/// redirect is followed, a missing file is a reply with its status, and a
/// body longer than this is refused.
async fn exchange(
    url: &str,
    range: Option<String>,
    traffic: &Traffic,
    footer: bool,
    strict: Option<u64>,
) -> Result<Reply, String> {
    if traffic.control.is_some() {
        let mut ask = json!({"url":url,"range":range,"footer":footer});
        if let Some(max) = strict {
            ask["strict"] = json!(true);
            ask["maxBytes"] = json!(max);
        }
        let request = traffic.tell("fetch", ask)?;
        let result = JsFuture::from(Promise::unchecked_from_js(request))
            .await
            .map_err(|e| js_text(&e))?;
        let reply = js_sys::Array::from(&result);
        let body = js_sys::Uint8Array::new(&reply.get(2)).to_vec();
        if !reply.get(3).is_truthy() {
            traffic.request(footer);
            traffic.received(footer, body.len());
        }
        return Ok(Reply {
            status: reply.get(0).as_f64().unwrap_or(0.) as u16,
            content_range: reply.get(1).as_string(),
            body,
        });
    }
    let mut last = String::new();
    for attempt in 0..ATTEMPTS {
        if attempt > 0 {
            sleep(200 * u32::pow(attempt, 2)).await;
        }
        traffic.request(footer);
        match fetch_once(url, range.as_deref(), strict.is_none()).await {
            Ok(reply) => {
                traffic.received(footer, reply.body.len());
                if matches!(reply.status, 429 | 500 | 502 | 503 | 504) {
                    last = format!("HTTP {}", reply.status);
                    continue;
                }
                return Ok(reply);
            }
            Err(e) => last = e,
        }
    }
    Err(format!(
        "{}: {last} (gave up after {ATTEMPTS} attempts)",
        io_remote::base_name(url)
    ))
}

/// A status that is not the range asked for, as an error naming the URL.
fn status_error(url: &str, status: u16) -> String {
    match status {
        404 => format!("{}: no such object (HTTP 404)", shown(url)),
        401 | 403 => format!(
            "{}: access denied (HTTP {status}); only public objects can be read — requests \
             are anonymous, no credentials are used",
            shown(url)
        ),
        s => format!("{}: unexpected HTTP {s}", shown(url)),
    }
}

/// A URL as shown in messages: without its query string.
fn shown(url: &str) -> &str {
    url.split('?').next().unwrap_or(url)
}

/// A GeoJSON (or any) document fetched whole: one GET, its body. There is
/// nothing to range over.
pub(crate) async fn fetch_all(url: &str, traffic: &Traffic) -> Result<Vec<u8>, String> {
    let reply = get(url, None, traffic, false).await?;
    if reply.status == 200 {
        Ok(reply.body)
    } else {
        Err(status_error(url, reply.status))
    }
}

/// GET `start..end` of `url`: a 206 with exactly those bytes.
async fn get_range(
    url: &str,
    range: Range<u64>,
    traffic: &Traffic,
    footer: bool,
) -> Result<Bytes, String> {
    let want = (range.end - range.start) as usize;
    let reply = get(
        url,
        Some(format!("bytes={}-{}", range.start, range.end - 1)),
        traffic,
        footer,
    )
    .await?;
    match reply.status {
        206 if reply.body.len() == want
            && reply
                .content_range
                .as_deref()
                .and_then(io_remote::parse_content_range)
                .is_some_and(|(first, last, total)| {
                    first == range.start && last == range.end - 1 && last < total
                }) =>
        {
            Ok(Bytes::from(reply.body))
        }
        206 => Err(format!(
            "{}: asked for bytes {}-{} and received {} bytes",
            shown(url),
            range.start,
            range.end - 1,
            reply.body.len()
        )),
        200 => Err(format!(
            "{}: the server does not honour HTTP Range requests (it answered HTTP 200); \
             remote reads need them",
            shown(url)
        )),
        s => Err(status_error(url, s)),
    }
}

/// Fetch what a [`Supply`](io_remote::supply::Supply) could not answer, a
/// few requests at a time.
pub(crate) async fn fill(
    supply: &io_remote::supply::Supply,
    wanted: Vec<io_remote::supply::Want>,
    traffic: &Traffic,
) -> Result<(), String> {
    in_parallel(wanted, PARALLEL, |want| async move {
        let range = want.part.header();
        let reply = exchange(&want.url, range, traffic, want.metadata, Some(want.max))
            .await
            .map_err(|e| {
                format!(
                    "{}: {e}. The server must allow cross-origin range requests for a browser \
                     to read it",
                    shown(&want.url)
                )
            })?;
        supply
            .put(
                &want,
                reply.status,
                reply.content_range.as_deref(),
                reply.body,
            )
            .map_err(|e| e.to_string())
    })
    .await
    .map(|_| ())
}

/// Run `work` over `items`, at most `n` at a time; results in input
/// order, or the first error. Concurrency across JS promises: wasm32 has
/// no threads, and `fetch` needs the event loop.
async fn in_parallel<T, R, F>(
    items: Vec<T>,
    n: usize,
    work: impl Fn(T) -> F + Clone,
) -> Result<Vec<R>, String>
where
    F: std::future::Future<Output = Result<R, String>>,
{
    let results: Vec<(usize, Result<R, String>)> =
        futures_util::stream::iter(items.into_iter().enumerate().map(|(i, item)| {
            let work = work.clone();
            async move { (i, work(item).await) }
        }))
        .buffer_unordered(n.max(1))
        .collect()
        .await;
    let mut out: Vec<Option<Result<R, String>>> = Vec::with_capacity(results.len());
    for _ in 0..results.len() {
        out.push(None);
    }
    for (i, r) in results {
        out[i] = Some(r);
    }
    out.into_iter()
        .collect::<Option<Vec<_>>>()
        .ok_or_else(|| "a fetch worker stopped early".to_string())?
        .into_iter()
        .collect()
}

// ---------------------------------------------------------------------------
// Listing
// ---------------------------------------------------------------------------

/// The `.parquet` objects under an HTTPS bucket prefix, in key order: a
/// public bucket's `ListObjectsV2` interface, fetched page by page.
pub(crate) async fn list_parquet_objects(
    base: &str,
    prefix: &str,
    traffic: &Traffic,
) -> Result<Vec<(String, u64)>, String> {
    let mut all: Vec<(String, u64)> = Vec::new();
    let mut token: Option<String> = None;
    // 10,000 pages is ten million keys: a listing that long is a mistake.
    for _ in 0..10_000 {
        let mut url = format!(
            "{base}/?list-type=2&prefix={}",
            io_remote::encode(prefix, false)
        );
        if let Some(t) = &token {
            url.push_str(&format!(
                "&continuation-token={}",
                io_remote::encode(t, false)
            ));
        }
        let reply = get(&url, None, traffic, false).await?;
        if reply.status != 200 {
            return Err(status_error(base, reply.status));
        }
        let page = io_remote::parse_list_page(&String::from_utf8_lossy(&reply.body))
            .map_err(|e| e.to_string())?;
        all.extend(page.objects);
        match page.next {
            Some(t) => token = Some(t),
            None => {
                return Ok(io_remote::parquet_objects(io_remote::ListPage {
                    objects: all,
                    ..Default::default()
                }))
            }
        }
    }
    Err(format!("{base}: the listing of '{prefix}' does not end"))
}

/// Resolve an HTTP object, an S3 object or an S3 prefix in key order.
/// Overture's regional endpoint is known; other buckets use S3's global
/// endpoint and the browser's normal redirect and CORS handling.
pub(crate) async fn parquet_urls(
    path: &str,
    traffic: &Traffic,
) -> Result<Vec<(String, String)>, String> {
    use io_remote::{parse_url, Location};
    let (bucket, key) = match parse_url(path).map_err(|e| e.to_string())? {
        Location::Http(url) => {
            let name = io_remote::base_name(shown(&url)).to_string();
            return Ok(vec![(name, url)]);
        }
        Location::S3 { bucket, key } => (bucket, key),
    };
    let base = if bucket == io_remote::OVERTURE_BUCKET {
        io_remote::s3_base(&bucket, io_remote::OVERTURE_REGION)
    } else if bucket.contains('.') {
        format!("https://s3.amazonaws.com/{bucket}")
    } else {
        format!("https://{bucket}.s3.amazonaws.com")
    };
    let object = |k: &str| {
        (
            io_remote::base_name(k).to_string(),
            format!("{base}/{}", io_remote::encode(k, true)),
        )
    };
    if io_remote::is_parquet_name(&key) {
        return Ok(vec![object(&key)]);
    }
    let prefix = if key.is_empty() || key.ends_with('/') {
        key
    } else {
        format!("{key}/")
    };
    let objects = list_parquet_objects(&base, &prefix, traffic).await?;
    if objects.is_empty() {
        return Err(format!(
            "{path}: no parquet part files found under this prefix"
        ));
    }
    Ok(objects.iter().map(|(k, _)| object(k)).collect())
}

/// The newest release id in the public Overture bucket (a `release/`
/// listing with the `/` delimiter).
pub(crate) async fn overture_latest_release(traffic: &Traffic) -> Result<String, String> {
    let base = io_remote::s3_base(io_remote::OVERTURE_BUCKET, io_remote::OVERTURE_REGION);
    let mut url = format!("{base}/?list-type=2&prefix=release/&delimiter=/");
    let mut ids: Vec<String> = Vec::new();
    let mut token: Option<String> = None;
    for _ in 0..10_000 {
        if let Some(t) = &token {
            url = format!(
                "{base}/?list-type=2&prefix=release/&delimiter=/&continuation-token={}",
                io_remote::encode(t, false)
            );
        }
        let reply = get(&url, None, traffic, false).await?;
        if reply.status != 200 {
            return Err(status_error(&base, reply.status));
        }
        let page = io_remote::parse_list_page(&String::from_utf8_lossy(&reply.body))
            .map_err(|e| e.to_string())?;
        ids.extend(io_remote::release_ids(&page.prefixes));
        match page.next {
            Some(t) => token = Some(t),
            None => {
                return ids.pop().ok_or_else(|| {
                    format!(
                        "no release under s3://{}/release/",
                        io_remote::OVERTURE_BUCKET
                    )
                })
            }
        }
    }
    Err("the listing of the Overture releases does not end".into())
}

// ---------------------------------------------------------------------------
// The range reader
// ---------------------------------------------------------------------------

#[derive(Debug)]
struct Segment {
    start: u64,
    data: Bytes,
}

impl Segment {
    fn end(&self) -> u64 {
        self.start + self.data.len() as u64
    }
}

#[derive(Debug)]
struct Inner {
    url: String,
    len: u64,
    footer_len: u64,
    /// Fetched ranges, sorted, non-overlapping.
    cache: Mutex<Vec<Segment>>,
    traffic: Arc<Traffic>,
}

/// One remote object as a Parquet [`ChunkReader`] over fetched ranges: a
/// read is served from the cache or refused — the async phase has already
/// fetched what the decode asks for. Clones share the cache.
#[derive(Debug, Clone)]
pub(crate) struct FetchReader {
    inner: Arc<Inner>,
}

impl FetchReader {
    /// Open one object: fetch its last `tail` bytes, which give the
    /// length and (nearly always) the whole Parquet footer; a second
    /// request fetches the rest of a larger footer. `200` answers are
    /// accepted only when the whole object fits the tail.
    pub(crate) async fn open(url: &str, tail: u64, traffic: Arc<Traffic>) -> Result<Self, String> {
        let tail = tail.clamp(8, io_remote::MAX_TAIL);
        let reply = get(url, Some(format!("bytes=-{tail}")), &traffic, true).await?;
        let (start, len, body) = match reply.status {
            206 => {
                let (first, last, total) = reply
                    .content_range
                    .as_deref()
                    .and_then(io_remote::parse_content_range)
                    .ok_or_else(|| {
                        format!("{}: a 206 reply without a usable Content-Range", shown(url))
                    })?;
                if last.checked_add(1) != Some(total)
                    || first != total.saturating_sub(tail)
                    || reply.body.len() as u64 != total - first
                {
                    return Err(format!(
                        "{}: asked for the last {tail} bytes and received bytes {first}-{last} \
                         of {total} ({} bytes)",
                        shown(url),
                        reply.body.len()
                    ));
                }
                (first, total, reply.body)
            }
            200 if reply.body.len() as u64 <= tail => (0, reply.body.len() as u64, reply.body),
            200 => return Err(format!("{}: server ignored range", shown(url))),
            416 => (0, 0, Vec::new()),
            s => return Err(status_error(url, s)),
        };
        let mut data = Bytes::from(body);
        let mut start = start;
        let footer_len = io_remote::parquet_footer_len(&data).unwrap_or(0);
        if footer_len <= len && footer_len > data.len() as u64 {
            // The footer starts before the tail: fetch the missing
            // front and make one piece of the two.
            let front = get_range(url, len - footer_len..start, &traffic, true).await?;
            let mut whole = bytes::BytesMut::with_capacity(front.len() + data.len());
            whole.extend_from_slice(&front);
            whole.extend_from_slice(&data);
            start = len - footer_len;
            data = whole.freeze();
        }
        let cache = if data.is_empty() {
            Vec::new()
        } else {
            vec![Segment { start, data }]
        };
        Ok(Self {
            inner: Arc::new(Inner {
                url: url.to_string(),
                len,
                footer_len,
                cache: Mutex::new(cache),
                traffic,
            }),
        })
    }

    /// The object's size in bytes.
    #[allow(dead_code)]
    pub(crate) fn size(&self) -> u64 {
        self.inner.len
    }

    /// The Parquet footer's size in bytes (metadata plus the 8-byte tail);
    /// 0 when the object does not end in the Parquet magic.
    pub(crate) fn footer_len(&self) -> u64 {
        self.inner.footer_len
    }

    fn cache(&self) -> std::sync::MutexGuard<'_, Vec<Segment>> {
        self.inner.cache.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The cached bytes from `pos` on, when one segment holds `pos`.
    fn cached_from(&self, pos: u64) -> Option<Bytes> {
        self.cache()
            .iter()
            .find(|s| s.start <= pos && pos < s.end())
            .map(|s| s.data.slice((pos - s.start) as usize..))
    }

    /// Fetch the byte ranges that are about to be decoded, merged into as
    /// few requests as [`COALESCE_GAP`] and [`MAX_PART`] allow, a few at a
    /// time. Ranges already held are not fetched again.
    pub(crate) async fn prefetch(&self, ranges: &[Range<u64>]) -> Result<(), String> {
        let missing: Vec<Range<u64>> = {
            let cache = self.cache();
            ranges
                .iter()
                .filter(|r| !cache.iter().any(|s| s.start <= r.start && r.end <= s.end()))
                .cloned()
                .collect()
        };
        let plan = io_remote::plan_requests(
            &missing,
            self.inner.len,
            io_remote::COALESCE_GAP,
            io_remote::MAX_PART,
        );
        let parts: Vec<Range<u64>> = plan.iter().flat_map(|(_, p)| p.iter().cloned()).collect();
        let url = self.inner.url.clone();
        let traffic = self.inner.traffic.clone();
        let fetched: Vec<Bytes> = in_parallel(parts, PARALLEL, |part| {
            get_range(&url, part, &traffic, false)
        })
        .await?
        .into_iter()
        .collect();
        let mut it = fetched.into_iter();
        let mut segments = Vec::with_capacity(plan.len());
        for (merged, parts) in &plan {
            let data = if parts.len() == 1 {
                it.next().unwrap_or_default()
            } else {
                let mut whole =
                    bytes::BytesMut::with_capacity((merged.end - merged.start) as usize);
                for _ in parts {
                    whole.extend_from_slice(&it.next().unwrap_or_default());
                }
                whole.freeze()
            };
            segments.push(Segment {
                start: merged.start,
                data,
            });
        }
        let mut cache = self.cache();
        cache.extend(segments);
        cache.sort_by_key(|s| s.start);
        Ok(())
    }

    /// The cached bytes of `start..end`; a miss is an error (the async
    /// phase fetched less than the decode asked for).
    fn take(&self, start: u64, end: u64) -> ParquetResult<Bytes> {
        self.cached_from(start)
            .filter(|data| data.len() as u64 >= end - start)
            .map(|data| data.slice(..(end - start) as usize))
            .ok_or_else(|| {
                ParquetError::General(format!(
                    "{}: bytes {}-{} were not fetched (the ranges must be prefetched before \
                     the decode runs)",
                    shown(&self.inner.url),
                    start,
                    end
                ))
            })
    }
}

impl Length for FetchReader {
    fn len(&self) -> u64 {
        self.inner.len
    }
}

impl ChunkReader for FetchReader {
    type T = FetchRead;

    fn get_read(&self, start: u64) -> ParquetResult<FetchRead> {
        if start > self.inner.len {
            return Err(ParquetError::EOF(format!(
                "a read at byte {start} of a {}-byte object",
                self.inner.len
            )));
        }
        Ok(FetchRead {
            reader: self.clone(),
            pos: start,
            buf: Bytes::new(),
        })
    }

    fn get_bytes(&self, start: u64, length: usize) -> ParquetResult<Bytes> {
        let end = start
            .checked_add(length as u64)
            .filter(|end| *end <= self.inner.len)
            .ok_or_else(|| {
                ParquetError::EOF(format!(
                    "bytes {start}+{length} of a {}-byte object",
                    self.inner.len
                ))
            })?;
        if length == 0 {
            return Ok(Bytes::new());
        }
        self.take(start, end)
    }
}

/// The sequential reader of a [`FetchReader`].
pub(crate) struct FetchRead {
    reader: FetchReader,
    pos: u64,
    buf: Bytes,
}

impl io::Read for FetchRead {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        if out.is_empty() || self.pos >= self.reader.inner.len {
            return Ok(0);
        }
        if self.buf.is_empty() {
            self.buf = self.reader.cached_from(self.pos).ok_or_else(|| {
                io::Error::other(format!(
                    "{}: a read at byte {} was not fetched",
                    shown(&self.reader.inner.url),
                    self.pos
                ))
            })?;
        }
        let n = out.len().min(self.buf.len());
        out[..n].copy_from_slice(&self.buf.split_to(n));
        self.pos += n as u64;
        Ok(n)
    }
}

// ---------------------------------------------------------------------------
// Sources
// ---------------------------------------------------------------------------

/// A source over one fetched part file.
fn source_over(
    name: &str,
    reader: &FetchReader,
    opts: &ReadOptions,
) -> relate_geo_io::geoparquet::GeoparquetSource<FetchReader> {
    let handle = reader.clone();
    relate_geo_io::geoparquet::GeoparquetSource::from_opener(
        name.to_string(),
        move || Ok(handle.clone()),
        opts,
    )
}

/// Several remote GeoParquet part files read as one stream, in key order
/// (a release's `type=…` directory; one object is one part). The run's
/// reader stats carry the fetch traffic, so the summary shows the range
/// requests and their bytes.
pub(crate) struct Parts {
    parts: Vec<relate_geo_io::geoparquet::GeoparquetSource<FetchReader>>,
    traffic: Arc<Traffic>,
    /// Retain the schema even when the clip leaves no part files.
    schema: Schema,
    /// Part files a [`Directory`] dropped on their footer, and the row
    /// groups they hold: read, so counted.
    pruned_files: u64,
    pruned_row_groups: u64,
}

// ---------------------------------------------------------------------------
// The read bound
// ---------------------------------------------------------------------------

/// The most a browser import of a several-pass Overture theme
/// (`transportation`, `divisions`) plans to fetch as data: every range a
/// read asks for is held in the tab's memory until the run ends (ADR
/// 0014), so an area whose row groups come to more is refused before any
/// of them is requested. Footers are not part of it — they are fetched a
/// few at a time and kept only for the part files the area touches.
///
/// Where it sits (release 2026-11-18.0; README.md has the table): the
/// divisions of a few blocks plan 58 to 102 MB wherever they are (the
/// row groups that hold a country's and a state's polygons); the streets
/// of a few blocks 15 to 54 MB, of a 16 km city 67 MB, of a 47 km
/// conurbation 170 MB (1.1 million arcs) and of a 78 km metropolitan
/// area 229 MB. The bound lets a few blocks through wherever they were
/// measured and stops before the metropolitan area. (The bridge's wasm
/// memory stood at 165 MiB after runs that planned up to 102 MB.)
pub(crate) const MAX_READ_BYTES: u64 = relate_geo_io::remote::MULTIPASS_PROJECTED_BYTES;

/// What a run has planned to fetch as data ranges, against its bound.
#[derive(Debug)]
pub(crate) struct Budget {
    theme: String,
    limit: Option<u64>,
    planned: u64,
}

impl Budget {
    /// No bound: the one-pass feature themes, bounded by their area
    /// alone.
    pub(crate) fn unbounded() -> Self {
        Self {
            theme: String::new(),
            limit: None,
            planned: 0,
        }
    }

    /// At most `limit` bytes of data ranges for one import of `theme`.
    pub(crate) fn bounded(theme: &str, limit: u64) -> Self {
        Self {
            theme: theme.to_string(),
            limit: Some(limit),
            planned: 0,
        }
    }

    /// The data bytes planned so far.
    pub(crate) fn planned(&self) -> u64 {
        self.planned
    }

    /// Add the planned bytes of one more part file of `what` (`segments`,
    /// `division areas`, …). Past the bound the import is refused, in one
    /// sentence that says what the bound is.
    pub(crate) fn charge(&mut self, bytes: u64, what: &str) -> Result<(), String> {
        self.planned += bytes;
        let mib = |n: u64| n.div_ceil(1024 * 1024);
        match self.limit {
            Some(limit) if self.planned > limit => Err(format!(
                "this area is too large for a browser import of --theme {}: reading it would \
                 fetch more than {} MiB of row groups, the most a browser import reads ({} MiB \
                 were planned when its {what} passed the bound) — draw a smaller area, or \
                 import it with the overture-to-graph CLI",
                self.theme,
                mib(limit),
                mib(self.planned),
            )),
            _ => Ok(()),
        }
    }
}

// ---------------------------------------------------------------------------
// A release directory
// ---------------------------------------------------------------------------

/// One part file a [`Directory`] kept: its reader (the footer's bytes,
/// then the fetched ranges) and the ranges a read of it asks for.
struct Kept {
    name: String,
    reader: FetchReader,
    ranges: Vec<Range<u64>>,
}

/// A `type=…` directory of a release, opened for one clip and one
/// projection: every part file's footer is read, a few at a time, and
/// only the parts with a row group the clip leaves are kept, with the
/// byte ranges a read of them asks for. The rest are dropped on the
/// spot — a footer of the transportation theme is megabytes and the
/// theme has over a hundred part files, which a tab cannot hold parsed.
///
/// [`Self::fetch`] then fetches the ranges, and [`Self::parts`] hands out
/// a new source over them for every pass (the same clip, the same
/// columns or fewer; anything else is a miss the reader names).
pub(crate) struct Directory {
    kept: Vec<Kept>,
    opts: ReadOptions,
    /// The first part file's schema (feature count and extent removed
    /// when there are several: they would take every footer).
    schema: Schema,
    files: u64,
    pruned_files: u64,
    pruned_row_groups: u64,
    traffic: Arc<Traffic>,
}

impl Directory {
    /// A directory with no part files: a source that yields nothing
    /// (the connectors of an area without a segment).
    pub(crate) fn empty(traffic: Arc<Traffic>) -> Self {
        Self {
            kept: Vec::new(),
            opts: ReadOptions::default(),
            schema: Schema::default(),
            files: 0,
            pruned_files: 0,
            pruned_row_groups: 0,
            traffic,
        }
    }

    /// Read the footers of `urls` (`(name, url)` pairs, in key order) and
    /// keep the parts `clip` leaves. `project` names the columns the read
    /// decodes, given the schema (`None` = all of them); every kept
    /// part's planned bytes are charged to `budget` as they are found, so
    /// an area past the bound stops here, having fetched footers only.
    pub(crate) async fn open(
        urls: Vec<(String, String)>,
        clip: Option<geo::Rect<f64>>,
        project: impl Fn(&Schema) -> Option<Vec<String>>,
        budget: &mut Budget,
        what: &str,
        traffic: Arc<Traffic>,
    ) -> Result<Self, String> {
        Self::open_with(
            urls,
            ReadOptions {
                clip,
                ..Default::default()
            },
            |schema, opts| {
                opts.columns = project(schema);
                Ok(())
            },
            budget,
            what,
            traffic,
        )
        .await
    }

    /// Plan a generic dataset's clip and projection after reading its CRS.
    /// Both the one-object and directory paths then fetch only the ranges
    /// needed by the decoder. Keep --srid overrides from the first footer.
    pub(crate) async fn open_with(
        urls: Vec<(String, String)>,
        opts: ReadOptions,
        configure: impl Fn(&Schema, &mut ReadOptions) -> Result<(), String>,
        budget: &mut Budget,
        what: &str,
        traffic: Arc<Traffic>,
    ) -> Result<Self, String> {
        let mut dir = Self::empty(traffic.clone());
        dir.opts = opts;
        let many = urls.len() > 1;
        let mut smallest_footer = io_remote::DEFAULT_TAIL;
        // Eight footers at a time; each chunk guesses its tail from the
        // smallest footer the chunks before it saw.
        for chunk in urls.chunks(PARALLEL) {
            let opened = in_parallel(chunk.to_vec(), PARALLEL, |(name, url)| {
                let traffic = traffic.clone();
                async move {
                    let reader = FetchReader::open(&url, smallest_footer, traffic).await?;
                    Ok::<_, String>((name, reader))
                }
            })
            .await?;
            if let Some(smallest) = opened
                .iter()
                .map(|(_, r)| r.footer_len())
                .filter(|f| *f > 0)
                .min()
            {
                smallest_footer = (smallest + smallest / 8 + 4096).min(io_remote::MAX_TAIL);
            }
            for (name, reader) in opened {
                dir.admit(name, reader, many, &configure, budget, what)?;
            }
        }
        Ok(dir)
    }

    /// Plan one part file from its footer: kept with its ranges, or
    /// dropped when the clip leaves none of its row groups.
    fn admit(
        &mut self,
        name: String,
        reader: FetchReader,
        many: bool,
        configure: &impl Fn(&Schema, &mut ReadOptions) -> Result<(), String>,
        budget: &mut Budget,
        what: &str,
    ) -> Result<(), String> {
        let mut source = source_over(&name, &reader, &self.opts);
        if self.files == 0 {
            let mut schema = source.schema().map_err(|e| e.to_string())?;
            if many {
                schema.feature_count = None;
                schema.extent = None;
            }
            configure(&schema, &mut self.opts)?;
            self.schema = schema;
        }
        self.files += 1;
        source.set_columns(self.opts.columns.clone());
        source.set_clip(self.opts.clip);
        let plan = source.data_plan().map_err(|e| e.to_string())?;
        if plan.row_groups_read == 0 {
            self.pruned_files += 1;
            self.pruned_row_groups += plan.row_groups;
            return Ok(());
        }
        budget.charge(plan.bytes(), what)?;
        let missing: Vec<_> = plan
            .ranges
            .iter()
            .filter(|r| {
                !reader
                    .cache()
                    .iter()
                    .any(|s| s.start <= r.start && r.end <= s.end())
            })
            .cloned()
            .collect();
        let transfer: u64 = io_remote::plan_requests(
            &missing,
            reader.size(),
            io_remote::COALESCE_GAP,
            io_remote::MAX_PART,
        )
        .iter()
        .map(|(r, _)| r.end - r.start)
        .sum();
        self.traffic.tell("file",json!({"name":name,"source":shown(&reader.inner.url),"size":reader.size(),
            "phase":what,"columns":self.opts.columns,"schema":self.schema.column_names(),
            "rows":plan.rows,"projectedBytes":plan.bytes(),"transferBytes":transfer,"uncompressedBytes":plan.uncompressed_bytes}))?;
        self.kept.push(Kept {
            name,
            reader,
            ranges: plan.ranges,
        });
        Ok(())
    }

    /// The directory's schema: its first part file's.
    pub(crate) fn schema(&self) -> &Schema {
        &self.schema
    }

    /// Fetch what a read of the kept parts asks for, merged into few
    /// requests, a few parts at a time.
    pub(crate) async fn fetch(&self) -> Result<(), String> {
        let planned: Vec<(FetchReader, Vec<Range<u64>>)> = self
            .kept
            .iter()
            .map(|k| (k.reader.clone(), k.ranges.clone()))
            .collect();
        in_parallel(planned, PARALLEL, |(reader, ranges)| async move {
            reader.prefetch(&ranges).await
        })
        .await
        .map(|_: Vec<()>| ())
    }

    /// A new source over the kept parts, for one pass: `clip` and
    /// `columns` are the reader's hints, as [`relate_geo_io::open`] takes
    /// them. The decode is answered from the fetched ranges alone.
    pub(crate) fn parts(
        &self,
        clip: Option<geo::Rect<f64>>,
        columns: Option<Vec<String>>,
    ) -> Parts {
        let opts = ReadOptions {
            clip,
            columns,
            ..self.opts.clone()
        };
        Parts {
            parts: self
                .kept
                .iter()
                .map(|k| source_over(&k.name, &k.reader, &opts))
                .collect(),
            traffic: self.traffic.clone(),
            schema: self.schema.clone(),
            pruned_files: self.pruned_files,
            pruned_row_groups: self.pruned_row_groups,
        }
    }

    /// The initial pass of an inspect or import uses the planned options.
    pub(crate) fn planned_parts(&self) -> Parts {
        self.parts(self.opts.clip, self.opts.columns.clone())
    }
}

impl FeatureSource for Parts {
    fn schema(&mut self) -> io::Result<Schema> {
        Ok(self.schema.clone())
    }

    fn set_clip(&mut self, clip: Option<geo::Rect<f64>>) {
        for p in &mut self.parts {
            p.set_clip(clip);
        }
    }

    fn set_columns(&mut self, columns: Option<Vec<String>>) {
        for p in &mut self.parts {
            p.set_columns(columns.clone());
        }
    }

    fn features(&mut self) -> io::Result<FeatureIter<'_>> {
        let iters = self
            .parts
            .iter_mut()
            .map(|p| p.features())
            .collect::<io::Result<Vec<_>>>()?;
        Ok(Box::new(StopAfterFatal {
            inner: iters.into_iter().flatten(),
            stopped: false,
        }))
    }

    fn stats(&self) -> ReadStats {
        let mut total = ReadStats::default();
        for p in &self.parts {
            total.merge(&p.stats());
        }
        total.files_read = Some(
            self.parts
                .iter()
                .filter(|p| p.stats().row_groups_read.unwrap_or(0) > 0)
                .count() as u64,
        );
        if self.pruned_files > 0 {
            // Their footers were read: the files and their row groups
            // count, none of them as read.
            total.files += self.pruned_files;
            total.row_groups_total =
                Some(total.row_groups_total.unwrap_or(0) + self.pruned_row_groups);
            total.row_groups_read = Some(total.row_groups_read.unwrap_or(0));
        }
        self.traffic.fold(&mut total);
        total
    }
}

/// Ends a stream after its first fatal error (one bad record is skipped;
/// a failure of the source is the end).
struct StopAfterFatal<I> {
    inner: I,
    stopped: bool,
}

impl<I: Iterator<Item = io::Result<relate_geo_io::Feature>>> Iterator for StopAfterFatal<I> {
    type Item = io::Result<relate_geo_io::Feature>;

    fn next(&mut self) -> Option<Self::Item> {
        if self.stopped {
            return None;
        }
        let item = self.inner.next()?;
        if let Err(e) = &item {
            if relate_geo_io::is_record_error(e) {
                return Some(item);
            }
            self.stopped = true;
        }
        Some(item)
    }
}

/// An exact polygon clip over a source: features that do not intersect
/// the polygon are dropped (the reader's bbox hint already pruned the
/// rest) and counted, for the run's `outsidePolygon` detail.
pub(crate) struct PolygonClip {
    inner: Box<dyn FeatureSource>,
    polygon: geo::Geometry<f64>,
    dropped: Arc<AtomicU64>,
}

impl PolygonClip {
    pub(crate) fn new(inner: Box<dyn FeatureSource>, polygon: geo::Geometry<f64>) -> Self {
        Self {
            inner,
            polygon,
            dropped: Arc::new(AtomicU64::new(0)),
        }
    }

    /// The shared counter of features the exact clip dropped.
    pub(crate) fn dropped_handle(&self) -> Arc<AtomicU64> {
        self.dropped.clone()
    }
}

impl FeatureSource for PolygonClip {
    fn schema(&mut self) -> io::Result<Schema> {
        self.inner.schema()
    }

    fn set_clip(&mut self, clip: Option<geo::Rect<f64>>) {
        self.inner.set_clip(clip)
    }

    fn set_columns(&mut self, columns: Option<Vec<String>>) {
        self.inner.set_columns(columns)
    }

    fn features(&mut self) -> io::Result<FeatureIter<'_>> {
        let polygon = self.polygon.clone();
        let dropped = self.dropped.clone();
        Ok(Box::new(self.inner.features()?.filter_map(
            move |item| match item {
                Ok(f) => {
                    if relate_geo::predicate::eval(
                        relate_geo::predicate::Predicate::Intersects,
                        &f.geometry,
                        &polygon,
                    ) {
                        Some(Ok(f))
                    } else {
                        dropped.fetch_add(1, Ordering::Relaxed);
                        None
                    }
                }
                Err(e) => Some(Err(e)),
            },
        )))
    }

    fn stats(&self) -> ReadStats {
        self.inner.stats()
    }
}

#[cfg(test)]
impl FetchReader {
    /// A reader whose cache holds the footer only — the tail bytes of
    /// `bytes`, with the footer's front fetched when the tail did not
    /// reach it: what [`FetchReader::open`] does, without a network.
    /// `prefetch_from` then stands in for the fetch phase.
    fn from_bytes(url: &str, bytes: &[u8], tail: u64) -> Self {
        let len = bytes.len() as u64;
        let mut start = len.saturating_sub(tail);
        let mut data = Bytes::copy_from_slice(&bytes[start as usize..]);
        let footer_len = io_remote::parquet_footer_len(&data).unwrap_or(0);
        if footer_len <= len && footer_len > data.len() as u64 {
            start = len - footer_len;
            data = Bytes::copy_from_slice(&bytes[start as usize..]);
        }
        Self {
            inner: Arc::new(Inner {
                url: url.to_string(),
                len,
                footer_len,
                cache: Mutex::new(vec![Segment { start, data }]),
                traffic: Arc::new(Traffic::default()),
            }),
        }
    }

    /// Fill the cache with `ranges` copied from `bytes`, one segment per
    /// range, exactly as a successful `prefetch` leaves it.
    fn prefetch_from(&self, bytes: &[u8], ranges: &[Range<u64>]) {
        let mut cache = self.cache();
        for r in ranges {
            cache.push(Segment {
                start: r.start,
                data: Bytes::copy_from_slice(&bytes[r.start as usize..r.end as usize]),
            });
        }
        cache.sort_by_key(|s| s.start);
    }
}

#[cfg(test)]
impl Directory {
    /// What [`Directory::open`] and [`Directory::fetch`] leave, without a
    /// network: `files` are `(name, bytes)` part files, each admitted
    /// from its footer alone, and the kept ones are given exactly the
    /// ranges planned for them — so a read that asks for anything else
    /// misses, as it would in a browser.
    pub(crate) fn from_files(
        files: &[(String, Vec<u8>)],
        clip: Option<geo::Rect<f64>>,
        project: impl Fn(&Schema) -> Option<Vec<String>>,
        budget: &mut Budget,
        what: &str,
    ) -> Result<Self, String> {
        let mut dir = Self::empty(Arc::new(Traffic::default()));
        dir.opts.clip = clip;
        for (name, bytes) in files {
            let reader =
                FetchReader::from_bytes(&format!("https://bucket.example/{name}"), bytes, 4096);
            let kept = dir.kept.len();
            dir.admit(
                name.clone(),
                reader,
                files.len() > 1,
                &|schema, opts| {
                    opts.columns = project(schema);
                    Ok(())
                },
                budget,
                what,
            )?;
            if let Some(k) = dir.kept.get(kept) {
                k.reader.prefetch_from(bytes, &k.ranges);
            }
        }
        Ok(dir)
    }

    /// Part files kept, and part files dropped on their footer.
    pub(crate) fn kept_and_pruned(&self) -> (usize, u64) {
        (self.kept.len(), self.pruned_files)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MIB: u64 = 1024 * 1024;

    /// The refusal is one sentence, and says what the bound is.
    #[test]
    fn a_read_past_the_bound_is_refused_in_one_sentence() {
        let mut budget = Budget::bounded("transportation", 8 * MIB);
        budget.charge(5 * MIB, "segments").unwrap();
        budget.charge(3 * MIB, "segments").unwrap();
        assert_eq!(budget.planned(), 8 * MIB, "the bound itself is allowed");
        let e = budget.charge(MIB + 1, "connectors").unwrap_err();
        assert!(e.contains("--theme transportation"), "{e}");
        assert!(e.contains("more than 8 MiB of row groups"), "{e}");
        assert!(
            e.contains("10 MiB were planned when its connectors passed the bound"),
            "{e}"
        );
        assert!(e.contains("draw a smaller area"), "{e}");
        assert!(!e.contains(". "), "one sentence: {e}");

        // The feature themes are bounded by their area alone.
        let mut open = Budget::unbounded();
        open.charge(u64::MAX / 2, "places").unwrap();
    }

    /// A release directory is read footer by footer, and a part file is
    /// kept only when the clip leaves one of its row groups: what the
    /// kept parts yield is what the files yield, and the dropped ones
    /// still count as read.
    #[test]
    fn a_directory_keeps_only_the_part_files_the_clip_touches() {
        let dir =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/overture/places");
        let files: Vec<(String, Vec<u8>)> = ["part-00000.parquet", "part-00001.parquet"]
            .iter()
            .map(|name| (name.to_string(), std::fs::read(dir.join(name)).unwrap()))
            .collect();
        let keys = |source: &mut dyn FeatureSource| -> Vec<String> {
            source
                .features()
                .unwrap()
                .filter_map(|f| f.ok().map(|f| f.key))
                .collect()
        };
        let here = relate_geo_io::Window::parse_bbox("-123,45,-122,46").unwrap();
        let options = |clip| ReadOptions {
            clip: Some(clip),
            ..Default::default()
        };

        let mut budget = Budget::bounded("places", MAX_READ_BYTES);
        let kept =
            Directory::from_files(&files, Some(here), |_| None, &mut budget, "places").unwrap();
        assert_eq!(kept.kept_and_pruned(), (2, 0));
        assert!(budget.planned() > 0, "the kept parts' ranges are charged");
        let mut parts = kept.parts(Some(here), None);
        let mut whole = relate_geo_io::open(&dir, &options(here)).unwrap();
        let read = keys(&mut parts);
        assert!(!read.is_empty());
        assert_eq!(read, keys(whole.as_mut()));
        let (stats, native) = (parts.stats(), whole.stats());
        assert_eq!(stats.files, 2);
        assert_eq!(stats.files_read, Some(2));
        assert_eq!(stats.row_groups_total, native.row_groups_total);
        assert_eq!(stats.row_groups_read, native.row_groups_read);
        assert_eq!(stats.rows_scanned, native.rows_scanned);

        // Elsewhere: both dropped on their footers, nothing charged and
        // nothing to fetch — and still a source, with a schema, that
        // says what it read.
        let elsewhere = relate_geo_io::Window::parse_bbox("10,10,11,11").unwrap();
        let mut budget = Budget::bounded("places", 1);
        let pruned =
            Directory::from_files(&files, Some(elsewhere), |_| None, &mut budget, "places")
                .unwrap();
        assert_eq!(pruned.kept_and_pruned(), (0, 2));
        assert_eq!(budget.planned(), 0);
        assert!(pruned.schema().has_column("names") == Some(true));
        let mut parts = pruned.parts(Some(elsewhere), None);
        assert!(keys(&mut parts).is_empty());
        let stats = parts.stats();
        assert_eq!((stats.files, stats.files_read), (2, Some(0)));
        assert_eq!(stats.row_groups_total, native.row_groups_total);
        assert_eq!(stats.row_groups_read, Some(0));

        // A bound the kept parts pass stops the read at the footers.
        let mut budget = Budget::bounded("places", 16);
        let e = Directory::from_files(&files, Some(here), |_| None, &mut budget, "places")
            .err()
            .unwrap();
        assert!(e.contains("too large for a browser import"), "{e}");
    }

    /// The wasm read's whole contract, on a real file and no network: the
    /// footer fetched once, `data_ranges` planned from it, those ranges
    /// fetched — and the decode then runs, missing nothing, having read
    /// only what was prefetched.
    #[test]
    fn a_fetch_reader_backs_a_remote_read_from_its_prefetched_ranges() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../fixtures/overture/places/part-00000.parquet");
        let bytes = std::fs::read(&path).unwrap();
        let url = "https://bucket.example/part-00000.parquet";
        let reader = FetchReader::from_bytes(url, &bytes, 4096);

        // The whole fixture fits the box; the clip is what makes the
        // covering column part of the plan.
        let clip = relate_geo_io::Window::parse_bbox("-123,45,-122,46").unwrap();
        let mut source = relate_geo_io::geoparquet::GeoparquetSource::from_opener(
            "part-00000",
            {
                let reader = reader.clone();
                move || Ok(reader.clone())
            },
            &relate_geo_io::ReadOptions {
                clip: Some(clip),
                ..Default::default()
            },
        );
        let schema = source.schema().unwrap();
        assert!(schema.crs == Some(relate_geo::crs::Crs::Wgs84));
        let ranges = source.data_ranges().unwrap();
        assert!(!ranges.is_empty(), "the fixture's rows are in the box");
        reader.prefetch_from(&bytes, &ranges);
        let hits: Vec<_> = source
            .features()
            .unwrap()
            .collect::<Result<Vec<_>, _>>()
            .unwrap();
        assert!(!hits.is_empty());
        let stats = source.stats();
        assert_eq!(
            stats.requests, 0,
            "the reader's own stats do not know the fetch traffic (Parts carries it)"
        );

        // Without the fetch phase the same decode misses, and says so
        // (nothing was downloaded instead).
        let bare = FetchReader::from_bytes(url, &bytes, 4096);
        let mut bare_source = relate_geo_io::geoparquet::GeoparquetSource::from_opener(
            "part-00000",
            {
                let bare = bare.clone();
                move || Ok(bare.clone())
            },
            &relate_geo_io::ReadOptions {
                clip: Some(clip),
                ..Default::default()
            },
        );
        bare_source.schema().unwrap();
        // The read itself (the builder's first touch of a chunk, or the
        // first batch) is the miss.
        let miss = match bare_source.features() {
            Err(e) => e,
            Ok(mut it) => it.next().unwrap().unwrap_err(),
        };
        assert!(miss.to_string().contains("not fetched"), "{miss}");
    }
}
