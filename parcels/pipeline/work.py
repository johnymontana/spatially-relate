"""The work directory, the report of a stage, and the DuckDB connection the stages share."""

from __future__ import annotations

import datetime
import json
import os
import shutil
from contextlib import contextmanager
from dataclasses import dataclass, field
from pathlib import Path
from typing import Any

import duckdb
import pyarrow as pa


class PipelineError(Exception):
    """A stage cannot go on. The message says what to change."""


@contextmanager
def unreadable_as_error(what: str):
    """Data that a library refuses stops the stage by name. The library's own message may
    quote the data, so only its kind is told."""
    try:
        yield
    except (UnicodeDecodeError, pa.ArrowException, duckdb.Error) as e:
        raise PipelineError(f"{what}: data that cannot be read: {type(e).__name__}") from e


@dataclass
class Work:
    """Where the stages of one source read and write.

    raw/<source id>/         what fetch downloaded
    records/<source id>.json the source records as conform read them
    conformed/, stamped/     one Parquet file per jurisdiction, for the next stage only
    normalised/, full/       the public and the full profile, in the layout of parcel.md
    reports/<stage>.json     the counts of each stage
    """

    root: Path
    memory: str = "4GB"
    threads: int = 2

    def __post_init__(self) -> None:
        self.root = Path(self.root).resolve()

    def dir(self, *parts: str) -> Path:
        path = self.root.joinpath(*parts)
        path.mkdir(parents=True, exist_ok=True)
        return path

    def path(self, *parts: str) -> Path:
        return self.root.joinpath(*parts)

    def clear(self, *names: str) -> None:
        """Remove the output of a stage, and of the stages after it, before it runs again."""
        for name in names:
            shutil.rmtree(self.root / name, ignore_errors=True)

    @contextmanager
    def scratch(self, name: str):
        """A directory that exists while a stage runs."""
        path = self.root / "tmp" / name
        shutil.rmtree(path, ignore_errors=True)
        path.mkdir(parents=True)
        try:
            yield path
        finally:
            shutil.rmtree(path, ignore_errors=True)

    @contextmanager
    def duckdb(self, scratch: Path):
        """A connection that spills to `scratch` above the memory limit."""
        con = duckdb.connect(
            config={
                "memory_limit": self.memory,
                "threads": self.threads,
                "temp_directory": str(scratch / "spill"),
                "preserve_insertion_order": False,
                # Nothing here needs an extension that DuckDB would download.
                "autoinstall_known_extensions": False,
            }
        )
        try:
            # A join builds its hash table on the right side as written: the left side
            # carries geometry and is the one to stream.
            con.execute("SET disabled_optimizers = 'build_side_probe_side,join_order'")
            # Geometry stays the bytes it is: DuckDB refuses some WKB that GEOS reads.
            con.execute("SET enable_geoparquet_conversion = false")
            yield con
        finally:
            con.close()


@dataclass
class Report:
    """The counts of one stage. Written as JSON to reports/<stage>.json."""

    stage: str
    source: str | None = None
    counts: dict[str, int] = field(default_factory=dict)
    warnings: list[str] = field(default_factory=list)
    detail: dict[str, Any] = field(default_factory=dict)

    def add(self, name: str, n: int = 1) -> None:
        self.counts[name] = self.counts.get(name, 0) + int(n)

    def warn(self, message: str) -> None:
        if message not in self.warnings:
            self.warnings.append(message)

    def as_dict(self) -> dict[str, Any]:
        return {
            "stage": self.stage,
            "source": self.source,
            "counts": self.counts,
            "warnings": self.warnings,
            **self.detail,
        }

    def save(self, work: Work) -> Report:
        write_json(work.dir("reports") / f"{self.stage}.json", self.as_dict())
        return self


def write_json(path: Path, value: Any) -> None:
    """Write through a temporary name, so that a reader never sees half a file."""
    path.parent.mkdir(parents=True, exist_ok=True)
    temporary = path.with_name(path.name + ".tmp")
    temporary.write_text(json.dumps(value, indent=2, ensure_ascii=False) + "\n", encoding="utf-8")
    os.replace(temporary, path)


def unique_members(pairs: list[tuple[str, Any]]) -> dict[str, Any]:
    """Reject ambiguous metadata without repeating the member or its value."""
    obj = dict(pairs)
    if len(obj) != len(pairs):
        raise PipelineError("duplicate JSON member")
    return obj


def read_json(path: Path) -> Any:
    """The JSON at `path`, or None when there is no such file."""
    try:
        return json.loads(path.read_text(encoding="utf-8"), object_pairs_hook=unique_members)
    except FileNotFoundError:
        return None


def today() -> str:
    return datetime.datetime.now(datetime.UTC).date().isoformat()


def sql_text(value: str | Path) -> str:
    """A SQL string literal. File names and source ids are the only values spliced."""
    return "'" + str(value).replace("'", "''") + "'"


def sql_name(name: str) -> str:
    return '"' + name.replace('"', '""') + '"'
