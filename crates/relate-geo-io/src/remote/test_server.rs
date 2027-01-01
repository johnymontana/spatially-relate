//! A tiny in-process HTTP/1.1 server for the hermetic remote-read tests:
//! `HEAD` and `GET` with `Range` over objects held in memory, one request
//! per connection, with a request log and switches for the failures a
//! reader has to survive. Test support only — it is compiled into the
//! crate's unit tests and included by path from the integration tests.

#![allow(dead_code)]

use std::collections::{HashMap, HashSet};
use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

#[derive(Default)]
struct State {
    /// Path (with its query string) → body.
    objects: Mutex<HashMap<String, Arc<Vec<u8>>>>,
    forbidden: Mutex<HashSet<String>>,
    redirected: Mutex<HashSet<String>>,
    /// `"GET /path bytes=0-99"`, one line per request answered.
    log: Mutex<Vec<String>>,
    requests: AtomicU64,
    body_bytes: AtomicU64,
    /// Connections to close without an answer.
    drop_next: AtomicU64,
    /// Requests to answer `503`.
    fail_next: AtomicU64,
    ignore_suffix: AtomicBool,
    ignore_ranges: AtomicBool,
    headers: Mutex<String>,
    if_range: Mutex<Vec<String>>,
    break_after: AtomicU64,
    wrong_range: AtomicBool,
}

/// The server; it lives as long as the test process.
#[derive(Clone)]
pub struct Server {
    origin: String,
    state: Arc<State>,
}

impl Server {
    /// Listen on `127.0.0.1:0` and serve from a background thread.
    pub fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind 127.0.0.1:0");
        let origin = format!("http://{}", listener.local_addr().expect("local addr"));
        let state = Arc::new(State::default());
        let shared = state.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let state = shared.clone();
                std::thread::spawn(move || serve(stream, &state));
            }
        });
        Self { origin, state }
    }

    /// The URL of `path` (`/a.parquet`) on this server.
    pub fn url(&self, path: &str) -> String {
        format!("{}{path}", self.origin)
    }

    /// Serve `body` at `path` (the query string, if any, is part of it).
    pub fn put(&self, path: &str, body: Vec<u8>) {
        self.state
            .objects
            .lock()
            .unwrap()
            .insert(path.to_string(), Arc::new(body));
    }

    /// Answer `403` for `path`.
    pub fn forbid(&self, path: &str) {
        self.state
            .forbidden
            .lock()
            .unwrap()
            .insert(path.to_string());
    }

    /// Answer `302` for `path`. The `Location` comes from [`Self::headers`].
    pub fn redirect(&self, path: &str) {
        self.state
            .redirected
            .lock()
            .unwrap()
            .insert(path.to_string());
    }

    /// Forget the object at `path`, so that it answers `404`.
    pub fn remove(&self, path: &str) {
        self.state.objects.lock().unwrap().remove(path);
    }

    /// Close the next `n` connections without answering.
    pub fn drop_connections(&self, n: u64) {
        self.state.drop_next.store(n, Ordering::SeqCst);
    }

    /// Answer the next `n` requests with `503`.
    pub fn fail_requests(&self, n: u64) {
        self.state.fail_next.store(n, Ordering::SeqCst);
    }

    /// Answer `bytes=-N` requests with `200` and the whole object.
    pub fn ignore_suffix_ranges(&self, on: bool) {
        self.state.ignore_suffix.store(on, Ordering::SeqCst);
    }

    /// Ignore every `Range` header.
    pub fn ignore_ranges(&self, on: bool) {
        self.state.ignore_ranges.store(on, Ordering::SeqCst);
    }

    /// Extra headers for local validation and retry tests.
    pub fn headers(&self, headers: &str) {
        *self.state.headers.lock().unwrap() = headers.into();
    }
    pub fn if_range(&self) -> Vec<String> {
        self.state.if_range.lock().unwrap().clone()
    }
    /// Truncate responses after this many completed requests (zero disables).
    pub fn break_after(&self, n: u64) {
        self.state.break_after.store(n, Ordering::SeqCst);
    }
    pub fn wrong_range(&self, enabled: bool) {
        self.state.wrong_range.store(enabled, Ordering::SeqCst);
    }

    /// Requests answered so far (dropped connections are not requests).
    pub fn requests(&self) -> u64 {
        self.state.requests.load(Ordering::SeqCst)
    }

    /// Body bytes sent so far.
    pub fn body_bytes(&self) -> u64 {
        self.state.body_bytes.load(Ordering::SeqCst)
    }

    /// The request log: `"GET /path bytes=0-99"` (no range: `"GET /path"`).
    pub fn log(&self) -> Vec<String> {
        self.state.log.lock().unwrap().clone()
    }

    /// Forget the log and the counters.
    pub fn reset(&self) {
        self.state.log.lock().unwrap().clear();
        self.state.requests.store(0, Ordering::SeqCst);
        self.state.body_bytes.store(0, Ordering::SeqCst);
    }
}

fn take(counter: &AtomicU64) -> bool {
    counter
        .try_update(Ordering::SeqCst, Ordering::SeqCst, |n| n.checked_sub(1))
        .is_ok()
}

/// `bytes=a-b`, `bytes=a-` or `bytes=-n` against an object of `len` bytes.
fn resolve_range(spec: &str, len: u64) -> Option<(u64, u64)> {
    let spec = spec.trim().strip_prefix("bytes=")?;
    let (first, last) = spec.split_once('-')?;
    if first.is_empty() {
        let n: u64 = last.parse().ok()?;
        if n == 0 || len == 0 {
            return None;
        }
        return Some((len.saturating_sub(n), len - 1));
    }
    let first: u64 = first.parse().ok()?;
    let last: u64 = if last.is_empty() {
        len.checked_sub(1)?
    } else {
        last.parse::<u64>().ok()?.min(len.checked_sub(1)?)
    };
    (first <= last).then_some((first, last))
}

fn serve(stream: TcpStream, state: &State) {
    if take(&state.drop_next) {
        return; // closed without a word
    }
    let mut reader = BufReader::new(match stream.try_clone() {
        Ok(s) => s,
        Err(_) => return,
    });
    let mut stream = stream;
    let mut line = String::new();
    if reader.read_line(&mut line).unwrap_or(0) == 0 {
        return;
    }
    let mut parts = line.split_whitespace();
    let (method, target) = (
        parts.next().unwrap_or("").to_string(),
        parts.next().unwrap_or("").to_string(),
    );
    let mut range: Option<String> = None;
    loop {
        let mut header = String::new();
        if reader.read_line(&mut header).unwrap_or(0) == 0 || header.trim().is_empty() {
            break;
        }
        if let Some((name, value)) = header.split_once(':') {
            if name.eq_ignore_ascii_case("if-range") {
                state.if_range.lock().unwrap().push(value.trim().to_owned());
            }
            if name.eq_ignore_ascii_case("range") {
                range = Some(value.trim().to_string());
            }
        }
    }
    state.requests.fetch_add(1, Ordering::SeqCst);
    state.log.lock().unwrap().push(match &range {
        Some(r) => format!("{method} {target} {r}"),
        None => format!("{method} {target}"),
    });

    let mut respond = |status: &str, extra: &str, body: &[u8], total: usize| {
        let headers = state.headers.lock().unwrap().clone();
        let head = format!(
            "HTTP/1.1 {status}\r\nContent-Length: {total}\r\nAccept-Ranges: bytes\r\n{extra}{headers}Connection: close\r\n\r\n"
        );
        let _ = stream.write_all(head.as_bytes());
        if method != "HEAD" {
            let count = state.break_after.load(Ordering::SeqCst);
            let body = if count != 0 && state.requests.load(Ordering::SeqCst) > count {
                &body[..body.len() / 2]
            } else {
                body
            };
            state
                .body_bytes
                .fetch_add(body.len() as u64, Ordering::SeqCst);
            let _ = stream.write_all(body);
        }
        let _ = stream.flush();
    };

    if take(&state.fail_next) {
        return respond("503 Service Unavailable", "", b"busy", 4);
    }
    let path = target.split('?').next().unwrap_or("");
    if state.forbidden.lock().unwrap().contains(path) {
        let body = b"<Error><Code>AccessDenied</Code><Message>Access Denied</Message></Error>";
        return respond("403 Forbidden", "", body, body.len());
    }
    if state.redirected.lock().unwrap().contains(path) {
        return respond("302 Found", "", b"", 0);
    }
    // An object registered with its query string wins (listing pages).
    let object = {
        let objects = state.objects.lock().unwrap();
        objects.get(&target).or_else(|| objects.get(path)).cloned()
    };
    let Some(object) = object else {
        let body = b"<Error><Code>NoSuchKey</Code><Message>The specified key does not exist.</Message></Error>";
        return respond("404 Not Found", "", body, body.len());
    };
    let len = object.len() as u64;
    let honoured = range.as_deref().filter(|r| {
        !state.ignore_ranges.load(Ordering::SeqCst)
            && !(state.ignore_suffix.load(Ordering::SeqCst) && r.starts_with("bytes=-"))
    });
    match honoured {
        None => respond("200 OK", "", &object, object.len()),
        Some(spec) => match resolve_range(spec, len) {
            Some((first, last)) => {
                let slice = &object[first as usize..=last as usize];
                let first = first
                    + u64::from(
                        state.wrong_range.load(Ordering::SeqCst) && !spec.starts_with("bytes=-"),
                    );
                respond(
                    "206 Partial Content",
                    &format!("Content-Range: bytes {first}-{last}/{len}\r\n"),
                    slice,
                    slice.len(),
                );
            }
            None => respond(
                "416 Range Not Satisfiable",
                &format!("Content-Range: bytes */{len}\r\n"),
                b"",
                0,
            ),
        },
    }
}
