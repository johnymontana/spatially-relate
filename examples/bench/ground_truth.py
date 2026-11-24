#!/usr/bin/env python3
"""Compute the benchmark's ground truth from the store, and keep it on file.

Every question's `cypher` is run on the built `pdx` store (read-only) and its
single `answer` value is written to `ground_truth.json`, beside a fingerprint
of the store it came from (node and relationship counts by kind, and which
packages' runs built it).

    python examples/bench/ground_truth.py            # compute and write
    python examples/bench/ground_truth.py --check    # compare the file with the store
    python examples/bench/ground_truth.py --raw PATH # run the same Cypher on the raw view

`--raw` is the check that the raw view is what it claims: a question whose
Cypher uses nothing geo-enrich or geo-route wrote must give the same answer
there, and every other question must not.
"""

from __future__ import annotations

import argparse
import datetime
import json
import sys

import questions as qs


def _plain(value):
    """An answer as JSON: a list stays a list, a number a number."""
    if isinstance(value, (list, tuple)):
        return [_plain(v) for v in value]
    if isinstance(value, (str, int, float, bool)) or value is None:
        return value
    raise TypeError(f"an answer of type {type(value).__name__} is not a benchmark answer")


def answer(conn, question: dict):
    """Run one question's Cypher. It must return exactly one row with one
    column, `answer`."""
    rows = conn.execute(question["cypher"]).fetchall()
    if len(rows) != 1:
        raise ValueError(f"{question['id']}: expected one row, got {len(rows)}")
    row = dict(rows[0])
    if list(row) != ["answer"]:
        raise ValueError(f"{question['id']}: expected one column `answer`, got {list(row)}")
    value = _plain(row["answer"])
    if question["answer_type"] == "set":
        value = sorted(value)
    return value


def fingerprint(conn) -> dict:
    """What the store holds, enough to tell one build from another."""
    labels = {
        r["label"]: r["n"]
        for r in conn.execute("MATCH (n) UNWIND labels(n) AS label RETURN label, count(*) AS n").fetchall()
    }
    rels = {r["t"]: r["n"] for r in conn.execute("MATCH ()-[r]->() RETURN type(r) AS t, count(*) AS n").fetchall()}
    # Which packages built it, in order. Not their messages: those hold local file paths.
    runs = [
        {"tool": r["tool"], "toolVersion": r["v"], "status": r["status"]}
        for r in conn.execute(
            "MATCH (r:GeoImportRun) RETURN r.tool AS tool, r.toolVersion AS v, r.status AS status, "
            "r.startedAtMs AS at ORDER BY at"
        ).fetchall()
    ]
    return {
        # A junction carries two labels (Junction, Connector), so the labels sum to more than this.
        "node_count": conn.execute("MATCH (n) RETURN count(n) AS n").fetchall()[0]["n"],
        "relationship_count": sum(rels.values()),
        "nodes": dict(sorted(labels.items())),
        "relationships": dict(sorted(rels.items())),
        "runs": runs,
    }


def compute(store: str) -> dict:
    import relate

    data = qs.load()
    conn = relate.connect(store, read_only=True)
    try:
        answers = {}
        for q in data["questions"]:
            value = answer(conn, q)
            if value is None or value == []:
                raise ValueError(f"{q['id']}: the store has no answer (got {value!r})")
            answers[q["id"]] = value
        return {
            "computed": datetime.date.today().isoformat(),
            "questions_version": data["version"],
            "store": fingerprint(conn),
            "answers": answers,
        }
    finally:
        conn.close()


def _same(a, b) -> bool:
    if isinstance(a, float) or isinstance(b, float):
        try:
            return abs(a - b) <= 1e-9 * max(1.0, abs(a), abs(b))
        except TypeError:
            return False
    return a == b


def check(store: str) -> list[str]:
    """Differences between `ground_truth.json` and the store, as messages."""
    stored = qs.load_ground_truth()
    fresh = compute(store)
    problems = []
    for qid, value in fresh["answers"].items():
        if qid not in stored["answers"]:
            problems.append(f"{qid}: not in ground_truth.json")
        elif not _same(stored["answers"][qid], value):
            problems.append(f"{qid}: file has {stored['answers'][qid]!r}, the store gives {value!r}")
    for qid in stored["answers"]:
        if qid not in fresh["answers"]:
            problems.append(f"{qid}: in ground_truth.json but not in questions.json")
    return problems


def compare_raw(raw_store: str) -> dict:
    """Run every question's Cypher on the raw view. Returns, per question,
    whether the answer there equals the ground truth, and the problems: a
    control that differs, or an enrichment question that does not."""
    import relate

    data = qs.load()
    truth = qs.load_ground_truth()["answers"]
    conn = relate.connect(raw_store, read_only=True)
    same, problems = {}, []
    try:
        for q in data["questions"]:
            try:
                value = answer(conn, q)
            except Exception as error:  # an engine error is also "no answer here"
                value = f"error: {error}"
            same[q["id"]] = _same(truth[q["id"]], value)
            if q["enrichment"] and same[q["id"]]:
                problems.append(f"{q['id']}: uses {q['enrichment']} yet the raw view gives the same answer")
            if not q["enrichment"] and not same[q["id"]]:
                problems.append(f"{q['id']}: a control, yet the raw view gives {value!r}")
    finally:
        conn.close()
    return {"same": same, "problems": problems}


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    parser.add_argument("--store", default=qs.STORE, help="the built pdx store (default: examples/data/pdx)")
    parser.add_argument("--check", action="store_true", help="compare ground_truth.json with the store; write nothing")
    parser.add_argument("--raw", metavar="PATH", help="run the ground-truth Cypher on a raw view and report")
    args = parser.parse_args(argv)

    if args.raw:
        result = compare_raw(args.raw)
        same = sum(result["same"].values())
        print(f"{same} of {len(result['same'])} questions give the ground truth on the raw view by the same Cypher")
        for problem in result["problems"]:
            print("PROBLEM " + problem)
        return 1 if result["problems"] else 0
    if args.check:
        problems = check(args.store)
        for problem in problems:
            print("DIFFERS " + problem)
        print("ground_truth.json matches the store" if not problems else f"{len(problems)} differences")
        return 1 if problems else 0
    truth = compute(args.store)
    with open(qs.GROUND_TRUTH, "w", encoding="utf-8") as f:
        json.dump(truth, f, indent=2, ensure_ascii=False)
        f.write("\n")
    print(f"wrote {len(truth['answers'])} answers to {qs.GROUND_TRUTH}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
