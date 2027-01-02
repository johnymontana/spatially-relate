"""Local MCP stdio server for installed spatially-relate command extensions."""

import argparse
from concurrent.futures import ThreadPoolExecutor
import json
import os
import math
import re
from pathlib import Path
import subprocess
import sys
import tempfile
import threading

ROOT = Path(__file__).resolve().parents[1] / "extensions"
MANIFESTS = Path(__file__).resolve().parent / "manifests"  # only in the published package
PROTOCOL = "2025-06-18"
MAX_LINE = 32 * 1024 * 1024
OPERATIONS = {
    "buffer": "features, radiusM",
    "union": "features (group on each input polygon)",
    "clip": "features, masks",
    "difference": "features, masks",
    "simplify": "features, toleranceM, preserveShared?",
    "corridor": "line, radiusM",
    "substring": "line, start, end, unit?",
    "project": "line, points, radiusM",
    "overlay": "routes, targets, toleranceM, clip?",
    "overlay-windows": "input (overlay), segments?",
    "interior-metres": "rows (encounters)",
    "assess-crossing": "pair, occurrence, atM, lengthM, toleranceM, assertions, reverse?",
    "feature-page": "label, properties?, join?, after?, limit?",
    "points": "band, data, valid?, input, limits?",
    "profile": "band, data, valid?, input, limits?",
    "zones": "band, data, valid?, input, limits?",
    "point-series": "band, data, valid?, input (points, along, select?, reduce?, series?), limits?",
    "zone-series": "band, data, valid?, input (zones, along, select?, reduce?, weights?), limits?",
    "visibility": "band, data, valid?, input, limits?",
    "horizon": "band, data, valid?, input, limits?",
    "surface-from-height": "ground, height, input, limits?",
}
ROUTES = ["waypoints", "alternatives", "match-track", "access"]
ROUTING_FLAGS = "turns turn-penalties network-revision coverage node-label edge-type profile weight speed-mps snap-mode prorate-custom max-snap-m any-component".split()
FLAG_TYPES = {
    "integer": {"type": "integer"},
    "string": {"type": "string"},
    "boolean": {"type": "boolean"},
    "repeatable": {"type": "array", "items": {"type": "string"}},
}


def manifest(package):
    bundled = MANIFESTS / f"{package}.json"
    path = bundled if bundled.is_file() else ROOT / package / "package/extension.json"
    return json.loads(path.read_text(encoding="utf8"))


def catalogue(sources, releases, allow_writes, grant=None):
    """Use the shipped flag types, exposing only selected capabilities."""
    tools = {}

    def add(package, description, fields, required=(), *, extra=None, writes=False):
        supported = {f["name"]: FLAG_TYPES[f["kind"]] for f in manifest(package)["flags"]}
        properties = {flag: supported[flag] for flag in fields}
        properties.update(extra or {})
        tools[package] = {
            "name": package, "description": description,
            "inputSchema": {"type": "object", "properties": properties,
                            "required": list(required), "additionalProperties": False},
            "annotations": {"readOnlyHint": not writes, "destructiveHint": writes,
                            "openWorldHint": False},
        }

    add("geo-analyze", "Read-only geometry, raster and store queries. Pass a JSON request object. "
        + ". ".join(f"{op} ({args})" for op, args in OPERATIONS.items()), [], ["operation", "request"],
        extra={"operation": {"type": "string", "enum": list(OPERATIONS)}, "request": {"type": "object"}})
    add("geo-route", "Route through ordered stops, find alternatives or match a local track. "
        "For access use request.from, to and profile on directed AccessPoint links. "
        "Use request.stops (keys or [x,y]), or request.track (GeoJSON or GPX text). "
        "Optional request.closed lists positions. Use snap-mode edge for segment positions. "
        "Inspect details.diagnostics for caller-declared coverage, omitted access and turn coverage. Opt in with turns for waypoints and alternatives.",
        ROUTING_FLAGS, ["mode", "request"], extra={
            "mode": {"type": "string", "enum": ROUTES}, "request": {"type": "object"}})
    add("geo-describe", "Inspect the store or measure property coverage.",
        "label field rel-type inferred-field length-weighted runs".split())
    enrich = "from to min-score match-margin distance-m bbox from-cursor from-limit".split()
    if allow_writes:
        enrich += ("predicate type scope facts k res props directed "
                   "tolerance-m geometry dry-run").split()
    add("geo-enrich", "Propose cross-source matches." + (
        " Other predicates write relationships. Pass scope and facts as JSON strings for managed partitions."
        if allow_writes else " The predicate is fixed to match."), enrich, ["from", "to"], writes=allow_writes)
    if sources or releases:
        source = {"source": {"type": "string", "enum": list(sources)}}
        if sources:
            add("geo-inspect", "Inspect a configured source without importing.",
                "layer srid frame sample full bbox wkt-column lon-column lat-column types".split(),
                ["source"], extra=source)
        def importer(name, description, fields, *required):
            names = list(sources)
            if name == "overture-to-graph":
                names.extend(releases)
            if not names:
                return
            controls = ["max-features", "max-transfer-bytes", "max-decoded-bytes"]
            if allow_writes:
                controls.append("plan")
            add(name, description + (" Set plan to false to import." if allow_writes else " Planning only."),
                fields.split() + controls, ["source", *required],
                extra={"source": {"type": "string", "enum": names}}, writes=allow_writes)
            if name == "overture-to-graph" and releases:
                tools[name]["annotations"]["openWorldHint"] = True

        importer("overture-to-graph", "Plan an Overture import from a configured source. Pinned releases require bbox or polygon.",
                 "theme type field provenance intervals polygon bbox max-rows offset raw-props "
                 "subtypes segment-nodes simplify-m max-vertices", "theme")
        importer("geo-import", "Plan a file import.",
                 "label layer key srid wkt-column lon-column lat-column types simplify-m max-vertices h3 bbox "
                 "limit offset no-point-index props flatten strict frame floor frame-origin frame-bearing")
        importer("osm-to-graph", "Plan an OSM import with optional way tags.",
                 "network bbox no-simplify pois way-tag tags turn-restrictions max-ways offset")
        importer("gtfs-to-graph", "Plan a transit feed import.",
                 "date transfer-m walk-to walk-max-m time-expanded max-trips offset")
        # --polygon can name a local file, which a client must not choose.
        importer("parcel-to-graph", "Plan an import of normalised parcel files by area code or box.",
                 "area bbox max-rows offset label field owners history sales raw-props provenance "
                 "simplify-m max-vertices strict")
    if grant:
        alias, label = grant
        add("geo-import", "Plan one configured source. Pass plan=false to write only this label.",
            ["key", "plan", "max-features", "max-transfer-bytes", "max-decoded-bytes"],
            ["source", "label"], writes=True, extra={
                "source": {"type": "string", "enum": [alias]},
                "label": {"type": "string", "enum": [label]},
            })
    return tools


def validate(args, schema):
    if not isinstance(args, dict):
        raise ValueError("Expected a JSON arguments object")
    for field in schema["required"]:
        if field not in args:
            raise ValueError(f"Missing argument {field}")
    for field, value in args.items():
        spec = schema["properties"].get(field)
        if not spec:
            raise ValueError("Unknown argument")
        expected = {"string": str, "object": dict, "boolean": bool, "array": list, "integer": int}
        if type(value) is not expected[spec["type"]] or ("enum" in spec and value not in spec["enum"]):
            raise ValueError(f"Invalid argument {field}")
        if spec["type"] == "object":
            continue
        for item in value if isinstance(value, list) else [value]:
            if isinstance(value, list) and not isinstance(item, str):
                raise ValueError(f"Expected strings for {field}")
            if isinstance(item, str) and (item.startswith(("--", "@", "-d")) or "\0" in item):
                raise ValueError(f"Invalid flag value for {field}")


def command(config, name, arguments, directory):
    argv = [config.relate, "run", name, "--json", "-d", config.database]
    args = dict(arguments)
    if name == "geo-enrich":
        args.setdefault("predicate", "match")
    if "source" in args and name != "geo-inspect":
        args.setdefault("plan", True)
    if "source" in args:
        source = args.pop("source")
        if source in config.releases:
            if not args.get("bbox") and not args.get("polygon"):
                raise ValueError("A pinned release requires --bbox or --polygon")
            argv.extend(["--release", config.releases[source]])
        else:
            argv.append(config.sources[source])
    if "request" in args:
        # Keep private tracks off process listings and avoid OS argv size limits.
        path = directory / "request.json"
        path.write_text(json.dumps(args.pop("request"), allow_nan=False, ensure_ascii=False, separators=(",", ":")), encoding="utf8")
        argv.extend(["--request", "@" + str(path)])
    for key, value in args.items():
        if isinstance(value, bool):
            if value:
                argv.append("--" + key)
        else:
            for item in value if isinstance(value, list) else [value]:
                argv.extend(["--" + key, str(item)])
    return argv


def send(**message):
    payload = json.dumps({"jsonrpc": "2.0", **message}, allow_nan=False, separators=(",", ":"))
    with OUTPUT:
        print(payload, flush=True)


OUTPUT = threading.Lock()


def invoke(config, name, args, directory, cancel, token):
    argv = command(config, name, args, directory)
    stop, events = directory / "cancel", directory / "progress"
    env = dict(os.environ, RELATE_AGENT_MODE="0", DO_NOT_TRACK="1", RELATE_TELEMETRY="0", RELATE_GEO_CANCEL_FILE=str(stop),
               RELATE_GEO_PROGRESS_FILE=str(events))
    last = {}
    offset = 0
    sequence = 0
    with subprocess.Popen(argv, stdin=subprocess.DEVNULL, stdout=subprocess.PIPE, stderr=subprocess.PIPE,
                          env=env) as child:
        while True:
            if cancel.is_set() and not stop.exists():
                stop.touch()
            try:
                stdout, stderr = child.communicate(timeout=0.1)
                done = True
            except subprocess.TimeoutExpired:
                done = False
            if events.is_file():
                with events.open("rb") as stream:
                    stream.seek(offset)
                    for line in stream:
                        if not line.endswith(b"\n"):
                            break
                        offset += len(line)
                        last = json.loads(line)
                        if token is not None:
                            sequence += 1
                            send(method="notifications/progress", params={
                                "progressToken": token, "progress": sequence,
                                "message": f"{name} {last['phase']} ({last['rowsSent']} rows confirmed)"})
            if done:
                break
    if child.returncode:
        # Child errors can quote the operator's local path, request or rejected row.
        detail = "Operation cancelled" if cancel.is_set() else "Extension failed"
        raise ValueError(f"{detail} ({last.get('rowsSent', 0)} confirmed rows)")
    return json.loads(stdout)


def call(config, tools, rpc_id, params, cancel):
    try:
        if cancel.is_set():
            raise ValueError("Operation cancelled before execution")
        name = params.get("name")
        if not isinstance(name, str) or name not in tools:
            raise ValueError("Unknown spatial tool")
        args = params.get("arguments", {})
        validate(args, tools[name]["inputSchema"])
        meta = params.get("_meta")
        token = meta.get("progressToken") if isinstance(meta, dict) else None
        if token is not None and (type(token) not in (str, int, float) or (isinstance(token, float) and not math.isfinite(token))):
            raise ValueError("Invalid progressToken")
        with tempfile.TemporaryDirectory(prefix="spatial-mcp-") as folder:
            summary = invoke(config, name, args, Path(folder), cancel, token)
        result = {"content": [{"type": "text", "text": json.dumps(summary, separators=(",", ":"))}],
                  "structuredContent": summary, "isError": False}
    except (OSError, ValueError, RecursionError) as exc:
        message = "Local storage or process error" if isinstance(exc, OSError) else str(exc)
        result = {"content": [{"type": "text", "text": message}], "isError": True}
    send(id=rpc_id, result=result)


def serve(config):
    tools = catalogue(config.sources, config.releases, config.allow_writes, config.grant)
    pending = {}
    negotiated = initialized = False
    # Serialize calls per store. The reader remains free to cancel queued or active work.
    with ThreadPoolExecutor(max_workers=1) as worker:
        while line := sys.stdin.buffer.readline(MAX_LINE + 1):
            if len(line) > MAX_LINE:
                while line and not line.endswith(b"\n"):
                    line = sys.stdin.buffer.readline(MAX_LINE + 1)
                send(id=None, error={"code": -32600, "message": "MCP line exceeds 32 MiB"})
                continue
            try:
                msg = json.loads(line)
            except (ValueError, RecursionError):
                send(id=None, error={"code": -32700, "message": "Invalid JSON"})
                continue
            pending = {i: job for i, job in pending.items() if not job[0].done()}
            if not isinstance(msg, dict) or msg.get("jsonrpc") != "2.0" or not isinstance(msg.get("method"), str):
                send(id=None, error={"code": -32600, "message": "Invalid request"})
                continue
            method, params = msg["method"], msg.get("params", {})
            if "id" not in msg:
                if method == "notifications/initialized" and negotiated:
                    initialized = True
                elif method == "notifications/cancelled" and isinstance(params, dict):
                    target = params.get("requestId")
                    if type(target) in (str, int) and target in pending:
                        pending[target][1].set()
                continue
            rpc_id = msg["id"]
            if type(rpc_id) not in (str, int) or rpc_id in pending:
                send(id=None, error={"code": -32600, "message": "Invalid or duplicate request id"})
            elif not isinstance(params, dict):
                send(id=rpc_id, error={"code": -32602, "message": "Expected an object"})
            elif method == "initialize":
                negotiated = True
                send(id=rpc_id, result={"protocolVersion": PROTOCOL, "capabilities": {"tools": {}},
                     "serverInfo": {"name": "spatially-relate", "version": manifest("geo-analyze")["version"]}})
            elif method == "ping":
                send(id=rpc_id, result={})
            elif not initialized:
                send(id=rpc_id, error={"code": -32002, "message": "Initialize the session first"})
            elif method == "tools/list":
                send(id=rpc_id, result={"tools": list(tools.values())})
            elif method == "tools/call":
                if len(pending) >= 16 or len(line) + sum(job[2] for job in pending.values()) > MAX_LINE * 2:
                    send(id=rpc_id, error={"code": -32000, "message": "Operation queue full"})
                    continue
                cancel = threading.Event()
                future = worker.submit(call, config, tools, rpc_id, params, cancel)
                pending[rpc_id] = (future, cancel, len(line))
            else:
                send(id=rpc_id, error={"code": -32601, "message": "Method not found"})


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--database", required=True, type=Path)
    parser.add_argument("--source", action="append", default=[], metavar="NAME=PATH",
                        help="Make a trusted local source available by alias")
    parser.add_argument("--release-source", action="append", default=[], metavar="NAME=YYYY-MM-DD.N",
                        help="Allow Overture network requests for this pinned public release")
    writes = parser.add_mutually_exclusive_group()
    writes.add_argument("--allow-import", metavar="SOURCE=LABEL",
                        help="Allow geo-import writes only for one local alias and label")
    writes.add_argument("--allow-writes", action="store_true", help="Enable local imports and enrichment")
    config = parser.parse_args()
    config.database = config.database.resolve()
    config.relate = os.environ.get("RELATE_BIN", "relate")
    config.sources = {}
    for spec in config.source:
        name, sep, path = spec.partition("=")
        if not sep or not name.isidentifier() or name in config.sources or not path or not Path(path).exists():
            parser.error("Each --source must name a distinct alias and an existing local path")
        config.sources[name] = Path(path).resolve()
    config.releases = {}
    for spec in config.release_source:
        name, _, release = spec.partition("=")
        if (not name.isidentifier() or name in config.sources or name in config.releases
                or not re.fullmatch(r"[0-9]{4}-[0-9]{2}-[0-9]{2}\.[0-9]+", release)):
            parser.error("Each --release-source must name a distinct alias and a pinned Overture release")
        config.releases[name] = release
    config.grant = None
    if config.allow_import is not None:
        alias, _, label = config.allow_import.partition("=")
        if alias not in config.sources or not re.fullmatch(r"[A-Za-z][A-Za-z0-9_]{0,63}", label):
            parser.error("--allow-import requires an existing local alias and a simple label")
        config.grant = (alias, label)
    serve(config)


if __name__ == "__main__":
    main()
