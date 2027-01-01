#!/bin/sh
# Install or upgrade the spatially-relate extensions for Relate.
#
#   sh install.sh                        all eleven extensions
#   sh install.sh geo-import geo-enrich  only the named ones
#   sh install.sh --replace              also replace copies installed another way
#
# The release workflow fills in VERSION and COMMIT. Relate resolves the tag,
# refuses it unless it still names COMMIT, and checks each archive's SHA-256.
# This script downloads nothing itself. It needs `relate` on PATH (or in
# RELATE_BIN) and macOS or Linux on amd64 or arm64. Set GITHUB_TOKEN if a
# shared network runs into GitHub's limit for anonymous requests.
set -eu

VERSION="@VERSION@"
COMMIT="@COMMIT@"
REPO="johnymontana/spatially-relate"
PACKAGES="geo-inspect geo-import overture-to-graph osm-to-graph gtfs-to-graph parcel-to-graph geo-enrich geo-route geo-analyze geo-export geo-describe"

fail() {
  echo "error: $*" >&2
  exit 1
}

usage() {
  echo "Usage: install.sh [--replace] [EXTENSION...]"
  echo "Installs spatially-relate $VERSION. With no names, installs: $PACKAGES"
}

main() {
  replace=""
  wanted=""
  for arg in "$@"; do
    case "$arg" in
      --help | -h) usage; exit 0 ;;
      --replace) replace=1 ;;
      -*) usage >&2; fail "unknown option $arg" ;;
      *)
        case " $PACKAGES " in
          *" $arg "*) wanted="$wanted $arg" ;;
          *) fail "unknown extension $arg. Choose from: $PACKAGES" ;;
        esac ;;
    esac
  done
  [ -n "$wanted" ] || wanted="$PACKAGES"
  [ "${#COMMIT}" -eq 40 ] || fail "this is the template. Download install.sh from a release"

  relate="${RELATE_BIN:-relate}"
  command -v "$relate" >/dev/null 2>&1 ||
    fail "relate is not on PATH. Install it first: https://github.com/relatedb/relate#other-install-options"
  "$relate" extension --help 2>/dev/null | grep -q -e --approve ||
    fail "this relate cannot install pinned GitHub releases. Run: relate upgrade"

  source="$REPO@v$VERSION"
  installed=$("$relate" extension list)
  # Look at every package before changing any of them.
  conflicts=""
  for name in $wanted; do
    tier=$(printf '%s\n' "$installed" | awk -v n="$name" '$1 == n {print $3}')
    case "$tier" in
      "" | github-pin) ;;
      *) conflicts="$conflicts $name" ;;
    esac
  done
  if [ -n "$conflicts" ] && [ -z "$replace" ]; then
    echo "These extensions were installed another way, for example with --from:$conflicts" >&2
    fail "nothing changed. Run again with --replace to remove and reinstall them"
  fi

  for name in $wanted; do
    if printf '%s\n' "$installed" |
      awk -v n="$name" -v v="$VERSION" -v s="$source" '$1 == n && $2 == v && $4 == s {found = 1} END {exit !found}'; then
      echo "$name $VERSION is already installed"
      continue
    fi
    case " $conflicts " in
      *" $name "*) "$relate" extension remove "$name" ;;
    esac
    "$relate" extension install "$name" --github "$source" --approve "$COMMIT" || {
      echo "If GitHub refused the request, wait or set GITHUB_TOKEN, then run this again. It continues where it stopped." >&2
      fail "could not install $name"
    }
  done
  echo "spatially-relate $VERSION is ready. Try: relate run geo-inspect --help"
}

# Called last, so a download that was cut short runs nothing.
main "$@"
