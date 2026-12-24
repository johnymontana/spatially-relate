"""Geo-semantic search, reactive: the marimo version of notebook 15.

    marimo run examples/notebooks/marimo/15_geo_semantic_search.py

Type a query; the places that match it are ranked by a vector search, kept
to the fifteen-minute walk-shed by a relationship the store already holds,
and drawn on a map you can click. One Cypher statement does the ranking and
the filter.

The embedding is NOT a language model. It is a small deterministic function
defined below (hashed counts of words and character trigrams): it matches
spelling, not meaning. No model is downloaded.

On start the notebook copies the built `pdx` store to a temporary directory
and writes the vectors and a vector index into the copy (a few seconds);
the example store is not changed. The copy is removed when the app exits
normally (Ctrl-C); a killed process leaves it in the system temp directory
as `relate-semantic-*`. Needs:
marimo, relate-db, numpy, geopandas, anywidget, a built `examples/data/pdx`
and `pip install -e examples/py`. The map loads MapLibre GL and deck.gl from
public CDNs, so it needs the network.
"""

import marimo

__generated_with = "0.25.2"
app = marimo.App(width="medium", app_title="Geo-semantic search")


@app.cell
def _():
    import atexit
    import os
    import pathlib
    import re
    import shutil
    import tempfile
    import zlib

    import marimo as mo
    import numpy as np
    import relate
    import spatially_relate as sr

    EXAMPLES = pathlib.Path(__file__).resolve().parents[2]
    return EXAMPLES, atexit, mo, np, os, re, relate, shutil, sr, tempfile, zlib


@app.cell
def _(mo):
    mo.md("""
    # Geo-semantic search

    Which places are like the text you type, **and** within a fifteen-minute walk of Pioneer
    Courthouse Square? The first half is a vector search. The second is a relationship the
    store already has (`IN_WALKSHED`, written by `geo-enrich`). One statement does both.

    The embedding here is a small local function, not a language model: it matches spelling
    (*coffee* finds "Coffee Co" and `coffee_shop`), not meaning (*espresso* will not find a
    coffee shop that does not say so).
    """)
    return


@app.cell
def _(np, re, zlib):
    DIM = 256

    def embed(text):
        """Hashed counts of words and of character trigrams, normalised."""
        vector = np.zeros(DIM)
        for word in re.findall(r"[a-z0-9]+", text.lower().replace("_", " ")):
            pieces = [("w:" + word, 1.0)]
            padded = f"<{word}>"
            pieces += [("g:" + padded[i : i + 3], 0.5) for i in range(len(padded) - 2)]
            for piece, weight in pieces:
                h = zlib.crc32(piece.encode())
                vector[h % DIM] += weight if (h >> 16) & 1 else -weight
        norm = np.linalg.norm(vector)
        return (vector / norm if norm else vector).tolist()

    return DIM, embed


@app.cell
def _(DIM, EXAMPLES, atexit, embed, os, relate, shutil, tempfile):
    # A scratch copy of the store, with a vector per place and an index.
    _work = tempfile.mkdtemp(prefix="relate-semantic-")
    atexit.register(shutil.rmtree, _work, True)
    _scratch = os.path.join(_work, "pdx")
    shutil.copytree(EXAMPLES / "data" / "pdx", _scratch)
    conn = relate.connect(_scratch)
    _rows = conn.execute(
        "MATCH (p:Place) RETURN p.key AS key, p.name AS name, p.category AS category, p.basic_category AS basic"
    ).fetchall()
    _vectors = [
        {"key": r["key"], "v": embed(" ".join(x for x in (r["name"], r["category"], r["basic"]) if x))}
        for r in _rows
    ]
    for _start in range(0, len(_vectors), 2000):
        conn.execute(
            "UNWIND $rows AS row MATCH (p:Place {key: row.key}) SET p.embedding = row.v",
            {"rows": _vectors[_start : _start + 2000]},
        )
    conn.execute(
        "CREATE VECTOR INDEX place_text FOR (p:Place) ON (p.embedding) "
        f"OPTIONS {{indexConfig: {{`vector.dimensions`: {DIM}, `vector.similarity_function`: 'cosine', "
        "`vector.quantization.type`: 'NONE'}}"
    )
    embedded = len(_vectors)
    return conn, embedded


@app.cell
def _(mo):
    query = mo.ui.text(value="vietnamese restaurant", label="Looking for", debounce=True, full_width=True)
    where = mo.ui.radio(
        options=["within a 15 minute walk", "anywhere in the store"], value="within a 15 minute walk", inline=True
    )
    floor = mo.ui.slider(start=0.6, stop=0.95, step=0.05, value=0.8, label="Least similarity", debounce=True)
    limit = mo.ui.slider(start=5, stop=100, step=5, value=25, label="At most", debounce=True)
    mo.vstack([query, mo.hstack([where, floor, limit], justify="start")])
    return floor, limit, query, where


@app.cell
def _(where):
    # Walk-shed first, then score its members: exact however strict the
    # filter is. (Notebook 15 also shows the index-first form, SEARCH.)
    IN_SHED = """
    MATCH (origin)<-[:ISOCHRONE_OF]-(i:Isochrone {band: 900.0})<-[:IN_WALKSHED]-(p:Place)
    WITH p, origin, vector.similarity.cosine(p.embedding, $q) AS score
    WHERE score >= $floor
    RETURN p, score, point.distance(p.loc, origin.loc) AS metres
    ORDER BY score DESC LIMIT $limit
    """
    ANYWHERE = """
    MATCH (p:Place)
    SEARCH p IN (VECTOR INDEX place_text FOR $q LIMIT $limit) SCORE AS score
    MATCH (origin)<-[:ISOCHRONE_OF]-(:Isochrone {band: 900.0})
    WITH p, score, origin WHERE score >= $floor
    RETURN p, score, point.distance(p.loc, origin.loc) AS metres
    ORDER BY score DESC
    """
    statement = IN_SHED if where.value.startswith("within") else ANYWHERE
    return (statement,)


@app.cell
def _(conn, embed, floor, limit, query, sr, statement):
    found = sr.features(
        conn, statement, {"q": embed(query.value), "floor": float(floor.value), "limit": int(limit.value)}, node="p"
    )
    if len(found):
        found = found.sort_values("score", ascending=False).reset_index(drop=True)
    return (found,)


@app.cell
def _(conn, found, mo, sr):
    _band = sr.layer(conn, "Isochrone", where="n.band = 900.0")
    _layers = {"Isochrone": _band}
    if len(found):
        _layers["Place"] = found[["key", "name", "geometry"]]
    map_widget = mo.ui.anywidget(sr.GraphMap(layers=_layers, height=460))
    map_widget
    return (map_widget,)


@app.cell
def _(embedded, found, mo, query, statement, where):
    _table = (
        found[["name", "category", "address", "score", "metres"]]
        .assign(score=lambda d: d["score"].round(3), metres=lambda d: d["metres"].round())
        .rename(columns={"metres": "metres from the square"})
        if len(found)
        else None
    )
    mo.vstack(
        [
            mo.md(
                f"**{len(found)} places** for “{query.value}”, {where.value} "
                f"({embedded:,} places embedded). Distance is the straight line from the square."
            ),
            mo.ui.table(_table, selection=None, page_size=10) if _table is not None else mo.md("_Nothing matches. Lower the similarity, or try other words._"),
            mo.accordion({"The statement": mo.md(f"```cypher{statement}```")}),
        ]
    )
    return


@app.cell
def _(found, map_widget, mo):
    _keys = [s["key"] for s in (map_widget.value.get("selection") or []) if s.get("label") == "Place"]
    _picked = found[found["key"].isin(_keys)] if len(found) else found
    (
        mo.md("**Clicked on the map:** " + "; ".join(f"{r.name} ({r.category}, {r.address})" for r in _picked.itertuples()))
        if len(_picked)
        else mo.md("_Click a place on the map to see it here (shift-click adds)._")
    )
    return


if __name__ == "__main__":
    app.run()
