#!/usr/bin/env python3
"""Population and two districting plans for the "Drawing districts" store.

The packages do the import and the join: ``geo-import`` reads the census
tracts and ``geo-enrich --predicate touches --props sharedBoundaryM`` writes
the dual graph. Two things no package does are done here, through
``relate-db``:

- ``population`` joins a table to nodes by key: the 2020 Census count of
  each tract, from the Census Bureau's Centers of Population file (public
  domain), set as ``population`` on the tract it names.
- ``plans`` assigns every tract to one of four districts, twice, and stores
  each assignment as a property on the tracts:

  ``grown``     four seed tracts spread across the county (the westernmost,
                then three times the tract farthest from every seed so
                far), grown one tract at a time: the district with the
                fewest people takes the unassigned tract, among those
                sharing a border with it, nearest its seed. Then tracts on
                a district's edge move to a less populous neighbouring
                district for as long as that evens the populations and
                leaves the district they left in one piece.
  ``numbered``  the tracts in the order of their census number, cut into
                four runs of equal population. Nothing in it looks at the
                map: it is the plan that is expected to fail.

  For each plan it also writes the borders the plan keeps inside a
  district as their own relationship type (``KEPT_GROWN``,
  ``KEPT_NUMBERED``), with one Cypher statement over ``TOUCHES``: the
  engine's ``shortestPath`` takes no predicate on the path, so a
  connectivity query needs the district's own subgraph as a type.

Nothing here parses a geometry. The plans are built from what the store
holds: the ``TOUCHES`` relationships with ``sharedBoundaryM > 0`` (two
tracts that meet only at a corner do not make a district contiguous),
``point.distance`` between stored ``loc`` points, and ``population``.

Usage::

    make_districts.py population <store> <CenPop2020_Mean_TR<ss>.txt> <county fips>
    make_districts.py plans <store>
"""

import collections
import csv
import sys

import relate

#: Districts per plan. Multnomah County elects four commissioners by district.
K = 4

#: (tract property, relationship type of the borders kept, name, method).
PLANS = (
    (
        "grown",
        "KEPT_GROWN",
        "Grown from four seeds",
        "four seed tracts, grown over TOUCHES by the least populous district "
        "taking its nearest bordering tract, then evened by moving edge tracts",
    ),
    (
        "numbered",
        "KEPT_NUMBERED",
        "Cut by tract number",
        "tracts in census-number order, cut into four runs of equal population",
    ),
)


def _rows(conn, cypher, **params):
    return [dict(zip(r.keys(), r.values())) for r in conn.execute(cypher, params)]


# --- population --------------------------------------------------------------


def population(store_dir, cenpop_path, county):
    """Set ``population`` on every tract of ``county`` from the Centers of
    Population file; fail unless every tract in the store gets one."""
    rows = []
    with open(cenpop_path, encoding="utf-8-sig", newline="") as f:
        for r in csv.DictReader(f):
            if r["COUNTYFP"] == county:
                rows.append(
                    {
                        "key": r["STATEFP"] + r["COUNTYFP"] + r["TRACTCE"],
                        "population": int(r["POPULATION"]),
                    }
                )
    conn = relate.connect(store_dir)
    try:
        _rows(
            conn,
            "UNWIND $rows AS row MATCH (t:Tract {key: row.key}) "
            "SET t.population = row.population",
            rows=rows,
        )
        got = _rows(
            conn,
            "MATCH (t:Tract) RETURN count(t) AS tracts, count(t.population) AS counted, "
            "sum(t.population) AS people",
        )[0]
    finally:
        conn.close()
    if got["tracts"] != got["counted"] or got["tracts"] != len(rows):
        raise SystemExit(
            "population: {} tracts in the store, {} in the file for county {}, {} matched".format(
                got["tracts"], len(rows), county, got["counted"]
            )
        )
    print("set population on {tracts} tracts: {people} people".format(**got))


# --- plans -------------------------------------------------------------------


def _connected(members, adjacent):
    """Whether ``members`` (a set of keys) is one piece under ``adjacent``."""
    if not members:
        return False
    start = min(members)
    seen = {start}
    stack = [start]
    while stack:
        for v in adjacent[stack.pop()]:
            if v in members and v not in seen:
                seen.add(v)
                stack.append(v)
    return len(seen) == len(members)


def grow(keys, people, adjacent, metres, west):
    """The ``grown`` plan: ``{key: district index}`` and the seed keys.
    Every choice breaks a tie on the tract key, so a rebuild gives the same
    plan."""
    seeds = [west]
    while len(seeds) < K:
        seeds.append(max(keys, key=lambda k: (min(metres[s][k] for s in seeds), k)))
    plan = {s: i for i, s in enumerate(seeds)}
    total = [people[s] for s in seeds]
    while len(plan) < len(keys):
        for i in sorted(range(K), key=lambda i: (total[i], i)):
            frontier = {v for u in plan if plan[u] == i for v in adjacent[u] if v not in plan}
            if frontier:
                take = min(frontier, key=lambda v: (metres[seeds[i]][v], v))
                plan[take] = i
                total[i] += people[take]
                break
        else:
            raise SystemExit("plans: some tracts share a border with no other tract")
    # Even the populations: the single move that most reduces the sum of
    # squared district populations, repeated until none does.
    moves = 0
    while True:
        best = None
        for u in keys:
            i = plan[u]
            for j in sorted({plan[v] for v in adjacent[u]} - {i}):
                gain = (total[i] ** 2 + total[j] ** 2) - (
                    (total[i] - people[u]) ** 2 + (total[j] + people[u]) ** 2
                )
                if gain <= 0 or (best is not None and gain <= best[0]):
                    continue
                rest = {k for k in keys if plan[k] == i and k != u}
                if _connected(rest, adjacent):
                    best = (gain, u, i, j)
        if best is None:
            break
        _, u, i, j = best
        plan[u] = j
        total[i] -= people[u]
        total[j] += people[u]
        moves += 1
    return plan, seeds, moves


def cut_in_order(keys, people):
    """The ``numbered`` plan: ``keys`` in order, a new district each time the
    running population passes another quarter of the total."""
    ideal = sum(people.values()) / K
    plan = {}
    running = 0
    for k in keys:
        plan[k] = min(K - 1, int(running / ideal))
        running += people[k]
    return plan


def plans(store_dir):
    conn = relate.connect(store_dir)
    try:
        tracts = _rows(
            conn,
            "MATCH (t:Tract) RETURN t.key AS key, t.population AS people, t.loc.x AS lon "
            "ORDER BY key",
        )
        keys = [t["key"] for t in tracts]
        people = {t["key"]: t["people"] for t in tracts}
        if any(p is None for p in people.values()):
            raise SystemExit("plans: run `population` first: a tract has no population")
        lon = {t["key"]: t["lon"] for t in tracts}
        adjacent = collections.defaultdict(set)
        for r in _rows(
            conn,
            "MATCH (a:Tract)-[t:TOUCHES]->(b:Tract) WHERE t.sharedBoundaryM > 0 "
            "RETURN a.key AS a, b.key AS b",
        ):
            adjacent[r["a"]].add(r["b"])
            adjacent[r["b"]].add(r["a"])
        metres = collections.defaultdict(dict)
        for r in _rows(
            conn,
            "MATCH (a:Tract), (b:Tract) "
            "RETURN a.key AS a, b.key AS b, point.distance(a.loc, b.loc) AS m",
        ):
            metres[r["a"]][r["b"]] = r["m"]

        west = min(keys, key=lambda k: (lon[k], k))
        grown, seeds, moves = grow(keys, people, adjacent, metres, west)
        # Name the grown districts west to east by their seed.
        order = sorted(range(K), key=lambda i: (lon[seeds[i]], seeds[i]))
        name = {i: "D{}".format(order.index(i) + 1) for i in range(K)}
        numbered = cut_in_order(keys, people)

        _rows(
            conn,
            "UNWIND $rows AS row MATCH (t:Tract {key: row.key}) "
            "SET t.grown = row.grown, t.numbered = row.numbered, t.seed = row.seed",
            rows=[
                {
                    "key": k,
                    "grown": name[grown[k]],
                    "numbered": "D{}".format(numbered[k] + 1),
                    "seed": k in seeds,
                }
                for k in keys
            ],
        )
        for prop, kept, title, method in PLANS:
            _rows(conn, "MATCH (:Tract)-[k:{}]->(:Tract) DELETE k".format(kept))
            # The borders the plan keeps inside a district. The property and
            # the type are the constants above, never input.
            _rows(
                conn,
                "MATCH (a:Tract)-[t:TOUCHES]->(b:Tract) "
                "WHERE t.sharedBoundaryM > 0 AND a.{0} = b.{0} "
                "MERGE (a)-[k:{1}]->(b) "
                "SET k.district = a.{0}, k.sharedBoundaryM = t.sharedBoundaryM".format(prop, kept),
            )
            _rows(
                conn,
                "MERGE (p:Plan {key: $key}) SET p.name = $name, p.property = $key, "
                "p.keeps = $kept, p.districts = $k, p.method = $method",
                key=prop,
                name=title,
                kept=kept,
                k=K,
                method=method,
            )

        ideal = sum(people.values()) / K
        print(
            "grown: seeds {} (west to east), {} tracts moved to even the populations".format(
                ", ".join(sorted(seeds, key=lambda s: (lon[s], s))), moves
            )
        )
        for prop, kept, _, _ in PLANS:
            for r in _rows(
                conn,
                "MATCH (t:Tract) RETURN t.{0} AS district, count(t) AS tracts, "
                "sum(t.population) AS people ORDER BY district".format(prop),
            ):
                members = {k for k in keys if (name[grown[k]] if prop == "grown"
                                               else "D{}".format(numbered[k] + 1)) == r["district"]}
                print(
                    "{:9} {}: {:3} tracts, {:7} people ({:+.1f}%), {}".format(
                        prop,
                        r["district"],
                        r["tracts"],
                        r["people"],
                        100 * (r["people"] - ideal) / ideal,
                        "one piece" if _connected(members, adjacent) else "in pieces",
                    )
                )
            kept_n = _rows(conn, "MATCH (:Tract)-[k:{}]->(:Tract) RETURN count(k) AS n".format(kept))
            print("{:9} keeps {} of {} borders inside a district".format(
                prop, kept_n[0]["n"], sum(len(v) for v in adjacent.values()) // 2))
    finally:
        conn.close()


if __name__ == "__main__":
    if len(sys.argv) == 5 and sys.argv[1] == "population":
        population(sys.argv[2], sys.argv[3], sys.argv[4])
    elif len(sys.argv) == 3 and sys.argv[1] == "plans":
        plans(sys.argv[2])
    else:
        raise SystemExit(__doc__)
