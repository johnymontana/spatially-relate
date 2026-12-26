"""Descriptive summaries for the timing dashboard. No third-party dependencies."""
from functools import lru_cache
import math
import random
from statistics import median


def percentile(values, percent):
    return sorted(values)[math.ceil(percent / 100 * len(values)) - 1]


@lru_cache(maxsize=256)
def lower_saving(paired):
    """Lower 2.5% bound for median per-probe savings, sampling paired IDs."""
    if len(paired) < 10:
        return float("-inf")
    rng = random.Random(617)
    return percentile([median(rng.choices(paired, k=len(paired))) for _ in range(2000)], 2.5)


def render_host(header, rows):
    meta = header["metadata"]
    print(f"Host {meta['host']} · {meta['profile']} · {header['rssMiB']} MiB · "
          f"{header['seconds']} s per phase · {header['ceiling']:,} row ceiling\n")
    for workload in sorted({row["workload"] for row in rows}):
        print(f"### {workload.title()}\n")
        for size in sorted({row["size"] for row in rows if row["workload"] == workload}):
            batch = [r for r in rows if r["size"] == size and r["workload"] == workload]
            good = [r for r in batch if r["state"] == "verified"]
            print(f"**{size:,}** · {len(good)}/{len(batch)} trials verified\n")
            for state, reason in sorted({(r["state"],r["reason"]) for r in batch if "reason" in r}):
                print(f"- {state} · {reason}\n")
            if not good:
                continue
            disk = [r["diskBytes"] for r in good]
            counts = ", ".join(f"{good[0][k]:,} {k}" for k in ("arcs","trips","pairs") if k in good[0])
            print(f"{counts} · median on disk {median(disk):,.0f} bytes\n")
            if "inputMs" in good[0]:
                search = good[0]["phases"]["preview"]["search"]
                print(f"{search['candidates']:,} candidates · {search['refinements']:,} refinements · "
                      f"{good[0]['outputBytes']:,} output bytes\n")
                for field in good[0]["inputMs"]:
                    samples = [r["inputMs"][field] for r in good]
                    print(f"- {field} p50 / p95 · {median(samples):.4f} / {percentile(samples,95):.4f} ms")
                print()
            print("Phase | p50 / p95 ms | min–max ms | load p50 ms | host / children / combined peak MiB")
            print("---|---:|---:|---:|---:")
            for phase in good[0]["phases"]:
                data = [r["phases"][phase] for r in good]
                wall = [p["wallMs"] for p in data]
                memory = " / ".join(f"{max(p['peakBytes'][k] for p in data)/2**20:,.1f}"
                                    for k in ("host","children","combined"))
                load = f"{median(p['loadMs'] for p in data):,.0f}" if "loadMs" in data[0] else "–"
                print(f"{phase} | {median(wall):,.1f} / {percentile(wall,95):,.1f} | "
                      f"{min(wall):,.1f}–{max(wall):,.1f} | {load} | {memory}")
