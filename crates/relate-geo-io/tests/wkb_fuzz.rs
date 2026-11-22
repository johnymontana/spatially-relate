//! WKB decoding is fed untrusted bytes (review F-40): whatever arrives,
//! it must not panic and must not allocate out of proportion to the
//! input. This test binary installs a counting allocator to check the
//! second claim, which is why it is its own integration test.

#![cfg(any(feature = "geopackage", feature = "geoparquet"))]

use proptest::prelude::*;
use relate_geo_io::wkb::parse_wkb;
use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;

/// Counts the bytes requested on the current thread (cumulative, so a
/// burst that is freed again still counts).
struct Counting;

thread_local! {
    static REQUESTED: Cell<usize> = const { Cell::new(0) };
}

unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let _ = REQUESTED.try_with(|r| r.set(r.get().saturating_add(layout.size())));
        unsafe { System.alloc(layout) }
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        unsafe { System.dealloc(ptr, layout) }
    }
    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        let _ = REQUESTED.try_with(|r| r.set(r.get().saturating_add(new_size)));
        unsafe { System.realloc(ptr, layout, new_size) }
    }
}

#[global_allocator]
static ALLOC: Counting = Counting;

/// Bytes requested from the allocator while `f` runs on this thread.
fn requested_by<T>(f: impl FnOnce() -> T) -> (T, usize) {
    let before = REQUESTED.with(Cell::get);
    let out = f();
    (out, REQUESTED.with(Cell::get) - before)
}

/// The most the decoder may request for `len` input bytes: a small
/// multiple (a geometry's in-memory form is a few times its WKB) plus
/// room for an error message.
fn budget(len: usize) -> usize {
    64 * len + 4096
}

fn check(bytes: &[u8]) {
    let (result, requested) = requested_by(|| parse_wkb(bytes).map(drop));
    drop(result);
    assert!(
        requested <= budget(bytes.len()),
        "{} input bytes made the decoder request {requested} bytes",
        bytes.len()
    );
}

/// Byte soup that looks like WKB often enough to get past the header:
/// a byte order, a plausible type word (with EWKB flags and ISO offsets),
/// then arbitrary bytes that will be read as counts and coordinates.
fn wkb_like() -> impl Strategy<Value = Vec<u8>> {
    (
        any::<bool>(),
        0u32..8,
        prop::sample::select(vec![0u32, 1000, 2000, 3000]),
        prop::sample::select(vec![
            0u32,
            0x2000_0000,
            0x8000_0000,
            0xC000_0000,
            0xE000_0000,
        ]),
        prop::collection::vec(any::<u8>(), 0..256),
    )
        .prop_map(|(little, base, iso, flags, tail)| {
            let word = (base + iso) | flags;
            let mut b = vec![u8::from(little)];
            b.extend(if little {
                word.to_le_bytes()
            } else {
                word.to_be_bytes()
            });
            b.extend(tail);
            b
        })
}

/// Deeply nested collections with huge member counts.
fn nested() -> impl Strategy<Value = Vec<u8>> {
    (
        1usize..200,
        any::<u32>(),
        prop::collection::vec(any::<u8>(), 0..64),
    )
        .prop_map(|(levels, count, tail)| {
            let mut b = Vec::new();
            for _ in 0..levels {
                b.push(1u8);
                b.extend(7u32.to_le_bytes());
                b.extend(count.to_le_bytes());
            }
            b.extend(tail);
            b
        })
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(4000))]

    #[test]
    fn arbitrary_bytes_never_panic_or_overallocate(bytes in prop::collection::vec(any::<u8>(), 0..512)) {
        check(&bytes);
    }

    #[test]
    fn wkb_shaped_bytes_never_panic_or_overallocate(bytes in wkb_like()) {
        check(&bytes);
    }

    #[test]
    fn nested_collections_never_panic_or_overallocate(bytes in nested()) {
        check(&bytes);
    }
}

/// The hand-made blobs from `fixtures/adversarial/README.md`.
#[test]
fn the_adversarial_blobs() {
    fn hex(s: &str) -> Vec<u8> {
        let s: String = s.chars().filter(|c| !c.is_whitespace()).collect();
        (0..s.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap())
            .collect()
    }
    // Oversized counts: a few bytes that claim billions of items.
    for blob in [
        "01 02000000 FFFFFFFF",
        "01 03000000 FFFFFFFF",
        "01 04000000 FFFFFFFF",
        "01 06000000 FFFFFF7F",
        "01 07000000 FFFFFFFF",
        "00 00000002 7FFFFFFF",
        "01 03000000 01000000 FFFFFFFF 0000000000000000",
    ] {
        let bytes = hex(blob);
        let (result, requested) = requested_by(|| parse_wkb(&bytes).map(drop));
        assert!(result.is_err(), "{blob} must be refused");
        assert!(
            requested <= budget(bytes.len()),
            "{blob}: {requested} bytes"
        );
    }
    // Truncated: a point missing its last byte; a line cut mid-coordinate.
    for blob in [
        "01 01000000 000000000000F03F 00000000000000",
        "01 02000000 02000000 0000000000000000 0000000000000000 000000000000F03F",
        "01",
        "",
    ] {
        assert!(parse_wkb(&hex(blob)).is_err(), "{blob} must be refused");
    }
    // And one that is fine: EWKB POINT with SRID 4326.
    assert!(parse_wkb(&hex("0101000020E61000000000000000A05EC00000000000C04640")).is_ok());
}
