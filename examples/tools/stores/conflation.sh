# The "Same place, two names" store: the points of interest of one part of
# Portland, Oregon from two sources that do not share an id, and which of
# them are the same place.
#
# Sources:
# - OpenStreetMap: Geofabrik's Oregon extract, the snapshot of 2026-01-01
#   (ODbL 1.0, (c) OpenStreetMap contributors), windowed to the box by
#   osm-to-graph's own --bbox. 244 MB, downloaded once. osm-to-graph reads
#   tagged *nodes* as points of interest: a shop mapped as a building
#   outline is not among them.
# - Overture places, release $OVERTURE_RELEASE (CDLA-Permissive-2.0), read
#   for the box straight from the public bucket by overture-to-graph. They
#   come from Meta, Microsoft, Foursquare and others, not from OpenStreetMap.
#
# The snapshot is ten months older than the release: a place that opened in
# between is in one source only.
#
# Both importers write (:Place), so make_conflation.py moves the
# OpenStreetMap points to (:OsmPoi) between the two imports. geo-enrich then
# writes every pair within the radius as a CANDIDATE, and make_conflation.py
# scores the names and stores the matches (see its docstring for exactly
# how). osm-to-graph cannot import points without a street network, so the
# drivable streets of the box are in the store too; nothing here uses them.
CONFLATION_OSM_URL="${CONFLATION_OSM_URL:-https://download.geofabrik.de/north-america/us/oregon-260101.osm.pbf}"
# Nob Hill and the Pearl District: minLon,minLat,maxLon,maxLat.
CONFLATION_BBOX="${CONFLATION_BBOX:--122.7050000,45.5220000,-122.6750000,45.5360000}"
# Of the pairs with the same normalised name within 250 m in this box,
# 95.5 % are within 50 m and 97.6 % within 100 m, which holds three times
# the candidates (docs/recipes/conflation.md).
CONFLATION_RADIUS_M="${CONFLATION_RADIUS_M:-50}"

build_conflation() {
  echo "== building conflation (bbox $CONFLATION_BBOX)"
  . "$ROOT/examples/tools/story_lib.sh"
  ensure_pkg osm-to-graph
  osm="$DOWNLOADS/$(basename "$CONFLATION_OSM_URL")"
  FETCH_RESUME=1 fetch_cached "$CONFLATION_OSM_URL" "$osm"

  fresh_store "$DATA/conflation"
  run_ext osm-to-graph "$osm" --network drive --bbox "$CONFLATION_BBOX" \
    --tags amenity --tags shop --tags tourism --tags office --tags leisure \
    --tags craft --tags healthcare -d "$DATA/conflation"
  "$PYTHON" "$ROOT/examples/tools/make_conflation.py" relabel "$DATA/conflation"
  run_ext overture-to-graph --theme places \
    --release "$OVERTURE_RELEASE" --bbox "$CONFLATION_BBOX" -d "$DATA/conflation"
  # Candidate generation: one spatial join, from the named points only.
  run_ext geo-enrich --from OsmPoi --to Place --predicate dwithin \
    --distance-m "$CONFLATION_RADIUS_M" --type CANDIDATE --props distanceM \
    --from-where "n.name IS NOT NULL" -d "$DATA/conflation"
  "$PYTHON" "$ROOT/examples/tools/make_conflation.py" names "$DATA/conflation"
  "$PYTHON" "$ROOT/examples/tools/make_conflation.py" match "$DATA/conflation"
}
