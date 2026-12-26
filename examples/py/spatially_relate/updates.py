"""Bounded OSM changes and complete normalized Overture editions. No transport."""

from hashlib import sha256
import json
import math
from pathlib import Path
import re
from tempfile import TemporaryDirectory

from .history import _geometry


class RebuildRequired(ValueError):
    """Do not apply this change to the current edition."""


def require(test, why):
    if not test:
        raise RebuildRequired(why)


def digest(data):
    raw = json.dumps(data, sort_keys=True, separators=(",", ":"), allow_nan=False).encode()
    require(len(raw) <= 8 * 1024 * 1024, "selection over 8 MiB")
    return sha256(raw).hexdigest()


def name(value):
    require(
        isinstance(value, str) and re.fullmatch(r"[A-Za-z0-9_-][A-Za-z0-9_.-]{0,127}", value),
        "invalid identifier",
    )
    return value


def publish(root, manifest, verify):
    """Single-writer activation. A failed verify cannot replace the current pointer."""
    root = Path(root)
    root.mkdir(exist_ok=True)
    key = digest(manifest)
    slot = root / key
    pointer = root / "current.json"
    require(not slot.is_symlink(), "unexpected generation link")
    if pointer.exists() and json.loads(pointer.read_text()) == key:
        require(
            slot.is_dir() and json.loads((slot / "manifest.json").read_text()) == manifest,
            "missing current generation",
        )
        return slot
    with TemporaryDirectory(dir=root) as tmp:
        stage = Path(tmp) / "candidate"
        stage.mkdir()
        verify(stage)
        (stage / "manifest.json").write_text(json.dumps(manifest, sort_keys=True))
        # Never silently reuse a non-current generation left by a prior attempt.
        require(not slot.exists(), "inspect existing inactive generation")
        stage.rename(slot)
        path = Path(tmp) / "next"
        path.write_text(json.dumps(key))
        path.replace(pointer)
    return slot


def osm_objects(objects):
    require(len(objects) <= 10000, "extract too large")
    digest(objects)
    for key, row in objects.items():
        require(
            re.fullmatch("[nwr][1-9][0-9]{0,15}", key)
            and type(row["version"]) is int
            and row["version"] >= 1,
            "invalid object",
        )
        if key.startswith("n"):
            require(set(row) == {"version", "xy"} and len(row["xy"]) == 2, "expected node")
            x, y = row["xy"]
            require(
                all(type(v) in (int, float) and math.isfinite(v) for v in [x, y])
                and -180 <= x <= 180
                and -90 <= y <= 90,
                "expected WGS84",
            )
        elif key.startswith("w"):
            require(
                set(row) == {"version", "nodes", "oneway"} and row["oneway"] in ("yes", "no", "-1"),
                "unsupported road",
            )
            nodes = row["nodes"]
            require(
                2 <= len(nodes) <= 1000 and all(n.startswith("n") and n in objects for n in nodes),
                "missing node or invalid way",
            )
        else:
            require(
                set(row) == {"version", "from", "via", "to", "rule"}
                and row["rule"] in {"no_left_turn", "only_straight_on", "no_right_turn"},
                "unsupported restriction",
            )
            for role in ["from", "to"]:
                way = row[role]
                require(
                    way.startswith("w") and way in objects and row["via"] in objects[way]["nodes"],
                    "missing way or disconnected turn",
                )


def impacted(before, after, changed):
    # A way joining/leaving a shape node may split or combine a neighbour.
    nodes = {k for k in changed if k.startswith("n")}
    ways = {k for k in changed if k.startswith("w")}
    turns = {k for k in changed if k.startswith("r")}
    for graph in (before, after):
        for key in changed & graph.keys():
            if key.startswith("w"):
                nodes.update(graph[key]["nodes"])
    for graph in (before, after):
        ways.update(
            k for k, v in graph.items() if k.startswith("w") and nodes.intersection(v["nodes"])
        )
    for graph in (before, after):
        turns.update(
            k
            for k, v in graph.items()
            if k.startswith("r") and (v["via"] in nodes or {v["from"], v["to"]} & ways)
        )
    return sorted(nodes | ways | turns)


def apply_osm(active, batch):
    """Apply a contiguous normalized OSC sequence without mutating the active edition."""
    osm_objects(active["objects"])
    require(
        set(batch) == {"region", "sequence", "events", "sourceDigest", "resultDigest"}
        and batch["region"] == name(active["region"]),
        "wrong extract",
    )
    seq = batch["sequence"]
    require(type(seq) is int and seq > 0 and 1 <= len(batch["events"]) <= 1000, "invalid sequence")
    stamp = digest(batch)
    receipts = active.get("receipts", {})
    if str(seq) in receipts:
        require(receipts[str(seq)] == stamp, "conflicting duplicate")
        return active, []
    original = active["objects"]
    require(
        seq == active["sequence"] + 1 and batch["sourceDigest"] == digest(original),
        "gap or wrong base",
    )
    objects = dict(original)
    changed = set()
    for event in batch["events"]:
        k, op = event["key"], event["op"]
        require(
            k not in changed
            and op in {"create", "modify", "delete"}
            and (op == "create") == (k not in original),
            "unexpected operation",
        )
        changed.add(k)
        version = original[k]["version"] + 1 if k in original else 1
        if op == "delete":
            require(
                set(event) == {"key", "op", "version"} and event["version"] == version,
                "invalid deletion",
            )
            del objects[k]
        else:
            require(
                set(event) == {"key", "op", "row"} and event["row"]["version"] == version,
                "invalid object version",
            )
            objects[k] = event["row"]
    osm_objects(objects)
    require(digest(objects) == batch["resultDigest"], "failed current extract verification")
    updated = {
        **active,
        "sequence": seq,
        "objects": objects,
        "receipts": {**receipts, str(seq): stamp},
    }
    return updated, impacted(original, objects, changed)


def recover_osm(active, checkpoint, expected_digest):
    """Start a new sequence only from a trusted full snapshot. Invalidate all keys."""
    require(
        set(checkpoint) == {"region", "sequence", "objects"}
        and checkpoint["region"] == active["region"]
        and type(checkpoint["sequence"]) is int
        and checkpoint["sequence"] > active["sequence"]
        and digest(checkpoint) == expected_digest,
        "unverified recovery snapshot",
    )
    osm_objects(checkpoint["objects"])
    return checkpoint, sorted(set(active["objects"]) | set(checkpoint["objects"]))


def inspect_edition(data):
    digest(data)
    policy = data["selection"]
    require(
        set(policy) == {"coverage", "fields", "crs", "schema"}
        and policy["crs"] == "CRS84"
        and policy["schema"] == "regional-1",
        "incompatible projection or schema",
    )
    name(data["release"])
    require(
        data["available"] is True
        and data["complete"] is True
        and data["attribution"]
        and len(data["features"]) <= 10000,
        "expired or incomplete selection",
    )
    require(digest(data["features"]) == data["inventory"], "incomplete inventory")
    rows = {}
    for feature in data["features"]:
        region, theme = feature["region"], feature["theme"]
        require(
            region in policy["coverage"]
            and theme in policy["fields"]
            and theme in {"buildings", "places", "transportation"},
            "unexpected scope",
        )
        key = "/".join(map(name, [region, theme, feature["id"]]))
        require(
            key not in rows and set(feature) == {"id", "region", "theme", "geometry", "properties"},
            "duplicate or invalid feature",
        )
        require(set(feature["properties"]) == set(policy["fields"][theme]), "field drift")
        _geometry(feature["geometry"])
        rows[key] = (
            digest(["geometry-v1", feature["geometry"]]),
            digest(["properties-v1", feature["properties"]]),
        )
    return rows


def compare(old, new, *, successors=None):
    """Preview scoped changes. A split is only as strong as its reviewed crosswalk."""
    before, after = inspect_edition(old), inspect_edition(new)
    require(old["selection"] == new["selection"], "coverage, schema or field policy mismatch")
    require(
        old["release"] != new["release"]
        or (before == after and old["attribution"] == new["attribution"]),
        "release drift",
    )
    added = after.keys() - before.keys()
    removed = before.keys() - after.keys()
    updates = {}
    for k in sorted(before.keys() & after.keys()):
        changes = [
            part for part, a, b in zip(["geometry", "properties"], before[k], after[k]) if a != b
        ]
        if changes:
            updates[k] = changes
    changed = added | removed | updates.keys()
    split = {}
    ambiguous = {}
    mappings = successors or {}
    counts = {}
    for targets in mappings.values():
        for k in targets:
            counts[k] = counts.get(k, 0) + 1
    for source, targets in mappings.items():
        require(source in removed and all(t in added for t in targets), "unresolved review mapping")
        verified = len(targets) > 1 and all(
            counts[k] == 1 and k.rsplit("/", 1)[0] == source.rsplit("/", 1)[0] for k in targets
        )
        (split if verified else ambiguous)[source] = sorted(targets)
    scopes = sorted({k.rsplit("/", 1)[0] for k in changed})
    return {
        "base": old["release"],
        "release": new["release"],
        "attribution": new["attribution"],
        "added": sorted(added),
        "removed": sorted(removed),
        "changed": updates,
        "split": split,
        "ambiguous": ambiguous,
        "scopes": scopes,
        "newScopes": sorted(set(scopes) - {k.rsplit("/", 1)[0] for k in before}),
        "staleRegions": sorted({k.split("/")[0] for k in changed}),
    }
