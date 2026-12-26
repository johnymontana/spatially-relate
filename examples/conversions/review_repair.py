"""Validate the bow tie and optionally create a separate, audited repair candidate."""
import argparse
import csv
import json
from pathlib import Path

import shapely

SOURCE = Path(__file__).resolve().parents[2] / "fixtures/geometry/dimensions.csv"


def candidate(repair):
    with SOURCE.open() as source:
        row = next(r for r in csv.DictReader(source) if r["name"] == "bowtie")
    shape = shapely.from_wkt(row["shape"])
    assert not shape.is_valid
    audit = dict(revision="dimensions-v1", key=row["name"], reason="invalid_geometry", operation="quarantine")
    if repair:
        proposed = shapely.make_valid(shape)
        assert proposed.is_valid and proposed.geom_type == "MultiPolygon"
        audit.update(operation="shapely.make_valid", version=shapely.__version__,
                     result=proposed.geom_type, valid=True, parts=len(proposed.geoms),
                     disposition="pending review")
        with repair.open("x") as stream:
            json.dump({"audit":audit, "candidateWkt":proposed.wkt}, stream, indent=2)
    return audit


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--repair", type=Path, metavar="NEW_CANDIDATE_JSON")
    print(json.dumps(candidate(parser.parse_args().repair)))
