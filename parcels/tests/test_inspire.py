"""Synthetic authority files. No catalogue data is fetched or released."""

import json
from hashlib import sha256

import pyarrow.parquet as pq
import pytest
import shapely

from parcels.pipeline import inspire
from parcels.pipeline.bucket import Bucket
from parcels.pipeline.check import check
from parcels.pipeline.conform import conform
from parcels.pipeline.publish import publish
from parcels.pipeline.record import load, tables_of
from parcels.pipeline.release import Gate, describe, release
from parcels.pipeline.stamp import stamp
from parcels.pipeline.suppress import suppress
from parcels.pipeline.withdraw import _holds, withdraw
from parcels.pipeline.work import PipelineError, Work
from parcels.pipeline.write import write
from parcels.schema.check import check_file
from parcels.tests.pipeline import ROOT, conformed, lot, record, source, tree
from parcels.tests.releases import ENVIRONMENT, FakeS3, rows, work_of

LOW, HIGH, LAST = "E09999001", "E09999002", "E09999003"
NONE = {"present": False}


def harvest(directory, parts, region="eng", name="inspire"):
    for code, polygons in parts.items():
        source(directory / code, [({"ID": number}, geom) for number, geom in polygons])
    return record(
        directory,
        f"gb-{region}-{name}",
        "{part}/features.gpkg",
        "gpkg",
        {"srs": "EPSG:4326", "parcel_id": "ID"},
        access={"parts": {code: code for code in parts}},
        coverage={"country": "gb", "region": region},
        owners=NONE,
    )


def sale_tables(directory):
    common = {
        "joins": "gb-eng-inspire",
        "coverage": {"country": "gb", "region": "eng"},
        "owners": NONE,
    }
    (directory / "links.csv").write_text("ref,number\na,101\nb,102\nc,103\nc,104\n")
    (directory / "sales.csv").write_text("ref,amount\na,5000\nb,6200\nc,7300\n")
    record(
        directory,
        "gb-eng-lookup",
        "links.csv",
        "csv",
        {},
        join_key={"table": "number", "geometry": "ID"},
        **common,
    )
    record(
        directory,
        "gb-eng-sales",
        "sales.csv",
        "csv",
        {"last_sale_price": "amount"},
        join_key={"table": "ref", "geometry": "ID"},
        via={"source": "gb-eng-lookup", "field": "ref", "unique": True},
        **common,
    )


def digest(key):
    return sha256(key.encode()).hexdigest()


def footer(path):
    return json.loads((pq.read_metadata(path).metadata or {}).get(inspire.KEY, b"{}"))


def file(work, profile, code=LOW):
    return next(work.path(profile).rglob(f"jurisdiction={code}/part-*.parquet"))


@pytest.mark.parametrize("region", ["eng", "wls"])
def test_supported_records(region):
    directory = ROOT / "parcels/sources/gb" / region
    geometry = load(directory / "inspire.json")
    tables = tables_of(geometry, [directory / "price-paid.json", directory / "inspire-lookup.json"])
    inspire.validate(geometry, tables)


def test_overlap_conflict_and_sales(tmp_path, work):
    # One pair spans all three authorities, one ID has three different shapes.
    # Another sale has two different IDs. Neither ambiguous sale may attach.
    square = lot(0)
    rotated = shapely.Polygon(list(square.exterior.coords)[2:-1] + list(square.exterior.coords)[:3])
    path = harvest(
        tmp_path,
        {
            LAST: [("101", square), ("102", lot(2)), ("102", lot(1))],
            HIGH: [("101", rotated), ("102", lot(2)), ("104", lot(0))],
            LOW: [
                ("101", square),
                ("101", square),
                ("102", lot(1)),
                ("103", lot(0)),
                ("102", lot(4, size=0.002)),
            ],
        },
    )
    sale_tables(tmp_path)
    report = conform(path, work)
    assert report.counts["features"] == 11
    assert report.counts["inspireDuplicates"] == 4
    assert report.counts["exactDuplicates"] == 1
    assert report.counts["inspireConflictingIds"] == 1
    assert report.detail["jurisdictions"] == 2
    assert "distinct footprints" in str(report.warnings)
    assert "102" not in str(report.as_dict())
    values = conformed(work)
    assert set(values) == {
        f"gb/{LOW}/101",
        f"gb/{LOW}/102",
        f"gb/{LOW}/102#2",
        f"gb/{HIGH}/102",
        f"gb/{LOW}/103",
        f"gb/{HIGH}/104",
    }
    first = values.pop(f"gb/{LOW}/101")
    assert first["last_sale_price"] == 5000
    assert first["stack_size"] == 2
    assert all(row["last_sale_price"] is None for row in values.values())
    blocks = tmp_path / "blocks"
    source(blocks, [({"ID": "1", "OA21CD": "E00999001"}, lot(0, size=0.01))])
    stamp(path, work, blocks / "features.gpkg")
    write(path, work)
    for profile in ("normalised", "full"):
        assert footer(file(work, profile)) == {
            digest(f"gb/{LOW}/101"): {"aliases": [HIGH, LAST], "conflict": False},
            digest(f"gb/{LOW}/102"): {"aliases": [], "conflict": True},
            digest(f"gb/{LOW}/102#2"): {"aliases": [LAST], "conflict": True},
        }
        assert footer(file(work, profile, HIGH)) == {
            digest(f"gb/{HIGH}/102"): {"aliases": [LAST], "conflict": True},
        }
    assert not check(work).detail["problems"]
    # Only the two footprints that originally appeared in LAST should go.
    private = tmp_path / "private.csv"
    private.write_text(f"key\ngb/{LAST}/102\n")
    assert suppress(work, private).counts["suppressed"] == 2
    for profile in ("normalised", "full"):
        kept = tree(work, profile)
        assert f"gb/{LOW}/102" in kept
        assert f"gb/{LOW}/102#2" not in kept
        assert f"gb/{HIGH}/102" not in kept
    assert not check(work).detail["problems"]


def test_ordinary_sources_keep_authority_keys(tmp_path, work):
    path = harvest(tmp_path, {LOW: [("1", lot(0))], HIGH: [("1", lot(0))]}, name="other")
    assert conform(path, work).counts["parcels"] == 2


def test_unsafe_reconfiguration_stops_before_merging(tmp_path, work):
    path = harvest(tmp_path, {LOW: [("1", lot(0))], HIGH: [("1", lot(0))]})
    data = json.loads(path.read_text())
    data["conform"]["address"] = "TEXT"
    path.write_text(json.dumps(data))
    with pytest.raises(PipelineError, match="INSPIRE overlaps"):
        conform(path, work)


@pytest.mark.parametrize("code", ["W06999001", "W06999002"])
def test_suppression_restack_and_pruning(tmp_path, work, code):
    low, high = "W06999001", "W06999002"
    path = harvest(
        tmp_path,
        {
            low: [("1", lot(0)), ("2", lot(0)), ("3", lot(1)), ("TEST", lot(3))],
            high: [("1", lot(0)), ("3", lot(1)), ("TEST", lot(3))],
        },
        region="wls",
    )
    conform(path, work)
    write(path, work)
    assert len(footer(file(work, "normalised", low))) == 2
    assert len(footer(file(work, "full", low))) == 3
    assert not check(work).detail["problems"]
    private = tmp_path / "private.csv"
    private.write_text(f"key\ngb/{code}/1#2\n")
    report = suppress(work, private)
    assert report.counts["suppressed"] == 1
    assert report.counts["unmatchedKeys"] == 0
    for profile in ("normalised", "full"):
        entries = footer(file(work, profile, low))
        assert digest(f"gb/{low}/1") not in entries
        assert entries[digest(f"gb/{low}/3")]["aliases"] == [high]
        values = tree(work, profile)
        assert f"gb/{low}/1" not in values
        assert values[f"gb/{low}/2"]["stack_size"] == 1
    private.write_text(f"key\ngb/{high}/3\n")
    assert suppress(work, private).counts["suppressed"] == 1
    assert pq.read_metadata(file(work, "normalised", low)).metadata[inspire.KEY] == b"{}"
    assert not check(work).detail["problems"]


def test_guard_and_takedown_cover_original_authorities(tmp_path, work):
    # One older release with only the original code, another with the alias
    # in a different partition. A store in each must follow its release.
    path = harvest(
        tmp_path,
        {
            LOW: [("1", lot(0)), ("2", lot(0)), ("3", lot(1))],
            HIGH: [("1", lot(0)), ("3", lot(1))],
        },
    )
    conform(path, work)
    write(path, work)
    public = file(work, "normalised")
    original = public.read_bytes()
    other = tmp_path / "gb-eng-other.json"
    other.write_text(json.dumps(json.loads(path.read_text()) | {"id": "gb-eng-other"}))
    with pytest.raises(PipelineError, match="differs from the INSPIRE harvest"):
        write(other, work)
    assert public.read_bytes() == original
    assert not check_file(public)
    root = work_of(tmp_path / "fixture", [public])
    private = tmp_path / "private.csv"
    private.write_text(f"key\ngb/{LOW}/999\n")
    suppress(Work(root), private)
    private.write_text(f"key\ngb/{HIGH}/1\n")
    base = tmp_path / "base"
    with pytest.raises(PipelineError, match="holds a parcel of the suppression list"):
        release(work, [root], base, suppression=private)
    s3 = FakeS3()
    release(work, [root], base, created="2027-02-01", gate=Gate(frozenset({"gb"})))
    publish(work, base, client=s3, web=s3.web(), environment=ENVIRONMENT)
    key = "/".join(public.parts[-4:])
    s3.objects[f"2027.01/{key}"] = {"Body": public.read_bytes()}
    # Even if the current version no longer contains the listed parcel, search
    # other authority partitions when examining an older or interrupted build.
    with work.scratch("older") as scratch, work.duckdb(scratch) as con:
        assert _holds(con, Bucket(s3, "parcels"), "2027.01", {f"gb/{HIGH}/1"}, scratch)
        assert not _holds(con, Bucket(s3, "parcels"), "2027.01", {f"gb/{HIGH}/2"}, scratch)
    # A previous harvest may have had only the canonical code.
    table = pq.ParquetFile(public).read()
    md = dict(pq.read_metadata(public).metadata)
    md[inspire.KEY] = b"{}"
    md.pop(b"ARROW:schema")
    older = tmp_path / "older.parquet"
    pq.write_table(table.replace_schema_metadata(md), older)
    s3.objects[f"2026.12/{key}"] = {"Body": older.read_bytes()}
    for version in ("2026.12", "2027.01", "2027.02"):
        s3.objects[f"{version}/stores/example.tar.gz"] = {"Body": b"example"}
    report = withdraw(
        work,
        base,
        client=s3,
        web=s3.web(),
        environment=ENVIRONMENT,
        suppression=private,
        created="2027-02-02",
    )
    assert report.counts["parcelsRemoved"] == 1
    assert report.counts["unmatchedKeys"] == 0
    assert report.counts["releasesDeleted"] == 3
    pointer = json.loads(s3.objects["latest.json"]["Body"])
    assert pointer["withdrawn"] == ["2026.12", "2027.01", "2027.02"]
    current = pointer["release"]
    assert {k.split("/")[0] for k in s3.objects} == {"latest.json", current}
    assert set(rows(base / current)) == {f"gb/{LOW}/2", f"gb/{LOW}/3"}
    assert footer(base / current / key) == {
        digest(f"gb/{LOW}/3"): {"aliases": [HIGH], "conflict": False},
    }


def test_missing_and_invalid_aliases_fail_check(tmp_path, work):
    path = harvest(tmp_path, {LOW: [("1", lot(0))], HIGH: [("1", lot(0))]})
    conform(path, work)
    write(path, work)
    public = file(work, "normalised")
    table = pq.ParquetFile(public).read()
    md = dict(pq.read_metadata(public).metadata)
    md.pop(b"ARROW:schema")
    original = json.loads(md.pop(inspire.KEY))
    pq.write_table(table.replace_schema_metadata(md), public, compression="zstd")
    assert "missing INSPIRE metadata" in str(check_file(public))
    assert "missing INSPIRE metadata" in str(check(work).detail["problems"])
    with (
        work.scratch("verify") as scratch,
        work.duckdb(scratch) as con,
        pytest.raises(PipelineError, match="missing INSPIRE metadata"),
    ):
        describe(con, work.path("normalised"))
    md[inspire.KEY] = b"\xff"
    pq.write_table(table.replace_schema_metadata(md), public, compression="zstd")
    assert "invalid INSPIRE metadata" in str(check_file(public))
    assert "invalid INSPIRE metadata" in str(check(work).detail["problems"])
    md[inspire.KEY] = b"{}"
    pq.write_table(table.replace_schema_metadata(md), public, compression="zstd")
    assert "INSPIRE metadata differs" in str(check(work).detail["problems"])
    entry = original[digest(f"gb/{LOW}/1")]
    private = tmp_path / "private.csv"
    private.write_text(f"key\ngb/{HIGH}/1\n")
    stripped = work_of(tmp_path / "stripped", [public])
    stripped_public = next((stripped / "normalised").rglob("*.parquet"))
    md.pop(inspire.KEY)
    pq.write_table(table.replace_schema_metadata(md), stripped_public, compression="zstd")
    with pytest.raises(PipelineError, match="missing INSPIRE metadata"):
        suppress(Work(stripped), private)
    assert not (stripped / "normalised").exists()
    for malformed in (
        {"0" * 64: entry},
        {digest(f"gb/{LOW}/1"): entry | {"aliases": [LOW]}},
        {digest(f"gb/{LOW}/1"): entry | {"aliases": ["W06999001"]}},
        {digest(f"gb/{LOW}/1"): entry | {"aliases": [HIGH, HIGH]}},
        {digest(f"gb/{LOW}/1"): entry | {"extra": "TEST"}},
    ):
        md[inspire.KEY] = json.dumps(malformed).encode()
        pq.write_table(table.replace_schema_metadata(md), public, compression="zstd")
        assert "invalid INSPIRE metadata" in str(check_file(public))
        assert "invalid INSPIRE metadata" in str(check(work).detail["problems"])
    with pytest.raises(PipelineError, match="invalid INSPIRE metadata"):
        suppress(work, private)
    assert not work.path("normalised").exists()


def test_release_rejects_split_harvest(tmp_path, work):
    roots = []
    for code in (LOW, HIGH):
        directory = tmp_path / code
        path = harvest(directory, {code: [("1", lot(0))]})
        conform(path, work)
        write(path, work)
        public = file(work, "normalised", code)
        assert not check_file(public)
        assert pq.read_metadata(public).metadata[inspire.KEY] == b"{}"
        roots.append(work_of(directory / "fixture", [public]))
    with pytest.raises(PipelineError, match="one regional harvest"):
        release(work, roots, tmp_path / "base")

    # Moving the files under one root cannot make them a single harvest.
    files = [next(r.rglob("part-*.parquet")) for r in roots]
    combined = work_of(tmp_path / "combined", files)
    assert "unflagged repeated INSPIRE" in str(check(Work(combined)).detail["problems"])
    with pytest.raises(PipelineError, match="unflagged repeated INSPIRE"):
        release(work, [combined], tmp_path / "base", gate=Gate(frozenset({"gb"})))

    # Even a conflict flag on each copy must not legitimise double counting.
    for public in (combined / "normalised").rglob("*.parquet"):
        table = pq.ParquetFile(public).read()
        md = dict(pq.read_metadata(public).metadata)
        md.pop(b"ARROW:schema")
        md[inspire.KEY] = json.dumps(
            {digest(table["key"][0].as_py()): {"aliases": [], "conflict": True}}
        ).encode()
        pq.write_table(table.replace_schema_metadata(md), public, compression="zstd")
    assert "duplicate INSPIRE footprint" in str(check(Work(combined)).detail["problems"])
    with pytest.raises(PipelineError, match="duplicate INSPIRE footprint"):
        release(work, [combined], tmp_path / "base", gate=Gate(frozenset({"gb"})))

    welsh = "W06999001"
    path = harvest(tmp_path / "wls", {welsh: [("1", lot(0))]}, region="wls")
    conform(path, work)
    write(path, work)
    second = work_of(tmp_path / "welsh", [file(work, "normalised", welsh)])
    with pytest.raises(PipelineError, match="England and Wales share an INSPIRE ID"):
        release(work, [roots[0], second], tmp_path / "base", gate=Gate(frozenset({"gb"})))
