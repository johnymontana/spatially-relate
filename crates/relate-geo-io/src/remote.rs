//! Remote GeoParquet: synchronous HTTP range requests (cargo feature
//! `remote`).
//!
//! A remote path given to [`crate::open`] lands in [`open`] here:
//!
//! * `https://…` (or `http://…`) names **one object**.
//! * `s3://bucket/key.parquet` names one object of a **public** bucket;
//!   `s3://bucket/prefix/` (a trailing `/`, or a key that does not end in
//!   `.parquet`) names every `.parquet` object under the prefix, listed
//!   with `ListObjectsV2` and read in sorted key order as one stream, the
//!   way a local directory is. Requests are anonymous and unsigned: no
//!   credentials are read, so private buckets are out of scope. The
//!   bucket's region comes from S3's `x-amz-bucket-region` header (one
//!   `HEAD` per bucket and process); `AWS_REGION` / `AWS_DEFAULT_REGION`
//!   is the fallback when S3 does not say. The Overture bucket's region is
//!   built in.
//! * Anything else (`az://`, `gs://`, …) is refused.
//!
//! # What goes over the wire
//!
//! Only GeoParquet is read remotely. For each object: the footer (one
//! suffix-range request for the tail of the object, a second only when the
//! footer is larger than the tail), then — with a clip — the covering-bbox
//! column chunks of the row groups whose statistics touch the clip, then
//! the projected column chunks of the row groups that actually hold a row
//! in the clip. Column chunks are fetched ahead of decoding: their byte
//! ranges come from the footer, neighbouring ranges are merged into one
//! request ([`plan_requests`]), and a few requests run at a time. Nothing
//! else is requested; the object is never downloaded whole.
//!
//! For a clipped Overture release prefix the bounded STAC index can
//! eliminate disjoint objects before fetching footers. Other prefixes
//! require every footer. Fetch eight at a time, then stream in order.
//!
//! # The full-read guard
//!
//! [`FeatureSource::features`] on a remote source **refuses to run without
//! a clip** unless [`ReadOptions::allow_full_remote`] is set: an Overture
//! theme is tens to hundreds of gigabytes, and reading one by accident is
//! the failure to prevent. The rule is deliberately simple — it applies to
//! a small single object too — and it also covers a file that has no
//! covering bbox column, where a clip could not limit the download.
//!
//! [`ReadStats`](crate::ReadStats) carries the cost: `requests`,
//! `bytes_fetched` (response bodies including retries), `reused_bytes`
//! (verified ranges restored from `RELATE_GEO_RANGE_CACHE`),
//! `footer_requests` / `footer_bytes`, `files` against `files_read`, and
//! `row_groups_total` / `row_groups_read` / `row_groups_matched`.
//!
//! # The browser
//!
//! The pieces that need no HTTP client of their own — the URL forms, the
//! `ListObjectsV2` reply parsing, the range merge plan, the Overture
//! bucket's name and region — compile for every target that has GeoParquet
//! (they are the `pub` items below without an HTTP signature). The wasm
//! bridge (`crates/relate-geo-web`) drives them over the browser `fetch`
//! API; only the `remote` feature pulls in `ureq`. The `ranges` feature is
//! the same reader without a transport: a [`supply::Supply`] answers its
//! requests from bytes that the caller fetched.

use std::io;
use std::ops::Range;

#[cfg(feature = "ranges")]
use bytes::{Bytes, BytesMut};
#[cfg(feature = "ranges")]
use parquet::errors::{ParquetError, Result as ParquetResult};
#[cfg(feature = "ranges")]
use parquet::file::reader::{ChunkReader, Length};
#[cfg(feature = "ranges")]
use std::collections::{HashMap, VecDeque};
#[cfg(feature = "ranges")]
use std::io::Read;
#[cfg(feature = "ranges")]
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
#[cfg(feature = "remote")]
use std::sync::Condvar;
#[cfg(feature = "ranges")]
use std::sync::{Arc, Mutex, OnceLock};
#[cfg(feature = "remote")]
use std::time::Duration;

#[cfg(feature = "ranges")]
use crate::{FeatureSource, Format, ReadOptions};

#[cfg(feature = "ranges")]
mod disk;
#[cfg(feature = "ranges")]
pub mod object;
#[cfg(feature = "ranges")]
mod source;
pub mod stac;
#[cfg(feature = "ranges")]
pub mod supply;
#[cfg(all(test, feature = "remote"))]
pub(crate) mod test_server;

/// The public Overture Maps bucket (anonymous access, `us-west-2`).
pub const OVERTURE_BUCKET: &str = "overturemaps-us-west-2";
/// The Overture bucket's region.
pub const OVERTURE_REGION: &str = "us-west-2";

/// What every request says it is: the crate and its version, nothing
/// about the user or the machine.
pub const USER_AGENT: &str = concat!("spatially-relate/", env!("CARGO_PKG_VERSION"));

/// Attempts per request (connection errors, 5xx and 429 are retried).
#[cfg(feature = "remote")]
const ATTEMPTS: u32 = 3;
/// Requests in flight at once, across every reader of the process.
#[cfg(feature = "remote")]
const MAX_IN_FLIGHT: usize = 16;
/// Worker threads for a batch of footers or of column-chunk ranges.
#[cfg(feature = "ranges")]
pub(crate) const WORKERS: usize = 8;

/// The tail of an object fetched first, before its footer length is known.
pub const DEFAULT_TAIL: u64 = 256 * 1024;
/// ADR 0032 caps the combined compressed columns of a multi-pass import.
pub const MULTIPASS_PROJECTED_BYTES: u64 = 192 * 1024 * 1024;
/// The largest tail fetched on a guess.
pub const MAX_TAIL: u64 = 16 * 1024 * 1024;
/// Two wanted ranges closer than this are fetched as one request: a
/// round trip costs more than this many bytes do.
pub const COALESCE_GAP: u64 = 512 * 1024;
/// A merged range is split into parts of at most this size, fetched side
/// by side.
pub const MAX_PART: u64 = 8 * 1024 * 1024;
/// The first window of an on-demand sequential read; it doubles while
/// the reads stay sequential.
#[cfg(feature = "ranges")]
const FIRST_WINDOW: u64 = 1024 * 1024;
#[cfg(feature = "ranges")]
const MAX_WINDOW: u64 = 16 * 1024 * 1024;
/// On-demand windows kept in memory.
#[cfg(feature = "ranges")]
const DEMAND_CACHE: u64 = 64 * 1024 * 1024;

// ---------------------------------------------------------------------------
// Traffic accounting
// ---------------------------------------------------------------------------

/// How far a request may go beyond the host of its address.
#[cfg(feature = "ranges")]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Reach {
    /// Wherever the server redirects it.
    #[default]
    Any,
    /// Nowhere: a redirect is an unexpected reply.
    Host,
    /// Nowhere, and through no proxy either. For an address on this
    /// machine, which a proxy would take for its own.
    Machine,
}

/// Requests made and bytes received, shared by everything one source does.
#[cfg(feature = "ranges")]
// A transport reads these, and a supply does not.
#[cfg_attr(not(feature = "remote"), allow(dead_code))]
#[derive(Debug, Default)]
pub(crate) struct Traffic {
    pub(crate) indexes: Mutex<Vec<serde_json::Value>>,
    pub(crate) index_bytes: AtomicU64,
    pub(crate) requests: AtomicU64,
    pub(crate) bytes: AtomicU64,
    pub(crate) reused: AtomicU64,
    pub(crate) max_transfer_bytes: Option<u64>,
    // Only used for a capped transfer. Concurrent requests may be in
    // flight, but never spend the same remaining body bytes twice.
    pub(crate) body_lock: Mutex<()>,
    pub(crate) footer_requests: AtomicU64,
    pub(crate) footer_bytes: AtomicU64,
    pub(crate) reach: Reach,
    /// Answers the requests in place of the network.
    pub(crate) supply: Option<Arc<supply::Supply>>,
}

/// What a request is for.
#[cfg(feature = "ranges")]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Class {
    Index,
    Listing,
    Footer,
    Data,
}

#[cfg(feature = "ranges")]
impl Traffic {
    fn remaining(&self) -> u64 {
        self.max_transfer_bytes
            .unwrap_or(u64::MAX)
            .saturating_sub(self.bytes.load(Ordering::Relaxed))
    }

    fn exceeded() -> io::Error {
        io::Error::new(
            io::ErrorKind::FileTooLarge,
            "remote read exceeds --max-transfer-bytes",
        )
    }

    fn request(&self, class: Class) {
        self.requests.fetch_add(1, Ordering::Relaxed);
        if class == Class::Footer {
            self.footer_requests.fetch_add(1, Ordering::Relaxed);
        }
    }

    fn received(&self, class: Class, bytes: usize) {
        if class == Class::Index {
            self.index_bytes.fetch_add(bytes as u64, Ordering::Relaxed);
        }
        self.bytes.fetch_add(bytes as u64, Ordering::Relaxed);
        if class == Class::Footer {
            self.footer_bytes.fetch_add(bytes as u64, Ordering::Relaxed);
        }
    }
}

// ---------------------------------------------------------------------------
// The HTTP layer (the `remote` feature; the browser bridge drives the
// helpers below it over `fetch` instead)
// ---------------------------------------------------------------------------

#[cfg(feature = "remote")]
fn agent() -> &'static ureq::Agent {
    static AGENT: OnceLock<ureq::Agent> = OnceLock::new();
    AGENT.get_or_init(|| {
        ureq::Agent::config_builder()
            .user_agent(USER_AGENT)
            // Statuses are handled here: a 404 is a message, a 503 a retry.
            .http_status_as_error(false)
            .timeout_resolve(Some(Duration::from_secs(15)))
            .timeout_connect(Some(Duration::from_secs(15)))
            .timeout_send_request(Some(Duration::from_secs(30)))
            .timeout_recv_response(Some(Duration::from_secs(30)))
            // A body may be large; a stalled one is what must not hang.
            .timeout_per_read(Some(Duration::from_secs(30)))
            .max_idle_connections(MAX_IN_FLIGHT * 2)
            .max_idle_connections_per_host(MAX_IN_FLIGHT)
            .build()
            .into()
    })
}

/// A counting gate: at most [`MAX_IN_FLIGHT`] requests at once.
#[cfg(feature = "remote")]
struct Gate {
    free: Mutex<usize>,
    freed: Condvar,
}

#[cfg(feature = "remote")]
struct Permit(&'static Gate);

#[cfg(feature = "remote")]
impl Drop for Permit {
    fn drop(&mut self) {
        *self.0.free.lock().unwrap_or_else(|e| e.into_inner()) += 1;
        self.0.freed.notify_one();
    }
}

#[cfg(feature = "remote")]
fn permit() -> Permit {
    static GATE: OnceLock<Gate> = OnceLock::new();
    let gate = GATE.get_or_init(|| Gate {
        free: Mutex::new(MAX_IN_FLIGHT),
        freed: Condvar::new(),
    });
    let mut free = gate.free.lock().unwrap_or_else(|e| e.into_inner());
    while *free == 0 {
        free = gate.freed.wait(free).unwrap_or_else(|e| e.into_inner());
    }
    *free -= 1;
    Permit(gate)
}

#[cfg(feature = "ranges")]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Verb {
    Get,
    Head,
}

/// One HTTP exchange, as far as this module cares.
#[cfg(feature = "ranges")]
// A transport reads these, and a supply does not.
#[cfg_attr(not(feature = "remote"), allow(dead_code))]
#[derive(Debug)]
struct Reply {
    status: u16,
    content_range: Option<String>,
    etag: Option<String>,
    cacheable: bool,
    retry_after: Option<String>,
    content_length: Option<u64>,
    bucket_region: Option<String>,
    body: Bytes,
    /// The body was longer than the caller's cap and was not read out.
    truncated: bool,
}

/// A URL as shown in messages: without its query string (a presigned
/// URL's query is a credential).
fn shown(url: &str) -> &str {
    url.split('?').next().unwrap_or(url)
}

#[cfg(feature = "ranges")]
// A transport reads these, and a supply does not.
#[cfg_attr(not(feature = "remote"), allow(dead_code))]
struct Ask<'a> {
    verb: Verb,
    if_range: Option<&'a str>,
    url: &'a str,
    range: Option<String>,
    /// The most body bytes worth reading from a 2xx reply.
    max_body: u64,
    /// Follow redirects (off for the S3 region probe).
    follow: bool,
}

#[cfg(feature = "remote")]
enum Failure {
    /// Worth another attempt.
    Transient(String),
    Permanent(String),
    Stop(io::Error),
}

#[cfg(feature = "remote")]
fn exchange(ask: &Ask<'_>, traffic: &Traffic, class: Class) -> Result<Reply, Failure> {
    use ureq::ResponseExt;
    let mut req = match ask.verb {
        Verb::Get => agent().get(ask.url),
        Verb::Head => agent().head(ask.url),
    }
    // Ranges are byte offsets into the object as stored.
    .header("Accept-Encoding", "identity");
    if let Some(range) = &ask.range {
        req = req.header("Range", range);
    }
    if let Some(etag) = ask.if_range {
        req = req.header("If-Range", etag);
    }
    if traffic.reach == Reach::Machine {
        req = req.config().proxy(None).build();
    }
    if !ask.follow || traffic.reach != Reach::Any {
        req = req
            .config()
            .max_redirects(0)
            .max_redirects_will_error(false)
            .build();
    }
    let mut resp = req.call().map_err(|e| match e {
        ureq::Error::BadUri(_) | ureq::Error::Http(_) | ureq::Error::TooManyRedirects => {
            Failure::Permanent(e.to_string())
        }
        other => Failure::Transient(other.to_string()),
    })?;
    let status = resp.status().as_u16();
    let header = |name: &str| {
        resp.headers()
            .get(name)
            .and_then(|v| v.to_str().ok())
            .map(str::to_string)
    };
    let content_range = header("content-range")
        .filter(|_| resp.headers().get_all("content-range").iter().count() == 1);
    let retry_after = header("retry-after");
    let etag = header("etag").filter(|s| {
        s.len() >= 2
            && s.starts_with('"')
            && s.ends_with('"')
            && s[1..s.len() - 1]
                .bytes()
                .all(|b| b.is_ascii_graphic() && b != b'"')
            && resp.headers().get_all("etag").iter().count() == 1
    });
    let cacheable = etag.is_some()
        && status == 206
        && !ask.url.contains(['?', '#', '@'])
        && resp.get_uri() == ask.url
        && !resp.headers().contains_key("set-cookie")
        // Only allow Vary fields fixed across all these anonymous GETs.
        && resp.headers().get_all("vary").iter().all(|v| {
            v.to_str().is_ok_and(|v| v.split(',').all(|field| matches!(
                field.trim().to_ascii_lowercase().as_str(),
                "accept-encoding"|"origin"|"access-control-request-headers"|"access-control-request-method"
            )))
        })
        && resp.headers().get_all("cache-control").iter().all(|v| {
            v.to_str().is_ok_and(|v| {
                let v = v.to_ascii_lowercase();
                !["no-store", "private", "no-cache"]
                    .iter()
                    .any(|s| v.contains(s))
            })
        });
    if ask.range.is_some()
        && status == 206
        && header("content-encoding").is_some_and(|v| !v.eq_ignore_ascii_case("identity"))
    {
        return Err(Failure::Permanent(
            "expected identity encoding for byte ranges".into(),
        ));
    }
    let content_length = header("content-length").and_then(|v| v.trim().parse::<u64>().ok());
    let bucket_region = header("x-amz-bucket-region");
    let mut body = Vec::new();
    let mut truncated = false;
    if ask.verb == Verb::Get {
        let ok = (200..300).contains(&status);
        // An error body is a short XML or text message.
        let cap = if ok { ask.max_body } else { 8 * 1024 };
        if ok && content_length.is_some_and(|n| n > cap) {
            // The server is about to send more than was asked for (it
            // ignored the Range header): do not download it.
            truncated = true;
        } else {
            let _guard = traffic
                .max_transfer_bytes
                .map(|_| traffic.body_lock.lock().unwrap_or_else(|e| e.into_inner()));
            let remaining = traffic.remaining();
            cancelled().map_err(Failure::Stop)?;
            if content_length.is_some_and(|n| n.min(cap) > remaining) {
                return Err(Failure::Stop(Traffic::exceeded()));
            }
            if let Some(n) = content_length {
                body.reserve_exact(n.min(cap) as usize);
            }
            let read = resp
                .body_mut()
                .as_reader()
                .take(cap.saturating_add(1).min(remaining))
                .read_to_end(&mut body);
            // Include partial transfers before a disconnect, even if
            // the request will be retried.
            traffic.received(class, body.len());
            read.map_err(|e| Failure::Transient(format!("the response body broke off: {e}")))?;
            if content_length.is_none() && body.len() as u64 == remaining {
                return Err(Failure::Stop(Traffic::exceeded()));
            }
            if body.len() as u64 > cap {
                body.truncate(cap as usize);
                truncated = true;
            }
        }
    }
    Ok(Reply {
        status,
        content_range,
        etag,
        cacheable,
        retry_after,
        content_length,
        bucket_region,
        body: body.into(),
        truncated,
    })
}

#[cfg(feature = "ranges")]
fn cancelled() -> io::Result<()> {
    if std::env::var_os("RELATE_GEO_CANCEL_FILE")
        .is_some_and(|path| std::path::Path::new(&path).exists())
    {
        return Err(io::Error::new(
            io::ErrorKind::Interrupted,
            "remote read cancelled",
        ));
    }
    Ok(())
}

/// One request, answered by the traffic's [`supply::Supply`] when it has
/// one and by the network otherwise.
#[cfg(feature = "ranges")]
fn fetch(ask: &Ask<'_>, traffic: &Traffic, class: Class) -> io::Result<Reply> {
    match &traffic.supply {
        Some(supply) => supply.fetch(ask, traffic, class),
        None => send(ask, traffic, class),
    }
}

/// Without the `remote` feature there is no transport of its own.
#[cfg(all(feature = "ranges", not(feature = "remote")))]
fn send(ask: &Ask<'_>, _: &Traffic, _: Class) -> io::Result<Reply> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        format!("{}: this build cannot open connections", shown(ask.url)),
    ))
}

/// One request with retries: up to [`ATTEMPTS`] attempts, backing off, on
/// connection errors and on 5xx / 429 replies. Every attempt is counted.
#[cfg(feature = "remote")]
fn send(ask: &Ask<'_>, traffic: &Traffic, class: Class) -> io::Result<Reply> {
    let mut last = String::new();
    let mut retry_after = Duration::ZERO;
    for attempt in 0..ATTEMPTS {
        if attempt > 0 {
            let mut delay =
                Duration::from_millis(200 * u64::from(attempt * attempt)).max(retry_after);
            retry_after = Duration::ZERO;
            while !delay.is_zero() {
                cancelled()?;
                let step = delay.min(Duration::from_millis(250));
                std::thread::sleep(step);
                delay -= step;
            }
        }
        let _permit = permit();
        cancelled()?;
        // On an exact range the body size is known before sending the
        // request. For a suffix or index it is only known at response time.
        let minimum = if ask
            .range
            .as_ref()
            .is_some_and(|s| !s.starts_with("bytes=-"))
        {
            ask.max_body
        } else {
            u64::from(ask.verb == Verb::Get)
        };
        if minimum > traffic.remaining() {
            return Err(Traffic::exceeded());
        }
        traffic.request(class);
        match exchange(ask, traffic, class) {
            Ok(reply) => {
                if matches!(reply.status, 429 | 500 | 502 | 503 | 504) {
                    last = format!("HTTP {}", reply.status);
                    if let Some(value) = reply.retry_after {
                        // Never retry sooner than requested. Defer to a
                        // later invocation for long or date-based delays.
                        let Some(seconds) = value.trim().parse::<u64>().ok().filter(|n| *n <= 30)
                        else {
                            return Err(io::Error::other(format!(
                                "{last}, Retry-After requires a later retry"
                            )));
                        };
                        retry_after = Duration::from_secs(seconds);
                    }
                    continue;
                }
                return Ok(reply);
            }
            Err(Failure::Transient(e)) => last = e,
            Err(Failure::Stop(e)) => return Err(e),
            Err(Failure::Permanent(e)) => {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    format!("{}: {e}", shown(ask.url)),
                ))
            }
        }
    }
    Err(io::Error::other(format!(
        "{}: {last} (gave up after {ATTEMPTS} attempts)",
        shown(ask.url)
    )))
}

/// A reply that is not what was asked for, as an error naming the URL.
#[cfg(feature = "ranges")]
fn status_error(url: &str, reply: &Reply) -> io::Error {
    let url = shown(url);
    let said = String::from_utf8_lossy(&reply.body);
    let detail = match (xml_text(&said, "Code"), xml_text(&said, "Message")) {
        (Some(code), Some(message)) => format!(" ({code}: {message})"),
        _ => String::new(),
    };
    match reply.status {
        404 => io::Error::new(
            io::ErrorKind::NotFound,
            format!("{url}: no such object (HTTP 404){detail}"),
        ),
        401 | 403 => io::Error::new(
            io::ErrorKind::PermissionDenied,
            format!(
                "{url}: access denied (HTTP {}){detail}; only public objects can be read — \
                 requests are anonymous, no credentials are used",
                reply.status
            ),
        ),
        301 | 307 | 400 if reply.bucket_region.is_some() => io::Error::other(format!(
            "{url}: the bucket is in region {} (HTTP {})",
            reply.bucket_region.as_deref().unwrap_or("?"),
            reply.status
        )),
        // The target may hold a credential, so it is not repeated.
        s @ (301 | 302 | 303 | 307 | 308) => io::Error::other(format!(
            "{url}: the server redirects this request (HTTP {s}), which is not followed"
        )),
        s => io::Error::other(format!("{url}: unexpected HTTP {s}{detail}")),
    }
}

/// Run `work` over `items` on up to `threads` threads; the results come
/// back in input order, or the first error does.
#[cfg(feature = "ranges")]
pub(crate) fn parallel<T: Send, R: Send>(
    items: Vec<T>,
    threads: usize,
    work: impl Fn(usize, T) -> io::Result<R> + Sync,
) -> io::Result<Vec<R>> {
    let n = items.len();
    // One item that waits for its bytes does not stop the others from
    // saying what they need.
    let waits = |e: &io::Error| e.kind() == io::ErrorKind::WouldBlock;
    if n <= 1 || threads <= 1 || cfg!(target_family = "wasm") {
        let mut done = Vec::with_capacity(n);
        let mut waiting = None;
        for (i, item) in items.into_iter().enumerate() {
            match work(i, item) {
                Ok(r) => done.push(r),
                Err(e) if waits(&e) => waiting = waiting.or(Some(e)),
                Err(e) => return Err(e),
            }
        }
        return waiting.map_or(Ok(done), Err);
    }
    let queue = Mutex::new(items.into_iter().enumerate());
    let results: Mutex<Vec<Option<R>>> = Mutex::new((0..n).map(|_| None).collect());
    let failure: Mutex<Option<(usize, io::Error)>> = Mutex::new(None);
    let stop = AtomicBool::new(false);
    std::thread::scope(|scope| {
        for _ in 0..threads.min(n) {
            scope.spawn(|| loop {
                if stop.load(Ordering::Relaxed) {
                    return;
                }
                let next = queue.lock().unwrap_or_else(|e| e.into_inner()).next();
                let Some((i, item)) = next else {
                    return;
                };
                match work(i, item) {
                    Ok(r) => results.lock().unwrap_or_else(|e| e.into_inner())[i] = Some(r),
                    Err(e) => {
                        let waits = waits(&e);
                        if !waits {
                            stop.store(true, Ordering::Relaxed);
                        }
                        let mut slot = failure.lock().unwrap_or_else(|e| e.into_inner());
                        // The earliest item's error, so a run is repeatable.
                        if slot.as_ref().is_none_or(|(at, _)| i < *at) {
                            *slot = Some((i, e));
                        }
                        drop(slot);
                        if waits {
                            continue;
                        }
                        return;
                    }
                }
            });
        }
    });
    if let Some((_, e)) = failure.into_inner().unwrap_or_else(|e| e.into_inner()) {
        return Err(e);
    }
    results
        .into_inner()
        .unwrap_or_else(|e| e.into_inner())
        .into_iter()
        .map(|r| r.ok_or_else(|| io::Error::other("a remote worker stopped early")))
        .collect()
}

// ---------------------------------------------------------------------------
// URL forms
// ---------------------------------------------------------------------------

/// Where a remote path points.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Location {
    /// One object, by its `http(s)://` URL.
    Http(String),
    /// A bucket and a key (or key prefix; possibly empty).
    S3 { bucket: String, key: String },
}

fn invalid(text: String) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, text)
}

/// Validate a remote object or prefix before the caller chooses its HTTP transport.
pub fn parse_url(url: &str) -> io::Result<Location> {
    let Some((scheme, rest)) = url.split_once("://") else {
        return Err(invalid(format!("{url}: not a remote URL")));
    };
    match scheme.to_ascii_lowercase().as_str() {
        "https" | "http" => {
            if rest.is_empty() || rest.starts_with('/') {
                return Err(invalid(format!("{url}: the URL names no host")));
            }
            Ok(Location::Http(url.to_string()))
        }
        "s3" | "s3a" => {
            let (bucket, key) = rest.split_once('/').unwrap_or((rest, ""));
            let ok = (3..=63).contains(&bucket.len())
                && bucket.bytes().all(|b| {
                    b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'.'
                })
                && !bucket.starts_with(['.', '-'])
                && !bucket.ends_with(['.', '-']);
            if !ok {
                return Err(invalid(format!(
                    "{url}: '{bucket}' is not an S3 bucket name (expected s3://bucket/key)"
                )));
            }
            Ok(Location::S3 {
                bucket: bucket.to_string(),
                key: key.to_string(),
            })
        }
        other => Err(io::Error::new(
            io::ErrorKind::Unsupported,
            format!(
                "{url}: '{other}://' is not supported — remote reads take https:// URLs and \
                 public s3:// buckets (Azure and Google storage are out of scope; use the \
                 object's https:// URL if it has one)"
            ),
        )),
    }
}

/// Percent-encode for a URL path (`/` kept) or a query value (`/` encoded).
pub fn encode(text: &str, keep_slash: bool) -> String {
    let mut out = String::with_capacity(text.len());
    for b in text.bytes() {
        let plain = b.is_ascii_alphanumeric()
            || matches!(b, b'-' | b'_' | b'.' | b'~')
            || (keep_slash && matches!(b, b'/' | b'=' | b'+' | b',' | b'@' | b':'));
        if plain {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// The endpoint of a bucket in a region: virtual-hosted, or path-style for
/// a bucket name with dots (which no wildcard certificate covers).
pub fn s3_base(bucket: &str, region: &str) -> String {
    if bucket.contains('.') {
        format!("https://s3.{region}.amazonaws.com/{bucket}")
    } else {
        format!("https://{bucket}.s3.{region}.amazonaws.com")
    }
}

/// The public HTTPS URL of `s3://bucket/key` in `region`.
///
/// ```
/// assert_eq!(
///     relate_geo_io::remote::s3_https_url("overturemaps-us-west-2", "us-west-2",
///         "release/2026-11-18.0/theme=places/type=place/part-0.parquet"),
///     "https://overturemaps-us-west-2.s3.us-west-2.amazonaws.com/release/2026-11-18.0/theme=places/type=place/part-0.parquet"
/// );
/// ```
pub fn s3_https_url(bucket: &str, region: &str, key: &str) -> String {
    format!("{}/{}", s3_base(bucket, region), encode(key, true))
}

#[cfg(feature = "ranges")]
fn valid_region(region: &str) -> bool {
    !region.is_empty()
        && region.len() <= 32
        && region
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

/// The region named by the environment, if any.
#[cfg(feature = "ranges")]
fn env_region() -> Option<String> {
    ["AWS_REGION", "AWS_DEFAULT_REGION"]
        .into_iter()
        .filter_map(|name| std::env::var(name).ok())
        .map(|v| v.trim().to_string())
        .find(|v| valid_region(v))
}

/// Ask S3 where a bucket lives: one `HEAD` of the global endpoint,
/// whose reply — a 200, a 301 or a 403 alike — carries the region in
/// `x-amz-bucket-region`. `None` when it does not say (or cannot be
/// reached); a bucket that does not exist is an error.
#[cfg(feature = "ranges")]
fn probe_region(bucket: &str, traffic: &Traffic) -> io::Result<Option<String>> {
    let probe = if bucket.contains('.') {
        format!("https://s3.amazonaws.com/{bucket}")
    } else {
        format!("https://{bucket}.s3.amazonaws.com/")
    };
    let said = fetch(
        &Ask {
            verb: Verb::Head,
            if_range: None,
            url: &probe,
            range: None,
            max_body: 0,
            // The 301 is the answer, not something to follow.
            follow: false,
        },
        traffic,
        Class::Listing,
    );
    match said {
        Ok(reply) if reply.status == 404 => Err(io::Error::new(
            io::ErrorKind::NotFound,
            format!("s3://{bucket}: no such bucket"),
        )),
        Ok(reply) => Ok(reply.bucket_region.filter(|r| valid_region(r))),
        Err(_) => Ok(None),
    }
}

/// The region of a bucket: built in for the Overture bucket; otherwise
/// what S3 says in `x-amz-bucket-region` (it sends the header with any
/// reply from the global endpoint, the 301 and the 403 included), else
/// `AWS_REGION` / `AWS_DEFAULT_REGION`, else `us-east-1`.
#[cfg(feature = "ranges")]
fn region_of(bucket: &str, traffic: &Traffic) -> io::Result<String> {
    if bucket == OVERTURE_BUCKET {
        return Ok(OVERTURE_REGION.to_string());
    }
    static REGIONS: OnceLock<Mutex<HashMap<String, String>>> = OnceLock::new();
    let regions = REGIONS.get_or_init(Default::default);
    if let Some(r) = regions
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(bucket)
    {
        return Ok(r.clone());
    }
    let region = probe_region(bucket, traffic)?
        .or_else(env_region)
        .unwrap_or_else(|| "us-east-1".to_string());
    regions
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert(bucket.to_string(), region.clone());
    Ok(region)
}

/// Whether a key (or URL path) names a single GeoParquet object.
pub fn is_parquet_name(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    name.ends_with(".parquet") || name.ends_with(".geoparquet")
}

/// The file name of a key or URL path (query string dropped).
pub fn base_name(path: &str) -> &str {
    let path = shown(path).trim_end_matches('/');
    path.rsplit('/').next().unwrap_or(path)
}

// ---------------------------------------------------------------------------
// Listing
// ---------------------------------------------------------------------------

/// One remote object: its URL (`s3://…` from a listing) and size in bytes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteObject {
    pub url: String,
    pub size: u64,
}

/// One page of a `ListObjectsV2` reply.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct ListPage {
    /// `(key, size)` of each `<Contents>`.
    pub objects: Vec<(String, u64)>,
    /// Each `<CommonPrefixes><Prefix>`.
    pub prefixes: Vec<String>,
    /// The continuation token, when the listing is truncated.
    pub next: Option<String>,
}

/// The text of the first `<name>…</name>` in `xml`, entities resolved.
fn xml_text(xml: &str, name: &str) -> Option<String> {
    let (open, close) = (format!("<{name}>"), format!("</{name}>"));
    let start = xml.find(&open)? + open.len();
    let end = start + xml[start..].find(&close)?;
    Some(xml_unescape(&xml[start..end]))
}

/// The inner text of every `<name>…</name>` block, in order.
fn xml_blocks<'a>(xml: &'a str, name: &str) -> Vec<&'a str> {
    let (open, close) = (format!("<{name}>"), format!("</{name}>"));
    let mut out = Vec::new();
    let mut rest = xml;
    while let Some(i) = rest.find(&open) {
        let body = &rest[i + open.len()..];
        let Some(j) = body.find(&close) else {
            break;
        };
        out.push(&body[..j]);
        rest = &body[j + close.len()..];
    }
    out
}

fn xml_unescape(text: &str) -> String {
    if !text.contains('&') {
        return text.to_string();
    }
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(i) = rest.find('&') {
        out.push_str(&rest[..i]);
        let tail = &rest[i..];
        let Some(end) = tail.find(';').filter(|e| *e <= 10) else {
            out.push('&');
            rest = &tail[1..];
            continue;
        };
        let entity = &tail[1..end];
        let ch = match entity {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            _ => entity
                .strip_prefix("#x")
                .or_else(|| entity.strip_prefix("#X"))
                .map(|h| u32::from_str_radix(h, 16))
                .or_else(|| entity.strip_prefix('#').map(|d| d.parse::<u32>()))
                .and_then(|n| n.ok())
                .and_then(char::from_u32),
        };
        match ch {
            Some(c) => {
                out.push(c);
                rest = &tail[end + 1..];
            }
            None => {
                out.push('&');
                rest = &tail[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

/// Parse one `ListBucketResult` document (by hand: four element names are
/// all that is needed, which is no reason for an XML dependency).
pub fn parse_list_page(xml: &str) -> io::Result<ListPage> {
    if !xml.contains("<ListBucketResult") {
        return Err(io::Error::other(format!(
            "not an S3 listing: {}",
            xml.chars().take(120).collect::<String>()
        )));
    }
    let mut page = ListPage::default();
    for block in xml_blocks(xml, "Contents") {
        let key = xml_text(block, "Key")
            .ok_or_else(|| io::Error::other("an S3 listing entry has no <Key>"))?;
        let size = xml_text(block, "Size")
            .and_then(|s| s.trim().parse::<u64>().ok())
            .ok_or_else(|| {
                io::Error::other(format!("the S3 listing entry '{key}' has no <Size>"))
            })?;
        page.objects.push((key, size));
    }
    for block in xml_blocks(xml, "CommonPrefixes") {
        if let Some(prefix) = xml_text(block, "Prefix") {
            page.prefixes.push(prefix);
        }
    }
    if xml_text(xml, "IsTruncated").is_some_and(|t| t.trim() == "true") {
        page.next = Some(xml_text(xml, "NextContinuationToken").ok_or_else(|| {
            io::Error::other("a truncated S3 listing carries no NextContinuationToken")
        })?);
    }
    Ok(page)
}

/// Every page of a `ListObjectsV2` listing of `prefix` at the endpoint
/// `base` (`https://<bucket>.s3.<region>.amazonaws.com`).
#[cfg(feature = "ranges")]
pub(crate) fn list_at(
    base: &str,
    prefix: &str,
    delimiter: Option<&str>,
    traffic: &Traffic,
) -> io::Result<ListPage> {
    let mut all = ListPage::default();
    let mut token: Option<String> = None;
    // Keep a release index fallback bounded like the browser. Other
    // public buckets retain the generic ten-million-key guard.
    let pages =
        if base == s3_base(OVERTURE_BUCKET, OVERTURE_REGION) && prefix.starts_with("release/") {
            32
        } else {
            10_000
        };
    for _ in 0..pages {
        let mut url = format!("{base}/?list-type=2&prefix={}", encode(prefix, false));
        if let Some(d) = delimiter {
            url.push_str(&format!("&delimiter={}", encode(d, false)));
        }
        if let Some(t) = &token {
            url.push_str(&format!("&continuation-token={}", encode(t, false)));
        }
        let reply = fetch(
            &Ask {
                verb: Verb::Get,
                if_range: None,
                url: &url,
                range: None,
                max_body: 64 * 1024 * 1024,
                follow: true,
            },
            traffic,
            Class::Listing,
        )?;
        if reply.status != 200 {
            return Err(status_error(base, &reply));
        }
        let page = parse_list_page(&String::from_utf8_lossy(&reply.body))?;
        all.objects.extend(page.objects);
        all.prefixes.extend(page.prefixes);
        match page.next {
            Some(t) => token = Some(t),
            None => return Ok(all),
        }
    }
    Err(io::Error::other(format!(
        "{base}: the listing of '{prefix}' exceeds {pages} pages"
    )))
}

/// The key prefix of a directory: `a/b` and `a/b/` are both `a/b/`.
#[cfg(feature = "ranges")]
fn dir_prefix(key: &str) -> String {
    if key.is_empty() || key.ends_with('/') {
        key.to_string()
    } else {
        format!("{key}/")
    }
}

/// The GeoParquet objects of a listing, sorted by key. Names that start
/// with `_` or `.` are skipped, as in a local directory.
pub fn parquet_objects(page: ListPage) -> Vec<(String, u64)> {
    let mut objects: Vec<(String, u64)> = page
        .objects
        .into_iter()
        .filter(|(key, _)| {
            let name = base_name(key);
            is_parquet_name(key) && !name.starts_with('_') && !name.starts_with('.')
        })
        .collect();
    objects.sort();
    objects.dedup();
    objects
}

#[cfg(feature = "ranges")]
fn list_counted(url: &str, traffic: &Traffic) -> io::Result<Vec<RemoteObject>> {
    let Location::S3 { bucket, key } = parse_url(url)? else {
        return Err(invalid(format!(
            "{}: an https:// URL names one object; only an s3:// prefix can be listed",
            shown(url)
        )));
    };
    let region = region_of(&bucket, traffic)?;
    let prefix = dir_prefix(&key);
    let page = list_at(&s3_base(&bucket, &region), &prefix, None, traffic)?;
    let objects = parquet_objects(page);
    if objects.is_empty() {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            format!("no .parquet object under s3://{bucket}/{prefix}"),
        ));
    }
    Ok(objects
        .into_iter()
        .map(|(key, size)| RemoteObject {
            url: format!("s3://{bucket}/{key}"),
            size,
        })
        .collect())
}

/// The `.parquet` objects under an `s3://bucket/prefix/`, sorted by key
/// (the bucket must allow anonymous listing). The URLs are `s3://` URLs
/// that [`open`] and [`open_objects`] take.
#[cfg(feature = "ranges")]
pub fn list(url: &str) -> io::Result<Vec<RemoteObject>> {
    list_counted(url, &Traffic::default())
}

// ---------------------------------------------------------------------------
// Overture releases
// ---------------------------------------------------------------------------

/// The prefix of one Overture feature type in a release:
/// `s3://overturemaps-us-west-2/release/<release>/theme=<theme>/type=<kind>/`.
pub fn overture_release_prefix(release: &str, theme: &str, kind: &str) -> String {
    format!("s3://{OVERTURE_BUCKET}/release/{release}/theme={theme}/type={kind}/")
}

/// The release ids in the Overture bucket, oldest first (they sort by
/// date: `2026-11-18.0`). The prefixes come from a `release/` listing
/// with the `/` delimiter ([`parse_list_page`]).
pub fn release_ids(prefixes: &[String]) -> Vec<String> {
    prefixes
        .iter()
        .filter_map(|p| p.strip_prefix("release/"))
        .map(|p| p.trim_end_matches('/').to_string())
        .filter(|id| {
            !id.is_empty() && !id.contains('/') && id.starts_with(|c: char| c.is_ascii_digit())
        })
        .collect()
}

/// The newest Overture release id (the lexicographically greatest).
#[cfg(feature = "ranges")]
pub fn overture_latest_release() -> io::Result<String> {
    overture_releases()?
        .pop()
        .ok_or_else(|| io::Error::other("no Overture release"))
}

/// The release ids in the Overture bucket, oldest first (they sort by
/// date: `2026-11-18.0`).
#[cfg(feature = "ranges")]
pub fn overture_releases() -> io::Result<Vec<String>> {
    releases_counted(&Traffic::default())
}

#[cfg(feature = "ranges")]
pub mod budget;

#[cfg(feature = "ranges")]
fn releases_counted(traffic: &Traffic) -> io::Result<Vec<String>> {
    let base = s3_base(OVERTURE_BUCKET, OVERTURE_REGION);
    let page = list_at(&base, "release/", Some("/"), traffic)?;
    let mut releases = release_ids(&page.prefixes);
    releases.sort();
    releases.dedup();
    if releases.is_empty() {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            format!("no release under s3://{OVERTURE_BUCKET}/release/"),
        ));
    }
    Ok(releases)
}

// ---------------------------------------------------------------------------
// RangeReader
// ---------------------------------------------------------------------------

/// The requests that fetch `ranges` of an object of `len` bytes: ranges
/// within `gap` bytes of each other are merged, and a merged range longer
/// than `part` is cut into parts. Returned as `(merged range, its parts)`,
/// sorted.
pub fn plan_requests(
    ranges: &[Range<u64>],
    len: u64,
    gap: u64,
    part: u64,
) -> Vec<(Range<u64>, Vec<Range<u64>>)> {
    let mut wanted: Vec<Range<u64>> = ranges
        .iter()
        .map(|r| r.start.min(len)..r.end.min(len))
        .filter(|r| r.start < r.end)
        .collect();
    wanted.sort_by_key(|r| (r.start, r.end));
    let mut merged: Vec<Range<u64>> = Vec::new();
    for r in wanted {
        match merged.last_mut() {
            Some(last) if r.start <= last.end.saturating_add(gap) => last.end = last.end.max(r.end),
            _ => merged.push(r),
        }
    }
    let part = part.max(1);
    merged
        .into_iter()
        .map(|m| {
            let mut parts = Vec::new();
            let mut at = m.start;
            while at < m.end {
                let end = (at + part).min(m.end);
                parts.push(at..end);
                at = end;
            }
            (m, parts)
        })
        .collect()
}

#[cfg(feature = "ranges")]
#[derive(Debug)]
struct Segment {
    start: u64,
    data: Bytes,
}

#[cfg(feature = "ranges")]
impl Segment {
    fn end(&self) -> u64 {
        self.start + self.data.len() as u64
    }
}

#[cfg(feature = "ranges")]
#[derive(Debug)]
struct Cache {
    /// Fetched ahead ([`RangeReader::prefetch`], the footer): kept until
    /// [`RangeReader::release`].
    pinned: Vec<Segment>,
    /// Fetched on demand, oldest first; bounded by [`DEMAND_CACHE`].
    demand: VecDeque<Segment>,
    demand_bytes: u64,
    /// Where the next sequential on-demand read would start.
    demand_next: u64,
    window: u64,
}

#[cfg(feature = "ranges")]
#[derive(Debug)]
struct Inner {
    url: String,
    len: u64,
    /// The footer's length including its 8-byte tail (0: no Parquet magic).
    footer_len: u64,
    traffic: Arc<Traffic>,
    cache: Mutex<Cache>,
    version: Version,
    /// On-demand fetches (requests nothing planned for).
    demand_requests: AtomicU64,
}

/// One remote object as a Parquet [`ChunkReader`]: every read is an HTTP
/// `Range` request, or a slice of one already made.
///
/// * [`RangeReader::open`] makes one suffix-range request for the tail of
///   the object, which gives its length and (nearly always) the whole
///   Parquet footer; a second request fetches the rest of a larger footer.
/// * [`RangeReader::prefetch`] fetches the byte ranges the caller knows it
///   will decode (column chunks, from the footer), merged into few
///   requests; the decoder's page reads are then slices of those.
/// * A read of anything else fetches a window forward from that offset
///   (1 MiB, doubling while the reads stay sequential): `get_read` never
///   downloads the rest of the object.
///
/// Clones share the cache and the counters.
#[cfg(feature = "ranges")]
#[derive(Debug, Clone)]
pub struct RangeReader {
    inner: Arc<Inner>,
}

/// The Parquet footer's length from the tail bytes of an object:
/// `<footer length: u32 LE>PAR1`, so `Some(metadata + 8)` when the tail
/// ends in the Parquet magic, `None` when it does not (or is too short).
pub fn parquet_footer_len(tail: &[u8]) -> Option<u64> {
    if tail.len() < 8 || !tail.ends_with(b"PAR1") {
        return None;
    }
    let at = tail.len() - 8;
    let metadata = u64::from(u32::from_le_bytes([
        tail[at],
        tail[at + 1],
        tail[at + 2],
        tail[at + 3],
    ]));
    Some(metadata + 8)
}

/// `bytes 0-99/1234` → `(0, 99, 1234)`.
pub fn parse_content_range(value: &str) -> Option<(u64, u64, u64)> {
    let rest = value.trim().strip_prefix("bytes")?.trim_start();
    let (span, total) = rest.split_once('/')?;
    let (first, last) = span.split_once('-')?;
    Some((
        first.trim().parse().ok()?,
        last.trim().parse().ok()?,
        total.trim().parse().ok()?,
    ))
}

#[cfg(feature = "ranges")]
fn no_ranges(url: &str, status: u16) -> io::Error {
    io::Error::new(
        io::ErrorKind::Unsupported,
        format!(
            "{}: the server does not honour HTTP Range requests (it answered HTTP {status}); \
             remote reads need them",
            shown(url)
        ),
    )
}

/// The object's identity for the lifetime of a reader. The suffix
/// request is always live and verifies the version before any reuse.
#[cfg(feature = "ranges")]
#[derive(Debug)]
struct Version {
    len: u64,
    etag: Option<String>,
    disk: Option<disk::Disk>,
}

#[cfg(feature = "ranges")]
impl Version {
    fn invalidate(&self) {
        if let Some(disk) = &self.disk {
            disk.invalidate();
        }
    }

    /// GET an exact range. Every 206 must describe this object, interval
    /// and validator, including the missing front of a long footer.
    fn get(
        &self,
        url: &str,
        range: Range<u64>,
        traffic: &Traffic,
        class: Class,
    ) -> io::Result<Bytes> {
        cancelled()?;
        let want = range.end - range.start;
        if let Some(data) = self.disk.as_ref().and_then(|disk| disk.get(&range)) {
            traffic.reused.fetch_add(want, Ordering::Relaxed);
            return Ok(data);
        }
        let reply = fetch(
            &Ask {
                verb: Verb::Get,
                if_range: self.etag.as_deref(),
                url,
                range: Some(format!("bytes={}-{}", range.start, range.end - 1)),
                max_body: want,
                follow: true,
            },
            traffic,
            class,
        )?;
        if reply.status != 206 {
            self.invalidate();
            return Err(if reply.status == 200 {
                no_ranges(url, 200)
            } else {
                status_error(url, &reply)
            });
        }
        if reply.content_range.as_deref().and_then(parse_content_range)
            != Some((range.start, range.end - 1, self.len))
            || (self.etag.is_some() && self.etag != reply.etag)
        {
            self.invalidate();
            return Err(io::Error::other(format!(
                "{}: invalid Content-Range or source changed during range read",
                shown(url)
            )));
        }
        if reply.body.len() as u64 != want
            || reply.truncated
            || reply.content_length.is_some_and(|n| n != want)
        {
            self.invalidate();
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                format!(
                    "{}: asked for bytes {}-{} and received {} bytes",
                    shown(url),
                    range.start,
                    range.end - 1,
                    reply.body.len()
                ),
            ));
        }
        if let Some(disk) = &self.disk {
            if reply.cacheable {
                disk.put(&range, &reply.body);
            } else {
                disk.invalidate();
            }
        }
        Ok(reply.body)
    }
}

#[cfg(feature = "ranges")]
impl RangeReader {
    /// Open one object: an `https://` / `http://` URL, or an `s3://bucket/key`
    /// of a public bucket.
    pub fn open(url: &str) -> io::Result<Self> {
        let traffic = Arc::new(Traffic::default());
        let url = object_url(url, &traffic)?;
        Self::open_counted(url, DEFAULT_TAIL, traffic)
    }

    /// Open the object at an HTTP(S) `url`, fetching its last `tail` bytes
    /// (and the rest of the footer if that was not all of it).
    pub(crate) fn open_counted(url: String, tail: u64, traffic: Arc<Traffic>) -> io::Result<Self> {
        let tail = tail.clamp(8, MAX_TAIL);
        let ask = |range: String| Ask {
            verb: Verb::Get,
            if_range: None,
            url: &url,
            range: Some(range),
            max_body: tail,
            follow: true,
        };
        let reply = fetch(&ask(format!("bytes=-{tail}")), &traffic, Class::Footer)?;
        let (start, len, body) = match reply.status {
            206 => {
                let (first, last, total) = reply
                    .content_range
                    .as_deref()
                    .and_then(parse_content_range)
                    .ok_or_else(|| {
                        io::Error::other(format!(
                            "{}: a 206 reply without a usable Content-Range",
                            shown(&url)
                        ))
                    })?;
                if reply.truncated
                    || first != total.saturating_sub(tail)
                    || last.checked_add(1) != Some(total)
                    || reply.content_length.is_some_and(|n| n != total - first)
                    || reply.body.len() as u64 != total - first
                {
                    return Err(io::Error::other(format!(
                        "{}: asked for the last {tail} bytes and received bytes {first}-{last} \
                         of {total} ({} bytes)",
                        shown(&url),
                        reply.body.len()
                    )));
                }
                (first, total, reply.body)
            }
            // The whole object, when it is no larger than the tail.
            200 if !reply.truncated => (0, reply.body.len() as u64, reply.body),
            // The server ignored the suffix range. Ask by offsets, which
            // more servers understand, now that the length is known.
            200 => {
                let total = reply.content_length.ok_or_else(|| no_ranges(&url, 200))?;
                let first = total.saturating_sub(tail);
                let check = Version {
                    len: total,
                    etag: reply.etag.clone(),
                    disk: None,
                };
                let body = check.get(&url, first..total, &traffic, Class::Footer)?;
                (first, total, body)
            }
            // An empty object satisfies no range.
            416 if reply.content_range.as_deref() == Some("bytes */0") => (0, 0, Bytes::new()),
            _ => return Err(status_error(&url, &reply)),
        };
        let version = Version {
            len,
            disk: disk::Disk::open(&url, reply.etag.as_deref().filter(|_| reply.cacheable), len),
            etag: reply.etag,
        };
        let mut data = body;
        let mut start = start;
        // A Parquet file ends `<footer length: u32 LE>PAR1`.
        let footer_len = parquet_footer_len(&data).unwrap_or(0);
        if footer_len <= len && footer_len > data.len() as u64 {
            // The footer starts before the tail: fetch the missing
            // front and make one piece of the two.
            let front = version.get(&url, len - footer_len..start, &traffic, Class::Footer)?;
            let mut whole = BytesMut::with_capacity(front.len() + data.len());
            whole.extend_from_slice(&front);
            whole.extend_from_slice(&data);
            start = len - footer_len;
            data = whole.freeze();
        }
        let mut pinned = Vec::new();
        if !data.is_empty() {
            pinned.push(Segment { start, data });
        }
        Ok(Self {
            inner: Arc::new(Inner {
                url,
                len,
                footer_len,
                traffic,
                version,
                cache: Mutex::new(Cache {
                    pinned,
                    demand: VecDeque::new(),
                    demand_bytes: 0,
                    demand_next: u64::MAX,
                    window: FIRST_WINDOW,
                }),
                demand_requests: AtomicU64::new(0),
            }),
        })
    }

    /// The object's HTTP(S) URL.
    pub fn url(&self) -> &str {
        &self.inner.url
    }

    /// The object's size in bytes.
    pub fn size(&self) -> u64 {
        self.inner.len
    }

    /// The Parquet footer's size in bytes (metadata plus the 8-byte tail);
    /// 0 when the object does not end in the Parquet magic.
    pub fn footer_len(&self) -> u64 {
        self.inner.footer_len
    }

    /// The whole object, when it arrived with its tail and is still held.
    pub fn whole(&self) -> Option<Bytes> {
        self.cache()
            .pinned
            .iter()
            .find(|s| s.start == 0 && s.data.len() as u64 == self.inner.len)
            .map(|s| s.data.clone())
    }

    /// HTTP requests made through this reader's counters so far.
    pub fn requests(&self) -> u64 {
        self.inner.traffic.requests.load(Ordering::Relaxed)
    }

    /// Response body bytes received through this reader's counters so far.
    pub fn bytes_fetched(&self) -> u64 {
        self.inner.traffic.bytes.load(Ordering::Relaxed)
    }

    /// Verified bytes restored from the optional local cache.
    pub fn reused_bytes(&self) -> u64 {
        self.inner.traffic.reused.load(Ordering::Relaxed)
    }

    /// Requests made for reads nothing was fetched ahead for.
    pub fn demand_requests(&self) -> u64 {
        self.inner.demand_requests.load(Ordering::Relaxed)
    }

    fn cache(&self) -> std::sync::MutexGuard<'_, Cache> {
        self.inner.cache.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The cached bytes from `pos` on (to the end of their segment), if
    /// some segment holds `pos`.
    fn cached_from(&self, pos: u64) -> Option<Bytes> {
        let cache = self.cache();
        cache
            .pinned
            .iter()
            .chain(cache.demand.iter())
            .find(|s| s.start <= pos && pos < s.end())
            .map(|s| s.data.slice((pos - s.start) as usize..))
    }

    fn missing_ranges(&self, ranges: &[Range<u64>]) -> Vec<Range<u64>> {
        let cache = self.cache();
        ranges
            .iter()
            .filter(|r| {
                !cache
                    .pinned
                    .iter()
                    .any(|s| s.start <= r.start && r.end <= s.end())
            })
            .cloned()
            .collect()
    }

    /// Bytes in the ranges that [`Self::prefetch`] would request, including
    /// merged gaps, before any optional persistent cache hits.
    pub fn transfer_bytes(&self, ranges: &[Range<u64>]) -> u64 {
        plan_requests(
            &self.missing_ranges(ranges),
            self.inner.len,
            COALESCE_GAP,
            MAX_PART,
        )
        .into_iter()
        .map(|(r, _)| r.end - r.start)
        .sum()
    }

    /// Fetch the byte ranges that are about to be decoded, merged into as
    /// few requests as [`COALESCE_GAP`] and [`MAX_PART`] allow, a few at a
    /// time. Ranges already held are not fetched again.
    pub fn prefetch(&self, ranges: &[Range<u64>]) -> io::Result<()> {
        let plan = plan_requests(
            &self.missing_ranges(ranges),
            self.inner.len,
            COALESCE_GAP,
            MAX_PART,
        );
        let parts: Vec<Range<u64>> = plan.iter().flat_map(|(_, p)| p.iter().cloned()).collect();
        let mut fetched = parallel(parts, WORKERS, |_, part| {
            self.inner
                .version
                .get(&self.inner.url, part, &self.inner.traffic, Class::Data)
        })?
        .into_iter();
        let mut segments = Vec::with_capacity(plan.len());
        for (merged, parts) in &plan {
            let data = if parts.len() == 1 {
                fetched.next().unwrap_or_default()
            } else {
                let mut whole = BytesMut::with_capacity((merged.end - merged.start) as usize);
                for _ in parts {
                    whole.extend_from_slice(&fetched.next().unwrap_or_default());
                }
                whole.freeze()
            };
            segments.push(Segment {
                start: merged.start,
                data,
            });
        }
        self.cache().pinned.extend(segments);
        Ok(())
    }

    /// Drop everything held in memory (after the footer is parsed, after a
    /// batch of row groups is decoded). An object small enough to have
    /// arrived whole with its tail is kept: it never costs a second
    /// request.
    pub fn release(&self) {
        let len = self.inner.len;
        let mut cache = self.cache();
        cache
            .pinned
            .retain(|s| s.start == 0 && s.data.len() as u64 == len);
        cache.demand.clear();
        cache.demand_bytes = 0;
    }

    /// An on-demand fetch of at least `need` bytes at `pos`, kept in the
    /// bounded cache. The window grows while reads stay sequential.
    fn demand(&self, pos: u64, need: u64) -> io::Result<Bytes> {
        let len = self.inner.len;
        let window = {
            let mut cache = self.cache();
            cache.window = if cache.demand_next == pos {
                (cache.window * 2).min(MAX_WINDOW)
            } else {
                FIRST_WINDOW
            };
            cache.window
        };
        let end = pos.saturating_add(need.max(window)).min(len);
        self.inner.demand_requests.fetch_add(1, Ordering::Relaxed);
        let data =
            self.inner
                .version
                .get(&self.inner.url, pos..end, &self.inner.traffic, Class::Data)?;
        let mut cache = self.cache();
        cache.demand_next = end;
        cache.demand_bytes += data.len() as u64;
        cache.demand.push_back(Segment {
            start: pos,
            data: data.clone(),
        });
        while cache.demand_bytes > DEMAND_CACHE && cache.demand.len() > 1 {
            if let Some(old) = cache.demand.pop_front() {
                cache.demand_bytes -= old.data.len() as u64;
            }
        }
        Ok(data)
    }
}

#[cfg(feature = "ranges")]
impl Length for RangeReader {
    fn len(&self) -> u64 {
        self.inner.len
    }
}

#[cfg(feature = "ranges")]
impl ChunkReader for RangeReader {
    type T = RangeRead;

    fn get_read(&self, start: u64) -> ParquetResult<RangeRead> {
        if start > self.inner.len {
            return Err(ParquetError::EOF(format!(
                "a read at byte {start} of a {}-byte object",
                self.inner.len
            )));
        }
        // Nothing is fetched until something is read.
        Ok(RangeRead {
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
        if let Some(have) = self.cached_from(start) {
            if have.len() >= length {
                return Ok(have.slice(..length));
            }
        }
        let data = self
            .demand(start, end - start)
            .map_err(|e| ParquetError::External(Box::new(e)))?;
        Ok(data.slice(..length))
    }
}

/// The sequential reader of a [`RangeReader`]: serves cached bytes, and
/// otherwise fetches forward one window at a time.
#[cfg(feature = "ranges")]
#[derive(Debug)]
pub struct RangeRead {
    reader: RangeReader,
    pos: u64,
    buf: Bytes,
}

#[cfg(feature = "ranges")]
impl Read for RangeRead {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        if out.is_empty() || self.pos >= self.reader.inner.len {
            return Ok(0);
        }
        if self.buf.is_empty() {
            self.buf = match self.reader.cached_from(self.pos) {
                Some(bytes) => bytes,
                None => self.reader.demand(self.pos, 1)?,
            };
        }
        let n = out.len().min(self.buf.len());
        out[..n].copy_from_slice(&self.buf.split_to(n));
        self.pos += n as u64;
        Ok(n)
    }
}

// ---------------------------------------------------------------------------
// Opening a source
// ---------------------------------------------------------------------------

/// The HTTP(S) URL of one remote object (`s3://` mapped to the bucket's
/// public endpoint).
#[cfg(feature = "ranges")]
fn object_url(url: &str, traffic: &Traffic) -> io::Result<String> {
    match parse_url(url)? {
        Location::Http(u) => Ok(u),
        Location::S3 { bucket, key } => {
            if key.is_empty() || key.ends_with('/') {
                return Err(invalid(format!("{url}: a prefix, not an object")));
            }
            let region = region_of(&bucket, traffic)?;
            Ok(s3_https_url(&bucket, &region, &key))
        }
    }
}

/// Only GeoParquet is read remotely: say so for a URL that names another
/// format.
#[cfg(feature = "ranges")]
fn refuse_other_formats(url: &str) -> io::Result<()> {
    let path = std::path::Path::new(shown(url));
    match Format::from_path(path) {
        Some(Format::GeoParquet) | None => Ok(()),
        Some(other) => Err(io::Error::new(
            io::ErrorKind::Unsupported,
            format!(
                "{}: remote reads take GeoParquet (.parquet) only; download the {} file and \
                 read it locally",
                shown(url),
                other.name()
            ),
        )),
    }
}

/// Resolve the same ordered candidate objects for planning and reading.
#[cfg(feature = "ranges")]
pub(crate) fn entries(
    url: &str,
    clip: Option<geo::Rect<f64>>,
    traffic: &Traffic,
) -> io::Result<Vec<source::Entry>> {
    let entries = match parse_url(url)? {
        Location::Http(u) => {
            refuse_other_formats(&u)?;
            vec![source::Entry {
                name: base_name(&u).to_string(),
                url: u,
            }]
        }
        Location::S3 { bucket, key } if is_parquet_name(&key) => {
            let region = region_of(&bucket, traffic)?;
            vec![source::Entry {
                name: base_name(&key).to_string(),
                url: s3_https_url(&bucket, &region, &key),
            }]
        }
        Location::S3 { bucket, key } => {
            refuse_other_formats(&key)?;
            if let (Some(clip), Some(collection)) = (clip, stac::Collection::from_path(url)) {
                if let Some(entries) = stac::native::select(collection, clip, traffic)? {
                    return Ok(entries);
                }
            }
            let prefix = dir_prefix(&key);
            let region = region_of(&bucket, traffic)?;
            list_counted(url, traffic)?
                .into_iter()
                .map(|o| {
                    let key = o
                        .url
                        .strip_prefix(&format!("s3://{bucket}/"))
                        .unwrap_or(&o.url)
                        .to_string();
                    source::Entry {
                        name: key.strip_prefix(&prefix).unwrap_or(&key).to_string(),
                        url: s3_https_url(&bucket, &region, &key),
                    }
                })
                .collect()
        }
    };
    Ok(entries)
}

/// Open a remote path as one source: an `https://` object, an `s3://`
/// object, or an `s3://` prefix (every `.parquet` object under it, in key
/// order). See the module docs for the rules.
#[cfg(feature = "ranges")]
pub fn open(url: &str, opts: &ReadOptions) -> io::Result<Box<dyn FeatureSource>> {
    open_bounded(url, opts, None)
}

#[cfg(feature = "ranges")]
pub fn open_bounded(
    url: &str,
    opts: &ReadOptions,
    max_transfer_bytes: Option<u64>,
) -> io::Result<Box<dyn FeatureSource>> {
    let traffic = Arc::new(Traffic {
        max_transfer_bytes,
        ..Traffic::default()
    });
    let entries = entries(url, opts.clip, &traffic)?;
    Ok(Box::new(source::RemoteSource::new(
        shown(url).to_string(),
        entries,
        opts,
        traffic,
    )))
}

/// Open a chosen set of remote GeoParquet objects (from [`list`], or any
/// `https://` / `s3://` object URLs) as one source, read in the order
/// given. `label` names the source in messages.
#[cfg(feature = "ranges")]
pub fn open_objects(
    label: &str,
    objects: &[RemoteObject],
    opts: &ReadOptions,
) -> io::Result<Box<dyn FeatureSource>> {
    if objects.is_empty() {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            format!("{label}: no objects to read"),
        ));
    }
    let traffic = Arc::new(Traffic::default());
    let mut entries = Vec::with_capacity(objects.len());
    for o in objects {
        refuse_other_formats(&o.url)?;
        entries.push(source::Entry {
            name: base_name(&o.url).to_string(),
            url: object_url(&o.url, &traffic)?,
        });
    }
    Ok(Box::new(source::RemoteSource::new(
        label.to_string(),
        entries,
        opts,
        traffic,
    )))
}

#[cfg(all(test, feature = "ranges"))]
// A `&[0..10]` here is one byte range, not a mistyped `(0..10).collect()`.
#[allow(clippy::single_range_in_vec_init)]
mod tests {
    use super::test_server::Server;
    use super::*;

    #[test]
    fn s3_urls_map_to_the_public_endpoint() {
        assert_eq!(
            parse_url("s3://overturemaps-us-west-2/release/2026-11-18.0/theme=places/").unwrap(),
            Location::S3 {
                bucket: "overturemaps-us-west-2".into(),
                key: "release/2026-11-18.0/theme=places/".into()
            }
        );
        assert_eq!(
            parse_url("s3://bucket-only").unwrap(),
            Location::S3 {
                bucket: "bucket-only".into(),
                key: String::new()
            }
        );
        assert_eq!(
            s3_https_url("my-bucket", "eu-west-1", "a dir/théme=x/part 1.parquet"),
            "https://my-bucket.s3.eu-west-1.amazonaws.com/a%20dir/th%C3%A9me=x/part%201.parquet"
        );
        assert_eq!(
            s3_https_url("dotted.bucket", "us-east-2", "k.parquet"),
            "https://s3.us-east-2.amazonaws.com/dotted.bucket/k.parquet",
            "no wildcard certificate covers a dotted bucket: path style"
        );
        assert!(matches!(
            parse_url("https://example.com/a.parquet?sig=1").unwrap(),
            Location::Http(u) if u == "https://example.com/a.parquet?sig=1"
        ));
        // A bucket name cannot smuggle a host.
        for bad in [
            "s3://",
            "s3:///key",
            "s3://UPPER/key",
            "s3://evil.com@x/key",
            "s3://a:b/key",
            "s3://ab/key",
        ] {
            let err = parse_url(bad).unwrap_err();
            assert_eq!(err.kind(), io::ErrorKind::InvalidInput, "{bad}: {err}");
        }
        for other in [
            "az://container/a.parquet",
            "gs://bucket/a.parquet",
            "abfs://x/y",
        ] {
            let err = parse_url(other).unwrap_err();
            assert_eq!(err.kind(), io::ErrorKind::Unsupported, "{other}");
            assert!(err.to_string().contains("is not supported"), "{err}");
        }
        assert_eq!(
            overture_release_prefix("2026-11-18.0", "places", "place"),
            "s3://overturemaps-us-west-2/release/2026-11-18.0/theme=places/type=place/"
        );
        assert_eq!(dir_prefix("a/b"), "a/b/");
        assert_eq!(dir_prefix("a/b/"), "a/b/");
        assert_eq!(dir_prefix(""), "");
        assert!(is_parquet_name("x/part-0.zstd.parquet") && !is_parquet_name("x/type=place"));
        assert_eq!(
            shown("https://h/a.parquet?X-Amz-Signature=abc"),
            "https://h/a.parquet"
        );
    }

    const PAGE_1: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<ListBucketResult xmlns="http://s3.amazonaws.com/doc/2006-03-01/"><Name>bucket</Name><Prefix>data/</Prefix><KeyCount>3</KeyCount><MaxKeys>3</MaxKeys><IsTruncated>true</IsTruncated><NextContinuationToken>1ueGcxLPRx1Tr/XYExHnhbYLgveDs2J/wm36Hy4vbOwM=</NextContinuationToken><Contents><Key>data/part-00001.parquet</Key><LastModified>2026-11-18T00:00:00.000Z</LastModified><ETag>&quot;abc&quot;</ETag><Size>2048</Size><StorageClass>STANDARD</StorageClass></Contents><Contents><Key>data/_SUCCESS</Key><Size>0</Size></Contents><Contents><Key>data/a&amp;b &#x41;.parquet</Key><Size>7</Size></Contents></ListBucketResult>"#;
    const PAGE_2: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<ListBucketResult><Name>bucket</Name><Prefix>data/</Prefix><IsTruncated>false</IsTruncated><Contents><Key>data/part-00000.parquet</Key><Size>1024</Size></Contents><Contents><Key>data/notes.txt</Key><Size>5</Size></Contents><Contents><Key>data/_tmp.parquet</Key><Size>5</Size></Contents></ListBucketResult>"#;

    #[test]
    fn a_listing_page_is_parsed_by_hand() {
        let page = parse_list_page(PAGE_1).unwrap();
        assert_eq!(
            page.objects,
            [
                ("data/part-00001.parquet".to_string(), 2048),
                ("data/_SUCCESS".to_string(), 0),
                ("data/a&b A.parquet".to_string(), 7),
            ]
        );
        assert_eq!(
            page.next.as_deref(),
            Some("1ueGcxLPRx1Tr/XYExHnhbYLgveDs2J/wm36Hy4vbOwM=")
        );
        let last = parse_list_page(PAGE_2).unwrap();
        assert_eq!(last.next, None);
        // The top-level <Prefix> echo is not a common prefix.
        assert!(page.prefixes.is_empty() && last.prefixes.is_empty());

        let releases = parse_list_page(
            "<ListBucketResult><Prefix>release/</Prefix><Delimiter>/</Delimiter>\
             <CommonPrefixes><Prefix>release/2026-10-22.0/</Prefix></CommonPrefixes>\
             <CommonPrefixes><Prefix>release/2026-11-18.0/</Prefix></CommonPrefixes>\
             <CommonPrefixes><Prefix>release/2026-09-24.1/</Prefix></CommonPrefixes>\
             <CommonPrefixes><Prefix>release/latest-notes/</Prefix></CommonPrefixes>\
             </ListBucketResult>",
        )
        .unwrap();
        let mut ids = release_ids(&releases.prefixes);
        ids.sort();
        assert_eq!(ids, ["2026-09-24.1", "2026-10-22.0", "2026-11-18.0"]);

        assert!(parse_list_page("<Error><Code>AccessDenied</Code></Error>").is_err());
        assert!(parse_list_page(
            "<ListBucketResult><IsTruncated>true</IsTruncated></ListBucketResult>"
        )
        .is_err());
    }

    /// Two pages, joined by the continuation token (which must travel
    /// percent-encoded: it holds `/`, `+` and `=`).
    #[test]
    fn a_listing_follows_the_continuation_token() {
        let server = Server::start();
        server.put("/?list-type=2&prefix=data%2F", PAGE_1.as_bytes().to_vec());
        server.put(
            "/?list-type=2&prefix=data%2F&continuation-token=1ueGcxLPRx1Tr%2FXYExHnhbYLgveDs2J%2Fwm36Hy4vbOwM%3D",
            PAGE_2.as_bytes().to_vec(),
        );
        let traffic = Traffic::default();
        let page = list_at(&server.url(""), "data/", None, &traffic).unwrap();
        assert_eq!(page.objects.len(), 6);
        assert_eq!(traffic.requests.load(Ordering::Relaxed), 2);
        assert_eq!(
            parquet_objects(page),
            [
                ("data/a&b A.parquet".to_string(), 7),
                ("data/part-00000.parquet".to_string(), 1024),
                ("data/part-00001.parquet".to_string(), 2048),
            ],
            "only .parquet keys, no _ names, sorted across the pages"
        );
        // A missing bucket or prefix endpoint is an error naming it.
        let err = list_at(&server.url("/nope"), "data/", None, &traffic).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::NotFound, "{err}");
    }

    /// One `HEAD` to S3's global endpoint, for the bucket whose region is
    /// known. Network-gated like the other real reads.
    #[test]
    #[ignore = "asks S3 for a bucket's region: set SPATIALLY_RELATE_NETWORK_TESTS=1"]
    fn the_region_probe_reads_s3s_header() {
        if std::env::var("SPATIALLY_RELATE_NETWORK_TESTS").as_deref() != Ok("1") {
            return;
        }
        let traffic = Traffic::default();
        assert_eq!(
            probe_region(OVERTURE_BUCKET, &traffic).unwrap().as_deref(),
            Some(OVERTURE_REGION)
        );
        assert_eq!(traffic.requests.load(Ordering::Relaxed), 1);
    }

    #[test]
    fn requests_are_merged_and_split() {
        let mib = 1024 * 1024;
        // Three ranges: the first two 100 bytes apart, the third far off.
        let plan = plan_requests(
            &[5000..6000, 0..4900, 9 * mib..10 * mib],
            100 * mib,
            512,
            mib,
        );
        assert_eq!(plan.len(), 2);
        assert_eq!(plan[0], (0..6000, vec![0..6000]));
        assert_eq!(plan[1].0, 9 * mib..10 * mib);
        // A long merged range is cut into parts that tile it.
        let plan = plan_requests(&[0..3 * mib + 5], 100 * mib, 0, mib);
        assert_eq!(
            plan[0].1,
            [0..mib, mib..2 * mib, 2 * mib..3 * mib, 3 * mib..3 * mib + 5]
        );
        // Ranges past the end are cut to the object; empty ones vanish.
        assert_eq!(
            plan_requests(&[90..200, 300..400, 7..7], 100, 0, mib),
            [(90..100, vec![90..100])]
        );
        assert!(plan_requests(&[], 100, 0, mib).is_empty());
    }

    #[test]
    fn content_range_headers() {
        assert_eq!(parse_content_range("bytes 0-99/1234"), Some((0, 99, 1234)));
        assert_eq!(parse_content_range("bytes 5-5/6"), Some((5, 5, 6)));
        assert_eq!(parse_content_range("bytes */1234"), None);
        assert_eq!(parse_content_range("items 0-1/2"), None);
    }

    #[test]
    fn network_budget_counts_failed_attempts_and_checks_planned_ranges_before_get() {
        let server = Server::start();
        server.put("/stable", vec![42; 1024]);
        server.headers("ETag: \"v1\"\r\n");
        server.fail_requests(1);
        let traffic = Arc::new(Traffic {
            max_transfer_bytes: Some(120),
            ..Traffic::default()
        });
        let r = RangeReader::open_counted(server.url("/stable"), 100, traffic).unwrap();
        assert_eq!(r.bytes_fetched(), 104); // 503 "busy" plus suffix
        assert_eq!(
            r.prefetch(&[0..17]).unwrap_err().kind(),
            io::ErrorKind::FileTooLarge
        );
        assert_eq!(server.requests(), 2);
        r.prefetch(&[0..16]).unwrap();
        assert_eq!(r.bytes_fetched(), 120);
    }

    #[test]
    fn a_reader_does_not_accept_another_version_or_ignore_retry_after() {
        let server = Server::start();
        server.put("/versioned", vec![42; 1024]);
        server.headers("ETag: \"v1\"\r\n");
        let open = || {
            RangeReader::open_counted(server.url("/versioned"), 100, Arc::new(Traffic::default()))
        };
        let r = open().unwrap();
        server.headers("ETag: \"v2\"\r\n");
        assert!(r
            .prefetch(&[0..50])
            .unwrap_err()
            .to_string()
            .contains("source changed"));
        assert_eq!(server.if_range(), vec!["\"v1\""]);
        server.headers("Retry-After: 120\r\n");
        server.fail_requests(1);
        assert!(open().unwrap_err().to_string().contains("Retry-After"));
        assert_eq!(server.requests(), 3);
    }

    fn pattern(n: usize) -> Vec<u8> {
        (0..n).map(|i| (i * 7 + i / 251) as u8).collect()
    }

    /// The reader contract on plain bytes: lengths from the first reply,
    /// tail reads from memory, prefetch in merged requests, sequential
    /// reads in windows — never the rest of the object.
    #[test]
    fn range_reader_reads_only_what_is_asked() {
        let server = Server::start();
        let data = pattern(5 * 1024 * 1024);
        server.put("/blob.bin", data.clone());
        let traffic = Arc::new(Traffic::default());
        let r = RangeReader::open_counted(server.url("/blob.bin"), 4096, traffic).unwrap();
        assert_eq!(r.len(), data.len() as u64);
        assert_eq!(
            r.requests(),
            1,
            "one suffix-range request gives length and tail"
        );
        assert_eq!(r.bytes_fetched(), 4096);
        assert_eq!(server.log()[0], "GET /blob.bin bytes=-4096");

        // Tail reads cost nothing more.
        let n = data.len() as u64;
        assert_eq!(
            &r.get_bytes(n - 100, 100).unwrap()[..],
            &data[data.len() - 100..]
        );
        let mut last8 = [0u8; 8];
        r.get_read(n - 8).unwrap().read_exact(&mut last8).unwrap();
        assert_eq!(&last8[..], &data[data.len() - 8..]);
        assert_eq!(r.requests(), 1);

        // Prefetch: two near ranges are one request, a far one another.
        r.prefetch(&[1000..2000, 2500..3000, 3_000_000..3_000_100])
            .unwrap();
        assert_eq!(r.requests(), 3);
        assert_eq!(r.bytes_fetched(), 4096 + 2000 + 100);
        assert_eq!(&r.get_bytes(1500, 1400).unwrap()[..], &data[1500..2900]);
        assert_eq!(
            &r.get_bytes(3_000_010, 50).unwrap()[..],
            &data[3_000_010..3_000_060]
        );
        let mut head = vec![0u8; 300];
        r.get_read(2600).unwrap().read_exact(&mut head).unwrap();
        assert_eq!(head, &data[2600..2900]);
        assert_eq!((r.requests(), r.demand_requests()), (3, 0));
        // Asking again fetches nothing.
        r.prefetch(&[1000..2000]).unwrap();
        assert_eq!(r.requests(), 3);

        // An unplanned sequential read fetches one window, not the rest.
        let before = r.bytes_fetched();
        let mut reader = r.get_read(100_000).unwrap();
        assert_eq!(r.requests(), 3, "creating a reader fetches nothing");
        let mut some = vec![0u8; 5000];
        reader.read_exact(&mut some).unwrap();
        assert_eq!(some, &data[100_000..105_000]);
        assert_eq!(r.requests(), 4);
        assert_eq!(r.bytes_fetched() - before, FIRST_WINDOW);
        // The page that follows is in the window.
        assert_eq!(
            &r.get_bytes(105_000, 4000).unwrap()[..],
            &data[105_000..109_000]
        );
        assert_eq!(r.requests(), 4);
        assert!(r.bytes_fetched() < n / 3, "{} of {n}", r.bytes_fetched());

        // Out of bounds is an error, not a request.
        assert!(r.get_bytes(n - 10, 11).is_err());
        assert!(r.get_read(n + 1).is_err());
        assert_eq!(r.get_read(n).unwrap().read(&mut some).unwrap(), 0);
        r.release();
        assert_eq!(&r.get_bytes(1500, 10).unwrap()[..], &data[1500..1510]);
        assert_eq!(r.requests(), 5, "released bytes are fetched again");

        // ... unless the object arrived whole with its tail.
        let small = pattern(3000);
        server.put("/small.bin", small.clone());
        let r =
            RangeReader::open_counted(server.url("/small.bin"), 4096, Arc::new(Traffic::default()))
                .unwrap();
        r.release();
        r.prefetch(&[10..20, 2000..2500]).unwrap();
        assert_eq!(&r.get_bytes(100, 2900).unwrap()[..], &small[100..]);
        assert_eq!((r.requests(), r.bytes_fetched()), (1, 3000));
    }

    #[test]
    fn small_objects_and_servers_without_suffix_ranges() {
        let server = Server::start();
        let data = pattern(1000);
        server.put("/small.bin", data.clone());
        let open = |tail| {
            RangeReader::open_counted(server.url("/small.bin"), tail, Arc::new(Traffic::default()))
        };
        // Smaller than the tail: the whole object in one request.
        let r = open(4096).unwrap();
        assert_eq!((r.len(), r.requests()), (1000, 1));
        assert_eq!(&r.get_bytes(0, 1000).unwrap()[..], &data[..]);
        assert_eq!(r.requests(), 1);

        // A server that ignores suffix ranges: ask again by offsets.
        server.ignore_suffix_ranges(true);
        let r = open(100).unwrap();
        assert_eq!(r.len(), 1000);
        assert_eq!(&r.get_bytes(950, 50).unwrap()[..], &data[950..]);
        assert_eq!(r.requests(), 2);
        // ... and one that ignores Range altogether is refused, without
        // the object being downloaded.
        server.ignore_ranges(true);
        let err = open(100).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::Unsupported, "{err}");
        assert!(err.to_string().contains("Range"), "{err}");
    }

    #[test]
    fn errors_name_the_url_and_transient_failures_are_retried() {
        let server = Server::start();
        server.put("/a.bin", pattern(5000));
        let open = |path: &str| {
            let traffic = Arc::new(Traffic::default());
            RangeReader::open_counted(server.url(path), 100, traffic.clone()).map(|r| (r, traffic))
        };
        let err = open("/missing.bin?sig=secret").unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::NotFound);
        assert!(err.to_string().contains("/missing.bin"), "{err}");
        assert!(
            !err.to_string().contains("secret"),
            "the query is not shown: {err}"
        );
        assert_eq!(server.requests(), 1, "a 404 is not retried");

        server.forbid("/private.bin");
        let err = open("/private.bin").unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::PermissionDenied);
        assert!(err.to_string().contains("anonymous"), "{err}");

        // The first connection is dropped, the second answers 503.
        server.drop_connections(1);
        server.fail_requests(1);
        let (r, traffic) = open("/a.bin").unwrap();
        assert_eq!(r.len(), 5000);
        assert_eq!(traffic.requests.load(Ordering::Relaxed), 3, "two retries");

        // A server that never recovers is an error after three attempts.
        server.fail_requests(10);
        let err = open("/a.bin").unwrap_err();
        assert!(err.to_string().contains("after 3 attempts"), "{err}");
        assert!(err.to_string().contains("503"), "{err}");
    }

    #[test]
    fn parallel_keeps_order_and_reports_the_first_error() {
        let out = parallel((0..50).collect(), 8, |i, v: u64| Ok((i as u64) * 100 + v)).unwrap();
        assert_eq!(out.len(), 50);
        assert!(out.iter().enumerate().all(|(i, v)| *v == (i as u64) * 101));
        let err = parallel((0..50).collect(), 8, |_, v: u64| {
            if v >= 7 {
                Err(io::Error::other(format!("item {v}")))
            } else {
                Ok(v)
            }
        })
        .unwrap_err();
        assert!(err.to_string().starts_with("item "), "{err}");
        assert!(parallel(Vec::<u8>::new(), 8, |_, v| Ok(v))
            .unwrap()
            .is_empty());
    }
}
