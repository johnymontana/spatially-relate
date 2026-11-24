#!/usr/bin/env python3
"""Names and matches for the "Same place, two names" store.

The packages do the imports and the spatial join: ``osm-to-graph`` reads the
OpenStreetMap points of interest, ``overture-to-graph`` the Overture places,
and ``geo-enrich --predicate dwithin`` writes every pair within the radius
as a ``CANDIDATE`` relationship with ``distanceM``. Three things no package
does are done here, through ``relate-db``:

``relabel``
    Both importers write their points of interest as ``(:Place)``. This
    moves the OpenStreetMap ones to ``(:OsmPoi)`` before the Overture import
    (one statement: ``SET p:OsmPoi REMOVE p:Place``) and gives the new label
    the key and point indexes the importers give theirs.

``names``
    Scores the two names of every candidate pair. Each name is normalised
    and stored on its node as ``nameNorm``:

    1. Unicode NFKD, combining marks dropped (``é`` becomes ``e``);
    2. lower case;
    3. ``&`` becomes `` and ``; apostrophes (``'`` and ``’``) are removed;
    4. every run of characters other than ``a-z`` and ``0-9`` becomes one
       space, and the ends are trimmed.

    ``nameSim`` on the relationship is the Sørensen-Dice coefficient of the
    two normalised names' character bigrams, spaces removed first and each
    bigram counted as often as it occurs: twice the number shared, over the
    number in both. 1 is the same string; "starbucks" against "starbucks
    coffee company" is 0.55. Rounded to four decimals.

``match``
    Decides, in Cypher over the candidates (the statements are below, and
    in ``docs/recipes/conflation.md``):

    - a candidate *passes* by ``name`` when ``nameSim >= 0.8``, or by
      ``leading words`` when ``nameSim >= 0.4`` and one normalised name is
      the other followed by more words ("matta" and "matta cafe bar");
    - a passing candidate is accepted, and stored as ``SAME_AS``, when it is
      the best one of both its ends: highest ``nameSim``, then shortest
      ``distanceM``, then lowest key. So a match is one to one;
    - what a person should look at is stored as ``REVIEW`` with a
      ``reason``: ``taken`` for a passing candidate that lost an end to
      another match, ``similar name`` for the best candidate, of at least
      0.5, of an OpenStreetMap point that matched nothing.

    Addresses are not used to match, so they can check the result: the
    summary counts the accepted pairs whose two house numbers agree.

Usage::

    make_conflation.py relabel <store>
    make_conflation.py names <store>
    make_conflation.py match <store>
"""

import collections
import re
import sys
import unicodedata

import relate

#: A candidate passes on its names alone at this similarity.
NAME = 0.8
#: ...or at this one, when one name is the other's leading words.
LEADING = 0.4
#: An unmatched point's best candidate is worth a look from here.
SIMILAR = 0.5

_BATCH = 2000


def _rows(conn, cypher, **params):
    return [dict(zip(r.keys(), r.values())) for r in conn.execute(cypher, params)]


# --- relabel -----------------------------------------------------------------


def relabel(store_dir):
    conn = relate.connect(store_dir)
    try:
        if _rows(conn, "MATCH (p:OsmPoi) RETURN count(p) AS n")[0]["n"]:
            raise SystemExit("relabel: the store already has :OsmPoi nodes")
        _rows(conn, "MATCH (p:Place) SET p:OsmPoi REMOVE p:Place")
        # The indexes the importers create for a label they write.
        _rows(conn, "CREATE INDEX `OsmPoi_key` IF NOT EXISTS FOR (n:OsmPoi) ON (n.key)")
        _rows(conn, "CREATE POINT INDEX `OsmPoi_loc` IF NOT EXISTS FOR (n:OsmPoi) ON (n.loc)")
        got = _rows(
            conn,
            "MATCH (p:OsmPoi) RETURN count(p) AS points, count(p.name) AS named",
        )[0]
        left = _rows(conn, "MATCH (p:Place) RETURN count(p) AS n")[0]["n"]
    finally:
        conn.close()
    if left:
        raise SystemExit("relabel: {} nodes are still :Place".format(left))
    print("relabelled {points} :Place nodes as :OsmPoi ({named} with a name)".format(**got))


# --- names -------------------------------------------------------------------


def normalise(name):
    """The normal form of a name (steps 1 to 4 of the module docstring)."""
    s = unicodedata.normalize("NFKD", name)
    s = "".join(c for c in s if not unicodedata.combining(c)).lower()
    s = s.replace("&", " and ").replace("'", "").replace("’", "")
    return " ".join(re.sub(r"[^a-z0-9]+", " ", s).split())


def _bigrams(s):
    s = s.replace(" ", "")
    if len(s) < 2:
        return collections.Counter([s] if s else [])
    return collections.Counter(s[i : i + 2] for i in range(len(s) - 1))


def similarity(a, b):
    """Sørensen-Dice over the character bigrams of two normalised names."""
    x, y = _bigrams(a), _bigrams(b)
    total = sum(x.values()) + sum(y.values())
    return 2 * sum((x & y).values()) / total if total else 0.0


def names(store_dir):
    conn = relate.connect(store_dir)
    try:
        norm = {}
        for label in ("OsmPoi", "Place"):
            rows = [
                {"key": r["key"], "norm": normalise(r["name"])}
                for r in _rows(
                    conn,
                    "MATCH (n:{}) WHERE n.name IS NOT NULL RETURN n.key AS key, n.name AS name".format(label),
                )
            ]
            # A name with no letter or digit left has no normal form.
            rows = [r for r in rows if r["norm"]]
            for i in range(0, len(rows), _BATCH):
                _rows(
                    conn,
                    "UNWIND $rows AS row MATCH (n:{} {{key: row.key}}) SET n.nameNorm = row.norm".format(label),
                    rows=rows[i : i + _BATCH],
                )
            norm[label] = {r["key"]: r["norm"] for r in rows}
            print("normalised {} :{} names".format(len(rows), label))
        pairs = _rows(
            conn,
            "MATCH (o:OsmPoi)-[c:CANDIDATE]->(p:Place) RETURN o.key AS o, p.key AS p",
        )
        scored = [
            {
                "o": r["o"],
                "p": r["p"],
                "sim": round(
                    similarity(norm["OsmPoi"].get(r["o"], ""), norm["Place"].get(r["p"], "")), 4
                ),
            }
            for r in pairs
        ]
        for i in range(0, len(scored), _BATCH):
            _rows(
                conn,
                "UNWIND $rows AS row "
                "MATCH (o:OsmPoi {key: row.o})-[c:CANDIDATE]->(p:Place {key: row.p}) "
                "SET c.nameSim = row.sim",
                rows=scored[i : i + _BATCH],
            )
        unscored = _rows(
            conn, "MATCH (:OsmPoi)-[c:CANDIDATE]->(:Place) WHERE c.nameSim IS NULL RETURN count(c) AS n"
        )[0]["n"]
    finally:
        conn.close()
    if unscored:
        raise SystemExit("names: {} candidates were left without nameSim".format(unscored))
    print("scored {} candidate pairs".format(len(scored)))


# --- match -------------------------------------------------------------------

# `b` beats `c` at one end: a higher similarity, then a shorter distance,
# then the lower key at the other end (so the order is total).
_BEATS = (
    "(b.nameSim > c.nameSim OR (b.nameSim = c.nameSim AND b.distanceM < c.distanceM) "
    "OR (b.nameSim = c.nameSim AND b.distanceM = c.distanceM AND {other}.key < {this}.key))"
)

PASSES = (
    "MATCH (o:OsmPoi)-[c:CANDIDATE]->(p:Place) "
    "WITH c, (p.nameNorm STARTS WITH o.nameNorm + ' ' OR o.nameNorm STARTS WITH p.nameNorm + ' ') AS leading "
    "SET c.passes = CASE WHEN c.nameSim >= $name THEN 'name' "
    "WHEN c.nameSim >= $leading AND leading THEN 'leading words' ELSE null END"
)

ACCEPT = (
    "MATCH (o:OsmPoi)-[c:CANDIDATE]->(p:Place) WHERE c.passes IS NOT NULL "
    "OPTIONAL MATCH (o)-[b:CANDIDATE]->(q:Place) WHERE b.passes IS NOT NULL AND "
    + _BEATS.format(other="q", this="p")
    + " WITH o, c, p, count(b) AS better WHERE better = 0 "
    "OPTIONAL MATCH (q:OsmPoi)-[b:CANDIDATE]->(p) WHERE b.passes IS NOT NULL AND "
    + _BEATS.format(other="q", this="o")
    + " WITH o, c, p, count(b) AS better WHERE better = 0 "
    "MERGE (o)-[s:SAME_AS]->(p) "
    "SET s.rule = c.passes, s.nameSim = c.nameSim, s.distanceM = c.distanceM"
)

REVIEW_TAKEN = (
    "MATCH (o:OsmPoi)-[c:CANDIDATE]->(p:Place) "
    "WHERE c.passes IS NOT NULL AND NOT (o)-[:SAME_AS]->(p) "
    "MERGE (o)-[r:REVIEW]->(p) "
    "SET r.reason = 'taken', r.nameSim = c.nameSim, r.distanceM = c.distanceM"
)

REVIEW_SIMILAR = (
    "MATCH (o:OsmPoi)-[c:CANDIDATE]->(p:Place) "
    "WHERE c.passes IS NULL AND c.nameSim >= $similar AND NOT (o)-[:SAME_AS]->(:Place) "
    "OPTIONAL MATCH (o)-[b:CANDIDATE]->(q:Place) WHERE b.passes IS NULL AND "
    + _BEATS.format(other="q", this="p")
    + " WITH o, c, p, count(b) AS better WHERE better = 0 "
    "MERGE (o)-[r:REVIEW]->(p) "
    "SET r.reason = 'similar name', r.nameSim = c.nameSim, r.distanceM = c.distanceM"
)

# The check the matcher did not use: an OpenStreetMap house number against
# the first word of Overture's address line.
HOUSE_NUMBERS = (
    "MATCH (o:OsmPoi)-[s:SAME_AS]->(p:Place) "
    "WITH o.`addr:housenumber` AS osm, split(p.address, ' ')[0] AS overture "
    "RETURN count(*) AS accepted, "
    "sum(CASE WHEN osm IS NOT NULL AND overture IS NOT NULL THEN 1 ELSE 0 END) AS bothHaveOne, "
    "sum(CASE WHEN osm = overture THEN 1 ELSE 0 END) AS agree"
)


def match(store_dir):
    conn = relate.connect(store_dir)
    try:
        for rel in ("SAME_AS", "REVIEW"):
            _rows(conn, "MATCH (:OsmPoi)-[r:{}]->(:Place) DELETE r".format(rel))
        _rows(conn, PASSES, name=NAME, leading=LEADING)
        _rows(conn, ACCEPT)
        _rows(conn, REVIEW_TAKEN)
        _rows(conn, REVIEW_SIMILAR, similar=SIMILAR)
        sides = _rows(
            conn,
            "MATCH (o:OsmPoi) WHERE o.name IS NOT NULL WITH count(o) AS osm "
            "MATCH (p:Place) RETURN osm, count(p) AS overture",
        )[0]
        candidates = _rows(
            conn,
            "MATCH (:OsmPoi)-[c:CANDIDATE]->(:Place) "
            "RETURN count(c) AS candidates, count(c.passes) AS passing",
        )[0]
        accepted = _rows(
            conn,
            "MATCH (:OsmPoi)-[s:SAME_AS]->(:Place) RETURN s.rule AS rule, count(s) AS n ORDER BY rule",
        )
        review = _rows(
            conn,
            "MATCH (:OsmPoi)-[r:REVIEW]->(:Place) RETURN r.reason AS reason, count(r) AS n ORDER BY reason",
        )
        # One to one: no end may carry two matches.
        twice = _rows(
            conn,
            "MATCH (o:OsmPoi)-[:SAME_AS]->(p:Place) "
            "WITH o, count(p) AS n WHERE n > 1 RETURN count(o) AS n",
        )[0]["n"] + _rows(
            conn,
            "MATCH (o:OsmPoi)-[:SAME_AS]->(p:Place) "
            "WITH p, count(o) AS n WHERE n > 1 RETURN count(p) AS n",
        )[0]["n"]
        houses = _rows(conn, HOUSE_NUMBERS)[0]
    finally:
        conn.close()
    if twice:
        raise SystemExit("match: {} nodes carry more than one SAME_AS".format(twice))
    total = sum(r["n"] for r in accepted)
    print(
        "{osm} named OpenStreetMap points, {overture} Overture places, "
        "{candidates} candidate pairs, {passing} passing".format(**sides, **candidates)
    )
    print(
        "accepted {} as SAME_AS ({})".format(
            total, ", ".join("{} by {}".format(r["n"], r["rule"]) for r in accepted)
        )
    )
    print("for review: " + ", ".join("{} {}".format(r["n"], r["reason"]) for r in review))
    print(
        "house numbers: {bothHaveOne} accepted pairs have one on both sides, {agree} agree".format(
            **houses
        )
    )


if __name__ == "__main__":
    commands = {"relabel": relabel, "names": names, "match": match}
    if len(sys.argv) == 3 and sys.argv[1] in commands:
        commands[sys.argv[1]](sys.argv[2])
    else:
        raise SystemExit(__doc__)
