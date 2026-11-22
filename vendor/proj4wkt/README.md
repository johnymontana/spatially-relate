# Vendored proj4wkt 0.2.0

This directory is crates.io `proj4wkt` 0.2.0 (MIT OR Apache-2.0,
https://github.com/3liz/proj4wkt-rs/), patched into the workspace via
`[patch.crates-io]` in the root `Cargo.toml`, with one change: `src/wasm.rs`
and the wasm-only dependency set are dropped. Upstream unconditionally
compiles a `#[wasm_bindgen(start)] fn main` on wasm32-unknown-unknown,
which collides with the `main` of any `wasm-bindgen-test` binary that
links the crate and runs at module start in every consumer's wasm
package. Nothing in this workspace uses that entry point.

---

# Proj4wkt

Convert WKT strings to proj4 strings.

Support both WKT1 and WKT2 formats.

This is a companion crate for `proj4rs`: because of this conversions are limited
to projection supported by `proj4rs`. As more projection will be supported in proj4rs, more conversions will be supported in `proj4wt.

Documentation on [doc.rs](https://docs.rs/proj4wkt/)

### Limitations

PROJ add known shift datum from its database for some datums even when the WKT has no TOWGS84;
because proj4wkt does not use database these corrections are not available.

## Compiling for WASM

Install [wasm-pack](https://rustwasm.github.io/wasm-pack/book/)

```
wasm-pack build --target web --no-default-features
```

Or if you have installed [cargo-make](https://sagiegurari.github.io/cargo-make/), use the following
command:

```
cargo make wasm
```

### Running the WASM example

There is a [`index.html`] file for testing the WASM module in a navigator.

For security reason you need to run it from a server; you can pop up
a server from python with the following command:

```
python3 -m http.server
```

The server will automatically serve the `index.html` file in the current directory.
