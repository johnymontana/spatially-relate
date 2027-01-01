# Parcels

Public parcel data for the United States, Canada and the United Kingdom: a catalogue of
sources, a pipeline that puts them in one form, and the schema of that form. The extension
`parcel-to-graph` imports the result into a Relate store. The plan is
`relate-spatial-parcels-plan.md` at the root of the repository; its §9 holds the decisions.

| Part | Directory | What it is | State |
| --- | --- | --- | --- |
| Sources | `sources/` | One JSON record per upstream source: where it is, its licence, how its fields map. See [`sources/README.md`](sources/README.md) | Nine US states, 42 records, all candidates |
| Pipeline | [`pipeline/`](pipeline/README.md) | Python stages from an upstream file to normalised GeoParquet, and from there to a published release | Runs on the fixtures and on samples of real sources. Nothing has been published |
| Schema | [`schema/`](schema/) | The contract between the pipeline and the importer | Version 0.1 |

The schema directory:

| File | Contents |
| --- | --- |
| [`parcel.md`](schema/parcel.md) | The normalised parcel file and the graph it becomes |
| [`source.md`](schema/source.md) | The source record |
| [`release.md`](schema/release.md) | The published release: manifest, area index, attribution, prebuilt stores. Its own version, 0.1 |
| `columns.json`, `areas.json`, `owner_names.json`, `source.schema.json`, `release.schema.json` | The same rules for machines. Where prose and JSON differ, the JSON is right |
| `__init__.py`, `release.py`, `check.py` | A Python loader, the reference functions, and a checker for one file |

Synthetic data in every shape the schema allows is in
[`fixtures/parcels/`](../fixtures/parcels/README.md).

The tests need Python 3.11 or newer and GDAL 3.8 or newer. From the repository root:

```sh
pip install -r parcels/requirements.txt
python3 -m pytest parcels/tests -q     # check the fixtures and the documents
python3 -m parcels.schema              # rewrite the tables of parcel.md after an edit
python3 fixtures/parcels/make.py       # rewrite the fixtures
```
