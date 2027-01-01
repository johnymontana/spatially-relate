"""Conform against the fixture, and each rule of source.md and parcel.md on small sources."""

import datetime
import json
import random
import sqlite3
import subprocess
import sys
import zipfile

import numpy as np
import pyarrow.parquet as pq
import pyogrio
import pytest
import shapely

from parcels import schema
from parcels.pipeline import encoding
from parcels.pipeline import geometry as geo
from parcels.pipeline.conform import conform
from parcels.pipeline.gdal import convert_layer
from parcels.pipeline.record import load, tables_of
from parcels.pipeline.work import PipelineError, Work
from parcels.pipeline.write import write
from parcels.schema.check import check_file
from parcels.tests.pipeline import (
    EXPECTED,
    RECORD,
    ROOT,
    TABLE,
    conformed,
    lot,
    record,
    source,
    table,
    tree,
)


def test_the_fixture_reproduces_expected_json(work):
    report = conform(RECORD, work, retrieved="2027-01-15")
    write(RECORD, work)
    want = {k: v for k, v in EXPECTED["raw"].items() if k != "outsideEveryBlock"}
    assert {k: report.counts[k] for k in want} == want

    public = tree(work, "normalised")
    assert {
        k: {n: r[n] for n in ("owner_kind", "owner_name")} for k, r in public.items()
    } == EXPECTED["parcels"]
    for path in work.root.rglob("part-*.parquet"):
        assert check_file(path) == []

    full = tree(work, "full")
    assert full.keys() == public.keys()
    first = full["us/99005/05-0101"]
    assert first["last_sale_date"] == datetime.date(2021, 6, 30)
    assert first["last_sale_price"] == 187500 and first["currency"] == "USD"
    assert (first["value_kind"], first["roll_year"]) == ("assessed", 2026)
    assert first["lot_area_m2"] == 0.89 * 4046.8564224
    assert first["raw"] == '{"ZONING":"R-1"}'
    # The table wins the owner group whole, so the geometry source's second name is gone.
    assert (first["owner_name"], first["owner_name_2"]) == ("JORDAN EXAMPLE", None)
    assert full["us/99005/05-0201"]["year_built"] is None
    # Redacted in one source and printed in the other: withheld in both profiles.
    for number in ("05-0102", "05-0302"):
        assert full[f"us/99005/{number}"]["owner_name"] is None
    assert full["us/99005/05-0302"]["use_class"] == "unknown"
    # A bigger footprint keeps the number.
    assert full["us/99005/05-0201"]["address"] == "102 ALDER ROW"
    assert full["us/99005/05-0201#2"]["address"] is None


def test_the_result_does_not_depend_on_batches_or_threads(work, tmp_path, monkeypatch):
    conform(RECORD, work, retrieved="2027-01-15")
    want = conformed(work)
    monkeypatch.setattr("parcels.pipeline.gdal.BATCH_ROWS", 3)
    other = Work(tmp_path / "other", threads=4)
    conform(RECORD, other, retrieved="2027-01-15")
    assert conformed(other) == want


def test_steps_drop_and_count_in_order(work, tmp_path):
    bow = shapely.Polygon([(-87, 43), (-86.999, 43.001), (-86.999, 43), (-87, 43.001), (-87, 43)])
    rows = [
        ({"ID": "1", "CO": "1"}, lot(0)),
        ({"ID": "GAP", "CO": None}, None),  # a non-parcel, and nothing else
        ({"ID": " ", "CO": None}, None),  # no id comes before no jurisdiction
        ({"ID": "2", "CO": "7"}, None),
        ({"ID": "3", "CO": "1"}, None),
        ({"ID": "4", "CO": "1"}, shapely.LineString([(-87, 43), (-87, 44)])),
        ({"ID": "5", "CO": "1"}, bow),
    ]
    path = source(
        tmp_path,
        rows,
        {"jurisdiction": {"field": "CO", "lookup": {"1": "99001"}}},
        non_parcel={"field": "ID", "pattern": "GAP|ROW"},
    )
    counts = conform(path, work).counts
    assert counts["features"] == 7 and counts["parcels"] == 2
    assert [
        counts[k]
        for k in (
            "nonParcels",
            "missingId",
            "missingJurisdiction",
            "emptyGeometry",
            "lostInRepair",
            "repairedGeometry",
        )
    ] == [1, 1, 1, 2, 1, 1]
    shape = shapely.from_wkb(conformed(work)["us/99001/5"]["geometry"])
    assert shape.geom_type == "MultiPolygon" and shape.is_valid


def test_repeats_are_numbered_by_area_then_shape_then_values(work, tmp_path):
    rows = [
        ({"ID": "A", "USE": "2"}, lot(0)),
        ({"ID": "A", "USE": "1"}, lot(0)),
        ({"ID": "A", "USE": None}, lot(0)),
        ({"ID": "A", "USE": "9"}, lot(5, size=0.002)),
        ({"ID": "A", "USE": "1"}, lot(0)),  # the same in every mapped column: one stays
        ({"ID": "A#2", "USE": "own"}, lot(9)),  # its own key takes a suffix out of use
    ]
    path = source(tmp_path, rows, {"use_code": "USE"})
    counts = conform(path, work).counts
    assert (counts["exactDuplicates"], counts["suffixedKeys"], counts["stacks"]) == (1, 3, 1)
    got = {k.rpartition("/")[2]: r["use_code"] for k, r in conformed(work).items()}
    assert got == {"A": "9", "A#3": None, "A#4": "1", "A#5": "2", "A#2": "own"}
    lead = [r["key"] for r in conformed(work).values() if r["stack_size"] == 3 and r["stack_lead"]]
    assert lead == ["us/99001/A#3"]


def test_a_ring_that_starts_elsewhere_is_the_same_footprint(work, tmp_path):
    ring = list(lot(0).exterior.coords)[:-1]
    turned = shapely.Polygon(ring[2:] + ring[:2])
    path = source(tmp_path, [({"ID": "1"}, lot(0)), ({"ID": "1"}, turned), ({"ID": "2"}, turned)])
    counts = conform(path, work).counts
    assert (counts["exactDuplicates"], counts["stacks"]) == (1, 1)


def test_values_convert_or_are_null_and_counted(work, tmp_path):
    fields = {
        "ID": 1234.0,
        "YEAR": "1931.0",
        "BEDS": "2.5",
        "VALUE": "1,000",
        "TAX": " 12.50 ",
        "SOLD": "2024-02-30",
        "CODE": "00",
        "NO": " 12 ",
        "STREET": "N/A",
        "UNIT": "B",
        "BIG": 2.0**60,
        "EMPTY": None,
    }
    path = source(
        tmp_path,
        [(fields, lot(0))],
        {
            "year_built": "YEAR",
            "bedrooms": "BEDS",
            "total_value": {"field": "VALUE", "kind": "market"},
            "tax_amount": "TAX",
            "last_sale_date": "SOLD",
            "use_class": {"field": "CODE", "lookup": {"01": "vacant"}},
            "number": "NO",
            "street": "STREET",
            "unit": "UNIT",
            "lot_area_m2": "BIG",
            "units": {"field": "NO", "scale": 2},
            "roll_year": {"value": 2026},
            "owner_kind": "EMPTY",
        },
        nulls=["N/A"],
    )
    report = conform(path, work)
    row = conformed(work)["us/99001/1234"]
    want = {
        "year_built": 1931,
        "bedrooms": None,
        "total_value": None,
        "value_kind": None,
        "tax_amount": 12.5,
        "currency": "USD",
        "last_sale_date": None,
        "use_class": "unknown",
        "address": "12 B",
        "street": None,
        "lot_area_m2": None,
        "units": 24,
        "roll_year": 2026,
        "owner_kind": "unknown",
    }
    assert {k: row[k] for k in want} == want
    assert report.counts["unconverted"] == 3
    assert report.counts["lookupMisses"] == 1 and report.counts["unreliableNumbers"] == 1


def test_a_value_whose_kind_is_unknown_is_not_published(work, tmp_path):
    rows = [({"ID": "1", "V": 5.0, "K": "M"}, lot(0)), ({"ID": "2", "V": 5.0, "K": "?"}, lot(1))]
    path = source(
        tmp_path,
        rows,
        {"total_value": "V", "value_kind": {"field": "K", "lookup": {"M": "market"}}},
    )
    assert conform(path, work).counts["valuesWithoutKind"] == 1
    got = conformed(work)
    assert [(r["total_value"], r["value_kind"]) for r in got.values()] == [
        (5.0, "market"),
        (None, None),
    ]


# --- joins ---------------------------------------------------------------------------------


def test_a_group_comes_whole_from_one_source(work, tmp_path):
    rows = [({"ID": i, "LAND": 1.0, "TOTAL": 9.0, "PRICE": 7.0}, lot(int(i))) for i in "1234"]
    path = source(
        tmp_path,
        rows,
        {
            "land_value": {"field": "LAND", "kind": "market"},
            "total_value": "TOTAL",
            "last_sale_price": "PRICE",
            "roll_year": {"value": 2020},
        },
    )
    table(
        tmp_path,
        "b",
        "ID,TOTAL,Y\n1,5,2026\n2,,2026\n3,3,2026\n",
        {
            "total_value": {"field": "TOTAL", "kind": "assessed"},
            "value_year": "Y",
            "roll_year": {"value": 2026},
        },
    )
    table(tmp_path, "a", "ID,TOTAL\n3,4\n", {"total_value": {"field": "TOTAL", "kind": "taxable"}})
    report = conform(path, work)
    got = {
        k[-1]: (
            r["land_value"],
            r["total_value"],
            r["value_kind"],
            r["value_year"],
            r["last_sale_price"],
            r["roll_year"],
        )
        for k, r in conformed(work).items()
    }
    assert got == {
        "1": (None, 5.0, "assessed", 2026, 7.0, 2026),
        "2": (1.0, 9.0, "market", None, 7.0, 2026),  # a year alone is not a value
        "3": (None, 4.0, "taxable", None, 7.0, 2026),  # the smaller id of two tables
        "4": (1.0, 9.0, "market", None, 7.0, 2020),
    }
    assert report.detail["tables"]["us-zz-a"]["parcelsWithoutRow"] == 3
    credits = json.loads((work.path("conformed/sources.json")).read_text())["99001"]
    assert [c["id"] for c in credits] == ["us-zz-test", "us-zz-a", "us-zz-b"]


def test_an_ambiguous_key_attaches_nothing_but_still_withholds(work, tmp_path):
    rows = [({"ID": i, "OWNER": "PLACEHOLDER LLC"}, lot(int(i))) for i in "123"]
    path = source(tmp_path, rows, {"owner_name": "OWNER"})
    table(
        tmp_path,
        "t",
        "ID,WHO,TAX\n1,EXAMPLE INC,1\n1,EXAMPLE INC,2\n2,WITHHELD,1\n2,X LLC,1\n"
        "3,EXAMPLE INC,4\n3,EXAMPLE INC,4\n",
        {"owner_name": "WHO", "tax_amount": "TAX"},
    )
    counts = conform(path, work).counts
    assert (counts["tableKeysAmbiguous"], counts["tableRowsAmbiguous"]) == (2, 4)
    assert counts["tableRowsDuplicate"] == 1 and counts["parcelsWithoutTableRow"] == 0
    got = {
        k[-1]: (r["owner_name"], r["owner_kind"], r["tax_amount"])
        for k, r in conformed(work).items()
    }
    assert got == {
        "1": ("PLACEHOLDER LLC", "company", None),
        "2": (None, "unknown", None),
        "3": ("EXAMPLE INC", "company", 4.0),
    }


def test_latest_passes_over_a_row_that_still_withholds(work, tmp_path):
    path = source(tmp_path, [({"ID": "1", "X": "a"}, lot(0))], {"use_code": "X"})
    table(
        tmp_path,
        "t",
        "ID,WHO,Y\n1,WITHHELD,2001\n1,EXAMPLE INC,2009\n1,OTHER INC,2009\n1,Z INC,\n",
        {"owner_name": "WHO", "last_sale_year": "Y"},
        latest="last_sale_year",
    )
    counts = conform(path, work).counts
    row = conformed(work)["us/99001/1"]
    assert counts["tableRowsSuperseded"] == 3
    assert (row["last_sale_year"], row["owner_name"], row["owner_kind"]) == (2009, None, "unknown")


def test_a_join_key_of_two_fields_is_compared_as_text(work, tmp_path):
    rows = [({"ID": 7.0, "SUB": "a b"}, lot(0)), ({"ID": 8.0, "SUB": None}, lot(1))]
    path = source(tmp_path, rows)
    table(
        tmp_path,
        "t",
        "N,S,USE\n7,a b,yes\n07,a b,no\n8,,no\n",
        {"use_code": "USE"},
        join_key={"table": ["N", "S"], "geometry": ["ID", "SUB"]},
    )
    counts = conform(path, work).counts
    assert [r["use_code"] for r in conformed(work).values()] == ["yes", None]
    assert (counts["tableRowsWithoutKey"], counts["tableRowsUnmatched"]) == (1, 1)


def test_parts_give_the_jurisdiction_and_limit_a_table(work, tmp_path):
    for name in ("north", "south"):
        source(tmp_path / "f", [({"ID": "1"}, lot(0)), ({"ID": "2"}, lot(1))])
        (tmp_path / "f/features.gpkg").rename(tmp_path / f"{name}.gpkg")
    (tmp_path / "roll-n.csv").write_text("ID,USE\n1,north\n2,north\n")
    (tmp_path / "roll-s.csv").write_text("ID,USE\n1,south\n")
    parts = {"99001": "north", "99003": "south"}
    path = record(
        tmp_path,
        "us-zz-test",
        "{part}.gpkg",
        "gpkg",
        {"srs": "EPSG:4326", "parcel_id": "ID"},
        access={"parts": parts},
    )
    record(
        tmp_path,
        "us-zz-roll",
        "roll-{part}.csv",
        "csv",
        {"use_code": "USE"},
        access={"parts": {"99001": "n", "99003": "s"}},
        joins="us-zz-test",
        join_key={"table": "ID", "geometry": "ID"},
    )
    counts = conform(path, work).counts
    got = {k: r["use_code"] for k, r in conformed(work).items()}
    assert got == {
        "us/99001/1": "north",
        "us/99001/2": "north",
        "us/99003/1": "south",
        "us/99003/2": None,
    }
    assert counts["tableRowsUnmatched"] == 0


# --- formats -------------------------------------------------------------------------------


@pytest.mark.parametrize("where", [{"x": "X", "y": "Y"}, {"wkt": "W"}])
def test_a_csv_keeps_leading_zeros_and_its_geometry(work, tmp_path, where):
    (tmp_path / "p.csv").write_text(
        "ID,X,Y,W\n0012,-87.5,43.2,POINT (-87.5 43.2)\n0013,,,\n", encoding="utf-8"
    )
    path = record(
        tmp_path,
        "us-zz-csv",
        "p.csv",
        "csv",
        {"srs": "EPSG:4326", "parcel_id": "ID"},
        access={"geometry": where},
    )
    assert conform(path, work).counts["emptyGeometry"] == 1
    row = conformed(work)["us/99001/0012"]
    assert shapely.from_wkb(row["geometry"]) == shapely.Point(-87.5, 43.2)


def test_where_zip_geoparquet_and_curves(work, tmp_path):
    path = source(
        tmp_path,
        [({"ID": str(i), "S": "xy"[i % 2]}, lot(i)) for i in range(4)],
        access={"where": "S = 'x'"},
    )
    assert conform(path, work).counts["features"] == 2
    data = json.loads(path.read_text())

    with zipfile.ZipFile(tmp_path / "z.gpkg.zip", "w") as z:
        z.write(tmp_path / "features.gpkg", "inner/features.gpkg")
    data["access"]["url"] = "z.gpkg.zip"
    path.write_text(json.dumps(data))
    assert conform(path, work).counts["parcels"] == 2

    want = conformed(work)
    table = pq.ParquetFile(next(work.path("conformed").glob("*.parquet"))).read()
    table = table.select(["parcel_id", "geometry", "bbox"]).replace_schema_metadata(
        {"geo": json.dumps({"primary_column": "geometry"})}
    )
    pq.write_table(table, tmp_path / "p.parquet")
    data["access"] = {"protocol": "file", "url": "p.parquet", "format": "geoparquet"}
    data["conform"]["parcel_id"] = "parcel_id"
    path.write_text(json.dumps(data))
    conform(path, work)
    assert {k: r["geometry"] for k, r in conformed(work).items()} == {
        k: r["geometry"] for k, r in want.items()
    }

    arc = (
        "CURVEPOLYGON (CIRCULARSTRING (-87.5 43.2, -87.4 43.3, -87.5 43.4, -87.6 43.3, -87.5 43.2))"
    )
    (tmp_path / "c.csv").write_text(f'ID,W\n1,"{arc}"\n')
    data["access"] = {"protocol": "file", "url": "c.csv", "format": "csv", "geometry": {"wkt": "W"}}
    data["conform"]["parcel_id"] = "ID"
    path.write_text(json.dumps(data))
    conform(path, work)
    shape = shapely.from_wkb(conformed(work)["us/99001/1"]["geometry"])
    assert shape.geom_type == "Polygon" and len(shape.exterior.coords) > 50


@pytest.mark.parametrize("inside", ["some/parcels.gdb", ""])
def test_a_zipped_geodatabase(work, tmp_path, inside):
    path = source(tmp_path, [({"ID": str(i)}, lot(i)) for i in range(3)])
    gdb = tmp_path / "parcels.gdb"
    command = ["ogr2ogr", "-f", "OpenFileGDB", "-nlt", "MULTIPOLYGON", gdb]
    subprocess.run([*command, tmp_path / "features.gpkg"], check=True)
    with zipfile.ZipFile(tmp_path / "parcels.gdb.zip", "w") as z:
        for file in gdb.iterdir():
            z.write(file, f"{inside}/{file.name}".lstrip("/"))
        z.writestr("__MACOSX/._parcels.gdb", "")
    data = json.loads(path.read_text())
    data["access"] = {"protocol": "file", "url": "parcels.gdb.zip", "format": "fgdb"}
    path.write_text(json.dumps(data))
    assert conform(path, work).counts["parcels"] == 3


# --- what an upstream server or a bad file can do ---------------------------------------------


def hostile(path, private):
    """A GeoPackage with a layer that SpatiaLite reads from another file."""
    con = sqlite3.connect(path)
    con.execute("PRAGMA writable_schema = 1")
    con.execute(
        "INSERT INTO sqlite_master (type, name, tbl_name, rootpage, sql) VALUES "
        "('table', 'private', 'private', 0, ?)",
        [f"CREATE VIRTUAL TABLE private USING VirtualText('{private}', 'UTF-8', 1)"],
    )
    con.commit()
    con.close()


@pytest.mark.parametrize("zipped", [False, True])
@pytest.mark.parametrize("format", ["geojson", "csv", "gpkg"])
def test_a_download_cannot_read_another_file(work, tmp_path, format, zipped):
    """The content of a download is the upstream server's to choose."""
    private = tmp_path / "private.csv"
    private.write_text("ID,X,Y\nLOCAL-1,-87.5,43.2\n")
    path = source(tmp_path, [({"ID": "1"}, lot(0))])
    data = json.loads(path.read_text())
    if format == "gpkg":
        file = tmp_path / "features.gpkg"
        hostile(file, private)
    else:
        file = tmp_path / f"data.{format}"
        file.write_text(
            "<OGRVRTDataSource><OGRVRTLayer name='private'><SrcDataSource>"
            f"{private}</SrcDataSource><GeometryType>wkbPoint</GeometryType>"
            "<GeometryField encoding='PointFromColumns' x='X' y='Y'/>"
            "</OGRVRTLayer></OGRVRTDataSource>"
        )
    url = file.name
    if zipped:
        url += ".zip"
        with zipfile.ZipFile(tmp_path / url, "w") as z:
            z.write(file, file.name)
    data["access"] = {"protocol": "file", "url": url, "format": format}
    if format == "csv":
        data["access"]["geometry"] = {"x": "X", "y": "Y"}
    path.write_text(json.dumps(data))
    with pytest.raises(PipelineError) as e:
        conform(path, work)
    assert "LOCAL" not in str(e.value) and not conformed(work)
    out = tmp_path / "out.gpkg"
    if format == "csv" and not zipped:  # the text itself is a table, of no use and no harm
        assert "LOCAL" not in str(pyogrio.raw.read(convert_layer(tmp_path / url, out)))
    else:
        with pytest.raises(PipelineError):
            convert_layer(tmp_path / url, out)


@pytest.mark.parametrize(
    "where", ["STATUSS = 'ACTIVE'", "\"STATUSS\" = 'ACTIVE'", "STATUS =", "STATUS = 'ACTIVE'"]
)
@pytest.mark.parametrize("format", ["gpkg", "csv"])
def test_a_filter_that_fails_does_not_empty_a_table(work, tmp_path, where, format):
    """The table withholds the name that the geometry source gives."""
    path = source(tmp_path, [({"ID": "1", "OWN": "ALDER ROW LLC"}, lot(0))], {"owner_name": "OWN"})
    text = "ID,O,STATUS\n1,WITHHELD,ACTIVE\n2,WITHHELD,OLD\n"
    joined = table(tmp_path, "t", text, {"owner_name": "O"}, access={"where": where})
    if format == "gpkg":
        subprocess.run(["ogr2ogr", tmp_path / "t.gpkg", tmp_path / "t.csv"], check=True)
        data = json.loads(joined.read_text())
        data["access"] |= {"url": "t.gpkg", "format": "gpkg"}
        joined.write_text(json.dumps(data))
    if where == "STATUS = 'ACTIVE'":
        assert conform(path, work).counts["tableRows"] == 1
        (row,) = conformed(work).values()
        assert (row["owner_name"], row["owner_kind"]) == (None, "unknown")
    else:
        with pytest.raises(PipelineError, match="us-zz-t: "):
            conform(path, work)
        assert not conformed(work)


def test_a_filter_that_matches_nothing_is_told(work, tmp_path):
    path = source(tmp_path, [({"ID": "1"}, lot(0))])
    table(tmp_path, "t", "ID,USE\n1,a\n", {"use_code": "USE"}, access={"where": "USE = 'b'"})
    assert "us-zz-t: no rows under access.where" in conform(path, work).warnings


def test_text_that_is_not_utf8_is_null_counted_and_withholds(work, tmp_path):
    rows = [({"ID": str(i), "OWN": "ALDER ROW LLC", "CITY": "x"}, lot(i)) for i in range(4)]
    path = source(tmp_path, rows, {"owner_name": "OWN", "locality": "CITY"})
    table(tmp_path, "t", "", {"owner_name": "O", "locality": ["C", "D"]})
    (tmp_path / "t.csv").write_bytes(
        b"ID,O,C,D\n0,Jos\xe9 Example,a,b\n1,ALDER ROW LLC,Montr\xe9al,b\n2,BIRCH LLC,a,b\n"
    )
    report = conform(path, work)
    assert report.counts["unreadableValues"] == 2
    assert report.detail["unreadableValues"] == {"us-zz-t:owner_name": 1, "us-zz-t:locality": 1}
    assert "2 values could not be used: unreadableValues" in report.warnings
    got = {k[-1]: (r["owner_name"], r["locality"]) for k, r in conformed(work).items()}
    assert got == {
        "0": (None, "a b"),
        "1": ("ALDER ROW LLC", "b"),
        "2": ("BIRCH LLC", "a b"),
        "3": ("ALDER ROW LLC", "x"),
    }
    # A key that cannot be read would lose what its row withholds.
    (tmp_path / "t.csv").write_bytes(b"ID,O,C,D\n\xe9,WITHHELD,a,b\n")
    with pytest.raises(PipelineError, match="us-zz-t: the join field ID"):
        conform(path, work)
    (tmp_path / "t.csv").write_bytes(b"ID,O,C,D,\xe9\n0,WITHHELD,a,b,c\n")
    with pytest.raises(PipelineError, match="us-zz-t: data that cannot be read"):
        conform(path, work)
    done = subprocess.run(
        [sys.executable, "-m", "parcels.pipeline", "conform", path, "--work", work.root],
        cwd=ROOT,
        capture_output=True,
        text=True,
        check=False,
    )
    assert done.returncode == 2 and "Traceback" not in done.stderr


ENCODED = {
    "utf-8": "utf-8",
    "utf-16": "utf-16",
    "iso-8859-1": "iso-8859-1",
    "iso-8859-15": "iso-8859-15",
    "windows-1250": "cp1250",
    "windows-1252": "cp1252",
    "mac-roman": "mac-roman",
    "cp437": "cp437",
    "cp850": "cp850",
}


def test_the_encodings_are_those_of_the_schema():
    every = schema.source_schema()["properties"]["access"]["properties"]["encoding"]["enum"]
    assert list(ENCODED) == every == list(encoding.ENCODINGS)


@pytest.mark.parametrize("name", ENCODED)
def test_a_csv_is_read_in_its_encoding(work, tmp_path, name):
    path = source(tmp_path, [({"ID": "é1"}, lot(0)), ({"ID": "2"}, lot(1))])
    text = "ID,CITÉ\né1,Montréal\n2,Zürich\n"
    joined = table(
        tmp_path, "t", "", {"locality": "CITÉ"}, access={"encoding": name, "where": "CITÉ <> 'x'"}
    )
    bom = b"\xef\xbb\xbf" if name == "utf-8" else b""
    (tmp_path / "t.csv").write_bytes(bom + text.encode(ENCODED[name]))
    report = conform(path, work, tables=[joined])
    assert "unreadableValues" not in report.counts
    assert {k: r["locality"] for k, r in conformed(work).items()} == {
        "us/99001/é1": "Montréal",
        "us/99001/2": "Zürich",
    }


@pytest.mark.parametrize(
    ("name", "city", "owner"),
    [
        ("windows-1252", b"Montr\x81al", b"J\x81 LLC"),
        ("utf-16", b"\x00\xdcx\x00", b"\x00\xdc"),
    ],
)
def test_csv_text_that_does_not_decode_is_unreadable(work, tmp_path, name, city, owner):
    path = source(tmp_path, [({"ID": str(i), "OWN": "ALDER ROW LLC"}, lot(i)) for i in range(2)],
                  {"owner_name": "OWN"})  # fmt: skip
    table(tmp_path, "t", "", {"locality": "C", "owner_name": "O"}, access={"encoding": name})
    code = "utf-16-le" if name == "utf-16" else "cp1252"
    (tmp_path / "t.csv").write_bytes(
        (b"\xff\xfe" if name == "utf-16" else b"")
        + "ID,C,O\n0,".encode(code) + city + ",ALDER ROW LLC\n1,é,".encode(code) + owner
        + "\n".encode(code)
    )  # fmt: skip
    report = conform(path, work)
    assert report.detail["unreadableValues"] == {"us-zz-t:locality": 1, "us-zz-t:owner_name": 1}
    got = {k[-1]: (r["locality"], r["owner_name"]) for k, r in conformed(work).items()}
    assert got == {"0": (None, "ALDER ROW LLC"), "1": ("é", None)}


def shapes(directory, rows, stored, cpg=None):
    """A shapefile whose text has the encoding `stored` and whose .cpg file names `cpg`."""
    directory.mkdir()
    pyogrio.raw.write(
        directory / "p.shp",
        geometry=np.array([shapely.to_wkb(lot(i)) for i in range(len(rows))], object),
        field_data=[np.array([r[f] for r in rows], object) for f in rows[0]],
        fields=np.array(list(rows[0]), object),
        driver="ESRI Shapefile",
        geometry_type="Polygon",
        crs="EPSG:4326",
        encoding=stored,
    )
    (directory / "p.cpg").unlink(missing_ok=True)
    data = bytearray((directory / "p.dbf").read_bytes())
    data[29] = 0  # the header names no encoding
    (directory / "p.dbf").write_bytes(data.replace(b"~", b"\x81"))
    if cpg:
        (directory / "p.cpg").write_text(cpg)


@pytest.mark.parametrize(
    ("stored", "declared", "cpg", "lost"),
    [
        ("CP1252", "windows-1252", None, True),
        ("CP1252", "windows-1252", "UTF-8", True),  # the record goes first
        ("CP1252", None, "1252", True),
        ("CP1252", None, "ANSI 1252", True),
        ("CP1250", "windows-1250", None, True),
        ("UTF-8", None, None, True),
        ("UTF-8", None, "65001", True),
        ("UTF-8", "utf-8", "1252", True),
        ("CP850", "cp850", None, False),
        ("MACINTOSH", "mac-roman", None, False),
        ("MACINTOSH", None, "MacRoman", False),
        ("ISO-8859-15", "iso-8859-15", None, False),
    ],
)
def test_a_shapefile_is_read_in_its_encoding(work, tmp_path, stored, declared, cpg, lost):
    path = source(tmp_path, [({"ID": "1"}, lot(0))], {"locality": "CITÉ", "owner_name": "OWN"})
    rows = [
        {"ID": "1", "CITÉ": "Montréal", "OWN": "ALDER ROW LLC"},
        {"ID": "2", "CITÉ": "Z~rich", "OWN": "ALDER ROW LLC"},
        {"ID": "3", "CITÉ": "x", "OWN": "ALD~R LLC"},
        {"ID": "4", "CITÉ": "é", "OWN": None},
    ]
    shapes(tmp_path / "s", rows, stored, cpg)
    data = json.loads(path.read_text())
    data["access"] = {"protocol": "file", "url": "s/p.shp", "format": "shapefile"}
    data["access"] |= {"encoding": declared} if declared else {}
    path.write_text(json.dumps(data))
    report = conform(path, work)
    got = {k[-1]: (r["locality"], r["owner_name"]) for k, r in conformed(work).items()}
    assert got["1"] == ("Montréal", "ALDER ROW LLC") and got["4"] == ("é", None)
    if lost:
        assert got["2"] == (None, "ALDER ROW LLC") and got["3"] == ("x", None)
        faults = {"us-zz-test:locality": 1, "us-zz-test:owner_name": 1}
        assert report.detail["unreadableValues"] == faults
    else:
        assert got["2"][0].startswith("Z") and got["3"][1].startswith("ALD")
        assert "unreadableValues" not in report.counts
    assert not [w for w in report.warnings if "converted" in w]


def test_a_table_can_be_a_dbf_file(work, tmp_path):
    path = source(tmp_path, [({"ID": "1"}, lot(0))])
    shapes(tmp_path / "s", [{"ID": "1", "CITY": "Montréal"}], "CP850")
    for file in (tmp_path / "s").iterdir():
        if file.suffix != ".dbf":
            file.unlink()
    access = {"format": "shapefile", "url": "s/p.dbf", "encoding": "cp850"}
    table(tmp_path, "t", "", {"locality": "CITY"}, access=access)
    conform(path, work)
    assert conformed(work)["us/99001/1"]["locality"] == "Montréal"


@pytest.mark.parametrize(("encoding_", "cpg"), [("utf-16", None), (None, "NOT-A-CODE")])
def test_a_shapefile_in_an_encoding_that_cannot_be_used_is_an_error(work, tmp_path, encoding_, cpg):
    path = source(tmp_path, [({"ID": "1"}, lot(0))])
    shapes(tmp_path / "s", [{"ID": "1"}], "UTF-8", cpg)
    data = json.loads(path.read_text())
    data["access"] = {"protocol": "file", "url": "s/p.shp", "format": "shapefile"}
    data["access"] |= {"encoding": encoding_} if encoding_ else {}
    path.write_text(json.dumps(data))
    with pytest.raises(PipelineError, match="cannot be utf-16|set access.encoding"):
        conform(path, work)


@pytest.mark.parametrize(
    ("url", "parts", "message"),
    [
        ("https://example.org/a.zip?token=SECRET", None, "access.url has a parameter"),
        ("https://example.org/a.zip?f=1&X-Api-Key=SECRET", None, "access.url has a parameter"),
        ("https://me:SECRET@example.org/a.zip", None, "access.url has user information"),
        ("https://example.org/SECRET b.zip", None, "access.url is not an http"),
        ("https://example.org/{part}", {"99001": "a?sig=SECRET"}, "the part 99001 has a parameter"),
    ],
)
def test_a_record_with_a_credential_in_a_url_is_refused(tmp_path, url, parts, message):
    path = source(tmp_path, [({"ID": "1"}, lot(0))])
    data = json.loads(path.read_text())
    data["access"] = {"protocol": "http", "url": url, "format": "gpkg"}
    if parts:
        data["access"]["parts"] = parts
        del data["coverage"]["jurisdiction"]
    path.write_text(json.dumps(data))
    with pytest.raises(PipelineError, match=message) as e:
        load(path)
    assert "SECRET" not in str(e.value)
    data["access"] = {"protocol": "file", "url": "features.gpkg", "format": "gpkg"}
    data["license"]["url"] = "https://example.org/terms?auth=SECRET"
    path.write_text(json.dumps(data))
    with pytest.raises(PipelineError, match="license.url has a parameter") as e:
        load(path)
    assert "SECRET" not in str(e.value)


def test_unmapped_text_that_is_not_utf8_leaves_the_raw_column(work, tmp_path):
    path = source(tmp_path, [({"ID": "1"}, lot(0))])
    (tmp_path / "d.csv").write_bytes(b"ID,NOTE,MORE,X,Y\n1,caf\xe9,ok,-87.5,43.2\n")
    data = json.loads(path.read_text())
    data["access"] = {
        "protocol": "file",
        "url": "d.csv",
        "format": "csv",
        "geometry": {"x": "X", "y": "Y"},
    }
    path.write_text(json.dumps(data))
    report = conform(path, work)
    assert report.detail["unreadableValues"] == {"us-zz-test:raw": 1}
    raw = json.loads(conformed(work)["us/99001/1"]["raw"])
    assert raw["MORE"] == "ok" and "NOTE" not in raw


def test_nested_json_is_null_and_counted(work, tmp_path):
    path = source(tmp_path, [({"ID": "1"}, lot(0))])
    features = [
        {
            "type": "Feature",
            "properties": {"ID": str(i), "L": units, "OWN": own, "T": {"a": 1}},
            "geometry": shapely.geometry.mapping(lot(i)),
        }
        for i, (units, own) in enumerate(
            [([1, 2], ["WITHHELD", "ALDER LLC"]), ([3], ["ALDER LLC"]), (None, None)]
        )
    ]
    (tmp_path / "d.geojson").write_text(
        json.dumps({"type": "FeatureCollection", "features": features})
    )
    data = json.loads(path.read_text())
    data["access"] = {"protocol": "file", "url": "d.geojson", "format": "geojson"}
    data["conform"] |= {"units": "L", "owner_name": "OWN"}
    path.write_text(json.dumps(data))
    report = conform(path, work)
    assert report.detail["unreadableValues"] == {
        "us-zz-test:units": 2,
        "us-zz-test:owner_name": 2,
    }
    for row in conformed(work).values():
        assert (row["units"], row["owner_name"], row["owner_kind"]) == (None, None, "unknown")
        assert json.loads(json.loads(row["raw"])["T"]) == {"a": 1}


def test_a_file_that_is_not_its_format_is_an_error(work, tmp_path):
    path = source(tmp_path, [({"ID": "1"}, lot(0))])
    data = json.loads(path.read_text())
    for name, format in (("x.parquet", "geoparquet"), ("x.gpkg", "gpkg"), ("x.geojson", "geojson")):
        for content in (b"garbage", b"PAR1garbage\x00\x00PAR1", b"SQLite format 3\x00garbage"):
            (tmp_path / name).write_bytes(content)
            data["access"] = {"protocol": "file", "url": name, "format": format}
            path.write_text(json.dumps(data))
            with pytest.raises(PipelineError):
                conform(path, work)


# --- records -------------------------------------------------------------------------------


@pytest.mark.parametrize(
    ("change", "message"),
    [
        (lambda r: r["conform"].update(parcel_id="NOPE"), "no field NOPE"),
        (lambda r: r["conform"].update(land_value="DEEDACRES"), "nothing says its kind"),
        (
            lambda r: r["conform"].update(
                land_value={"field": "DEEDACRES", "kind": "market"},
                total_value={"field": "DEEDACRES", "kind": "taxable"},
            ),
            "kinds of the value columns differ",
        ),
        (
            lambda r: r["conform"].update(use_code={"field": "PROPCLASS", "scale": 2}),
            "for a number",
        ),
        (lambda r: r["conform"].update(jurisdiction="COFIPS"), "no parcel is left"),
        (
            lambda r: r["conform"].update(jurisdiction={"field": "COFIPS", "lookup": "none"}),
            "no shared lookup",
        ),
        (lambda r: r["coverage"].update(region="zzz"), "not a region"),
        (lambda r: r.update(extra=1), "extra"),
    ],
)
def test_a_record_that_cannot_work_says_why(work, tmp_path, change, message):
    data = json.loads(RECORD.read_text())
    data["access"]["url"] = "parcels.gpkg"
    (tmp_path / "parcels.gpkg").write_bytes(
        (RECORD.parent / "../../../raw/parcels.gpkg").read_bytes()
    )
    change(data)
    path = tmp_path / "r.json"
    path.write_text(json.dumps(data))
    with pytest.raises(PipelineError, match=message):
        conform(path, work)


def test_tables_are_found_beside_the_record():
    assert [t.id for t in tables_of(load(RECORD))] == ["us-zz-raw-tax-roll"]
    assert tables_of(load(RECORD), []) == []
    with pytest.raises(PipelineError, match="is a table source"):
        tables_of(load(TABLE))


@pytest.mark.parametrize("fault", ['{"joins": "us-zz-test",}', "[]", b"\xff\xfe"])
def test_a_file_beside_the_record_that_cannot_be_read_is_an_error(tmp_path, fault):
    path = source(tmp_path, [({"ID": "1"}, lot(0))])
    (tmp_path / "t.json").write_bytes(fault if isinstance(fault, bytes) else fault.encode())
    with pytest.raises(PipelineError, match="t.json, beside the record"):
        tables_of(load(path))
    assert tables_of(load(path), []) == []


# --- geometry --------------------------------------------------------------------------------


def test_the_array_forms_equal_the_reference_functions():
    rng = np.random.default_rng(3)
    shapes = [
        shapely.Point(1, 2),
        shapely.Point(),
        shapely.Polygon(),
        None,
        shapely.Point(1, 2, 3),
        shapely.MultiPoint([(1, 2)]),
        shapely.LineString([(0, 0), (1, 1)]),
        shapely.MultiPolygon([lot(0)]),
        shapely.MultiPolygon([lot(0), lot(1)]),
    ]
    for _ in range(300):
        shapes.append(
            shapely.Polygon(
                rng.uniform(0, 3e-7 * 10 ** rng.integers(0, 6), (rng.integers(3, 9), 2))
            )
        )
    got, _ = geo.stored(np.array(shapes, object))
    for before, after in zip(shapes, got, strict=True):
        if before is None or before.is_empty:
            assert after is None
            continue
        want = schema.canonical_geometry(before)
        assert shapely.to_wkb(after) == shapely.to_wkb(want)
        if not want.is_empty:
            assert geo.identity(["us/99001"], np.array([after]))[0][:16] == schema.stack_id(
                "us", "99001", want
            )


# --- what must never happen ------------------------------------------------------------------


FIRST, LAST = (
    ("Jordan", "Casey", "Zoë", "MORGAN", "O'Riley"),
    ("Example", "Sample", "Placeholder", "Corp", "Company"),
)
FORMS = (
    "{a} {b}",
    "{b}, {a}",
    "{a} {b} & {c} LLC",
    "{a} {b} TRUST",
    "{a} {b}\tLLC",
    "{a} {b}, {c} INC",
    "ESTATE OF {a} {b}",
    "{a} {b} D/B/A {c} LLC",
    "{a} {b} – {c} LTD",
    "{b} {a} ET AL",
    "{a} {b} CO",
    "C/O {a} {b} INC",
    "{a} {b};CITY OF {c}",
    "{a} {b} (TOWN OF {c})",
)


@pytest.mark.parametrize("seed", range(4))
def test_a_persons_name_never_reaches_the_public_profile(work, tmp_path, seed):
    """Whatever kind the source claims, whichever source the name comes from."""
    rng = random.Random(seed)

    def person(n):
        form = rng.choice([f for f in FORMS])
        return form.format(a=rng.choice(FIRST), b=f"{rng.choice(LAST)} {n}X", c=rng.choice(LAST))

    people = [
        p for p in (person(n) for n in range(200)) if schema.classify_owner(p) == "individual"
    ]
    assert len(people) > 150
    kinds = ["government", "company", "individual", "unknown", "", "other"]
    rows = [
        (
            {
                "ID": str(n),
                "OWNER": p,
                "OWNER2": person(n),
                "MAIL": person(n),
                "NOTE": person(n),
                "KIND": rng.choice(kinds),
            },
            lot(n % 20, n // 20),
        )
        for n, p in enumerate(people)
    ]
    conform_as = {"owner_name": "OWNER", "owner_name_2": "OWNER2", "owner_mailing": "MAIL"}
    claimed = {
        0: {},
        1: {"owner_kind": "KIND"},
        2: {"owner_kind": {"value": "company"}},
        3: {"owner_kind": {"field": "KIND", "lookup": {k: "government" for k in kinds if k}}},
    }
    path = source(tmp_path, rows, conform_as | claimed[seed])
    lines = [f'{n},"{person(n)}",{rng.choice(kinds)}' for n in range(0, len(people), 2)]
    lines = [x for x in lines if schema.classify_owner(x.split('"')[1]) == "individual"]
    table(tmp_path, "t", "\n".join(["ID,WHO,KIND", *lines]), {"owner_name": "WHO"} | claimed[seed])
    conform(path, work)
    write(path, work)
    public = tree(work, "normalised")
    assert len(public) == len(people)
    assert all(r["owner_name"] is None for r in public.values())
    everything = "".join(
        p.read_bytes().decode("latin-1") for p in work.path("normalised").rglob("*.parquet")
    )
    everything += json.dumps(
        [{k: str(v) for k, v in r.items()} for r in public.values()], ensure_ascii=False
    )
    assert not [p for p in people if p in everything]
    for path in work.path("normalised").rglob("*.parquet"):
        assert check_file(path) == []
    assert any(r["owner_name"] in people for r in tree(work, "full").values())
