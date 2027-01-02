"""Synthetic HTTP replies only. No provider access or customer data."""

import hashlib
import io
import json
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch
from urllib.error import HTTPError

from . import transfer as t

URL = t.USGS + "Elevation/example.tif"
NAIP = t.IMAGERY[0] + "test.tif"
CONTENT = b"abcdefghijklmn"


class Reply(io.BytesIO):
    def __init__(self, value=b"", status=200, **headers):
        super().__init__(value)
        self.status = status
        self.headers = headers


class TransferTests(unittest.TestCase):
    def setUp(self):
        work = tempfile.TemporaryDirectory()
        self.addCleanup(work.cleanup)
        self.path = Path(work.name) / "window"
        self.tag = '"revision-1"'
        self.requests = []
        self.interrupt = False
        self.open = self.enterContext(patch.object(t, "build_opener")).return_value.open
        self.open.side_effect = self.reply
        self.enterContext(patch.object(t, "CHUNK", 4))

    def reply(self, req, timeout):
        if req.full_url.startswith(t.SIGN):
            return Reply(json.dumps({"href": NAIP + "?sig=temporary-value"}).encode())
        if req.method == "HEAD":
            return Reply(ETag=self.tag, **{"Content-Length": str(len(CONTENT))})
        self.assertEqual(req.get_header("If-match"), self.tag)
        offsets = req.get_header("Range").removeprefix("bytes=")
        self.requests.append(offsets)
        if self.interrupt and len(self.requests) == 2:
            raise OSError("secret URL " + req.full_url)
        a, b = map(int, offsets.split("-"))
        return Reply(CONTENT[a:b+1], 206, ETag=self.tag, **{
            "Content-Range": f"bytes {offsets}/{len(CONTENT)}", "Content-Length": str(b-a+1)
        })

    def test_invalid_urls_and_over_budget_requests_make_no_connections(self):
        for url in (URL.replace("https:", "http:"), NAIP + "?sig=x", NAIP + "#data",
                    NAIP + "/../test", t.USGS + "%2E%2E/a", "https://example.org/file",
                    "https://naipeuwest.blob.core.windows.net.example.org/naip/test"):
            with self.assertRaises(t.TransferError):
                t.headers(url)
        for start, length in [(-1, 4), (0, 0), (0, 6), (3, 1.5)]:
            with self.assertRaises(t.TransferError):
                t.fetch_range(URL, self.path, start=start, length=length, max_bytes=5)
        self.open.assert_not_called()

    def test_bounded_resume_under_matching_validator_and_no_cached_signature(self):
        self.interrupt = True
        with self.assertRaises(t.TransferError) as failure:
            t.fetch_range(NAIP, self.path, start=2, length=9)
        self.assertNotIn("temporary-value", str(failure.exception))
        self.assertFalse(self.path.exists())
        for path in self.path.parent.iterdir():
            self.assertNotIn(b"temporary-value", path.read_bytes())
        receipt = t.fetch_range(NAIP, self.path, start=2, length=9, etag="revision-1")
        self.assertEqual(self.requests, ["2-5", "6-9", "6-9", "10-10"])
        self.assertEqual(self.path.read_bytes(), CONTENT[2:11])
        self.assertEqual(receipt, dict(url=NAIP, size=14, etag=self.tag, start=2, length=9,
                                       sha256=hashlib.sha256(CONTENT[2:11]).hexdigest()))

    def test_new_revision_quarantines_partial_and_keeps_previous_output(self):
        self.path.write_bytes(b"previous")
        self.interrupt = True
        with self.assertRaises(t.TransferError):
            t.fetch_range(URL, self.path, start=0, length=8)
        self.tag = '"revision-2"'
        with self.assertRaises(t.TransferError):
            t.fetch_range(URL, self.path, start=0, length=8, etag='"revision-1"')
        self.assertEqual(self.path.read_bytes(), b"previous")
        self.assertEqual(self.path.with_suffix(".part.quarantine").read_bytes(), b"abcd")
        t.fetch_range(URL, self.path, start=0, length=8, etag=self.tag)
        self.assertEqual(self.requests, ["0-3", "4-7", "0-3", "4-7"])

    def test_corrupt_prefix_is_never_appended_to(self):
        self.interrupt = True
        with self.assertRaises(t.TransferError):
            t.fetch_range(URL, self.path, start=0, length=8)
        self.path.with_suffix(".part").write_bytes(b"xxxx")
        t.fetch_range(URL, self.path, start=0, length=8)
        self.assertEqual(self.path.read_bytes(), b"abcdefgh")
        self.assertEqual(self.requests[-2:], ["0-3", "4-7"])

    def test_server_must_honor_range_and_validator(self):
        for reply in [Reply(CONTENT), Reply(b"xyz", 206, ETag=self.tag),
                      HTTPError(URL, 412, "stale", {}, io.BytesIO()),
                      Reply(b"a", 206, ETag=self.tag, **{"Content-Range": "bytes 0-3/14",
                                                        "Content-Length": "4"})]:
            self.open.side_effect = [Reply(ETag=self.tag, **{"Content-Length": "14"}), reply]
            with self.assertRaises(t.TransferError):
                t.fetch_range(URL, self.path, start=0, length=4)
            self.assertFalse(self.path.exists())

    def test_missing_or_weak_metadata_is_unknown(self):
        self.open.side_effect = [Reply(ETag='W/"weak"'), Reply()]
        self.assertEqual(t.headers(URL), (None, None))
        with self.assertRaises(t.TransferError):
            t.fetch_range(URL, self.path, start=1, length=2)

    def test_signer_cannot_change_the_object_or_leak_its_response(self):
        for payload in (b'{"href":"https://example.org/other?sig=secret"}', b"secret"):
            self.open.side_effect = [Reply(payload)]
            with self.assertRaises(t.TransferError) as failure:
                t.signed(NAIP)
            self.assertNotIn("secret", str(failure.exception))
