"""Exercise the Pages border join on all 177 committed Natural Earth outlines."""
import csv
import json
import math
from pathlib import Path
import subprocess
import tempfile

PACK = Path("web/public/stores/borders")


def check(store, source):
    with (PACK / "n-Country.jsonl").open() as features, source.open("w", newline="") as file:
        rows = csv.writer(file)
        rows.writerow(["country", "geom"])
        for feature in map(json.loads, features):
            rows.writerow([feature["key"], feature["geom"]])
    subprocess.run(["relate", "run", "geo-import", source, "--label", "Country",
                    "--wkt-column", "geom", "--key", "country", "-d", store], check=True)
    subprocess.run(["sh", "examples/tools/join_borders.sh", store], check=True)

    def query(statement):
        rows = subprocess.check_output(["relate", "query", "-d", store, "--mode", "jsonl",
                                       "--max-rows", "0", statement], text=True)
        return list(map(json.loads, rows.splitlines()))

    assert query("MATCH (n:Country) RETURN count(n) AS n") == [{"n": 177}]
    actual = query("MATCH (a:Country)-[r:TOUCHES]->(b:Country) "
                   "RETURN a.key AS a, b.key AS b, r.sharedBoundaryM AS metres")
    with (PACK / "r-Country-TOUCHES-Country.jsonl").open() as edges:
        expected = {(e["a"], e["b"]): e["p"].get("sharedBoundaryM") for e in map(json.loads, edges)}
    assert len(actual) == len(expected) == 314
    assert {(e["a"], e["b"]) for e in actual} == expected.keys()
    for edge in actual:
        # Dissolving the cut across Russia can shift shared vertices by centimetres.
        length = expected[edge["a"], edge["b"]]
        assert math.isclose(edge.get("metres") or 0, length or 0, abs_tol=0.05), edge


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as tmp:
        check(Path(tmp) / "store", Path(tmp) / "countries.csv")
