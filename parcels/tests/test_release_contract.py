"""The release contract: the schema, release.md and the fixture release agree."""

import copy
import datetime
import hashlib
import json
import re
from collections import defaultdict
from pathlib import Path

import jsonschema
import pyarrow.parquet as pq
import pytest

from parcels import schema
from parcels.schema import release
from parcels.schema.check import check_file, check_sources

ROOT = Path(__file__).resolve().parents[2]
BASE = ROOT / "fixtures/parcels/release"
DIR = BASE / "2027.01"
CORNERS = ("xmin", "ymin", "xmax", "ymax")
EXPECTED = json.loads((ROOT / "fixtures/parcels/expected.json").read_text("utf-8"))["release"]
SHARED = ("license_class", "license_url", "attribution", "retrieved", "roll_year")


def load(name: str) -> dict:
    return json.loads(
        (BASE if name == "latest" else DIR).joinpath(f"{name}.json").read_text("utf-8")
    )


def faults(name: str, document: dict) -> list[str]:
    validator = jsonschema.Draft202012Validator(release.json_schema(name))
    return [e.message for e in validator.iter_errors(document)]


MANIFEST = load("manifest")
OBJECTS = {o["path"]: o for o in MANIFEST["objects"]}
FILES = {path: pq.ParquetFile(DIR / path) for path in OBJECTS}
ROWS = {path: file.read().to_pylist() for path, file in FILES.items()}


def credits(path: str) -> list[dict]:
    return json.loads(FILES[path].metadata.metadata[b"parcels:sources"])


def bounds(rows: list[dict]) -> list[float]:
    low = [min(r["bbox"][c] for r in rows) for c in CORNERS[:2]]
    return low + [max(r["bbox"][c] for r in rows) for c in CORNERS[2:]]


def matches(entry: dict, path: Path) -> bool:
    data = path.read_bytes()
    return (entry["bytes"], entry["sha256"]) == (len(data), hashlib.sha256(data).hexdigest())


# --- the JSON files ----------------------------------------------------------------------


@pytest.mark.parametrize("name", ["latest", "manifest", "sources", "stores"])
def test_a_json_file_keeps_the_schema(name):
    jsonschema.Draft202012Validator.check_schema(release.json_schema(name))
    document = load(name)
    assert faults(name, document) == []
    assert document["version"] == release.version()
    assert document["release"] == EXPECTED["release"] == DIR.name
    # Each member that the schema requires is described in release.md.
    text = (schema.HERE / "release.md").read_text("utf-8")
    defs = release._schema()["$defs"]
    for part in (name, "object", "source", "store", "layer"):
        for member in defs[part]["properties"]:
            assert re.search(rf"`[a-z\[\].]*{member}[`.\[]", text), member
    assert f"version **{release.version()}**" in text


@pytest.mark.parametrize(
    ("name", "change"),
    [
        ("latest", lambda d: d.update(version="1.0")),
        ("latest", lambda d: d.update(release="2027-01-15")),
        ("latest", lambda d: d.update(manifest="https://example.org/manifest.json")),
        ("latest", lambda d: d.pop("withdrawn")),
        ("manifest", lambda d: d.update(profile="full")),
        ("manifest", lambda d: d.update(comment="unknown member")),
        ("manifest", lambda d: d["objects"][0].update(path="../part-0.parquet")),
        ("manifest", lambda d: d["objects"][0].update(path="/" + d["objects"][0]["path"])),
        ("manifest", lambda d: d["objects"][0].update(license_class="restricted")),
        ("manifest", lambda d: d["objects"][0].update(license_class="share-alike")),
        ("manifest", lambda d: d["objects"][-1].update(license_class="open")),
        ("manifest", lambda d: d["objects"][0].update(rows=0)),
        ("manifest", lambda d: d["objects"][0].update(bbox=[0, 0, 1])),
        ("manifest", lambda d: d["objects"][0].update(sha256="0" * 63)),
        ("manifest", lambda d: d["objects"][0].update(source_ids=[])),
        ("sources", lambda d: d["sources"][0].update(attribution=None)),
        ("sources", lambda d: d["sources"][0].update(url="../raw/parcels.gpkg")),
        ("sources", lambda d: d["sources"][0].update(url="https://me:pw@example.org/a.zip")),
        ("sources", lambda d: d["sources"][0].update(url="https://example.org/a?token=x")),
        ("stores", lambda d: d["stores"][0].update(path="stores/us-county-99001.tar.gz")),
        ("stores", lambda d: d["stores"][0].pop("parcels_left_out")),
        ("stores", lambda d: d["stores"][0]["layers"][0]["credits"][0].pop("retrieved")),
        (
            "stores",
            lambda d: d["stores"][0]["layers"][0]["credits"][0].update(license_class="share-alike"),
        ),
        ("stores", lambda d: d["stores"][0].pop("memory_estimate_bytes")),
    ],
)
def test_a_broken_json_file_is_refused(name, change):
    broken = copy.deepcopy(load(name))
    change(broken)
    assert faults(name, broken)


def test_a_source_record_and_a_release_take_the_same_urls():
    theirs = schema.source_schema()["$defs"]["url"]
    assert theirs == release._schema()["$defs"]["url"]
    valid = jsonschema.Draft202012Validator(theirs).is_valid
    for good in (
        "https://example.org",
        "https://example.org:8443/a/{part}.zip?f=json&where=1%3D1#top",
        "https://example.org/@agency/keys?keyword=parcels&monkeys=2",
    ):
        assert valid(good), good
    for name in ("token", "access_token", "API_KEY", "X-Amz-Signature", "client_secret", "sig"):
        assert not valid(f"https://example.org/a?f=json&{name}=x"), name
    for bad in (
        "ftp://example.org/a",
        "https://",
        "https://u@example.org/",
        "https://example.org/a b",
    ):
        assert not valid(bad), bad


def test_release_ids_sort_by_time_as_text():
    ids = ["2026.12", "2027.01", "2027.01.1", "2027.01.9", "2027.01.91", "2027.01.99", "2027.02"]
    assert sorted(ids) == ids and all(map(release.is_release_id, ids))
    for bad in ("2027", "2027.13", "2027.1", "2027.01.0", "2027.01.10", "2027.01.90", "latest"):
        assert not release.is_release_id(bad)


# --- the manifest and its files ----------------------------------------------------------


def test_latest_names_the_manifest():
    latest = load("latest")
    assert latest["manifest"] == f"{latest['release']}/manifest.json"
    entry = {"bytes": latest["manifest_bytes"], "sha256": latest["manifest_sha256"]}
    assert matches(entry, BASE / latest["manifest"])
    # An id is used once: every deleted one is listed, and the current one is later.
    withdrawn = latest["withdrawn"]
    assert withdrawn == sorted(withdrawn) == EXPECTED["withdrawn"] and withdrawn
    assert latest["release"] > withdrawn[-1]
    assert not any((BASE / id).exists() for id in withdrawn)


def test_the_manifest_lists_every_data_object_in_release_order():
    found = {p.relative_to(DIR).as_posix() for p in DIR.rglob("part-*.parquet")}
    assert set(OBJECTS) == found and len(OBJECTS) == len(MANIFEST["objects"])
    assert list(OBJECTS) == sorted(OBJECTS, key=release.object_order) == EXPECTED["objects"]
    others = {p.relative_to(DIR).as_posix() for p in DIR.rglob("*") if p.is_file()} - found
    listed = {f["path"] for f in MANIFEST["files"].values()}
    assert others == listed | {"manifest.json", "stores.json"}
    assert all(matches(f, DIR / f["path"]) for f in MANIFEST["files"].values())


def test_release_order_is_by_directory_then_number():
    paths = [
        "country=us/region=zz/jurisdiction=10/part-0.parquet",
        "country=us/region=zz/jurisdiction=2/part-2.parquet",
        "country=us/region=zz/jurisdiction=2/part-10.parquet",
        # The closing slash counts: "-" is before "/".
        "share-alike/us-zz-a-b/country=us/region=zz/jurisdiction=3/part-0.parquet",
        "share-alike/us-zz-a/country=us/region=zz/jurisdiction=3/part-0.parquet",
    ]
    backwards = paths[::-1]
    assert sorted(backwards, key=release.object_order) == paths


@pytest.mark.parametrize("path", OBJECTS)
def test_a_manifest_entry_matches_its_object(path):
    entry, rows = OBJECTS[path], ROWS[path]
    assert check_file(DIR / path) == []
    assert matches(entry, DIR / path)
    assert entry["rows"] == len(rows) == FILES[path].metadata.num_rows
    assert entry["bbox"] == bounds(rows)
    for name in ("country", "region", "jurisdiction"):
        assert {r[name] for r in rows} == {entry[name]}
        assert f"{name}={entry[name]}/" in path
    metadata = FILES[path].metadata.metadata
    assert metadata[b"parcels:profile"].decode() == MANIFEST["profile"]
    assert metadata[b"parcels:schema"].decode() == MANIFEST["parcel_schema"]
    named = credits(path)
    assert entry["source_ids"] == sorted(c["id"] for c in named)
    assert entry["license_class"] == release.object_class(named)
    assert entry["retrieved"] == min(r["retrieved"] for r in rows).isoformat()
    assert entry["roll_year"] == max((r["roll_year"] for r in rows if r["roll_year"]), default=None)
    if entry["license_class"] == "share-alike":
        prefix = path.split("/")[1]
        assert {r["source_id"] for r in rows} == {prefix}


def test_the_totals_and_the_keys():
    totals = MANIFEST["totals"]
    assert totals["objects"] == len(OBJECTS)
    assert totals["bytes"] == sum(o["bytes"] for o in OBJECTS.values())
    assert totals["rows"] == sum(map(len, ROWS.values())) == EXPECTED["rows"]
    assert totals["jurisdictions"] == len(
        {(o["country"], o["jurisdiction"]) for o in OBJECTS.values()}
    )
    assert totals["sources"] == len(load("sources")["sources"])
    keys = [r["key"] for rows in ROWS.values() for r in rows]
    assert len(set(keys)) == len(keys)
    prefixes = defaultdict(set)
    for path, o in OBJECTS.items():
        prefixes[o["country"], o["jurisdiction"]].add(path.partition("country=")[0])
    assert all(len(p) == 1 for p in prefixes.values())


def test_an_object_has_one_licence_class():
    def made(*classes, urls="aaa"):
        return [
            {"license_class": c, "license_url": f"https://example.org/{u}"}
            for c, u in zip(classes, urls, strict=False)
        ]

    assert release.object_class(made("open", "presumed", "attribution", urls="abc")) == "presumed"
    assert release.object_class(made("share-alike", "share-alike")) == "share-alike"
    for bad in (
        made("share-alike", "open"),
        made("share-alike", "share-alike", urls="ab"),  # two licences, such as ODbL and CC BY-SA
        made("restricted"),
        made("open", "restricted"),
        [],
    ):
        with pytest.raises(ValueError):
            release.object_class(bad)


def test_the_file_check_keeps_share_alike_terms_apart():
    path = EXPECTED["objects"][-1]
    named = credits(path)
    assert len(named) == 2 and check_sources(json.dumps(named), ROWS[path], "public") == []
    other = [named[0], named[1] | {"license_url": "https://example.org/other"}]
    assert any("licences" in p for p in check_sources(json.dumps(other), ROWS[path], "public"))
    rows = [*ROWS[path], ROWS[path][0] | {"source_id": named[1]["id"]}]
    assert any("geometry" in p for p in check_sources(json.dumps(named), rows, "public"))


# --- the area index ----------------------------------------------------------------------


def test_the_area_index_agrees_with_the_objects():
    file = pq.ParquetFile(DIR / "areas.parquet")
    assert file.schema_arrow.remove_metadata() == release.areas_schema()
    metadata = file.metadata.metadata
    assert metadata[b"parcels:release"].decode() == MANIFEST["release"]
    assert metadata[b"parcels:release-schema"].decode() == release.version()
    index = file.read().to_pylist()
    assert len(index) == MANIFEST["files"]["areas"]["rows"] == EXPECTED["areaRows"]
    held = defaultdict(list)
    for path, rows in ROWS.items():
        for a in schema.areas():
            for r in rows:
                if r[a["column"]] is not None:
                    held[a["country"], a["kind"], r[a["column"]], path].append(r)
    found = {(r["country"], r["kind"], r["code"], r["path"]): r for r in index}
    assert list(found) == sorted(held) and len(found) == len(index)
    names = defaultdict(set)
    for key, rows in held.items():
        assert found[key]["parcels"] == len(rows)
        assert [found[key]["bbox"][c] for c in CORNERS] == bounds(rows)
        names[key[:3]].add(found[key]["name"])
    assert all(len(n) == 1 for n in names.values())
    assert {None, frozenset({"Example County"})} <= {
        None if n == {None} else frozenset(n) for n in names.values()
    }


def test_the_area_index_can_be_pruned():
    file = pq.ParquetFile(DIR / "areas.parquet")
    assert file.num_row_groups > 1
    for g in range(file.num_row_groups):
        group = file.metadata.row_group(g)
        assert group.num_rows <= schema.MAX_ROW_GROUP_ROWS
        for i in range(group.num_columns):
            column = group.column(i)
            assert column.compression == "ZSTD"
            if column.path_in_schema in ("country", "kind", "code"):
                assert column.statistics.has_min_max


# --- sources and attribution -------------------------------------------------------------


def test_the_sources_agree_with_the_objects():
    sources = load("sources")["sources"]
    assert [s["id"] for s in sources] == sorted({c["id"] for p in OBJECTS for c in credits(p)})
    for s in sources:
        naming = [p for p in OBJECTS if s["id"] in OBJECTS[p]["source_ids"]]
        for path in naming:
            (credit,) = [c for c in credits(path) if c["id"] == s["id"]]
            assert {k: s[k] for k in SHARED} == {k: credit[k] for k in SHARED}
        own = sum(r["source_id"] == s["id"] for p in naming for r in ROWS[p])
        assert s["role"] == ("geometry" if own else "table")
        assert s["parcels"] == (own or sum(len(ROWS[p]) for p in naming))
        at = s["coverage"]
        assert at["jurisdictions"] == sorted({OBJECTS[p]["jurisdiction"] for p in naming})
        assert {(OBJECTS[p]["country"], OBJECTS[p]["region"]) for p in naming} == {
            (at["country"], at["region"])
        }
    assert {s["role"] for s in sources} == {"geometry", "table"}


def test_the_attribution_page_is_made_from_the_sources():
    document = load("sources")
    text = (DIR / "ATTRIBUTION.md").read_text("utf-8")
    assert text == release.attribution(document, MANIFEST["created"])
    blocks = dict(re.findall(r"^### (\S+)\n(.*?)(?=^##|\Z)", text, re.MULTILINE | re.DOTALL))
    assert list(blocks) == [
        s["id"] for c in release.CLASSES for s in document["sources"] if s["license_class"] == c
    ]
    for s in document["sources"]:
        block = blocks[s["id"]]
        assert f"Credit: {s['attribution'] or 'none required'}\n" in block
        assert s["license_url"] in block and s["url"] in block and s["retrieved"] in block
        quoted = re.findall(r"^> (.*)$", block, re.MULTILINE)
        assert "\n".join(quoted) == s["license_text"]


def test_the_store_entry_is_consistent():
    (store,) = load("stores")["stores"]
    _, code = schema.parse_area(store["area"])
    assert store["id"] == store["area"].replace("/", "-") and store["id"].endswith(code)
    name = f"{store['id']}-{store['sha256'][:12]}.tar.gz"
    assert store["path"] == f"stores/relate-{store['relate_version']}/{name}"
    assert not (DIR / store["path"]).exists()
    area = EXPECTED["area"][store["area"]]
    kept = [p for p in area["objects"] if OBJECTS[p]["license_class"] != "share-alike"]
    keys = {r["key"] for p in kept for r in ROWS[p]} & set(area["keys"])
    assert store["parcels"] == len(keys) and store["parcels_left_out"] > 0
    assert store["parcels"] + store["parcels_left_out"] == area["parcels"]
    adjacent = "TOUCHES" in store["relationships"]
    each = release.MEMORY_PER_PARCEL_WITH_ADJACENCY if adjacent else release.MEMORY_PER_PARCEL
    assert store["memory_estimate_bytes"] == store["parcels"] * each
    layer = store["layers"][0]
    assert (layer["name"], layer["nodes"]) == ("parcels", store["parcels"])
    sources = {s["id"]: s for s in load("sources")["sources"]}
    assert [c["id"] for c in layer["credits"]] == credited(kept, sorted(keys))
    assert all(c == {k: sources[c["id"]][k] for k in ("id", *SHARED)} for c in layer["credits"])


# --- what a reader must find -------------------------------------------------------------


def credited(objects: list[str], keys: list[str]) -> list[str]:
    used = [p for p in objects if {r["key"] for r in ROWS[p]} & set(keys)]
    return sorted({s for p in used for s in OBJECTS[p]["source_ids"]})


def test_an_area_resolves_through_the_index():
    index = pq.ParquetFile(DIR / "areas.parquet").read().to_pylist()
    for selector, want in EXPECTED["area"].items():
        area, code = schema.parse_area(selector)
        found = [
            r for r in index
            if (r["country"], r["kind"], r["code"]) == (area["country"], area["kind"], code)
        ]  # fmt: skip
        objects = [p for p in OBJECTS if p in {r["path"] for r in found}]
        keys = [r["key"] for p in objects for r in ROWS[p] if r[area["column"]] == code]
        assert objects == want["objects"] and keys == want["keys"]
        assert sum(r["parcels"] for r in found) == want["parcels"] == len(keys)
        assert credited(objects, keys) == want["sources"]
    # The trap: a parcel of this county is numbered by another.
    assert any("jurisdiction=99007" in p for p in EXPECTED["area"]["us/county/99001"]["objects"])


def test_a_box_prunes_objects_and_then_selects_rows():
    def meets(a, b):
        return a[0] <= b[2] and b[0] <= a[2] and a[1] <= b[3] and b[1] <= a[3]

    want = EXPECTED["bbox"]
    objects = [p for p, o in OBJECTS.items() if meets(o["bbox"], want["bbox"])]
    keys = [
        r["key"] for p in OBJECTS for r in ROWS[p]
        if meets([r["bbox"][c] for c in CORNERS], want["bbox"])
    ]  # fmt: skip
    assert objects == want["objects"] and 0 < len(objects) < len(OBJECTS)
    assert keys == want["keys"] and want["parcels"] == len(keys)
    assert set(keys) <= {r["key"] for p in objects for r in ROWS[p]}
    assert credited(objects, keys) == want["sources"]


# --- what parcel.md says of a release ----------------------------------------------------


def test_the_release_id_is_a_property_without_a_column():
    columns = json.loads((schema.HERE / "columns.json").read_text("utf-8"))
    (p,) = columns["manifest_properties"]
    assert p["property"] not in {c["property"] for c in columns["columns"]}
    assert p["option"] == "--provenance" and re.fullmatch(p["pattern"], p["example"])
    assert p["pattern"] == release._schema()["$defs"]["release"]["pattern"]
    text = (schema.HERE / "parcel.md").read_text("utf-8")
    table = text.split("### Provenance")[1].split("### ")[0]
    always = re.findall(r"^\| `(\w+)` \| Always", table, re.MULTILINE)
    optional = re.findall(r"^\| `(\w+)` \| Only with `--provenance`", table, re.MULTILINE)
    assert always == ["source", "rollYear"]
    asked = [c["property"] for c in columns["columns"] if c.get("option") == "--provenance"]
    assert optional == [*asked, p["property"]]


def test_the_fixture_dates_are_dates():
    created = datetime.date.fromisoformat(MANIFEST["created"])
    for o in OBJECTS.values():
        assert datetime.date.fromisoformat(o["retrieved"]) <= created
