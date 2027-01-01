"""Areas: the block layer, the tables and the names that `stamp` and `release` take.

A region is a state, a province or a country of Great Britain. Every file comes from the
office that draws the boundaries, through the requests and the cache of `fetch`, and the
licence of each is written beside the result.
"""

from __future__ import annotations

import csv
import http.client
import io
import json
import os
import re
import time
import zipfile
from collections.abc import Callable, Iterable, Iterator
from dataclasses import dataclass, field
from pathlib import Path
from typing import Any

import numpy as np
import pyarrow as pa
import pyarrow.parquet as pq
import shapely

from .. import schema
from . import boundary
from . import geometry as geo
from .fetch import (
    Client,
    Layer,
    _digest,
    _host,
    _page_digest,
    _validators,
    fetch,
    probe,
)
from .gdal import GEOMETRY, Batches, to_geopackage
from .record import Record, matches
from .stamp import BLOCKS, locate
from .state import inputs_of, read_state, write_state
from .work import (
    PipelineError,
    Report,
    Work,
    sql_name,
    sql_text,
    today,
    unreadable_as_error,
    write_json,
)
from .write import geoparquet, groups

CENSUS = "https://www2.census.gov/geo"
RELATIONS = f"{CENSUS}/docs/maps-data/data/rel2020/zcta520"
CODES = f"{CENSUS}/docs/reference/codes2020"
STATCAN = "https://geo.statcan.gc.ca/geo_wa/rest/services/2021/Digital_boundary_files/MapServer"
ONS = "https://services1.arcgis.com/ESMARspQHYMw9BZ9/arcgis/rest/services"
NRS = "https://www.nrscotland.gov.uk/media"

#: Statistics Canada's code of each province and territory.
PROVINCES = {
    "nl": "10",
    "pe": "11",
    "ns": "12",
    "nb": "13",
    "qc": "24",
    "on": "35",
    "mb": "46",
    "sk": "47",
    "ab": "48",
    "bc": "59",
    "yt": "60",
    "nt": "61",
    "nu": "62",
}
#: Row groups of a layer. Small ones, because a jurisdiction is a small part of a state.
ROWS = 4096
#: How near `_cut` looks for a line by halving, and how much it reads in one request after.
NEAR, PIECE = 1 << 20, 8 << 20
#: How many ZCTAs of other states `_cut` reads over rather than starting anew behind them.
GAP = 50


@dataclass(frozen=True)
class Source:
    """One file or one ArcGIS layer. Without a coordinate system it is a table."""

    id: str
    name: str
    terms: str
    url: str
    format: str
    srs: str | None = None
    where: str | None = None

    def record(self, file: Path | None = None) -> Record:
        """What `fetch` and the GDAL step read of a source record."""
        access = {"protocol": "http", "url": self.url, "format": self.format}
        if self.format == "esri-json":
            access |= {"protocol": "esri", "where": self.where or "1=1"}
        if file is not None:
            access |= {"protocol": "file", "url": str(file.resolve())}
        data = {"id": self.id, "access": access, "conform": {"srs": self.srs}}
        return Record(Path(self.id), data if self.srs else data | {"joins": "areas"})


@dataclass
class Region:
    """What one region gives, before it is written."""

    blocks: Path
    #: The field of the block layer that holds the code.
    column: str
    tables: dict[str, dict[str, str]] = field(default_factory=dict)
    names: dict[str, str] = field(default_factory=dict)
    layers: dict[str, tuple[Path, str]] = field(default_factory=dict)
    expected: set[str] | None = None

    def name(self, country: str, kind: str, code: str, name: str | None) -> None:
        if name and name.strip():
            selector = f"{country}/{kind}/{code}"
            if self.names.setdefault(selector, name.strip()) != name.strip():
                raise PipelineError(f"conflicting names for a {kind} code")


def areas(
    country: str,
    region: str,
    work: Work,
    client: Client | None = None,
    files: dict[str, Path] | None = None,
) -> Report:
    """Write areas/<country>/<region>/. `files` are local copies by the id of their source."""
    if country not in BLOCKS or not matches("region", country, region):
        raise PipelineError(f"{country}/{region} is not a country and a region of parcel.md")
    report = Report("areas")
    out = work.path("areas", country, region)
    with (
        unreadable_as_error("areas"),
        work.scratch("areas") as scratch,
        work.duckdb(scratch) as con,
    ):
        shop = Shop(work, client or Client(), report, scratch, files or {})
        try:
            found = {"us": _us, "ca": _ca, "gb": _gb}[country](region, shop)
        except KeyError as e:
            raise PipelineError(f"{country}/{region}: missing boundary field {e}") from None
        unused = set(shop.files) - {s.id for s, _, _ in shop.used}
        if unused:
            raise PipelineError(
                f"{country}/{region} reads no source {', '.join(sorted(unused))}"
            )
        made = scratch / "made"
        made.mkdir()
        blocks = f"{country} {next(reversed(BLOCKS[country][1]))}"
        credits = _write_sources(country, region, shop, made)
        codes = write_layer(
            con, found.blocks, found.column, made / "blocks.parquet", blocks, credits
        )
        if len(set(codes)) != len(codes):
            raise PipelineError(f"{found.column} is not unique in the block layer")
        if found.expected is not None and set(codes) != found.expected:
            raise PipelineError("the assignment file and layer give different blocks")
        report.add("blocks", len(codes))
        for kind, (path, name) in found.layers.items():
            n = len(
                write_layer(
                    con,
                    path,
                    name,
                    made / f"{kind}.parquet",
                    f"{country} {kind}",
                    credits,
                )
            )
            report.add(f"{kind}Polygons", n)
        _write_tables(country, codes, found, made, report)
        # Validate the combined names before replacing a good region.
        names = _join_names(work, out, made / "names.csv")
        out.mkdir(parents=True, exist_ok=True)
        for path in made.iterdir():
            os.replace(path, out / path.name)
        os.replace(names, work.path("areas", "area-names.csv"))
    options = ["--blocks", str(out / "blocks.parquet")]
    for kind in found.tables:
        options += ["--assign", f"{kind}={out / 'assign.csv'},block,{kind}"]
    for kind, (_, name) in found.layers.items():
        options += ["--area-layer", f"{kind}={out / f'{kind}.parquet'},{name}"]
    report.detail |= {
        "region": f"{country}/{region}",
        "directory": str(out),
        "stampOptions": options,
        "areaNames": str(work.path("areas", "area-names.csv")),
    }
    return report.save(work)


class Shop:
    """Gets sources, and remembers which and when."""

    def __init__(self, work, client, report, scratch, files):
        self.work, self.client, self.report = work, client, report
        self.scratch, self.files = scratch, files
        #: The source, the SHA-256 of its file and the date of its download.
        self.used: list[tuple[Source, str, str]] = []
        self.got: dict[str, Path] = {}

    def get(self, source: Source) -> Path:
        """The file, or the directory of pages, of a source. Downloaded when it changed."""
        if source.id not in self.got:
            self.got[source.id] = self._get(source)
        return self.got[source.id]

    def _get(self, source: Source) -> Path:
        file = self.files.get(source.id)
        if file is not None and not file.is_file():
            raise PipelineError(f"{file} does not exist")
        if file is not None and source.format == "esri-json":
            raise PipelineError(f"{source.id} is a layer of a server and not a file")
        record = source.record(file)
        if not self._keeps(record):
            counts = fetch(record, self.work, self.client).counts
            self.report.add(
                "local" if file else "downloaded" if counts["downloaded"] else "unchanged"
            )
        state = read_state(record, self.work)
        path = inputs_of(record, self.work).files[0][1]
        # A conditional request validates the publisher's version. Check the local copy
        # too, including every page of a server layer before reading its first feature.
        digest = _page_digest(path) if source.format == "esri-json" else _digest(path)
        if digest != state["files"][0]["sha256"]:
            raise PipelineError(f"{source.id}: cached data changed, remove its directory under raw/")
        if file is not None:
            # The date of a copy that `fetch` did not make is that of the file.
            stamp = time.strftime("%Y-%m-%d", time.gmtime(file.stat().st_mtime))
            self.used.append((source, state["files"][0]["sha256"], stamp))
        else:
            self.used.append((source, state["files"][0]["sha256"], state["retrieved"]))
        return path

    def _keeps(self, record: Record) -> bool:
        """Whether the copy of a layer stays because its server gives nothing to compare.
        The census layers are of one date, so a second download would give the same."""
        if record.access["protocol"] != "esri" or not read_state(record, self.work):
            return False
        if not inputs_of(record, self.work).files[0][1].is_dir():
            return False
        found = probe(record, self.work, self.client)
        if not found.detail["reachable"] or found.detail["changed"] is not None:
            return False
        self.report.add("unchanged")
        self.report.warn(
            f"{_host(record.access['url'])} gives no date to compare: earlier copies were "
            "used. To fetch one anew, delete its directory under raw/"
        )
        return True

    def count(self, source: Source) -> int:
        return Layer.read(source.record(), source.url, self.client).count

    def layer(self, source: Source) -> Path:
        """A source with polygons as a GeoPackage in WGS 84."""
        path, lost = self.get(source), Report("areas")
        record = source.record(self.files.get(source.id))
        found = to_geopackage(record, path, self.scratch, source.id, lost)
        if lost.counts["unreadable"]:
            raise PipelineError(f"{source.id}: GDAL could not read every polygon")
        for warning in lost.warnings:
            # Polygons and multipolygons in one layer are as they should be.
            if "MULTIPOLYGON is inserted" not in warning:
                self.report.warn(warning)
        return found

    def rows(self, source: Source) -> Iterator[dict[str, Any]]:
        """The rows of a table that a server gives in pages."""
        for page in sorted(self.get(source).glob("page-*.json")):
            for feature in json.loads(page.read_text(encoding="utf-8"))["features"]:
                yield feature["attributes"]

    def text(
        self, source: Source, needs: Iterable[str], member: str | None = None
    ) -> list[dict[str, str]]:
        """The rows of a text table, or of the one `member` of a zip archive."""
        path = self.get(source)
        try:
            if member is None:
                raw = path.read_bytes()
            else:
                with zipfile.ZipFile(path) as archive:
                    names = [n for n in archive.namelist() if n.endswith(member)]
                    if len(names) != 1:
                        raise PipelineError(
                            f"{source.id}: no single file {member} in the archive"
                        )
                    raw = archive.read(names[0])
            # The Scottish 2022 DZ name table has a single-byte nonbreaking space.
            codec = "cp1252" if member == "DZ22_Lookup.csv" else "utf-8-sig"
            text = raw.decode(codec)
        except (zipfile.BadZipFile, UnicodeDecodeError) as e:
            raise PipelineError(f"{source.id} cannot be read: {type(e).__name__}") from None
        try:
            rows = csv.DictReader(
                io.StringIO(text, newline=""),
                delimiter=self._delimiter(text),
                strict=True,
            )
            missing = set(needs) - set(rows.fieldnames or ())
            if missing:
                raise PipelineError(f"{source.id} has no column {', '.join(sorted(missing))}")
            result = list(rows)
        except csv.Error:
            raise PipelineError(f"{source.id} has malformed text") from None
        if any(None in r or None in r.values() for r in result):
            raise PipelineError(f"{source.id} has a row with the wrong number of fields")
        return result

    @staticmethod
    def _delimiter(text: str) -> str:
        return "|" if "|" in text.split("\n", 1)[0] else ","


# --- United States -------------------------------------------------------------------------


def _assign(rows: Iterable[tuple[str, str]], kind: str) -> dict[str, str]:
    found = {}
    for code, value in rows:
        if not code or not value or found.setdefault(code, value) != value:
            raise PipelineError(f"{kind}: missing or conflicting assignment")
    return found


def _us(region: str, shop: Shop) -> Region:
    def source(id: str, name: str, url: str, format: str = "csv", srs=None) -> Source:
        return Source(
            f"us-census-{id}", f"US Census Bureau, {name}", "census", url, format, srs
        )

    states = shop.text(
        source("states", "2020 state codes", f"{CODES}/national_state2020.txt"),
        ("STATE", "STATEFP", "STATE_NAME"),
    )
    fips = {r["STATE"].lower(): (r["STATEFP"], r["STATE_NAME"]) for r in states}
    if region not in fips:
        raise PipelineError(f"{region} is not a state in the codes of the Census Bureau")
    state, title = fips[region]

    counties = shop.text(
        source("counties", "2020 county codes", f"{CODES}/national_county2020.txt"),
        ("STATEFP", "COUNTYFP", "COUNTYNAME"),
    )
    places = shop.text(
        source("places", "2020 place codes", f"{CODES}/national_place2020.txt"),
        ("STATEFP", "PLACEFP", "PLACENAME"),
    )
    tract, zcta = (
        ("GEOID_TRACT_20", "NAMELSAD_TRACT_20"),
        ("GEOID_ZCTA5_20", "NAMELSAD_ZCTA5_20"),
    )
    # One row for each pair, in the order of the ZCTA: the names of both, and which ZCTAs
    # have land in the state.
    pairs = shop.text(
        source(
            "zcta-tract",
            "2020 ZCTA to tract relationship file",
            f"{RELATIONS}/tab20_zcta520_tract20_natl.txt",
        ),
        (*tract, *zcta),
    )
    here = [r for r in pairs if r[tract[0]].startswith(state)]

    archive = f"BlockAssign_ST{state}_{region.upper()}"
    assigned = shop.text(
        source(
            f"baf-{region}",
            "2020 block assignment files",
            f"{CENSUS}/docs/maps-data/data/baf2020/{archive}.zip",
        ),
        ("BLOCKID", "PLACEFP"),
        member="_INCPLACE_CDP.txt",
    )
    wanted = {r[zcta[0]] for r in here} - {""}
    blocks = shop.layer(
        source(
            f"blocks-{region}",
            "TIGER/Line 2020 tabulation blocks",
            f"{CENSUS}/tiger/TIGER2020/TABBLOCK20/tl_2020_{state}_tabblock20.zip",
            "shapefile",
            "EPSG:4269",
        )
    )
    found = Region(blocks, BLOCKS["us"][0])
    found.expected = {r["BLOCKID"] for r in assigned}
    if len(assigned) != len(found.expected):
        raise PipelineError("the place assignment has repeated blocks")
    found.tables = {
        "place": {r["BLOCKID"]: state + r["PLACEFP"] for r in assigned if r["PLACEFP"]},
        "zcta": _zcta_of_blocks(
            shop,
            source(
                f"zcta-block-{region}",
                "2020 ZCTA to tabulation block relationship file",
                f"{RELATIONS}/tab20_zcta520_tabblock20_natl.txt",
            ),
            state,
            wanted,
            sorted({r[zcta[0]] for r in pairs} - {""}),
        ),
    }
    found.name("us", "state", state, title)
    for r in counties:
        if r["STATEFP"] == state:
            found.name("us", "county", state + r["COUNTYFP"], r["COUNTYNAME"])
    for r in places:
        if r["STATEFP"] == state:
            found.name("us", "place", state + r["PLACEFP"], r["PLACENAME"])
    for r in here:
        found.name("us", "tract", r[tract[0]], r[tract[1]])
        if r[zcta[0]]:
            found.name("us", "zcta", r[zcta[0]], r[zcta[1]])
    return found


def _zcta_of_blocks(shop: Shop, source: Source, state: str, wanted: set[str], every: list[str]):
    """The ZCTA of each block of a state.

    The Census Bureau has one file of more than 1 GB for the nation. It is sorted by ZCTA, so
    the part of a state is found with a few small range requests and read alone. `wanted` are
    the ZCTAs that the tract file has in the state, and each must turn up.
    """
    if source.id in shop.files:
        with open(shop.get(source), "rb") as f:
            header = _header(f.readline(), source)
            rows = _checked_lines(f, header, state, source)
            table = _assign(rows, "zcta")
    else:
        path = _cut(shop, source, state, wanted, every)
        with open(path, encoding="utf-8", newline="") as f:
            table = _assign(((r["block"], r["zcta"]) for r in csv.DictReader(f)), "zcta")
    if set(table.values()) != wanted:
        raise PipelineError(f"{source.id}: its ZCTAs are not those of the tract file")
    return table


def _cut(shop: Shop, source: Source, state: str, wanted: set[str], every: list[str]) -> Path:
    """The rows of a state as `block,zcta`, kept under raw/ like any other download."""
    work, client, record = shop.work, shop.client, source.record()
    path = work.dir("raw", source.id) / "data.csv"
    before = read_state(record, work)
    known = before["files"][0] if before and path.is_file() else {}
    if known and (known["url"] != source.url or known["sha256"] != _digest(path)):
        known = {}
    conditions = {"Range": "bytes=0-4095"}
    if known.get("etag"):
        conditions["If-None-Match"] = known["etag"]
    elif known.get("last_modified"):
        conditions["If-Modified-Since"] = known["last_modified"]
    response = client.send("GET", source.url, conditions)
    try:
        now, status = _validators(response), response.status
        if status == 206:
            if not response.headers.get("content-range", "").startswith("bytes 0-"):
                raise PipelineError(f"{source.id}: expected the start of the file")
            header = _header(response.body.readline(4096), source)
    finally:
        response.close()
    client.pause()
    if status == 304 and known:
        write_state(record, work, before | {"checked": today()})
        shop.report.add("unchanged")
        shop.used.append((source, known["sha256"], before["retrieved"]))
        return path
    if status != 206 or not now["bytes"]:
        raise PipelineError(f"{_host(source.url)} does not answer range requests: {status}")

    if not now["etag"] and not now["last_modified"]:
        raise PipelineError(f"{source.id}: no date or ETag to check between requests")

    def read(start: int, stop: int) -> bytes:
        return _range(client, source.url, start, min(stop, now["bytes"]), now)

    def near(beyond: Callable[[str], bool]) -> tuple[int, int]:
        """Two offsets, with the first line that is `beyond` starting between them."""
        low, high = 0, now["bytes"]
        while high - low > NEAR:
            middle = (low + high) // 2
            lines = read(middle, middle + 4096).split(b"\n")
            if len(lines) < 3 or beyond(_cells(lines[1], header, source)[0]):
                high = middle
            else:
                low = middle
        return low, high

    found: dict[str, str] = {}
    for first, last in _runs(wanted, every):
        start, stop = (
            near(lambda z, f=first: z >= f)[0],
            near(lambda z, e=last: z > e)[1],
        )
        # A line that is not `beyond` may cross `stop`, and the one after it is.
        stop = min(stop + 4096, now["bytes"])
        pieces = (read(at, min(at + PIECE, stop)) for at in range(start, stop, PIECE))
        lines = _whole_lines(pieces, stop == now["bytes"])
        next(lines, None)  # the header, or the rest of a line
        for b, z in _checked_lines(lines, header, state, source):
            if found.setdefault(b, z) != z:
                raise PipelineError("zcta: conflicting assignment")
    if set(found.values()) != wanted:
        raise PipelineError(f"{source.id}: its ZCTAs are not those of the tract file")
    temporary = path.with_suffix(".tmp")
    _write_csv(temporary, ("block", "zcta"), sorted(found.items()))
    os.replace(temporary, path)
    entry = {"part": None, "url": source.url, "path": path.name, **now}
    entry["sha256"] = _digest(path)
    state_now = {
        "id": source.id,
        "retrieved": today(),
        "checked": today(),
        "files": [entry],
    }
    write_state(record, work, state_now)
    shop.report.add("downloaded")
    shop.used.append((source, entry["sha256"], today()))
    return path


def _range(client: Client, url: str, start: int, stop: int, whole: dict[str, Any]) -> bytes:
    """Bytes of the same version of a file as `whole`. A body that was cut is asked for anew."""
    for attempt in range(client.retries + 1):
        response = client.send("GET", url, {"Range": f"bytes={start}-{stop - 1}"})
        try:
            if response.status != 206 or _validators(response) != whole:
                raise PipelineError(f"{_host(url)}: the file changed while it was read")
            if (
                response.headers.get("content-range")
                != f"bytes {start}-{stop - 1}/{whole['bytes']}"
            ):
                raise PipelineError(f"{_host(url)}: the server sent another range")
            body = response.body.read(stop - start + 1)
        except (OSError, http.client.HTTPException):
            body = b""
        finally:
            response.close()
        client.pause()
        if len(body) == stop - start:
            return body
        client.backoff(attempt)
    raise PipelineError(f"{_host(url)}: the download did not finish: run areas again")


def _runs(wanted: set[str], every: list[str]) -> Iterator[tuple[str, str]]:
    """The first and last of each run of `wanted` codes in the sorted list of all."""
    at = [i for i, code in enumerate(every) if code in wanted]
    if at:
        cuts = [i for i in range(1, len(at)) if at[i] - at[i - 1] > GAP]
        for a, b in zip([0, *cuts], [*cuts, len(at)], strict=True):
            yield every[at[a]], every[at[b - 1]]


def _whole_lines(pieces: Iterable[bytes], ends: bool) -> Iterator[bytes]:
    rest = b""
    for piece in pieces:
        *lines, rest = (rest + piece).split(b"\n")
        yield from lines
    if ends and rest:
        yield rest


def _header(line: bytes, source: Source) -> tuple[int, int, int]:
    """Where the ZCTA and the block are in a line, and how many cells it has."""
    names = line.decode("utf-8-sig").strip().split("|")
    try:
        return (
            names.index("GEOID_ZCTA5_20"),
            names.index("GEOID_TABBLOCK_20"),
            len(names),
        )
    except ValueError:
        raise PipelineError(f"{source.id}: no columns for the ZCTA and the block") from None


def _cells(line: bytes, header: tuple[int, int, int], source: Source) -> tuple[str, str]:
    cells = line.rstrip(b"\r\n").split(b"|")
    if len(cells) != header[2]:
        raise PipelineError(f"{source.id}: a line with {len(cells)} cells for {header[2]}")
    return cells[header[0]].decode("ascii"), cells[header[1]].decode("ascii")


def _checked_lines(lines, header, state: str, source: Source) -> Iterator[tuple[str, str]]:
    """(block, ZCTA) of the blocks of a state. The order of the file is what `_cut` relies on."""
    before = ""
    for line in lines:
        if not line.strip():
            continue
        zcta, block = _cells(line, header, source)
        if zcta < before:
            raise PipelineError(f"{source.id} is not sorted by ZCTA")
        before = zcta
        if zcta and block.startswith(state):
            yield block, zcta


# --- Canada --------------------------------------------------------------------------------


def _ca(region: str, shop: Shop) -> Region:
    if region not in PROVINCES:
        raise PipelineError(f"{region} is not a province or territory of Canada")
    code = PROVINCES[region]

    def source(id: str, name: str, layer: int, spatial: bool = True) -> Source:
        return Source(
            f"ca-statcan-{id}-{region}",
            f"Statistics Canada, 2021 {name} digital boundary file",
            "statcan",
            f"{STATCAN}/{layer}",
            "esri-json",
            "EPSG:3347" if spatial else None,
            f"PRUID = '{code}'",
        )

    provinces = source("province", "province", 0, False)
    divisions = source("cd", "census division", 4, False)
    found = Region(Path(), BLOCKS["ca"][0])
    for r in shop.rows(provinces):
        found.name("ca", "province", r["PRUID"], r["PRNAME"])
    for r in shop.rows(divisions):
        found.name("ca", "cd", r["CDUID"], r["CDNAME"])
    subdivisions = shop.layer(source("csd", "census subdivision", 9))
    tracts = source("ct", "census tract", 11)
    within = {"csd": (subdivisions, "CSDUID")}
    if shop.count(tracts):
        within["ct"] = (shop.layer(tracts), "CTUID")
    else:
        shop.report.warn(f"{region} has no census tract: null for every parcel")
    found.blocks = shop.layer(source("db", "dissemination block", 13))
    codes, points = _points(found.blocks, found.column)
    # Blocks nest in both, so one point of a block tells where all of it lies.
    for kind, (path, name) in within.items():
        found.tables[kind] = {
            b: c for b, c in zip(codes, _locate(path, name, points), strict=True) if c
        }
    wrong = sum(found.tables["csd"].get(b, "")[:4] != b[:4] for b in codes)
    if wrong:
        raise PipelineError(f"{wrong} blocks are not in a census subdivision of their division")
    for batch in Batches(subdivisions):
        for c, name in zip(
            batch["CSDUID"].to_pylist(), batch["CSDNAME"].to_pylist(), strict=True
        ):
            found.name("ca", "csd", c, name)
    found.layers["fsa"] = (
        shop.layer(source("fsa", "forward sortation area", 14)),
        "CFSAUID",
    )
    return found


def _points(path: Path, name: str) -> tuple[list[str], np.ndarray]:
    codes, points = [], []
    for batch in Batches(path):
        shapes = geo.read_wkb(batch[GEOMETRY].to_pylist())
        codes += batch[name].to_pylist()
        points.append(shapely.point_on_surface(shapes))
    return codes, np.concatenate(points)


def _locate(path: Path, name: str, points: np.ndarray) -> list[str | None]:
    codes, shapes = [], []
    for batch in Batches(path):
        codes += batch[name].to_pylist()
        shapes.append(geo.read_wkb(batch[GEOMETRY].to_pylist()))
    order = np.argsort(codes)
    tree = shapely.STRtree(np.concatenate(shapes)[order])
    return locate(tree, np.array(codes, dtype=object)[order], points)


# --- Great Britain -------------------------------------------------------------------------


def _gb(region: str, shop: Shop) -> Region:
    if region == "nir":
        raise PipelineError("output areas are of Great Britain: there is no layer for nir")
    letter = {"eng": "E", "wls": "W", "sct": "S"}[region]

    def ons(id, name, url, column=None, spatial=False) -> Source:
        where = f"{column} LIKE '{letter}%'" if column else None
        return Source(
            f"gb-ons-{id}" + (f"-{region}" if column else ""),
            f"Office for National Statistics, {name}",
            "ons-boundary" if spatial else "ons-lookup",
            f"{ONS}/{url}",
            "esri-json",
            "EPSG:27700" if spatial else None,
            where,
        )

    column = BLOCKS["gb"][0]
    tables: dict[str, dict[str, str]] = {k: {} for k in ("lad", "msoa", "lsoa")}
    found = Region(Path(), column)
    if region == "sct":
        boundaries = Source(
            "gb-nrs-oa",
            "National Records of Scotland, 2022 output areas, extent of the realm",
            "nrs-boundary",
            f"{NRS}/xyvbbitq/output-area-2022-eor.zip",
            "shapefile",
            "EPSG:27700",
        )
        lookup = Source(
            "gb-nrs-zones",
            "National Records of Scotland, output area to data zone and intermediate zone 2022",
            "nrs-lookup",
            f"{NRS}/iz3evrqt/oa22_dz22_iz22.zip",
            "csv",
        )
        for r in shop.text(lookup, ("OA22", "DZ22", "IZ22"), "OA22_DZ22_IZ22.csv"):
            if r["OA22"] in tables["lsoa"]:
                raise PipelineError("repeated Scottish output area in the zone lookup")
            tables["lsoa"][r["OA22"]], tables["msoa"][r["OA22"]] = r["DZ22"], r["IZ22"]
        for kind, part in (("lsoa", "DZ22"), ("msoa", "IZ22")):
            for r in shop.text(lookup, (part, f"{part}Name"), f"{part}_Lookup.csv"):
                found.name("gb", kind, r[part], r[f"{part}Name"])
        found.blocks, found.column = shop.layer(boundaries), "code"
        for batch in Batches(found.blocks):
            pairs = zip(batch["code"].to_pylist(), batch["council"].to_pylist(), strict=True)
            tables["lad"].update(pairs)
    else:
        lookup = ons(
            "oa-lsoa-msoa",
            "output area to LSOA and MSOA lookup, December 2021",
            "OA_LSOA_MSOA_EW_DEC_2021_LU_v3/FeatureServer/0",
            column,
        )
        for r in shop.rows(lookup):
            if r[column] in tables["lsoa"]:
                raise PipelineError("repeated output area in the ONS lookup")
            tables["lsoa"][r[column]] = r["LSOA21CD"]
            tables["msoa"][r[column]] = r["MSOA21CD"]
            found.name("gb", "lsoa", r["LSOA21CD"], r["LSOA21NM"])
            found.name("gb", "msoa", r["MSOA21CD"], r["MSOA21NM"])
        lookup = ons(
            "oa-lad",
            "output area to local authority district lookup, April 2023",
            "OA21_LAD23_EW_LU/FeatureServer/0",
            column,
        )
        tables["lad"] = _assign(((r[column], r["LAD23CD"]) for r in shop.rows(lookup)), "lad")
        found.blocks = shop.layer(
            ons(
                "oa",
                "Output Areas (December 2021) Boundaries EW BFE (V9)",
                "OA_2021_EW_BFE_V9_RUC/FeatureServer/3",
                column,
                spatial=True,
            )
        )
    found.expected = set(tables["lad"])
    if any(set(table) != found.expected for table in tables.values()):
        raise PipelineError("the local authority and zone lookups disagree on output areas")
    countries, regions = {}, {}
    lookup = ons(
        "lad-country",
        "local authority district to country lookup, April 2023",
        "LAD23_CTRY23_UK_LU_v1/FeatureServer/0",
    )
    for r in shop.rows(lookup):
        if (r["LAD23CD"] or "").startswith(letter):
            countries[r["LAD23CD"]] = r["CTRY23CD"]
            found.name("gb", "lad", r["LAD23CD"], r["LAD23NM"])
            found.name("gb", "country", r["CTRY23CD"], r["CTRY23NM"])
    if region == "eng":
        lookup = ons(
            "lad-region",
            "local authority district to region lookup, April 2023",
            "LAD23_RGN23_EN_LU/FeatureServer/0",
        )
        for r in shop.rows(lookup):
            regions[r["LAD23CD"]] = r["RGN23CD"]
            found.name("gb", "region", r["RGN23CD"], r["RGN23NM"])
    for name, by in (("country", countries), ("region", regions)):
        unknown = set(tables["lad"].values()) - set(by)
        if unknown and (name == "country" or region == "eng"):
            raise PipelineError(f"no {name} for the local authorities {sorted(unknown)[:3]}")
        if by:
            found.tables[name] = {oa: by[lad] for oa, lad in tables["lad"].items()}
    found.tables |= tables
    wards = ons(
        "ward",
        "Wards (May 2023) Boundaries UK BFE",
        "WD_MAY_2023_UK_BFE/FeatureServer/0",
        "WD23CD",
        spatial=True,
    )
    found.layers["ward"] = (shop.layer(wards), "WD23CD")
    for batch in Batches(found.layers["ward"][0]):
        for c, name in zip(
            batch["WD23CD"].to_pylist(), batch["WD23NM"].to_pylist(), strict=True
        ):
            found.name("gb", "ward", c, name)
    shop.report.warn(
        "postcode_district needs the address points inside each parcel: null for every parcel"
    )
    return found


# --- writing -------------------------------------------------------------------------------


def write_layer(
    con, source: Path, name: str, target: Path, area: str, credits: list[dict]
) -> list[str]:
    """A converted layer as GeoParquet with its code, its box and its polygon, along a Hilbert
    curve. Returns the codes. Blocks of a Scottish layer get the field name of the others."""
    country, kind = area.split()
    pattern = re.compile(next(a["pattern"] for a in schema.areas(country) if a["kind"] == kind))
    field = BLOCKS[country][0] if target.stem == "blocks" else name
    box = pa.struct([(c, pa.float64()) for c in geo.CORNERS])
    fields = pa.schema([(field, pa.string()), ("bbox", box), ("geometry", pa.binary())])
    raw = source.with_suffix(".unsorted.parquet")
    codes: list[str] = []
    kinds: set[int] = set()
    extent = np.array([np.inf, np.inf, -np.inf, -np.inf])
    with pq.ParquetWriter(raw, fields, compression="zstd", compression_level=1) as out:
        for batch in Batches(source):
            values = [schema.source_text(v) or "" for v in batch[name].to_pylist()]
            bad = [v for v in values if not pattern.fullmatch(v)]
            if bad:
                raise PipelineError(f"invalid {kind} code in boundary layer")
            shapes = shapely.force_2d(geo.read_wkb(batch[GEOMETRY].to_pylist()))
            if (shapely.is_missing(shapes) | shapely.is_empty(shapes)).any():
                raise PipelineError(f"a {kind} has no polygon")
            if not np.isin(shapely.get_type_id(shapes), (3, 6)).all():
                raise PipelineError(f"a {kind} is not a polygon")
            single = shapely.get_num_geometries(shapes) == 1
            shapes[single] = shapely.get_geometry(shapes[single], 0)
            shapes = shapely.orient_polygons(shapes)
            kinds.update(shapely.get_type_id(shapes).tolist())
            bounds = shapely.bounds(shapes)
            if not np.isfinite(bounds).all() or (np.abs(bounds) > [180, 90, 180, 90]).any():
                raise PipelineError(f"a {kind} is outside WGS 84")
            extent[:2] = np.minimum(extent[:2], bounds[:, :2].min(axis=0))
            extent[2:] = np.maximum(extent[2:], bounds[:, 2:].max(axis=0))
            boxes = pa.StructArray.from_arrays(
                [pa.array(v) for v in bounds.T], fields=list(box)
            )
            out.write_table(pa.table([values, boxes, geo.to_wkb(shapes)], schema=fields))
            codes += values

    if not codes:
        raise PipelineError(f"empty {kind} layer")

    def curve(x, y):
        return pa.array(geo.hilbert(x.to_numpy(), y.to_numpy(), extent))

    con.create_function("area_curve", curve, ["DOUBLE", "DOUBLE"], "BIGINT", type="arrow")
    try:
        reader = con.sql(
            f"""SELECT {sql_name(field)}, bbox, geometry FROM read_parquet({sql_text(raw)})
            ORDER BY area_curve((bbox.xmin + bbox.xmax) / 2, (bbox.ymin + bbox.ymax) / 2),
                {sql_name(field)}"""
        ).to_arrow_reader(ROWS)
        with pq.ParquetWriter(target, fields, compression="zstd") as out:
            for table in groups(reader, fields, ROWS):
                out.write_table(table, row_group_size=ROWS)
            about = geoparquet(kinds, extent.tolist())
            out.add_key_value_metadata(
                {b"geo": json.dumps(about).encode(), **boundary.metadata(credits)}
            )
    finally:
        con.remove_function("area_curve")
    raw.unlink()
    source.unlink()
    return codes


def _write_tables(country, codes, found: Region, made: Path, report: Report) -> None:
    """assign.csv, one row for each block of the layer, and names.csv."""
    kinds = {a["kind"]: a for a in schema.areas(country)}
    for kind, table in found.tables.items():
        pattern = re.compile(kinds[kind]["pattern"])
        if any(not isinstance(c, str) or not pattern.fullmatch(c) for c in set(table.values())):
            raise PipelineError(f"invalid {kind} code in assignment")
        strangers = len(table.keys() - set(codes))
        if strangers:
            # Files of two vintages would give wrong codes without a word.
            raise PipelineError(f"{kind}: {strangers} blocks of the table are not in the layer")
        report.add(f"blocksWithout_{kind}", len(codes) - len(table))
    _write_csv(
        made / "assign.csv",
        ("block", *found.tables),
        ([b, *(t.get(b, "") for t in found.tables.values())] for b in sorted(codes)),
    )
    for area in found.names:
        try:
            kind = schema.parse_area(area)[0]["kind"]
        except ValueError:
            raise PipelineError("invalid code in area names") from None
        report.add(f"names_{kind}")
    for kind, table in found.tables.items():
        nameless = {c for c in table.values() if f"{country}/{kind}/{c}" not in found.names}
        if nameless and kind != "ct":
            report.warn(f"{kind}: {len(nameless)} codes have no name")
    _write_csv(made / "names.csv", ("area", "name"), sorted(found.names.items()))


def _write_sources(country: str, region: str, shop: Shop, made: Path) -> list[dict]:
    """Who the files are from. The first six members are those of a credit in stores.json."""
    sources = {}
    for source, digest, retrieved in shop.used:
        terms = boundary.TERMS[source.terms]
        sources[source.id] = {
            **boundary.credit(source.id, retrieved),
            "name": source.name,
            "license": terms.name,
            "url": source.url,
            "sha256": digest,
        }
    document = {"country": country, "region": region}
    write_json(
        made / "sources.json",
        document | {"sources": [sources[k] for k in sorted(sources)]},
    )
    return [boundary.credit(k, sources[k]["retrieved"]) for k in sorted(sources)]


def _join_names(work: Work, out: Path, new: Path) -> Path:
    """The names of every region in this work directory as one file: `release` takes one, and
    the ZCTAs of two states may be the same."""
    names: dict[str, str] = {}
    paths = set(work.path("areas").glob("*/*/names.csv")) - {out / "names.csv"}
    for path in sorted(paths | {new}):
        with open(path, encoding="utf-8", newline="") as f:
            for row in csv.DictReader(f):
                if names.setdefault(row["area"], row["name"]) != row["name"]:
                    raise PipelineError("conflicting area names across regions")
    temporary = new.parent.parent / "area-names.tmp"
    _write_csv(temporary, ("area", "name"), sorted(names.items()))
    return temporary


def _write_csv(path: Path, header: Iterable[str], rows: Iterable[Iterable[str]]) -> None:
    with open(path, "w", encoding="utf-8", newline="") as f:
        out = csv.writer(f, lineterminator="\n")
        out.writerow(header)
        out.writerows(rows)
