# Reuse verified GeoParquet ranges in native Relate

The native HTTP reader keeps short-lived ranges in memory by default. For
interrupted downloads, opt into a private disk cache shared by repeated
invocations. The CLI and MCP adapter inherit the same environment. Only
set this up on a machine where you control the cache directory.

```sh
export RELATE_GEO_RANGE_CACHE="$HOME/.cache/relate"
export RELATE_GEO_RANGE_CACHE_BYTES=67108864
relate run geo-import \
  s3://overturemaps-us-west-2/release/2026-11-18.0/theme=places/type=place/ \
  --label Place --bbox -122.70,45.50,-122.64,45.54 -d portland --json
```

This example makes public network requests. Pick a published release that's
still available, keep the release pinned when retrying, and follow
[Overture attribution requirements](https://docs.overturemaps.org/attribution/).
The [offline tests](../tests/e2e/tests/remote.rs) exercise the same path
with a local HTTP server and synthetic data.

## What a retry does

Reissue the same command after a disconnect. Every open fetches a fresh
suffix to check the object's length and strong ETag. An exact cached
interval can be reused only under the same URL, length and validator.
For remaining requests the reader sends `If-Range` when a strong ETag is
available. It checks the response status, Content-Range, byte count and
version before accepting a range. It rejects a changed version mid-read.
A small object that fits in the suffix is fetched in that single request.

The cache excludes listings, release indexes, redirected responses, URLs
with credentials, query strings or fragments, weak or absent ETags, and
responses marked `private`, `no-cache` or `no-store`. Only fixed request
headers may affect a cacheable representation. Entries contain a checksum
and the public data bytes. The filenames hash the URL and validator.
On corruption, truncation, lock contention or a storage failure, reads
can continue over the network.

For `geo-import --json`, compare `details.reader.reusedBytes` with
`details.reader.bytesFetched`. The latter counts response body bytes
consumed, including retries. The HTTP reader charges these bytes against
`--max-transfer-bytes` when supplied. Exact disk hits consume none of that
allowance. Import plans can still require a higher budget because they
estimate transfer before checking the cache. Listings and footer reads
still have a cost. A byte cache cannot tell which graph writes committed. Continue
from the last completed import window using the command's `nextOffset`
or printed continuation. Replay interrupted windows with stable keys.

Transient connection failures and HTTP 429, 500, 502, 503 and 504 get up
to three attempts. Numeric `Retry-After` delays up to 30 seconds are
honored. Longer delays and HTTP dates end the attempt so the caller can
retry later. To cancel, create the file named by `RELATE_GEO_CANCEL_FILE`.
The reader checks before each request and at least every 250 ms while
backing off. An active blocking network read can take until its timeout.

## Size and cleanup

`RELATE_GEO_RANGE_CACHE_BYTES` defaults to 64 MiB. The limit covers the
range files and their checksums. Oldest files are evicted first. An
oversized entry is skipped. The reader creates `relate-geo-ranges-v1`
under the directory you chose. On Unix that subdirectory must stay
private to your account. Keep it on a trusted local filesystem.

To disable reuse, unset `RELATE_GEO_RANGE_CACHE` or set the byte limit to
zero. To clear the cache, stop readers using it and delete just the
`relate-geo-ranges-v1` subdirectory. Clearing it leaves the graph and
continuation state unchanged. The [browser cache](../browser/README.md)
is managed independently in memory.
