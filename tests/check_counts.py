"""Check the same teaching queries as the browser using installed packages."""
import json
import re
from pathlib import Path
from subprocess import check_output
from tempfile import TemporaryDirectory

import spatially_relate as sr

inputs = Path(__file__).resolve().parents[1] / "fixtures"
cases = json.loads((inputs / "counts.json").read_text())
page = (inputs.parent / "examples/site/counting.qmd").read_text()
snippets = re.findall(r"```cypher\n(.*?)\n```", page, flags=re.S)
assert sorted(" ".join(text.split()) for text in snippets) == sorted(t["query"] for t in cases["tests"])
with TemporaryDirectory() as folder:
    db = str(Path(folder) / "counts")
    sr.run("geo-import", db, str(inputs / "downtown-pois.csv"), label="Poi", key="name", h3=[8, 10])
    sr.run("geo-enrich", db, predicate="dwithin", distance_m=400, **{"from": "Poi"})
    sr.run("geo-enrich", db, predicate="knn", type="RANKED", k=2, **{"from": "Poi"})
    sr.run("overture-to-graph", db, str(inputs / "overture/transportation"), theme="transportation")
    for test in cases["tests"]:
        data = check_output(["relate", "query", "--read-only", "--mode", "jsonl", "-d", db,
                             "--param", "poi=" + json.dumps(cases["params"]["poi"]), test["query"]], text=True)
        rows = list(map(json.loads, data.splitlines()))
        assert rows == test["rows"], (test, rows)
    print(len(cases["tests"]), "Cypher examples verified natively")
