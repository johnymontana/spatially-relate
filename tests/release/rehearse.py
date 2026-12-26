"""Build and install the exact native archive through Relate's GitHub test endpoints.

Run on the named target. The loopback server serves only the three expected
responses, with no credentials, GitHub release or change to the user registry.
"""

import argparse
import contextlib
import hashlib
import http.server
import json
import os
from pathlib import Path
import platform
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


def require(test, reason):
    if not test:
        raise ValueError(reason)


def identity(name, version, target):
    require(name in {d.name for d in (ROOT / "extensions").iterdir() if d.is_dir()}, "unknown package")
    host = platform.system().lower() + "-" + {"x86_64": "amd64", "aarch64": "arm64",
                                             "arm64": "arm64"}.get(platform.machine(), "unknown")
    require(PLATFORMS[target] == host, f"expected {target}, running on {host}")
    manifest = ROOT / "extensions" / name / "package/extension.json"
    info = json.loads(manifest.read_bytes())
    metadata = json.loads(subprocess.check_output(
        ["cargo", "metadata", "--locked", "--no-deps", "--format-version", "1"], cwd=ROOT))
    crate = next(pkg for pkg in metadata["packages"] if pkg["name"] == name)
    require(info["name"] == name and info["version"] == version == crate["version"],
            "version or name disagrees with the manifest or Cargo metadata")
    return manifest, f"{name}-{version}-{host}.tar.gz"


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
def staged(tag, commit, path, digest, advertised):
    """Relate 1.7.0 reads the tag commit, release document and chosen archive."""
    urls = {
        f"/repos/{REPO}/commits/{tag}": json.dumps({"sha": commit}).encode(),
        f"/repos/{REPO}/releases/tags/{tag}": json.dumps({
            "tag_name": tag, "assets": [{"name": advertised, "digest": "sha256:" + digest}],
        }).encode(),
        f"/{tag}/{path.name}": path.read_bytes(),
    }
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


def install(env, name, version, archive, digest):
    tag = f"{name}-v{version}"
    commit = subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=ROOT, text=True).strip()
    command = ["relate", "extension", "install", name, "--github", REPO + "@" + tag, "--approve", commit]
    for advertised in (f"{name}-{version}-ubuntu-22.04-X64.tar.gz", archive.name):
        with staged(tag, commit, archive, digest, advertised) as (base, requests):
            result = subprocess.run(command, capture_output=True, text=True, timeout=60,
                                    env=dict(env, RELATE_GITHUB_API_URL=base, RELATE_RELEASE_DOWNLOAD_URL=base))
        message = result.stdout + result.stderr
        if advertised != archive.name:
            require(result.returncode != 0 and "no package asset" in message, "bad suffix test: " + message)
        else:
            require(result.returncode == 0, message + str(requests))
            require(f"/{tag}/{archive.name}" in requests, "host did not fetch the staged archive")
            print(message.strip())
    return commit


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
        "gtfs-to-graph": ("(n:Stop)", 2), "osm-to-graph": ("()-[n:SEGMENT]->()", 23),
        "geo-enrich": ("()-[n:NEAR]->()", 1), "geo-route": ("(n:Junction)", 5),
        "geo-describe": ("(n:Place)", 2), "geo-export": ("(n:Place)", 2),
    }.get(name, ("(n)", 0))
    statement = f"MATCH {pattern} RETURN count(n) AS total"
    count = query(statement)[0]["total"]
    require(count == expected, f"{name}: {count} rows")
    return {"query": statement, "total": count, "host": report["hostVersion"], "tool": report["toolVersion"]}


def rehearse(name, version, target, binary, output):
    manifest, filename = identity(name, version, target)
    output.mkdir(parents=True, exist_ok=True)
    legal = (ROOT / "LICENSE").read_bytes() + (ROOT / "browser/NOTICE").read_bytes()
    require(subprocess.check_output([binary.resolve(), "--license"], timeout=10) == legal,
            "missing or out-of-date embedded license")
    archive = output / filename
    digest = pack(archive, name, manifest, binary)
    with tempfile.TemporaryDirectory() as root:
        env = dict(os.environ, XDG_CONFIG_HOME=root)
        env.pop("GITHUB_TOKEN", None)
        commit = install(env, name, version, archive, digest)
        subprocess.run(["relate", "extension", "check", str(Path(root) / "relate/extensions" / name)],
                       env=env, check=True, timeout=60)
        record = fixture(name, Path(root), env)
    require(record["tool"] == version and record["host"] == "1.7.0", "unexpected runtime version")
    record.update(archive=filename, sha256=digest, commit=commit, target=target)
    (output / (filename + ".json")).write_text(json.dumps(record, indent=2) + "\n")
    print(json.dumps(record))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("name")
    parser.add_argument("version")
    parser.add_argument("target", choices=PLATFORMS)
    parser.add_argument("binary", type=Path)
    parser.add_argument("output", type=Path)
    options = parser.parse_args()
    rehearse(**vars(options))
