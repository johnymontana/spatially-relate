"""An invented TxGIO layout on the fixture lattice."""

import json
import zipfile

import numpy as np
import pyogrio
import shapely

from parcels.pipeline.conform import conform
from parcels.pipeline.record import load
from parcels.pipeline.write import write
from parcels.sources.verify_texas import RECORD, main
from parcels.tests.pipeline import lot, source, table, tree


def test_private_county_summary(tmp_path, capsys):
    record = load(RECORD)
    assert record.address_fields == ["SITUS_NUM", "SITUS_STRE", "SITUS_ST_1", "SITUS_ST_2"]
    fields = {
        "Prop_ID": ["1", "2", "3"],
        "OWNER_NAME": ["*** CONFIDENTIAL ***", "Quuxleaf Quuxroot", "UNKNOWN"],
        "SITUS_NUM": ["NULL", "N/A", "N\\A"],
        "YEAR_BUILT": ["1000", "1799", "26"],
        "LEGAL_DESC": ["Private sentinel", None, None],
    }
    for key in [
        "SITUS_STRE",
        "SITUS_ST_1",
        "SITUS_ST_2",
        "SITUS_CITY",
        "SITUS_ZIP",
        "STAT_LAND_",
        "TAX_YEAR",
        "LAND_VALUE",
        "IMP_VALUE",
        "MKT_VALUE",
        "LEGAL_AREA",
        "MAIL_LINE1",
        "MAIL_LINE2",
        "MAIL_CITY",
        "MAIL_STAT",
        "MAIL_ZIP",
    ]:
        fields[key] = [None, None, None]
    pyogrio.raw.write(
        tmp_path / "invented.shp",
        geometry=np.array([shapely.to_wkb(lot(i)) for i in range(3)], dtype=object),
        field_data=[np.array(v, object) for v in fields.values()],
        fields=np.array(list(fields), object),
        driver="ESRI Shapefile",
        encoding="UTF-8",
        geometry_type="Polygon",
        crs="EPSG:4326",
    )
    sample = tmp_path / "sample.zip"
    with zipfile.ZipFile(sample, "w") as archive:
        for p in tmp_path.glob("invented.*"):
            archive.write(p, p.name)
    scratch = tmp_path / "private"
    scratch.mkdir()
    args = ["48001", str(sample), "--scratch", str(scratch), "--layer"]
    assert main([*args, "invented"]) == 0
    out = capsys.readouterr()
    assert not out.err and "Quuxleaf" not in out.out and "sentinel" not in out.out
    evidence = json.loads(out.out)
    assert evidence["features"] == 3
    assert evidence["fieldSpellings"]["PROP_ID"] == "Prop_ID"
    assert evidence["projection"] == "EPSG:4326" and evidence["encoding"] == "utf-8"
    assert evidence["redactions"]["*** CONFIDENTIAL ***"] == 1
    assert evidence["ownerNulls"]["UNKNOWN"] == 1
    assert evidence["yearPlaceholders"] == {"1000": 1, "1799": 1, "9999": 0}
    assert set(evidence["nullCells"].values()) == {1}
    assert evidence["public"]["fillPercent"]["year_built"] == 33.33
    assert evidence["public"]["fillPercent"]["owner_name"] == 0
    assert evidence["full"]["fillPercent"]["owner_name"] == 33.33
    assert evidence["redactedAddresses"] == 3
    assert main([*args, "wrong"]) == 1
    out = capsys.readouterr()
    assert not out.out and "invented" not in out.err and str(sample) not in out.err
    with zipfile.ZipFile(sample, "w") as archive:
        for p in tmp_path.glob("invented.*"):
            if p.suffix != ".prj":
                archive.write(p, p.name)
    assert main([*args, "invented"]) == 1
    out = capsys.readouterr()
    assert not out.out and "PipelineError" in out.err
    assert not list(scratch.iterdir())


def test_missing_situs_stays_private_after_join(tmp_path, work):
    record = load(RECORD)
    fields = dict.fromkeys(record.address_fields, "N/A")
    path = source(
        tmp_path,
        [({"ID": "1", **fields}, lot(0))],
        {key: record.conform[key] for key in ("street", "number")},
        withheld=record.data["withheld"],
        nulls=record.data["nulls"],
    )
    table(tmp_path, "other", "ID,SITE\n1,24 Examplewood Road\n", {"address": "SITE"})
    conform(path, work)
    write(path, work)
    assert tree(work, "normalised")["us/99001/1"]["address"] is None
    assert tree(work, "full")["us/99001/1"]["address"] == "24 Examplewood Road"
