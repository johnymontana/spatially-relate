"""`python3 -m parcels.pipeline <stage>`: prints the stage's report as JSON.

Exit status: 0 when all is well, 1 when `check` or `run` found a broken rule or `probe`
could not reach a source, 2 when a stage could not go on.
"""

from __future__ import annotations

import argparse
import json
import sys
from pathlib import Path

from .. import schema
from .check import check
from .conform import conform
from .fetch import Client, fetch, probe
from .run import run
from .stamp import Table, stamp
from .suppress import VARIABLE, suppress
from .work import PipelineError, Work
from .write import write


def table(text: str) -> tuple[str, Table]:
    try:
        return Table.parse(text)
    except PipelineError as e:
        raise argparse.ArgumentTypeError(str(e)) from None


def parser() -> argparse.ArgumentParser:
    top = argparse.ArgumentParser(prog="parcels.pipeline", description=__doc__.splitlines()[0])
    stages = top.add_subparsers(dest="stage", required=True, metavar="STAGE")

    def stage(name: str, help: str, record: bool = True) -> argparse.ArgumentParser:
        p = stages.add_parser(name, help=help)
        if record:
            p.add_argument("record", type=Path, help="the JSON record of a geometry source")
        p.add_argument("--work", type=Path, required=True, help="the work directory")
        p.add_argument("--memory", default="4GB", help="what DuckDB may hold in memory (4GB)")
        p.add_argument("--threads", type=int, default=2, help="threads of DuckDB (2)")
        return p

    def polite(p):
        p.add_argument("--delay", type=float, default=1.0, help="seconds between requests (1)")

    def joined(p):
        p.add_argument(
            "--table",
            type=Path,
            action="append",
            help="a table record to join, in place of those beside the source's record",
        )

    def areas(p, required):
        p.add_argument("--blocks", type=Path, required=required, help="the block layer")
        p.add_argument("--block-layer", help="its layer, when the file has several")
        p.add_argument("--block-field", help="the field with the block code")
        p.add_argument(
            "--assign",
            type=table,
            action="append",
            default=[],
            metavar="KIND=FILE,BLOCK,CODE",
            help="a table from block to area code",
        )
        p.add_argument(
            "--area-layer",
            type=table,
            action="append",
            default=[],
            metavar="KIND=FILE,FIELD",
            help="a boundary layer of its own",
        )

    def profile(p):
        p.add_argument(
            "--profile",
            action="append",
            choices=schema.PROFILES,
            help="write this profile only (default: both)",
        )

    def suppression(p):
        p.add_argument("--list", type=Path, help=f"the suppression list (default: ${VARIABLE})")

    polite(stage("probe", "report whether the source can be reached and has changed"))
    polite(stage("fetch", "download what changed"))
    p = stage("conform", "map, join, clean and number the parcels")
    joined(p)
    p.add_argument("--retrieved", help="the fetch date of a file that fetch did not see")
    areas(stage("stamp", "add the codes of the areas each parcel lies in"), True)
    profile(stage("write", "write partitioned GeoParquet"))
    suppression(stage("suppress", "take listed parcels out of the output", record=False))
    p = stage("check", "test the output against the contract", record=False)
    p.add_argument(
        "trees", type=Path, nargs="*", help="other trees than those of the work directory"
    )
    p = stage("run", "every stage in order")
    for add in (polite, joined, profile, suppression):
        add(p)
    areas(p, False)
    return top


def main(argv: list[str] | None = None) -> int:
    a = parser().parse_args(argv)
    work = Work(a.work, a.memory, a.threads)
    client = Client(delay=a.delay) if "delay" in a else None
    if "blocks" in a:
        layers = {
            "block_field": a.block_field,
            "block_layer": a.block_layer,
            "assign": dict(a.assign),
            "layers": dict(a.area_layer),
        }
    profiles = tuple(getattr(a, "profile", None) or schema.PROFILES)
    stages = {
        "probe": lambda: probe(a.record, work, client),
        "fetch": lambda: fetch(a.record, work, client),
        "conform": lambda: conform(a.record, work, tables=a.table, retrieved=a.retrieved),
        "stamp": lambda: stamp(a.record, work, a.blocks, **layers),
        "write": lambda: write(a.record, work, profiles),
        "suppress": lambda: suppress(work, a.list),
        "check": lambda: check(work, a.trees),
        "run": lambda: run(
            a.record,
            work,
            tables=a.table,
            blocks=a.blocks,
            profiles=profiles,
            suppression=a.list,
            client=client,
            **layers,
        ),
    }
    try:
        report = stages[a.stage]()
    except PipelineError as e:
        print(f"{a.stage}: {e}", file=sys.stderr)
        return 2
    print(json.dumps(report.as_dict(), indent=2, ensure_ascii=False))
    failed = report.counts.get("problems") or report.counts.get("unreachable")
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main())
