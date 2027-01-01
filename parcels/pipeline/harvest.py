"""Choose and pack: what the harvest workflow runs, and what it hands on.

A workflow artefact of a public repository can be downloaded by anyone with an account. So
both stages hold to what may be published without the legal review (ADR 0086).
"""

from __future__ import annotations

import fnmatch
import re
import shutil
from collections.abc import Iterator
from pathlib import Path

from .check import check
from .record import Record, load, tables_of
from .release import Gate, guard, one_directory_each, read_work, withhold_names
from .work import PipelineError, Report, Work
from .write import TREES

SOURCES = Path(__file__).resolve().parents[1] / "sources"
NAMES = "areas/area-names.csv"


def choose(
    work: Work,
    sources: str = "",
    region: str = "",
    *,
    most: int = 20,
    probe: bool = False,
    catalogue: Path = SOURCES,
) -> Report:
    """List the source records to harvest: `sources` holds ids or patterns such as `us-wi-*`,
    and `region` is `<country>/<region>`. What may not be harvested is left out with a reason.

    With `probe` it lists every record that is named, tables and candidates too, because a
    probe reads no parcel.
    """
    patterns = [p for p in re.split(r"[,\s]+", sources) if p]
    region = region.strip().strip("/")
    if not patterns and not region:
        raise PipelineError("name the sources or a region, such as us/wi")
    chosen, left_out, hit = [], {}, set()
    for record in records(catalogue):
        named = {p for p in patterns if fnmatch.fnmatchcase(record.id, p)}
        hit |= named
        if (patterns and not named) or (region and f"{record.country}/{record.region}" != region):
            continue
        reason = None if probe else held_back(record)
        if reason:
            left_out[record.id] = reason
            continue
        chosen.append(
            {
                "id": record.id,
                "record": record.path.relative_to(catalogue.parents[1]).as_posix(),
                "country": record.country,
                "region": record.region,
            }
        )
    if missing := [p for p in patterns if p not in hit]:
        raise PipelineError(f"no source record is named {', '.join(missing)}")
    if not chosen:
        reasons = "; ".join(f"{id}: {why}" for id, why in left_out.items())
        raise PipelineError(f"nothing to do. {reasons or f'no record lies in {region}'}")
    if len(chosen) > most:
        raise PipelineError(f"{len(chosen)} sources are more than {most}: name fewer")
    report = Report("choose", counts={"chosen": len(chosen), "leftOut": len(left_out)})
    report.detail |= {"sources": chosen, "leftOut": left_out}
    return report.save(work)


def records(catalogue: Path) -> Iterator[Record]:
    for path in sorted(catalogue.rglob("*.json")):
        if "lookups" not in path.relative_to(catalogue).parts:
            yield load(path)


def held_back(record: Record) -> str | None:
    """Why a source is not harvested in a workflow, its tables included."""
    if record.joins:
        return f"it is a table: harvest {record.joins}"
    for one in (record, *tables_of(record)):
        license = one.data["license"]
        if one.data["status"] != "verified" or "reviewed" not in license:
            return f"nobody has verified {one.id} and reviewed its licence"
        if license["class"] in ("presumed", "restricted"):
            return f"{one.id} has the licence class {license['class']}"
        if one.country != "us":
            return f"sources of {one.country} wait for the legal review"
    return None


def pack(work: Work, out: str | Path) -> Report:
    """Copy the public output of a work directory to `out`, an empty directory that `release`
    takes as an input. No owner name goes with it, and the stage stops at what a release
    refuses before the legal review."""
    out = Path(out).resolve()
    if out.exists() and any(out.iterdir()):
        raise PipelineError(f"{out} is not empty")
    report = Report("pack")
    places, _ = read_work(work.root)
    one_directory_each(places)
    withheld = files = 0
    try:
        with work.scratch("pack") as scratch, work.duckdb(scratch) as con:
            guard(con, places, Gate(), None)
            for place in places:
                for file in place.files:
                    target = out / file.relative_to(work.root)
                    target.parent.mkdir(parents=True, exist_ok=True)
                    withheld += withhold_names(con, file, target)
                    files += 1
        problems = check(work, [out / TREES["public"]]).counts["problems"]
        if problems:
            raise PipelineError("the packed files break the contract: run check")
        shutil.copytree(work.path("records"), out / "records")
        if work.path(NAMES).is_file():
            (out / NAMES).parent.mkdir()
            shutil.copyfile(work.path(NAMES), out / NAMES)
    except BaseException:
        shutil.rmtree(out, ignore_errors=True)
        raise
    report.counts = {"files": files, "organisationNamesWithheld": withheld}
    report.detail["directory"] = str(out)
    return report.save(work)
