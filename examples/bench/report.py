#!/usr/bin/env python3
"""Write the benchmark's results table (`RESULTS.md`) from a run's rows.

    python examples/bench/report.py                      # runs/latest -> RESULTS.md
    python examples/bench/report.py --run DIR --out FILE

Every number is recomputed here from `results.jsonl`; nothing is carried over
from a summary. An arm with no rows is shown as not run, with the command
that runs it.
"""

from __future__ import annotations

import argparse
import datetime
import json
import os
import sys

import evidence
import harness
import questions as qs
import scorer

RESULTS = os.path.join(qs.HERE, "RESULTS.md")


def _cell(rows: list[dict]) -> str:
    if not rows:
        return "–"
    correct = sum(1 for r in rows if r["correct"])
    return f"{correct}/{len(rows)}"


def _percent(rows: list[dict]) -> str:
    if not rows:
        return "–"
    return f"{100 * sum(1 for r in rows if r['correct']) / len(rows):.0f} %"


def summarise(rows: list[dict]) -> dict:
    """Accuracy per arm, recomputed from the rows: overall, on the questions
    whose ground truth needs the enrichment, and on the controls."""
    summary = {}
    for arm in harness.ARMS:
        mine = [r for r in rows if r["arm"] == arm]
        if not mine:
            continue
        needs = [r for r in mine if r["enrichment"]]
        controls = [r for r in mine if not r["enrichment"]]
        summary[arm] = {
            "rows": len(mine),
            "correct": sum(1 for r in mine if r["correct"]),
            "accuracy": sum(1 for r in mine if r["correct"]) / len(mine),
            "enrichment_accuracy": sum(1 for r in needs if r["correct"]) / len(needs) if needs else None,
            "control_accuracy": sum(1 for r in controls if r["correct"]) / len(controls) if controls else None,
        }
    return summary


def render(rows: list[dict], errors: list[dict] | None = None, run: dict | None = None) -> str:
    """The results as Markdown."""
    errors = errors or []
    data = qs.load()
    truth = qs.load_ground_truth()
    questions = data["questions"]
    categories = list(dict.fromkeys(q["category"] for q in questions))
    needs = [q for q in questions if q["enrichment"]]
    controls = [q for q in questions if not q["enrichment"]]
    ran = {arm: [r for r in rows if r["arm"] == arm] for arm in harness.ARMS}
    model_arms_run = [arm for arm in harness.MODEL_ARMS if ran[arm]]

    out = ["# Spatial question benchmark: results", ""]
    out.append(
        f"{len(questions)} questions over the `pdx` store (question set version {data['version']}; ground truth "
        f"computed {truth['computed']} from a store of {truth['store']['node_count']:,} nodes "
        f"and {truth['store']['relationship_count']:,} relationships). "
        f"{len(needs)} questions have a ground truth that reads something `geo-enrich` or `geo-route` wrote; "
        f"the other {len(controls)} are controls whose ground-truth Cypher runs unchanged on the raw view."
    )
    out.append("")
    if errors and not model_arms_run:
        out += ["**No graded model replies.** See the failure counts below.", ""]
    elif not model_arms_run:
        out += [
            "**The model arms have not been run.** There is no model result of any kind in this table: "
            "the rows marked *not run* are empty, not zero. The two rows that are filled in are the "
            "harness checking itself, and need no model.",
            "",
        ]
    elif len(model_arms_run) < len(harness.MODEL_ARMS):
        missing = ", ".join(f"`{a}`" for a in harness.MODEL_ARMS if a not in model_arms_run)
        out += [f"**Not every model arm has been run:** {missing} have no rows.", ""]

    header = ["Arm", "State", "Correct", "Accuracy", *categories, f"Needs enrichment ({len(needs)})", f"Controls ({len(controls)})"]
    out.append("| " + " | ".join(header) + " |")
    out.append("| " + " | ".join(["---"] * len(header)) + " |")
    for arm in harness.ARMS:
        mine = ran[arm]
        state = "run" if mine else "errors only" if any(e["arm"] == arm for e in errors) else "not run"
        cells = [harness.ARM_TITLES[arm], state, _cell(mine), _percent(mine)]
        cells += [_cell([r for r in mine if r["category"] == c]) for c in categories]
        cells += [_cell([r for r in mine if r["enrichment"]]), _cell([r for r in mine if not r["enrichment"]])]
        out.append("| " + " | ".join(cells) + " |")
    out.append("")
    out.append(
        "A cell is correct answers over graded answers. `oracle` replays the ground truth and must be "
        "100 %; `null` answers a constant per answer type and must be 0 %. If either is off, the scorer "
        "or the question file is broken and no other row means anything."
    )
    out.append("")

    out += ["## The number this benchmark is for", ""]
    pair = {v["arm"]: v for v in evidence.paired(rows, errors) if v["group"] == "enrichment"}
    if pair["raw"]["paired"]:
        raw, enriched = pair["raw"], pair["enriched"]
        gap = enriched["accuracy"] - raw["accuracy"]
        out += [
            f'On {raw["paired"]} of {len(needs)} enrichment questions attempted by both arms, '
            f'enriched scored {100*enriched["accuracy"]:.1f}% and raw {100*raw["accuracy"]:.1f}%, '
            f'a gap of {100*gap:+.0f} points.',
            "",
            "One repetition per question enters this comparison. Treat differences as descriptive. "
            "The paired table counts failed requests as unsuccessful. The graded table above omits them.",
        ]
    elif errors or model_arms_run:
        out.append("No common first repetition for the enrichment questions. The gap is unmeasured.")
    else:
        out.append("Raw versus enriched on the enrichment questions. **Not measured: those arms have not been run.**")
    out.append("")

    statuses = scorer.STATUSES + harness.EXTRA_STATUSES
    if any(ran[arm] for arm in harness.MODEL_ARMS) or errors:
        out += ["## What the answers were", ""]
        out.append("| Arm | " + " | ".join(statuses) + " | errors (not graded) |")
        out.append("| " + " | ".join(["---"] * (len(statuses) + 2)) + " |")
        for arm in harness.ARMS:
            if not ran[arm] and not any(e["arm"] == arm for e in errors):
                continue
            counts = [str(sum(1 for r in ran[arm] if r["status"] == s)) for s in statuses]
            out.append(f"| {arm} | " + " | ".join(counts) + f" | {sum(1 for e in errors if e['arm'] == arm)} |")
        out.append("")
        out.append(
            "`no_answer` is the model declining to answer; `truncated`, `refusal` and `step_limit` are replies "
            "that ended without an answer. An error is an attempt that never produced a reply (an API error, a "
            "timeout, a reply from another model): the paired analysis includes it as unsuccessful until a successful retry."
        )
        out.append("")
        used = [r for arm in harness.MODEL_ARMS for r in ran[arm] if "usage" in r]
        if used:
            out += ["## What it cost in tokens", ""]
            out.append("| Arm | questions | input | output | cache read | tool calls | seconds |")
            out.append("| --- | --- | --- | --- | --- | --- | --- |")
            for arm in harness.MODEL_ARMS:
                mine = [r for r in ran[arm] if "usage" in r]
                if not mine:
                    continue
                out.append(
                    f"| {arm} | {len(mine)} | {sum(r['usage']['input_tokens'] for r in mine):,} | "
                    f"{sum(r['usage']['output_tokens'] for r in mine):,} | "
                    f"{sum(r['usage']['cache_read_input_tokens'] for r in mine):,} | "
                    f"{sum(r.get('tool_calls', 0) for r in mine):,} | {sum(r.get('seconds', 0) for r in mine):,.0f} |"
                )
            out.append("")
            out.append("Token counts are the API's own (`usage` on every reply), summed over a question's turns.")
            out.append("")
    if run and model_arms_run:
        out += [f"Model `{run.get('model')}`, effort `{run.get('effort')}`; run updated {run.get('updated')}.", ""]

    out += [
        "## Running the model arms",
        "",
        "Read the [paired trial protocol](protocol.md) for the full-store, opt-in and budget checks. "
        "A key alone (`ANTHROPIC_API_KEY=...`) does not authorize spending. Keep credentials private.",
        "",
        f"The default model is `{harness.MODEL}` with adaptive thinking at effort `{harness.EFFORT}` (`--model`, "
        "`--effort`). `raw` and `enriched` get the same system prompt and the same two tools (`get_schema`, "
        "`read_cypher`, served by `relate serve --mcp stdio --read-only`); only the store differs. A run "
        "resumes where it stopped, and `runs/latest/transcripts/` holds every message and tool call.",
        "",
        "## What a result here would and would not show",
        "",
        "- One store, one city, one walk-shed origin. The enrichment in `pdx` is two walk-shed bands from one "
        "point, the joins of places, buildings and tax lots to them, and tax lots within their county. A store "
        "with more enrichment would support more kinds of question.",
        f"- {len(controls)} of the {len(questions)} questions are controls: division `PART_OF` chains and the "
        "timetable are written by the importers, so both stores hold them and the two tool arms should agree "
        "there. A gap on the controls would point at noise or at the harness.",
        "- The raw view keeps what importers derive (street arcs, `PART_OF`, the timetable, the stop-to-junction "
        "`WALK`). It is the store before `geo-enrich` and `geo-route`, not geometry alone "
        "(`raw_store.py` lists what it removes).",
        "- A count is graded within 5 % because the walk-shed polygon is itself a hull approximation; names, "
        "lists and timetable times are graded exactly (times within a minute). `scorer.py` has the rules.",
        "- The ground truth is what this store says. A model that knows Portland better than Overture does is "
        "marked wrong where they differ.",
        "",
    ]
    return "\n".join(out)


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    parser.add_argument("--run", default=os.path.join(qs.HERE, "runs", "latest"), help="the run directory")
    parser.add_argument("--out", default=RESULTS, help="the Markdown file to write")
    args = parser.parse_args(argv)
    rows = harness.read_rows(os.path.join(args.run, "results.jsonl"))
    errors = harness.read_rows(os.path.join(args.run, "errors.jsonl"))
    if not rows and not errors:
        print(f"no rows in {args.run}; run harness.py first", file=sys.stderr)
        return 1
    run = None
    if os.path.exists(os.path.join(args.run, "run.json")):
        with open(os.path.join(args.run, "run.json"), encoding="utf-8") as f:
            run = json.load(f)
    if not run or run.get("snapshot") != evidence.verify():
        raise ValueError("Refusing to combine an unknown or mismatched trial snapshot")
    text = render(rows, errors, run)
    text += "\n## Paired first repetitions\n\nOnly question IDs attempted by both arms enter these denominators. "
    text += "Failures count as unsuccessful. Totals omit unavailable timings or charges. "
    text += "Costs use the supplied upper rates, including cache usage. Wilson intervals use one result per ID.\n\n"
    text += "| Group | Arm | Paired / eligible | Accuracy (95% interval) | Abstentions | Failures | Seconds (known) | USD upper (known) |\n"
    text += "|---|---|---|---|---|---|---|---|\n"
    for item in evidence.paired(rows, errors):
        score = f"{item['accuracy']} {item['ci95']}" if item["paired"] else "unrun"
        def total(name):
            return f"{item[name]} ({item[name+'_known']})" if item[name] is not None else "—"
        text += (f"| {item['group']} | {item['arm']} | {item['paired']} / {item['eligible']} | {score} "
                 f"| {item['abstentions']} | {item['failures']} | {total('seconds')} | {total('usd_upper')} |\n")
    with open(args.out, "w", encoding="utf-8") as f:
        f.write(text)
    print(f"wrote {args.out} ({datetime.date.today().isoformat()})")
    return 0


if __name__ == "__main__":
    sys.exit(main())
