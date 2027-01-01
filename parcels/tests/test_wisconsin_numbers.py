"""Synthetic adversarial checks of Wisconsin's municipal parcel number formats."""

import itertools
import json
import re

import pytest

from parcels import schema
from parcels.pipeline.check import check
from parcels.pipeline.conform import conform
from parcels.pipeline.write import write
from parcels.schema.check import check_file
from parcels.tests.pipeline import record, tree
from parcels.tests.test_stages import first, tamper


def municipal(number, county="55133", locality="CITY OF WAUKESHA"):
    return dict.fromkeys(schema.PUBLIC_TEXT) | {
        "country": "us",
        "region": "wi",
        "source_id": "us-wi-statewide",
        "jurisdiction": county,
        "parcel_id": number,
        "locality": locality,
    }


def test_only_listed_municipalities_and_numeric_layouts():
    groups = json.loads((schema.HERE / "public_text.json").read_text())[
        "wisconsin_municipalities"
    ]
    assert {k: len(v) for k, v in groups.items()} == {"55131": 1, "55133": 19}
    for county, codes in groups.items():
        for code, locality in codes.items():
            assert re.fullmatch("[A-Z]{3}[CTV]", code)
            assert not schema.names_a_role(code)
            space, width = (" ", 6) if county == "55131" else ("", 7)
            for length in range(1, 13):
                for separator in ("", " ", "  ", "-", "\t"):
                    row = municipal(code + separator + "9" * length, county, locality)
                    allowed = separator == space and length in (width, width + 3)
                    assert ("parcel_id" not in schema.public_faults(row)) == allowed


@pytest.mark.parametrize(
    "change",
    [
        {"country": "gb"},
        {"region": "zz"},
        {"source_id": "us-wi-test"},
        {"jurisdiction": "55131"},
        {"jurisdiction": "55127"},
        {"locality": None},
        {"locality": "TOWN OF WAUKESHA"},
        {"parcel_id": "ZZZZ9999999"},
        {"parcel_id": "GTNV9999999"},
        {"parcel_id": "wakc9999999"},
        {"parcel_id": "WA KC9999999"},
        {"parcel_id": "Wa.K-C9999999"},
        {"parcel_id": "WA\u200bKC9999999"},
        {"parcel_id": "W A K C9999999"},
        {"parcel_id": "1WA-KC9999999"},
        {"parcel_id": "Q-WA-KC9999999"},
        {"parcel_id": "W7AKC9999999"},
        {"parcel_id": "WAKC９９９９９９９"},
        {"parcel_id": "WAKC9999999\n"},
        {"parcel_id": "WAKC9999999-HEIRS"},
        {"parcel_id": "WAKC9999999A"},
        {"parcel_id": "WAKC9999999#2"},
        {"parcel_id": "WAKC9999999\u200b"},
        {"parcel_id": "Qxfixture WAKC9999999"},
    ],
)
def test_near_misses_do_not_authorise_prose(change):
    assert "parcel_id" in schema.public_faults(municipal("WAKC9999999") | change)


def test_municipal_codes_never_override_owner_or_address_rules():
    row = municipal("WAKC9999999")
    for owner in (
        "WAKC",
        "W.A.K.C.",
        "Xqfixture WÁKC",
        "WA KC",
        "Wxfixture WA-KC",
        "KC WA",
        "C WAK",
    ):
        assert schema.public_faults(row, [owner])["parcel_id"] == "owner name"
    for parts in (("WA", "K", "C"), ("W", "A", "KC"), tuple("WAKC")):
        for order in itertools.permutations(parts):
            for separator in (", ", ".", "’", "-", "\u200b"):
                owner = separator.join(order)
                assert schema.public_faults(row, [owner])["parcel_id"] == "owner name"
    assert "parcel_id" in schema.public_faults(row, address_withheld=True)
    assert "parcel_id" in schema.public_faults(row, ["Waukesha City"])
    assert schema.public_faults(row | {"use_desc": "Disabled veteran"}) == {
        "use_desc": "protected status"
    }


def test_distinctive_single_token_in_public_text():
    for number in ("WAKC9999999", "91"):
        row = municipal(number) | {
            "address": "31 Xqfaux St",
            "street": "Xqfaux St",
            "number": "31",
            "use_desc": "Xqfaux",
        }
        assert set(schema.public_faults(row, ["Xqfaux"])) == {
            "address",
            "street",
            "number",
            "use_desc",
        }
        numeric = row | {
            "address": "31 Xqfaux9 St",
            "street": "Xqfaux9 St",
            "use_desc": "Xqfaux9",
        }
        assert {"address", "street", "use_desc"} <= schema.public_faults(
            numeric, ["Xqfaux"]
        ).keys()
        assert "use_desc" in schema.public_faults(row, ["Xqfaux Quuxtest"])
        assert "street" in schema.public_faults(
            row | {"use_desc": "Quuxtest"}, ["Xqfaux Quuxtest"]
        )
        assert "use_desc" in schema.public_faults(
            row | {"use_desc": "Quuxtest Commercial"}, ["Xqfaux", "Xqfaux Quuxtest"]
        )
        assert not schema.public_faults(row, ["St"])


def test_wisconsin_numbers_at_conform_write_and_both_checkers(work, tmp_path):
    (tmp_path / "synthetic.csv").write_text(
        "ID,COUNTY,CITY,X,Y,WHO,LINE\n"
        "GTNV 999999,55131,VILLAGE OF GERMANTOWN,-87.50,43.2,Xqfixture,9 Examplewood St\n"
        "WAKC9999999,55133,CITY OF WAUKESHA,-87.51,43.2,Xqfixture,9 Examplewood St\n"
        "WAKC9999998,55133,CITY OF WAUKESHA,-87.52,43.2,Xqfixture,9 Examplewood St\n"
        "WAKC9999997,55133,CITY OF WAUKESHA,-87.53,43.2,Xqfixture,\n"
        "ZZZZ9999996,55133,CITY OF WAUKESHA,-87.54,43.2,Xqfixture,9 Examplewood St\n"
        "WAKC9999995,55133,CITY OF WAUKESHA,-87.55,43.2,WA KC,9 Examplewood St\n"
        "WAKC9999995,55133,CITY OF WAUKESHA,-87.56,43.2,Xqfixture,9 Examplewood St\n"
    )
    path = record(
        tmp_path,
        "us-wi-statewide",
        "synthetic.csv",
        "csv",
        {
            "srs": "EPSG:4326",
            "parcel_id": "ID",
            "jurisdiction": "COUNTY",
            "locality": "CITY",
            "owner_name": "WHO",
            "address": "LINE",
        },
        coverage={"region": "wi"},
        access={"geometry": {"x": "X", "y": "Y"}},
        status="candidate",
    )
    (tmp_path / "extra.csv").write_text(
        "ID,WHO,Y\nWAKC9999998,KC W A,2011\nWAKC9999998,Xqfixture,2025\n"
    )
    extra = record(
        tmp_path,
        "us-wi-extra",
        "extra.csv",
        "csv",
        {"owner_name": "WHO", "roll_year": "Y"},
        coverage={"region": "wi"},
        joins="us-wi-statewide",
        join_key={"table": "ID", "geometry": "ID"},
        latest="roll_year",
        status="candidate",
    )
    counts = conform(path, work, tables=[extra]).counts
    assert counts["publicRowsDroppedOwnerName"] == 3
    assert counts["publicRowsDroppedFreeText"] == 2
    write(path, work)
    assert len(tree(work, "full")) == 7
    assert set(tree(work, "normalised")) == {
        "us/55131/GTNV 999999",
        "us/55133/WAKC9999999",
    }
    assert not check(work).counts["problems"]
    assert not check(work, [work.path("normalised")]).counts["problems"]
    file = next(work.path("normalised").rglob("jurisdiction=55133/*.parquet"))
    assert not check_file(file)
    tamper(file, first(locality="TOWN OF WAUKESHA"))
    assert any("parcel_id must be withheld" in e for e in check_file(file))
    assert any(
        "parcel_id must be withheld" in p["rule"]
        for p in check(work, [work.path("normalised")]).detail["problems"]
    )
