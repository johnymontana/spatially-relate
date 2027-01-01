"""Pack every extension and install the exact archives through Relate's GitHub test endpoints.

Run on the named target with a directory of built executables. One release tag
carries all eleven packages. The loopback server serves only the expected
responses, with no credentials, GitHub release or change to the user registry.
The rendered install.sh, a plain install, an upgrade and the refusals all run
against it before each command reads or writes a fixture.
"""

import argparse
import contextlib
import hashlib
import http.server
import json
import os
from pathlib import Path
import platform
import re
import subprocess
import tarfile
import tempfile
import threading
import zipfile

ROOT = Path(__file__).resolve().parents[2]
PLATFORMS = {
    "x86_64-unknown-linux-gnu": "linux-amd64",
    "aarch64-unknown-linux-gnu": "linux-arm64",
    "x86_64-apple-darwin": "darwin-amd64",
    "aarch64-apple-darwin": "darwin-arm64",
}
REPO = "johnymontana/spatially-relate"
TAG = "v{}"


def require(test, reason):
    if not test:
        raise ValueError(reason)


def identity(version, target):
    """Check the platform and every version. Return the manifests by package name."""
    host = platform.system().lower() + "-" + {"x86_64": "amd64", "aarch64": "arm64",
                                             "arm64": "arm64"}.get(platform.machine(), "unknown")
    require(PLATFORMS[target] == host, f"expected {target}, running on {host}")
    metadata = json.loads(subprocess.check_output(
        ["cargo", "metadata", "--locked", "--no-deps", "--format-version", "1"], cwd=ROOT))
    crates = {pkg["name"]: pkg["version"] for pkg in metadata["packages"]}
    manifests = {}
    for path in sorted((ROOT / "extensions").glob("*/package/extension.json")):
        info = json.loads(path.read_bytes())
        name = path.parents[1].name
        require(info["name"] == name and info["version"] == version == crates.get(name),
                f"{name}: version or name disagrees with the manifest or Cargo metadata")
        manifests[name] = path
    return manifests


def check_glibc(binary, floor):
    """Refuse a Linux executable that needs a newer glibc than the host CLI does."""
    info = subprocess.check_output(["readelf", "--version-info", binary], text=True, env=dict(os.environ, LC_ALL="C"))
    needs = [tuple(map(int, v.split("."))) for v in re.findall(r"GLIBC_(\d+(?:\.\d+)+)", info)]
    require(needs, f"{binary}: no glibc symbol versions found")
    require(max(needs) <= tuple(map(int, floor.split("."))),
            f"{binary.name} needs glibc {'.'.join(map(str, max(needs)))}, above the {floor} floor")


def render(version, commit):
    """Fill in install.sh. The published copy is byte for byte the rehearsed one."""
    require(re.fullmatch(r"\d+\.\d+\.\d+", version) and re.fullmatch(r"[0-9a-f]{40}", commit), "bad version or commit")
    text = (ROOT / "tests/release/install.sh").read_text(encoding="utf-8")
    for field, value in (("@VERSION@", version), ("@COMMIT@", commit)):
        require(text.count(field) == 1, f"expected one {field} in install.sh")
        text = text.replace(field, value)
    return text


def pack(path, name, manifest, binary):
    metadata = json.loads(manifest.read_bytes())
    require(metadata.get("kind") == "command" and metadata.get("name") == name, "invalid package manifest")
    # The host's unpacker rejects directory entries as well as pax headers.
    with tarfile.open(path, "w:gz", format=tarfile.USTAR_FORMAT) as archive:
        for f in (manifest, binary):
            require(f.is_file() and not f.is_symlink(), f"expected regular file: {f}")
            archive.add(f, arcname=f.name, recursive=False)
    with tarfile.open(path, "r:gz") as archive:
        members = archive.getmembers()
        require([m.name for m in members] == ["extension.json", name]
                and all(m.isfile() for m in members), "unexpected archive contents")
        require(members[1].mode & 0o111, "missing executable bit")
        require(archive.extractfile(members[0]).read() == manifest.read_bytes(), "changed manifest")
    return hashlib.sha256(path.read_bytes()).hexdigest()


@contextlib.contextmanager
def staged(releases):
    """Relate 1.7.0 reads the tag commit, the release document and the chosen archive.

    `releases` maps a tag to its commit and its {asset name: path}.
    """
    urls = {}
    for tag, (commit, assets) in releases.items():
        urls[f"/repos/{REPO}/commits/{tag}"] = json.dumps({"sha": commit}).encode()
        urls[f"/repos/{REPO}/releases/tags/{tag}"] = json.dumps({"tag_name": tag, "assets": [
            {"name": name, "digest": "sha256:" + hashlib.sha256(path.read_bytes()).hexdigest()}
            for name, path in assets.items()]}).encode()
        urls.update({f"/{tag}/{name}": path.read_bytes() for name, path in assets.items()})
    requests = []

    class Handler(http.server.BaseHTTPRequestHandler):
        def log_message(self, *args):
            pass

        def do_GET(self):
            requests.append(self.path)
            if self.path not in urls:
                return self.send_error(404)
            data = urls[self.path]
            self.send_response(200)
            self.send_header("Content-Type", "application/json" if self.path.startswith("/repos/")
                             else "application/octet-stream")
            self.send_header("Content-Length", str(len(data)))
            self.end_headers()
            self.wfile.write(data)

    with http.server.ThreadingHTTPServer(("127.0.0.1", 0), Handler) as server:
        thread = threading.Thread(target=server.serve_forever, kwargs={"poll_interval": 0.05})
        thread.start()
        try:
            yield f"http://127.0.0.1:{server.server_port}", requests
        finally:
            server.shutdown()
            thread.join()


def install(root, version, commit, archives, script):
    """Install every archive as a user would, covering the refusals and an upgrade."""
    tag, old = TAG.format(version), "v0.0.0"
    names = sorted(archives)
    first, second, third = names[:3]
    # One release advertises every platform, so the host has to choose.
    assets = {path.name: path for path in archives.values()}
    suffix = next(p for p in PLATFORMS.values() if archives[first].name.endswith(p + ".tar.gz"))
    decoy = root / "decoy"
    decoy.write_bytes(b"another platform")
    for path in archives.values():
        assets.update({path.name.replace(suffix, p): decoy for p in PLATFORMS.values() if p != suffix})
    releases = {
        tag: (commit, assets),
        old: ("1" * 40, assets),
        "wrong": (commit, {f"{first}-{version}-ubuntu-22.04-X64.tar.gz": archives[first]}),
        "moved": ("2" * 40, assets),
    }
    with staged(releases) as (base, requests):
        env = dict(os.environ, XDG_CONFIG_HOME=str(root), RELATE_GITHUB_API_URL=base, RELATE_RELEASE_DOWNLOAD_URL=base)
        env.pop("GITHUB_TOKEN", None)

        def run(*command):
            result = subprocess.run(command, capture_output=True, text=True, timeout=120, env=env)
            return result.returncode, result.stdout + result.stderr

        def github(name, ref, *extra):
            return run("relate", "extension", "install", name, "--github", f"{REPO}@{ref}", *extra)

        def rows():
            code, text = run("relate", "extension", "list")
            require(code == 0, text)
            return {row[0]: row[1:] for row in map(str.split, text.splitlines()) if row and row[0] in archives}

        code, text = github(first, "wrong")
        require(code != 0 and "no package asset" in text, "bad suffix test: " + text)
        code, text = github(first, "moved", "--approve", commit)
        require(code != 0 and "not the approved commit" in text, "moved tag test: " + text)

        # An older pin to upgrade, and a local copy the script must not replace unasked.
        code, text = github(first, old)
        require(code == 0, text)
        code, text = github(first, tag)
        require(code != 0 and "--re-approve" in text, "upgrade without approval: " + text)
        local = root / "local" / second
        local.mkdir(parents=True)
        with tarfile.open(archives[second]) as archive:
            for member in archive.getmembers():
                target = local / member.name
                target.write_bytes(archive.extractfile(member).read())
                target.chmod(0o755 if member.mode & 0o111 else 0o644)
        code, text = run("relate", "extension", "install", second, "--from", str(local))
        require(code == 0, text)
        before = rows()
        code, text = run("sh", str(script))
        require(code != 0 and "nothing changed" in text and rows() == before, "local copy test: " + text)
        code, text = run("sh", str(script), "no-such-extension")
        require(code != 0 and "unknown extension" in text, "unknown name test: " + text)

        code, text = run("sh", str(script), third)
        require(code == 0 and set(rows()) == {first, second, third}, "one package: " + text)
        code, text = run("sh", str(script), "--replace")
        require(code == 0, text)
        print(text.strip())
        require(rows() == {name: [version, "github-pin", f"{REPO}@{tag}"] for name in names}, str(rows()))
        for path in archives.values():
            require(f"/{tag}/{path.name}" in requests, f"host did not fetch {path.name}")
        # A second run changes nothing and asks GitHub for nothing.
        count = len(requests)
        code, text = run("sh", str(script))
        require(code == 0 and text.count("already installed") == len(names) and len(requests) == count, text)


def feed(path):
    tables = {
        "agency": "agency_id,agency_name,agency_url,agency_timezone\nA,Example,https://example.org,UTC",
        "routes": "route_id,agency_id,route_short_name,route_long_name,route_type\nR,A,1,Loop,3",
        "trips": "route_id,service_id,trip_id,trip_headsign,direction_id\nR,S,T,North,0",
        "stops": "stop_id,stop_name,stop_lat,stop_lon\nA,First,45,-122\nB,Last,45.1,-122",
        "stop_times": "trip_id,arrival_time,departure_time,stop_id,stop_sequence\n"
                      "T,08:00:00,08:00:00,A,1\nT,08:05:00,08:05:00,B,2",
    }
    with zipfile.ZipFile(path, "w") as archive:
        for table, body in tables.items():
            archive.writestr(table + ".txt", body + "\n")


def fixture(name, work, env):
    database = str(work / "store")

    def cli(*args):
        return subprocess.check_output(["relate", *args, "-d", database], cwd=ROOT, env=env, timeout=60)

    def query(statement):
        return [json.loads(row) for row in cli("query", "--mode", "jsonl", statement).splitlines()]

    places = "CREATE (:Place {key:'a', loc:point({longitude:1,latitude:1})}), " \
             "(:Place {key:'b', loc:point({longitude:1.0001,latitude:1})})"
    if name in {"geo-enrich", "geo-describe", "geo-export"}:
        query(places)
    if name == "geo-route":
        query((ROOT / "examples/routing/network.cypher").read_text())
    if name == "gtfs-to-graph":
        feed(work / "feed.zip")
    args = {
        "geo-inspect": ["fixtures/downtown-pois.csv"],
        "geo-import": ["fixtures/downtown-pois.csv", "--label", "Place", "--key", "name"],
        "overture-to-graph": ["fixtures/overture/places", "--theme", "places"],
        "osm-to-graph": ["fixtures/osm/contract.osm.pbf", "--network", "drive"],
        "gtfs-to-graph": [str(work / "feed.zip")],
        "parcel-to-graph": ["fixtures/parcels/normalised/country=us", "--owners"],
        "geo-enrich": ["--from", "Place", "--predicate", "dwithin", "--distance-m", "100"],
        "geo-describe": ["--label", "Place"],
        "geo-analyze": ["--operation", "substring", "--request", "@examples/geometry/substring.json"],
        "geo-route": ["--mode", "waypoints", "--profile", "drive", "--request", '{"stops":["a","b"]}'],
        "geo-export": ["--label", "Place", "--out", str(work / "out.geojson")],
    }
    report = json.loads(cli("run", name, *args[name], "--json"))
    require(report["tool"] == name and report["status"] == "complete", str(report))
    details = report["details"]
    if name == "geo-inspect":
        require(details["format"] == "CSV", "file type mismatch")
    if name == "geo-describe":
        require(details["labels"][0]["nodes"] == 2, "description mismatch")
    if name == "geo-analyze":
        require(details["result"]["lengthM"] == 500, "wrong measured cut")
    if name == "geo-route":
        require(details["result"]["cost"] == 1000, "wrong route")
    if name == "geo-export":
        require(len(json.loads((work / "out.geojson").read_bytes())["features"]) == 2, "bad export")
    pattern, expected = {
        "geo-import": ("(n:Place)", 4), "overture-to-graph": ("(n:Place)", 10),
        "gtfs-to-graph": ("(n:Stop)", 2), "parcel-to-graph": ("(n:Parcel)", 43),
        "osm-to-graph": ("()-[n:SEGMENT]->()", 23),
        "geo-enrich": ("()-[n:NEAR]->()", 1), "geo-route": ("(n:Junction)", 5),
        "geo-describe": ("(n:Place)", 2), "geo-export": ("(n:Place)", 2),
    }.get(name, ("(n)", 0))
    statement = f"MATCH {pattern} RETURN count(n) AS total"
    count = query(statement)[0]["total"]
    require(count == expected, f"{name}: {count} rows")
    return {"query": statement, "total": count, "host": report["hostVersion"], "tool": report["toolVersion"]}


def rehearse(version, target, binaries, output, glibc_floor=None):
    manifests = identity(version, target)
    output.mkdir(parents=True, exist_ok=True)
    legal = (ROOT / "LICENSE").read_bytes() + (ROOT / "browser/NOTICE").read_bytes()
    commit = subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=ROOT, text=True).strip()
    archives, digests = {}, {}
    for name, manifest in manifests.items():
        binary = (binaries / name).resolve()
        require(subprocess.check_output([binary, "--license"], timeout=10) == legal,
                f"{name}: missing or out-of-date embedded license")
        if glibc_floor:
            check_glibc(binary, glibc_floor)
        archives[name] = output / f"{name}-{version}-{PLATFORMS[target]}.tar.gz"
        digests[name] = pack(archives[name], name, manifest, binary)
    with tempfile.TemporaryDirectory() as folder:
        root = Path(folder)
        script = root / "install.sh"
        script.write_text(render(version, commit), encoding="utf-8")
        install(root, version, commit, archives, script)
        installer = hashlib.sha256(script.read_bytes()).hexdigest()
        env = dict(os.environ, XDG_CONFIG_HOME=folder)
        env.pop("GITHUB_TOKEN", None)
        for name, archive in archives.items():
            subprocess.run(["relate", "extension", "check", str(root / "relate/extensions" / name)],
                           env=env, check=True, timeout=60)
            work = root / "fixtures" / name
            work.mkdir(parents=True)
            record = fixture(name, work, env)
            require(record["tool"] == version and record["host"] == "1.7.0", "unexpected runtime version")
            record.update(archive=archive.name, sha256=digests[name], commit=commit, target=target, installer=installer)
            (output / (archive.name + ".json")).write_text(json.dumps(record, indent=2) + "\n")
            print(json.dumps(record))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("version")
    parser.add_argument("target", choices=PLATFORMS)
    parser.add_argument("binaries", type=Path, help="directory that holds the eleven built executables")
    parser.add_argument("output", type=Path)
    parser.add_argument("--glibc-floor", metavar="X.Y", help="newest glibc a Linux executable may need")
    options = parser.parse_args()
    rehearse(**vars(options))
