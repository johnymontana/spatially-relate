"""Store: build one prebuilt store for an area of a release.

The stage imports the parcels with `parcel-to-graph` and links neighbours with `geo-enrich`,
through the `relate` program. It writes `<id>.tar.gz` and `<id>.json`, which the stage
`stores` reads. Every count is from the run records of these commands.
"""

from __future__ import annotations

import json
import os
import re
import shutil
import subprocess
import sys
import tarfile
import time
import urllib.error
import urllib.parse
import urllib.request
from contextlib import closing
from dataclasses import dataclass
from pathlib import Path
from typing import Any

import pyarrow.compute as pc
import pyarrow.parquet as pq

from ..schema import parse_area
from ..schema import release as contract
from .fetch import Client, Response
from .geometry import CORNERS
from .release import (
    AREAS,
    ATTRIBUTION,
    LATEST,
    LIMITS,
    MANIFEST,
    SOURCES,
    digest,
    entry_of,
    parse,
    read_manifest,
)
from .stores import held, parcel_layer
from .work import (
    PipelineError,
    Report,
    Work,
    read_json,
    today,
    unreadable_as_error,
    write_json,
)

ROOT = Path(__file__).resolve().parents[2]
EXTENSIONS = ROOT / "extensions"
STATEMENTS = read_json(ROOT / "crates/relate-geo-child/src/statements/parcels/store.json")
#: How much of the machine's memory a store may take when it is open.
SHARE = 0.75
#: One polygon of each footprint. A point has no edge to share, and the units of a building
#: have the footprint of their lead.
LEADS = STATEMENTS["lead"]
#: The kind of area to cut a store that is too large into.
CUTS = {"us": "place", "ca": "csd", "gb": "ward"}
AREAS_ALLOWED = {"us": ("county", "place"), "ca": ("csd",), "gb": ("lad", "ward")}
OVERTURE_ID = re.compile(r"\d{4}-\d{2}-\d{2}\.\d+")
#: The terms of the layers of Overture, read on 2027-01-01 at
#: https://docs.overturemaps.org/attribution/.
OVERTURE = {
    "buildings": {
        "id": "overture-buildings",
        "license_class": "share-alike",
        "license_url": "https://opendatacommons.org/licenses/odbl/1-0/",
        "attribution": "© OpenStreetMap contributors, Overture Maps Foundation. Also Esri "
        "Community Maps contributors, Microsoft Global ML Building Footprints and Google Open "
        "Buildings: https://docs.overturemaps.org/attribution/",
    },
    "addresses": {
        "id": "overture-addresses",
        "license_class": "attribution",
        "license_url": "https://docs.overturemaps.org/attribution/",
        "attribution": "Overture Maps Foundation. In the United States the National Address "
        "Database of the U.S. Department of Transportation, and OpenAddresses. Each source has "
        "terms of its own: https://docs.overturemaps.org/attribution/",
    },
}
LABELS = {"buildings": "Building", "addresses": "Address"}

#: Runs a command and writes the peak memory of its largest process to a file. A process starts
#: with the peak of the one that started it, so this small one stands between.
MEASURE = """
import os, sys
pid = os.posix_spawn(sys.argv[2], sys.argv[2:], os.environ)
_, status, usage = os.wait4(pid, 0)
with open(sys.argv[1], "w") as f:
    f.write(str(usage.ru_maxrss * (1 if sys.platform == "darwin" else 1024)))
sys.exit(os.waitstatus_to_exitcode(status) and 1)
"""


@dataclass(frozen=True)
class Options:
    """What a store holds, and what building it may use.

    The layers of Overture are off: ADR 0086 leaves the terms of a store that mixes them
    with parcels to the legal review.
    """

    adjacency: bool = True
    buildings: bool = False
    addresses: bool = False
    overture_release: str = "latest"
    relate: str | None = None
    binaries: Path | None = None
    max_memory: int | None = None

    def layers(self) -> list[str]:
        given = {"buildings": self.buildings, "addresses": self.addresses}
        return [name for name in OVERTURE if given[name]]


def store(
    work: Work,
    release: str,
    area: str,
    out: str | Path,
    options: Options | None = None,
    *,
    client: Client | None = None,
) -> Report:
    """Build the store of `area` from `release`, a directory or an https address with or
    without a release id, and write its archive and its report to `out`."""
    started = time.monotonic()
    options = options or Options()
    try:
        kind, _ = parse_area(area)
    except ValueError as e:
        raise PipelineError(str(e)) from None
    if kind["kind"] not in AREAS_ALLOWED[kind["country"]]:
        raise PipelineError(
            "build a county or city (US), municipality (CA) or district or ward (GB)"
        )
    if options.overture_release != "latest" and (
        not options.layers() or not OVERTURE_ID.fullmatch(options.overture_release)
    ):
        raise PipelineError("--overture-release needs an Overture layer and a release id")
    out = Path(out).resolve()
    report = Report("store")
    id = area.replace("/", "-")
    with work.scratch("store") as scratch, unreadable_as_error("store"):
        if out.is_relative_to(scratch):
            raise PipelineError("--out must be outside the temporary store directory")
        address, directory, manifest = index_of(release, scratch / "index", client)
        if "://" not in address:
            report.warn("the store keeps the local path of the release: publish none built so")
        kept, left_out, sources = held(directory, manifest, area)
        if not kept:
            raise PipelineError(f"the release has no parcel of {area} that a store may hold")
        host = Host(scratch, options, report)
        pinned = digest(directory / MANIFEST)["sha256"]
        source = ("--release", address, "--area", area, "--no-share-alike")
        most = host.extension("plan", "parcel-to-graph", *source, "--plan")
        plan = most["details"]["plan"]
        if plan["manifestSha256"] != pinned or plan["rowUpperBound"] != kept:
            raise PipelineError("the import plan and the release index disagree")
        estimate = _fits(kept, options, directory, area)
        imported = host.extension("import", "parcel-to-graph", *source)
        if imported["details"]["manifestSha256"] != pinned:
            raise PipelineError("the release changed between plan and import")
        if not 0 < _written(imported) <= kept:
            raise PipelineError("the import count disagrees with the release index")
        if any(c["license_class"] == "share-alike" for c in imported["details"]["sources"]):
            raise PipelineError("the importer used a share-alike source")

        parcels = parcel_layer(directory, manifest["release"], sources, _written(imported))
        if any(c not in parcels["credits"] for c in imported["details"]["sources"]):
            raise PipelineError("the import and release credits disagree")
        given = {
            "release": manifest["release"],
            "area": area,
            "relate_version": host.version,
            "parcels": _written(imported),
            "relationships": {},
            "layers": [],
        }
        if options.adjacency:
            _link(host, given, "adjacency", "touches", "Parcel", "--from-where", LEADS)
        if options.layers():
            report.warn("extra layers are local only and add to the memory estimate")
            version = options.overture_release
            box = _box(directory, manifest, area)
            for name in options.layers():
                version = _overture(host, given, name, version, box)
        opened = host.open(given)

        text = attribution(given | {"parcels_left_out": left_out}, parcels, directory)
        archive = out / f"{id}.tar.gz"
        _pack(host.store, id, text, archive)
        write_json(out / f"{id}.json", given)
        size = sum(p.stat().st_size for p in host.store.rglob("*") if p.is_file())
    if given["parcels"] < kept:
        report.warn(f"the store holds {given['parcels']} of the {kept} parcels of {area}")
    report.counts = {
        "parcels": given["parcels"],
        "parcelsLeftOut": left_out,
        "relationships": sum(given["relationships"].values()),
        "storeBytes": size,
        "archiveBytes": archive.stat().st_size,
        "memoryEstimateBytes": estimate,
        "openMemoryBytes": opened,
        "milliseconds": round((time.monotonic() - started) * 1000),
    }
    report.detail |= {
        "archive": str(archive),
        "store": given,
        "steps": host.steps,
        "manifestSha256": pinned,
    }
    return report.save(work)


# --- the release ---------------------------------------------------------------------------


def index_of(
    release: str, scratch: Path, client: Client | None = None
) -> tuple[str, Path, dict[str, Any]]:
    """The address that names one release, a directory with its index files, and its manifest.
    Of a release at an address only these files are fetched. Each is held to its digest."""
    text = str(release).rstrip("/")
    sender = None
    if "://" in text:
        try:
            url = urllib.parse.urlsplit(text)
            invalid = (
                url.scheme != "https"
                or not url.hostname
                or url.username is not None
                or any(c in text for c in "?#\\")
                or any(c.isspace() for c in text)
                or url.port == 0
            )
        except ValueError:
            invalid = True
        if invalid:
            raise PipelineError(
                "--release needs an https address without credentials, query or fragment"
            )
        sender = client or Client(transport=_direct, delay=0)
    elif not text or text == "latest" or contract.is_release_id(text):
        raise PipelineError("give the release directory or its https address")
    else:
        text = str(Path(text).resolve())

    base, _, last = text.rpartition("/")
    pinned = contract.is_release_id(last) and (sender is None or "/" in url.path)
    entry = None
    if pinned:
        id = last
    else:
        base = text
        with _open(sender, f"{base}/{LATEST}") as f:
            latest = parse(LATEST, f.read(LIMITS[LATEST] + 1))
        id = latest["release"]
        if id is None:
            raise PipelineError("No current release")
        entry = entry_of(latest)
        if latest["manifest"] != f"{id}/{MANIFEST}":
            raise PipelineError("latest.json names a manifest of another release")
    address = f"{base}/{id}"
    directory = scratch / id
    directory.mkdir(parents=True)
    with _open(sender, f"{address}/{MANIFEST}") as f:
        data = f.read(LIMITS[MANIFEST] + 1)
    (directory / MANIFEST).write_bytes(data)
    manifest = read_manifest(directory, id, entry or digest(directory / MANIFEST))
    for name in ("areas", "sources"):
        file = manifest["files"][name]
        path = directory / file["path"]
        # The area index has a row per block. Stream it to disk in bounded chunks.
        left = file["bytes"]
        # Like the manifest, sources.json is decoded as a whole in memory.
        if name == "sources" and left > LIMITS[MANIFEST]:
            raise PipelineError("sources.json is larger than a reader takes")
        with _open(sender, f"{address}/{file['path']}") as f, path.open("wb") as out:
            while chunk := f.read(min(1 << 20, left + 1)):
                if len(chunk) > left:
                    raise PipelineError(f"{file['path']} is not the file of the manifest")
                out.write(chunk)
                left -= len(chunk)
        if left or digest(path)["sha256"] != file["sha256"]:
            raise PipelineError(f"{file['path']} is not the file of the manifest")
    document = parse(SOURCES, (directory / SOURCES).read_bytes())
    if document["release"] != id:
        raise PipelineError("sources.json belongs to a different release")
    return address, directory, manifest


class _NoRedirect(urllib.request.HTTPRedirectHandler):
    """A release cannot direct a request to another host or protocol."""

    def redirect_request(self, *args, **kwargs):
        return None


def _direct(method: str, url: str, headers: dict[str, str]) -> Response:
    request = urllib.request.Request(url, method=method, headers=headers)
    try:
        response = urllib.request.build_opener(_NoRedirect()).open(request, timeout=120)
    except urllib.error.HTTPError as error:
        response = error
    return Response(response.status, {k.lower(): v for k, v in response.headers.items()}, response)


def _open(client: Client | None, at: str):
    if client is None:
        try:
            return open(at, "rb")
        except OSError:
            raise PipelineError(f"cannot open {at}") from None
    response = client.send("GET", at)
    if response.status == 200:
        return closing(response.body)
    response.close()
    if response.status in (403, 404) and at.endswith("/manifest.json"):
        raise PipelineError(f"no release {at.split('/')[-2]} at that address")
    raise PipelineError(f"{at} answered {response.status}")


def _index_rows(directory: Path, country: str, kind: str, code: str | None = None) -> list[dict]:
    wanted = (pc.field("country") == country) & (pc.field("kind") == kind)
    if code is not None:
        wanted &= pc.field("code") == code
    table = pq.read_table(directory / AREAS, filters=wanted, partitioning=None)
    return table.to_pylist()


def _box(directory: Path, manifest: dict[str, Any], area: str) -> str:
    """The box around the parcels of an area that a store may hold, as `--bbox` takes it."""
    classes = {o["path"]: o["license_class"] for o in manifest["objects"]}
    rows = _index_rows(directory, *area.split("/"))
    boxes = [r["bbox"] for r in rows if classes[r["path"]] != "share-alike"]
    pick = (min, min, max, max)
    return ",".join(repr(f(b[c] for b in boxes)) for f, c in zip(pick, CORNERS, strict=True))


# --- whether it fits -----------------------------------------------------------------------


def _fits(parcels: int, options: Options, directory: Path, area: str) -> int:
    """The memory estimate of the store. Stops when the machine has too little for it."""
    each = (
        contract.MEMORY_PER_PARCEL_WITH_ADJACENCY
        if options.adjacency
        else contract.MEMORY_PER_PARCEL
    )
    estimate = parcels * each
    limit = int(SHARE * min(machine_memory(), 16_000_000_000))
    if options.max_memory is not None:
        if options.max_memory <= 0:
            raise PipelineError("--max-memory must be positive")
        limit = min(options.max_memory, limit)
    if estimate <= limit:
        return estimate
    text = (
        f"a store of up to {parcels} parcels takes an estimated {_gigabytes(estimate)} to open, "
        f"and {_gigabytes(limit)} may be used here"
    )
    cuts = smaller(directory, area, limit // each)
    advice = f"Cut it by {cuts}" if cuts else "Choose a smaller area"
    raise PipelineError(f"{text}. {advice}")


def smaller(directory: Path, area: str, parcels: int, most: int = 10) -> str:
    """The largest places that lie in the files of `area` and fit, as selectors. Nothing when
    `area` is such a place, or the release names none."""
    country, kind, code = area.split("/")
    cut = CUTS[country]
    if kind == cut:
        return ""
    paths = {r["path"] for r in _index_rows(directory, country, kind, code)}
    found: dict[str, int] = {}
    nearby = set()
    for row in _index_rows(directory, country, cut):
        if row["path"].startswith("share-alike/"):
            continue
        # A place may straddle counties. Count the entire place before suggesting it.
        if row["path"] in paths:
            nearby.add(row["code"])
        found[row["code"]] = found.get(row["code"], 0) + row["parcels"]
    fit = sorted(((found[c], c) for c in nearby if found[c] <= parcels), reverse=True)[:most]
    return ", ".join(f"{country}/{cut}/{c} ({n})" for n, c in fit)


def machine_memory() -> int:
    memory = os.sysconf("SC_PAGE_SIZE") * os.sysconf("SC_PHYS_PAGES")
    # Inside a runner sysconf can return the memory of the physical host.
    for path in (
        "/sys/fs/cgroup/memory.max",
        "/sys/fs/cgroup/memory/memory.limit_in_bytes",
    ):
        try:
            limit = int(Path(path).read_text())
        except (OSError, ValueError):  # cgroups v2 uses "max" for no explicit ceiling
            continue
        memory = min(memory, limit)
    return memory


def _gigabytes(size: int) -> str:
    return f"{size / 1e9:.1f} GB"


# --- the commands --------------------------------------------------------------------------


class Host:
    """The `relate` program, a fresh store, and what each step took."""

    def __init__(self, scratch: Path, options: Options, report: Report):
        self.scratch, self.report = scratch, report
        self.store = scratch / "store"
        self.steps: dict[str, dict[str, int]] = {}
        given = options.relate or os.environ.get("RELATE_BIN") or "relate"
        self.relate = shutil.which(given)
        if self.relate is None:
            raise PipelineError(f"no program {given}: give --relate or set RELATE_BIN")
        # Under an agent the program shortens its output.
        self.environment = os.environ | {
            "RELATE_AGENT_MODE": "0",
            "RELATE_MAX_ROWS": "0",
        }
        for key in list(self.environment):
            if key.startswith(("AWS_", "PARCELS_")):
                self.environment.pop(key)
        found = re.search(r"v(\d+\.\d+\.\d+)", self.run("version", "--version", keep=False))
        if found is None:
            raise PipelineError(f"{given} does not say its version")
        self.version = found[1]
        if options.binaries:
            self.environment["XDG_CONFIG_HOME"] = str(scratch / "config")
            self.run("telemetry", "telemetry", "off", keep=False)
            names = ["parcel-to-graph"]
            names += ["geo-enrich"] if options.adjacency or options.layers() else []
            names += ["overture-to-graph"] if options.layers() else []
            for name in names:
                self.install(name, Path(options.binaries))

    def install(self, name: str, binaries: Path) -> None:
        """Install a built executable of this checkout, for this stage only."""
        if not (binaries / name).is_file():
            raise PipelineError(f"{binaries} has no {name}: cargo build --release -p {name}")
        package = self.scratch / "packages" / name
        package.mkdir(parents=True)
        shutil.copy2(binaries / name, package / name)
        shutil.copy2(EXTENSIONS / name / "package/extension.json", package)
        self.run(
            f"install {name}",
            "extension",
            "install",
            name,
            "--from",
            str(package),
            keep=False,
        )

    def run(self, step: str, *arguments: str, keep: bool = True) -> str:
        """Run the program and return what it prints. The peak memory is that of its largest
        process, the extension included."""
        out, errors, peak = (self.scratch / n for n in ("out", "errors", "peak"))
        started = time.monotonic()
        with open(out, "wb") as o, open(errors, "wb") as e:
            done = subprocess.run(
                [
                    sys.executable,
                    "-I",
                    "-S",
                    "-c",
                    MEASURE,
                    peak,
                    self.relate,
                    *arguments,
                ],
                stdin=subprocess.DEVNULL,
                stdout=o,
                stderr=e,
                env=self.environment,
                check=False,
            )
        if done.returncode:
            # Neither raw output nor a diagnostic that may quote a row belongs in logs.
            raise PipelineError(f"{step}: relate failed (exit {done.returncode})")
        if keep:
            self.steps[step] = {
                "milliseconds": round((time.monotonic() - started) * 1000),
                "peakMemoryBytes": int(peak.read_text()),
            }
        return out.read_text(encoding="utf-8")

    def extension(self, step: str, name: str, *arguments: str) -> dict[str, Any]:
        """The run summary of an extension, which must have gone to its end."""
        print(f"store: {step}", file=sys.stderr, flush=True)
        printed = self.run(step, "run", name, *arguments, "--json", "-d", str(self.store))
        try:
            summary = json.loads(printed.strip().splitlines()[-1])
        except (IndexError, ValueError):
            raise PipelineError(f"{step}: no readable run summary") from None
        if summary["status"] != "complete":
            raise PipelineError(f"{step}: {name} ended with the status {summary['status']}")
        if summary["warnings"]:
            self.report.warn(f"{step}: {len(summary['warnings'])} warnings in the run record")
        return summary

    def open(self, given: dict[str, Any]) -> int:
        """Open the finished store for reading, count its parcels and links, and return the
        memory that took."""
        for what, want in (
            ("open", given["parcels"]),
            ("links", sum(given["relationships"].values())),
        ):
            printed = self.run(
                what,
                "query",
                "-d",
                str(self.store),
                "--read-only",
                "--mode",
                "jsonl",
                STATEMENTS[what],
            )
            found = json.loads(printed.strip().splitlines()[-1])["n"]
            if found != want:
                raise PipelineError(f"the store has {found} where its run records say {want}")
        return self.steps["open"]["peakMemoryBytes"]


def _written(summary: dict[str, Any]) -> int:
    """The nodes a run made. The store was fresh, so these are all there are."""
    return summary["nodesCreated"]


def _link(host: Host, given: dict, step: str, predicate: str, label: str, *more: str) -> None:
    """Link `label` to the parcels, one of each footprint."""
    arguments = ["--from", label, "--to", "Parcel", "--predicate", predicate]
    arguments += ["--to-where", LEADS, *more]
    if predicate == "touches":
        arguments += ["--props", "sharedBoundaryM"]
    summary = host.extension(step, "geo-enrich", *arguments)
    kind = summary["details"]["type"]
    links = given["relationships"]
    if count := summary["relationshipsCreated"]:
        links[kind] = links.get(kind, 0) + count


def _overture(host: Host, given: dict, name: str, version: str, box: str) -> str:
    """Add a layer of Overture and link it to the parcels that contain it. Returns the
    Overture release that was read, so that the next layer is of the same one."""
    summary = host.extension(
        name, "overture-to-graph", "--theme", name, "--release", version, "--bbox", box
    )
    found = summary["details"].get("release", "")
    if not OVERTURE_ID.fullmatch(found) or version not in ("latest", found):
        raise PipelineError(f"{name}: the run does not say which Overture release it read")
    given["layers"].append(
        {
            "name": name,
            "origin": f"overture {found}",
            "nodes": _written(summary),
            "credits": [OVERTURE[name] | {"retrieved": today(), "roll_year": None}],
        }
    )
    if _written(summary):
        _link(host, given, f"{name} in parcels", "within", LABELS[name])
    return found


# --- the archive ---------------------------------------------------------------------------


def attribution(given: dict[str, Any], parcels: dict[str, Any], directory: Path) -> str:
    """The ATTRIBUTION.md of a store: every layer with its origin and its credits."""
    lines = [
        "# Attribution",
        "",
        (
            f"A Relate store of the area {given['area']} from the parcel release "
            f"{given['release']}. It leaves out {given['parcels_left_out']} parcel(s) whose terms "
            "are share-alike. Whoever republishes the data keeps the credits below."
        ),
        "",
        (
            "Each layer keeps its own terms. Nothing here says under which licence the combined "
            "store is offered."
        ),
        "",
        contract.USE,
    ]
    source = read_json(directory / SOURCES)
    terms = {s["id"]: s["license_text"] for s in source["sources"]}
    for layer in [parcels, *given["layers"]]:
        lines += ["", f"## Layer: {layer['name']}", "", f"Origin: {layer['origin']}"]
        for c in layer["credits"]:
            year = "not stated" if c["roll_year"] is None else c["roll_year"]
            lines += [
                "",
                f"### {c['id']}",
                "",
                f"- Licence class: {c['license_class']}",
                f"- Licence: <{c['license_url']}>",
                f"- Credit: {c['attribution'] or 'none required'}",
                f"- Retrieved: {c['retrieved']}",
                f"- Roll year: {year}",
            ]
            # Boundary providers supply the credit above without a parcel licence excerpt.
            if layer["name"] == "parcels" and c["id"] in terms:
                lines += ["", terms[c["id"]]]
    return "\n".join(lines) + "\n"


def _pack(store: Path, id: str, text: str, archive: Path) -> None:
    """Write the archive under a temporary name. It holds no user name of this machine."""

    def plain(member: tarfile.TarInfo) -> tarfile.TarInfo:
        if not (member.isfile() or member.isdir()):
            raise PipelineError("only plain files and directories can be archived")
        member.uid = member.gid = 0
        member.uname = member.gname = ""
        return member

    archive.parent.mkdir(parents=True, exist_ok=True)
    temporary = archive.with_name(archive.name + ".tmp")
    note = store.with_name(ATTRIBUTION)
    note.write_text(text, encoding="utf-8")
    try:
        with tarfile.open(temporary, "w:gz") as tar:
            tar.add(note, ATTRIBUTION, filter=plain)
            tar.add(store, id, filter=plain)
        os.replace(temporary, archive)
    finally:
        temporary.unlink(missing_ok=True)
