# Helpers for a story store's build (examples/tools/stores/<id>.sh), sourced
# from inside its build function:
#
#   . "$ROOT/examples/tools/story_lib.sh"
#   ensure_pkg osm-to-graph
#   fetch_cached "$URL" "$DOWNLOADS/file"
#
# They use build_data.sh's $ROOT, $DIST, $DOWNLOADS, run_rel and die.

# A package build_data.sh does not assemble itself (its PKGS list): build it
# from this repo, assemble dist/<pkg> when the executable is newer than the
# assembled copy, and install it into the data-local relate config,
# replacing an installed copy only when it was just assembled again. What
# ensure_dist and ensure_installed do for the others.
ensure_pkg() {
  pkg="$1"
  cargo build --release -q -p "$pkg" --manifest-path "$ROOT/Cargo.toml"
  refreshed=""
  if [ ! -x "$DIST/$pkg/$pkg" ] || [ "$ROOT/target/release/$pkg" -nt "$DIST/$pkg/$pkg" ]; then
    echo "== assembling $pkg (dist/$pkg)"
    mkdir -p "$DIST/$pkg"
    cp "$ROOT/extensions/$pkg/package/extension.json" "$DIST/$pkg/"
    cp "$ROOT/target/release/$pkg" "$DIST/$pkg/"
    refreshed="yes"
  fi
  force=""
  # Not `grep -q`: it closes the pipe at the first match, and relate
  # panics printing the rest of its list into a closed pipe.
  if run_rel extension list | grep "^$pkg " >/dev/null; then
    [ -n "$refreshed" ] || return 0
    force="--force"
  fi
  echo "== installing $pkg (from $DIST/$pkg)"
  run_rel extension install "$pkg" --from "$DIST/$pkg" $force
}

# Download a URL to a file once: a file that is already there is kept. The
# download lands under a .part name and is moved into place when it is
# whole, so an interrupted one is never mistaken for the file. With
# FETCH_RESUME=1 an interrupted download is resumed (a large static file);
# otherwise it starts again (a query's answer cannot be resumed). Extra
# arguments go to curl (-G, --data-urlencode).
fetch_cached() {
  url="$1"
  out="$2"
  shift 2
  [ -s "$out" ] && return 0
  mkdir -p "$(dirname "$out")"
  echo "== downloading $url"
  if [ "${FETCH_RESUME:-}" = 1 ]; then resume="-C -"; else resume=""; rm -f "$out.part"; fi
  # curl's default retry list excludes a refused TCP connection (exit 7).
  # Every request here is a GET and writes only to the temporary file.
  curl -fSL --retry 3 --retry-all-errors --retry-delay 10 --connect-timeout 30 $resume \
    -A "spatially-relate-examples (build script)" -o "$out.part" "$@" "$url" ||
    die "could not download $url"
  mv "$out.part" "$out"
}
