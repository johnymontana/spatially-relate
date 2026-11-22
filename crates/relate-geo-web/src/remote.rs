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
    requests: AtomicU64,
    bytes: AtomicU64,
    footer_requests: AtomicU64,
    footer_bytes: AtomicU64,
}

impl Traffic {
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

async fn fetch_once(url: &str, range: Option<&str>) -> Result<Reply, String> {
    let fetch = fetch_fn()?;
    let init = js_sys::Object::new();
    Reflect::set(
        &init,
        &JsValue::from_str("method"),
        &JsValue::from_str("GET"),
    )
    .map_err(|e| js_text(&e))?;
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
    let mut last = String::new();
    for attempt in 0..ATTEMPTS {
        if attempt > 0 {
            sleep(200 * u32::pow(attempt, 2)).await;
        }
        traffic.request(footer);
        match fetch_once(url, range.as_deref()).await {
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
        206 if reply.body.len() == want => Ok(Bytes::from(reply.body)),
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
                if last + 1 != total || reply.body.len() as u64 != last + 1 - first {
                    return Err(format!(
                        "{}: asked for the last {tail} bytes and received bytes {first}-{last} \
                         of {total} ({} bytes)",
                        shown(url),
                        reply.body.len()
                    ));
                }
                (first, total, reply.body)
            }
            200 => (0, reply.body.len() as u64, reply.body),
            416 => (0, 0, Vec::new()),
            s => return Err(status_error(url, s)),
        };
        let mut data = Bytes::from(body);
        let mut start = start;
        let mut footer_len = 0;
        // A Parquet file ends `<footer length: u32 LE>PAR1`.
        if data.len() >= 8 && data.ends_with(b"PAR1") {
            let at = data.len() - 8;
            let metadata = u64::from(u32::from_le_bytes([
                data[at],
                data[at + 1],
                data[at + 2],
                data[at + 3],
            ]));
            footer_len = metadata + 8;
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

/// One part file: its reader (the footer's bytes, then the prefetched
/// ranges) and its source.
struct Part {
    footer: u64,
    reader: FetchReader,
    source: relate_geo_io::geoparquet::GeoparquetSource<FetchReader>,
}

/// Several remote GeoParquet part files read as one stream, in key order
/// (a release's `type=…` directory; one object is one part). The run's
/// reader stats carry the fetch traffic, so the summary shows the range
/// requests and their bytes.
pub(crate) struct Parts {
    parts: Vec<Part>,
    many: bool,
    traffic: Arc<Traffic>,
}

impl Parts {
    /// One remote GeoParquet object.
    pub(crate) async fn one(
        url: &str,
        opts: &ReadOptions,
        traffic: Arc<Traffic>,
    ) -> Result<Self, String> {
        let reader = FetchReader::open(url, io_remote::DEFAULT_TAIL, traffic.clone()).await?;
        let source = {
            let handle = reader.clone();
            relate_geo_io::geoparquet::GeoparquetSource::from_opener(
                io_remote::base_name(url).to_string(),
                move || Ok(handle.clone()),
                opts,
            )
        };
        let footer = reader.footer_len();
        Ok(Self {
            parts: vec![Part {
                footer,
                reader,
                source,
            }],
            many: false,
            traffic,
        })
    }

    /// A `type=…` directory of a release: every part file's footer
    /// fetched (a few at a time, the tail guessed from the smallest
    /// footer seen, as the native reader guesses it). Parts whose row
    /// groups the clip prunes all away still count in the stats — their
    /// footer was read. `opts` carries the clip and the projection; call
    /// [`Self::fetch`] after the projection is set, before streaming.
    pub(crate) async fn overture(
        urls: Vec<(String, String)>,
        opts: &ReadOptions,
        traffic: Arc<Traffic>,
    ) -> Result<Self, String> {
        let mut smallest_footer = io_remote::DEFAULT_TAIL;
        let mut parts: Vec<Part> = Vec::with_capacity(urls.len());
        // Eight footers at a time; each chunk guesses its tail from the
        // smallest footer the chunks before it saw.
        for chunk in urls.chunks(PARALLEL) {
            let mut opened = in_parallel(chunk.to_vec(), PARALLEL, |(name, url)| {
                let traffic = traffic.clone();
                async move {
                    let reader = FetchReader::open(&url, smallest_footer, traffic).await?;
                    let source = {
                        let handle = reader.clone();
                        relate_geo_io::geoparquet::GeoparquetSource::from_opener(
                            name,
                            move || Ok(handle.clone()),
                            opts,
                        )
                    };
                    let footer = reader.footer_len();
                    Ok::<Part, String>(Part {
                        footer,
                        reader,
                        source,
                    })
                }
            })
            .await?;
            if let Some(smallest) = opened.iter().map(|p| p.footer).filter(|f| *f > 0).min() {
                smallest_footer = (smallest + smallest / 8 + 4096).min(io_remote::MAX_TAIL);
            }
            parts.append(&mut opened);
        }
        let many = parts.len() > 1;
        Ok(Self {
            parts,
            many,
            traffic,
        })
    }

    /// The first part's schema; for several parts the feature count and
    /// the extent are unknown (they would take every footer).
    pub(crate) fn schema(&mut self) -> io::Result<Schema> {
        let mut schema = self
            .parts
            .first_mut()
            .expect("at least one part")
            .source
            .schema()?;
        if self.many {
            schema.feature_count = None;
            schema.extent = None;
        }
        Ok(schema)
    }

    /// Set (or clear) the clip hint on every part.
    pub(crate) fn set_clip(&mut self, clip: Option<geo::Rect<f64>>) {
        for p in &mut self.parts {
            p.source.set_clip(clip);
        }
    }

    /// Set the projection on every part.
    pub(crate) fn set_columns(&mut self, columns: Option<Vec<String>>) {
        for p in &mut self.parts {
            p.source.set_columns(columns.clone());
        }
    }

    /// Plan and fetch what the decode will ask for: every part's
    /// [`data_ranges`](relate_geo_io::geoparquet::GeoparquetSource::data_ranges),
    /// merged into few requests, a few parts at a time.
    pub(crate) async fn fetch(&mut self) -> Result<(), String> {
        let planned: Vec<(FetchReader, Vec<Range<u64>>)> = self
            .parts
            .iter_mut()
            .map(|p| {
                Ok((
                    p.reader.clone(),
                    p.source.data_ranges().map_err(|e| e.to_string())?,
                ))
            })
            .collect::<Result<Vec<_>, String>>()?;
        in_parallel(planned, PARALLEL, |(reader, ranges)| async move {
            reader.prefetch(&ranges).await
        })
        .await
        .map(|_: Vec<()>| ())
    }
}

impl FeatureSource for Parts {
    fn schema(&mut self) -> io::Result<Schema> {
        Parts::schema(self)
    }

    fn set_clip(&mut self, clip: Option<geo::Rect<f64>>) {
        for p in &mut self.parts {
            p.source.set_clip(clip);
        }
    }

    fn set_columns(&mut self, columns: Option<Vec<String>>) {
        Parts::set_columns(self, columns)
    }

    fn features(&mut self) -> io::Result<FeatureIter<'_>> {
        let iters = self
            .parts
            .iter_mut()
            .map(|p| p.source.features())
            .collect::<io::Result<Vec<_>>>()?;
        Ok(Box::new(StopAfterFatal {
            inner: iters.into_iter().flatten(),
            stopped: false,
        }))
    }

    fn stats(&self) -> ReadStats {
        let mut total = ReadStats::default();
        for p in &self.parts {
            total.merge(&p.source.stats());
        }
        total.files_read = Some(
            self.parts
                .iter()
                .filter(|p| p.source.stats().row_groups_read.unwrap_or(0) > 0)
                .count() as u64,
        );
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
mod tests {
    use super::*;

    impl FetchReader {
        /// A reader whose cache holds the footer only — the tail bytes
        /// of `bytes`, with the footer's front fetched when the tail did
        /// not reach it: what [`FetchReader::open`] does, without a
        /// network. `prefetch_from` then stands in for the fetch phase.
        fn from_bytes(url: &str, bytes: &[u8], tail: u64) -> Self {
            let len = bytes.len() as u64;
            let mut start = len.saturating_sub(tail);
            let mut data = Bytes::copy_from_slice(&bytes[start as usize..]);
            let mut footer_len = 0;
            if data.len() >= 8 && data.ends_with(b"PAR1") {
                let at = data.len() - 8;
                footer_len = u64::from(u32::from_le_bytes([
                    data[at],
                    data[at + 1],
                    data[at + 2],
                    data[at + 3],
                ])) + 8;
                if footer_len <= len && footer_len > data.len() as u64 {
                    start = len - footer_len;
                    data = Bytes::copy_from_slice(&bytes[start as usize..]);
                }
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

        /// Fill the cache with `ranges` copied from `bytes`, one segment
        /// per range, exactly as a successful `prefetch` leaves it.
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
