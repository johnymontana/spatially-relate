"""An inside point is insufficient for a crossing footprint."""

import pytest

from walkshed import buildings


def test_portland_key_sets_and_hypothetical_door():
    zone = dict(key="ten", band=600, originKey="square", geom="POLYGON((0 0,4 0,4 4,0 4,0 0))")
    features = [
        dict(key="inside", loc=[1.5, 1.5], geom="POLYGON((1 1,2 1,2 2,1 2,1 1))"),
        dict(key="straddle", loc=[3.5, 2], geom="POLYGON((2 1,5 1,5 3,2 3,2 1))"),
        dict(key="outside", loc=[7, 3], geom="POLYGON((6 2,8 2,8 4,6 4,6 2))"),
    ]
    links = [{"a": "inside", "b": "ten"}, {"a": "outside", "b": "fifteen"}]
    result = buildings(zone, features, links)
    assert (result["footprints"], result["stored"], result["points"]) == (1, 1, 2)
    assert [d["key"] for d in result["differences"]] == ["straddle"]
    assert result["differences"][0]["hypotheticalDoor"][0] > 4
    # The same count with different IDs must fail.
    with pytest.raises(ValueError, match="inside"):
        buildings(zone, features, [{"a": "outside", "b": "ten"}])
