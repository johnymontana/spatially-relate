"""In-process client for the four-place quick start, with no CLI dependency."""

import argparse
import json

import relate

NEIGHBOURS = (
    "MATCH (a:Place {key: $key})-[:NEAR]-(b:Place) "
    "RETURN DISTINCT b.key AS id ORDER BY id"
)


def neighbours(snapshot, origin):
    return [row["id"] for row in snapshot.execute(NEIGHBOURS, {"key": origin})]


def read(path, origin, operation="neighbours"):
    if operation != "neighbours":
        raise ValueError(
            "Unavailable in this read-only client. Prepare the analysis on a host "
            "with the spatial extensions and transfer the closed store."
        )
    db = relate.connect(str(path), read_only=True)
    try:
        return {"origin": origin, "nearby": neighbours(db, origin)}
    finally:
        db.close()


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("store")
    parser.add_argument("--origin", default="Pioneer Square")
    parser.add_argument("--operation", default="neighbours")
    args = parser.parse_args()
    try:
        print(json.dumps(read(args.store, args.origin, args.operation)))
    except ValueError as exc:
        parser.error(str(exc))
