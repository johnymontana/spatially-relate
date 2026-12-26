"""Independent line-graph control for the six route checks in turns.cypher.

Run with the checkout's geo-route installed in Relate 1.7.0. The reference
uses exhaustive simple paths in a tiny line graph. Costs are declared
metres per arc, including a separately charged metre-equivalent penalty.
"""
from pathlib import Path
from tempfile import TemporaryDirectory
import json
import subprocess


EDGES = {"ab": 10, "bc": 10, "bd": 15, "dc": 15, "ae": 9, "eb": 8, "cb": 10, "ub": 10}


def reference(start, end, profile, penalty):
    def enumerate_paths(node, path, cost):
        if node == end:
            yield cost, path
            return
        for edge, metres in EDGES.items():
            if node != edge[0] or edge in path:
                continue
            prev = path[-1] if path else None
            if profile == "drive" and (prev, edge) == ("ab", "bc"):
                continue
            if profile != "walk" and prev == "ub" and edge != "bd":
                continue
            extra = penalty if (prev, edge) == ("eb", "bc") else 0
            yield from enumerate_paths(edge[1], path + [edge], cost + metres + extra)

    return min(enumerate_paths(start, [], 0))


def main():
    with TemporaryDirectory() as folder:
        def cli(*args):
            return subprocess.check_output(["relate", *args, "-d", folder + "/db"], text=True)

        cli("query", Path(__file__).with_name("turns.cypher").read_text())
        for start, profile, penalty in [("a","drive",0), ("a","drive",3), ("a","drive",20),
                                        ("a","bike",0), ("a","walk",0), ("u","drive",0)]:
            expected = reference(start, "c", profile, penalty)
            charge = {"from":"eb", "via":"b", "to":"bc", "unit":"m", "profile":profile, "cost":penalty}
            run = json.loads(cli("run", "geo-route", "--json", "--mode", "waypoints", "--profile", profile,
                                 "--turns", "--turn-penalties", json.dumps([charge]),
                                 "--request", json.dumps({"stops":[start,"c"]})))
            assert not run["recorded"]
            result = run["details"]["result"]
            steps = result["legs"][0]["maneuvers"]
            assert (result["cost"], [s["outgoing"] for s in steps]) == expected
            assert sum(s["turnCost"] + s["travelCost"] for s in steps) == expected[0]
            print(start, "→ c", profile, penalty, expected)


if __name__ == "__main__":
    main()
