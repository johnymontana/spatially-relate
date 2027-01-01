"""Compare the runtime page to the checkout. Optionally check deployed URLs."""

import argparse
import ast
import hashlib
import json
import re
import subprocess
import sys
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]


def read(path):
    return (ROOT / path).read_text(encoding="utf-8")


def require(condition, problem):
    if not condition:
        raise SystemExit(problem)


def check():
    page = read("examples/site/runtime.qmd")
    npm = json.loads(read("browser/package.json"))
    command = f"npm install --save-exact {npm['name']}@{npm['version']}"
    for entry in ("README.md", "browser/README.md", "examples/site/index.qmd", "examples/site/javascript.qmd"):
        require(command in read(entry), "Check pinned install command: " + entry)
    engine = npm["dependencies"]["@relate/relate-wasm"]
    native = re.search(r'^version = "([^"]+)"', read("Cargo.toml"), re.M)[1]
    py = read("examples/py/pyproject.toml")
    helper = re.search(r'^version = "([^"]+)"', py, re.M)[1]
    for text in (f"npm package {npm['version']}", f"Python helper {helper}",
                 f"native extensions {native}", f"Relate {engine}"):
        require(text in page, "Missing or stale version in runtime.qmd: " + text)
    require(f"relate-db=={engine}" in read("examples/site/read-prepared.qmd"), "Stale binding in read-prepared.qmd")
    require(f"Relate v{engine}" in read("examples/site/install-extensions.qmd"), "Stale host in install-extensions.qmd")
    require(f"relate-db>={engine}" in py, "Check the Python binding constraint")
    require(f'tag = "v{engine}"' in read("Cargo.toml"), "Check the host wire tag")
    require(json.loads(read("web/package.json"))["dependencies"]["@relate/relate-wasm"] == engine,
            "Map and npm host versions differ")
    manifests = {}
    for path in ROOT.glob("extensions/*/package/extension.json"):
        spec = json.loads(path.read_text(encoding="utf-8"))
        name = spec["name"]
        require(spec["version"] == native, f"Check {name} version")
        manifests[name] = {flag["name"] for flag in spec["flags"]}
    rows = re.findall(r"^\| `([a-z-]+)` ([^|\n]*)\|[^|\n]*\| ([^|\n]+)\|", page.split("### Read-only analysis")[0], re.M)
    require(len(rows) == len(manifests) == 11, "Review runtime table and command count")
    require({name for name, _, _ in rows} == set(manifests), "Check runtime command names")
    for name, args, browser in rows:
        for flag in re.findall(r"--([a-z-]+)", args):
            require(flag in manifests[name], f"Unknown flag for {name}: {flag}")
        require(("`run`" in browser) == (name not in ("geo-analyze", "parcel-to-graph")), f"Check npm support for {name}")
    for node in ast.parse(read("mcp/server.py")).body:
        if isinstance(node, ast.Assign) and getattr(node.targets[0], "id", "") in ("OPERATIONS", "ROUTES"):
            for operation in ast.literal_eval(node.value):
                require(f"`{operation}`" in page, f"Missing MCP analysis: {operation}")
    for path in ["README.md", "examples/site/_quarto.yml", "crates/relate-geo-web/README.md",
                 "browser/README.md", *ROOT.glob("examples/site/*.qmd"), *ROOT.glob("examples/notebooks/*.qmd")]:
        require("https://relate.run" not in read(path), f"Stale host link in {path}")
    for target in re.findall(r"\]\(([^)]+\.qmd)(?:#[^)]+)?\)", page):
        folder = "examples/" if target.startswith("notebooks/") else "examples/site/"
        require((ROOT / folder / target).is_file(), "Broken runtime link: " + target)
    for line in read("examples/mcp/analysis.jsonl").splitlines():
        json.loads(line)
    print("Checked runtime metadata, 11 native and 9 browser commands, guide targets and transcript")
    return engine


def smoke():
    """Use the checked packages installed by the native reference pack job."""
    with tempfile.TemporaryDirectory() as directory:
        store = str(Path(directory) / "places")
        for args in [
            ["geo-import", "fixtures/downtown-pois.csv", "--label", "Place", "--key", "name"],
            ["geo-enrich", "--from", "Place", "--predicate", "dwithin", "--distance-m", "100"],
        ]:
            data = subprocess.check_output(["relate", "run", *args, "-d", store, "--json"], cwd=ROOT)
            require(json.loads(data)["status"] == "complete", f"Failed import step: {args[0]}")
        data = subprocess.check_output([sys.executable, "examples/tools/read_prepared.py", store], cwd=ROOT)
        require(json.loads(data)["nearby"] == ["Pioneer Courthouse"], "Unexpected quick-start result")
        replies = subprocess.check_output([sys.executable, "mcp/server.py", "--database", store],
                                          cwd=ROOT, input=read("examples/mcp/analysis.jsonl"), text=True)
        result = next(r["result"] for r in map(json.loads, replies.splitlines()) if r.get("id") == 2)
        record = json.loads(result["content"][0]["text"])
        require(record["recorded"] is False and record["details"]["result"]["lengthM"] == 3,
                "Unexpected read-only MCP substring result")
        print("Verified the prepared-store traversal and read-only MCP request")


def published(engine):
    # Check a content marker as well as HTTP success to catch soft 404s.
    site = "https://johnymontana.github.io/spatially-relate/"
    endpoints = {
        "https://relatedb.ai/": "relate",
        "https://github.com/relatedb/relate/releases/tag/v" + engine: "Release v" + engine,
        site: "Pioneer Courthouse",
        site + "runtime.html": "Choose a runtime",
        site + "javascript.html": "openSpatial",
        site + "notebooks/01-first-queries.html": "relate-db",
    }
    for url, marker in endpoints.items():
        html = subprocess.check_output(["curl", "--fail", "--silent", "--show-error", "--location",
                                        "--retry", "2", "--max-time", "30", url], text=True)
        require(marker in html, "Unexpected page at " + url)
        print("Checked", url)

    # Sample bytes ship separately from the tarball. A soft HTML 404, a
    # changed edition or the wrong binary invalidates the guide evidence.
    for resource, source in {
        "fixtures/downtown-pois.csv": "fixtures/downtown-pois.csv",
        "fixtures/downtown-buildings.geojson": "fixtures/downtown-buildings.geojson",
        "fixtures/osm/contract.osm.pbf": "fixtures/osm/contract.osm.pbf",
        "samples/routing/network.cypher": "examples/routing/network.cypher",
        "samples/roadside/buildings.parquet": "examples/roadside/public/buildings.parquet",
        "samples/terrain/visibility.json": "examples/terrain/native/visibility.json",
    }.items():
        data = subprocess.check_output(["curl", "-fsSL", "--retry", "2", "--max-time", "30", site + resource])
        expected = hashlib.sha256((ROOT / source).read_bytes()).hexdigest()
        require(hashlib.sha256(data).hexdigest() == expected,
                f"Pages sample {resource} does not match {source} (expected SHA-256 {expected})")
        print("Checked sample", resource, expected)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--published", action="store_true")
    parser.add_argument("--smoke", action="store_true")
    args = parser.parse_args()
    version = check()
    if args.smoke:
        smoke()
    if args.published:
        published(version)
