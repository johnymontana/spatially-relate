"""The stages that the harvest and the store workflows need beside the pipeline's own."""

import json
import shutil

import pytest

from parcels.pipeline.harvest import choose, pack
from parcels.pipeline.publish import pull
from parcels.pipeline.release import release
from parcels.pipeline.stores import stores
from parcels.pipeline.suppress import suppress
from parcels.pipeline.work import PipelineError, Work, read_json
from parcels.tests.pipeline import LICENSE, tree
from parcels.tests.pipeline import record as write_record
from parcels.tests.releases import ENVIRONMENT, FakeS3, fixture_works, rows
from parcels.tests.test_release import archive, listed, made, published  # noqa: F401


@pytest.fixture
def catalogue(tmp_path):
    """A catalogue of four regions: one that may be harvested and three that may not."""
    root = tmp_path / "parcels/sources"
    reviewed = LICENSE | {"reviewed": {"by": "a person", "on": "2027-01-01"}}

    def add(region, name, license, **more):
        directory = root / "us" / region
        directory.mkdir(parents=True, exist_ok=True)
        conform = {"srs": "EPSG:4326", "parcel_id": "ID"}
        path = write_record(directory, name, "a.gpkg", "gpkg", conform, license=license, **more)
        data = json.loads(path.read_text(encoding="utf-8"))
        data["coverage"]["region"] = region
        path.write_text(json.dumps(data), encoding="utf-8")

    add("aa", "us-aa-parcels", reviewed)
    add("bb", "us-bb-parcels", reviewed, status="candidate")
    add("cc", "us-cc-parcels", reviewed | {"class": "presumed"})
    add("dd", "us-dd-parcels", reviewed)
    add(
        "dd",
        "us-dd-roll",
        reviewed | {"class": "restricted"},
        joins="us-dd-parcels",
        join_key={"table": "ID", "geometry": "ID"},
    )
    return root


def test_only_what_may_be_released_is_harvested(work, catalogue):
    report = choose(work, "us-*", catalogue=catalogue)
    assert report.detail["sources"] == [
        {
            "id": "us-aa-parcels",
            "record": "parcels/sources/us/aa/us-aa-parcels.json",
            "country": "us",
            "region": "aa",
        }
    ]
    reasons = report.detail["leftOut"]
    assert "nobody has verified" in reasons["us-bb-parcels"]
    assert "class presumed" in reasons["us-cc-parcels"]
    # A table that may not be published holds back the source it joins.
    assert "us-dd-roll has the licence class restricted" in reasons["us-dd-parcels"]
    assert "harvest us-dd-parcels" in reasons["us-dd-roll"]


def test_a_probe_may_name_any_record(work, catalogue):
    report = choose(work, region="us/dd", probe=True, catalogue=catalogue)
    assert [s["id"] for s in report.detail["sources"]] == ["us-dd-parcels", "us-dd-roll"]


@pytest.mark.parametrize(
    ("given", "message"),
    [
        ({}, "name the sources or a region"),
        ({"sources": "us-aa-parcels, us-xx"}, "no source record is named us-xx"),
        ({"region": "us/bb"}, "nothing to do. us-bb-parcels: nobody"),
        ({"region": "us/zz"}, "no record lies in us/zz"),
        ({"sources": "us-*", "probe": True, "most": 4}, "5 sources are more than 4"),
    ],
)
def test_a_choice_that_makes_no_sense_stops(work, catalogue, given, message):
    with pytest.raises(PipelineError, match=message):
        choose(work, catalogue=catalogue, **given)


def test_a_pack_has_no_owner_name_and_becomes_a_release(work, tmp_path):
    (source,) = fixture_works(tmp_path / "in", "99001")
    (source / "full").mkdir()
    (source / "full/part-0.parquet").write_text("names of people")
    (source / "areas").mkdir()
    (source / "areas/area-names.csv").write_text("area,name\nus/county/99001,Example County\n")
    report = pack(Work(source), tmp_path / "pack")
    assert report.counts["organisationNamesWithheld"] > 0
    names = {p.relative_to(tmp_path / "pack").parts[0] for p in (tmp_path / "pack").rglob("*")}
    assert names == {"normalised", "records", "areas"}
    packed = tree(Work(tmp_path / "pack"), "normalised")
    before = tree(Work(source), "normalised")
    assert packed == {k: r | {"owner_name": None} for k, r in before.items()}

    # The next workflow applies the list to the pack and releases it.
    gone = suppress(Work(tmp_path / "pack"), listed(tmp_path, "key\nus/99001/022-101\n"))
    assert gone.counts["suppressed"] == 1
    made = release(
        work,
        [tmp_path / "pack"],
        tmp_path / "base",
        created="2027-01-20",
        suppression=tmp_path / "list.csv",
    )
    assert made.counts["rows"] == 30
    assert "us/99001/022-101" not in rows(tmp_path / "base/2027.01")


@pytest.mark.parametrize("code", ["99003", "9901001"])
def test_a_pack_stops_at_what_waits_for_the_review(tmp_path, code):
    (source,) = fixture_works(tmp_path / "in", code)
    if code == "99003":
        (path,) = (source / "records").glob("*.json")
        data = read_json(path)
        del data["license"]["reviewed"]
        path.write_text(json.dumps(data), encoding="utf-8")
    with pytest.raises(PipelineError, match="reviewed its licence|before the legal review"):
        pack(Work(source), tmp_path / "pack")
    assert not (tmp_path / "pack").exists()


def test_a_second_run_adds_stores_to_the_published_ones(made, work, tmp_path):  # noqa: F811
    s3 = FakeS3()
    stores(work, made, archive(tmp_path / "one", made, layers=[]))
    published(work, made, s3)
    # Another machine has nothing of the release.
    other = tmp_path / "other"
    report = pull(work, other, "2027.01", environment=ENVIRONMENT, client=s3)
    assert report.counts == {"stores": 1}
    second = archive(
        tmp_path / "two", other, layers=[], area="us/state/99", parcels=1, relationships={}
    )
    text = " ".join(
        str(v)
        for v in (
            "2027.01 us/state/99 parcels 2027.01",
            49,
            31,
            6,
            json.dumps(read_json(made / "2027.01/sources.json"), ensure_ascii=False),
        )
    )
    shutil.rmtree(second)
    second = archive(
        tmp_path / "two",
        other,
        text=text,
        layers=[],
        area="us/state/99",
        parcels=1,
        relationships={},
    )
    stores(work, other, second)
    ids = [s["id"] for s in read_json(other / "2027.01/stores.json")["stores"]]
    assert ids == ["us-county-99001", "us-state-99"]
    sent = len(s3.log)
    published(work, other, s3)
    assert len(s3.log) == sent + 2  # the archive and the catalogue
    with pytest.raises(PipelineError, match="is 2027.01 and not 2026.12"):
        pull(work, other, "2026.12", environment=ENVIRONMENT, client=s3)
    with pytest.raises(PipelineError, match="not set"):
        pull(work, other, environment={})
