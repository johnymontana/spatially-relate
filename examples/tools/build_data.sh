#!/usr/bin/env sh
# Build the example stores into examples/data/{pdx,h3-fusion,fixtures}.
#
# Usage: examples/tools/build_data.sh [pdx|h3-fusion|fixtures|warehouse|borders]
#
# - `fixtures` is fully offline: it imports the committed fixtures/ data.
# - `pdx` and `h3-fusion` fetch their sources over the network (Overture,
#   TriMet GTFS, RLIS taxlots) and are windowed to the downtown-Portland
#   bbox. Downloads are cached in examples/data/downloads/.
#
# The extension packages are built from this repo and installed into a
# data-local relate config (examples/data/xdg); nothing outside
# examples/data is written except the app's store packs, dumped as the
# last step of every build (see dump_store below). See examples/tools/README.md.
set -eu

# Pinned sources (see examples/tools/README.md); override via the environment.
OVERTURE_RELEASE="${OVERTURE_RELEASE:-2026-11-18.0}"
TRIMET_GTFS_URL="${TRIMET_GTFS_URL:-https://developer.trimet.org/schedule/gtfs.zip}"
GTFS_DATE="${GTFS_DATE:-20270113}"
# Window of the time-expanded timetable (design D12): the full day is ~302k
# StopTime nodes, more than a browser tab should hold; 1000 trips keeps the
# earliest-arrival demos on a browser-sized slice.
MAX_TRIPS="${MAX_TRIPS:-1000}"
PARCELS_URL="${PARCELS_URL:-https://www.arcgis.com/sharing/rest/content/items/9d3c396ffad44649bc7451465aa300f0/data}"
# Natural Earth 1:110m countries (public domain), pinned to a release tag.
NE_COUNTRIES_URL="${NE_COUNTRIES_URL:-https://raw.githubusercontent.com/nvkelso/natural-earth-vector/v5.1.2/geojson/ne_110m_admin_0_countries.geojson}"
PDX_BBOX="${PDX_BBOX:--122.7000000,45.5000000,-122.6400000,45.5400000}"

# Store builds, source checks and offline notebooks share this installation.
PKGS="geo-import geo-enrich geo-describe geo-analyze geo-route overture-to-graph gtfs-to-graph geo-export geo-inspect osm-to-graph parcel-to-graph"

ROOT=$(cd "$(dirname "$0")/../.." && pwd)
DATA="$ROOT/examples/data"
XDG="$DATA/xdg"
DIST="$ROOT/dist"
DOWNLOADS="$DATA/downloads"

usage() {
  echo "usage: $0 [pdx|h3-fusion|fixtures|warehouse|borders]" >&2
  echo "  or a story store: any <id> with examples/tools/stores/<id>.sh" >&2
  echo "  (no argument builds them all)" >&2
}

die() { echo "build_data: $1" >&2; exit 1; }

# --- environment -------------------------------------------------------------

# The Python that has `relate-db` (the warehouse build and the pack dump
# open stores with it): a virtualenv's, when PYTHON names one.
PYTHON="${PYTHON:-python3}"

for tool in relate node cargo curl unzip "$PYTHON"; do
  command -v "$tool" >/dev/null 2>&1 || die "$tool is not on PATH"
done

# The CLI and the Python pack builder share a store on disk.
RELATE_VERSION=$(relate --version)
RELATE_MAJOR=$(echo "$RELATE_VERSION" | sed -n 's/^Relate v\([0-9]*\)\..*/\1/p')
RELATE_MINOR=$(echo "$RELATE_VERSION" | sed -n 's/^Relate v[0-9]*\.\([0-9]*\)\..*/\1/p')
[ -n "$RELATE_MAJOR" ] || die "cannot parse a version from: $RELATE_VERSION"
[ "$RELATE_MAJOR" -gt 1 ] || { [ "$RELATE_MAJOR" -eq 1 ] && [ "$RELATE_MINOR" -ge 7 ]; } || \
  die "relate >= 1.7.0 is required (found $RELATE_VERSION)"

# Assemble dist/<pkg> (extension.json + executable). cargo rebuilds only
# what changed; a package whose executable is newer than the assembled
# copy is assembled again and named in REFRESHED, so the copy relate has
# installed is replaced too (a stale package would build a stale store).
REFRESHED=""
ensure_dist() {
  for pkg in $PKGS; do
    cargo build --release -q -p "$pkg" --manifest-path "$ROOT/Cargo.toml"
    if [ -x "$DIST/$pkg/$pkg" ] && [ ! "$ROOT/target/release/$pkg" -nt "$DIST/$pkg/$pkg" ]; then
      continue
    fi
    echo "== assembling $pkg (dist/$pkg)"
    mkdir -p "$DIST/$pkg"
    cp "$ROOT/extensions/$pkg/package/extension.json" "$DIST/$pkg/"
    cp "$ROOT/target/release/$pkg" "$DIST/$pkg/"
    REFRESHED="$REFRESHED $pkg "
  done
}

# Install into the data-local config: when missing, or when the package
# was just assembled again.
run_rel() { XDG_CONFIG_HOME="$XDG" relate "$@"; }

ensure_installed() {
  mkdir -p "$XDG"
  for pkg in $PKGS; do
    force=""
    if run_rel extension list | grep -q "^$pkg "; then
      case "$REFRESHED" in *" $pkg "*) force="--force" ;; *) continue ;; esac
    fi
    echo "== installing $pkg (from $DIST/$pkg)"
    run_rel extension install "$pkg" --from "$DIST/$pkg" $force
  done
}

run_ext() { XDG_CONFIG_HOME="$XDG" relate run "$@"; }

# Fresh target store: everything in examples/data is a generated artifact.
fresh_store() {
  rm -rf "$1"
  mkdir -p "$1"
}

# --- stores ------------------------------------------------------------------

build_fixtures() {
  echo "== building fixtures (offline, from fixtures/)"
  fresh_store "$DATA/fixtures"
  run_ext overture-to-graph "$ROOT/fixtures/overture/places" \
    --theme places -d "$DATA/fixtures"
  run_ext overture-to-graph "$ROOT/fixtures/overture/buildings.parquet" \
    --theme buildings -d "$DATA/fixtures"
  run_ext overture-to-graph "$ROOT/fixtures/overture/divisions" \
    --theme divisions -d "$DATA/fixtures"
  run_ext overture-to-graph "$ROOT/fixtures/overture/transportation" \
    --theme transportation -d "$DATA/fixtures"
  run_ext geo-import "$ROOT/fixtures/downtown-buildings.geojson" \
    --label Building -d "$DATA/fixtures"
  run_ext geo-import "$ROOT/fixtures/downtown-zoning.geojson" \
    --label Zone -d "$DATA/fixtures"
  run_ext geo-import "$ROOT/fixtures/downtown-pois.csv" \
    --label Poi --key name -d "$DATA/fixtures"
  # Buildings into the zones that contain them (the fixtures tour's
  # containment traversal).
  run_ext geo-enrich --from Building --to Zone --predicate within \
    -d "$DATA/fixtures"
}

build_pdx() {
  echo "== building pdx (bbox $PDX_BBOX)"
  fresh_store "$DATA/pdx"

  run_ext overture-to-graph --theme places \
    --release "$OVERTURE_RELEASE" --bbox "$PDX_BBOX" -d "$DATA/pdx"
  run_ext overture-to-graph --theme buildings \
    --release "$OVERTURE_RELEASE" --bbox "$PDX_BBOX" -d "$DATA/pdx"
  run_ext overture-to-graph --theme transportation \
    --release "$OVERTURE_RELEASE" --bbox "$PDX_BBOX" -d "$DATA/pdx"
  run_ext overture-to-graph --theme divisions \
    --release "$OVERTURE_RELEASE" --bbox "$PDX_BBOX" -d "$DATA/pdx"

  # One TriMet service day, with its time-expanded timetable, joined to the
  # street network by WALK relationships.
  mkdir -p "$DOWNLOADS"
  if [ ! -f "$DOWNLOADS/trimet.zip" ]; then
    echo "== downloading TriMet GTFS ($TRIMET_GTFS_URL)"
    curl -fSL --retry 3 -o "$DOWNLOADS/trimet.zip" "$TRIMET_GTFS_URL"
  fi
  run_ext gtfs-to-graph "$DOWNLOADS/trimet.zip" --date "$GTFS_DATE" \
    --walk-to Junction --time-expanded --max-trips "$MAX_TRIPS" -d "$DATA/pdx"

  # Metro RLIS taxlots: an Esri shapefile in EPSG:2913 (NAD83 Oregon
  # Statewide Lambert); geo-import reprojects from its .prj and clips to
  # the bbox in WGS 84. Licensed under the RLIS Open Database End User
  # License Agreement (https://rlisdiscovery.oregonmetro.gov/pages/open-database-license).
  if [ ! -f "$DOWNLOADS/taxlots_public.zip" ]; then
    echo "== downloading RLIS taxlots ($PARCELS_URL)"
    curl -fSL --retry 3 -o "$DOWNLOADS/taxlots_public.zip" "$PARCELS_URL"
  fi
  if [ ! -d "$DOWNLOADS/taxlots" ]; then
    mkdir -p "$DOWNLOADS/taxlots"
    unzip -q -o "$DOWNLOADS/taxlots_public.zip" -d "$DOWNLOADS/taxlots"
  fi
  SHP=$(find "$DOWNLOADS/taxlots" -name '*.shp' | grep -i taxlot | head -n 1)
  [ -n "$SHP" ] || die "no taxlot .shp found in $DOWNLOADS/taxlots"
  run_ext geo-import "$SHP" --label Parcel --key TLID \
    --srid 2913 --bbox "$PDX_BBOX" -d "$DATA/pdx"

  # The flagship walk-shed (docs/recipes/walkshed.md): Pioneer Courthouse
  # Square, ten- and fifteen-minute bands, with the reached junctions linked
  # so transit access is a traversal.
  run_ext geo-route --mode isochrone --origin -122.6794,45.5189 \
    --weight time --bands 600 --bands 900 --reachable -d "$DATA/pdx"
  run_ext geo-enrich --from Place --to Isochrone --predicate within \
    --type IN_WALKSHED --to-where "n.band = 900" -d "$DATA/pdx"
  run_ext geo-enrich --from Building --to Isochrone --predicate within \
    --type IN_WALKSHED --to-where "n.band = 600" -d "$DATA/pdx"
  run_ext geo-enrich --from Parcel --to Isochrone --predicate within \
    --type IN_WALKSHED --to-where "n.band = 900" -d "$DATA/pdx"

  # Parcels into the county they sit in (docs/recipes/containment.md).
  run_ext geo-enrich --from Parcel --to Division --predicate within \
    --to-where "n.subtype = 'county'" -d "$DATA/pdx"
}

build_h3_fusion() {
  echo "== building h3-fusion (bbox $PDX_BBOX)"
  fresh_store "$DATA/h3-fusion"
  run_ext overture-to-graph --theme places \
    --release "$OVERTURE_RELEASE" --bbox "$PDX_BBOX" -d "$DATA/h3-fusion"
  run_ext overture-to-graph --theme buildings \
    --release "$OVERTURE_RELEASE" --bbox "$PDX_BBOX" -d "$DATA/h3-fusion"
  # Both labels hang off the same :H3Cell lattice, with ADJACENT joins.
  run_ext geo-enrich --from Place --predicate h3 --res 9 -d "$DATA/h3-fusion"
  run_ext geo-enrich --from Building --predicate h3 --res 9 -d "$DATA/h3-fusion"
}

# A synthetic warehouse in a local frame of metres (ADR 0019): the features
# through geo-import --frame, the lanes and room links with Cypher, and
# every shelf, dock and charger snapped to the navigation graph by
# geo-route; the spatial relationships by geo-enrich, on the floor's own
# metres; and a three-robot plan stored as a timetable. Offline. Like the
# fixtures pack, its pack is small and committed: the app draws it as a
# floor plan.
build_warehouse() {
  echo "== building warehouse (offline, a local frame)"
  fresh_store "$DATA/warehouse"
  W="$ROOT/fixtures/warehouse"
  frame="--frame warehouse --floor 0"
  run_ext geo-import "$W/rooms.geojson" --label Room $frame -d "$DATA/warehouse"
  run_ext geo-import "$W/waypoints.geojson" --label Waypoint $frame -d "$DATA/warehouse"
  for pair in shelves:Shelf docks:Dock chargers:Charger; do
    run_ext geo-import "$W/${pair%%:*}.csv" --label "${pair##*:}" --key key $frame \
      -d "$DATA/warehouse"
  done
  "$PYTHON" "$ROOT/examples/tools/make_warehouse.py" link "$DATA/warehouse" "$W"
  for label in Shelf Dock Charger; do
    run_ext geo-route --mode snap --snap-label "$label" --max-snap-m 5 \
      --node-label Waypoint --edge-type LANE -d "$DATA/warehouse"
  done
  # What is where, and what is near what, measured on the plane.
  run_ext geo-enrich --from Shelf --to Room --predicate within -d "$DATA/warehouse"
  run_ext geo-enrich --from Dock --to Room --predicate within -d "$DATA/warehouse"
  run_ext geo-enrich --from Charger --to Room --predicate within -d "$DATA/warehouse"
  run_ext geo-enrich --from Room --predicate touches --props sharedBoundaryM \
    -d "$DATA/warehouse"
  run_ext geo-enrich --from Shelf --to Charger --predicate dwithin --distance-m 12 \
    --type NEAR_CHARGER --props distanceM -d "$DATA/warehouse"
  "$PYTHON" "$ROOT/examples/tools/make_warehouse.py" plan "$DATA/warehouse"
}

# The world's countries and the borders between them: Natural Earth's
# 1:110m outlines through geo-import, and every pair that shares a border
# through geo-enrich --predicate touches, with the length they share. One
# small download (cached); the pack is committed, so the app has a
# world-scale store on a fresh checkout.
build_borders() {
  echo "== building borders (Natural Earth 1:110m countries)"
  mkdir -p "$DOWNLOADS"
  src="$DOWNLOADS/ne_110m_admin_0_countries.geojson"
  [ -s "$src" ] || curl -sSfL --max-time 300 -o "$src" "$NE_COUNTRIES_URL"
  "$PYTHON" "$ROOT/examples/tools/make_borders.py" "$src" "$DOWNLOADS/countries.geojson"
  fresh_store "$DATA/borders"
  run_ext geo-import "$DOWNLOADS/countries.geojson" --label Country -d "$DATA/borders"
  XDG_CONFIG_HOME="$XDG" sh "$ROOT/examples/tools/join_borders.sh" "$DATA/borders"
}

# --- main --------------------------------------------------------------------

# Dump a built store to the app's store pack — the last step of every
# build, so local and CI runs serve the same packs the app fetches
# (web/public/stores/<store>/: a manifest and one part per label set and
# relationship pattern). The tiny fixtures pack is committed, so it is
# written uncompressed: its parts diff.
dump_store() {
  node "$ROOT/examples/tools/install_ontology.mjs" "$DATA/$1"
  store_id=$1
  set --
  case "$store_id" in
    fixtures|warehouse|borders) set -- --plain ;;
    pdx) set -- --pdx-walkshed --gtfs-feed "$DOWNLOADS/trimet.zip" ;;
  esac
  mkdir -p "$ROOT/web/public/stores"
  "$PYTHON" "$ROOT/examples/tools/dump_pack.py" "$DATA/$store_id" \
    "$ROOT/web/public/stores/$store_id" --curated "$@" \
    --rewrite-path "$ROOT=."
}

# A story's store (examples/tools/stores/<id>.sh defines build_<id>, with
# any `-` in the id written `_`): build it, then dump its pack.
build_story() {
  . "$ROOT/examples/tools/stores/$1.sh"
  "build_$(echo "$1" | tr '-' '_')"
  dump_store "$1"
}

case "${1:-}" in
  pdx) ensure_dist; ensure_installed; build_pdx; dump_store pdx ;;
  h3-fusion) ensure_dist; ensure_installed; build_h3_fusion; dump_store h3-fusion ;;
  fixtures) ensure_dist; ensure_installed; build_fixtures; dump_store fixtures ;;
  warehouse) ensure_dist; ensure_installed; build_warehouse; dump_store warehouse ;;
  borders) ensure_dist; ensure_installed; build_borders; dump_store borders ;;
  "") ensure_dist; ensure_installed
      build_fixtures; dump_store fixtures
      build_warehouse; dump_store warehouse
      build_borders; dump_store borders
      build_h3_fusion; dump_store h3-fusion
      build_pdx; dump_store pdx
      for story in "$ROOT"/examples/tools/stores/*.sh; do
        [ -f "$story" ] || continue
        build_story "$(basename "$story" .sh)"
      done ;;
  *) if [ -f "$ROOT/examples/tools/stores/$1.sh" ]; then
       ensure_dist; ensure_installed; build_story "$1"
     else
       usage; exit 2
     fi ;;
esac

echo "== done"
