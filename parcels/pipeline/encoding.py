"""The text of a csv or a shapefile in UTF-8, with a mark where it cannot be decoded.

GDAL drops a byte that it cannot decode and says so once. A shortened name would pass for a
value, so such text is replaced before or after GDAL by a byte that is never UTF-8.
`values.py` takes it for unreadable: null, counted, and a reason to withhold an owner.
"""

from __future__ import annotations

import codecs
import os
import re
import shutil
import sqlite3
import struct
from collections.abc import Iterator
from contextlib import closing
from pathlib import Path

import numpy as np

from .work import PipelineError, sql_name

#: The encodings a record may name, as Python and GDAL call them.
ENCODINGS = {
    "utf-8": ("utf-8", "UTF-8"),
    "utf-16": ("utf-16", None),
    "iso-8859-1": ("iso-8859-1", "ISO-8859-1"),
    "iso-8859-15": ("iso-8859-15", "ISO-8859-15"),
    "windows-1250": ("cp1250", "CP1250"),
    "windows-1252": ("cp1252", "CP1252"),
    "mac-roman": ("mac-roman", "MACINTOSH"),
    "cp437": ("cp437", "CP437"),
    "cp850": ("cp850", "CP850"),
}
CHUNK = 1 << 20
ROWS = 65_536
#: What an undecodable cell of a .dbf holds while GDAL reads it, as often as the cell is wide.
MARK = b"\x01"

codecs.register_error("parcels-mark", lambda e: ("\udcff", e.end))


def csv_as_utf8(source: Path, encoding: str, directory: Path) -> Path:
    """A UTF-8 copy of a csv, under the same name. Text that `encoding` cannot decode becomes
    the byte FF. A byte order mark is left out."""
    decoder = codecs.getincrementaldecoder(ENCODINGS[encoding][0])("parcels-mark")
    directory.mkdir(parents=True, exist_ok=True)
    out = directory / source.name
    with open(source, "rb") as read, open(out, "wb") as write:
        first = True
        while data := read.read(CHUNK):
            text = decoder.decode(data)
            if first and text:
                text, first = text.removeprefix("\ufeff"), False
            write.write(text.encode("utf-8", "surrogateescape"))
        write.write(decoder.decode(b"", True).encode("utf-8", "surrogateescape"))
    return out


def shapefile(source: Path, declared: str | None, named: str, directory: Path):
    """What GDAL opens for a shapefile, the encoding to open it in, and whether `restore`
    must follow.

    `declared` is the encoding of the record and `named` the one that the .cpg file or the
    .dbf header names, empty when there is none."""
    if declared:
        python, gdal = ENCODINGS[declared]
        if gdal is None:
            raise PipelineError(f"the text of a shapefile cannot be {declared}")
    else:
        page = re.fullmatch(r"(?:ANSI|CP|OEM)?[ _-]?([0-9]{3,5})", named, re.IGNORECASE)
        python = gdal = f"cp{page[1]}" if page else named or "utf-8"
    try:
        codec = codecs.lookup(python).name
    except LookupError:
        raise PipelineError(
            f"{source.name} names an encoding that is not known here: set access.encoding"
        ) from None
    gdal = next((g for p, g in ENCODINGS.values() if g and codecs.lookup(p).name == codec), gdal)
    if codec == "utf-8":  # GDAL passes the bytes on as they are
        return source, gdal, False
    table = next((p for p in _parts(source) if p.suffix.lower() == ".dbf"), None)
    faults = list(_undecodable(table, codec)) if table else []
    if not faults:
        return source, gdal, False
    directory.mkdir(parents=True, exist_ok=True)
    for part in _parts(source):
        if part != table:
            os.symlink(part.resolve(), directory / part.name)
    copy = directory / table.name
    shutil.copyfile(table, copy)
    with open(copy, "r+b") as f:
        for start, width in faults:
            f.seek(start)
            f.write(MARK * width)
    return directory / source.name, gdal, True


def restore(gpkg: Path, layer: str) -> None:
    """Put the byte FF in the place of each marked cell of the converted layer."""
    with closing(sqlite3.connect(gpkg)) as con:
        columns = con.execute(f"PRAGMA table_info({sql_name(layer)})").fetchall()
        for _, name, type, *_ in columns:
            if type.upper().startswith("TEXT"):
                column = sql_name(name)
                con.execute(
                    f"UPDATE {sql_name(layer)} SET {column} = CAST(x'FF' AS TEXT) "
                    f"WHERE {column} <> '' AND trim({column}, char(1)) = ''"
                )
        con.commit()


def _parts(source: Path) -> list[Path]:
    """The files of a shapefile: those with its name and another suffix."""
    return sorted(p for p in source.parent.iterdir() if p.stem == source.stem and p.is_file())


def _undecodable(table: Path, codec: str) -> Iterator[tuple[int, int]]:
    """The offset and width of each text cell of a .dbf that `codec` cannot decode."""
    if _single_byte(codec):
        bad = np.array([not _decodes(bytes([b]), codec) for b in range(256)])
        certain = True
        if not bad.any():
            return
    else:
        bad, certain = np.arange(256) >= 0x80, False
    with open(table, "rb") as f:
        head = f.read(32)
        if len(head) < 32:
            raise PipelineError(f"{table.name} is not a dBASE table")
        rows, header, width = struct.unpack("<IHH", head[4:12])
        fields, at = [], 1  # the first byte of a row says whether it is deleted
        while (field := f.read(32))[:1] not in (b"\r", b"") and len(field) == 32:
            if field[11:12] == b"C":
                fields.append((at, field[16]))
            at += field[16]
        if at > width:
            raise PipelineError(f"{table.name} is not a dBASE table")
        for start in range(0, rows, ROWS):
            f.seek(header + start * width)
            data = f.read(min(ROWS, rows - start) * width)
            count = len(data) // width
            cells = np.frombuffer(data, np.uint8, count * width).reshape(count, width)
            for at, size in fields:
                for row in np.flatnonzero(bad[cells[:, at : at + size]].any(axis=1)):
                    if certain or not _decodes(cells[row, at : at + size].tobytes(), codec):
                        yield header + (start + int(row)) * width + at, size


def _single_byte(codec: str) -> bool:
    """Whether every byte is a character of its own, or none."""
    try:
        return len(bytes(range(256)).decode(codec, "replace")) == 256 and _decodes(b"a", codec)
    except UnicodeError:
        return False


def _decodes(data: bytes, codec: str) -> bool:
    try:
        data.decode(codec)
    except UnicodeDecodeError:
        return False
    return True
