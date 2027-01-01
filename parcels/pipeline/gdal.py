"""GDAL goes first: any source format into one GeoPackage, in WGS 84 and without curves.

GeoPackage and not FlatGeobuf: the plan's milestone 0 read corrupt batches back from
FlatGeobuf. Reading the GeoPackage as Arrow keeps a state out of memory.
"""

from __future__ import annotations

import csv
import functools
import json
import re
import shutil
import sqlite3
import subprocess
import zipfile
import zlib
from collections.abc import Iterator
from contextlib import closing
from dataclasses import dataclass
from pathlib import Path

import pyarrow as pa
import pyarrow.parquet as pq
import pyogrio

from . import encoding
from .record import Record
from .work import PipelineError, Report

LAYER, FID, GEOMETRY = "data", "__fid", "__geom"
BATCH_ROWS = 65_536
SUFFIXES = {
    "fgdb": (".gdb",),
    "gpkg": (".gpkg",),
    "shapefile": (".shp", ".dbf"),
    "geojson": (".geojson", ".geojsonl", ".json"),
    "flatgeobuf": (".fgb",),
    "geoparquet": (".parquet", ".geoparquet"),
    "gml": (".gml", ".xml"),
    "csv": (".csv", ".txt", ".tsv"),
}
#: The GDAL drivers that may open each format. GDAL otherwise picks one by the content of a
#: file, and an upstream server decides the content: some drivers (VRT) read other files.
DRIVERS = {
    "fgdb": ("OpenFileGDB",),
    "gpkg": ("GPKG",),
    "shapefile": ("ESRI Shapefile",),
    "geojson": ("GeoJSON", "GeoJSONSeq"),
    "flatgeobuf": ("FlatGeobuf",),
    "geoparquet": ("GPKG",),  # the copy of _from_geoparquet
    "gml": ("GML",),
    "csv": ("CSV",),
    "esri-json": ("ESRIJSON",),
}
ANY_LAYER = tuple(dict.fromkeys(d for drivers in DRIVERS.values() for d in drivers))
VIRTUAL = re.compile(r"\s*CREATE(?>\s|/\*.*?\*/|--[^\n]*\n)+VIRTUAL\b", re.IGNORECASE | re.DOTALL)
INDEX = re.compile(r'CREATE VIRTUAL TABLE ("[^"]*"|\w+) USING (rtree|fts\d)\s*\(', re.IGNORECASE)


GML_OPTIONS = ["DOWNLOAD_SCHEMA=NO", "USE_SCHEMA_IMPORT=NO"]


def _isolated_gml(source: Path, directory: Path) -> Path:
    """Do not let adjacent schemas and .gfs files control the GML driver."""
    directory.mkdir()
    return shutil.copyfile(source, directory / source.name)


def _headed(source: Path, header: list[str], directory: Path) -> Path:
    """Prepend headers without loading, re-quoting or type-converting the rows."""
    directory.mkdir()
    file = directory / (source.stem + ".csv")
    with file.open("w", encoding="utf-8", newline="") as out:
        csv.writer(out).writerow(header)
    with file.open("ab") as out, source.open("rb") as data:
        if data.read(3) != b"\xef\xbb\xbf":
            data.seek(0)
        shutil.copyfileobj(data, out)
    return file


def to_geopackage(
    record: Record,
    source: Path,
    scratch: Path,
    name: str,
    report: Report,
    part: str | None = None,
) -> Path:
    """Convert one downloaded file (or a directory of ArcGIS pages) of `record`, that of
    the jurisdiction `part` when the source has parts.

    Curves become lines, coordinates WGS 84 longitude and latitude, and rows keep the
    order of the source. Every row that GDAL could not carry over is counted.
    """
    out = scratch / f"{name}.gpkg"
    access = record.access
    spatial = record.joins is None
    srs = record.srs(part) if spatial else None
    where = access.get("where")
    options: list[str] = []
    marked = False
    if access["format"] == "esri-json":
        files = sorted(source.glob("page-*.json"))
        if not files:
            raise PipelineError(f"{record.id}: {source} holds no pages: run fetch")
        expected = 0
        for page in files:
            given = json.loads(page.read_text("utf-8"))
            expected += len(given["features"])
            own = given.get("spatialReference") or {}
            code = own.get("latestWkid") or own.get("wkid")
            if srs and code:
                authority = "ESRI" if int(code) >= 37000 else "EPSG"
                _compare_srs(record, page.name, f"{authority}:{code}", srs)
        for i, page in enumerate(files):
            _ogr2ogr(f"ESRIJSON:{page}", None, out, record, srs, None, [], i > 0, report)
    else:
        dataset: str | Path = _dataset(source, access, scratch / f"{name}-zip")
        layer = record.layer
        if access["format"] == "geoparquet":
            dataset = _from_geoparquet(dataset, record, srs, scratch / f"{name}-copy.gpkg", report)
            layer = LAYER
        elif access["format"] == "gml":
            dataset = _isolated_gml(Path(dataset), scratch / f"{name}-gml")
            options = GML_OPTIONS
        elif access["format"] == "csv":
            if access.get("encoding", "utf-8") != "utf-8":
                dataset = encoding.csv_as_utf8(
                    Path(dataset), access["encoding"], scratch / f"{name}-utf8"
                )
            # Text stays text: a leading zero is part of a parcel number.
            options = ["AUTODETECT_TYPE=NO", "EMPTY_STRING_AS_NULL=YES"]
            if "header" in access:
                dataset = _headed(Path(dataset), access["header"], scratch / f"{name}-headed")
                options.append("HEADERS=YES")
            geometry = access.get("geometry", {})
            if "wkt" in geometry:
                options.append(f"GEOM_POSSIBLE_NAMES={geometry['wkt']}")
            elif geometry:
                options.append(f"X_POSSIBLE_NAMES={geometry['x']}")
                options.append(f"Y_POSSIBLE_NAMES={geometry['y']}")
            dataset = f"CSV:{dataset}"
        elif access["format"] == "shapefile":
            found = _shapefile(Path(dataset), layer)
            dataset, name_of, marked = encoding.shapefile(
                found,
                access.get("encoding"),
                _named_encoding(record, found),
                scratch / f"{name}-marked",
            )
            options = [f"ENCODING={name_of}"]
        layer, expected = _layer(record, str(dataset), layer, where, options, srs)
        _ogr2ogr(str(dataset), layer, out, record, srs, where, options, False, report)
        if marked:
            encoding.restore(out, LAYER)
    got = pyogrio.read_info(out, layer=LAYER, force_feature_count=True)["features"]
    if expected and not got:
        raise PipelineError(f"{record.id}: GDAL could not read a single row")
    if not expected:
        report.warn(f"{record.id}: no rows" + (" under access.where" if where else ""))
    if expected < 0:
        expected = got
        report.warn(f"{record.id}: GDAL cannot count the source, so a lost row would not show")
    if got > expected:
        raise PipelineError(f"{record.id}: GDAL wrote {got} rows from {expected}")
    report.add("features" if spatial else "tableRows", expected)
    report.add("unreadable", expected - got)
    if got < expected:
        report.warn(f"{record.id}: GDAL could not convert {expected - got} rows")
    return out


def convert_layer(source: Path, out: Path, layer: str | None = None) -> Path:
    """A boundary layer (blocks, wards) in WGS 84, with a spatial index."""
    dataset = _dataset(source, {"format": None}, out.with_suffix(".zip-contents"))
    gml = dataset.suffix.lower() in SUFFIXES["gml"]
    if gml:
        dataset = _isolated_gml(dataset, out.with_suffix(".gml-contents"))
    allowed = _only(DRIVERS["gml"] if gml else tuple(d for d in ANY_LAYER if d != "GML"))
    if gml:
        allowed += [x for o in GML_OPTIONS for x in ("-oo", o)]
    command = ["ogr2ogr", *allowed, "-f", "GPKG", str(out), str(dataset), "-nln", LAYER]
    command += ["-t_srs", "EPSG:4326", "-dim", "XY", "-nlt", "CONVERT_TO_LINEAR"]
    command += ["-nlt", "PROMOTE_TO_MULTI", "-unsetFid", "-lco", f"FID={FID}"]
    command += ["-lco", f"GEOMETRY_NAME={GEOMETRY}", "-gt", "65536"]
    done = _run(command + ([layer] if layer else []))
    if done.returncode:
        raise PipelineError(f"{source}: ogr2ogr failed: {_quiet(done.stderr)}")
    return out


@dataclass
class Batches:
    """The converted rows, streamed as Arrow record batches."""

    path: Path

    def fields(self) -> list[str]:
        return list(pyogrio.read_info(self.path, layer=LAYER)["fields"])

    def __iter__(self) -> Iterator[pa.RecordBatch]:
        with pyogrio.open_arrow(
            self.path, layer=LAYER, batch_size=BATCH_ROWS, use_pyarrow=True, return_fids=True
        ) as (_, reader):
            yield from (b for b in reader if b.num_rows)


def _run(command: list[str]) -> subprocess.CompletedProcess:
    if command[0] in ("ogr2ogr", "ogrinfo"):
        command = [command[0], "--config", "GML_SKIP_RESOLVE_ELEMS", "ALL", *command[1:]]
    try:
        return subprocess.run(
            command, capture_output=True, text=True, errors="replace", check=False
        )
    except FileNotFoundError:
        raise PipelineError(f"{command[0]} is not on PATH: install GDAL 3.8 or newer") from None


def _only(drivers: tuple[str, ...]) -> list[str]:
    return [x for d in drivers for x in ("-if", d)]


def _quiet(stderr: str) -> str:
    """The first lines of GDAL's complaint, without the values it quotes: a report may be
    published, and a quoted value may be a person's name."""
    lines = dict.fromkeys(re.sub(r"(['\"`]).*\1", "'...'", s) for s in stderr.splitlines() if s)
    return " | ".join(list(lines)[:3])


def _ogr2ogr(dataset, layer, out, record, srs, where, options, append, report) -> None:
    command = ["ogr2ogr", *_only(DRIVERS[record.access["format"]])]
    command += ["-f", "GPKG", str(out), dataset]
    command += [layer] if layer else []
    command += ["-nln", LAYER, "-unsetFid", "-gt", "65536"]
    command += ["--config", "OGR_SQLITE_SYNCHRONOUS", "OFF"]
    for option in options:
        command += ["-oo", option]
    if append:
        command.append("-append")
    else:
        command += ["-lco", f"FID={FID}"]
        if srs:
            command += ["-lco", f"GEOMETRY_NAME={GEOMETRY}", "-lco", "SPATIAL_INDEX=NO"]
    if srs:
        command += ["-s_srs", srs, "-t_srs", "EPSG:4326"]
        command += ["-dim", "XY", "-nlt", "CONVERT_TO_LINEAR"]
    else:
        command += ["-nlt", "NONE"]
    if where:
        command += ["-where", where]
    done = _run(command)
    if done.returncode and not append:
        # One row that cannot be reprojected stops the fast run. The slow one passes it
        # over, and the caller counts what is missing.
        report.warn(f"{record.id}: ogr2ogr stopped and ran again row by row")
        out.unlink(missing_ok=True)
        done = _run(command + ["-skipfailures"])
    if done.returncode:
        raise PipelineError(f"{record.id}: ogr2ogr failed: {_quiet(done.stderr)}")
    if done.stderr.strip():
        report.warn(f"{record.id}: GDAL: {_quiet(done.stderr)}")


def _layer(record, dataset, layer, where, options, srs=None) -> tuple[str, int]:
    """The layer to read and its number of rows under `where`."""
    extra = _only(DRIVERS[record.access["format"]])
    extra += [x for o in options for x in ("-oo", o)]
    if layer is None:
        done = _run(["ogrinfo", "-json", "-so", *extra, dataset])
        if done.returncode:
            raise PipelineError(f"{record.id}: GDAL cannot open it: {_quiet(done.stderr)}")
        names = [x["name"] for x in json.loads(done.stdout)["layers"]]
        if len(names) != 1:
            raise PipelineError(f"{record.id}: set access.layer to one of {', '.join(names)}")
        layer = names[0]
    command = ["ogrinfo", "-json", "-so", *extra, dataset, layer]
    done = _run(command + (["-where", where] if where else []))
    try:
        found = json.loads(done.stdout)["layers"][0]
        count = int(found["featureCount"])
    except (ValueError, LookupError):
        raise PipelineError(f"{record.id}: layer {layer}: {_quiet(done.stderr)}") from None
    if where:
        # A filter that fails can look like a layer without rows, and the names that a table
        # withholds would go with its rows.
        if done.returncode or count < 0 or "ERROR" in done.stderr:
            raise PipelineError(f"{record.id}: access.where fails: {_quiet(done.stderr)}")
        columns = [*found.get("fields", ()), *found.get("geometryFields", ())]
        names = {c["name"].lower() for c in columns} | {found.get("fidColumnName", "").lower()}
        names.add("fid")
        # SQLite takes a quoted name that no column has for a text.
        for name in re.findall(r'"([^"]+)"', re.sub(r"'[^']*'", "", where)):
            if name.lower() not in names and not name.lower().startswith("ogr_"):
                raise PipelineError(f"{record.id}: access.where: no field {name}")
    if srs:
        for geometry in found.get("geometryFields", ()):
            own = (geometry.get("coordinateSystem") or {}).get("wkt")
            _compare_srs(record, f"layer {layer}", own, srs)
    return layer, count


def _compare_srs(record: Record, where: str, own: str | None, srs: str) -> None:
    """The coordinate system that a file names for itself must be that of the record: a wrong
    one moves every parcel, and no later stage can tell. `own` is None for a file that names
    none, such as a shapefile without a .prj file."""
    if not own:
        return
    found, wanted = _srs(own), _srs(srs)
    if found[1] is not None and found[1] == wanted[1]:
        return
    raise PipelineError(
        f"{record.id}: {where} says its coordinates are in {found[0]}, and the record says "
        f"{srs}, {wanted[0]}"
    )


#: What the name of a datum says about its realisation: PROJ's short form gives all of these
#: the same numbers, and they differ by a metre or two.
DATUMS = (
    (re.compile(r"HARN|High Accuracy", re.IGNORECASE), "NAD83(HARN)"),
    (re.compile(r"2011"), "NAD83(2011)"),
    (re.compile(r"NSRS ?2007|National Spatial Reference System 2007", re.IGNORECASE), "NAD83(NSRS2007)"),
    (re.compile(r"CSRS|Canadian Spatial", re.IGNORECASE), "NAD83(CSRS)"),
    (re.compile(r"North.American.(Datum.)?1983|^NAD_?83$", re.IGNORECASE), "NAD83"),
    (re.compile(r"North.American.(Datum.)?1927|^NAD_?27$", re.IGNORECASE), "NAD27"),
    (re.compile(r"World Geodetic System 1984|WGS.?(19)?84", re.IGNORECASE), "WGS84"),
)


@functools.cache
def _srs(text: str) -> tuple[str, dict | None]:
    """A coordinate system: its name, and what two descriptions of the same one share. The
    second is None when PROJ has no short form for it."""
    # gdalsrsinfo also accepts paths. Never let a downloaded CRS select a file or URL.
    if not isinstance(text, str) or not re.match(
        r"^(?:(?:ESRI|EPSG):[0-9]+$|OGC:CRS84$|[A-Z][A-Z0-9_]*\s*\[|\{)", text
    ):
        raise PipelineError("unsupported coordinate system declaration")
    done = _run(["gdalsrsinfo", "--single-line", "-o", "projjson", text])
    short = _run(["gdalsrsinfo", "-o", "proj4", text])
    try:
        full = json.loads(done.stdout)
    except ValueError:
        raise PipelineError("GDAL does not know the coordinate system") from None
    full = full.get("source_crs", full)
    flat = next(
        (c for c in full.get("components", ()) if "vertical" not in c["type"].lower()), full
    )
    base = flat.get("base_crs", flat)
    name = (base.get("datum") or base.get("datum_ensemble") or {}).get("name", "")
    label = str(full.get("name"))
    if code := full.get("id"):
        label += f" ({code['authority']}:{code['code']})"
    parts = dict(x.lstrip("+").partition("=")[::2] for x in short.stdout.split())
    if not parts:
        return label, None
    datum = next((d for rule, d in DATUMS if rule.search(name)), name)
    for other in ("no_defs", "wktext", "towgs84", "nadgrids", "type", "datum", "ellps", "vunits"):
        parts.pop(other, None)
    numbers = {k: _number(v) for k, v in parts.items()}
    if "lat_2" in numbers:  # two standard parallels have no order
        numbers["lat_1"], numbers["lat_2"] = sorted(
            (numbers.get("lat_1", 0), numbers["lat_2"]), key=str
        )
    return label, {"datum": datum, **{k: v for k, v in numbers.items() if v != 0}}


def _number(text: str) -> float | str:
    """A parameter without the digits in which two writers of one number differ."""
    try:
        return float(f"{float(text):.9g}")
    except ValueError:
        return text


def _dataset(source: Path, access: dict, into: Path) -> Path:
    """The file GDAL opens, looked at before GDAL does."""
    found = _unpacked(source, access, into)
    if found.is_file():
        _refuse_virtual_tables(found)
    return found


def _shapefile(found: Path, layer: str | None) -> Path:
    """The .shp, or the .dbf of a table, when `found` is the directory it lies in."""
    if not found.is_dir():
        return found
    for suffix in (".shp", ".dbf"):
        files = [p for p in sorted(found.iterdir()) if p.suffix.lower() == suffix]
        if layer:
            files = [p for p in files if p.stem == layer]
        if len(files) == 1:
            return files[0]
    raise PipelineError(f"{found.name} does not hold one shapefile")


def _named_encoding(record: Record, dataset: str | Path) -> str:
    """The encoding that the .cpg file or the header of a shapefile names, or nothing."""
    done = _run(["ogrinfo", "-json", "-so", *_only(DRIVERS["shapefile"]), str(dataset)])
    try:
        layer = json.loads(done.stdout)["layers"][0]
    except (ValueError, LookupError):
        raise PipelineError(f"{record.id}: GDAL cannot open it: {_quiet(done.stderr)}") from None
    found = layer.get("metadata", {}).get("SHAPEFILE", {})
    # GDAL leaves the first empty when it does not know the name.
    names = ("SOURCE_ENCODING", "ENCODING_FROM_CPG", "ENCODING_FROM_LDID")
    return next((found[n] for n in names if found.get(n)), "")


def _refuse_virtual_tables(path: Path) -> None:
    """A virtual table of SpatiaLite in a GeoPackage can read any file of this machine."""
    with open(path, "rb") as f:
        if not f.read(16).startswith(b"SQLite format 3"):
            return
    try:
        with closing(sqlite3.connect(f"{path.resolve().as_uri()}?mode=ro", uri=True)) as con:
            rows = con.execute("SELECT sql FROM sqlite_master WHERE sql IS NOT NULL").fetchall()
    except sqlite3.Error as e:
        raise PipelineError(f"{path.name} cannot be read: {type(e).__name__}") from None
    if any(VIRTUAL.match(sql) and not INDEX.match(sql) for (sql,) in rows):
        raise PipelineError(f"{path.name} holds a virtual table, which may read other files")


def _unpacked(source: Path, access: dict, into: Path) -> Path:
    """A zip archive is unpacked first: reading a geodatabase or a database file through the
    archive is slow."""
    if not source.exists():
        raise PipelineError(f"{source} does not exist")
    if source.is_dir() or not zipfile.is_zipfile(source):
        return source
    try:
        with zipfile.ZipFile(source) as archive:
            archive.extractall(into)
    except (zipfile.BadZipFile, zlib.error, EOFError) as e:
        raise PipelineError(f"{source.name} cannot be unpacked: {type(e).__name__}") from None
    if (into / "a00000001.gdbtable").exists():  # the archive is the geodatabase directory
        return into.rename(into.with_suffix(".gdb"))
    everything = [
        p
        for p in sorted(into.rglob("*"))
        if "__MACOSX" not in p.parts and not p.name.startswith("._")
    ]
    wanted = SUFFIXES.get(access["format"]) or (".gdb", ".gpkg", ".shp", ".geojson", ".gml")
    for suffix in wanted:  # a data.csv goes before a readme.txt
        found = [p for p in everything if p.suffix.lower() == suffix]
        if len(found) > 1 and access.get("layer"):
            found = [p for p in found if p.stem == access["layer"]]
        if found:
            break
    if len(found) != 1:
        raise PipelineError(f"{source.name}: {len(found)} files of the source's format in it")
    return found[0]


def _from_geoparquet(
    source: Path, record: Record, srs: str | None, out: Path, report: Report
) -> Path:
    """A GeoPackage copy of a GeoParquet file: GDAL is often built without that driver."""
    try:
        file = pq.ParquetFile(source)
    except (pa.ArrowException, OSError) as e:
        raise PipelineError(f"{record.id}: not a Parquet file: {type(e).__name__}") from None
    schema = file.schema_arrow
    about, geometry = {}, None
    if record.joins is None:
        try:
            about = json.loads(schema.metadata[b"geo"])
            geometry = about["primary_column"]
        except (KeyError, TypeError, ValueError):
            raise PipelineError(f"{record.id}: no GeoParquet metadata") from None
    keep = [f.name for f in schema if not pa.types.is_nested(f.type)]
    if len(keep) < len(schema.names):
        report.warn(f"{record.id}: nested columns of the GeoParquet file are not read")
    fields = pa.schema([pa.field(n, _plain(schema.field(n).type)) for n in keep])

    def batches():
        for batch in file.iter_batches(65_536, columns=keep):
            yield pa.Table.from_batches([batch]).cast(fields).combine_chunks().to_batches()[0]

    if geometry and srs:
        given = about.get("columns", {}).get(geometry, {})
        # Without a member `crs` a GeoParquet file is in longitude and latitude; null is unknown.
        own = given.get("crs", "OGC:CRS84")
        _compare_srs(record, source.name, json.dumps(own) if isinstance(own, dict) else own, srs)
    options = {"layer": LAYER, "driver": "GPKG", "crs": srs}
    if geometry:
        options |= {"geometry_name": geometry, "geometry_type": "Unknown"}
    reader = pa.RecordBatchReader.from_batches(fields, batches())
    pyogrio.write_arrow(reader, out, **options)
    return out


def _plain(type: pa.DataType) -> pa.DataType:
    if pa.types.is_dictionary(type):
        type = type.value_type
    if pa.types.is_decimal(type):
        return pa.float64()
    return type
