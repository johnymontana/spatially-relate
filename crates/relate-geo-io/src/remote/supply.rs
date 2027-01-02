//! Requests answered from bytes that the caller fetched.
//!
//! A browser fetches asynchronously and Parquet decodes synchronously. A
//! [`Supply`] lets the reader, with every check it makes, run unchanged in
//! both: a request whose bytes are held is answered, and any other is noted
//! and fails with [`io::ErrorKind::WouldBlock`]. The caller fetches what
//! [`Supply::wanted`] gives, hands it to [`Supply::put`] and starts again.

use super::{parse_content_range, shown, Ask, Class, Reply, Traffic};
use bytes::{Bytes, BytesMut};
use std::collections::{BTreeMap, HashMap};
use std::io;
use std::ops::Range;
use std::sync::Mutex;

/// Which bytes of a file a request is for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Part {
    Whole,
    /// The last so many.
    Tail(u64),
    Range(Range<u64>),
}

impl Part {
    fn of(header: Option<&str>) -> io::Result<Self> {
        let Some(header) = header else {
            return Ok(Self::Whole);
        };
        let parsed = || {
            let (first, last) = header.strip_prefix("bytes=")?.split_once('-')?;
            let last: u64 = last.parse().ok()?;
            if first.is_empty() {
                return Some(Self::Tail(last));
            }
            Some(Self::Range(first.parse().ok()?..last.checked_add(1)?))
        };
        parsed().ok_or_else(|| io::Error::other(format!("not a range: {header}")))
    }

    /// The `Range` header that asks for it.
    pub fn header(&self) -> Option<String> {
        match self {
            Self::Whole => None,
            Self::Tail(n) => Some(format!("bytes=-{n}")),
            Self::Range(r) => Some(format!("bytes={}-{}", r.start, r.end - 1)),
        }
    }
}

/// A request that could not be answered yet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Want {
    pub url: String,
    pub part: Part,
    /// The most bytes worth receiving.
    pub max: u64,
    /// Whether it is for a pointer, a manifest or a footer, not for columns.
    pub metadata: bool,
}

#[derive(Debug, Default)]
struct Object {
    len: u64,
    /// Received intervals by their start. They may touch or overlap.
    held: BTreeMap<u64, Bytes>,
}

impl Object {
    /// The bytes of `range`, when all of them are held.
    fn slice(&self, range: &Range<u64>) -> Option<Bytes> {
        let mut at = range.start;
        let mut pieces = Vec::new();
        while at < range.end {
            let (start, data) = self
                .held
                .range(..=at)
                .rev()
                .find(|(start, data)| **start + data.len() as u64 > at)?;
            let end = range.end.min(start + data.len() as u64);
            pieces.push(data.slice((at - start) as usize..(end - start) as usize));
            at = end;
        }
        if pieces.len() <= 1 {
            return Some(pieces.pop().unwrap_or_default());
        }
        let mut whole = BytesMut::with_capacity((range.end - range.start) as usize);
        pieces.iter().for_each(|p| whole.extend_from_slice(p));
        Some(whole.freeze())
    }
}

#[derive(Debug, Default)]
struct Held {
    whole: HashMap<String, Bytes>,
    objects: HashMap<String, Object>,
    /// Addresses that gave no file, with their status.
    refused: HashMap<String, u16>,
    wanted: Vec<Want>,
}

/// What has been fetched, and what is still wanted.
#[derive(Debug, Default)]
pub struct Supply(Mutex<Held>);

impl Supply {
    fn held(&self) -> std::sync::MutexGuard<'_, Held> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Take the requests that could not be answered since the last call.
    pub fn wanted(&self) -> Vec<Want> {
        std::mem::take(&mut self.held().wanted)
    }

    /// Hand over the reply to `want`.
    pub fn put(
        &self,
        want: &Want,
        status: u16,
        content_range: Option<&str>,
        body: Vec<u8>,
    ) -> io::Result<()> {
        let size = body.len() as u64;
        let mut held = self.held();
        let (start, len) = match (&want.part, status) {
            (Part::Whole, 200) => {
                held.whole.insert(want.url.clone(), body.into());
                return Ok(());
            }
            (_, 206) if want.part != Part::Whole => {
                let (first, last, len) = content_range
                    .and_then(parse_content_range)
                    .filter(|(first, last, len)| {
                        let asked = match &want.part {
                            Part::Range(r) => r.clone(),
                            Part::Tail(n) => len.saturating_sub(*n)..*len,
                            Part::Whole => return false,
                        };
                        *last < *len && asked == (*first..last + 1)
                    })
                    .ok_or_else(|| other(&want.url, "its Content-Range is not what was asked"))?;
                if last + 1 - first != size {
                    return Err(other(&want.url, "the reply broke off"));
                }
                (first, len)
            }
            // A server may send a file that is no longer than the tail whole.
            (Part::Tail(n), 200) if size <= *n => (0, size),
            (_, 200) => {
                return Err(other(
                    &want.url,
                    "the server does not honour HTTP Range requests, which this read needs",
                ))
            }
            _ => {
                held.refused.insert(want.url.clone(), status);
                return Ok(());
            }
        };
        let object = held.objects.entry(want.url.clone()).or_default();
        if !object.held.is_empty() && object.len != len {
            return Err(other(&want.url, "the source changed while it was read"));
        }
        object.len = len;
        if object.held.get(&start).is_none_or(|b| b.len() < body.len()) {
            object.held.insert(start, body.into());
        }
        Ok(())
    }

    /// The reply to `ask`, counted as the network's would be.
    pub(super) fn fetch(
        &self,
        ask: &Ask<'_>,
        traffic: &Traffic,
        class: Class,
    ) -> io::Result<Reply> {
        let part = Part::of(ask.range.as_deref())?;
        let mut held = self.held();
        let answer = match &part {
            Part::Whole => held.whole.get(ask.url).map(|b| (200, None, b.clone())),
            Part::Tail(_) | Part::Range(_) => held.objects.get(ask.url).and_then(|object| {
                let range = match &part {
                    Part::Range(r) => r.clone(),
                    Part::Tail(n) => object.len.saturating_sub(*n)..object.len,
                    Part::Whole => return None,
                };
                let body = object.slice(&range)?;
                if object.len == 0 {
                    return Some((416, Some("bytes */0".to_string()), body));
                }
                let header = format!("bytes {}-{}/{}", range.start, range.end - 1, object.len);
                Some((206, Some(header), body))
            }),
        };
        let refused = || Some((*held.refused.get(ask.url)?, None, Bytes::new()));
        let Some((status, content_range, body)) = answer.or_else(refused) else {
            let want = Want {
                url: ask.url.to_string(),
                part,
                max: ask.max_body,
                metadata: class != Class::Data,
            };
            if !held.wanted.contains(&want) {
                held.wanted.push(want);
            }
            return Err(io::Error::new(
                io::ErrorKind::WouldBlock,
                format!("{}: not fetched yet", shown(ask.url)),
            ));
        };
        drop(held);
        let size = body.len() as u64;
        if size > traffic.remaining() {
            return Err(Traffic::exceeded());
        }
        traffic.request(class);
        traffic.received(class, body.len());
        let truncated = size > ask.max_body;
        Ok(Reply {
            status,
            content_range,
            etag: None,
            cacheable: false,
            retry_after: None,
            content_length: Some(size),
            bucket_region: None,
            body,
            truncated,
        })
    }
}

fn other(url: &str, what: &str) -> io::Error {
    io::Error::other(format!("{}: {what}", shown(url)))
}

#[cfg(test)]
mod tests {
    use super::super::{budget::Budget, Reach};
    use super::*;
    use std::sync::Arc;

    const URL: &str = "https://d.example/a";

    fn budget(supply: &Arc<Supply>) -> Budget {
        Budget::supplied(None, Reach::Host, supply.clone())
    }

    /// The reply of a server that holds `file`.
    fn answer(supply: &Supply, file: &[u8]) -> Vec<Want> {
        let wanted = supply.wanted();
        for want in &wanted {
            let len = file.len() as u64;
            let r = match &want.part {
                Part::Whole => {
                    supply.put(want, 200, None, file.to_vec()).unwrap();
                    continue;
                }
                Part::Tail(n) => len.saturating_sub(*n)..len,
                Part::Range(r) => r.clone(),
            };
            let header = format!("bytes {}-{}/{len}", r.start, r.end - 1);
            let body = file[r.start as usize..r.end as usize].to_vec();
            supply.put(want, 206, Some(&header), body).unwrap();
        }
        wanted
    }

    #[test]
    fn a_read_says_what_it_needs_and_then_has_it() {
        let supply = Arc::new(Supply::default());
        let open = || budget(&supply).objects(vec![(URL.into(), 8), (format!("{URL}2"), 8)]);
        assert_eq!(open().unwrap_err().kind(), io::ErrorKind::WouldBlock);
        // Both files are asked for in one round.
        let file: Vec<u8> = (0..=255).cycle().take(4_000_000).collect();
        let wanted = answer(&supply, &file);
        assert_eq!(wanted.len(), 2);
        assert!(wanted.iter().all(|w| w.metadata && w.part == Part::Tail(8)));
        let reader = open().unwrap().remove(0);
        assert_eq!(reader.size(), 4_000_000);

        // Ranges far apart are two requests, again in one round.
        let ranges = [10..20, 2_000_000..2_000_010];
        assert!(reader.prefetch(&ranges).is_err());
        let wanted = answer(&supply, &file);
        assert_eq!(wanted.len(), 2);
        assert!(wanted.iter().all(|w| !w.metadata));
        reader.prefetch(&ranges).unwrap();
        assert!(supply.wanted().is_empty());
    }

    #[test]
    fn touching_pieces_answer_as_one_and_a_gap_does_not() {
        let mut object = Object {
            len: 10,
            ..Object::default()
        };
        object.held.insert(0, Bytes::from_static(b"0123"));
        object.held.insert(4, Bytes::from_static(b"45"));
        object.held.insert(7, Bytes::from_static(b"789"));
        assert_eq!(object.slice(&(2..6)).unwrap(), "2345");
        assert_eq!(object.slice(&(8..10)).unwrap(), "89");
        assert!(object.slice(&(5..8)).is_none());
    }

    #[test]
    fn a_missing_file_and_a_wrong_reply_are_told_apart() {
        let supply = Arc::new(Supply::default());
        assert!(budget(&supply).whole(URL, 9).is_err());
        let want = supply.wanted().remove(0);
        supply.put(&want, 404, None, b"no".to_vec()).unwrap();
        assert!(budget(&supply).whole(URL, 9).unwrap().is_none());

        let want = Want {
            url: URL.into(),
            part: Part::Range(4..8),
            max: 4,
            metadata: false,
        };
        let put = |status, range, body: &[u8]| supply.put(&want, status, range, body.to_vec());
        for (status, range, body) in [
            (200, None, &b"0123456789"[..]),
            (206, None, b"4567"),
            (206, Some("bytes 0-3/10"), b"0123"),
            (206, Some("bytes 4-7/10"), b"45"),
        ] {
            assert!(put(status, range, body).is_err(), "{status} {range:?}");
        }
        put(206, Some("bytes 4-7/10"), b"4567").unwrap();
        let e = put(206, Some("bytes 4-7/11"), b"4567").unwrap_err();
        assert!(e.to_string().contains("changed"), "{e}");
    }

    #[test]
    fn a_reply_over_a_limit_is_refused() {
        let supply = Arc::new(Supply::default());
        assert!(budget(&supply).whole(URL, 2).is_err());
        answer(&supply, b"12345");
        let e = budget(&supply).whole(URL, 2).unwrap_err();
        assert!(e.to_string().contains("larger"), "{e}");
        let e = Budget::supplied(Some(4), Reach::Host, supply.clone())
            .whole(URL, 9)
            .unwrap_err();
        assert_eq!(e.kind(), io::ErrorKind::FileTooLarge);
    }
}
