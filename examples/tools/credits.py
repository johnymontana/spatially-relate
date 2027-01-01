"""Attribution for the curated examples only. A review flag never grants rights."""

import json
from pathlib import Path
import re
import subprocess
import sys

ROOT = Path(__file__).resolve().parents[2]
REPO = "https://github.com/johnymontana/spatially-relate"
ODBL = "ODbL 1.0. Attribute © OpenStreetMap contributors and retain source and license notices. Check share-alike and database offer requirements before distributing derivatives."
OV = "https://docs.overturemaps.org/attribution/"
DEMO = "Generated for the project. Retain software notices. Confirm separate data rights before external reuse."
LOCAL = "Local review only. Confirm caching, privacy and derivative rights before copying or distributing."
SOURCES = {
    "fixture": (
        "Spatially-relate synthetic inputs",
        REPO + "/tree/main/fixtures",
        "checkout",
        DEMO,
    ),
    "field": (
        "Spatially-relate fictional survey, grid and symbol",
        REPO + "/tree/main/examples/field",
        "pinned pack digest",
        DEMO,
    ),
    "natural": (
        "Made with Natural Earth",
        "https://www.naturalearthdata.com/about/terms-of-use/",
        "v5.1.2 110m",
        "Public domain. May cache, transform and redistribute. Retain credit.",
    ),
    "census": (
        "US Census Bureau TIGER/Line and Centers of Population",
        "https://www.census.gov/geographies/mapping-files/time-series/geo/tiger-line-file.2020.html",
        "2020",
        "US government public domain. May cache and redistribute. Credit both products and identify changes.",
    ),
    "places": (
        "Overture Maps places",
        OV,
        "2026-11-18.0",
        "CDLA-Permissive-2.0. Retain agreement and provider attribution with redistributed data. Verify source exceptions.",
    ),
    "overture": (
        "Overture Maps buildings and transportation",
        OV,
        "2026-11-18.0",
        ODBL + " Check Overture source records.",
    ),
    "divisions": (
        "Overture Maps divisions",
        OV,
        "2026-11-18.0",
        "Review theme and underlying provider licenses. " + LOCAL,
    ),
    "oregon": (
        "Geofabrik Oregon · © OpenStreetMap contributors",
        "https://download.geofabrik.de/north-america/us/oregon-260101.osm.pbf",
        "2026-01-01",
        ODBL,
    ),
    "norcal": (
        "Geofabrik Northern California · © OpenStreetMap contributors",
        "https://download.geofabrik.de/north-america/us/california/norcal/norcal-260101.osm.pbf",
        "2026-01-01",
        ODBL,
    ),
    "gtfs": (
        "TriMet GTFS",
        "https://developer.trimet.org/schedule/gtfs.zip",
        "service 20270113, see feed digest",
        "Credit TriMet, verify current developer agreement, dates and disclaimer. " + LOCAL,
    ),
    "parcels": (
        "Metro RLIS public taxlots",
        "https://rlisdiscovery.oregonmetro.gov/pages/open-database-license",
        "ArcGIS item 9d3c396ffad44649bc7451465aa300f0",
        "RLIS Open Database End User License Agreement. Credit Metro. " + LOCAL,
    ),
    "calfire": (
        "California Department of Forestry and Fire Protection",
        "https://osfm.fire.ca.gov/",
        "SRA 2024-04-01 and LRA 2025-03-24",
        "Clipped fire hazard zones. Preserve disclaimer. No explicit redistribution license recorded. "
        + LOCAL,
    ),
    "gps": (
        "OpenStreetMap public GPS example",
        "https://osmfoundation.org/wiki/Licence/Contributor_Terms",
        "see existing story source inventory",
        "Individual trace terms unresolved. Attribution to contributors does not grant consent. "
        + LOCAL,
    ),
    "map": (
        "Protomaps and © OpenStreetMap contributors",
        "https://data.source.coop/protomaps/openstreetmap/v4.pmtiles",
        "v4",
        ODBL + " Remote basemap. Verify host and style terms separately before offline caching.",
    ),
    "glyphs": (
        "Protomaps hosted glyphs",
        "https://cdn.protomaps.com/fonts/",
        "unversioned",
        "Remote only. Verify each font and host agreement. " + LOCAL,
    ),
}
# Unknown types must stop a curated build, even on an otherwise known store.
LAYERS = {
    "parcel-city": {"Parcel TOUCHES": "fixture"},
    "fixtures": {
        "Building Connector Junction Division Place Poi Zone PART_OF SEGMENT WITHIN": "fixture"
    },
    "warehouse": {
        "Charger Dock Frame Room Shelf StopTime Waypoint AT LANE NEAREST_NODE NEAR_CHARGER RIDE TOUCHES WITHIN": "fixture"
    },
    "borders": {"Country TOUCHES": "natural"},
    "districts": {"Tract Plan TOUCHES KEPT_GROWN KEPT_NUMBERED": "census"},
    "conflation": {
        "OsmPoi Junction SEGMENT": "oregon",
        "Place": "places",
        "CANDIDATE SAME_AS REVIEW": "oregon places",
    },
    "one-way-out": {
        "Junction SEGMENT NO_TURN ONLY_TURN": "norcal",
        "HazardZone": "calfire",
        "Pocket GATE IN_POCKET IN_ZONE": "norcal calfire",
    },
    "trace": {
        "Fix Track": "gps",
        "Junction SEGMENT NO_TURN ONLY_TURN": "norcal",
        "RoutePath ROUTE_STEP LEG NEAREST_NODE": "gps norcal",
    },
    "h3-fusion": {
        "Building": "overture",
        "Place": "places",
        "H3Cell ADJACENT IN_CELL": "places overture",
    },
    "pdx": {
        "Building Connector Junction SEGMENT Isochrone ISOCHRONE_OF REACHABLE": "overture",
        "Place": "places",
        "Parcel": "parcels",
        "Division": "divisions",
        "PART_OF": "divisions gtfs",
        "WITHIN": "parcels divisions",
        "Route Stop StopTime Trip AT NEXT_STOP RIDE TRANSFER WAIT": "gtfs",
        "WALK": "gtfs overture",
        "IN_WALKSHED": "overture places parcels",
    },
}


def credits(store, layers):
    rules = {label: ids.split() for names, ids in LAYERS[store].items() for label in names.split()}
    rules["GeoImportRun"] = sorted({k for ids in rules.values() for k in ids})
    requested = set(layers)
    missing = sorted(requested - rules.keys())
    if missing:
        raise KeyError(f"{store} has no attribution for {', '.join(missing)}")
    mapping = {label: rules[label] for label in sorted(requested)}
    sources = {
        k: dict(zip(("provider", "source", "revision", "terms"), SOURCES[k]))
        for k in sorted({k for group in mapping.values() for k in group})
    }
    return {
        "layers": mapping,
        "sources": sources,
        "review": "Default source references. Check overrides and actual input hashes before redistribution.",
    }


def artwork():
    names = (
        {"docs/diagrams/" + n + ".nifdi.svg" for n in ("architecture", "walkshed", "zones")}
        | {"docs/design/landing-demo/" + n + ".svg" for n in ("desktop", "mobile")}
        | {"examples/site/art/" + n + ".svg" for n in ("mark", "places")}
        | {
            "examples/site/images/" + n + ".svg"
            for n in ("architecture.nifdi", "banner", "proximity.nifdi", "yard")
        }
        | {"examples/field/app/icon.svg"}
    )
    images = {
        p: "Project illustration. Retain software notices and confirm artwork terms." for p in names
    }
    images["web/public/inter.woff2"] = (
        "Inter Latin variable font © The Inter Project Authors. "
        "Retain the [SIL Open Font License 1.1](../web/public/inter-LICENSE.txt)."
    )
    for view in ("home", "spatial", "network", "types", "aura"):
        images[f"docs/design/landing-demo/screenshots/{view}.png"] = (
            "Portland demo, Overture Maps Places 2026-12-16.0, NVL and Protomaps "
            "© [OpenStreetMap contributors](https://www.openstreetmap.org/copyright). "
            "Review [data and map terms](design/landing-demo/sources.md) and NVL permissions."
        )
    for n in range(1, 24):
        images[f"examples/site/thumbs/{n:02d}.jpg"] = (
            f"Notebook {n:02d} preview. Review plotted input, map and font rights."
        )
    for name in "borders conflation districts fixtures-intro h3-fusion lineage one-way-out pdx-containment pdx-cross-domain pdx-parcels pdx-transit pdx-walkshed trace warehouse".split():
        store = name.split("-")[0] if name.startswith(("fixtures-", "pdx-")) else name
        images[f"web/public/gallery/{name}.jpg"] = (
            f"Story preview for {store}. Review underlying layers, map and font rights."
        )
    return images


def inventory():
    lines = [
        "# Example sources and redistribution",
        "",
        "Generated with `python examples/tools/credits.py --refresh`. Review this table against the actual edition before copying anything. Defaults can be overridden. The [build inventory](../examples/tools/README.md#sources-pinned) gives exact retrieval instructions. Keep checksums, acquisition dates, notices and any permissions with the exported project. A review entry is a hold on reuse pending verification.",
        "",
        "The [software license](../LICENSE) matches Cargo and npm. It does not establish permission to redistribute the assets below. See [native release verification](native-releases.md) and the [package notice](../browser/NOTICE). Resolve dependency-specific terms against the locked artifacts before publishing. Include the [ODbL](https://opendatacommons.org/licenses/odbl/1-0/) and [CDLA](https://cdla.dev/permissive-2-0/) where applicable.",
        "",
        "## Source terms",
        "",
        "| Key | Credit and source | Reference revision | Cache, derivative and distribution review |",
        "|---|---|---|---|",
    ]
    for k, (name, url, ref, note) in SOURCES.items():
        lines.append(f"| {k} | [{name}]({url}) | {ref} | {note} |")
    lines += [
        "",
        "## Layer mapping",
        "",
        "Relationships and rendered products inherit review of all contributing endpoints. Run records inherit the complete store. The field viewer uses the synthetic field source for every site, network, optional page and grid. Generated fixtures, including Overture-shaped GeoParquet, OSM-shaped PBF, raster, lab, transit and GIS rehearsal data in this checkout, use the fixture entry. The explorer can load the remote map and glyph sources. The field viewer uses system fonts.",
        "",
        "| Pack | Layer or relationship | Sources |",
        "|---|---|---|",
    ]
    for store, items in LAYERS.items():
        for labels, ids in items.items():
            lines.append(f"| {store} | {labels} | {ids} |")
    lines += [
        "",
        "## Parcel releases",
        "",
        "No parcel release exists yet, and this table does not cover one. The `parcels` entry above is the taxlot layer of the `pdx` pack only. Each release will carry its own `ATTRIBUTION.md` with the credit, terms and retrieval date of every source, and each parcel file names its sources. Keep both with any copy. See the [publication policy](parcel-data-policy.md), the [licence classes](../parcels/schema/source.md#licence-classes) and the [release layout](../parcels/schema/release.md#attributionmd).",
        "",
        "## Artwork",
        "",
        "All previews are held for reuse review, including derived maps and identifiable traces. Verify permission with the maintainer and providers before external distribution. For illustrations confirm authorship and generation tool output terms. Keep a record for each replacement.",
        "",
        "| File | Origin and review |",
        "|---|---|",
    ]
    for path, note in sorted(artwork().items()):
        lines.append(f"| `{path}` | {note} |")
    return "\n".join(lines) + "\n"


if __name__ == "__main__":
    listed = subprocess.check_output(["git", "ls-files"], cwd=ROOT, text=True).splitlines()
    media = {
        p
        for p in listed
        if re.search(r"\.(?:png|jpe?g|svg|gif|webp|woff2?|ttf|otf|mp4|ico|avif|pdf)$", p, re.I)
    }
    assert media == set(artwork()), media.symmetric_difference(artwork())
    assert (ROOT / "LICENSE").read_bytes() == (ROOT / "browser/LICENSE").read_bytes()
    registry = set(
        re.findall(r'^    id: "([^"]+)",', (ROOT / "web/src/registry.ts").read_text(), re.M)
    )
    assert registry == set(LAYERS), registry.symmetric_difference(LAYERS)
    outputs = {ROOT / "docs/attribution.md": inventory()}
    checked = 0
    for store in LAYERS:
        try:
            credits(store, ["Unattributed"])
        except KeyError:
            pass
        else:
            raise AssertionError("unreviewed layer")
        path = ROOT / f"web/public/stores/{store}/manifest.json"
        if not path.exists():
            continue
        manifest = json.loads(path.read_text())
        labels = [
            k
            for p in manifest["parts"]
            for k in (p["labels"] if p["kind"] == "node" else [p["type"]])
        ]
        manifest["credits"] = credits(store, labels)
        checked += 1
        if str(path.relative_to(ROOT)) in listed and "revision" not in manifest:
            outputs[path] = json.dumps(manifest, indent=1, sort_keys=True) + "\n"
    for path, text in outputs.items():
        if sys.argv[1:] == ["--refresh"]:
            path.write_text(text)
        assert path.read_text() == text, path
    print("Checked", len(LAYERS), "registered stores,", checked, "local manifests and", len(media), "artwork files")
