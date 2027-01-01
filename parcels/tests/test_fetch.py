"""Probe and fetch against a server of this process. Nothing here leaves the machine."""

import email.utils
import json
import os
import re
import threading
import time
import urllib.parse
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

import pytest

from parcels.pipeline.conform import conform
from parcels.pipeline.fetch import Client, Response, fetch, probe, urllib_transport
from parcels.pipeline.record import load
from parcels.pipeline.run import run
from parcels.pipeline.state import inputs_of, read_state
from parcels.pipeline.work import PipelineError, read_json
from parcels.tests.pipeline import (
    BLOCKS,
    FIXTURES,
    LICENSE,
    RECORD,
    TABLE,
    conformed,
    record,
)

OLD = email.utils.formatdate(time.time() - 86_400, usegmt=True)


class Server(ThreadingHTTPServer):
    """Serves `files` with validators and ranges, and one ArcGIS layer. Keeps a log."""

    daemon_threads = True

    def __init__(self):
        super().__init__(("127.0.0.1", 0), Handler)
        self.files, self.log, self.cuts, self.busy = {}, [], [], 0
        self.head, self.layer = True, None
        self.redirects, self.head_status = {}, {}
        self.url = f"http://127.0.0.1:{self.server_port}"


class Handler(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def log_message(self, *_):
        pass

    def answer(self, status, body=b"", headers=None, cut=None):
        self.send_response(status)
        for k, v in {"Content-Length": str(len(body)), **(headers or {})}.items():
            self.send_header(k, v)
        self.end_headers()
        if self.command != "HEAD":
            self.wfile.write(body if cut is None else body[:cut])
        if cut is not None:
            self.wfile.flush()
            self.connection.close()
            self.close_connection = True

    def do_HEAD(self):
        self.do_GET()

    def do_GET(self):
        s, asked = self.server, self.headers
        s.log.append((self.command, self.path, dict(asked)))
        if s.busy:
            s.busy -= 1
            return self.answer(503, b"busy", {"Retry-After": "7"})
        url = urllib.parse.urlparse(self.path)
        if url.path in s.redirects:
            return self.answer(302, headers=s.redirects[url.path])
        if self.command == "HEAD" and url.path in s.head_status:
            return self.answer(s.head_status[url.path])
        if s.layer and url.path.startswith("/layer"):
            query = dict(urllib.parse.parse_qsl(url.query))
            return self.answer(200, json.dumps(s.layer(url.path, query)).encode())
        if url.path not in s.files:
            return self.answer(404)
        if self.command == "HEAD" and not s.head:
            return self.answer(405)
        body, tag = s.files[url.path]
        headers = {"Last-Modified": OLD} | ({"ETag": tag} if tag else {})
        if tag and asked.get("If-None-Match") == tag or not tag and asked.get("If-Modified-Since"):
            return self.answer(304, headers=headers)
        cut = s.cuts.pop(0) if s.cuts and self.command == "GET" else None
        span = re.fullmatch(r"bytes=(\d+)-(\d*)", asked.get("Range", ""))
        if span and asked.get("If-Range", tag or OLD) == (tag or OLD):
            start = int(span[1])
            end = int(span[2]) + 1 if span[2] else len(body)
            headers["Content-Range"] = f"bytes {start}-{end - 1}/{len(body)}"
            return self.answer(206, body[start:end], headers, cut)
        return self.answer(200, body, headers, cut)


@pytest.fixture
def server():
    s = Server()
    thread = threading.Thread(target=s.serve_forever, daemon=True)
    thread.start()
    yield s
    s.shutdown()
    s.server_close()


@pytest.fixture
def slept():
    return []


@pytest.fixture
def client(slept):
    def only_here(method, url, headers):
        assert urllib.parse.urlparse(url).hostname == "127.0.0.1"
        return urllib_transport(method, url, headers)

    return Client(only_here, delay=0.5, sleep=slept.append)


def remote(tmp_path, server, url="/parcels.gpkg", protocol="http", format="gpkg", **access):
    return record(
        tmp_path,
        "us-zz-test",
        server.url + url,
        format,
        {"srs": "EPSG:3071", "parcel_id": "PARCELID"},
        access={"protocol": protocol, **access},
    )


BODY = (FIXTURES / "raw/parcels.gpkg").read_bytes()


def test_an_unchanged_file_costs_one_conditional_request(work, tmp_path, server, client):
    server.files["/parcels.gpkg"] = (BODY, '"v1"')
    path = remote(tmp_path, server)
    assert probe(path, work, client).detail["changed"] is True  # never fetched
    assert fetch(path, work, client).counts["downloaded"] == 1
    assert work.path("raw/us-zz-test/data.gpkg").read_bytes() == BODY
    state = work.path("raw/us-zz-test/state.json")
    state.write_text(state.read_text().replace(read_json(state)["retrieved"], "2026-01-01"))

    report = probe(path, work, client)
    assert (report.detail["reachable"], report.detail["changed"]) == (True, False)
    assert server.log[-1][0] == "HEAD"
    report = fetch(path, work, client)
    assert report.counts["unchanged"] == 1 and report.detail["changed"] is False
    assert server.log[-1][2]["If-None-Match"] == '"v1"'
    # The date stays that of the download.
    conform(path, work)
    assert {str(r["retrieved"]) for r in conformed(work).values()} == {"2026-01-01"}

    server.files["/parcels.gpkg"] = (BODY + b"x", '"v2"')
    assert probe(path, work, client).detail["changed"] is True
    assert fetch(path, work, client).counts["downloaded"] == 1
    assert work.path("raw/us-zz-test/data.gpkg").stat().st_size == len(BODY) + 1


def test_last_modified_and_a_server_without_head(work, tmp_path, server, client):
    server.files["/parcels.gpkg"], server.head = (BODY, None), False
    path = remote(tmp_path, server)
    fetch(path, work, client)
    assert probe(path, work, client).detail["changed"] is False
    assert server.log[-1][2]["Range"] == "bytes=0-0"
    assert fetch(path, work, client).counts["unchanged"] == 1


def test_session_cookies_follow_a_redirect_and_stay_in_memory(work, tmp_path, server):
    cookie = "parcel_session=synthetic"
    server.redirects["/start"] = {"Location": "/data", "Set-Cookie": f"{cookie}; Path=/"}
    server.files["/data"] = (BODY, '"v1"')
    path = remote(tmp_path, server, "/start")
    client = Client(delay=0)
    assert probe(path, work, client).detail["reachable"]
    fetch(path, work, client)
    probe(remote(tmp_path, server, "/data"), work, Client(delay=0))
    assert [(verb, target, h.get("Cookie")) for verb, target, h in server.log] == [
        ("HEAD", "/start", None),
        ("HEAD", "/data", cookie),
        ("GET", "/start", cookie),
        ("GET", "/data", cookie),
        ("HEAD", "/data", None),
    ]
    assert all(cookie not in file.read_text() for file in work.root.rglob("*.json"))


def test_probe_uses_one_byte_for_a_missing_head(work, tmp_path, server, client, slept):
    server.files["/parcels.gpkg"] = (BODY, '"v1"')
    server.head_status["/parcels.gpkg"] = 404
    report = probe(remote(tmp_path, server), work, client)
    assert report.detail["reachable"] and report.detail["files"][0]["bytes"] == len(BODY)
    assert [e[0] for e in server.log] == ["HEAD", "GET"]
    assert server.log[-1][2]["Range"] == "bytes=0-0"
    assert slept == [0.5, 0.5]


@pytest.mark.parametrize("status", [401, 403])
def test_a_refusal_stops_the_probe(work, tmp_path, server, client, status):
    server.head_status["/roll-2025"] = status
    path = remote(tmp_path, server, "/roll-{year}", year=2025)
    report = probe(path, work, client)
    assert not report.detail["reachable"] and not report.detail["nextVintage"]["reachable"]
    assert [(method, path) for method, path, _ in server.log] == [("HEAD", "/roll-2025")]


def test_probe_discovers_the_next_vintage_without_using_it(work, tmp_path, server, client):
    path = remote(tmp_path, server, "/roll-{year}", year=2025)
    server.files["/roll-2025"] = (BODY, '"v1"')
    fetch(path, work, client)
    report = probe(path, work, client)
    assert report.detail["reachable"] and report.detail["changed"] is False
    assert not report.detail["nextVintage"]["reachable"] and not report.warnings
    server.files["/roll-2026"] = (BODY + b"x", '"v2"')
    report = probe(path, work, client)
    later = report.detail["nextVintage"]
    assert later["year"] == 2026 and later["reachable"] and later["files"][0]["etag"] == '"v2"'
    assert report.detail["changed"] is False
    assert fetch(path, work, client).counts["unchanged"] == 1
    assert server.log[-1][1] == "/roll-2025"
    assert work.path("raw/us-zz-test/data.gpkg").read_bytes() == BODY
    del server.files["/roll-2025"]
    report = probe(path, work, client)
    assert not report.detail["reachable"] and report.detail["nextVintage"]["reachable"]


def test_probe_requires_every_dated_part(work, tmp_path, server, client):
    parts = {"99001": {"part": "a-{year}", "srs": "EPSG:4326"}, "99002": "b-{year}"}
    path = remote(tmp_path, server, "/{part}", year=2025, parts=parts)
    for name in ("/a-2025", "/b-2025", "/a-2026"):
        server.files[name] = (BODY, None)
    report = probe(path, work, client)
    assert report.detail["reachable"]
    later = report.detail["nextVintage"]
    assert not later["reachable"]
    assert [(f["part"], f["reachable"]) for f in later["files"]] == [
        ("99001", True),
        ("99002", False),
    ]


@pytest.mark.parametrize("links", [True, False])
def test_sources_share_a_download_but_keep_their_own_state(
    work, tmp_path, server, client, monkeypatch, links
):
    if not links:

        def unsupported(*_):
            raise OSError("no hard links")

        monkeypatch.setattr(os, "link", unsupported)
    server.files["/parcels.gpkg"] = (BODY, '"v1"')
    first = load(remote(tmp_path, server))
    other = load(
        record(
            tmp_path,
            "us-zz-roll",
            server.url + "/parcels.gpkg",
            "gpkg",
            {"use_code": "USE"},
            access={"protocol": "http"},
            joins=first.id,
            join_key={"table": "ID", "geometry": "PARCELID"},
        )
    )
    fetch(first, work, client)
    shared = fetch(other, work, client)
    assert len(server.log) == 1 and shared.counts["shared"] == 1
    assert shared.detail["changed"] and shared.counts["downloaded"] == 0
    assert read_state(first, work)["id"] == first.id
    assert read_state(other, work)["id"] == other.id
    a = inputs_of(first, work).files[0][1]
    b = inputs_of(other, work).files[0][1]
    assert a != b and a.read_bytes() == b.read_bytes() == BODY
    assert a.samefile(b) is links
    server.files["/parcels.gpkg"] = (BODY + b"x", '"v2"')
    assert fetch(first, work, client).counts["downloaded"] == 1
    assert b.read_bytes() == BODY and a.read_bytes() == BODY + b"x"
    assert fetch(other, work, client).counts["shared"] == 1
    assert b.read_bytes() == BODY + b"x" and len(server.log) == 2
    assert fetch(first, work, client).counts["unchanged"] == 1
    assert fetch(other, work, client).detail["changed"] is False
    assert len(server.log) == 3


@pytest.mark.parametrize("tag", ['"v1"', None])
def test_an_interrupted_download_goes_on(work, tmp_path, server, client, tag):
    server.files["/parcels.gpkg"], server.cuts = (BODY, tag), [40_000, 10_000]
    report = fetch(remote(tmp_path, server), work, client)
    assert report.counts["resumed"] == 2 and "cut off" in report.warnings[0]
    assert [e[2].get("Range") for e in server.log] == [None, "bytes=40000-", "bytes=50000-"]
    assert work.path("raw/us-zz-test/data.gpkg").read_bytes() == BODY
    assert not list(work.path("raw/us-zz-test").glob("*.partial*"))


def test_a_later_run_goes_on_unless_the_file_changed(work, tmp_path, server, client):
    server.files["/parcels.gpkg"], server.cuts = (BODY, '"v1"'), [30_000]
    path = remote(tmp_path, server)
    client.retries = 0
    with pytest.raises(PipelineError, match="did not finish"):
        fetch(path, work, client)
    assert fetch(path, work, client).counts["resumed"] == 1
    assert work.path("raw/us-zz-test/data.gpkg").read_bytes() == BODY

    server.files["/parcels.gpkg"], server.cuts = (BODY + b"2", '"v2"'), [30_000]
    with pytest.raises(PipelineError):
        fetch(path, work, client)
    server.files["/parcels.gpkg"] = (b"3" + BODY, '"v3"')
    assert fetch(path, work, client).counts["resumed"] == 0
    assert work.path("raw/us-zz-test/data.gpkg").read_bytes() == b"3" + BODY


def test_a_weak_tag_does_not_join_two_halves(work, tmp_path, server, client):
    server.files["/parcels.gpkg"], server.cuts = (BODY, 'W/"v1"'), [30_000]
    assert fetch(remote(tmp_path, server), work, client).counts["resumed"] == 0
    assert work.path("raw/us-zz-test/data.gpkg").read_bytes() == BODY


def test_errors_wait_and_then_say_what_happened(work, tmp_path, server, client, slept):
    server.files["/parcels.gpkg"], server.busy = (BODY, '"v1"'), 2
    path = remote(tmp_path, server)
    fetch(path, work, client)
    assert slept == [7.0, 7.0, 0.5]
    gone = remote(tmp_path, server, "/gone.gpkg")
    report = probe(gone, work, client)
    assert (report.detail["reachable"], report.counts["unreachable"]) == (False, 1)
    with pytest.raises(PipelineError, match="answered 404"):
        fetch(gone, work, client)

    path = remote(tmp_path, server)

    def dead(*_):
        raise ConnectionRefusedError("refused")

    with pytest.raises(PipelineError, match="cannot be reached"):
        fetch(path, work, Client(dead, sleep=slept.append))
    assert slept[-4:] == [1.0, 2.0, 4.0, 8.0]
    # A failed fetch leaves the last good one usable.
    assert conform(path, work).counts["parcels"]


def test_conform_needs_a_fetch_of_the_same_url(work, tmp_path, server, client):
    with pytest.raises(PipelineError, match="run fetch"):
        conform(remote(tmp_path, server), work)


# --- ArcGIS ----------------------------------------------------------------------------------


class ArcGIS:
    """A layer of `rows` points that answers at most `limit` at a time."""

    def __init__(self, rows, limit=10, edited=1_700_000_000_000):
        self.rows, self.limit, self.edited, self.queries = rows, limit, edited, []
        self.fail_after = None

    def __call__(self, path, query):
        if not path.endswith("/query"):
            return {
                "type": "Feature Layer",
                "geometryType": "esriGeometryPoint",
                "maxRecordCount": self.limit,
                "objectIdField": "OID",
                "editingInfo": {"lastEditDate": self.edited},
            }
        if query.get("returnCountOnly"):
            return {"count": self.rows}
        self.queries.append(query)
        if self.fail_after is not None and len(self.queries) > self.fail_after:
            return {"error": {"code": 400, "message": "Unable to complete operation."}}
        after = re.search(r"OID > (\d+)", query["where"])
        start = int(after[1]) if after else 0
        take = min(self.limit, int(query["resultRecordCount"]))
        ids = range(start + 1, min(self.rows, start + take) + 1)
        return {
            "objectIdFieldName": "OID",
            "geometryType": "esriGeometryPoint",
            "spatialReference": {"wkid": int(query.get("outSR", 4326))},
            "fields": [
                {"name": "OID", "type": "esriFieldTypeOID"},
                {"name": "PARCELID", "type": "esriFieldTypeString"},
                {"name": "SOLD", "type": "esriFieldTypeDate"},
            ],
            "features": [
                {
                    "attributes": {"OID": i, "PARCELID": f"P{i:03}", "SOLD": 1_700_006_400_000},
                    "geometry": {"x": 760_000.0 + i, "y": 290_000.0},
                }
                for i in ids
            ],
            "exceededTransferLimit": start + take < self.rows,
        }


def esri(tmp_path, server, **more):
    path = remote(tmp_path, server, "/layer/0", "esri", "esri-json", **more)
    value = json.loads(path.read_text())
    value["conform"]["last_sale_date"] = "SOLD"
    path.write_text(json.dumps(value))
    return path


def test_a_layer_is_paged_politely_and_resumed(work, tmp_path, server, client, slept):
    layer = server.layer = ArcGIS(25)
    path = esri(tmp_path, server, where="KIND = 'x'")
    layer.fail_after = 2
    with pytest.raises(PipelineError, match="Unable to complete"):
        fetch(path, work, client)
    layer.fail_after = None
    report = fetch(path, work, client)
    assert (report.counts["rows"], report.counts["resumed"]) == (25, 1)
    assert [q["where"] for q in layer.queries] == [
        "KIND = 'x'",
        "(KIND = 'x') AND OID > 10",
        "(KIND = 'x') AND OID > 20",
        "(KIND = 'x') AND OID > 20",
    ]
    assert {(q["outSR"], q["resultRecordCount"]) for q in layer.queries} == {("3071", "10")}
    assert len(slept) == len(server.log) and set(slept) == {0.5}

    counts = conform(path, work).counts
    assert (counts["features"], counts["parcels"]) == (25, 25)
    assert str(conformed(work)["us/99001/P025"]["last_sale_date"]) == "2023-11-15"

    assert probe(path, work, client).detail["changed"] is False
    asked = len(layer.queries)
    assert fetch(path, work, client).counts["unchanged"] == 1 and len(layer.queries) == asked
    layer.edited += 1
    assert probe(path, work, client).detail["changed"] is True
    assert fetch(path, work, client).counts["downloaded"] == 1


def test_layer_requests_follow_the_part_srs_and_filter(work, tmp_path, server, client):
    layer = server.layer = ArcGIS(1)
    parts = {"99001": {"part": "a", "srs": "EPSG:4326"}, "99002": "b"}

    def source(**options):
        return remote(
            tmp_path, server, "/layer/{part}", "esri", "esri-json", parts=parts, **options
        )

    assert fetch(source(), work, client).counts["downloaded"] == 2
    assert [q["outSR"] for q in layer.queries] == ["4326", "3071"]
    parts["99001"]["srs"] = "EPSG:3857"
    assert probe(source(), work, client).detail["changed"] is True
    assert fetch(source(), work, client).counts["downloaded"] == 1
    assert layer.queries[-1]["outSR"] == "3857"
    path = source(where="KIND = 'x'")
    assert probe(path, work, client).detail["changed"] is True
    assert fetch(path, work, client).counts["downloaded"] == 2


def test_a_layer_that_loses_rows_is_refused(work, tmp_path, server, client):
    layer = server.layer = ArcGIS(25)
    honest = layer.__call__
    server.layer = lambda path, query: (
        honest(path, query) | {"count": 99} if query.get("returnCountOnly") else honest(path, query)
    )
    with pytest.raises(PipelineError, match="counts 99 rows and gave 25"):
        fetch(esri(tmp_path, server), work, client)


def test_a_table_without_geometry_joins_from_a_service(work, tmp_path, server, client):
    layer = ArcGIS(12)

    def table(path, query):
        value = layer(path, query)
        value.pop("geometryType", None)
        value["features"] = [{"attributes": f["attributes"]} for f in value.get("features", ())]
        return value

    server.layer = table
    (tmp_path / "p.csv").write_text("ID,X,Y\nP001,-87,43\nP099,-87,43\n")
    path = record(
        tmp_path,
        "us-zz-test",
        "p.csv",
        "csv",
        {"srs": "EPSG:4326", "parcel_id": "ID"},
        access={"geometry": {"x": "X", "y": "Y"}},
    )
    roll = record(
        tmp_path,
        "us-zz-roll",
        server.url + "/layer/1",
        "esri-json",
        {"use_code": "PARCELID"},
        access={"protocol": "esri"},
        joins="us-zz-test",
        join_key={"table": "PARCELID", "geometry": "ID"},
    )
    fetch(roll, work, client)
    assert "outSR" not in layer.queries[0]
    counts = conform(path, work).counts
    assert (counts["tableRows"], counts["tableRowsUnmatched"]) == (12, 11)
    assert conformed(work)["us/99001/P001"]["use_code"] == "P001"


# --- run -------------------------------------------------------------------------------------


def test_run_over_http(work, tmp_path, server, client):
    server.files["/raw/parcels.gpkg"] = (BODY, '"a"')
    server.files["/raw/tax-roll.csv"] = ((FIXTURES / "raw/tax-roll.csv").read_bytes(), '"b"')
    for source in (RECORD, TABLE):
        value = json.loads(source.read_text())
        value["access"]["url"] = f"{server.url}/raw/{value['access']['url'].rpartition('/')[2]}"
        value["access"]["protocol"] = "http"
        (tmp_path / source.name).write_text(json.dumps(value))
    report = run(tmp_path / RECORD.name, work, blocks=BLOCKS, client=client)
    assert report.detail["ok"] and report.counts["parcels"] == 12
    again = run(tmp_path / RECORD.name, work, blocks=BLOCKS, client=client)
    assert again.detail["stages"]["fetch us-zz-raw-parcels"]["counts"]["unchanged"] == 1
    assert LICENSE["class"] == "open"


def test_the_transport_can_be_replaced(work, tmp_path, server):
    import io

    seen = []

    def transport(method, url, headers):
        seen.append((method, headers["User-Agent"]))
        return Response(200, {"etag": '"x"', "content-length": "3"}, io.BytesIO(b"abc"))

    fetch(remote(tmp_path, server), work, Client(transport, sleep=lambda _: None))
    assert seen == [("GET", "spatially-relate-parcels/0.1")] and not server.log
