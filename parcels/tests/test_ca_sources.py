"""Joins, identifiers and privacy boundaries of the Canadian source records."""

from pathlib import Path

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
    import pytest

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
