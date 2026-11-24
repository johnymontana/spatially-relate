# Story stores

One shell file per store that a story needs, each defining one function:
`<id>.sh` defines `build_<id with - as _>`. `build_data.sh <id>` sources the
file and calls the function, then dumps the store to the app's pack at
`web/public/stores/<id>/`; `build_data.sh` with no argument builds these
after the stores it defines itself.

The file is sourced by `build_data.sh`, so it has that script's helpers:

- `$ROOT`, `$DATA` (`examples/data`), `$DOWNLOADS` (`examples/data/downloads`,
  a cache: download once, check before fetching), `$PYTHON`;
- `fresh_store <dir>`: an empty target store;
- `run_ext <package> … -d <store>`: a package run from this repo's build,
  in the data-local relate config;
- `run_rel …`: the `relate` binary in that config (`run_rel query -d …`).

Pin every source (a release tag, a dated URL) and add it, with its licence,
to the sources table in `examples/tools/README.md`. Nothing downloaded or
built is committed.
