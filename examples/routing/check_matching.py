"""Fixed, fictional evaluation in Lab metres. No raw field observations."""
from collections import defaultdict
import json
from pathlib import Path
from statistics import mean
import subprocess
from tempfile import TemporaryDirectory

HERE = Path(__file__).parent
# Independent analytic reference for the three straight, disjoint eastbound arcs.
Y = {"ground": 0, "upper": 0, "parallel": 6}
LEVEL = {"ground": 0, "upper": 1, "parallel": 0}


def evaluate(db):
    def call(*args):
        return subprocess.check_output(["relate", *args, "-d", db], text=True)

    call("query", (HERE / "parallel.cypher").read_text())
    rows = json.loads((HERE / "matching_holdout.json").read_text())
    counts = defaultdict(list)
    # Truth comes from which centreline the simulated rider used before perturbation.
    lines = [[[10 + i*20, Y[row["road"]] + dy] for i, dy in enumerate(row["offset"])] for row in rows]
    n = sum(map(len, lines))

    def record(method, part, index, key, residual, ambiguous):
        assert abs(abs(lines[part][index][1] - Y[key]) - residual) < 1e-6
        fact = (key != rows[part]["road"], residual, ambiguous)
        for group in ("all", "review" if ambiguous else "clear"):
            counts[method, group].append(fact)

    for p, line in enumerate(lines):
        for i, (_, y) in enumerate(line):
            distances = sorted((abs(y-height), key) for key, height in Y.items())
            m, key = distances[0]
            if m <= 12:
                record("nearest", p, i, key, m, distances[1][0] - m <= 3)

    request = {"track": {"frame":"Lab", "geometry":{"type":"MultiLineString", "coordinates":lines}},
               "radiusM":12}
    for method in ("geometry", "signals"):
        if method == "signals":
            request.update(timesS=[list(range(0, 2*len(line), 2)) for line in lines],
                           maxSpeedMps=15, maxGapS=30, segmentLevels=LEVEL,
                           levels=[[row["level"]]*len(row["offset"]) for row in rows],
                           accuracyM=[r["accuracy"] for r in rows])
        out = json.loads(call("run", "geo-route", "--mode", "match-track", "--profile", "drive",
                              "--json", "--any-component", "--request", json.dumps(request)))
        assert not out["recorded"]
        parts = out["details"]["result"]["parts"]
        for part in parts:
            for fix in part["samples"]:
                record(method, part["component"], fix["index"], fix["segmentKey"],
                       fix["residualM"], fix["ambiguous"])
        if method == "signals":
            assert parts[3]["gaps"] == [{"index":2,"reason":"low-accuracy"}]
            assert all(span["end"] == span["start"] + 1 for part in parts for span in part["intervals"])
    print("Method, band, observations, share of truth, wrong/assigned, mean absolute residual (m), ambiguous")
    for (method, band), facts in sorted(counts.items()):
        wrong, residuals, flags = zip(*facts)
        print(method, band, len(facts), f"{len(facts)/n:.1%}", f"{mean(wrong):.1%}",
              f"{mean(residuals):.2f}", f"{mean(flags):.1%}")
    assert len(counts["signals","all"]) == n-1
    assert sum(x[0] for x in counts["signals","all"]) < sum(x[0] for x in counts["geometry","all"])


if __name__ == "__main__":
    with TemporaryDirectory() as tmp:
        evaluate(str(Path(tmp)/"db"))
