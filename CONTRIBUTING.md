# Contributing

Read [AGENTS.md](AGENTS.md) first. It lists the hard rules, the dependency pins and when a change needs a
[decision record](docs/adr/README.md).

## Local checks

```sh
cargo test --locked --workspace --exclude e2e
cargo build --locked --workspace
cargo test --locked -p e2e
cargo fmt --all -- --check
cargo clippy --locked --workspace --all-targets -- -D warnings
python3 tests/check_adr.py
```

The end-to-end tests use `RELATE_BIN` or `relate` on your path. Locally they skip
without a compatible host. CI requires the pinned CLI and a nightly run also
checks the newest stable CLI tag. See [AGENTS.md](AGENTS.md) for dependency pins.

## What runs on a pull request

| Suite | What it checks |
| --- | --- |
| Native | Formatting, Clippy, unit and integration tests on Linux and macOS, all eleven extension handshakes, CLI workflows and MCP round trips |
| Live data | Public S3 range reads, Overture imports, routing on a real OpenStreetMap extract, and one chunk of a public CMIP6 Zarr store |
| WebAssembly | [Bridge tests](crates/relate-geo-web/tests/web.rs) compiled for wasm32 and run with the embedded database in Node |
| JavaScript | [Unit and integration tests](browser/test/), a fresh tarball install, TypeScript checks and a dedicated Chrome worker using OPFS |
| Browser | Every [Playwright spec](web/test/), including live imports and four generated stories, plus guided queries and the production build |
| Examples | Python helpers, native ontology installation, [benchmark graphs](examples/bench/fixtures/README.md), the ADR vault and Quarto rendering |

The [workflow](.github/workflows/ci.yml) rebuilds the native fixtures pack and
compares it to a browser import from the same revision. The comparison covers
keys, properties, geometry, directed endpoints and relationship properties.
The [offline road and building comparison](tests/parity/README.md) also
replays a join and a route in both the CLI and a worker using the packed
JavaScript library, with full and windowed imports.
The [browser guide](browser/README.md#development) and [app checks](web/README.md#checks)
give the local commands.

## Diagrams

Edit the [README diagrams](examples/site/images/) in [Nifdi](https://nifdi.app/) or with its local MCP server (`npx -y @nifdi/mcp`). Keep the `.nifdi.svg` extension and embedded model so each SVG stays editable.

## Documentation

The site follows [Diátaxis](https://diataxis.fr/). Decide what a page is for before writing it:

| Kind | The reader wants to | Write it as |
| --- | --- | --- |
| Tutorial | Learn by doing | A lesson that always works on the fixtures, with the output to expect. No options, little explanation |
| How-to guide | Finish a task | Steps towards one result, for someone who knows the basics |
| Reference | Look something up | Facts in a fixed shape: flags, properties, limits |
| Explanation | Understand why | Reasons, trade-offs and alternatives. No steps |

`examples/site/_diataxis.py` lists every page under one kind. That list drives the sidebars,
the section index pages and `llms.txt`. `python3 tests/check_diataxis.py` fails when a page is
unplaced, listed twice or declares another kind. Tutorials live in `docs/tutorials/`, recipes
in `docs/recipes/`, and their output is recorded from a real run.

- `docs/*.md`, the recipes and each command's `README.md` are also site pages.
  [`examples/site/_reference.py`](examples/site/_reference.py) renders them.
  Add a new guide to its `CONCEPTS` list.
- Describe every manifest flag in [`skills/spatially-relate/flags.md`](skills/spatially-relate/flags.md).
  The site build fails on a flag without a meaning.
- [`examples/site/_llms.py`](examples/site/_llms.py) publishes `llms.txt` and the Markdown twins after a render.
