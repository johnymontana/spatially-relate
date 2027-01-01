# Source catalogue

A source record is one JSON file that describes one upstream parcel source: where it is,
which licence it has, and how its fields map to the columns of the
[parcel schema](../schema/parcel.md). [`source.md`](../schema/source.md) is the reference for
every field. A record holds no parcel data.

The path is `<country>/<region>/<name>.json`. A directory named `lookups` holds tables that
several records share, and no records. A *geometry source* has the polygons. A *table source*
has no polygons and adds columns to the geometry source that its `joins` names.

## Status

| Status | Meaning |
| --- | --- |
| `candidate` | Not probed, or its licence not read by a person. Never harvested in CI |
| `verified` | Probed, and its licence read by a person, who is named in `license.reviewed` |
| `broken` | Was verified, now fails |
| `retired` | No longer used, kept for old releases |

**Every record here is a candidate.** The licence class is a first reading and not a review.
It stays so until a person reads the terms at `license.url`, settles the open points in
`notes`, and adds `license.reviewed`. Where two texts of one publisher disagree, the record has
the more restrictive class and its `notes` say why.

## Licence classes

| Class | In short |
| --- | --- |
| `open` | An explicit grant without conditions |
| `attribution` | An explicit grant that asks for credit |
| `presumed` | Public with a disclaimer and no licence. Waits for the legal review |
| `restricted` | The terms forbid redistribution or commercial use. Never in a public release |

[`source.md`](../schema/source.md#licence-classes) has the full definitions. A joined table
can lower the class of a whole county, as Kauai's table does in Hawaii.

## Records

Features are rows of the source, from counts read live unless marked. Fewer become parcels,
because roads, water and rows without a number are dropped. "Owners" says whether the source
carries owner names, and not whether a release publishes them.

| State | Record | Class | Owners | Features | Verified live on 2027-01-01 |
| --- | --- | --- | --- | --- | --- |
| Connecticut | `us-ct-parcels-cama` | `open` | yes | 1,320,686 | Layer, fields, counts, licence field of the item. Samples fetched and run through the pipeline |
| Florida | `us-fl-parcels-*` (8 records) | `restricted` | no | 10,951,117 | Terms, file listing, projection and row count of all 67 county files. Nine counties run |
| Florida | `us-fl-nal-*` (8 tables) | `restricted` | yes | one row per tax account | Terms, guide, header of all 67 rolls. Fourteen rolls read in full |
| Hawaii | `us-hi-parcels` | `presumed` | no | 384,035 | File read in full, and its terms |
| Hawaii | `us-hi-hawaii-county` (table) | `presumed` | yes, large landowners only | 135,718 | File read in full, and its terms |
| Hawaii | `us-hi-maui-county` (table) | `presumed` | no | 51,245 | File read in full, and its terms |
| Hawaii | `us-hi-kauai-county` (table) | `presumed` | yes | 25,119 | File read in full, with the County's terms inside it |
| Hawaii | `us-hi-honolulu-values` (table) | `presumed` | no | 325,569 | Fields, counts, terms. A sample run |
| Hawaii | `us-hi-honolulu-classes` (table) | `presumed` | no | 327,182 | Fields, counts, terms. A sample run |
| Hawaii | `us-hi-honolulu-owners` (table) | `presumed` | yes | 590,618 | Fields, counts, terms. A sample run |
| Hawaii | `us-hi-honolulu-addresses` (table) | `presumed` | no | 205,018 | Fields, counts, terms. A sample run |
| Mississippi | `us-ms-west` | `open` | yes | 878,999 | Terms, page, all attribute rows. Geometry of a sample |
| Mississippi | `us-ms-east` | `open` | yes | 1,127,050 | Terms, page, two thirds of the attribute rows. Geometry of a sample |
| Texas | `us-tx-stratmap` | `open` | yes | about 14.8 million (a third party's 2025 copy) | Catalogue, file list, schema document, licence. **Not the files**: their host refuses automated requests |
| Utah | `us-ut-parcels` | `attribution` | no | 1,605,612 | Layer, counts, terms. A sample run |
| Utah | `us-ut-lir`, `us-ut-lir-buildings` (tables) | `attribution` | no | 28 and 27 county layers | Fields and counts of every layer, terms. A sample run |
| Utah | `us-ut-lir-daggett`, `us-ut-lir-daggett-buildings` (tables) | `attribution` | no | 5,217 | Fields, counts, terms. A sample run |
| Virginia | `us-va-statewide` | `open` | no | 3,721,841 | Terms, layer definition, counts. 17,000 rows run. The 1 GB file was not downloaded whole |
| Virginia | `us-va-tax-map` | `open` | no | 456,817 | Terms, layer definition, counts. 5,000 rows run |
| Virginia | `us-va-chesterfield-roll` (table) | `open` | yes | 150,107 | Terms. All rows read |
| Virginia | `us-va-lynchburg-roll` (table) | `open` | yes | 32,609 | Terms. All rows read |
| Virginia | `us-va-newport-news-roll` (table) | `open` | yes | 54,438 | Terms. All rows read |
| Virginia | `us-va-richmond-city-roll` (table) | `open` | yes | 76,879 | Terms. All rows read |
| Virginia | `us-va-roanoke-city-roll` (table) | `open` | yes | 44,492 | Terms. All rows read |
| Washington | `us-wa-statewide` | `open` | no | 3,321,859 | Layer, fields, counts, terms. A sample run |
| Wisconsin | `us-wi-statewide` | `open` | yes | 3,574,646 | Page, schema document, terms, file size. Fields from an earlier copy of the same size. Thirteen counties run |

"A sample run" means that rows went through the stages `conform`, `write` and `check` without
a fault. No record has been run on a whole state except `us-hi-parcels`, and no sample went
through `stamp`. Several mappings were corrected after the sample runs. The notes of a record
say what was inferred and not read.

## Parts and continuity

New records may give each part its [coordinate system or join keys](../schema/source.md#joins).
Keep the existing Florida zones and Utah county exceptions under their own IDs.
Combining them would change source credits, cache keys and selection by record
for existing builds. First compare county coverage, redactions and joins on a
fresh collection. The Virginia tables now share a download for identical URLs.

## Points that hold a release back

- **Florida** is `restricted`. The Department of Revenue's page on this data says that there
  are no restrictions on the use of tax rolls, and its Conditions of Use page forbids copying
  any state web site. A person must decide which applies. Until then Florida has no public file
  and its records are a recipe: a user runs the pipeline on their own machine.
- **Hawaii** is `presumed` in every record and waits for the legal review. The State's notice
  calls the data public domain and exempts it from the portal's Terms of Use, which forbid
  commercial use. The maintainer decided on 2027-01-01 to hold Hawaii until the review settles
  which text applies. This is an exception to the rule above that a record takes the more
  restrictive class. Kauai County's and Honolulu's tables carry terms of their own as well.
- **Washington** has three known rows with a person's name in the address field. The record
  leaves those parcels out. The pipeline also checks [public text](../schema/parcel.md#public-text).
- **Wisconsin** lets a judicial officer ask for removal of personal information. The notes name
  the statute, which a person must read.

## Add or change a record

1. Write the record by [`source.md`](../schema/source.md), with the status `candidate`.
2. Quote the terms word for word in `license.text`, from the page that `license.url` names.
3. Never commit real data: no parcel record, owner name, address or credential. Describe the
   shape of a name in `notes`, and do not quote it.
4. Run `python3 -m pytest parcels/tests/test_sources.py -q`.
