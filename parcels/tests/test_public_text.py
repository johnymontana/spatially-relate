"""Public text controls with invented names and a fixed sample of address forms."""

import random
import string

from parcels import schema

# One observation per form. Vary structure, not just the house number.
# The sample measures regressions on ordinary syntax, not population prevalence.
ORDINARY = (
    # US urban, directional grids, units, split house numbers, unnumbered streets.
    "24 Examplewood St",
    "17A Examplewood Ave NE",
    "102 S Examplewood Blvd",
    "482 W Examplewood Circle Apt 3B",
    "81-83 Examplewood Dr #4",
    "3 1/2 Examplewood Road",
    "23 Examplewood Estates Ct Unit A",
    "9 Examplewood Terrace, Suite 302",
    "5 Examplewood Pkwy Bldg 2",
    "20 Examplewood Pl Floor 4",
    "27 Examplewood Ln Lot 6",
    "129 Examplewood Way Rear",
    "94 W 83rd St",
    "100 N 200 E",
    "42 Examplewood Broadway",
    "Examplewood Loop",
    # Rural routes, fire numbers, highways and access roads.
    "N1234 County Road A",
    "W523N891 Examplewood Rd",
    "RR 3 Box 127",
    "Rural Route 6 Box 111",
    "County Highway XX",
    "123 State Hwy 51",
    "845 CTH ZZ",
    "88 STH 50",
    "101 US Highway 2 E",
    "US 12/18",
    "95 FM 912",
    "104 CR 21",
    "Box 7 Route 9",
    "23 Route 45 Frontage Rd",
    "1386 Examplewood Spur",
    "512 Old Examplewood Pike",
    # Canada, including French types before the street and accented text.
    "15-120 Examplewood Street",
    "100 Examplewood Cres NW",
    "Unit 7 431 Examplewood Avenue",
    "15 Examplewood Close SE",
    "224 Examplewood Gate",
    "322 Examplewood Drive West",
    "42 3e Avenue",
    "15 rue de l'Exemple",
    "87, chemin des Exemples",
    "24 montée de l'Exemple",
    "9 rang de l'Exemple",
    "101 boulevard de l'Exemple app. 3",
    "Rue de l'Exemple",
    "41 Examplewood Heights",
    "233 Examplewood Concession Road",
    "26 Examplewood Gardens",
    # Britain, including flats, named buildings and streets without a type.
    "Flat 3, 12 Examplewood Close",
    "Flat 4B Examplewood House, Sample Lane",
    "21A Examplewood Mews",
    "19 Examplewood Square",
    "13 Examplewood High Street",
    "5 The Examplewoods",
    "21 Examplewood",
    "7 Examplewood Crescent",
    "11 Examplewood Wynd",
    "8 Examplewood Quay",
    "Examplewood Cottage, Sample Road",
    "Examplewood Farm, Sample Lane",
    "Ground Floor Flat, 14 Examplewood Terrace",
    "2/1 31 Examplewood Place",
    "16-18 Examplewood Walk",
    "3 Examplewood Court, Sample Street",
)


def test_ordinary_address_withholding_rate():
    held = []
    for address in ORDINARY:
        row = dict.fromkeys(schema.PUBLIC_TEXT)
        row.update(parcel_id="0008", address=address, locality="Fixtureton")
        faults = schema.public_faults(row, ["Quuxleaf Quuxroot"])
        if faults:
            held.append((address, faults))
    assert len(held) / len(ORDINARY) < 0.02, held


def test_two_tokens_in_any_order_are_withheld():
    rng = random.Random(298)
    for _ in range(128):
        # Select two tokens from a three-token owner. The omitted one may be in
        # any position. The alternate source may be listed before this owner.
        tokens = [
            "Qx" + "".join(rng.choices(string.ascii_lowercase, k=5)) for _ in range(3)
        ]
        owners = [" ".join(tokens), "Otherfixture Elsefixture"]
        rng.shuffle(owners)
        a, b = rng.sample(tokens, 2)
        sep = rng.choice([" ", "  ", ", ", "-", "/", "_"])
        embedded = f"{a.upper()}{sep}{b.lower()}"
        for field in ("parcel_id", *schema.PUBLIC_TEXT):
            row = dict.fromkeys(schema.PUBLIC_TEXT)
            row.update(parcel_id="0008", address="42 Examplewood Road")
            row[field] = f"42 {embedded} Road" if field == "address" else embedded
            faults = schema.public_faults(row, owners)
            assert field in faults, (field, faults)


def test_rule_examples_and_ambiguous_spellings():
    import json

    cases = json.loads((schema.HERE / "public_text.json").read_text())
    for case in cases["name_cases"]:
        assert schema.holds_name(case["text"], case["name"]) == case["holds"]
    for case in cases["address_cases"]:
        assert schema.address_fault(case["text"], True) == case["fault"]
    for case in cases["use_cases"]:
        assert schema.names_protected_status(case["text"]) == case["protected"]
    for text, name in [
        ("Qx'Vuxfaux", "Qx Vuxfaux"),
        ("Qx Vuxfaux", "QxVuxfaux"),
        ("Qx Qx", "Qx Qx"),
        ("Qx\u200btest–Vuxfaux", "Qxtest Vuxfaux"),
        ("Q Z Vuxfaux", "Q Vuxfaux"),
    ]:
        assert schema.holds_name(text, name)


def test_public_decisions_survive_joins_suppression_and_check(work, tmp_path):
    import json

    from parcels.pipeline.check import check
    from parcels.pipeline.conform import conform
    from parcels.pipeline.suppress import suppress
    from parcels.pipeline.write import write
    from parcels.tests.pipeline import lot, source, table, tree
    from parcels.tests.test_stages import listed, tamper

    rows = [
        ({"ID": "01", "LINE": "", "WHO": "Otherfixture Elsefixture"}, lot(1)),
        ({"ID": "02", "LINE": "12 Qxtest Vuxfaux Rd", "WHO": None}, lot(2)),
        ({"ID": "03", "LINE": "7 Sample Ln", "WHO": None}, lot(3)),
        ({"ID": "Qxtest HEIRS DB 3", "LINE": "7 Sample Ln", "WHO": None}, lot(3)),
        ({"ID": "Vuxfaux", "LINE": "7 Sample Ln", "WHO": None}, lot(4)),
    ]
    record = source(tmp_path, rows, {"address": "LINE", "owner_name": "WHO"})
    table(
        tmp_path,
        "roll",
        "ID,LINE,USE,Y\n01,12 Examplewood Road,ZZ,2011\n"
        "01,12 Examplewood Road,RC,2022\n03,7 Sample Ln,Disabled veteran,2022\n",
        {"address": "LINE", "use_desc": "USE", "roll_year": "Y"},
        latest="roll_year",
        withheld={"use": {"values": ["ZZ"]}},
    )
    table(
        tmp_path,
        "owners",
        "ID,P,Y\n02,Vuxfaux Qxtest,2012\n02,Elsefixture,2022\n",
        {"owner_name": "P", "roll_year": "Y"},
        latest="roll_year",
    )
    report = conform(record, work)
    assert report.counts["publicRowsDroppedRole"] == 1
    assert report.counts["publicRowsDroppedFreeText"] == 1
    assert write(record, work).counts["publicParcels"] == 3
    suppress(work, listed(tmp_path, "key\nus/99001/99\n"))
    rows = tree(work, "normalised")
    assert all(row["use_desc"] is None for row in rows.values())
    assert rows["us/99001/01"]["address"] is None
    assert rows["us/99001/02"]["address"] is None
    assert rows["us/99001/03"]["stack_lead"]
    assert rows["us/99001/03"]["stack_size"] == 1
    assert tree(work, "full")["us/99001/01"]["address"] == "12 Examplewood Road"
    assert check(work).counts["problems"] == 0
    assert check(work, [work.path("normalised")]).detail["withoutFullProfile"]

    def restore(rows, _):
        for row in rows:
            if row["parcel_id"] == "01":
                row.update(address="12 Examplewood Road", use_desc="RC")
            if row["parcel_id"] == "02":
                row["address"] = "12 Qxtest Vuxfaux Rd"

    tamper(next(work.path("normalised").rglob("*.parquet")), restore)
    result = check(work, [work.path("normalised")], [work.path("full")])
    assert any(
        p["rows"] == 2 and "restores" in p["rule"] for p in result.detail["problems"]
    )
    assert "Vuxfaux" not in json.dumps(result.as_dict())


def test_split_owner_removes_whole_address_line():
    row = dict.fromkeys(schema.PUBLIC_TEXT)
    row.update(
        parcel_id="0008",
        number="12",
        unit="3",
        street="Quuxleaf Road",
        address="12 Quuxleaf Road",
        locality="Quuxroot",
    )
    faults = schema.public_faults(row, ["Quuxleaf Quuxroot"])
    assert set(faults) == {*schema.ADDRESS_LINE, "locality"}
    remaining = row | dict.fromkeys(faults)
    assert not schema.public_faults(remaining, ["Quuxleaf Quuxroot"])


def test_rewrite_partial_address_decision_and_reject_restored_line(work, tmp_path):
    import pyarrow as pa
    import pyarrow.parquet as pq

    from parcels.pipeline.check import check
    from parcels.pipeline.conform import PUBLIC_WITHHELD, conform
    from parcels.pipeline.write import write
    from parcels.tests.pipeline import lot, source, tree
    from parcels.tests.test_stages import tamper

    columns = {
        "number": "N",
        "street": "ST",
        "unit": "U",
        "locality": "CITY",
        "owner_name": "WHO",
    }
    row = {
        "ID": "01",
        "N": "42",
        "ST": "Quuxleaf Road",
        "U": "7",
        "CITY": "Quuxroot",
        "WHO": "Quuxleaf Quuxroot",
    }
    record = source(tmp_path, [(row, lot(1))], columns)
    conform(record, work)
    path = next(work.path("conformed").glob("*.parquet"))
    data = pq.read_table(path)
    assert set(data[PUBLIC_WITHHELD][0].as_py()) == {*schema.ADDRESS_LINE, "locality"}

    # An older harvest marked just the fields containing tokens.
    field = data.schema.field(PUBLIC_WITHHELD)
    old = pa.array([["street", "address", "locality"]], type=field.type)
    pq.write_table(
        data.set_column(data.schema.get_field_index(PUBLIC_WITHHELD), field, old), path
    )
    write(record, work)
    public = tree(work, "normalised")["us/99001/01"]
    assert all(public[c] is None for c in schema.ADDRESS_LINE)
    assert tree(work, "full")["us/99001/01"]["number"] == "42"
    assert not check(work).counts["problems"]

    def restore(rows, _):
        rows[0]["number"] = "42"

    tamper(next(work.path("normalised").rglob("*.parquet")), restore)
    assert any("restores" in p["rule"] for p in check(work).detail["problems"])

    # Check a file produced before the rewrite fix as well. Its private
    # decision lists only fields that directly carried tokens.
    audit = next(work.path("privacy").glob("*.parquet"))
    data = pq.read_table(audit)
    pq.write_table(data.set_column(data.schema.get_field_index(PUBLIC_WITHHELD), field, old), audit)
    assert any("restores" in p["rule"] for p in check(work).detail["problems"])
