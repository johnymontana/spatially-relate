"""Summarize a completed profile-pages.mjs sweep, retaining byte/time separation."""
import json
import sys
from pathlib import Path
from statistics import median
from summaries import percentile


def stats(values, unit=1):
    vals = [v / unit for v in values if v is not None]
    if not vals:
        return "unavailable"
    return f"{median(vals):,.1f} / {percentile(vals,95):,.1f}"


def fetch_bytes(row, kind):
    resources = row["startup" if kind == "core" else "raster"]["resources"]
    return sum(item["transferSize"] for item in resources if item["file"].endswith(".wasm")
               and (("raster" in item["file"]) == (kind=="raster")))


def report(path):
    head, *rows = map(json.loads,Path(path).read_text().splitlines())
    assert head["schema"] == 1 and head["mode"] == "full"
    print("# Browser worker results\n")
    print(f"Chromium {head['browser']} · {head['os']} · {head['cpu']} · npm {head['package']}. "
          f"[Raw trials]({path}) · [Protocol](pages/README.md). Time in ms. Pairs show p50 / p95.\n")
    print("## Production assets\n")
    print("File | bytes | gzip bytes\n---|---:|---:")
    for asset in head["files"]:
        print(f"{asset['file']} | {asset['bytes']:,} | {asset['gzip']:,}")
    print("\n## Startup and release\n")
    print("Cache | runs | first paint | core open | first map pick | raster open | core / raster median WASM transfer bytes")
    print("---|---:|---:|---:|---:|---:|---:")
    for state in ["new","reopened","storage"]:
        group = [r for r in rows if r["cache"]==state]
        assert len(group)==9
        metrics = [[dict(r["paint"]).get("first-paint") for r in group],
                   [r["startup"]["openMs"] for r in group],
                   [r["startup"]["firstPickMs"] for r in group],
                   [r["raster"]["rasterMs"] for r in group]]
        transfer = [median(fetch_bytes(r,k) for r in group) for k in ("core","raster")]
        print(f"{state} | {len(group)} | " + " | ".join(stats(v) for v in metrics)
              + f" | {transfer[0]:,} / {transfer[1]:,}")
    print("\nMemory in MiB. GPU allocations and isolated worker heap unavailable.\n")
    print("Cache | page heap before | largest page heap | after GC | linear after load | after sends | after close with raster | RSS before | sampled RSS peak | RSS after")
    print("---|---:|---:|---:|---:|---:|---:|---:|---:|---:")
    for state in ["new","reopened","storage"]:
        group = [r for r in rows if r["cache"]==state]
        measures = [[r["beforeHeap"],max((s["heapBytes"] for s in r["sends"] if s["heapBytes"] is not None),default=None),
                     r["released"],sum(r["startup"]["loaded"]) or None,
                     sum(r["sends"][-1]["linear"]) or None,sum(r["close"]["closed"]) or None,
                     r["before"],r["peak"],r["after"]] for r in group]
        print(f"{state} | " + " | ".join(stats(vals,2**20) for vals in zip(*measures)))
    for subdivisions,nullable in [(1,True),(4,True),(1,False)]:
        group = [r for r in rows if (r["options"]["subdivisions"],r["options"]["nullable"]) == (subdivisions,nullable)]
        assert len(group)==9
        print(f"\n## {4*subdivisions+1} positions per ring · {'nullable' if nullable else 'complete'} heights\n")
        print(f"Join query {stats([r['query']['queryMs'] for r in group])} ms. "
              f"Import and enrich {stats([r['startup']['importJoinMs'] for r in group])} ms.\n")
        print("Format or limit | sends | payload bytes | buffer bytes | export | transfer | decode | render and pick | usable | timer delay")
        print("---|---:|---:|---:|---:|---:|---:|---:|---:|---:")
        for limit in ["text",64,256,1024]:
            sends = [s for r in group for s in r["sends"] if s["limit"]==limit]
            assert len(sends)==27
            if limit != "text":
                assert all(s["pages"]==1024//limit and s["bufferCount"]>0 for s in sends)
            assert len({s["bytes"] for s in sends})==1
            print(f"{limit} | {len(sends)} | {sends[0]['bytes']:,} | {sends[0]['buffersBytes']:,} | "
                  + " | ".join(stats([s[k] for s in sends]) for k in
                               ("encodeMs","transferMs","decodeMs","renderMs","usableMs","stallMs")))


if __name__=="__main__":
    report(sys.argv[1])
