"""Synthetic checks of the New Jersey parcel numbers that end in a word (ADR 0115)."""

import json

import pytest

from parcels import schema
from parcels.pipeline.check import check
from parcels.pipeline.conform import conform
from parcels.pipeline.write import write
from parcels.schema.check import check_file
from parcels.tests.pipeline import record, tree
from parcels.tests.test_stages import tamper


def numbered(number, county="34013"):
    return dict.fromkeys(schema.PUBLIC_TEXT) | {
        "country": "us",
        "region": "nj",
        "source_id": "us-nj-parcels-modiv",
        "jurisdiction": county,
        "parcel_id": number,
    }


def test_the_qualifiers_are_two_words_that_name_nobody():
    found = json.loads((schema.HERE / "public_text.json").read_text())["new_jersey_qualifiers"]
    assert set(found) == {"CONDO", "QFARM"}
    assert not any(schema.names_a_role(code) for code in found)


@pytest.mark.parametrize("number", ["9_9", "9.99_9", "9_9.99", "99999.99_999.01"])
@pytest.mark.parametrize("qualifier", ["CONDO", "QFARM"])
def test_every_county_accepts_its_own_numbers(number, qualifier):
    for code in range(1, 22):
        full = f"{code:02}99_{number}_{qualifier}"
        for other in range(1, 22):
            row = numbered(full, str(34000 + 2 * other - 1))
            assert ("parcel_id" in schema.public_faults(row)) == (code != other)


@pytest.mark.parametrize(
    "change",
    [
        {"country": "gb"},
        {"region": "zz"},
        {"source_id": "us-nj-test"},
        {"jurisdiction": "34015"},
        {"jurisdiction": None},
        {"parcel_id": "0099_9_9_QFARM", "jurisdiction": "33999"},
        {"parcel_id": "2299_9_9_QFARM", "jurisdiction": "34043"},
        {"parcel_id": "0799_9_9_ZZZZ"},
        {"parcel_id": "0799_9_9_qfarm"},
        {"parcel_id": "0799_9_9_QFARMS"},
        {"parcel_id": "0799_9_9_Q FARM QFARM"},
        {"parcel_id": "0799_9_9_QFARM_QFARM"},
        {"parcel_id": "0799_9_9_QFARM_C0001"},
        {"parcel_id": "0799_9_9A_QFARM"},
        {"parcel_id": "0799_9._9_QFARM"},
        {"parcel_id": "0799_9.9.9_9_QFARM"},
        {"parcel_id": "0799_QFARM"},
        {"parcel_id": "0799__9_QFARM"},
        {"parcel_id": "0799-9-9-QFARM"},
        {"parcel_id": "0799_9_9_QFARM\n"},
        {"parcel_id": "0799_9_9_QFARM\u200b"},
        {"parcel_id": " 0799_9_9_QFARM"},
        {"parcel_id": "0799_９_9_QFARM"},
        {"parcel_id": "0799_9_Xqfixture_QFARM"},
        {"parcel_id": "0799_9_9_QFARM HEIRS"},
    ],
)
def test_near_misses_stay_out(change):
    assert "parcel_id" in schema.public_faults(numbered("0799_9_9_QFARM") | change)


@pytest.mark.parametrize(
    "owner", ["QFARM", "Q.F.A.R.M.", "Q FARM", "FARM, Q", "Xqfixture QF-ARM", "ARM QF", "R M QFA"]
)
def test_an_owner_who_spells_the_qualifier_wins(owner):
    row = numbered("0799_9_9_QFARM")
    assert schema.public_faults(row, [owner])["parcel_id"] == "owner name"
    assert "parcel_id" not in schema.public_faults(row, ["Xqfixture Quuxtest"])


def test_the_other_rules_still_apply():
    row = numbered("0799_9_9_CONDO") | {"use_desc": "Disabled veteran"}
    assert schema.public_faults(row) == {"use_desc": "protected status"}


def test_new_jersey_numbers_at_conform_write_and_check(work, tmp_path):
    (tmp_path / "synthetic.csv").write_text(
        "ID,COUNTY,X,Y\n"
        "0799_9_9,34013,-74.20,40.8\n"
        "0799_9_9_QFARM,34013,-74.21,40.8\n"
        "0799_9_9.01_CONDO,34013,-74.22,40.8\n"
        "0799_9_9A_QFARM,34013,-74.23,40.8\n"
        "0899_9_9_QFARM,34013,-74.24,40.8\n"
    )
    path = record(
        tmp_path,
        "us-nj-parcels-modiv",
        "synthetic.csv",
        "csv",
        {"srs": "EPSG:4326", "parcel_id": "ID", "jurisdiction": "COUNTY"},
        coverage={"region": "nj"},
        access={"geometry": {"x": "X", "y": "Y"}},
    )
    assert conform(path, work, tables=[]).counts["publicRowsDroppedFreeText"] == 2
    write(path, work)
    assert len(tree(work, "full")) == 5
    assert set(tree(work, "normalised")) == {
        "us/34013/0799_9_9",
        "us/34013/0799_9_9_QFARM",
        "us/34013/0799_9_9.01_CONDO",
    }
    assert not check(work).counts["problems"]
    assert not check(work, [work.path("normalised")]).counts["problems"]
    file = next(work.path("normalised").rglob("jurisdiction=34013/*.parquet"))
    assert not check_file(file)
    tamper(file, lambda rows, _: [r | {"source_id": "us-nj-test"} for r in rows])
    assert any("parcel_id must be withheld" in e for e in check_file(file))
