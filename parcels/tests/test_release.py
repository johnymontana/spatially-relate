"""The release, publish, withdraw and stores stages."""

import io
import json
import re
import shutil
import subprocess
import sys
import tarfile

import pyarrow as pa
import pyarrow.parquet as pq
import pytest

from parcels import schema
from parcels.pipeline import bucket
from parcels.pipeline.conform import conform
from parcels.pipeline.publish import publish
from parcels.pipeline.release import Gate, next_id, read_latest, release, verify
from parcels.pipeline.stores import stores
from parcels.pipeline.suppress import suppress
from parcels.pipeline.withdraw import withdraw
from parcels.pipeline.work import PipelineError, Work, read_json, write_json
from parcels.pipeline.write import write
from parcels.schema import release as contract
from parcels.schema.check import check_file
from parcels.tests.pipeline import RECORD, ROOT
from parcels.tests.releases import (
    CURRENT,
    ENVIRONMENT,
    FIXTURES,
    MAKE,
    RELEASE,
    FakeS3,
    area_names,
    fixture_works,
    latest,
    rows,
)
from parcels.tests.test_contract import content

OPEN = Gate(frozenset({"ca", "gb"}), True, True, True)
US = ("99001", "99003", "99007")
SECRETS = ("do-not-log", "KEYID", "SECRET")


@pytest.fixture
def base(tmp_path):
    return tmp_path / "base"


@pytest.fixture(scope="module")
def finished(tmp_path_factory):
    """The release of the fixture, without the prebuilt store that does not exist. Tests copy
    it before they change it."""
    root = tmp_path_factory.mktemp("release")
    report = release(
        Work(root / "work", memory="1GB"),
        fixture_works(root / "in"),
        root / "base",
        gate=OPEN,
        created=MAKE.CREATED,
        replaces=latest(root / "old.json", "2026.11", MAKE.WITHDRAWN),
        area_names=area_names(root / "names.csv"),
        row_group=MAKE.ROW_GROUP,
    )
    return root / "base", report


@pytest.fixture
def made(finished, base):
    return shutil.copytree(finished[0], base)


def files(root):
    return {p.relative_to(root).as_posix(): p for p in root.rglob("*") if p.is_file()}


def change_record(directory, change):
    (path,) = (directory / "records").glob("*.json")
    record = json.loads(path.read_text())
    change(record)
    write_json(path, record)


# --- release ---------------------------------------------------------------------------------


def test_the_stage_reproduces_the_fixture_release(finished):
    made, report = finished
    got, want = files(made), files(RELEASE)
    assert got.keys() == want.keys() - {"2027.01/stores.json"}
    for name, path in got.items():
        assert content(path) == content(want[name]), name
        if path.suffix == ".parquet":
            assert check_file(path) == [] or path.name == "areas.parquet"
    assert pq.read_schema(got["2027.01/areas.parquet"]) == pq.read_schema(
        want["2027.01/areas.parquet"]
    )
    assert report.detail["release"] == "2027.01" and report.detail["withdrawn"] == ["2026.12"]
    assert report.detail["gate"]["lifted"] == [
        "--allow-countries ca,gb",
        "--allow-presumed",
        "--publish-organisation-names",
        "--allow-uk-sale-prices",
    ]
    assert report.counts["organisationNamesWithheld"] == 0


def test_by_default_no_owner_name_leaves(work, tmp_path, base):
    report = release(work, fixture_works(tmp_path / "in", *US), base, created="2027-02-03")
    assert report.detail["release"] == "2027.02" and report.detail["gate"] == {"lifted": []}
    assert read_json(base / "2027.02/manifest.json")["gate"] == {"lifted": []}
    got = rows(base / "2027.02")
    before = rows(CURRENT)
    named = [r for k, r in before.items() if k in got and r["owner_name"]]
    assert len(named) == report.counts["organisationNamesWithheld"] > 0
    assert {k: r | {"owner_name": None} for k, r in before.items() if k in got} == got
    for path in (base / "2027.02").rglob("part-*.parquet"):
        assert check_file(path) == []
    assert any("first release" in w for w in report.warnings)
    assert any("no suppression list" in w for w in report.warnings)


@pytest.mark.parametrize(
    ("codes", "gate", "message"),
    [
        (("9901001",), Gate(presumed=True), "no sources of ca .--allow-countries"),
        (("9901001", "E09999001"), Gate(), "no sources of ca, gb"),
        (("E09999001",), Gate(frozenset({"ca"})), "no sources of gb"),
    ],
)
def test_the_gate_holds_back_other_countries(work, tmp_path, base, codes, gate, message):
    with pytest.raises(PipelineError, match=message):
        release(work, fixture_works(tmp_path / "in", *codes), base, gate=gate)
    assert not base.exists()


def rewritten(directory, change):
    """Change the metadata or the rows of the files of a work directory."""
    for path in (directory / "normalised").rglob("*.parquet"):
        file = pq.ParquetFile(path)
        table = file.read()
        metadata = dict(table.schema.metadata)
        table = change(table, metadata) or table
        pq.write_table(table.replace_schema_metadata(metadata), path, compression="zstd")


def relicensed(directory, **values):
    def credits(_, metadata):
        found = json.loads(metadata[b"parcels:sources"])
        metadata[b"parcels:sources"] = json.dumps([s | values for s in found]).encode()

    rewritten(directory, credits)


def test_the_gate_holds_back_presumed_sources(work, tmp_path, base):
    (one,) = fixture_works(tmp_path / "in", "99001")
    relicensed(one, license_class="presumed")
    change_record(one, lambda r: r["license"].update({"class": "presumed"}))
    with pytest.raises(PipelineError, match="no presumed sources: us-zz-example .--allow-presumed"):
        release(work, [one], base)
    report = release(work, [one], base, gate=Gate(presumed=True))
    assert report.detail["gate"]["lifted"] == ["--allow-presumed"]
    (object_,) = read_json(base / report.detail["release"] / "manifest.json")["objects"]
    assert object_["license_class"] == "presumed"


def test_the_gate_holds_back_uk_sale_prices(work, tmp_path, base):
    (one,) = fixture_works(tmp_path / "in", "E09999001")

    def sold(table, _):
        n = table.num_rows
        for name, values in (
            ("last_sale_price", pa.array([1000.0] * n)),
            ("currency", pa.array(["GBP"] * n)),
        ):
            table = table.set_column(table.schema.names.index(name), name, values)
        return table

    rewritten(one, sold)
    gate = Gate(frozenset({"gb"}))
    with pytest.raises(PipelineError, match="no sale prices of gb/E09999001"):
        release(work, [one], base, gate=gate)
    release(work, [one], base, gate=Gate(frozenset({"gb"}), uk_sale_prices=True))


@pytest.mark.parametrize(
    ("change", "message"),
    [
        (lambda r: r.update(status="candidate"), "nobody has reviewed"),
        (
            lambda r: r["access"].update(protocol="file", url="a.gpkg"),
            "the protocol file is not released",
        ),
        (lambda r: r["license"].update(url="https://example.org/other"), "differs from the files"),
        (lambda r: r["coverage"].update(region="yy"), "outside its region"),
    ],
)
def test_a_record_that_does_not_fit_stops_the_release(work, tmp_path, base, change, message):
    (one,) = fixture_works(tmp_path / "in", "99001")
    change_record(one, change)
    with pytest.raises(PipelineError, match=message):
        release(work, [one], base)
    assert not (base / "latest.json").exists() and not list(base.glob("*"))


def test_inputs_that_cannot_be_one_release(work, tmp_path, base):
    (one,) = fixture_works(tmp_path / "in", "99001")
    with pytest.raises(PipelineError, match="us/99001 comes from two inputs"):
        release(work, [one, one], base)
    shutil.copytree(one, tmp_path / "other")
    for path in (tmp_path / "other/normalised").rglob("jurisdiction=99001"):
        path.rename(path.with_name("jurisdiction=99002"))
    relicensed(tmp_path / "other", retrieved="2027-01-16")
    with pytest.raises(PipelineError, match="two retrievals"):
        release(work, [one, tmp_path / "other"], base)
    (one / "records/us-zz-example.json").unlink()
    with pytest.raises(PipelineError, match="no record of us-zz-example"):
        release(work, [one], base)
    with pytest.raises(PipelineError, match="no public file"):
        release(work, [tmp_path / "nothing"], base)


def test_a_broken_file_is_not_released(work, tmp_path, base):
    (one,) = fixture_works(tmp_path / "in", "99001")
    rewritten(
        one,
        lambda t, _: t.set_column(
            t.schema.names.index("stack_size"),
            "stack_size",
            pa.array([7] * t.num_rows, pa.int32()),
        ),
    )
    with pytest.raises(PipelineError, match="breaks the contract: the stack columns"):
        release(work, [one], base)
    assert not list(base.glob("*")) and not list(base.glob(".*"))


def test_conform_keeps_the_records_for_a_release(work, base):
    conform(RECORD, work, retrieved="2027-01-15")
    write(RECORD, work)
    got = {p.name for p in work.path("records").iterdir()}
    assert got == {"us-zz-raw-parcels.json", "us-zz-raw-tax-roll.json"}
    with pytest.raises(PipelineError, match="the protocol file is not released"):
        release(work, [work.root], base)


def test_a_list_must_have_been_applied(work, tmp_path, base):
    (one,) = fixture_works(tmp_path / "in", "99001")
    path = tmp_path / "list.csv"
    path.write_text("key\nus/99001/030-100#2\n")
    with pytest.raises(PipelineError, match="was not applied"):
        release(work, [one], base, suppression=path)
    write_json(one / "reports/suppress.json", {"applied": True})
    with pytest.raises(PipelineError, match="us/99001 holds a parcel of the suppression") as e:
        release(work, [one], base, suppression=path)
    assert "030" not in str(e.value)


def test_an_owner_added_after_suppress_stops_a_release(work, tmp_path, base):
    (one,) = fixture_works(tmp_path / "in", "99001")
    shutil.copytree(FIXTURES / "full", one / "full")
    suppress(Work(one, memory="1GB"), listed(tmp_path, "key\nus/99001/030-100\n"))
    digest = schema.owner_key("99001", "JORDAN EXAMPLE").rpartition("/")[2]
    path = listed(tmp_path, f"key,owner_hash\nus/99001/030-100,{digest}\n")
    with pytest.raises(PipelineError, match="us/99001 holds a parcel of the suppression") as e:
        release(work, [one], base, suppression=path)
    assert digest not in str(e.value) and not base.exists()
    suppress(Work(one, memory="1GB"), path)
    release(work, [one], base, suppression=path)
    # Without the names nobody can tell whether the owner is in the release.
    shutil.rmtree(one / "full")
    with pytest.raises(PipelineError, match="owner hashes need the full profile of country=us"):
        release(work, [one], base, suppression=path)
    path = listed(tmp_path, f"owner_hash\nowner/99003/{digest}\n")
    release(work, [one], base, suppression=path)


def test_the_next_id():
    assert next_id("2027-01-20", []) == "2027.01"
    assert next_id("2027-01-20", ["2026.12", None]) == "2027.01"
    assert next_id("2027-01-20", ["2027.01"]) == "2027.01.1"
    assert next_id("2027-01-20", ["2027.01", "2027.01.1"]) == "2027.01.2"
    assert next_id("2027-01-20", ["2027.01.9"]) == "2027.01.91"
    assert next_id("2027-02-01", ["2027.01.99"]) == "2027.02"
    for created, used in (("2027-01-31", "2027.01.99"), ("2027-01-31", "2027.02")):
        with pytest.raises(PipelineError, match="no release id of 2027.01"):
            next_id(created, [used])


def test_the_next_release_goes_on_from_the_last(work, tmp_path, base):
    works = fixture_works(tmp_path / "in", "99001")
    latest(base / "latest.json", "2027.01", ["2026.12", "2027.01.1"])
    report = release(work, works, base, created="2027-01-25")
    assert report.detail["release"] == "2027.01.2" and report.detail["replaced"] == "2027.01"
    assert read_latest(base)["withdrawn"] == ["2026.12", "2027.01.1"]
    with pytest.raises(PipelineError, match="is not a date"):
        release(work, works, base, created="January")
    write_json(tmp_path / "future.json", read_json(base / "latest.json") | {"version": "1.0"})
    with pytest.raises(PipelineError, match="version"):
        release(work, works, base, replaces=tmp_path / "future.json")


def test_the_published_pointer_can_be_replaced_from_its_address(work, tmp_path, base):
    s3 = FakeS3()
    path = latest(tmp_path / "l.json", "2027.01", ["2026.12"])
    s3.objects["latest.json"] = {"Body": path.read_bytes()}
    works = fixture_works(tmp_path / "in", "99001")
    url = "https://data.example.org/latest.json"
    report = release(work, works, base, created="2027-01-25", replaces=url, client=s3.web())
    assert (report.detail["release"], report.detail["withdrawn"]) == ("2027.01.1", ["2026.12"])
    del s3.objects["latest.json"]
    with pytest.raises(PipelineError, match="answered 404"):
        release(work, works, base, replaces=url, client=s3.web())


@pytest.mark.parametrize(
    ("text", "message"),
    [
        ("a,b\n", "the columns area and name"),
        ("area,name\nus/county/1,X\n", "is not a us/county code"),
        ("area,name\nus/county/99001,X\nus/county/99001,Y\n", "has two names"),
    ],
)
def test_bad_area_names_are_refused(work, tmp_path, base, text, message):
    (tmp_path / "n.csv").write_text(text)
    works = fixture_works(tmp_path / "in", "99001")
    with pytest.raises(PipelineError, match=message):
        release(work, works, base, area_names=tmp_path / "n.csv")


def verified(work, base):
    now = read_latest(base)
    entry = {"bytes": now["manifest_bytes"], "sha256": now["manifest_sha256"]}
    with work.scratch("t") as scratch, work.duckdb(scratch) as con:
        return verify(con, base / now["release"], now["release"], entry)


def repoint(base):
    """Make latest.json and the manifest state the files as they are."""
    directory = base / "2027.01"
    manifest = read_json(directory / "manifest.json")
    for file in manifest["files"].values():
        file |= MAKE.digest(directory / file["path"])
    write_json(directory / "manifest.json", manifest)
    made = MAKE.digest(directory / "manifest.json")
    now = read_json(base / "latest.json")
    now |= {"manifest_bytes": made["bytes"], "manifest_sha256": made["sha256"]}
    write_json(base / "latest.json", now)


def edit(path, change):
    document = read_json(path)
    change(document)
    write_json(path, document)


def edit_areas(path, change):
    table = pq.ParquetFile(path).read()
    pq.write_table(change(table), path, compression="zstd", row_group_size=MAKE.ROW_GROUP)


TAMPERED = [
    ("manifest.json", lambda d: d["objects"][0].update(rows=1), "differs from the data objects"),
    ("manifest.json", lambda d: d["objects"].reverse(), "differs from the data objects"),
    ("manifest.json", lambda d: d["totals"].update(rows=1), "the totals"),
    ("manifest.json", lambda d: d.update(extra=1), "Additional properties"),
    ("sources.json", lambda d: d["sources"][0].update(parcels=1), "sources.json differs"),
    ("sources.json", lambda d: d["sources"][0].update(url="https://example.org/"), "ATTRIBUTION"),
    ("areas.parquet", lambda t: t.slice(1), "areas.parquet is of another release"),
    ("areas.parquet", lambda t: t.take([1, 0, *range(2, len(t))]), "is not in order"),
    ("areas.parquet", lambda t: t.take([1, 1, *range(2, len(t))]), "areas.parquet differs"),
]


@pytest.mark.parametrize(("name", "change", "message"), TAMPERED)
def test_a_statement_that_is_not_true_is_found(made, work, name, change, message):
    verified(work, made)
    path = made / "2027.01" / name
    (edit_areas if path.suffix == ".parquet" else edit)(path, change)
    with pytest.raises(PipelineError, match="is not the file"):
        verified(work, made)
    repoint(made)
    with pytest.raises(PipelineError, match=message):
        verified(work, made)


def test_an_unlisted_file_is_found(made, work):
    (made / "2027.01/notes.txt").write_text("x")
    with pytest.raises(PipelineError, match=r"notes.txt is in no list"):
        verified(work, made)


# --- publish ---------------------------------------------------------------------------------


def published(work, base, s3, **more):
    more = {"environment": ENVIRONMENT, "web": s3.web()} | more
    report = publish(work, base, client=s3, **more)
    assert not any(s in json.dumps(report.as_dict()) for s in SECRETS)
    return report


def test_without_credentials_nothing_happens(work, tmp_path):
    some = {"PARCELS_S3_BUCKET": "b", "AWS_SECRET_ACCESS_KEY": "  "}
    report = publish(work, tmp_path / "no-such-base", environment=some)
    assert report.detail == {
        "skipped": True,
        "missing": [
            "PARCELS_S3_ENDPOINT",
            "AWS_ACCESS_KEY_ID",
            "AWS_SECRET_ACCESS_KEY",
            "PARCELS_PUBLIC_BASE",
        ],
    }
    done = subprocess.run(
        [sys.executable, "-m", "parcels.pipeline", "publish"]
        + ["--base", tmp_path / "none", "--work", tmp_path / "w"],
        cwd=ROOT,
        capture_output=True,
        text=True,
        env={"PATH": "/usr/bin:/bin"},
        check=False,
    )
    assert done.returncode == 0 and json.loads(done.stdout)["missing"] == list(bucket.VARIABLES)


def test_the_settings_keep_their_secrets():
    given = bucket.settings(ENVIRONMENT)
    assert not any(s in repr(given) for s in SECRETS)
    for name in ("PARCELS_S3_ENDPOINT", "PARCELS_PUBLIC_BASE"):
        for url in ("http://example.org", "https://SECRET@example.org", "https://example.org/?a"):
            with pytest.raises(PipelineError, match=f"{name} is not an https URL") as e:
                bucket.settings(ENVIRONMENT | {name: url})
            assert "SECRET" not in str(e.value)


def test_a_release_is_published_in_an_order_a_reader_can_follow(made, work):
    s3 = FakeS3()
    report = published(work, made, s3)
    sent = [key for _, key in s3.log]
    objects = read_json(made / "2027.01/manifest.json")["objects"]
    assert sent == [
        *(f"2027.01/{o['path']}" for o in objects),
        "2027.01/areas.parquet",
        "2027.01/sources.json",
        "2027.01/ATTRIBUTION.md",
        "2027.01/manifest.json",
        "latest.json",
    ]
    assert {k: o["Body"] for k, o in s3.objects.items()} == {
        k: p.read_bytes() for k, p in files(made).items()
    }
    assert report.counts == {"files": 11, "sent": 11, "alreadyThere": 0, "deleted": 0}
    assert report.detail["address"] == "https://data.example.org/2027.01"
    for key, o in s3.objects.items():
        (age,) = re.findall(r"max-age=(\d+)", o["CacheControl"])
        assert int(age) <= (60 if key == "latest.json" else 86400)
        assert "no-transform" in o["CacheControl"] and len(o["ContentMD5"]) == 24
    # Again: nothing is sent.
    assert published(work, made, s3).counts["sent"] == 0 and len(s3.log) == 11


def test_an_upload_that_stops_goes_on_and_cleans_up(made, work):
    s3 = FakeS3()
    s3.fail_at = "put 2027.01/sources.json"
    with pytest.raises(PipelineError, match="bucket: put_object: SlowDown") as e:
        published(work, made, s3)
    assert not any(s in str(e.value) for s in SECRETS)
    assert "latest.json" not in s3.objects and "2027.01/manifest.json" not in s3.objects
    s3.fail_at = None
    path = "2027.01/country=us/region=zz/jurisdiction=99009/part-0.parquet"
    s3.objects[path] = {"Body": b"of another build", "Metadata": {}}
    counts = published(work, made, s3).counts
    assert (counts["sent"], counts["alreadyThere"], counts["deleted"]) == (4, 7, 1)
    assert path not in s3.objects


def test_the_pointer_only_goes_forward(made, work, tmp_path):
    for release_, withdrawn, message in (
        ("2026.11", ["2026.10", "2026.12"], "does not list the withdrawn 2026.10"),
        ("2027.02", [], "is older than the published 2027.02"),
        ("2027.01", ["2026.12"], "is published with other content"),
    ):
        s3 = FakeS3()
        body = latest(tmp_path / "l.json", release_, withdrawn).read_bytes()
        s3.objects["latest.json"] = {"Body": body, "Metadata": {}}
        with pytest.raises(PipelineError, match=message):
            published(work, made, s3)
        assert s3.log == []


def header(name, value):
    def change(response):
        if value is None:
            response.headers.pop(name, None)
        elif response.status == 206:
            response.headers[name] = value
        return response

    return change


@pytest.mark.parametrize(
    ("change", "message"),
    [
        (header("etag", 'W/"weak"'), "no strong ETag"),
        (header("etag", None), "no strong ETag"),
        (header("content-encoding", "gzip"), "compresses"),
        (header("content-range", "bytes 0-3/*"), "range request"),
        (lambda r: type(r)(200, r.headers, r.body), "range request"),
        (lambda r: type(r)(403, r.headers, r.body), "answers 403"),
        (lambda r: type(r)(r.status, r.headers, io.BytesIO(b"{}")), "another manifest.json"),
    ],
)
def test_the_pointer_waits_for_the_public_address(made, work, change, message):
    s3 = FakeS3()
    with pytest.raises(PipelineError, match=message):
        published(work, made, s3, web=s3.web(change))
    assert "2027.01/manifest.json" in s3.objects and "latest.json" not in s3.objects


def test_a_changed_release_is_not_published(made, work):
    path = next((made / "2027.01").rglob("part-0.parquet"))
    path.write_bytes(path.read_bytes() + b"x")
    s3 = FakeS3()
    with pytest.raises(PipelineError, match="a data object: data that cannot be read"):
        published(work, made, s3)
    assert s3.log == []


# --- withdraw --------------------------------------------------------------------------------


def listed(tmp_path, text):
    path = tmp_path / "list.csv"
    path.write_text(text)
    return path


def withdrawn(work, base, s3, path, **more):
    more = {"environment": ENVIRONMENT, "web": s3.web(), "created": "2027-01-28"} | more
    report = withdraw(work, base, suppression=path, client=s3, **more)
    text = json.dumps(report.as_dict())
    assert not any(s in text for s in (*SECRETS, "022-10", "030-100", "C-1"))
    return report


def test_a_takedown_replaces_the_release(made, work, tmp_path):
    s3 = FakeS3()
    published(work, made, s3)
    initial_gate = read_json(made / "2027.01/manifest.json")["gate"]
    before = rows(made / "2027.01")
    path = listed(tmp_path, "key\nus/99001/022-101\nus/99001/030-100#2\nus/99007/C-1\nus/1/x\n")
    report = withdrawn(work, made, s3, path)
    counts = report.counts
    assert (counts["parcelsRemoved"], counts["unmatchedKeys"]) == (4, 1)
    assert (counts["releasesDeleted"], counts["objectsDeleted"]) == (1, 10)
    assert report.detail["release"] == "2027.01.1" and report.detail["replaced"] == "2027.01"
    now = json.loads(s3.objects["latest.json"]["Body"])
    assert now["release"] == "2027.01.1" and now["withdrawn"] == ["2026.12", "2027.01"]
    assert not [k for k in s3.objects if k.startswith("2027.01/")]
    assert not (made / "2027.01").exists()
    verified(work, made)
    assert read_json(made / "2027.01.1/manifest.json")["gate"] == initial_gate
    after = rows(made / "2027.01.1")
    gone = {"us/99001/022-101", "us/99001/030-100", "us/99001/030-100#2", "us/99007/C-1"}
    assert before.keys() - after.keys() == gone
    two = after["us/99001/022-102"]
    assert (two["stack_size"], two["stack_lead"]) == (2, True)
    untouched = "country=us/region=zz/jurisdiction=99003/part-0.parquet"
    assert s3.objects[f"2027.01.1/{untouched}"]["Body"] == (CURRENT / untouched).read_bytes()
    index = pq.ParquetFile(made / "2027.01.1/areas.parquet").read().to_pylist()
    assert "Example County" in {r["name"] for r in index}
    # The pointer moves before anything is deleted, and the manifest is the first to go.
    order = [s3.log.index(x) for x in (("put", "2027.01.1/manifest.json"), ("put", "latest.json"))]
    last = len(s3.log) - 1 - s3.log[::-1].index(("put", "latest.json"))
    deleted = [i for i, (what, _) in enumerate(s3.log) if what == "delete"]
    assert order[0] < last < min(deleted)
    assert s3.log[min(deleted)] == ("delete", "2027.01/manifest.json")
    # Again: there is nothing left to do.
    size = len(s3.log)
    again = withdrawn(work, made, s3, path)
    assert again.counts["releasesDeleted"] == again.counts["sent"] == 0 and len(s3.log) == size


@pytest.mark.parametrize("fail_at", ["put 2027.01.1/sources", "put latest", "delete 2027.01/coun"])
def test_a_takedown_that_stops_can_run_again(made, work, tmp_path, fail_at):
    s3 = FakeS3()
    published(work, made, s3)
    path = listed(tmp_path, "key\nus/99003/1/001\n")
    s3.fail_at = fail_at
    with pytest.raises(PipelineError, match="SlowDown"):
        withdrawn(work, made, s3, path)
    s3.fail_at = None
    withdrawn(work, made, s3, path)
    now = json.loads(s3.objects["latest.json"]["Body"])
    assert now["release"] == "2027.01.1" and now["withdrawn"] == ["2026.12", "2027.01"]
    assert {k.split("/")[0] for k in s3.objects} == {"latest.json", "2027.01.1"}
    assert "us/99003/1/001" not in rows(made / "2027.01.1")


def test_the_current_release_is_downloaded_when_it_is_not_here(made, work, tmp_path):
    s3 = FakeS3()
    published(work, made, s3)
    here = tmp_path / "empty"
    withdrawn(work, here, s3, listed(tmp_path, "key\nus/99003/1/001\n"))
    assert set(files(here)) == {
        *(k for k in s3.objects if k.startswith("2027.01.1/")),
        "latest.json",
    }


def legacy_replacement(work, base, s3):
    """Seed a pre-retirement origin, which retained all previous releases."""
    fresh = FakeS3()
    published(work, base, fresh)
    s3.objects.update(fresh.objects)


def test_an_older_release_with_a_listed_parcel_goes_too(made, work, tmp_path):
    s3 = FakeS3()
    legacy_replacement(work, made, s3)
    shutil.move(made / "2027.01", tmp_path / "kept")
    works = fixture_works(tmp_path / "in2", "99003")
    release(work, works, made, created="2027-02-03")
    legacy_replacement(work, made, s3)
    # The current release does not hold the parcel; the older one does.
    report = withdrawn(work, made, s3, listed(tmp_path, "key\nus/99001/000-100\n"))
    assert (report.counts["parcelsRemoved"], report.counts["releasesDeleted"]) == (0, 1)
    now = json.loads(s3.objects["latest.json"]["Body"])
    assert now["release"] == "2027.02" and now["withdrawn"] == ["2026.12", "2027.01"]
    assert {k.split("/")[0] for k in s3.objects} == {"latest.json", "2027.02"}
    # An older release without it stays.
    release(work, works, made, created="2027-03-03")
    legacy_replacement(work, made, s3)
    report = withdrawn(work, made, s3, listed(tmp_path, "key\nus/99001/000-100\n"))
    assert report.counts["releasesDeleted"] == 0
    assert {k.split("/")[0] for k in s3.objects} == {"latest.json", "2027.02", "2027.03"}


def test_a_jurisdiction_can_empty(made, work, tmp_path):
    s3 = FakeS3()
    published(work, made, s3)
    keys = [k for k in rows(made / "2027.01") if k.startswith("us/99007/")]
    withdrawn(work, made, s3, listed(tmp_path, "\n".join(["key", *keys])))
    manifest = read_json(made / "2027.01.1/manifest.json")
    assert {o["license_class"] for o in manifest["objects"]} == {"open", "attribution"}
    ids = {s["id"] for s in read_json(made / "2027.01.1/sources.json")["sources"]}
    assert not {i for i in ids if "commons" in i}
    assert not (made / "2027.01.1/share-alike").exists() or not files(
        made / "2027.01.1/share-alike"
    )


def test_an_owner_is_found_through_the_full_profile(work, tmp_path, base):
    s3 = FakeS3()
    works = fixture_works(tmp_path / "in", "99001")
    release(work, works, base, created="2027-01-20")
    published(work, base, s3)
    shutil.copytree(FIXTURES / "full", works[0] / "full")
    full = rows(works[0] / "full")
    theirs = {
        k for k, r in full.items() if "Jordan Example" in (r["owner_name"], r["owner_name_2"])
    }
    digest = schema.owner_key("99001", "JORDAN EXAMPLE").rpartition("/")[2]
    path = listed(tmp_path, f"owner_hash\n{digest}\nowner/99003/{digest}\n")
    with pytest.raises(PipelineError, match="need the full profile of country=us"):
        withdrawn(work, base, s3, path)
    report = withdrawn(work, base, s3, path, full=works)
    assert report.counts["parcelsRemoved"] == len(theirs) > 0
    assert report.counts["unmatchedOwners"] == 1
    assert full.keys() - rows(base / "2027.01.1").keys() == theirs
    # A full profile of another harvest does not say whose parcels these are.
    (file,) = (works[0] / "full").rglob("*.parquet")
    table = pq.ParquetFile(file).read()
    pq.write_table(table.slice(1), file, compression="zstd")
    with pytest.raises(PipelineError, match="not that of the public files"):
        withdrawn(work, base, s3, path, full=works)


def test_older_releases_are_not_searched_by_owner_in_silence(work, tmp_path, base):
    s3 = FakeS3()
    works = fixture_works(tmp_path / "in", "99001")
    shutil.copytree(FIXTURES / "full", works[0] / "full")
    release(work, works, base, created="2027-01-20")
    legacy_replacement(work, base, s3)
    # The owner leaves the harvest, and the older release still has the parcels.
    digest = schema.owner_key("99001", "JORDAN EXAMPLE").rpartition("/")[2]
    path = listed(tmp_path, f"owner_hash\n{digest}\n")
    suppress(Work(works[0], memory="1GB"), path)
    release(work, works, base, created="2027-02-03")
    legacy_replacement(work, base, s3)
    report = withdrawn(work, base, s3, path, full=works)
    assert (report.counts["releasesDeleted"], report.counts["unmatchedOwners"]) == (0, 1)
    assert any("match no parcel of the current" in w for w in report.warnings)
    assert any(w.startswith("2027.01: not searched by owner") for w in report.warnings)
    report = withdrawn(work, base, s3, listed(tmp_path, "key\nus/99001/none\n"))
    assert not any("by owner" in w for w in report.warnings)


def test_a_takedown_of_every_parcel_is_atomic_and_keeps_all_ids(work, tmp_path, base):
    s3 = FakeS3()
    works = fixture_works(tmp_path / "in", "99003")
    for created in ("2027-01-20", "2027-02-03"):
        release(work, works, base, created=created)
        legacy_replacement(work, base, s3)
    log = list(s3.log)
    path = listed(tmp_path, "\n".join(["key", *rows(base / "2027.02")]))
    before = dict(s3.objects)
    s3.fail_at = "put latest"
    with pytest.raises(PipelineError, match="SlowDown") as error:
        withdrawn(work, base, s3, path)
    assert "us/" not in str(error.value)
    assert s3.log == log and s3.objects == before
    assert read_latest(base)["release"] == "2027.02"

    s3.fail_at = "delete 2027.01/country"
    with pytest.raises(PipelineError, match="SlowDown"):
        withdrawn(work, base, s3, path)
    pointer = {"version": contract.version(), "release": None, "withdrawn": ["2027.01", "2027.02"]}
    assert json.loads(s3.objects["latest.json"]["Body"]) == pointer == read_latest(base)
    assert s3.log[len(log)] == ("put", "latest.json")
    assert s3.log[len(log)+1] == ("delete", "2027.01/manifest.json")
    s3.fail_at = None
    report = withdrawn(work, base, s3, path)
    assert report.counts["objectsDeleted"] > 0 and report.counts["sent"] == 0
    assert set(s3.objects) == {"latest.json"}
    assert [p.name for p in base.iterdir()] == ["latest.json"]
    log = list(s3.log)
    assert withdrawn(work, base, s3, path).counts["objectsDeleted"] == 0
    assert log == s3.log
    with pytest.raises(PipelineError, match="No current release"):
        published(work, base, s3)
    report = release(work, works, base, created="2027-02-10")
    assert report.detail["release"] == "2027.02.1"
    published(work, base, s3)
    assert read_latest(base)["withdrawn"] == pointer["withdrawn"]


def test_replacement_retires_previous_stores_after_the_switch(work, tmp_path, base):
    works = fixture_works(tmp_path / "in", "99003")
    s3 = FakeS3()
    release(work, works, base, created="2027-01-01")
    published(work, base, s3)
    for key in ["2027.01/stores/example.tar.gz", "2027.01/stores.json", "other/keep", "2027.03/future"]:
        s3.objects[key] = {"Body": b"synthetic", "Metadata": {}}
    original = dict(s3.objects)
    release(work, works, base, created="2027-02-01")
    s3.fail_at = "put latest"
    with pytest.raises(PipelineError, match="SlowDown"):
        published(work, base, s3)
    assert all(s3.objects[k] == v for k, v in original.items())
    s3.fail_at = "delete 2027.01/stores"
    with pytest.raises(PipelineError, match="SlowDown"):
        published(work, base, s3)
    current = json.loads(s3.objects["latest.json"]["Body"])
    assert current["release"] == "2027.02" and current["withdrawn"] == ["2027.01"]
    assert s3.log[-1][0] == "delete"
    assert "2027.01/manifest.json" not in s3.objects
    s3.fail_at = None
    report = published(work, base, s3)
    assert report.counts["sent"] == 0 and report.counts["deleted"] > 0
    assert not any(k.startswith("2027.01/") for k in s3.objects)
    assert "other/keep" in s3.objects and "2027.03/future" in s3.objects
    assert not published(work, base, s3).counts["deleted"]


def test_a_null_release_keeps_a_reserved_id_even_if_local_content_survives(made, work):
    s3 = FakeS3()
    now = read_latest(made)
    pointer = {"version": contract.version(), "release": None, "withdrawn": [*now["withdrawn"], now["release"]]}
    s3.objects["latest.json"] = {"Body": json.dumps(pointer).encode(), "Metadata": {}}
    with pytest.raises(PipelineError, match="withdrawn"):
        published(work, made, s3)
    assert not s3.log


def test_a_takedown_does_not_look_done_when_it_is_not(work, tmp_path, base):
    path = listed(tmp_path, "key\nus/99003/1/001\n")
    with pytest.raises(PipelineError, match="not set: PARCELS_S3_ENDPOINT"):
        withdraw(work, base, suppression=path, environment={})
    with pytest.raises(PipelineError, match="give the suppression list"):
        withdraw(work, base, environment=ENVIRONMENT, client=FakeS3())
    with pytest.raises(PipelineError, match="the bucket has no release"):
        withdrawn(work, base, FakeS3(), path)


# --- stores ----------------------------------------------------------------------------------

(THEIRS,) = read_json(CURRENT / "stores.json")["stores"]


def credits_of(made):
    sources = read_json(made / "2027.01/sources.json")["sources"]
    keep = ("id", "license_class", "license_url", "attribution", "retrieved", "roll_year")
    return [{k: s[k] for k in keep} for s in sources]


def archive(directory, made, text=None, members=(), **changed):
    """An archive as the store builder makes it, with the report beside it."""
    directory.mkdir(exist_ok=True)
    buildings = THEIRS["layers"][1:]
    report = {
        "release": "2027.01",
        "area": "us/county/99001",
        "relate_version": "1.7.0",
        "parcels": THEIRS["parcels"],
        "relationships": THEIRS["relationships"],
        "layers": buildings,
    } | changed
    id = report["area"].replace("/", "-")
    if text is None:
        text = (
            f"{report['release']} {report['area']} {THEIRS['parcels_left_out']} "
            f"parcels {report['release']} {json.dumps([*credits_of(made), *report['layers']], ensure_ascii=False)}"
        )
    write_json(directory / f"{id}.json", report)
    with tarfile.open(directory / f"{id}.tar.gz", "w:gz") as tar:
        for name, data in (
            (f"{id}/store.db", b"a store"),
            ("ATTRIBUTION.md", text.encode()),
            *members,
        ):
            info = tarfile.TarInfo(name)
            info.size = len(data)
            tar.addfile(info, io.BytesIO(data))
    return directory


def test_the_catalogue_is_that_of_the_fixture(made, work, tmp_path):
    report = stores(work, made, archive(tmp_path / "s", made), other_layers=True)
    assert report.detail["gate"] == {"lifted": ["--allow-other-layers"]}
    document = read_json(made / "2027.01/stores.json")
    (entry,) = document["stores"]
    own = ("bytes", "sha256", "path")
    assert {k: v for k, v in entry.items() if k not in own} == {
        k: v for k, v in THEIRS.items() if k not in own
    }
    assert entry["path"].endswith(f"us-county-99001-{entry['sha256'][:12]}.tar.gz")
    assert MAKE.digest(made / "2027.01" / entry["path"]) == {k: entry[k] for k in own[:2]}
    # A published release gets its stores later: the archives, then the catalogue.
    s3 = FakeS3()
    (made / "2027.01/stores.json").rename(tmp_path / "stores.json")
    published(work, made, s3)
    (tmp_path / "stores.json").rename(made / "2027.01/stores.json")
    sent = len(s3.log)
    published(work, made, s3)
    assert s3.log[sent:] == [("put", f"2027.01/{entry['path']}"), ("put", "2027.01/stores.json")]
    assert "max-age=60" in s3.objects["2027.01/stores.json"]["CacheControl"]
    # The stores of a withdrawn release go with it.
    withdrawn(work, made, s3, listed(tmp_path, "key\nus/99003/1/001\n"))
    assert not [k for k in s3.objects if "stores" in k]


def test_the_catalogue_keeps_other_areas_and_rechecks_their_terms(made, work, tmp_path):
    stores(work, made, archive(tmp_path / "county", made), other_layers=True)
    catalogue = made / "2027.01/stores.json"
    (county,) = read_json(catalogue)["stores"]
    city = archive(tmp_path / "city", made, area="us/place/9900100", layers=[], parcels=34)
    with pytest.raises(PipelineError, match="--allow-other-layers"):
        stores(work, made, city)
    assert read_json(catalogue)["stores"] == [county]
    stores(work, made, city, other_layers=True)
    first, last = read_json(catalogue)["stores"]
    assert first == county and last["id"] == "us-place-9900100"
    # A new build for the same county takes its place. The city stays unchanged.
    stores(work, made, archive(tmp_path / "again", made, layers=[]))
    first, kept = read_json(catalogue)["stores"]
    assert len(first["layers"]) == 1 and first["id"] == county["id"] and kept == last


def test_a_store_without_adjacency_needs_less_memory(made, work, tmp_path):
    some = THEIRS["parcels"] - 1
    given = archive(tmp_path / "s", made, layers=[], relationships={}, parcels=some)
    report = stores(work, made, given)
    (entry,) = read_json(made / "2027.01/stores.json")["stores"]
    assert entry["memory_estimate_bytes"] == some * contract.MEMORY_PER_PARCEL
    assert any(f"holds {some} of the" in w for w in report.warnings)


@pytest.mark.parametrize(
    ("changed", "message"),
    [
        ({}, "--allow-other-layers"),
        ({"layers": [], "release": "2026.12"}, "built from the release 2026.12"),
        ({"layers": [], "parcels": 99}, "of its 99 parcels"),
        ({"layers": [], "parcels": "9"}, "another type"),
        ({"layers": [], "relate_version": "1.7"}, "does not match"),
        ({"layers": [], "area": "us/county/99007"}, "no parcel of the area for a store"),
        ({"layers": [], "area": "us/town/99001"}, "no area kind"),
        ({"layers": [], "text": "nothing"}, "ATTRIBUTION.md does not say"),
        ({"layers": [], "members": [("../x", b"")]}, "not a plain file"),
        ({"layers": [], "members": [("notes", b"")]}, "does not belong"),
    ],
)
def test_a_store_that_cannot_be_listed(made, work, tmp_path, changed, message):
    with pytest.raises(PipelineError, match=message):
        stores(work, made, archive(tmp_path / "s", made, **changed))
    assert not (made / "2027.01/stores.json").exists()


def test_a_catalogue_that_does_not_agree_is_not_published(made, work, tmp_path):
    stores(work, made, archive(tmp_path / "s", made), other_layers=True)
    path = made / "2027.01/stores.json"
    for change, message in (
        (lambda d: d["stores"][0].update(parcels_left_out=0), "does not agree"),
        (lambda d: d["stores"][0].update(sha256="0" * 64), "does not agree"),
        (lambda d: d["stores"][0].update(bytes=1), "is not the archive"),
    ):
        before = path.read_bytes()
        edit(path, change)
        s3 = FakeS3()
        with pytest.raises(PipelineError, match=message):
            published(work, made, s3)
        assert s3.log == []
        path.write_bytes(before)


# --- the command line ------------------------------------------------------------------------


def test_release_from_the_command_line(tmp_path, base):
    works = fixture_works(tmp_path / "in", "99001", "9901001")
    command = [sys.executable, "-m", "parcels.pipeline", "release", *works]
    command += ["--base", base, "--work", tmp_path / "w", "--created", "2027-01-20"]
    done = subprocess.run(command, cwd=ROOT, capture_output=True, text=True, check=False)
    assert done.returncode == 2 and "--allow-countries" in done.stderr
    command += ["--allow-countries", "ca"]
    done = subprocess.run(command, cwd=ROOT, capture_output=True, text=True, check=False)
    assert done.returncode == 0, done.stderr
    report = json.loads(done.stdout)
    assert report["release"] == "2027.01" and report["gate"]["lifted"] == ["--allow-countries ca"]
    assert (base / "latest.json").is_file()


def test_disclosure_agrees_with_objects_and_old_manifests_still_read(made, work):
    path = made / "2027.01/manifest.json"
    data = read_json(path)
    data["gate"]["lifted"] = []
    write_json(path, data)
    repoint(made)
    with pytest.raises(PipelineError, match="gate does not allow"):
        verified(work, made)
    del data["gate"]
    write_json(path, data)
    repoint(made)
    assert "gate" not in verified(work, made)


def test_publishing_cannot_inject_a_future_cleanup_target(work, made):
    s3 = FakeS3()
    published(work, made, s3)
    key = "2027.12/stores/keep.tar.gz"
    s3.objects[key] = {"Body": b"synthetic", "Metadata": {}}
    original = dict(s3.objects)
    pointer = read_latest(made)
    pointer["withdrawn"].append("2027.12")
    write_json(made / "latest.json", pointer)
    with pytest.raises(PipelineError, match="unrelated"):
        published(work, made, s3)
    assert s3.objects == original


def test_first_publish_cannot_reserve_a_future_id(work, made):
    pointer = read_latest(made)
    pointer["withdrawn"].append("9999.12.99")
    write_json(made / "latest.json", pointer)
    s3 = FakeS3()
    with pytest.raises(PipelineError, match="newer than all withdrawn"):
        published(work, made, s3)
    assert not s3.log


def test_superseding_a_failed_upload_retires_its_manifest(work, made, tmp_path):
    s3 = FakeS3()
    published(work, made, s3)
    inputs = fixture_works(tmp_path / "in", "99003")
    release(work, inputs, made, created="2027-02-01")
    s3.fail_at = "put latest"
    with pytest.raises(PipelineError, match="SlowDown"):
        published(work, made, s3)
    assert "2027.02/manifest.json" in s3.objects
    s3.fail_at = None
    release(work, inputs, made, created="2027-03-01")
    published(work, made, s3)
    assert read_latest(made)["withdrawn"] == ["2026.12", "2027.01", "2027.02"]
    assert {k.split("/")[0] for k in s3.objects} == {"latest.json", "2027.03"}


def test_cleanup_checks_the_listing_and_the_current_pointer(made, work, tmp_path):
    class BadListing(FakeS3):
        changed = False

        def list_objects_v2(self, **kw):
            page = super().list_objects_v2(**kw)
            if kw.get("Prefix") == "2027.02/" and not self.changed:
                page.setdefault("Contents", []).append({"Key": "2027.01/manifest.json"})
            if kw.get("Prefix") == "2027.01/" and self.changed:
                self.objects["latest.json"] = original
            return page

    s3 = BadListing()
    published(work, made, s3)
    original = s3.objects["latest.json"]
    release(work, fixture_works(tmp_path / "in", "99003"), made, created="2027-02-01")
    with pytest.raises(PipelineError, match="outside the expected release"):
        published(work, made, s3)
    assert s3.objects["latest.json"] == original
    s3.changed = True
    with pytest.raises(PipelineError, match="changed during cleanup"):
        published(work, made, s3)
    assert "2027.01/manifest.json" in s3.objects
    assert not any(op == "delete" for op, _ in s3.log)


@pytest.fixture(scope="module")
def batch_origin(tmp_path_factory):
    """The synthetic US release and its first parcel-only county catalogue."""
    root = tmp_path_factory.mktemp("batch-origin")
    local = root / "local"
    work = Work(root / "work", memory="1GB")
    release(work, fixture_works(root / "in", *US), local, created="2027-01-25")
    stores(work, local, archive(root / "county", local, layers=[]))
    return local


def store_batch(origin, s3, tmp_path, monkeypatch, city=True):
    from parcels.operations import catalogue_stores

    root = tmp_path / "batch"
    root.mkdir()
    options = {"area": "us/place/9900100", "parcels": 34} if city else {}
    archive(root / "archives", origin, layers=[], **options)
    monkeypatch.setenv("SELECTION", options.get("area", "us/county/99001"))
    catalogue_stores(root, root / "base", bucket.Bucket(s3, "parcels"))


def test_store_batches_keep_prior_areas_without_writing_the_pointer(
    batch_origin, work, tmp_path, monkeypatch
):
    s3 = FakeS3()
    published(work, batch_origin, s3)
    index = "2027.01/stores.json"
    (county,) = json.loads(s3.objects[index]["Body"])["stores"]
    log = len(s3.log)
    store_batch(batch_origin, s3, tmp_path, monkeypatch)
    kept, city = json.loads(s3.objects[index]["Body"])["stores"]
    assert county == kept and city["area"] == "us/place/9900100"
    assert s3.log[log:] == [("put", "2027.01/" + city["path"]), ("put", index)]
    store_batch(batch_origin, s3, tmp_path / "batch", monkeypatch, city=False)
    assert json.loads(s3.objects[index]["Body"])["stores"][1] == city
    assert ("put", "latest.json") not in s3.log[log:]


@pytest.mark.parametrize("fault", ["archive", "missing", "size", "credits", "path", "id", "area"])
def test_a_bad_earlier_store_stops_a_batch(batch_origin, work, tmp_path, monkeypatch, fault):
    s3 = FakeS3()
    published(work, batch_origin, s3)
    index = "2027.01/stores.json"
    catalogue = json.loads(s3.objects[index]["Body"])
    (entry,) = catalogue["stores"]
    key = "2027.01/" + entry["path"]
    if fault == "archive":
        s3.objects[key]["Body"] = bytes(entry["bytes"])
    elif fault == "missing":
        del s3.objects[key]
    elif fault == "size":
        entry["bytes"] -= 1
    elif fault == "credits":
        entry["layers"][0]["origin"] = "another release"
    elif fault == "path":
        entry["path"] = "../../escape"
    elif fault == "id":
        catalogue["release"] = "2027.02"
    elif fault == "area":
        entry["area"] = "us/county/99003"
    s3.objects[index]["Body"] = json.dumps(catalogue).encode()
    log = list(s3.log)
    with pytest.raises(PipelineError):
        store_batch(batch_origin, s3, tmp_path, monkeypatch)
    assert s3.log == log


@pytest.mark.parametrize("change", ["pointer", "catalogue", "damaged"])
def test_store_batch_checks_the_origin_before_replacing_the_index(
    batch_origin, work, tmp_path, monkeypatch, change
):
    s3 = FakeS3()
    published(work, batch_origin, s3)
    index = "2027.01/stores.json"
    put = s3.put_object

    def during_upload(**kwargs):
        result = put(**kwargs)
        key = kwargs["Key"]
        if key.endswith(".tar.gz"):
            if change == "pointer":
                del s3.objects["latest.json"]
            elif change == "catalogue":
                s3.objects[index]["Body"] += b" "
            else:
                s3.objects[key]["Body"] = b"truncated"
        return result

    monkeypatch.setattr(s3, "put_object", during_upload)
    old = len(s3.log)
    with pytest.raises(PipelineError, match="changed|digest"):
        store_batch(batch_origin, s3, tmp_path, monkeypatch)
    assert len(s3.log) == old + 1 and s3.log[-1][1].endswith(".tar.gz")


def test_batch_rejects_stale_local_stores_and_files_outside_the_selection(
    batch_origin, tmp_path, work
):
    from parcels.operations import check_archives
    from parcels.pipeline.publish import publish_stores

    local = shutil.copytree(batch_origin, tmp_path / "local")
    current = read_latest(local)
    directory = local / current["release"]
    archives = archive(tmp_path / "city", local, area="us/place/9900100", layers=[], parcels=34)
    stores(work, local, archives)
    data = (directory / "stores.json").read_bytes()
    manifest = read_json(directory / "manifest.json")
    with pytest.raises(PipelineError, match="unselected"):
        publish_stores(None, directory, manifest, current, None, {"us/place/9900100"})
    with pytest.raises(PipelineError, match="wrong release"):
        publish_stores(
            None, directory, manifest, current | {"release": "2027.02"}, data, {"us/place/9900100"}
        )
    with pytest.raises(PipelineError, match="counties"):
        check_archives(archives, "us-place-9900100")
    path = archives / "us-place-9900100.tar.gz"
    path.rename(tmp_path / "elsewhere")
    path.symlink_to(tmp_path / "elsewhere")
    with pytest.raises(PipelineError, match="incomplete"):
        check_archives(archives, "us/place/9900100")


def test_store_archive_rejects_another_release_with_the_same_prefix(made, tmp_path, work):
    text = (
        f"2027.01.1 us/county/99001 {THEIRS['parcels_left_out']} "
        f"parcels 2027.01.1 {json.dumps(credits_of(made), ensure_ascii=False)}"
    )
    with pytest.raises(PipelineError, match="different parcel release"):
        stores(work, made, archive(tmp_path / "wrong", made, layers=[], text=text))


def test_ambiguous_store_catalogue_or_report_cannot_drop_an_area(batch_origin, tmp_path):
    from parcels.pipeline.release import parse

    previous = (batch_origin / "2027.01/stores.json").read_bytes()
    duplicate = previous.rstrip()[:-1] + b', "stores": []}'
    with pytest.raises(PipelineError, match="duplicate JSON member"):
        parse("stores.json", duplicate)
    report = tmp_path / "report.json"
    report.write_bytes(b'{"release":"2027.01.1","release":"2027.01"}')
    with pytest.raises(PipelineError, match="duplicate JSON member"):
        read_json(report)
