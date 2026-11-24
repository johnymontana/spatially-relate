# The "Where the trace really went" store: one recorded drive through north
# Berkeley, California, against the street network it was driven on.
#
# Sources:
# - OpenStreetMap public GPS trace 11114865 (identifiable; uploaded by the
#   account "sunnypilot" with the description "Routes from sunnypilot
#   0.9.4.1-release (LEXUS RX HYBRID 2020)", recorded on 2023-10-16), from
#   the website's own download link for a public trace. 6,000 positions over
#   ten and a half minutes. Contributed under the OpenStreetMap Contributor
#   Terms; OSM states no separate licence for traces (see
#   examples/tools/README.md).
# - The street network: Geofabrik's Northern California extract of
#   OpenStreetMap, the snapshot of 2026-01-01 (ODbL 1.0, (c) OpenStreetMap
#   contributors), windowed to the trace's surroundings by osm-to-graph's
#   own --bbox. 631 MB, downloaded once; the one-way-out store reads the
#   same file.
#
# make_trace.py does what no package does: it thins the recording to one
# fix a second, drops its first and last 300 m, and rewrites the fixes as
# waypoints (geo-import reads a track as one line; a fix must be a point to
# be snapped). Then every step is a package: osm-to-graph for the streets,
# geo-import for the track and the fixes, geo-route --mode snap for each
# fix's place on the network, geo-route --mode pairs for the path between
# the junctions the fixes snapped to.
TRACE_ID="${TRACE_ID:-11114865}"
TRACE_GPX_URL="${TRACE_GPX_URL:-https://www.openstreetmap.org/trace/$TRACE_ID/data}"
TRACE_OSM_URL="${TRACE_OSM_URL:-https://download.geofabrik.de/north-america/us/california/norcal/norcal-260101.osm.pbf}"
# The trace's extent after trimming, with about 350 m around it.
TRACE_BBOX="${TRACE_BBOX:--122.2910000,37.8740000,-122.2650000,37.8930000}"
# A fix farther than this from every street a car may use is not snapped.
TRACE_MAX_SNAP_M="${TRACE_MAX_SNAP_M:-50}"

build_trace() {
  echo "== building trace (OSM GPS trace $TRACE_ID, bbox $TRACE_BBOX)"
  . "$ROOT/examples/tools/story_lib.sh"
  ensure_pkg osm-to-graph
  osm="$DOWNLOADS/$(basename "$TRACE_OSM_URL")"
  FETCH_RESUME=1 fetch_cached "$TRACE_OSM_URL" "$osm"
  work="$DOWNLOADS/trace"
  mkdir -p "$work"
  fetch_cached "$TRACE_GPX_URL" "$work/osm-trace-$TRACE_ID.gpx"
  "$PYTHON" "$ROOT/examples/tools/make_trace.py" prepare \
    "$work/osm-trace-$TRACE_ID.gpx" "$work" --trim-m 300

  fresh_store "$DATA/trace"
  run_ext osm-to-graph "$osm" --network drive --bbox "$TRACE_BBOX" -d "$DATA/trace"
  run_ext geo-import "$work/track.gpx" --label Track --key name -d "$DATA/trace"
  run_ext geo-import "$work/fixes.gpx" --label Fix --key name -d "$DATA/trace"
  # Each fix to the nearest street a car may use: NEAREST_NODE, with how far
  # the street is from the fix.
  run_ext geo-route --mode snap --snap-label Fix --profile drive \
    --max-snap-m "$TRACE_MAX_SNAP_M" -d "$DATA/trace"
  # The junctions the fixes snapped to, in order, and a drive between each
  # consecutive two.
  "$PYTHON" "$ROOT/examples/tools/make_trace.py" pairs "$DATA/trace" "$work/pairs.csv"
  run_ext geo-route --mode pairs --pairs "$work/pairs.csv" --profile drive --steps \
    -d "$DATA/trace"
  "$PYTHON" "$ROOT/examples/tools/make_trace.py" legs "$DATA/trace" "$work/pairs.csv"
}
