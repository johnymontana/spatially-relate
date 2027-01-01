"""Build a counts-only support record from one private JSON summary via stdin."""

from hashlib import sha256
import json
import sys

TOOLS = {
    "geo-import",
    "geo-enrich",
    "geo-export",
    "geo-analyze",
    "geo-inspect",
    "geo-describe",
    "geo-route",
    "osm-to-graph",
    "overture-to-graph",
    "gtfs-to-graph",
    "parcel-to-graph",
}
STATUSES = {"complete", "dry-run", "window", "capacity", "failed", "cancelled"}
COUNTERS = {
    "rowsSent",
    "nodesCreated",
    "relationshipsCreated",
    "skipped",
    "propertiesSet",
    "elapsedMs",
}


def support(record):
    """No arbitrary strings pass through, even from exceptions or operator-supplied tags."""
    if not isinstance(record, dict):
        raise ValueError("Expected one run summary")
    source = record.get("source")
    result = {
        "profile": "support-counts-v1",
        "originalEvidence": False,
        "omitted": [
            "geography",
            "paths",
            "URLs",
            "timestamps",
            "queries",
            "keys",
            "measurements",
            "messages",
            "arguments",
            "samples",
            "continuations",
            "outputs",
        ],
    }
    for field, allowed in [("tool", TOOLS), ("status", STATUSES)]:
        value = record.get(field)
        result[field] = value if isinstance(value, str) and value in allowed else "unknown"
    if isinstance(source, str) and source:
        result["sourceDigest"] = sha256(source.encode()).hexdigest()[:16]
    result["counts"] = {
        k: v for k, v in record.items() if k in COUNTERS and type(v) is int and 0 <= v < 2**63
    }
    return result


def main():
    try:
        data = sys.stdin.buffer.read(8 * 1024**2 + 1)
        if len(data) > 8 * 1024**2:
            raise ValueError()
        print(json.dumps(support(json.loads(data)), sort_keys=True))
    except (RecursionError, ValueError, UnicodeError):
        raise SystemExit("Supply one private JSON summary of at most 8 MiB") from None


if __name__ == "__main__":
    main()
