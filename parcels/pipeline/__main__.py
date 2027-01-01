"""`python3 -m parcels.pipeline <stage>`: prints the stage's report as JSON.

Exit status: 0 when all is well, 1 when `check` or `run` found a broken rule or `probe`
could not reach a source, 2 when a stage could not go on.
"""

from __future__ import annotations

import argparse
import json
import math
import sys
from pathlib import Path

from .. import schema
from .areas import areas as make_areas
from .check import check
from .conform import conform
from .fetch import Client, fetch, probe
from .publish import publish
from .release import Gate, release
from .run import run
from .stamp import Table, stamp
from .store import Options, store
from .stores import stores
from .suppress import VARIABLE, suppress
from .withdraw import withdraw
from .work import PipelineError, Work
from .write import write


def table(text: str) -> tuple[str, Table]:
    try:
        return Table.parse(text)
    except PipelineError as e:
        raise argparse.ArgumentTypeError(str(e)) from None


def local(text: str) -> tuple[str, Path]:
    id, _, path = text.partition("=")
    if not path:
        raise argparse.ArgumentTypeError(f"{text!r} is not source=file")
    return id, Path(path)


def countries(text: str) -> frozenset[str]:
    found = frozenset(text.split(","))
    if not found <= {"ca", "gb"}:
        raise argparse.ArgumentTypeError("give ca, gb or ca,gb")
    return found


def _gigabytes(value: str) -> int:
    size = float(value) * 1e9
    if not math.isfinite(size) or size < 1:
        raise argparse.ArgumentTypeError("expected a positive number of GB")
    return int(size)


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
        group = p.add_mutually_exclusive_group()
        group.add_argument(
            "--no-tables", action="store_const", const=[], dest="table",
            help="run only the geometry record",
        )
        group.add_argument(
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
    p.add_argument(
        "--full",
        type=Path,
        action="append",
        help="a full/ tree with the owner names of the trees given, to look for in them",
    )
    p = stage("areas", "make the block layer, tables and names of a region", record=False)
    p.add_argument("country", choices=("us", "ca", "gb"))
    p.add_argument("region", help="as in parcel.md: wi, nb, eng")
    polite(p)
    p.add_argument(
        "--file",
        type=local,
        action="append",
        default=[],
        metavar="SOURCE=FILE",
        help="a copy of a source that is on this machine, by its id in sources.json",
    )
    p = stage("run", "every stage in order")
    for add in (polite, joined, profile, suppression):
        add(p)
    areas(p, False)

    def based(name: str, help: str) -> argparse.ArgumentParser:
        p = stage(name, help, record=False)
        p.add_argument(
            "--base", type=Path, required=True, help="the directory of latest.json and the releases"
        )
        return p

    def dated(p):
        p.add_argument("--created", help="the date of the release, YYYY-MM-DD (today, in UTC)")

    p = based("release", "assemble a release from work directories")
    p.add_argument("inputs", type=Path, nargs="+", help="work directories with normalised output")
    suppression(p)
    dated(p)
    p.add_argument(
        "--replaces",
        metavar="PATH_OR_URL",
        help="the published latest.json that the new one replaces (default: that of --base)",
    )
    p.add_argument("--area-names", type=Path, help="a csv with the columns area and name")
    gate = p.add_argument_group("what waits for the legal review")
    gate.add_argument(
        "--allow-countries",
        type=countries,
        default=frozenset(),
        metavar="ca,gb",
        help="release sources of these countries too",
    )
    gate.add_argument("--allow-presumed", action="store_true", help="release presumed sources")
    gate.add_argument(
        "--publish-organisation-names",
        action="store_true",
        help="keep the owner names of governments and companies",
    )
    gate.add_argument(
        "--allow-uk-sale-prices", action="store_true", help="release sale prices of gb"
    )
    based("publish", "copy the release that latest.json names to a bucket")
    p = based("withdraw", "replace the published release by one without the listed parcels")
    suppression(p)
    dated(p)
    p.add_argument(
        "--full",
        type=Path,
        action="append",
        default=[],
        metavar="WORK",
        help="a work directory with the full profile of the release, for owner hashes",
    )
    p = stage("store", "build one prebuilt store from a release", record=False)
    p.add_argument(
        "--release",
        required=True,
        metavar="DIR_OR_URL",
        help="a release, or a base for its current one",
    )
    p.add_argument(
        "--area",
        required=True,
        help="<country>/<kind>/<code>: a county, or a city cut from it by its place code",
    )
    p.add_argument(
        "--out", type=Path, required=True, help="where <id>.tar.gz and <id>.json are written"
    )
    p.add_argument("--relate", help="the relate program (default: $RELATE_BIN, or the one on PATH)")
    p.add_argument(
        "--binaries",
        type=Path,
        help="a directory with built extensions of this checkout, such as target/release "
        "(default: those installed for your relate)",
    )
    p.add_argument("--no-adjacency", action="store_true", help="do not link neighbouring parcels")
    layers = p.add_argument_group(
        "layers of Overture",
        "Off by default. Buildings include OpenStreetMap data under the ODbL, which binds what is "
        "derived from it, and each address source has terms of its own. Under which licence a "
        "store that mixes them with parcels may be offered waits for the legal review (ADR 0086). "
        "Until then a published store holds parcels and adjacency only, and the stage stores "
        "refuses any other.",
    )
    for name in ("buildings", "addresses"):
        layers.add_argument(
            f"--{name}",
            action=argparse.BooleanOptionalAction,
            default=False,
            help=f"add the {name} in the box of the area, linked to the parcel that contains them",
        )
    layers.add_argument("--overture-release", default="latest", help="an Overture release (latest)")
    p.add_argument(
        "--max-memory",
        type=_gigabytes,
        metavar="GB",
        help="lower the memory budget for opening the store (default: 75%% of machine memory, up to 12 GB)",
    )
    p = based("stores", "write the catalogue of prebuilt stores")
    p.add_argument("archives", type=Path, help="the directory with <id>.tar.gz and <id>.json")
    p.add_argument(
        "--allow-other-layers",
        action="store_true",
        help="list stores with a layer that is not from the release",
    )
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
        "areas": lambda: make_areas(a.country, a.region, work, client, dict(a.file)),
        "write": lambda: write(a.record, work, profiles),
        "suppress": lambda: suppress(work, a.list),
        "check": lambda: check(work, a.trees, a.full),
        "release": lambda: release(
            work,
            a.inputs,
            a.base,
            gate=Gate(
                a.allow_countries,
                a.allow_presumed,
                a.publish_organisation_names,
                a.allow_uk_sale_prices,
            ),
            created=a.created,
            replaces=a.replaces,
            area_names=a.area_names,
            suppression=a.list,
        ),
        "publish": lambda: publish(work, a.base),
        "withdraw": lambda: withdraw(
            work, a.base, suppression=a.list, full=a.full, created=a.created
        ),
        "store": lambda: store(
            work,
            a.release,
            a.area,
            a.out,
            Options(
                adjacency=not a.no_adjacency,
                buildings=a.buildings,
                addresses=a.addresses,
                overture_release=a.overture_release,
                relate=a.relate,
                binaries=a.binaries,
                max_memory=a.max_memory,
            ),
        ),
        "stores": lambda: stores(work, a.base, a.archives, other_layers=a.allow_other_layers),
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
