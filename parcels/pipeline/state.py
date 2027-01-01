"""What a fetch left behind: raw/<source id>/state.json, and the files conform reads."""

from __future__ import annotations

from dataclasses import dataclass
from pathlib import Path
from typing import Any

from .record import Record
from .work import PipelineError, Work, read_json, today, write_json


@dataclass(frozen=True)
class Input:
    """The files of one source, each with its jurisdiction when the source has parts."""

    files: list[tuple[str | None, Path]]
    retrieved: str


def read_state(record: Record, work: Work) -> dict[str, Any] | None:
    return read_json(work.path("raw", record.id, "state.json"))


def write_state(record: Record, work: Work, state: dict[str, Any]) -> None:
    write_json(work.dir("raw", record.id) / "state.json", state)


def local_path(record: Record, url: str) -> Path:
    """The path of a `file` source: relative to the directory of its record."""
    return (record.path.parent / url).resolve()


def inputs_of(record: Record, work: Work, retrieved: str | None = None) -> Input:
    state = read_state(record, work)
    if record.access["protocol"] == "file":
        files = [(code, local_path(record, url)) for code, url in record.parts]
        return Input(files, retrieved or (state or {}).get("retrieved") or today())
    wanted = {(code, url) for code, url in record.parts}
    got = {(f["part"], f["url"]): f for f in (state or {}).get("files", ())}
    if set(got) != wanted:
        raise PipelineError(f"{record.id}: not fetched, or fetched from another URL: run fetch")
    directory = work.path("raw", record.id)
    files = [(code, directory / got[code, url]["path"]) for code, url in record.parts]
    return Input(files, retrieved or state["retrieved"])
