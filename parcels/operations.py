"""Entry points for the manually dispatched parcel workflows.

Only counts and known identifiers can go to a runner log. The workflow passes
inputs as data. No user input supplies a filename, command, URL or gate flag.
"""

from __future__ import annotations

import csv
import hashlib
import json
import os
import re
import shutil
import ssl
import subprocess
import sys
import tarfile
from pathlib import Path

import pyarrow.parquet as pq

from . import schema
from .pipeline.bucket import Bucket, connect, missing, settings
from .pipeline.check import check
from .pipeline.conform import conform
from .pipeline.fetch import Client, fetch, probe
from .pipeline.publish import STORE_LIMIT, publish, publish_stores, remote_latest
from .pipeline.record import load, tables_of
from .pipeline.release import Gate, _copy, entry_of, read_names, release, verify
from .pipeline.stores import restore_stores, stores
from .pipeline.suppress import given_list, suppress
from .pipeline.withdraw import _local, withdraw
from .pipeline.work import PipelineError, Work, write_json
from .pipeline.write import write

REPOSITORY = "johnymontana/spatially-relate"
ROOT = Path(__file__).resolve().parent
PUBLIC = re.compile(
    r"normalised/country=us/region=[a-z]{2}/jurisdiction=[0-9]+/part-[0-9]+\.parquet"
)
#: The sources of the class `presumed` whose legal review has passed. Each needs a decision
#: record, and these are in ADR 0116. Hawaii is not one of them.
PRESUMED_CLEARED = frozenset({"us-mt-cadastral", "us-oh-statewide"})
AREA = re.compile(r"us/(?:county/[0-9]{5}|place/[0-9]{7})")


def require(ok, message):
    if not ok:
        raise PipelineError(message)


def identifiers(value: str, limit: int) -> list[str]:
    names = [v.strip() for v in value.split(",")]
    require(
        0 < len(names) <= limit and len(names) == len(set(names)) and all(names),
        "Expected distinct comma-separated identifiers within the job limit",
    )
    return names


def catalogue():
    return {r.id: r for r in map(load, sorted((ROOT / "sources").glob("*/*/*.json")))}


def presumed(item):
    """Whether the source has no licence and its own legal review allows a release."""
    return item.data["license"]["class"] == "presumed" and item.id in PRESUMED_CLEARED


def gate_for(items):
    """What a release of these records lifts. No other part of the gate opens here."""
    return Gate(presumed=any(presumed(item) for item in items))


def check_gate(manifest):
    allowed = [{"lifted": g.lifted()} for g in (Gate(), Gate(presumed=True))]
    require(manifest.get("gate") in allowed, "Unexpected release gate")


def reviewed(name):
    r = catalogue().get(name)
    require(r and not r.joins and r.country == "us", "Expected a US geometry source")
    for item in [r, *tables_of(r)]:
        require(
            item.data["status"] == "verified"
            and item.data["license"].get("reviewed")
            and (
                item.data["license"]["class"] in {"open", "attribution", "share-alike"}
                or presumed(item)
            )
            and item.access["protocol"] != "file"
            and item.country == "us",
            "Every contributing source needs verification and a reviewed grant, or a legal review",
        )
    return r


def matrix(stores=False):
    names = identifiers(os.environ["SELECTION"], 200 if stores else 20)
    for name in names:
        if stores:
            require(AREA.fullmatch(name), "Expected a US county or place")
        else:
            reviewed(name)
    with open(os.environ["GITHUB_OUTPUT"], "a") as f:
        print("items=" + json.dumps(names), file=f)


def summary(root):
    records = catalogue()
    selected = os.environ.get("SELECTION", "")
    ids = identifiers(selected, 200) if selected else list(records)
    client = Client()
    with open(os.environ["GITHUB_STEP_SUMMARY"], "a") as out:
        print(
            "| Source | Reachable | Changed | Next vintage |\n|---|---|---|---|",
            file=out,
        )
        for name in ids:
            require(name in records, "Unknown source")
            r = records[name]
            if r.access["protocol"] == "file" or r.data["status"] == "retired":
                continue
            # Respect the publisher's existing refusal.
            if name == "us-tx-stratmap":
                print(f"| {name} | refused previously | — | — |", file=out)
                continue
            try:
                d = probe(r, Work(root), client).detail
                vintage = d.get("nextVintage", {})
                next_year = int(vintage["year"]) if vintage.get("reachable") else "—"
                changed = (
                    "no baseline"
                    if not d.get("fetched")
                    else ("unknown" if d.get("changed") is None else bool(d["changed"]))
                )
                print(
                    f"| {name} | {bool(d['reachable'])} | {changed} | {next_year} |",
                    file=out,
                )
            except PipelineError:
                print(f"| {name} | failed | — | — |", file=out)


def store_summary(path):
    """Publish only measurements and the validated selector for approval."""
    report = json.loads(path.read_text())
    area = os.environ["AREA"]
    require(
        AREA.fullmatch(area) and report["store"]["area"] == area, "Unexpected store"
    )
    numbers = {
        name: report["counts"][name]
        for name in (
            "parcels",
            "parcelsLeftOut",
            "relationships",
            "storeBytes",
            "archiveBytes",
            "memoryEstimateBytes",
            "openMemoryBytes",
            "milliseconds",
        )
    }
    require(
        all(type(v) is int and v >= 0 for v in numbers.values()), "Invalid measurements"
    )
    with open(os.environ["GITHUB_STEP_SUMMARY"], "a") as out:
        print(f"### {area}\n", file=out)
        for name, value in numbers.items():
            print(f"- {name} {value:,}", file=out)
        print("- Warnings", len(report["warnings"]), file=out)


def public_file(path):
    f = pq.ParquetFile(path)
    require(
        f.metadata.metadata.get(b"parcels:profile") == b"public"
        and f.schema_arrow.equals(schema.arrow_schema("public")),
        "Expected public profile",
    )
    return f


def payload(folder):
    """Positive allowlist, including the names of all parent directories."""
    count = 0
    for p in sorted(folder.rglob("*")):
        rel = p.relative_to(folder)
        require(
            "full" not in rel.parts and not p.is_symlink(),
            "Private or linked artifact path",
        )
        if p.is_dir():
            continue
        if rel.as_posix() not in {"area-names.csv", "selection.json"}:
            require(PUBLIC.fullmatch(rel.as_posix()), "Unexpected artifact member")
            f = public_file(p)
            for batch in f.iter_batches(columns=["owner_name"]):
                require(
                    batch.column(0).null_count == batch.num_rows, "Owner in artifact"
                )
            count += 1
        yield rel
    require(count and (folder / "area-names.csv").is_file(), "Incomplete harvest")


def seal(work, names, certificate, target, selection):
    """Only a validated public copy enters the tar stream, even before encryption."""
    with work.scratch("seal") as scratch, work.duckdb(scratch) as con:
        folder = scratch / "public"
        folder.mkdir()
        for src in work.path("normalised").rglob("*.parquet"):
            rel = src.relative_to(work.root)
            require(
                PUBLIC.fullmatch(rel.as_posix()) and not src.is_symlink(),
                "Unexpected public path",
            )
            public_file(src)
            dst = folder / rel
            dst.parent.mkdir(parents=True, exist_ok=True)
            _copy(con, src, dst, False)
        names = Path(names)
        require(
            names.is_file() and not names.is_symlink(), "Expected a regular names file"
        )
        with names.open(encoding="utf-8-sig") as file:
            require(
                next(csv.reader(file)) == ["area", "name"],
                "Unexpected area names header",
            )
        checked = read_names(names)
        with (folder / "area-names.csv").open("w", newline="") as out:
            writer = csv.writer(out)
            writer.writerow(["area", "name"])
            for row in checked.to_pylist():
                writer.writerow(
                    ["/".join(row[k] for k in ("country", "kind", "code")), row["name"]]
                )
        write_json(folder / "selection.json", selection)
        members = list(payload(folder))
        cert = scratch / "certificate.pem"
        cert.write_text(certificate)
        cmd = [
            "openssl",
            "cms",
            "-encrypt",
            "-binary",
            "-stream",
            "-aes-256-gcm",
            "-outform",
            "DER",
            "-out",
            str(target),
            str(cert),
        ]
        with subprocess.Popen(cmd, stdin=subprocess.PIPE) as child:
            with (
                child.stdin as stream,
                tarfile.open(fileobj=stream, mode="w|") as archive,
            ):
                for rel in members:
                    archive.add(folder / rel, arcname=rel.as_posix(), recursive=False)
            require(child.wait() == 0, "Sealing failed")


def unseal(work, source, key):
    with work.scratch("unseal") as scratch:
        private = scratch / "private.pem"
        private.write_text(key)
        bundle = scratch / "bundle"
        # Finish authentication before interpreting even a tar header.
        subprocess.run(
            [
                "openssl",
                "cms",
                "-decrypt",
                "-binary",
                "-inform",
                "DER",
                "-inkey",
                str(private),
                "-in",
                str(source),
                "-out",
                str(bundle),
            ],
            check=True,
        )
        with tarfile.open(bundle, "r:") as archive:
            for m in archive:
                require(
                    m.isfile()
                    and (
                        m.name in {"area-names.csv", "selection.json"}
                        or PUBLIC.fullmatch(m.name)
                    ),
                    "Unexpected artifact member",
                )
                dest = work.path(m.name)
                dest.parent.mkdir(parents=True, exist_ok=True)
                with dest.open("xb") as f:
                    shutil.copyfileobj(archive.extractfile(m), f)
    list(payload(work.root))


def harvest(root):
    from .pipeline.areas import areas

    certificate = os.environ["CERTIFICATE"]
    expected = (ROOT / "staging-certificate.sha256").read_text().strip()
    require(
        hashlib.sha256(ssl.PEM_cert_to_DER_cert(certificate)).hexdigest() == expected,
        "Staging certificate does not match the reviewed pin",
    )
    r = reviewed(os.environ["SOURCE"])
    work = Work(root / "data")
    client = Client()
    prepared = areas(r.country, r.region, work, client)
    for item in [r, *tables_of(r)]:
        fetch(item, work, client)
    conform(r, work)
    work.clear("raw")
    subprocess.run(
        [
            sys.executable,
            "-m",
            "parcels.pipeline",
            "stamp",
            str(r.path),
            "--work",
            str(work.root),
            *prepared.detail["stampOptions"],
        ],
        check=True,
    )
    work.clear("conformed")
    write(r, work)
    work.clear("stamped")
    audit = check(work)
    require(
        not audit.counts["problems"]
        and audit.detail.get("publicJurisdictions")
        and not audit.detail.get("withoutFullProfile")
        and not audit.detail.get("withoutPrivacyDecisions"),
        "Harvest could not be verified against the private profile",
    )
    seal(
        work,
        prepared.detail["areaNames"],
        certificate,
        root / "harvest.cms",
        {"id": r.id, "sources": identifiers(os.environ["SELECTION"], 20)},
    )


def provenance(run, sha):
    require(
        run.get("path") == ".github/workflows/parcels-harvest.yml"
        and run.get("event") == "workflow_dispatch"
        and run.get("head_branch") == "main"
        and run.get("head_sha") == sha
        and run.get("conclusion") == "success"
        and run.get("repository", {}).get("full_name") == REPOSITORY
        and run.get("head_repository", {}).get("full_name") == REPOSITORY,
        "Expected a successful harvest dispatched from this main commit",
    )


def authorize():
    number = os.environ["HARVEST_RUN"]
    require(re.fullmatch("[1-9][0-9]{0,19}", number), "Expected one run number")
    head = subprocess.check_output(["gh", "api", f"repos/{REPOSITORY}/git/ref/heads/main"])
    require(json.loads(head)["object"]["sha"] == os.environ["GITHUB_SHA"], "Main changed")
    result = subprocess.check_output(
        ["gh", "api", f"repos/{REPOSITORY}/actions/runs/{number}"]
    )
    provenance(json.loads(result), os.environ["GITHUB_SHA"])


def private_list(root):
    value = os.environ.pop("SUPPRESSION_CSV", "")
    require(value, "Missing suppression secret")
    if value == "EMPTY":
        return None
    path = root / "private.csv"
    path.write_text(value)
    _, owners = given_list(path)
    require(not owners, "Resolve owner hashes privately on the originating harvest")
    return path


def check_selection(item, selection, received):
    require(
        item == selection["id"]
        and received == {"harvest-" + name for name in selection["sources"]},
        "Harvest artifact set incomplete or inconsistent",
    )


def check_archives(archives, selection):
    selected = identifiers(selection, 200)
    require(all(AREA.fullmatch(area) for area in selected), "Expected US counties or places")
    expected = {
        area.replace("/", "-") + ext for area in selected for ext in [".tar.gz", ".json"]
    }
    require(not archives.is_symlink() and archives.is_dir(), "Invalid store artifact directory")
    files = list(archives.iterdir())
    require(
        all(not p.is_symlink() and p.is_file() for p in files)
        and expected == {p.name for p in files},
        "Store artifact set incomplete or inconsistent",
    )


def promote(root, base, bucket):
    listed = private_list(root)
    names = root / "names.csv"
    inputs, records = [], []
    with names.open("w", newline="") as stream:
        writer = csv.writer(stream)
        writer.writerow(["area", "name"])
        downloads = sorted((root / "downloads").iterdir())
        for folder in downloads:
            r = reviewed(folder.name.removeprefix("harvest-"))
            work = Work(root / r.id)
            unseal(work, folder / "harvest.cms", os.environ["PRIVATE_KEY"])
            check_selection(
                r.id,
                json.loads(work.path("selection.json").read_text()),
                {p.name for p in downloads},
            )
            for item in [r, *tables_of(r)]:
                records.append(item)
                write_json(work.dir("records") / (item.id + ".json"), item.data)
            with work.path("area-names.csv").open() as f:
                for row in csv.DictReader(f):
                    writer.writerow([row["area"], row["name"]])
            if listed:
                suppress(work, listed)
            inputs.append(work.root)
    require(inputs, "Missing harvest outputs")
    current = remote_latest(bucket)
    if current:
        write_json(base / "latest.json", current)
    work = Work(root / "release")
    release(work, inputs, base, gate=gate_for(records), suppression=listed, area_names=names)
    require(not publish(work, base).detail["skipped"], "Publish skipped")


def catalogue_stores(root, base, bucket):
    current = remote_latest(bucket)
    require(current and current["release"] is not None, "No current release")
    write_json(base / "latest.json", current)
    directory = _local(bucket, base, current)
    work = Work(root / "stores")
    archives = root / "archives"
    selected = os.environ["SELECTION"]
    check_archives(archives, selected)
    with work.scratch("catalogue") as scratch, work.duckdb(scratch) as con:
        manifest = verify(con, directory, current["release"], entry_of(current))
    check_gate(manifest)
    data = bucket.read(f"{directory.name}/stores.json", STORE_LIMIT)
    if data is not None:
        require(len(data) <= STORE_LIMIT, "Previous store catalogue is too large")
        restore_stores(directory, manifest, bucket, data)
    elif (directory / "stores.json").exists():
        raise PipelineError("stale local catalogue")
    stores(work, base, archives)
    publish_stores(bucket, directory, manifest, current, data, set(identifiers(selected, 200)))


def main(command):
    os.umask(0o077)
    root = Path(os.environ["RUNNER_TEMP"]) / "parcels"
    root.mkdir(exist_ok=True)
    require(
        os.environ["GITHUB_REF"] == "refs/heads/main"
        and os.environ["GITHUB_REPOSITORY"] == REPOSITORY
        and os.environ["GITHUB_EVENT_NAME"] == "workflow_dispatch",
        "Dispatch from main only",
    )
    if command in {"sources", "areas"}:
        return matrix(command == "areas")
    if command == "probe":
        return summary(root)
    if command == "store-summary":
        return store_summary(root.parent / "build/reports/store.json")
    if command == "harvest":
        return harvest(root)
    if command == "authorize":
        return authorize()
    if missing(os.environ):
        with open(os.environ["GITHUB_STEP_SUMMARY"], "a") as f:
            print("Missing protected bucket settings. No write attempted.", file=f)
    given = settings(os.environ)
    bucket = Bucket(connect(given), given.bucket)
    base = root / "base"
    base.mkdir()
    if command == "withdraw":
        listed = private_list(root)
        require(listed, "Withdrawal requires a nonempty private list")
        report = withdraw(Work(root / "withdraw"), base, suppression=listed)
        # An empty pointer can still name retired IDs on a retry. Count actual work.
        require(
            report.counts["parcelsRemoved"] or report.counts["objectsDeleted"],
            "Withdrawal removed nothing",
        )
        if report.counts["unmatchedKeys"]:
            with open(os.environ["GITHUB_STEP_SUMMARY"], "a") as f:
                print(
                    "Review unmatched keys privately, including earlier removals. Count",
                    report.counts["unmatchedKeys"],
                    file=f,
                )
    elif command == "release":
        promote(root, base, bucket)
    elif command == "catalogue":
        catalogue_stores(root, base, bucket)
    else:
        raise PipelineError("Unknown operation")


if __name__ == "__main__":
    try:
        main(sys.argv[1])
    except (PipelineError, OSError, ValueError, subprocess.SubprocessError):
        sys.exit("Parcel operation failed. Inspect the failed stage privately.")
