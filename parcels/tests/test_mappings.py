"""Additional record forms exercised with synthetic local files."""

import datetime
import json
import subprocess

import pytest

from parcels.pipeline.__main__ import parser
from parcels.pipeline.conform import conform
from parcels.pipeline.record import load
from parcels.pipeline.work import PipelineError
from parcels.tests.pipeline import conformed, lot, record, source, table


def test_fields_and_dates(work, tmp_path):
    rows = [
        ({"Pid": pid, "Pin": pin, "A": a, "B": b, "E": e, "D": d, "Y": y}, lot(i))
        for i, (pid, pin, a, b, e, d, y) in enumerate(
            [
                ("001", "005", "1.5", "2", None, "3/4/26", "26"),
                ("-", "002", None, "3", None, "3/4/27", "27"),
                (None, "003", "x", "1", None, "1900-03-04", "2000"),
                ("004", None, None, None, None, "2023-04-01", None),
                ("005", None, None, None, "ROAD", None, None),
                ("006", None, None, None, "water", None, None),
            ]
        )
    ]
    p = source(
        tmp_path,
        rows,
        {
            "parcel_id": {"fallback": ["PID", "PIN"], "nulls": ["-"]},
            "improvement_value": {"sum": ["a", "B"], "kind": "assessed"},
            "last_sale_date": {
                "field": "d",
                "formats": ["%m/%d/%y", "%Y-%m-%d"],
                "pivot": 26,
                "null_years": [1900],
            },
            "year_built": {"field": "Y", "pivot": 26},
        },
        access={"ignore_case": True},
        non_parcel=[
            {"field": ["a", "e"], "values": ["ROAD"]},
            {"field": "e", "pattern": "(?i)water"},
        ],
    )
    report = conform(p, work)
    assert report.counts["nonParcels"] == 2
    rows = conformed(work)
    assert [
        (r["improvement_value"], r["last_sale_date"], r["year_built"])
        for _, r in sorted(rows.items())
    ] == [
        (3.5, datetime.date(2026, 3, 4), 2026),
        (3, datetime.date(1927, 3, 4), 1927),
        (None, None, 2000),
        (None, datetime.date(2023, 4, 1), None),
    ]
    assert rows["us/99001/002"]["parcel_id"] == "002"


def test_part_overrides(work, tmp_path):
    for part in ("a", "b"):
        source(tmp_path / "files", [({"ID": "01", "ALT": "ABC"}, lot(1))])
        (tmp_path / "files/features.gpkg").rename(tmp_path / f"{part}.gpkg")
    p = record(
        tmp_path,
        "us-zz-test",
        "{part}.gpkg",
        "gpkg",
        {"parcel_id": "ID", "srs": "EPSG:4326"},
        access={"parts": {"99001": "a", "99003": {"part": "b", "srs": "EPSG:4326"}}},
    )
    (tmp_path / "a.csv").write_text("ID,USE\n01,x\n")
    (tmp_path / "b.csv").write_text("ALTKEY,USE\nABC,y\n")
    record(
        tmp_path,
        "us-zz-roll",
        "{part}.csv",
        "csv",
        {"use_code": "USE"},
        joins="us-zz-test",
        join_key={"table": "ID", "geometry": "ID"},
        access={
            "parts": {
                "99001": "a",
                "99003": {"part": "b", "join_key": {"table": "ALTKEY", "geometry": "ALT"}},
            }
        },
    )
    conform(p, work)
    got = conformed(work)
    assert [got[k]["use_code"] for k in sorted(got)] == ["x", "y"]
    data = load(p).data
    data["access"]["parts"]["99003"]["srs"] = "EPSG:3857"
    p.write_text(json.dumps(data))
    with pytest.raises(PipelineError, match="4326.*3857"):
        conform(p, work)


def test_links_headers_and_table_counts(work, tmp_path):
    p = source(tmp_path, [({"ID": str(i)}, lot(i)) for i in range(1, 5)])
    bridge = table(
        tmp_path,
        "link",
        "\ufeff008,1\n008,1\n009,2\n009,3\n",
        {},
        access={"header": ["TX", "PID"]},
        join_key={"table": "PID", "geometry": "ID"},
        manual=True,
        owners={"present": False},
    )
    sales = table(
        tmp_path,
        "sale",
        "008,123\n009,456\n007,789\n",
        {"last_sale_price": "AMT"},
        access={"header": ["KEY", "AMT"]},
        join_key={"table": "KEY", "geometry": "ID"},
        manual=True,
        owners={"present": False},
        via={"source": "us-zz-link", "field": "TX", "unique": True},
    )
    other = table(tmp_path, "other", "ID,USE\n2,123\n", {"use_code": "USE"})
    with pytest.raises(PipelineError, match="via requires"):
        conform(p, work, tables=[sales])
    report = conform(p, work, tables=[sales, bridge, other])
    assert report.detail["tables"]["us-zz-sale"]["parcelsWithoutRow"] == 3
    assert report.detail["tables"]["us-zz-other"]["parcelsWithoutRow"] == 3
    assert report.counts["parcelsWithoutTableRow"] == 2
    assert report.counts["tableRowsUnmatched"] == 2
    got = conformed(work)
    assert [got[k]["last_sale_price"] for k in sorted(got)] == [123, None, None, None]
    assert "us-zz-link" in (work.path("conformed", "sources.json")).read_text()
    assert set(conform(p, work).detail["tables"]) == {"us-zz-other"}
    args = parser().parse_args(["conform", str(p), "--work", str(tmp_path), "--no-tables"])
    assert args.table == []
    assert not conform(p, work, tables=args.table).detail.get("tables")


def test_gml_never_loads_a_schema(work, tmp_path):
    from http.server import BaseHTTPRequestHandler, HTTPServer
    from threading import Thread

    requested = []

    class Handler(BaseHTTPRequestHandler):
        def do_GET(self):
            requested.append(self.path)
            self.send_response(404)
            self.end_headers()

    server = HTTPServer(("127.0.0.1", 0), Handler)
    thread = Thread(target=server.serve_forever, daemon=True)
    thread.start()
    try:
        source(tmp_path / "original", [({"ID": "01"}, lot(1))])
        path = tmp_path / "input.gml"
        subprocess.run(
            ["ogr2ogr", "-f", "GML", str(path), str(tmp_path / "original/features.gpkg")],
            check=True,
        )
        body = path.read_text()
        assert "input.xsd" in body
        path.write_text(
            body.replace("input.xsd", f"http://127.0.0.1:{server.server_port}/probe.xsd")
        )
        p = record(
            tmp_path, "us-zz-test", "input.gml", "gml", {"srs": "EPSG:4326", "parcel_id": "ID"}
        )
        assert conform(p, work).counts["parcels"] == 1
        assert not requested
    finally:
        server.shutdown()
        server.server_close()
        thread.join()


def test_unique_never_discards_withholding_evidence(tmp_path):
    for field in ("owner_name", "address", "use_desc", "owner_mailing"):
        p = table(
            tmp_path,
            "sale",
            "ID,VALUE\n",
            {field: "VALUE"},
            owners={"present": field.startswith("owner")},
            via={"source": "us-zz-lookup", "field": "TX", "unique": True},
        )
        with pytest.raises(PipelineError, match="via.unique is for sale facts only"):
            load(p)
