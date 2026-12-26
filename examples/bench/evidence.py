"""Provenance, independent fixture checks and first-repetition paired statistics."""
from collections import Counter, defaultdict
from hashlib import sha256
import json
import lzma
import math
from pathlib import Path

import questions as qs

ROOT = Path(__file__).parent
FILES = ("fixtures/pdx.json.xz", "questions.json", "ground_truth.json", "harness.py",
         "tools.py", "mcp_client.py", "scorer.py", "questions.py", "raw_store.py",
         "pdx_fixture.py", "ground_truth.py", "evidence.py", "report.py")


def hashes():
    return {name: sha256((ROOT / name).read_bytes()).hexdigest() for name in FILES}


def verify(path=ROOT / "snapshot.json"):
    pinned = json.loads(path.read_text())
    if pinned["sha256"] != hashes():
        raise ValueError("Benchmark input mismatch. Review and pin a separate edition before grading.")
    if qs.load()["version"] != qs.load_ground_truth()["questions_version"]:
        raise ValueError("Question version differs from the answer key")
    return sha256(path.read_bytes()).hexdigest()


def audit():
    """Independent Python reductions over projected rows, no Cypher or scorer."""
    verify()
    rows = json.loads(lzma.decompress((ROOT / "fixtures/pdx.json.xz").read_bytes()))
    bands = {i: seconds for i, (_, seconds) in enumerate(rows["Isochrone"])}
    members = {i for i, band in rows["Place-IN_WALKSHED-Isochrone"] if bands[band] == 900}
    types = Counter(rows["Place"][i][0] for i in members if rows["Place"][i][0])
    costs = {i: seconds for i, _, seconds in rows["Connector-REACHABLE-Isochrone"]}
    stops = {i: key for i, (key, _) in enumerate(rows["Stop"])}
    at = {call: stops[stop] for call, stop in rows["StopTime-AT-Stop"]}
    calls = rows["StopTime"]
    onward = dict(rows["StopTime-RIDE-StopTime"])
    if len(onward) != len(rows["StopTime-RIDE-StopTime"]):
        raise ValueError("A call has multiple successors")
    arrivals = []
    for start, key in at.items():
        if key != "7640" or calls[start][0] < 8 * 3600:
            continue
        cursor, seen = start, set()
        while cursor in onward:
            if cursor in seen:
                raise ValueError("Cycle in trip")
            seen.add(cursor)
            cursor = onward[cursor]
            if at[cursor] == "13792":
                arrivals.append(calls[cursor][1])
    access = {stops[s]: costs[j] for s, j in rows["Stop-WALK-Connector"] if j in costs}
    board = [depart for i, (depart, _, route) in enumerate(calls)
             if route == "9" and at[i] in access and access[at[i]] <= 900 and depart >= 28800 + access[at[i]]]
    parents = [rows["Division"][b][0] for a, b in rows["Division-PART_OF-Division"]
               if rows["Division"][a][0] == "Pioneer Courthouse Square"]
    checked = dict(wc01=len(members), wc02=types["coffee_shop"],
                   wa01=min(types, key=lambda name: (-types[name], name)),
                   nd01=sum(t <= 600 for t in costs.values()), nd02=sum(t <= 900 for t in costs.values()),
                   ct01=parents[0], ea01=min(arrivals), wr01=min(board))
    expected = qs.load_ground_truth()["answers"]
    for key, value in checked.items():
        if expected[key] != value:
            raise ValueError("Independent check disagrees for " + key)
    return checked


def reserve(arms, count, repetitions, rates):
    """Bound requested work using user-supplied upper bounds, including cache fees."""
    if not rates or any(not math.isfinite(v) or v <= 0 for v in rates.values()):
        raise ValueError("Supply positive finite upper rates, context tokens and trial budget")
    if count < 1 or repetitions < 1 or len(arms) != len(set(arms)):
        raise ValueError("Choose unique arms and a positive number of cases")
    if ("raw" in arms) != ("enriched" in arms):
        raise ValueError("Run raw and enriched as a pair")
    calls = sum(1 if a == "alone" else rates["turns"] for a in arms) * count * repetitions
    ceiling = calls * (rates["context"] * rates["input"] + rates["tokens"] * rates["output"]) / 1e6
    if ceiling > rates["budget"]:
        raise ValueError(f"Refusing up to {calls} requests, estimated ceiling USD {ceiling:.4f}")
    return ceiling


def interval(good, total):
    """Wilson interval with one observation per question."""
    if not total:
        return None
    z = 1.959964
    p = good / total
    den = 1 + z*z/total
    centre = (p + z*z/(2*total)) / den
    half = z * math.sqrt(p*(1-p)/total + z*z/(4*total**2)) / den
    return [round(max(0, centre-half), 4), round(min(1, centre+half), 4)]


def paired(rows, errors=()):
    """First repetition only. Failures count as attempted and unsuccessful."""
    questions = {q["id"]: q for q in qs.load()["questions"]}
    answers = {"raw": {}, "enriched": {}}
    for row in [*errors, *rows]:
        if row["arm"] in answers and row["rep"] == 0:
            answers[row["arm"]][row["id"]] = row
    common = answers["raw"].keys() & answers["enriched"].keys()
    groups = defaultdict(list)
    for key, question in questions.items():
        group = "enrichment" if question["enrichment"] else "controls"
        groups[group].append(key)
        groups[question["category"]].append(key)
    out = []
    for group, keys in groups.items():
        ids = sorted(set(keys) & common)
        for arm in answers:
            sample = [answers[arm][key] for key in ids]
            n = len(sample)
            correct = sum(bool(row.get("correct")) for row in sample)
            measures = {}
            for field in ["seconds", "usd_upper"]:
                values = [r[field] for r in sample if r.get(field) is not None]
                measures[field] = round(sum(values), 6) if values else None
                measures[field + "_known"] = len(values)
            out.append(dict(group=group, arm=arm, eligible=len(keys), paired=n,
                            state="unrun" if not n else "partial" if n < len(keys) else "measured",
                            accuracy=round(correct/n, 4) if n else None, ci95=interval(correct, n),
                            abstentions=sum(r.get("status") in ("no_answer", "refusal") for r in sample),
                            failures=sum("failure" in r for r in sample), **measures))
    return out


def simulated():
    """Fixed fictional responses for testing only. No external calls."""
    import scorer

    rows, errors = [], []
    cases = {q["id"]: q for q in qs.load()["questions"]}
    truth = qs.load_ground_truth()["answers"]
    for key, raw, enriched in [("wc02", None, 104), ("nd01", 0, 3064),
                                ("ct01", "Downtown", "Downtown"), ("ea01", "error", "08:27")]:
        for arm, answer in [("raw", raw), ("enriched", enriched)]:
            row = dict(id=key, rep=0, arm=arm, seconds=0.1)
            if answer == "error":
                errors.append(dict(row, failure="simulated_timeout"))
            else:
                grade = scorer.grade(cases[key], truth[key], answer)
                rows.append(dict(row, status=grade.status, correct=grade.status == "correct", usd_upper=0.01))
    return paired(rows, errors)
