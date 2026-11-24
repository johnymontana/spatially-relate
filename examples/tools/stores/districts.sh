# The "Drawing districts" store: the census tracts of one county as a dual
# graph, with two districting plans stored on the tracts.
#
# Sources, both from the U.S. Census Bureau and in the public domain:
# - 2020 TIGER/Line census tracts for Oregon (a shapefile in NAD83, EPSG:4269,
#   with clockwise outer rings), cut to Multnomah County (FIPS 41051) by
#   ogr2ogr, which also renames the four attributes the store keeps;
# - the 2020 Centers of Population file for Oregon's tracts, for each
#   tract's 2020 Census population (the Census Data API needs a key; this
#   file does not).
#
# geo-import reads the shapefile and geo-enrich writes every pair of tracts
# that touch, with the length of boundary they share. make_districts.py then
# does what no package does: it sets each tract's population and stores two
# plans of four districts (see its docstring for exactly how).
TIGER_TRACTS_URL="${TIGER_TRACTS_URL:-https://www2.census.gov/geo/tiger/TIGER2020/TRACT/tl_2020_41_tract.zip}"
CENPOP_TRACTS_URL="${CENPOP_TRACTS_URL:-https://www2.census.gov/geo/docs/reference/cenpop2020/tract/CenPop2020_Mean_TR41.txt}"
# The county, by its three-digit FIPS code within the state of the two files.
DISTRICTS_COUNTY="${DISTRICTS_COUNTY:-051}"

build_districts() {
  echo "== building districts (2020 TIGER/Line tracts, county $DISTRICTS_COUNTY)"
  command -v ogr2ogr >/dev/null 2>&1 || \
    die "ogr2ogr (GDAL) is not on PATH: it cuts one county out of the state's tract file"
  tiger="$DOWNLOADS/tiger"
  mkdir -p "$tiger"
  zip="$tiger/$(basename "$TIGER_TRACTS_URL")"
  layer=$(basename "$TIGER_TRACTS_URL" .zip)
  cenpop="$tiger/$(basename "$CENPOP_TRACTS_URL")"
  agent="spatially-relate-examples (store build; one cached download)"
  [ -s "$zip" ] || curl -sSfL --retry 3 --max-time 600 -A "$agent" -o "$zip" "$TIGER_TRACTS_URL"
  [ -s "$cenpop" ] || curl -sSfL --retry 3 --max-time 300 -A "$agent" -o "$cenpop" "$CENPOP_TRACTS_URL"

  rm -rf "$tiger/state" "$tiger/county"
  mkdir -p "$tiger/state" "$tiger/county"
  unzip -q -o "$zip" -d "$tiger/state"
  # One county of the state's file, still a shapefile in NAD83: geo-import
  # reprojects it and re-orients its rings.
  ogr2ogr -sql "SELECT GEOID, NAMELSAD AS name, ALAND AS landM2, AWATER AS waterM2 \
FROM $layer WHERE COUNTYFP = '$DISTRICTS_COUNTY'" \
    "$tiger/county/tracts.shp" "$tiger/state/$layer.shp"

  fresh_store "$DATA/districts"
  run_ext geo-import "$tiger/county/tracts.shp" --label Tract --key GEOID \
    -d "$DATA/districts"
  # TIGER tracts share their boundary vertices exactly, so the default
  # tolerance (0.05 m) finds the same pairs as 0 or 5 m does.
  run_ext geo-enrich --from Tract --predicate touches --props sharedBoundaryM \
    -d "$DATA/districts"
  "$PYTHON" "$ROOT/examples/tools/make_districts.py" population "$DATA/districts" \
    "$cenpop" "$DISTRICTS_COUNTY"
  "$PYTHON" "$ROOT/examples/tools/make_districts.py" plans "$DATA/districts"
}
