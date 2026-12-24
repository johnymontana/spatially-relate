# Portland benchmark fixture

[`pdx.json.xz`](pdx.json.xz) is a projection of the
[published PDX pack](https://johnymontana.github.io/spatially-relate/app/stores/pdx/manifest.json).
Its 151,163 nodes and 177,642 directed relationships supply the columns and
paths used by the [66 benchmark questions](../questions.json). CI can replay the
historical TriMet service day even after the current feed stops including it.

The projection preserves row order and numeric precision. Each row's position
replaces the original feature ID for linking, except that Stop also retains
its GTFS key for lookups. It omits geometry, unused edge types and source
identifiers. The only site addresses are the three sites referenced by the
containment questions and the highest-value parcel question. Place names
are limited to pharmacies and building names to towers at least 80 metres
high or 25 floors tall. There are no owner names or mailing addresses.

Use the full PDX build for exploration and model scoring. This smaller graph
is for testing query results. Its label and relationship counts intentionally
differ from the full store fingerprint in `ground_truth.json`.

## Reproduce the tests

Use the [example build prerequisites](../../tools/README.md#requirements).
From a clean checkout with no existing stores at the default paths, run

```sh
python examples/bench/pdx_fixture.py examples/data/pdx
python examples/bench/raw_store.py
python -m pytest examples/bench/test_harness.py -k 'ground_truth_on_file or raw_view'
```

The loader refuses to overwrite an existing store. For an isolated run use
the two scripts' explicit output paths and check both graphs directly.

```sh
work=$(mktemp -d)
python examples/bench/pdx_fixture.py "$work/pdx"
python examples/bench/raw_store.py --store "$work/pdx" --out "$work/pdx-raw"
python examples/bench/ground_truth.py --store "$work/pdx" --check
python examples/bench/ground_truth.py --raw "$work/pdx-raw"
```

## Regeneration and sources

The archived input pack used Overture Maps release `2026-11-18.0`,
TriMet's `20261118` service day with the first 1,000 trips by ID, and
Metro RLIS public tax lots. The published pack can change. The SHA-256
of the original `manifest.json` is
`1db8c15a9a4a36c1687c820d179b57b601bf7fa37ab4ba69bd18f3370508f517`.

To regenerate from a local copy of that pack, run
`python examples/bench/pdx_fixture.py --project /path/to/stores/pdx`.
The [generator](../pdx_fixture.py) reads the compressed JSON Lines parts.
Review retained site and organization names and run both checks above
before committing any refresh.

See [source releases and licences](../../tools/README.md#sources-pinned).
Data from Overture Maps Foundation, © [OpenStreetMap contributors](https://www.openstreetmap.org/copyright)
under ODbL 1.0, Overture places under CDLA-Permissive 2.0,
[TriMet](https://developer.trimet.org/) and
[Metro RLIS](https://rlisdiscovery.oregonmetro.gov/pages/open-database-license).
