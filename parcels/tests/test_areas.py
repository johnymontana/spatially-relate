"""Synthetic boundary layouts, including the range and paging protocols. No real downloads."""

import csv
import io
import json
import zipfile
from pathlib import Path
from urllib.parse import parse_qs, urlsplit

import numpy as np
import pyarrow.parquet as pq
import pyogrio
import pytest
import shapely

from parcels.pipeline import areas, boundary
from parcels.pipeline.__main__ import main
from parcels.pipeline.conform import conform
from parcels.pipeline.fetch import Client, Response
from parcels.pipeline.release import release
from parcels.pipeline.stamp import AreaFile
from parcels.pipeline.suppress import suppress
from parcels.pipeline.work import PipelineError, Work, read_json
from parcels.pipeline.write import write
from parcels.tests.pipeline import lot, source, tree
from parcels.tests.releases import work_of


def shape(directory, epsg, geometries, **fields):
    """One zipped shapefile."""
    path = directory / "layer.shp"
    pyogrio.raw.write(
        path,
        geometry=np.array([shapely.to_wkb(g) for g in geometries], object),
        field_data=[np.array(v, object) for v in fields.values()],
        fields=np.array(list(fields), object),
        geometry_type="Polygon",
        driver="ESRI Shapefile",
        crs=f"EPSG:{epsg}",
    )
    target = directory / "polygons.zip"
    with zipfile.ZipFile(target, "w") as out:
        for part in directory.glob("layer.*"):
            out.write(part, part.name)
    return target


def rows(path):
    with open(path, newline="", encoding="utf-8") as f:
        return list(csv.DictReader(f))


BLOCK = "99001000100100"
ZCTAS = (
    "\ufeffOID_ZCTA5_20|GEOID_ZCTA5_20|GEOID_TABBLOCK_20|AREALAND_PART\r\n"
    "1|00007|980010001001000|100\r\n"
    f"1|00007|{BLOCK}0|100"
).encode()


def census(directory):
    files = {}
    for name, text in {
        "states": "STATE|STATEFP|STATENS|STATE_NAME\nZZ|99|0|Test State\n",
        "counties": "STATEFP|COUNTYFP|COUNTYNAME\n99|001|Test County\n",
        "places": "STATEFP|PLACEFP|PLACENAME\n99|00100|Test Place\n",
        "zcta-tract": "GEOID_TRACT_20|NAMELSAD_TRACT_20|GEOID_ZCTA5_20|NAMELSAD_ZCTA5_20\n"
        "99001000100|Test Tract|00007|Test ZCTA\n",
    }.items():
        path = directory / f"{name}.txt"
        path.write_text(text, encoding="utf-8")
        files[f"us-census-{name}"] = path
    baf = directory / "assignment.zip"
    with zipfile.ZipFile(baf, "w") as out:
        out.writestr(
            "BlockAssign_ST99_ZZ_INCPLACE_CDP.txt",
            f"BLOCKID|PLACEFP\n{BLOCK}0|00100\n{BLOCK}1|\n",
        )
    files["us-census-baf-zz"] = baf
    files["us-census-blocks-zz"] = shape(
        directory, 4269, [lot(0), lot(1)], GEOID20=[BLOCK + "0", BLOCK + "1"]
    )
    return files


def ranged(method, url, headers):
    assert method == "GET" and url.endswith("/tab20_zcta520_tabblock20_natl.txt")
    if headers.get("If-None-Match") == '"1"':
        return Response(304, {}, io.BytesIO())
    start, end = map(int, headers["Range"].removeprefix("bytes=").split("-"))
    end = min(end, len(ZCTAS) - 1)
    info = {"content-range": f"bytes {start}-{end}/{len(ZCTAS)}", "etag": '"1"'}
    return Response(206, info, io.BytesIO(ZCTAS[start : end + 1]))


def test_us_areas_through_release(tmp_path, monkeypatch):
    monkeypatch.setattr(areas, "PIECE", 17)  # both line and field breaks across requests
    monkeypatch.setattr(areas, "ROWS", 1)
    work = Work(tmp_path / "work")
    files, client = census(tmp_path), Client(transport=ranged, delay=0)
    report = areas.areas("us", "zz", work, client, files)
    assert report.counts["downloaded"] == 1 and report.counts["local"] == 6
    out = Path(report.detail["directory"])
    assert rows(out / "assign.csv") == [
        {"block": BLOCK + "0", "place": "9900100", "zcta": "00007"},
        {"block": BLOCK + "1", "place": "", "zcta": ""},
    ]
    assert areas.areas("us", "zz", work, client, files).counts["unchanged"] == 1
    layers = read_json(out / "sources.json")["sources"]
    assert len(layers) == 7 and all(len(s["sha256"]) == 64 for s in layers)
    layer = AreaFile(out / "blocks.parquet", "GEOID20")
    assert layer.file.num_row_groups == 2
    assert layer.near(lot(0, size=0.0005).bounds)["GEOID20"].to_pylist() == [BLOCK + "0"]
    assert layer.near(lot(8).bounds).num_rows == 0
    credits = boundary.read([out / "blocks.parquet"])
    assert [c["id"] for c in credits] == [s["id"] for s in layers]

    record = source(tmp_path / "input", [({"ID": str(i)}, lot(i)) for i in (0, 1)])
    conform(record, work, retrieved="2027-01-01")
    assert (
        main(
            [
                "stamp",
                str(record),
                "--work",
                str(work.root),
                *report.detail["stampOptions"],
            ]
        )
        == 0
    )
    write(record, work)
    public = tree(work, "normalised")
    assert public["us/99001/0"]["area_place"] == "9900100"
    assert public["us/99001/0"]["area_zcta"] == "00007"
    assert public["us/99001/1"]["area_place"] is None
    assert public["us/99001/1"]["area_zcta"] is None
    suppressed = tmp_path / "list.csv"
    suppressed.write_text("key\nus/99001/1\n", encoding="utf-8")
    suppress(work, suppressed)
    assert len(tree(work, "normalised")) == 1
    assert boundary.read(work.path("full").rglob("*.parquet")) == credits
    paths = list(work.path("normalised").rglob("*.parquet"))
    assert boundary.read(paths) == credits
    prepared = work_of(tmp_path / "prepared", paths)
    base = tmp_path / "base"
    release(
        Work(tmp_path / "release"),
        [prepared],
        base,
        area_names=report.detail["areaNames"],
        created="2027-01-01",
    )
    release_dir = base / "2027.01"
    doc = read_json(release_dir / "sources.json")
    assert doc["boundaries"] == credits
    assert len(doc["sources"]) == 1
    assert "U.S. Census Bureau" in (release_dir / "ATTRIBUTION.md").read_text(encoding="utf-8")
    assert "Test Place" in pq.read_table(release_dir / "areas.parquet")["name"].to_pylist()


def test_us_bad_inputs_never_replace_areas(tmp_path):
    work = Work(tmp_path / "work")
    files, client = census(tmp_path), Client(transport=ranged, delay=0)
    path = tmp_path / "zcta.txt"
    files["us-census-zcta-block-zz"] = path
    path.write_bytes(ZCTAS)
    report = areas.areas("us", "zz", work, client, files)
    good = Path(report.detail["directory"]) / "assign.csv"
    original = good.read_bytes()
    path.write_bytes(ZCTAS + f"\n2|00008|{BLOCK}0|10".encode())
    with pytest.raises(PipelineError, match="conflicting assignment"):
        areas.areas("us", "zz", work, client, files)
    path.write_bytes(ZCTAS)
    with zipfile.ZipFile(files["us-census-baf-zz"], "w") as out:
        out.writestr("ZZ_INCPLACE_CDP.txt", f"BLOCKID|PLACEFP\n{BLOCK}0|00100\n")
    with pytest.raises(PipelineError, match="different blocks"):
        areas.areas("us", "zz", work, client, files)
    assert good.read_bytes() == original


def test_range_rejects_changed_version(tmp_path):
    def changing(method, url, headers):
        response = ranged(method, url, headers)
        if headers["Range"] != "bytes=0-4095":
            response.headers["etag"] = '"2"'
        return response

    with pytest.raises(PipelineError, match="file changed"):
        areas.areas(
            "us",
            "zz",
            Work(tmp_path),
            Client(transport=changing, delay=0),
            census(tmp_path),
        )
    assert not (tmp_path / "areas/us/zz/blocks.parquet").exists()


def service(tables, epsg):
    """ArcGIS metadata, counts and one feature per layer, in the source projection."""

    def serve(method, url, headers):
        assert method == "GET"
        request = urlsplit(url)
        path = request.path.removesuffix("/query")
        key = path.split("/")[-1] if epsg == 3347 else path.split("/")[-3]
        row = tables[key]
        params = parse_qs(request.query)
        if not request.path.endswith("/query"):
            page = {"objectIdField": "OBJECTID", "geometryType": "esriGeometryPolygon"}
        elif "returnCountOnly" in params:
            page = {"count": int(row is not None)}
        else:
            x, y = (7500000, 1200000) if epsg == 3347 else (400000, 300000)
            feature = {"attributes": {"OBJECTID": 1, **row}}
            if params["returnGeometry"] == ["true"]:
                assert params["outSR"] == [str(epsg)]
                feature["geometry"] = {
                    "rings": [list(shapely.box(x, y, x + 50, y + 50).exterior.coords)[::-1]]
                }
            page = {
                "geometryType": "esriGeometryPolygon",
                "spatialReference": {"wkid": epsg},
                "fields": [{"name": "OBJECTID", "type": "esriFieldTypeOID"}]
                + [{"name": name, "type": "esriFieldTypeString"} for name in row],
                "features": [feature],
            }
        return Response(200, {}, io.BytesIO(json.dumps(page).encode()))

    return Client(transport=serve, delay=0)


@pytest.mark.parametrize("tract", [None, "9990000.01"])
def test_statcan_block_subdivision_and_separate_fsa(tmp_path, tract):
    tables = {
        "0": {"PRUID": "13", "PRNAME": "Test Province"},
        "4": {"CDUID": "1399", "CDNAME": "Test Division"},
        "9": {"CSDUID": "1399999", "CSDNAME": "Test Subdivision"},
        "11": {"CTUID": tract} if tract else None,
        "13": {"DBUID": "13999999999"},
        "14": {"CFSAUID": "X0X"},
    }
    report = areas.areas("ca", "nb", Work(tmp_path), service(tables, 3347))
    out = Path(report.detail["directory"])
    (assignment,) = rows(out / "assign.csv")
    assert assignment["csd"] == "1399999" and assignment.get("ct") == tract
    assert pq.read_table(out / "fsa.parquet")["CFSAUID"].to_pylist() == ["X0X"]
    assert len(rows(report.detail["areaNames"])) == 3
    assert len(boundary.read([out / "blocks.parquet"])) == (6 if tract else 5)


@pytest.mark.parametrize(
    ("region", "letter", "code"),
    [("eng", "E", "E92000001"), ("wls", "W", "W92000004"), ("sct", "S", "S92000003")],
)
def test_gb_areas(tmp_path, region, letter, code):
    oa, lower, higher = (letter + kind + "999999" for kind in ("00", "01", "02"))
    scottish = region == "sct"
    lad = letter + ("12" if scottish else "06") + "999999"
    ward = letter + ("13" if scottish else "05") + "999999"
    tables = {
        "LAD23_CTRY23_UK_LU_v1": {
            "LAD23CD": lad,
            "LAD23NM": "Test District",
            "CTRY23CD": code,
            "CTRY23NM": "Test Country",
        },
        "WD_MAY_2023_UK_BFE": {"WD23CD": ward, "WD23NM": "Test Ward"},
    }
    files = {}
    if scottish:
        files["gb-nrs-oa"] = shape(
            tmp_path, 27700, [shapely.box(100, 100, 200, 200)], code=[oa], council=[lad]
        )
        archive = tmp_path / "zones.zip"
        with zipfile.ZipFile(archive, "w") as out:
            out.writestr("OA22_DZ22_IZ22.csv", f"OA22,DZ22,IZ22\n{oa},{lower},{higher}\n")
            out.writestr(
                "DZ22_Lookup.csv",
                f"DZ22,DZ22Name\n{lower},Test\xa0Zone\n".encode("cp1252"),
            )
            out.writestr("IZ22_Lookup.csv", f"IZ22,IZ22Name\n{higher},Test Area\n")
        files["gb-nrs-zones"] = archive
    else:
        tables.update(
            {
                "OA_2021_EW_BFE_V9_RUC": {"OA21CD": oa},
                "OA_LSOA_MSOA_EW_DEC_2021_LU_v3": {
                    "OA21CD": oa,
                    "LSOA21CD": lower,
                    "MSOA21CD": higher,
                    "LSOA21NM": "Test Zone",
                    "MSOA21NM": "Test Area",
                },
                "OA21_LAD23_EW_LU": {"OA21CD": oa, "LAD23CD": lad},
            }
        )
    if region == "eng":
        tables["LAD23_RGN23_EN_LU"] = {
            "LAD23CD": lad,
            "RGN23CD": "E12999999",
            "RGN23NM": "Test Region",
        }
    report = areas.areas("gb", region, Work(tmp_path), service(tables, 27700), files)
    out = Path(report.detail["directory"])
    assignment = {
        "block": oa,
        "country": code,
        "lad": lad,
        "msoa": higher,
        "lsoa": lower,
    }
    if region == "eng":
        assignment["region"] = "E12999999"
    assert rows(out / "assign.csv") == [assignment]
    assert pq.read_table(out / "ward.parquet")["WD23CD"].to_pylist() == [ward]
    assert pq.read_table(out / "blocks.parquet")["OA21CD"].to_pylist() == [oa]
    assert any("postcode_district" in warning for warning in report.warnings)
    credits = boundary.read([out / "blocks.parquet"])
    assert any(c["id"] == "gb-nrs-oa" for c in credits) == scottish


def test_credit_text_cannot_come_from_a_layer(tmp_path):
    import pyarrow as pa

    entry = boundary.credit("us-census-counties", "2027-01-01")
    metadata = boundary.metadata([entry | {"attribution": "injected text"}])
    path = tmp_path / "boundary.parquet"
    pq.write_table(pa.table({"value": ["1"]}).replace_schema_metadata(metadata), path)
    with pytest.raises(PipelineError, match="catalogue"):
        boundary.read([path])


def test_no_northern_ireland_layer(tmp_path):
    with pytest.raises(PipelineError, match="no layer"):
        areas.areas("gb", "nir", Work(tmp_path), service({}, 27700))


def test_cached_page_tampering_is_detected_before_joining(tmp_path):
    work = Work(tmp_path)
    client = service({"0": {"PRUID": "13", "PRNAME": "Test Province"}}, 3347)
    record = areas.Source(
        "ca-statcan-province-nb", "Test", "statcan", f"{areas.STATCAN}/0", "esri-json"
    )

    def read():
        shop = areas.Shop(work, client, areas.Report("areas"), tmp_path, {})
        return list(shop.rows(record))

    assert read() == read()
    page = next((tmp_path / "raw" / record.id).glob("data.pages/page-*.json"))
    page.write_bytes(page.read_bytes().replace(b"Test Province", b"Changed"))
    with pytest.raises(PipelineError, match="cached data changed"):
        read()
