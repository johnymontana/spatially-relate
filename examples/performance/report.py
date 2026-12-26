"""Deterministic Markdown dashboard and cost curves for one or more versioned observations."""
from collections import defaultdict
import json
import math
from pathlib import Path
from statistics import median
import sys


from summaries import lower_saving, percentile, render_host


def methods(task):
    if task == "radius":
        return [("graph", "point"), ("graph", "linked"), ("sql", "point"), ("sql", "linked")]
    return [("graph", "inspection"), ("sql", "directInspection"), ("sql", "inspection")]


def cost(row, method, scenario):
    # Report successful query latencies separately from preparation,
    # refresh and replacement. No time for untimed work is imputed.
    times = row["ms"]
    stored = method in ("linked", "inspection")
    yards = method in ("inspection", "directInspection")
    phases = ["sites"]
    if stored:
        phases.append("near")
    if yards:
        phases.append("yards")
        if stored:
            phases.append("within")
    base = times["open"] + times.get("readModules", 0) + sum(times[k] for k in phases)
    if scenario == "refresh":
        base += times["editSites"]
        if stored:
            base += times["refresh"]
    elif scenario == "replacement":
        base += times.get("replace_open", times.get("reopenEmpty", 0))
        base += sum(times["replace_"+k] for k in phases)
    return base, median(row["samples"][method])


def crossover(runs, direct, linked, scenario):
    """Conservative descriptive bound. Require three positive paired trials."""
    if len(runs) < 3:
        return "insufficient trials"
    gains, overhead = [], []
    for run in runs:
        prep, latency = cost(run, direct, scenario)
        built, stored = cost(run, linked, scenario)
        paired = tuple(a-b for a,b in zip(run["samples"][direct], run["samples"][linked], strict=True))
        gains.append(min(latency - stored, lower_saving(paired)))
        overhead.append(built - prep)
    if min(gains) <= 0:
        return "no stable saving"
    return f"≥ {math.ceil(max(0, max(overhead)) / min(gains)):,} queries"


def draw(runs, task, scenario):
    budgets = [1, 100, 1000, 10000, 100000]
    series = []
    for engine, method in methods(task):
        if not runs[engine]:
            continue
        vals = [cost(row, method, scenario) for row in runs[engine]]
        series.append((engine+" "+method, [median(a + q*b for a,b in vals) for q in budgets]))
    if not series:
        return
    print(f"\nMedian estimated {scenario} cost in ms. Each block is 0.25 log₁₀(ms).\n\n```text")
    for n, q in enumerate(budgets):
        print(f"{q:,} queries")
        for name, points in series:
            print(f"{name:<22} {points[n]:>10,.1f} " + "█" * max(1,round(4*math.log10(max(points[n],1)))))
    print("```")


def render(path):
    header, *rows = [json.loads(line) for line in Path(path).read_text().splitlines()]
    meta = header["metadata"]
    print(f"\n## {meta['revision']} · {meta['release']} · {meta['cpu']}\n")
    print(f"[Raw trials]({Path(path).as_posix()}) · {meta['os']} {meta['arch']} · "
          f"{meta['pythonPackages']} · {meta['disk']} · {meta['power']} power mode\n")
    if meta["revision"].startswith("host-"):
        return render_host(header,rows)
    print(f"Limits · {header['limits']}\n")
    groups = defaultdict(lambda: defaultdict(list))
    skipped = set()
    for row in rows:
        if row["state"] == "verified":
            groups[row["size"]][row["engine"]].append(row)
        else:
            skipped.add((row["size"],row["density"],row.get("engine",""),row["state"],row["reason"]))
    print("### Skips and stops\n")
    for n, load, engine, state, why in sorted(skipped):
        print(f"- {n:,} {load} {engine} {state} · {why}")
    for size, data in sorted(groups.items()):
        print(f"\n### {size:,} sites · {next(iter(data.values()))[0]['pairs']:,} unordered pairs\n")
        print("Engine | trials | median process peak MiB | load sites ms | build near ms | edit + refresh ms | export bytes")
        print("---|---:|---:|---:|---:|---:|---:")
        for engine, runs in sorted(data.items()):
            values = [[r["peakBytes"]["combined"]/1024**2, r["ms"]["sites"], r["ms"]["near"],
                       r["ms"]["editSites"]+r["ms"]["refresh"], r["bytes"]["export"]] for r in runs]
            print(f"{engine} | {len(runs)} | " + " | ".join(f"{median(x):,.2f}" for x in zip(*values)))
        for task in ["radius","inspection"]:
            print(f"\n#### {task.title()}\n")
            print("Method | p50 / p95 ms | trial p50 range | initial ms | +1% edit ms | +replacement ms")
            print("---|---:|---:|---:|---:|---:")
            scenarios = ["initial", "refresh", "replacement"]
            for engine, method in methods(task):
                if not data[engine]:
                    continue
                times = [r["samples"][method] for r in data[engine]]
                values = [t for v in times for t in v]
                medians = [median(t) for t in times]
                cols = [median(cost(r, method, s)[0] for r in data[engine]) for s in scenarios]
                print(f"{engine} {method} | {median(values):.3f} / {percentile(values,95):.3f} | "
                      f"{min(medians):.3f}–{max(medians):.3f} | " + " | ".join(f"{c:,.1f}" for c in cols))
            for scenario in scenarios:
                draw(data, task, scenario)
            print("\nPreparation recovery bounds, in order of initial, edited and replaced sources.\n")
            for engine in ["graph","sql"]:
                if task == "inspection" and engine == "graph":
                    continue
                names = ("point","linked") if task == "radius" else ("directInspection","inspection")
                print(f"- {engine} · " + " / ".join(crossover(data[engine],*names,s) for s in scenarios))


if __name__ == "__main__":
    print("# Workload observations\n\nRead the [protocol](README.md) before comparing engines. "
          "Curves model repeated median latencies. Throughput beyond the measured probes is extrapolated. "
          "Bounds require positive paired savings in every trial including a bootstrap sensitivity check. See the protocol for limitations.")
    for filename in sys.argv[1:]:
        render(filename)
