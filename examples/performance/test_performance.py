import json
from pathlib import Path
from tempfile import TemporaryDirectory
import unittest

from grid import plan
from report import cost, crossover
from summaries import lower_saving, percentile


class Controls(unittest.TestCase):
    def test_edits_and_checksums(self):
        with TemporaryDirectory() as tmp:
            for n,pairs in [(1000,1890),(10000,19800),(25000,49650)]:
                data = plan(Path(tmp), n)
                self.assertEqual(data["inputs"], plan(Path(tmp), n)["inputs"])
                base, new = [data["checks"][k] for k in ("base","edited")]
                self.assertEqual(base["pairs"],pairs)
                self.assertEqual(new["pairs"],pairs+n//100-2)
                self.assertIn({"k":"9","d":10,"z":"Y0"},base["answers"]["8"])
                self.assertNotIn("9",[v["k"] for v in new["answers"]["8"]])
                self.assertIn({"k":"9","d":4,"z":"Y1"},new["answers"]["10"])

    def test_paired_saving(self):
        row = dict(ms=dict(open=1,sites=2,near=20,editSites=3,refresh=12),
                   samples=dict(point=[5]*50,linked=[3]*50))
        self.assertEqual(crossover([row]*3,"point","linked","initial"),"≥ 10 queries")
        self.assertEqual(cost(row,"linked","refresh"),(38,3))
        self.assertEqual(cost(row,"point","refresh"),(6,5))
        self.assertEqual(crossover([row]*3,"point","linked","refresh"),"≥ 16 queries")
        self.assertEqual(crossover([row]*2,"point","linked","initial"),"insufficient trials")
        row["samples"]["point"] = [5]*26 + [1]*24
        self.assertEqual(crossover([row]*3,"point","linked","initial"),"no stable saving")
        self.assertLess(lower_saving(tuple([2]*26+[-2]*24)),0)
        self.assertEqual(percentile([5,2,1],95),5)

    def test_observation_coverage(self):
        for path in Path("observations").glob("*.jsonl"):
            head,*rows = map(json.loads,path.read_text().splitlines())
            self.assertEqual(head["metadata"]["schema"],1)
            self.assertTrue(any(r["size"] == 1000000 and r["state"] == "skipped" for r in rows))
            if head["metadata"]["revision"].startswith("cartesian"):
                for size in [1000,10000,25000]:
                    measured = [r for r in rows if r["size"] == size and r["state"] == "verified"]
                    self.assertEqual(len({(r["engine"],r["trial"]) for r in measured}),6)
                    self.assertEqual(len({r["checksums"]["sites"] for r in measured}),1)
                    for r in measured:
                        self.assertEqual({len(samples) for samples in r["samples"].values()},{50})

    def test_host_smoke(self):
        import os
        if path := os.getenv("HOST_SAMPLE"):
            head,*rows = map(json.loads,Path(path).read_text().splitlines())
            self.assertTrue(head["metadata"]["host"])
            self.assertEqual({r["workload"] for r in rows if r["state"]=="verified"},
                             {"dense","timetable","network","polygon"})
            self.assertTrue(all(r["state"] in {"verified","skipped"} for r in rows))
