"""The stage that builds a prebuilt store.

The tests marked `built` run the extensions through a relate program. They skip without one,
or without the built extensions, unless SPATIALLY_RELATE_REQUIRE_HOST is 1."""

import io
import json
import os
import re
import shutil
import subprocess
import sys
import tarfile
from pathlib import Path

import pytest

from parcels.pipeline import store as module
from parcels.pipeline.fetch import Client, Response
from parcels.pipeline.store import OVERTURE, Options, index_of, smaller, store
from parcels.pipeline.stores import stores
from parcels.pipeline.work import PipelineError, Work, read_json
from parcels.tests.pipeline import FIXTURES, ROOT
from parcels.tests.releases import CURRENT, RELEASE

COUNTY = "us/county/99001"
LEADS = json.loads((FIXTURES / "expected.json").read_text(encoding="utf-8"))["import"][
    "normalised/us/99001"
]["touchingLeadPairs"]


def host() -> Options | None:
    """The relate program and the newest build of the extensions, or None."""
    relate = shutil.which(os.environ.get("RELATE_BIN", "relate"))
    target = Path(os.environ.get("CARGO_TARGET_DIR", ROOT / "target"))
    built = [
        directory
        for directory in (target / "release", target / "debug")
        if all((directory / n).is_file() for n in ("parcel-to-graph", "geo-enrich"))
    ]
    if relate is None or not built:
        return None
    newest = max(built, key=lambda d: (d / "parcel-to-graph").stat().st_mtime)
    return Options(relate=relate, binaries=newest)


HOST = host()
REQUIRED = os.environ.get("SPATIALLY_RELATE_REQUIRE_HOST") == "1"
built = pytest.mark.skipif(
    HOST is None and not REQUIRED,
    reason="no relate program, or the extensions are not built",
)


def query(directory: Path, template: str, key=None) -> list[dict]:
    statement = module.STATEMENTS[f"fixture_{template}"]
    params = ["--param", f"key={json.dumps(key)}"] if key is not None else []
    done = subprocess.run(
        [
            HOST.relate,
            "query",
            "-d",
            directory,
            "--read-only",
            "--mode",
            "jsonl",
            *params,
            statement,
        ],
        env=os.environ | {"RELATE_AGENT_MODE": "0"},
        capture_output=True,
        text=True,
        check=True,
    )
    return [json.loads(line) for line in done.stdout.splitlines()]


def unpack(archive: Path, to: Path) -> Path:
    with tarfile.open(archive) as tar:
        tar.extractall(to, filter="data")
    return to / archive.name.removesuffix(".tar.gz")


# --- with the extensions ---------------------------------------------------------------------


@built
def test_a_county_store_holds_its_parcels_and_their_neighbours(work, tmp_path):
    report = store(work, str(RELEASE), COUNTY, tmp_path / "out", HOST)
    assert report.counts["parcels"] == 31 and report.counts["parcelsLeftOut"] == 1
    assert report.counts["relationships"] == LEADS
    assert report.counts["memoryEstimateBytes"] == 31 * 5700
    assert 0 < report.counts["openMemoryBytes"] < 1 << 30
    assert report.counts["storeBytes"] > 0 and report.counts["milliseconds"] > 0
    assert any("local path" in w for w in report.warnings)
    given = read_json(tmp_path / "out/us-county-99001.json")
    assert given["relationships"] == {"TOUCHES": LEADS} and given["layers"] == []

    # The stage `stores` takes it as it is.
    base = tmp_path / "base"
    shutil.copytree(RELEASE, base)
    (base / "2027.01/stores.json").unlink()
    listed = stores(work, base, tmp_path / "out")
    assert listed.warnings == [] and listed.counts["parcels"] == 31
    (entry,) = read_json(base / "2027.01/stores.json")["stores"]
    assert entry["memory_estimate_bytes"] == report.counts["memoryEstimateBytes"]

    # It opens from the archive, and holds no share-alike parcel.
    opened = unpack(tmp_path / "out/us-county-99001.tar.gz", tmp_path)
    keys = [r["k"] for r in query(opened, "parcels")]
    assert len(keys) == 31 and not any("99007" in k for k in keys)


@built
def test_adjacency_links_stack_leads_and_a_unit_is_found_by_its_stack(work, tmp_path):
    store(work, str(RELEASE), COUNTY, tmp_path / "out", HOST)
    opened = unpack(tmp_path / "out/us-county-99001.tar.gz", tmp_path)
    parcels = {r["k"]: r for r in query(opened, "parcels")}
    ends = query(opened, "links")
    assert len(ends) == LEADS
    assert all(parcels[r["a"]]["lead"] and parcels[r["b"]]["lead"] for r in ends)
    assert any(r["m"] > 0 for r in ends)
    # The third unit of the building has no link. Its stack leads to the one that has.
    unit = "us/99001/022-103"
    assert not parcels[unit]["lead"] and parcels[unit]["size"] == 3
    assert not any(unit in (r["a"], r["b"]) for r in ends)
    near = query(opened, "stack", unit)
    assert near[0]["lead"] == "us/99001/022-101" and near[0]["n"] > 0


@built
def test_a_city_store_and_one_without_adjacency(work, tmp_path):
    options = Options(relate=HOST.relate, binaries=HOST.binaries, adjacency=False)
    report = store(work, f"{RELEASE}/2027.01", "us/place/9900100", tmp_path, options)
    given = read_json(tmp_path / "us-place-9900100.json")
    assert given["relationships"] == {} and given["parcels"] == report.counts["parcels"] > 0
    assert report.counts["memoryEstimateBytes"] == given["parcels"] * 2900


@built
def test_a_failed_run_leaves_no_archive(work, tmp_path):
    base = tmp_path / "base"
    shutil.copytree(RELEASE, base)
    part = base / "2027.01/country=us/region=zz/jurisdiction=99001/part-0.parquet"
    part.write_bytes(part.read_bytes()[:-9] + b"012345678")
    with pytest.raises(PipelineError, match="plan: relate failed"):
        store(work, str(base), COUNTY, tmp_path / "out", HOST)
    assert not (tmp_path / "out").exists()


# --- without them ----------------------------------------------------------------------------


def test_overture_is_off_unless_asked_for():
    assert Options().layers() == [] and Options().adjacency
    assert Options(buildings=True).layers() == ["buildings"]
    assert Options(addresses=True).layers() == ["addresses"]
    assert OVERTURE["buildings"]["license_class"] == "share-alike"
    command = [sys.executable, "-m", "parcels.pipeline", "store", "--help"]
    said = subprocess.run(command, cwd=ROOT, capture_output=True, text=True, check=True).stdout
    said = re.sub(r"\s+", " ", said)
    assert "--no-buildings" in said and "--no-addresses" in said and "legal review" in said


def test_a_store_that_does_not_fit_is_refused_with_cities_to_cut_it_into(tmp_path):
    _, directory, _ = index_of(str(RELEASE), tmp_path)
    small = Options(max_memory=200_000)
    with pytest.raises(PipelineError, match=r"Cut it by us/place/9900100 \(\d+\)") as e:
        module._fits(49, small, directory, COUNTY)
    assert "--force" not in str(e.value)
    assert module._fits(34, small, directory, COUNTY) == 34 * 5700
    # A place spans the two counties. The entire place (34 unrestricted parcels) must fit.
    assert "us/place/9900100" not in smaller(directory, COUNTY, 33)
    # A place is not cut further, and nothing that is too large is suggested.
    assert smaller(directory, "us/place/9900100", 99) == ""
    assert smaller(directory, COUNTY, 1) == ""


def test_an_area_with_share_alike_parcels_only_gets_no_store(work, tmp_path):
    with pytest.raises(PipelineError, match="no parcel of us/county/99007"):
        store(work, str(RELEASE), "us/county/99007", tmp_path / "out")
    with pytest.raises(PipelineError, match="no area kind"):
        store(work, str(RELEASE), "us/town/99001", tmp_path / "out")


def web(change=lambda path, data: data) -> Client:
    def transport(method, url, headers):
        path = RELEASE / url.removeprefix("https://data.example.org/")
        if not path.is_file():
            return Response(404, {}, io.BytesIO())
        return Response(200, {}, io.BytesIO(change(path, path.read_bytes())))

    return Client(transport, delay=0, sleep=lambda _: None)


def test_the_index_of_a_release_at_an_address(tmp_path):
    for n, given in enumerate(("https://data.example.org/", "https://data.example.org/2027.01")):
        address, directory, manifest = index_of(given, tmp_path / str(n), web())
        assert address == "https://data.example.org/2027.01"
        assert manifest == read_json(CURRENT / "manifest.json")
        assert sorted(p.name for p in directory.iterdir()) == [
            "areas.parquet",
            "manifest.json",
            "sources.json",
        ]
    for name in ("manifest.json", "areas.parquet", "sources.json"):
        other = web(lambda path, data, name=name: data + b" " if path.name == name else data)
        with pytest.raises(PipelineError, match="is not the file"):
            index_of("https://data.example.org", tmp_path / name, other)
    with pytest.raises(PipelineError, match="no release 2026"):
        index_of("https://data.example.org/2026.12", tmp_path / "gone", web())
    with pytest.raises(PipelineError, match="https address"):
        index_of("http://data.example.org", tmp_path / "http", web())


def test_a_missing_program_or_build_is_named(tmp_path):
    work = Work(tmp_path / "w")
    with pytest.raises(PipelineError, match="no program nowhere"):
        store(work, str(RELEASE), COUNTY, tmp_path / "out", Options(relate="nowhere"))


@pytest.mark.parametrize(
    "given",
    [
        "https://u@example.org",
        "https://example.org?x",
        "https://example.org/#x",
        "https://example.org:wrong",
        "https://example.org/with space",
        "https://[broken",
    ],
)
def test_a_release_with_unsafe_components_stops_before_the_first_request(given, tmp_path):
    def refuse(*args):
        pytest.fail("no request should reach a host")

    with pytest.raises(PipelineError, match="https address") as e:
        index_of(given, tmp_path, Client(refuse))
    assert given not in str(e.value)


def test_no_statewide_store_and_no_override_of_the_machine_limit(work, tmp_path, monkeypatch):
    with pytest.raises(PipelineError, match="county or city"):
        store(work, str(RELEASE), "us/state/99", tmp_path / "out")
    monkeypatch.setattr(module, "machine_memory", lambda: 16_000_000_000)
    with pytest.raises(PipelineError, match="Cut it by"):
        module._fits(2_400_000, Options(max_memory=100_000_000_000), CURRENT, COUNTY)
    with pytest.raises(PipelineError, match="must be positive"):
        module._fits(1, Options(max_memory=0), CURRENT, COUNTY)


def test_optional_layers_use_one_pinned_release_and_outgoing_links_to_stack_leads():
    calls = []
    version = "2026-11-18.0"

    class Host:
        def extension(self, step, name, *args):
            calls.append((name, args))
            if name == "overture-to-graph":
                return {"nodesCreated": 12, "details": {"release": version}}
            assert name == "geo-enrich"
            return {"relationshipsCreated": 4, "details": {"type": "WITHIN"}}

    given = {"layers": [], "relationships": {}}
    manifest = read_json(CURRENT / "manifest.json")
    box = module._box(CURRENT, manifest, COUNTY)
    assert box == "-87.5,43.2,-87.494,43.205"
    pinned = "latest"
    for layer in ("buildings", "addresses"):
        pinned = module._overture(Host(), given, layer, pinned, box)
        assert pinned == version
    for pos, (name, args) in enumerate(calls):
        if name == "geo-enrich":
            assert args[args.index("--to-where") + 1] == module.LEADS
            assert args[args.index("--to") + 1] == "Parcel"
            assert args[args.index("--predicate") + 1] == "within"
        else:
            assert args[args.index("--release") + 1] == ("latest" if pos == 0 else version)
            assert args[args.index("--bbox") + 1] == box
    assert given["relationships"] == {"WITHIN": 8}
    assert [layer["nodes"] for layer in given["layers"]] == [12, 12]
    assert [layer["credits"][0]["license_class"] for layer in given["layers"]] == [
        "share-alike",
        "attribution",
    ]


def test_boundary_credits_also_appear_in_the_archive_without_parcel_licence_excerpts():
    source = read_json(CURRENT / "sources.json")["sources"][0]
    credit = {
        "id": "us-census-blocks-zz",
        "license_class": "open",
        "license_url": "https://www.usa.gov/government-works",
        "attribution": "Source: U.S. Census Bureau",
        "retrieved": "2027-01-01",
        "roll_year": None,
    }
    layer = {
        "name": "parcels",
        "origin": "parcels 2027.01",
        "credits": [source, credit],
    }
    given = {"release": "2027.01", "area": COUNTY, "parcels_left_out": 1, "layers": []}
    text = module.attribution(given, layer, CURRENT)
    assert source["license_text"] in text
    assert credit["attribution"] in text and credit["id"] in text


def test_empty_spatial_join_leaves_no_relationship_type():
    class Host:
        def extension(self, step, name, *args):
            return {"relationshipsCreated": 0, "details": {"type": "TOUCHES"}}

    given = {"relationships": {}}
    module._link(Host(), given, "adjacency", "touches", "Parcel", "--from-where", module.LEADS)
    assert given["relationships"] == {}


def test_oversize_source_table_is_refused_before_download(tmp_path):
    def oversized(path, data):
        if path.name == "manifest.json":
            manifest = json.loads(data)
            manifest["files"]["sources"]["bytes"] = 1 << 32
            return json.dumps(manifest).encode()
        assert path.name != "sources.json"
        return data

    with pytest.raises(PipelineError, match="sources.json is larger"):
        index_of("https://data.example.org/2027.01", tmp_path, web(oversized))
