"""Run: every stage of one source, in order, with a single report."""

from __future__ import annotations

from pathlib import Path

from .check import check
from .conform import conform
from .fetch import Client, fetch, probe
from .record import load, tables_of
from .stamp import Table, stamp
from .suppress import given_list, suppress
from .work import PipelineError, Report, Work
from .write import write


def run(
    path: str | Path,
    work: Work,
    *,
    tables: list[str | Path] | None = None,
    blocks: str | Path | None = None,
    block_field: str | None = None,
    block_layer: str | None = None,
    assign: dict[str, Table] | None = None,
    layers: dict[str, Table] | None = None,
    profiles=("public", "full"),
    suppression: str | Path | None = None,
    client: Client | None = None,
) -> Report:
    """Probe and fetch the source and its tables, then conform, stamp, write, suppress and
    check. The report is written even when a stage fails; `ok` says whether all is well."""
    record = load(path)
    client = client or Client()
    report = Report("run", record.id)
    stages: dict[str, dict] = {}
    report.detail |= {"ok": False, "stages": stages}

    def done(name: str, stage: Report) -> Report:
        stages[name] = stage.as_dict()
        for warning in stage.warnings:
            report.warn(f"{name}: {warning}")
        return stage

    try:
        # A list that cannot be read stops the run before anything is fetched or written.
        given_list(suppression)
        sources = [record, *tables_of(record, tables)]
        for source in sources:
            if not done(f"probe {source.id}", probe(source, work, client)).detail["reachable"]:
                raise PipelineError(f"{source.id} cannot be reached")
        for source in sources:
            done(f"fetch {source.id}", fetch(source, work, client))
        done("conform", conform(record, work, tables=tables))
        if blocks is None:
            report.warn("no block layer was given: every area column is null")
        else:
            done(
                "stamp",
                stamp(
                    record,
                    work,
                    blocks,
                    block_field=block_field,
                    block_layer=block_layer,
                    assign=assign,
                    layers=layers,
                ),
            )
        done("write", write(record, work, profiles))
        done("suppress", suppress(work, suppression))
        problems = done("check", check(work)).counts["problems"]
        report.counts = {
            "features": stages["conform"]["counts"]["features"],
            "parcels": stages["write"]["counts"]["parcels"],
            "suppressed": stages["suppress"]["counts"].get("suppressed", 0),
            "problems": problems,
        }
        report.detail["ok"] = problems == 0
    except PipelineError as e:
        report.detail["error"] = str(e)
        raise
    finally:
        report.save(work)
    return report
