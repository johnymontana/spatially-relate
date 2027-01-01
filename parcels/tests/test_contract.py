"""The parcel contract: the schema files, the reference page and the fixtures agree."""

import copy
import csv
import json
import re
import subprocess
import sys
from pathlib import Path

import jsonschema
import pyarrow.parquet as pq
import pyogrio
import pytest
import shapely

from parcels import schema
from parcels.schema.check import check_file, check_rows

ROOT = Path(__file__).resolve().parents[2]
FIXTURES = ROOT / "fixtures/parcels"
FILES = sorted(FIXTURES.glob("*/country=*/region=*/jurisdiction=*/part-*.parquet"))
RECORDS = sorted((FIXTURES / "sources").rglob("*.json"))
US = "country=us/region=zz/jurisdiction=99001/part-0.parquet"
VALIDATOR = jsonschema.Draft202012Validator(schema.source_schema())


def rows(path: Path) -> list[dict]:
    return pq.ParquetFile(path).read().to_pylist()


def relative(path: Path) -> str:
    return path.relative_to(FIXTURES).as_posix()


# --- the schema files --------------------------------------------------------------------


def test_columns_are_well_formed():
    types = json.loads((schema.HERE / "columns.json").read_text())["types"]
    names = [c["name"] for c in schema.columns()]
    assert len(set(names)) == len(names)
    properties = [c["property"] for c in schema.columns() if c["property"]]
    assert len(set(properties)) == len(properties)
    # The importer computes these from the geometry.
    assert not {"loc", "geom", "geomType", "bbox", "areaM2", "perimeterM"} & set(properties)
    for c in schema.columns():
        assert re.fullmatch(r"[a-z][a-z0-9]*(_[a-z0-9]+)*", c["name"])
        assert c["type"] in types, c["name"]
        assert c["profile"] in schema.PROFILES
        assert c["description"].endswith(".") and c["example"] is not None, c["name"]
        assert not (c["required"] and c["profile"] == "full")
        if "enum" in c:
            assert c["example"] in c["enum"]
        if "pattern" in c:
            assert re.fullmatch(c["pattern"], c["example"])


def test_areas_match_the_area_columns():
    columns = {c["name"]: c for c in schema.columns() if c["group"] == "area"}
    areas = {a["column"]: a for a in schema.areas()}
    assert list(columns) == list(areas)
    for name, a in areas.items():
        assert name == f"area_{a['kind']}"
        c = columns[name]
        for shared in ("property", "country", "description", "example"):
            assert c[shared] == a[shared], name
        assert a["pattern"].startswith("^") and a["pattern"].endswith("$")
        assert set(a["source"]) == {"name", "license", "url"}
        found, code = schema.parse_area(f"{a['country']}/{a['kind']}/{a['example']}")
        assert (found, code) == (a, a["example"])


@pytest.mark.parametrize("bad", ["us/county/5502", "us/zip/53703", "ca/county/55025", "55025"])
def test_a_bad_area_selector_is_refused(bad):
    with pytest.raises(ValueError):
        schema.parse_area(bad)


def test_the_reference_page_matches_the_schema():
    text = (schema.HERE / "parcel.md").read_text(encoding="utf-8")
    assert schema.rendered_reference(text) == text, "run python3 -m parcels.schema"
    assert f"schema version **{schema.version()}**" in text
    table = text.split("<!-- begin columns -->")[1].split("<!-- end columns -->")[0]
    listed = re.findall(r"^\| `([a-z0-9_]+)` \|", table, re.MULTILINE)
    assert listed == [c["name"] for c in schema.columns()]


def test_the_owner_key_examples_hold():
    text = (schema.HERE / "parcel.md").read_text(encoding="utf-8")
    examples = re.findall(
        r"^\| `(.+)` \| `(.+)` \| `(owner/99001/[0-9a-f]{16})` \|$", text, re.MULTILINE
    )
    assert len(examples) >= 4
    for name, normalised, key in examples:
        assert schema.normalise_owner_name(name) == normalised
        assert schema.owner_key("99001", name) == key
    assert schema.owner_key("99001", " .-' ") is None


def test_the_stored_form_is_stable():
    clockwise = shapely.Polygon([(0, 0), (0, 1.00000004), (1, 1), (1, 0)])
    once = schema.canonical_geometry(shapely.MultiPolygon([clockwise]))
    assert once.geom_type == "Polygon" and once.exterior.is_ccw
    assert once.bounds == (0, 0, 1, 1)
    assert schema.canonical_geometry(once).wkb == once.wkb
    shifted = shapely.Polygon([(1, 0), (1, 1), (0, 1), (0, 0)])
    assert schema.stack_id("us", "99001", shifted) == schema.stack_id("us", "99001", once)
    assert schema.stack_id("us", "99003", shifted) != schema.stack_id("us", "99001", once)


# --- the normalised fixtures -------------------------------------------------------------


@pytest.mark.parametrize("path", FILES, ids=relative)
def test_a_normalised_file_keeps_the_contract(path):
    assert check_file(path) == []


def test_the_fixtures_cover_the_shapes():
    assert len(FILES) == 5
    us = rows(FIXTURES / "normalised" / US)
    for name in ("owner_kind", "use_class"):
        assert {r[name] for r in us} == set(schema.column(name)["enum"])
    assert sorted(r["stack_size"] for r in us)[-3:] == [3, 3, 3]
    assert sum(r["key"].endswith("#2") for r in us) == 1
    kinds = {shapely.from_wkb(r["geometry"]).geom_type for f in FILES for r in rows(f)}
    assert kinds == {"Polygon", "MultiPolygon", "Point"}


def test_the_public_file_differs_from_the_full_one_only_by_what_it_withholds():
    public, full = (rows(FIXTURES / p / US) for p in ("normalised", "full"))
    assert any(r["owner_name"] and r["owner_kind"] == "individual" for r in full)
    for p, f in zip(public, full, strict=True):
        withheld = f["owner_kind"] not in ("government", "company")
        expected = {k: v for k, v in f.items() if k in p}
        assert p == expected | ({"owner_name": None} if withheld else {})


def test_the_checker_finds_each_kind_of_fault():
    good = rows(FIXTURES / "normalised" / US)
    assert check_rows(good, "public") == []
    lone = next(i for i, r in enumerate(good) if r["stack_size"] == 1 and r["total_value"])
    stacked = next(i for i, r in enumerate(good) if r["stack_size"] == 3)
    person = next(i for i, r in enumerate(good) if r["owner_kind"] == "individual")
    faults = [
        (lone, {"retrieved": None}, "retrieved is null"),
        (lone, {"id": "other"}, "id is"),
        (lone, {"parcel_id": "other"}, "key is not"),
        (lone, {"use_class": "shed"}, "use_class is"),
        (lone, {"address": ""}, "empty string"),
        (lone, {"currency": None}, "money without a currency"),
        (lone, {"value_kind": None}, "value_kind"),
        (lone, {"area_county": "9900"}, "area_county"),
        (lone, {"area_da": "99010001"}, "area_da is set"),
        (lone, {"jurisdiction": "9900"}, "jurisdiction"),
        (lone, {"stack_size": 2}, "stack_size"),
        (lone, {"geometry": b"no"}, "not WKB"),
        (lone, {"bbox": {"xmin": 0, "ymin": 0, "xmax": 1, "ymax": 1}}, "bbox does not cover"),
        (stacked, {"stack_id": None}, "stack_id"),
        (stacked, {"stack_lead": not good[stacked]["stack_lead"]}, "stack_lead"),
        (person, {"owner_name": "Jordan Example"}, "an owner name with owner_kind individual"),
    ]
    for index, change, message in faults:
        bad = copy.deepcopy(good)
        bad[index].update(change)
        assert any(message in p for p in check_rows(bad, "public")), change
    assert any("key is not unique" in p for p in check_rows(good + good[:1], "public"))


# --- the source records and the raw source -----------------------------------------------


@pytest.mark.parametrize("path", RECORDS, ids=relative)
def test_a_fixture_source_record_is_valid(path):
    assert [e.message for e in VALIDATOR.iter_errors(json.loads(path.read_text()))] == []


def test_the_source_schema_maps_exactly_the_mapped_columns():
    jsonschema.Draft202012Validator.check_schema(schema.source_schema())
    names = schema.source_schema()["properties"]["conform"]["propertyNames"]["enum"]
    assert names == ["srs"] + schema.mapped_columns()


def record(name: str) -> dict:
    return json.loads((FIXTURES / "sources/us/zz" / name).read_text())


@pytest.mark.parametrize(
    ("name", "change"),
    [
        ("parcels.json", lambda r: r["license"].pop("reviewed")),
        ("parcels.json", lambda r: r["license"].update(attribution=True)),
        ("parcels.json", lambda r: r["license"].update({"class": "attribution"})),
        ("parcels.json", lambda r: r["license"].update({"class": "public-domain"})),
        ("parcels.json", lambda r: r["conform"].pop("srs")),
        ("parcels.json", lambda r: r["conform"].pop("jurisdiction")),
        ("parcels.json", lambda r: r["coverage"].update(jurisdiction="99005")),
        ("parcels.json", lambda r: r["conform"].update(stack_id="PARCELID")),
        ("parcels.json", lambda r: r["conform"].update(market_value={"field": "V", "kind": "market"})),
        ("parcels.json", lambda r: r["owners"].update(present=False)),
        ("parcels.json", lambda r: r["non_parcel"].update(pattern="ROW")),
        ("parcels.json", lambda r: r["access"].update(url="/etc/parcels.gpkg")),
        ("parcels.json", lambda r: r["access"].update(protocol="http")),
        ("parcels.json", lambda r: r.update(comment="unknown field")),
        ("tax-roll.json", lambda r: r.pop("join_key")),
        ("tax-roll.json", lambda r: r.pop("joins")),
        ("tax-roll.json", lambda r: r["conform"].update(parcel_id="PARCEL_NO")),
    ],
)  # fmt: skip
def test_a_broken_source_record_is_refused(name, change):
    broken = record(name)
    change(broken)
    assert list(VALIDATOR.iter_errors(broken))


def test_the_source_records_describe_the_raw_files():
    def fields(mapping):
        if isinstance(mapping, dict):
            mapping = mapping.get("field", [])
        return [mapping] if isinstance(mapping, str) else mapping

    def used(r):
        mapped = [m for name, m in r["conform"].items() if name != "srs"]
        return {f for m in mapped for f in fields(m)}

    parcels, roll = record("parcels.json"), record("tax-roll.json")
    folder = FIXTURES / "sources/us/zz"
    info = pyogrio.read_info(folder / parcels["access"]["url"], layer=parcels["access"]["layer"])
    assert info["crs"] == parcels["conform"]["srs"]
    assert used(parcels) <= set(info["fields"])
    with open(folder / roll["access"]["url"], encoding="utf-8") as f:
        table = list(csv.DictReader(f))
    assert used(roll) <= set(table[0])
    assert roll["joins"] == parcels["id"]
    assert roll["join_key"]["table"] in table[0]
    assert roll["join_key"]["geometry"] in info["fields"]


def test_the_raw_source_has_the_counts_it_promises():
    want = json.loads((FIXTURES / "expected.json").read_text())["conform"]["raw"]
    _, _, wkb, (ids,) = pyogrio.raw.read(FIXTURES / "raw/parcels.gpkg", columns=["PARCELID"])
    assert len(ids) == want["features"]
    kept = [(i, shapely.from_wkb(g)) for i, g in zip(ids, wkb) if i != "ROW"]
    assert len(ids) - len(kept) == want["nonParcels"]
    solid = [(i, g) for i, g in kept if g is not None and not g.is_empty]
    assert len(kept) - len(solid) == want["emptyGeometry"]
    unique = {(i, shapely.normalize(g).wkb) for i, g in solid}
    assert len(solid) - len(unique) == want["exactDuplicates"]
    assert len(unique) == want["parcels"]
    assert len(unique) - len({i for i, _ in unique}) == want["suffixedKeys"]
    shapes = [g for _, g in unique]
    assert sum(shapes.count(g) > 1 for g in set(shapes)) == want["stacks"]
    with open(FIXTURES / "raw/tax-roll.csv", encoding="utf-8") as f:
        roll = [r["PARCEL_NO"] for r in csv.DictReader(f)]
    numbers = {i for i, _ in unique}
    assert len(roll) == want["tableRows"]
    assert len(set(roll) - numbers) == want["tableRowsUnmatched"]
    assert len(numbers - set(roll)) == want["parcelsWithoutTableRow"]


# --- the generator -----------------------------------------------------------------------


def content(path: Path):
    """What a file says, without the marks of the library versions that wrote it."""
    if path.suffix == ".parquet":
        file = pq.ParquetFile(path)
        groups = [file.metadata.row_group(g).num_rows for g in range(file.num_row_groups)]
        metadata = {k: v for k, v in file.metadata.metadata.items() if k != b"ARROW:schema"}
        return file.read().to_pylist(), groups, metadata
    if path.suffix == ".gpkg":
        meta, _, wkb, values = pyogrio.raw.read(path)
        cells = [["" if v != v or v is None else v for v in column] for column in values]
        return meta["crs"], list(meta["fields"]), [bytes(g) for g in wkb], cells
    return path.read_bytes()


def test_make_reproduces_the_fixtures(tmp_path):
    def files(root):
        return {
            p.relative_to(root): p
            for p in root.rglob("*")
            if p.is_file() and p.name not in ("README.md", "make.py") and "__pycache__" not in p.parts
        }  # fmt: skip

    runs = [tmp_path / "a", tmp_path / "b"]
    for out in runs:
        subprocess.run([sys.executable, FIXTURES / "make.py", "--out", out], check=True)
    first, second = map(files, runs)
    committed = files(FIXTURES)
    assert set(first) == set(second) == set(committed)
    for name, path in first.items():
        assert path.read_bytes() == second[name].read_bytes(), f"{name} differs between runs"
        assert content(path) == content(committed[name]), f"{name}: run fixtures/parcels/make.py"
