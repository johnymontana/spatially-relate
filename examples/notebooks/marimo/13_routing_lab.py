"""Routing lab, reactive: the marimo version of notebook 13.

    marimo run examples/notebooks/marimo/13_routing_lab.py

Each control change runs `geo-route --no-write` twice (through
`spatially_relate.isochrones` and `.routes`) and redraws. It routes on a
temporary copy of the built `pdx` store, made on start: a `--no-write`
run leaves a store's graph untouched, but every `relate run` rewrites the
store's manifest file, and the example store should stay as built. The copy is removed when
the app exits normally (Ctrl-C); a killed process leaves it in the system
temp directory as `relate-routing-*`. Needs: marimo, relate-db, geopandas,
matplotlib, the `relate` binary on PATH, a built `examples/data/pdx`
(`sh examples/tools/build_data.sh pdx`) and `pip install -e examples/py`.
"""

import marimo

__generated_with = "0.25.2"
app = marimo.App(width="medium", app_title="Routing lab")


@app.cell
def _():
    import atexit
    import os
    import pathlib
    import shutil
    import tempfile

    import marimo as mo
    import matplotlib

    matplotlib.use("Agg")
    import matplotlib.pyplot as plt
    import relate
    import spatially_relate as sr

    EXAMPLES = pathlib.Path(__file__).resolve().parents[2]
    PACKAGES = str(EXAMPLES / "data" / "xdg")
    # A scratch copy of the store to route on, removed when the app exits.
    _work = tempfile.mkdtemp(prefix="relate-routing-")
    atexit.register(shutil.rmtree, _work, True)
    STORE = os.path.join(_work, "pdx")
    shutil.copytree(EXAMPLES / "data" / "pdx", STORE)
    return PACKAGES, STORE, mo, plt, relate, sr


@app.cell
def _(mo):
    mo.md("""
    # Routing lab

    `geo-route` can compute without writing: with `--no-write` it routes on the stored
    street network and hands the answer back. Change a control and the bands and the path
    below are computed again. (This app routes on a temporary copy of the `pdx` store.)

    Each change starts the package twice (once for the bands, once for the path), and
    each start loads the network, so a redraw takes a few seconds.
    """)
    return


@app.cell
def _(STORE, relate, sr):
    # The backdrop, read once: one direction of every street.
    _conn = relate.connect(STORE, read_only=True)
    _all = sr.relationships(_conn, "SEGMENT")
    _conn.close()
    streets = _all[_all["key"].str.endswith("/f")][["foot", "bike", "car", "geometry"]]
    return (streets,)


@app.cell
def _(mo):
    PLACES = {
        "Pioneer Courthouse Square": (-122.6794, 45.5189),
        "Lloyd Center": (-122.6587, 45.5229),
        "Providence Park": (-122.6917, 45.5215),
        "Union Station": (-122.6765, 45.5290),
        "Portland State University": (-122.6840, 45.5118),
        "OMSI": (-122.6657, 45.5084),
    }
    origin = mo.ui.dropdown(options=list(PLACES), value="Pioneer Courthouse Square", label="From")
    destination = mo.ui.dropdown(options=list(PLACES), value="Lloyd Center", label="To")
    profile = mo.ui.radio(options=["walk", "bike", "drive"], value="walk", label="Profile", inline=True)
    weight = mo.ui.radio(options=["time", "distance"], value="time", label="Path weight", inline=True)
    minutes = mo.ui.slider(start=3, stop=20, step=1, value=10, label="Largest band (minutes)", debounce=True)
    mo.vstack([mo.hstack([origin, destination], justify="start"), mo.hstack([profile, weight, minutes], justify="start")])
    return PLACES, destination, minutes, origin, profile, weight


@app.cell
def _(PACKAGES, PLACES, STORE, destination, minutes, origin, profile, sr, weight):
    start, end = PLACES[origin.value], PLACES[destination.value]
    # Three bands: a third, two thirds and all of the chosen time.
    band_minutes = sorted({max(1, round(minutes.value * f)) for f in (1 / 3, 2 / 3, 1)})
    bands = sr.isochrones(
        STORE, start, [m * 60 for m in band_minutes], profile=profile.value, weight="time", config_home=PACKAGES
    )
    if origin.value == destination.value:
        path = bands.iloc[0:0]
    else:
        path = sr.routes(STORE, [(start, end)], profile=profile.value, weight=weight.value, config_home=PACKAGES)
    return band_minutes, bands, end, path, start


@app.cell
def _(band_minutes, bands, end, path, plt, profile, start, streets, weight):
    _usable = {"walk": "foot", "bike": "bike", "drive": "car"}[profile.value]
    _fig, _ax = plt.subplots(figsize=(8, 7.6))
    streets[~streets[_usable]].plot(ax=_ax, color="#e3e3e3", linewidth=0.3)
    streets[streets[_usable]].plot(ax=_ax, color="#9a9a9a", linewidth=0.4)
    _shades = ("#fde0c5", "#f8a07e", "#eb4a40")
    for _row, _shade in zip(bands.sort_values("band", ascending=False).itertuples(), _shades):
        _ax.fill(*_row.geometry.exterior.xy, color=_shade, alpha=0.55, linewidth=0)
    if len(path):
        path.plot(ax=_ax, color="#1d4f91", linewidth=2.5)
        _cost = path["cost"].iloc[0]
        _trip = f"{_cost / 60:.0f} min" if weight.value == "time" else f"{_cost:.0f} m"
        _title = f"{profile.value}: {_trip}, {path['lengthM'].iloc[0]:.0f} m"
    else:
        _title = f"{profile.value}: no path to draw"
    _ax.plot(*start, "o", color="black", markersize=6)
    _ax.plot(*end, "s", color="#1d4f91", markersize=6)
    _ax.set_xlim(-122.70, -122.64)
    _ax.set_ylim(45.50, 45.54)
    _ax.set_aspect(1.43)
    _ax.set_axis_off()
    _ax.set_title(f"{_title}; bands at {', '.join(str(m) for m in band_minutes)} min", fontsize=10)
    _fig.tight_layout()
    _fig
    return


@app.cell
def _(bands, mo, path):
    _run = bands.attrs["run"]
    _bands = bands.sort_values("band")[["band", "nodes", "areaM2", "originSnapM"]].assign(
        band=lambda d: (d["band"] / 60).round(1), areaM2=lambda d: (d["areaM2"] / 1e6).round(2)
    )
    _bands.columns = ["band (min)", "junctions reached", "area (km²)", "origin snapped (m)"]
    _path = (
        path[["profile", "weight", "cost", "unit", "lengthM", "nodes"]].round(1)
        if len(path)
        else "No path: origin and destination are the same place, or the profile cannot get there."
    )
    mo.vstack(
        [
            mo.md(
                f"**Run record.** status `{_run['status']}`, recorded `{_run['recorded']}`, "
                f"{_run['details']['arcs']:,} arcs usable by this profile, network loaded in "
                f"{_run['details']['loadMs']} ms."
            ),
            mo.ui.table(_bands, selection=None, pagination=False),
            _path if isinstance(_path, str) else mo.ui.table(_path, selection=None, pagination=False),
            mo.md(
                """
                Pale streets are in the store and closed to the profile. The bands stop at the edge
                of the imported streets (downtown only), so a large bike or drive band shows where
                the data ends, not how far the time goes. Driving times use posted limits and
                defaults by road class; signals, turns and traffic are not modelled.
                """
            ),
        ]
    )
    return


if __name__ == "__main__":
    app.run()
