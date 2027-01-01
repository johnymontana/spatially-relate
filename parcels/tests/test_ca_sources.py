"""Joins, identifiers and privacy boundaries of the Canadian source records."""

import datetime
import json
from pathlib import Path

import duckdb
import pyarrow as pa
import pyarrow.parquet as pq
import pytest

from parcels.pipeline.record import load, tables_of

CA = Path(__file__).resolve().parents[1] / "sources/ca"


def test_vancouver_joins_only_the_title_number():
    parcels = load(CA / "bc/parcels.json")
    assert parcels.conform["parcel_id"] == {"fallback": ["PID_FORMATTED", "PIN"]}
    assert tables_of(parcels) == []
    [tax] = tables_of(parcels, [CA / "bc/vancouver-tax-report.json"])
    assert tax.join_fields("geometry") == ["PID_FORMATTED"]
    assert tax.parts_of(tax.access["year"] + 1) != tax.parts


def test_new_brunswick_maps_are_alternatives():
    assessment = load(CA / "nb/assessment.json")
    parcels = load(CA / "nb/parcels.json")
    assert not tables_of(assessment) and not tables_of(parcels)
    assert assessment.jurisdiction == parcels.jurisdiction == "13"
    assert assessment.conform["parcel_id"] != parcels.conform["parcel_id"]
    assert {"address", "use_desc", "last_sale_price", "last_sale_date"}.isdisjoint(
        assessment.conform
    )


def test_quebec_reads_one_vintage_and_skips_ambiguous_jurisdictions():
    points = load(CA / "qc/roll-points.json")
    addresses, units = tables_of(points)
    assert points.parts == addresses.parts == units.parts
    assert addresses.join_fields("geometry") == units.join_fields("geometry") == ["id_provinc"]
    codes = points.lookup(points.conform["jurisdiction"])
    assert "13062" not in codes
    assert "use_desc" not in units.conform and units.withheld_use


def test_nova_scotia_joins_on_the_account_and_has_no_sale_fields():
    points = load(CA / "ns/accounts.json")
    assert points.access["geometry"] == {"x": "x_coord", "y": "y_coord"}
    assert points.jurisdiction == "12"
    tables = tables_of(points)
    assert len(tables) == 2
    for table in tables:
        assert table.join_fields("table") == table.join_fields("geometry") == ["aan"]
        assert not any(column.startswith("last_sale") for column in table.conform)


def test_registry_map_alone_cannot_replace_assessment_keys():
    from parcels.pipeline.release import _terms
    from parcels.pipeline.work import PipelineError

    registry = load(CA / "nb/parcels.json")
    with pytest.raises(PipelineError, match="collide with assessment accounts"):
        _terms(registry, registry.source_entry("2027-01-01", None))
    assessment = load(CA / "nb/assessment.json")
    assert {"address", "number", "street", "unit", "postcode"}.isdisjoint(assessment.conform)
    assert not any(c.startswith("last_sale_") for c in assessment.conform)
    assert assessment.conform["locality"]["field"] == "TA_Desc"
    assert not any("location" in str(value).lower() for value in assessment.conform.values())
    credit = assessment.source_entry("2027-01-01", None)
    with pytest.raises(PipelineError, match="nobody has reviewed"):
        _terms(assessment, credit)
    for key, value in (
        ("use_desc", "Location"),
        ("locality", {"field": "Location"}),
        ("parcel_id", {"field": "Pan", "lookup": {"00000000": "11111111"}}),
        ("use_class", {"field": "Descript", "lookup": "different"}),
    ):
        changed = load(CA / "nb/assessment.json")
        changed.conform[key] = value
        with pytest.raises(PipelineError, match="requires the assessment"):
            _terms(changed, credit)


def test_new_brunswick_checks_the_actual_files_and_every_credit(tmp_path):
    from parcels.pipeline.release import describe
    from parcels.pipeline.work import PipelineError
    from parcels.pipeline.write import partition
    from parcels.tests.releases import CURRENT

    template = pq.ParquetFile(next((CURRENT / "country=ca").rglob("part-*.parquet"))).read()
    [credit, *_] = json.loads(template.schema.metadata[b"parcels:sources"])
    assessment = "ca-nb-assessment"
    blocked = {
        "address": "1 Test Way", "number": "1", "street": "Test Way", "unit": "1",
        "use_code": "Z", "use_desc": "Test location", "owner_name": "Fixture LLC",
        "postcode": "X0X 0X0", "last_sale_year": 2026, "last_sale_month": 1,
        "last_sale_date": datetime.date(2026, 1, 1), "last_sale_price": 0.0,
    }
    path = partition(tmp_path, "ca", "nb", "13")
    path.parent.mkdir(parents=True)

    def write_case(ids=(assessment,), **changes):
        values = dict.fromkeys(blocked) | {
            "source_id": assessment, "region": "nb", "jurisdiction": "13",
        } | changes
        table = template
        for name, value in values.items():
            field = table.schema.field(name)
            column = pa.array([value] * table.num_rows, type=field.type)
            table = table.set_column(table.schema.get_field_index(name), field, column)
        credits = [credit | {"id": id} for id in ids]
        metadata = table.schema.metadata | {b"parcels:sources": json.dumps(credits).encode()}
        pq.write_table(table.replace_schema_metadata(metadata), path)

    with duckdb.connect() as con:
        write_case()
        assert describe(con, tmp_path)[0][0]["source_ids"] == [assessment]
        for credit_ids, changes in [
            (["ca-nb-example"], {"source_id": "ca-nb-example"}),
            ([assessment, "ca-nb-example"], {}),
            ([assessment], {"source_id": "ca-nb-example"}),
            ([assessment], {"region": "zz"}),
            ([assessment], {"jurisdiction": "99"}),
        ]:
            write_case(credit_ids, **changes)
            with pytest.raises(PipelineError, match="only assessment"):
                describe(con, tmp_path)
        for field, value in blocked.items():
            write_case(**{field: value})
            with pytest.raises(PipelineError, match="excludes sales and free-text"):
                describe(con, tmp_path)
