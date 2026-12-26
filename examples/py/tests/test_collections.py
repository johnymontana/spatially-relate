import json
import sys
from pathlib import Path

import pytest
from shapely.geometry import shape

from spatially_relate.collections import capture, discover, Incomplete

sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "interop/collections"))
from recording import Recording, BIG


def read(folder, record, fetch=None, **opts):
    return capture(folder / "resume.sqlite", record.spec, record.metadata, fetch or record, **opts)


@pytest.mark.parametrize("kind", ["ogc", "arcgis"])
def test_resume_after_throttle_is_identical_to_clean_and_hides_upstream(tmp_path, kind):
    r = Recording(kind)
    last = "offset=2" if kind == "ogc" else "objectIds=" + str(BIG)

    def throttle(url):
        if last in url:
            return 429, "wrong", b"token=do-not-record"
        return r(url)

    with pytest.raises(Incomplete, match="throttled"):
        read(tmp_path, r, throttle)

    def timeout(url):
        raise TimeoutError("token=do-not-record")

    with pytest.raises(Incomplete, match="timeout") as error:
        read(tmp_path, r, timeout)
    result = read(tmp_path, r)
    assert result["audit"]["duplicates"] == 1
    assert result["audit"]["distinct"] == 3
    assert result["audit"]["pages"] == 2
    clean = tmp_path / "other"
    clean.mkdir()
    assert read(clean, Recording(kind)) == result
    assert "do-not-record" not in str(error.value) + json.dumps(result)
    raw = (tmp_path / "resume.sqlite").read_bytes()
    assert b"do-not-record" not in raw and b"omit" not in raw and b"https:" not in raw
    r.spec["bbox"] = [0, 0, 0.1, 0.1]
    with pytest.raises(Incomplete, match="another selection"):
        read(tmp_path, r)


def test_projected_ids_order_and_discovery(tmp_path):
    r = Recording("ogc")
    assert discover("ogc", r.metadata)["format"] == "application/geo+json"
    features = read(tmp_path, r)["features"]
    assert [f["id"] for f in features] == ["survey/parcel/" + k for k in "123"]
    assert shape(features[0]["geometry"]).bounds == pytest.approx(
        [0.0000898315, 0.0000898315, 0.0004491576, 0.0004491576], abs=1e-9
    )
    assert features[0]["properties"]["name"] == "Îlot 1"


@pytest.mark.parametrize(
    "mutation",
    [
        "loop",
        "foreign",
        "changed",
        "capped",
        "no-final",
        "drift",
        "broken",
        "offset",
        "crs",
        "selection",
        "credential",
    ],
)
def test_incomplete_ogc(tmp_path, mutation):
    r = Recording("ogc")
    page = r.pages["0"]
    link = page["links"][0]
    if mutation == "loop":
        link["href"] = "?offset=0"
    if mutation == "foreign":
        link["href"] = "https://else.example/collections/parcel/items?offset=2"
    if mutation == "changed":
        r.pages["2"]["numberMatched"] = 4
    if mutation == "no-final":
        page["links"] = []
    if mutation == "drift":
        r.pages["2"]["features"][0]["properties"]["name"] = "move"
    if mutation == "broken":
        r.pages.pop("2")
    if mutation == "offset":
        link["href"] = "?offset=2&offset=3"
    if mutation == "crs":
        page["contentCrs"] = "other"
    if mutation == "selection":
        link["href"] = "?offset=2&limit=600"
    if mutation == "credential":
        link["href"] = "?offset=2&token=do-not-record"
    with pytest.raises(Incomplete):
        read(tmp_path, r, max_pages=1 if mutation == "capped" else 20)
    if mutation in ["credential", "foreign", "loop", "selection"]:
        assert r.history == ["0"]


@pytest.mark.parametrize("kind", ["ogc", "arcgis"])
def test_revision_and_checkpoint_drift(tmp_path, kind):
    r = Recording(kind)
    with pytest.raises(Incomplete, match="changed revision"):
        read(tmp_path, r, lambda url: (200, "edition-2", b"{}"))
    with pytest.raises(Incomplete, match="page cap"):
        read(tmp_path, r, max_pages=1)
    r.pages["0" if kind == "ogc" else "1,2"]["features"].reverse()
    with pytest.raises(Incomplete, match="page drift"):
        read(tmp_path, r)


def test_arcgis_preserves_ring_and_date(tmp_path):
    r = Recording("arcgis")
    result = read(tmp_path, r)
    first, second, last = result["features"]
    assert last["id"] == "city/4/9007199254740993"
    assert len(shape(last["geometry"]).interiors) == 1
    assert last["properties"]["CODELabel"] == "Closed"
    assert last["properties"]["WHEN"] == "2027-01-11T00:00:00.123Z"
    assert second["properties"]["WHEN"] is None
    assert second["properties"]["HEIGHT"] is None and first["properties"]["HEIGHT"] == 0
    assert first["id"] != "survey/parcel/1"


@pytest.mark.parametrize(
    "failure",
    ["id", "limit", "inventory", "changed", "projection", "curvePaths", "z", "m", "hasZ", "hasM"],
)
def test_arcgis_transfer_limit_and_recovery(tmp_path, failure):
    r = Recording("arcgis")
    if failure in ("curvePaths", "z", "m"):
        r.pages["1,2"]["features"][0]["geometry"][failure] = 1
    if failure in ("hasZ", "hasM"):
        r.metadata[failure] = True
    if failure == "id":
        r.pages["1,2"]["features"].pop()
    if failure == "limit":
        r.pages[str(BIG)]["exceededTransferLimit"] = True
    if failure == "inventory":
        r.pages["list"]["exceededTransferLimit"] = True
    if failure == "changed":
        r.pages[str(BIG)]["features"][0]["attributes"]["HEIGHT"] = 3
    if failure == "projection":
        r.pages["1,2"]["spatialReference"] = {"wkid": 4326}
    with pytest.raises(Incomplete):
        read(tmp_path, r)
    assert read(tmp_path, Recording("arcgis"))["audit"]["complete"]


def test_split_and_budget(tmp_path):
    r = Recording("arcgis")
    r.pages["1,2"]["exceededTransferLimit"] = True
    with pytest.raises(Incomplete, match="byte cap"):
        read(tmp_path, r, max_bytes=100)
    assert read(tmp_path, r)["audit"]["splits"] == 1
    assert r.history[-4:] == ["1,2", "1", "2", str(BIG)]


@pytest.mark.parametrize("kind", ["arcgis", "ogc"])
def test_refuse_credentials_and_enforce_field_and_byte_caps(tmp_path, kind):
    r = Recording(kind)
    with pytest.raises(Incomplete):
        read(tmp_path, r, max_features=2)
    with pytest.raises(Incomplete):
        read(tmp_path, r, max_bytes=10)
    r.spec["fields"].append("apiKey")
    with pytest.raises(Incomplete, match="credential"):
        read(tmp_path, r)
    r.spec["fields"].pop()
    r.spec["url"] += "?token=do-not-record"
    with pytest.raises(Incomplete) as e:
        read(tmp_path, r)
    assert "do-not-record" not in str(e.value)
