"""The question set, and what in the store each question's ground truth uses.

`questions.json` is the data: for every question an id, a category, the
question text, the Cypher that computes its ground truth on the built `pdx`
store, the answer type and a tolerance. This module loads it and classifies
each question by whether its ground-truth Cypher touches anything that
`geo-enrich` or `geo-route` wrote.
"""

from __future__ import annotations

import json
import os
import re

HERE = os.path.dirname(os.path.abspath(__file__))
QUESTIONS = os.path.join(HERE, "questions.json")
GROUND_TRUTH = os.path.join(HERE, "ground_truth.json")
#: The built store, as `examples/tools/build_data.sh pdx` leaves it.
STORE = os.path.normpath(os.path.join(HERE, "..", "data", "pdx"))
#: Where `raw_store.py` puts the raw view unless told otherwise (gitignored).
RAW_STORE = os.path.join(HERE, "stores", "pdx-raw")

ANSWER_TYPES = ("integer", "number", "string", "set", "list", "time")

# What geo-enrich and geo-route write (docs/conventions.md, "Relationship
# vocabulary" and "Routing results"). IN_WALKSHED is the `--type` the pdx
# build gives its walk-shed joins. Everything else in the store was written
# by an importer (overture-to-graph, gtfs-to-graph, geo-import).
ENRICH_RELATIONSHIPS = (
    "TOUCHES", "INTERSECTS", "OVERLAPS", "CROSSES", "WITHIN", "CONTAINS", "COVERS", "COVERED_BY", "EQUALS",
    "NEAR", "IN_CELL", "ADJACENT", "IN_WALKSHED",
)  # fmt: skip
ROUTE_RELATIONSHIPS = (
    "NEAREST_NODE", "NETWORK_DISTANCE", "NEAREST_FACILITY", "ROUTE_STEP", "REACHABLE", "ISOCHRONE_OF",
)  # fmt: skip
DERIVED_LABELS = ("Isochrone", "RoutePath", "H3Cell")
DERIVED_TOOLS = ("geo-enrich", "geo-route")

_DERIVED = re.compile(
    r":(?:%s)\b" % "|".join(ENRICH_RELATIONSHIPS + ROUTE_RELATIONSHIPS + DERIVED_LABELS)
)


def enrichment_used(cypher: str) -> list[str]:
    """The relationship types and labels written by geo-enrich or geo-route
    that a statement names, in order of first use. Empty for a statement that
    reads only what the importers wrote."""
    seen: list[str] = []
    for match in _DERIVED.finditer(cypher):
        name = match.group(0)[1:]
        if name not in seen:
            seen.append(name)
    return seen


def load(path: str = QUESTIONS) -> dict:
    """The question file, each question given `enrichment`: what its
    ground-truth Cypher uses of the enrichment (empty: a control, answerable
    by the same Cypher on the raw store)."""
    with open(path, encoding="utf-8") as f:
        data = json.load(f)
    ids = set()
    for q in data["questions"]:
        if q["id"] in ids:
            raise ValueError(f"duplicate question id {q['id']}")
        ids.add(q["id"])
        if q["answer_type"] not in ANSWER_TYPES:
            raise ValueError(f"{q['id']}: unknown answer type {q['answer_type']!r}")
        q.setdefault("tolerance", {})
        q["enrichment"] = enrichment_used(q["cypher"])
    return data


def load_ground_truth(path: str = GROUND_TRUTH) -> dict:
    with open(path, encoding="utf-8") as f:
        return json.load(f)


def clock(seconds: float) -> str:
    """Seconds since the service day's midnight as HH:MM:SS (may pass 24)."""
    seconds = int(round(seconds))
    return f"{seconds // 3600:02d}:{seconds % 3600 // 60:02d}:{seconds % 60:02d}"
