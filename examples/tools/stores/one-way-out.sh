# The "One way out" store: the streets of Paradise, California, the fire
# hazard zones they lie in, and every part of the network that one closed
# street cuts off.
#
# Sources:
# - The street network: Geofabrik's Northern California extract of
#   OpenStreetMap, the snapshot of 2026-01-01 (ODbL 1.0, (c) OpenStreetMap
#   contributors), windowed to the town by osm-to-graph's own --bbox. 631 MB,
#   downloaded once; the trace store reads the same file. This is
#   osm-to-graph on real data: a regional extract, not a synthetic grid.
# - CAL FIRE's Fire Hazard Severity Zones, from the Office of the State Fire
#   Marshal's two public feature services: the State Responsibility Area map
#   adopted on 2024-04-01 (FHSZSRA_23_3) and the Local Responsibility Area
#   map dated 2025-03-24 (FHSZLRA25_v1_All). One query each, for the zones
#   that intersect the box. The zones come whole (one is a single polygon
#   over the northern Sierra foothills, 178,625 vertices), so ogr2ogr cuts
#   them to the box.
#
# make_egress.py does what no package does: it finds the network's bridges
# (the streets whose closure cuts junctions off) and writes each pocket
# behind one as a feature. Everything else is a package: osm-to-graph for
# the streets, geo-import for the zones and the pockets, geo-enrich for
# which zone each junction is in.
OWO_OSM_URL="${OWO_OSM_URL:-https://download.geofabrik.de/north-america/us/california/norcal/norcal-260101.osm.pbf}"
FHSZ_SERVICES="${FHSZ_SERVICES:-https://services1.arcgis.com/jUJYIo9tSA7EHvfZ/arcgis/rest/services}"
# The box the streets are imported for, and the box inside it that is
# judged: a junction in the margin between the two counts as outside, where
# the roads go on (see make_egress.py). minLon,minLat,maxLon,maxLat.
OWO_BBOX="${OWO_BBOX:--121.6800000,39.7000000,-121.5300000,39.8300000}"
OWO_JUDGED="${OWO_JUDGED:--121.6680000,39.7100000,-121.5420000,39.8200000}"

build_one_way_out() {
  echo "== building one-way-out (Paradise, California; bbox $OWO_BBOX)"
  command -v ogr2ogr >/dev/null 2>&1 || \
    die "ogr2ogr (GDAL) is not on PATH: it cuts the hazard zones to the box"
  . "$ROOT/examples/tools/story_lib.sh"
  ensure_pkg osm-to-graph
  osm="$DOWNLOADS/$(basename "$OWO_OSM_URL")"
  FETCH_RESUME=1 fetch_cached "$OWO_OSM_URL" "$osm"

  work="$DOWNLOADS/one-way-out"
  mkdir -p "$work"
  for layer in FHSZSRA_23_3 FHSALRA25_v1_All; do
    fetch_cached "$FHSZ_SERVICES/$layer/FeatureServer/0/query" "$work/$layer.geojson" -G \
      --data-urlencode "where=1=1" \
      --data-urlencode "geometry=$OWO_BBOX" \
      --data-urlencode "geometryType=esriGeometryEnvelope" \
      --data-urlencode "inSR=4326" \
      --data-urlencode "spatialRel=esriSpatialRelIntersects" \
      --data-urlencode "outFields=OBJECTID,SRA,FHSZ,FHSZ_Description" \
      --data-urlencode "outSR=4326" \
      --data-urlencode "f=geojson"
    rm -f "$work/zones-$layer.geojson"
    # Cut to the box, and name the properties the store keeps. The key is
    # the responsibility area and the source's own object id.
    ogr2ogr -f GeoJSON -makevalid \
      -clipsrc $(echo "$OWO_BBOX" | tr ',' ' ') \
      -dialect SQLite -sql "SELECT 'fhsz/' || SRA || '/' || OBJECTID AS key, \
FHSZ_Description || ' (' || SRA || ')' AS name, FHSZ_Description AS zone, FHSZ AS fhsz, \
SRA AS responsibility, geometry FROM \"$layer\"" \
      -lco RFC7946=YES "$work/zones-$layer.geojson" "$work/$layer.geojson"
  done

  fresh_store "$DATA/one-way-out"
  run_ext osm-to-graph "$osm" --network drive --bbox "$OWO_BBOX" -d "$DATA/one-way-out"
  for layer in FHSZSRA_23_3 FHSALRA25_v1_All; do
    run_ext geo-import "$work/zones-$layer.geojson" --label HazardZone --key key \
      -d "$DATA/one-way-out"
  done
  # Which zone each junction is in.
  run_ext geo-enrich --from Junction --to HazardZone --predicate within --type IN_ZONE \
    -d "$DATA/one-way-out"
  # The pockets: found by a bridge search over the stored network, imported
  # as features, then tied to their junctions.
  "$PYTHON" "$ROOT/examples/tools/make_egress.py" pockets "$DATA/one-way-out" "$work" "$OWO_JUDGED"
  run_ext geo-import "$work/pockets.geojson" --label Pocket --key key -d "$DATA/one-way-out"
  "$PYTHON" "$ROOT/examples/tools/make_egress.py" link "$DATA/one-way-out" "$work"
  # Stop stale headlines from reaching Pages. A changed network, access
  # policy or pocket set needs a new comparison and reviewed prose.
  "$PYTHON" "$ROOT/examples/tools/egress_sensitivity.py" "$DATA/one-way-out" \
    --check "$ROOT/examples/tools/egress_scenarios.json" > "$work/scenarios.json"
}
