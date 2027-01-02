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

**The US records are verified, except those of Montana, New Jersey, Ohio and Texas.** The
maintainer reviewed the terms of the other US sources and of Texas on 2027-01-02 and confirmed
their class. Texas stays a candidate because nobody has opened its official files. The records
of Montana, New Jersey and Ohio were added later that day, and a person has yet to read their
terms. Being verified does not open a release to a source: Hawaii is `presumed` and
Florida is `restricted`, and both stay out.

**The Canadian and UK records are candidates.** Their class is a first reading and not a review.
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

### Canada

| Province | Record | Class | Owners | Sample and coverage |
| --- | --- | --- | --- | --- |
| British Columbia | `ca-bc-parcels` | `attribution` | no | 2,505,872 polygons. The dashed PID takes precedence over a Crown PIN |
| British Columbia | `ca-bc-vancouver-tax-report` (table) | `restricted` | no | 2026 values, tax and year built. Supply explicitly with `--table` for a local join |
| New Brunswick | `ca-nb-assessment` | `attribution` | no | 484,526 assessment accounts with values and tax. Sole candidate for a release of jurisdiction 13 |
| New Brunswick | `ca-nb-parcels` | `attribution` | no | 605,580 registry features. Local recipe only |
| Nova Scotia | `ca-ns-accounts` | `attribution` | no | 654,642 accounts. The coordinate columns each have 50,995 blanks |
| Nova Scotia | `ca-ns-assessment`, `ca-ns-residential` (tables) | `attribution` | no | 654,642 accounts in the 2026 roll and 386,186 dwelling rows |
| Québec | `ca-qc-roll-points` | `attribution` | no | 3,747,008 assessment points in the April 2026 geodatabase |
| Québec | `ca-qc-roll-units`, `ca-qc-roll-addresses` (tables) | `attribution` | no | Values, use, building facts and first civic address. Use GDAL 3.12.4 or a version that reads the units table |

Canadian sources await legal review. The samples above describe source rows before
normalisation. The Nova Scotia and Québec points identify assessment accounts.
Neither source supplies an open cadastral polygon here.

- British Columbia's tax table stays restricted until a person confirms the City
  may sublicense values from BC Assessment. The provincial fabric remains separate.
- Release only the New Brunswick assessment map after approval. Use separate
  local stores for the two maps. Assessment accounts and registry parcels
  share 7,821 numbers that can identify different land. The free-text location
  field and sales remain unmapped pending privacy review.
- Nova Scotia's service limits the response size. Check each record's query
  against the current count before a harvest. The local sample yielded 46 points
  from 51 accounts and five empty geometries. It passed the pipeline checks.
- Québec forbids re-identifying owners. Keep the three records on the same vintage.
  Review unmapped municipality codes before comparing totals. The records explain
  which codes the pipeline counts as missing a jurisdiction.

### United States

| Region | Record | Class | Owners | Features | Verified live on 2027-01-01 |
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
| Montana | `us-mt-cadastral` | `presumed` | yes | 921,255 | Layer, fields, counts, terms, on 2027-01-02. A sample run of 10,000 rows |
| New Jersey | `us-nj-parcels-modiv` | `attribution` | no, blanked by the publisher | 3,481,240 | Layer, fields, counts, terms, on 2027-01-02. A sample run of 12,000 rows |
| Ohio | `us-oh-statewide` | `presumed` | no | 6,313,610 | Layer, fields, counts, terms, on 2027-01-02. A sample run of 14,000 rows |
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
a fault. Only `us-hi-parcels` and `us-wi-statewide` have been run on a whole state, and no sample went
through `stamp`. Several mappings were corrected after the sample runs. The notes of a record
say what was inferred and not read.

### United Kingdom

| Area | Record | Class | Owners | Sample and coverage |
| --- | --- | --- | --- | --- |
| England | `gb-eng-inspire` | `restricted` | no | 296 authorities. Rutland and Melton had 52,053 polygons before removing repeats |
| Wales | `gb-wls-inspire` | `restricted` | no | 22 authorities. Merthyr Tydfil had 28,345 polygons |
| England and Wales | `gb-*-price-paid` (two tables) | `attribution` | no | Price and transfer date only. No address mapping |
| England and Wales | `gb-*-inspire-lookup` (two tables) | `attribution` | no | November 2026 had 75,675 links for 70,239 transactions |

HM Land Registry publishes the indicative extents of registered freehold titles.
A default run reads polygons alone. The licence in each archive grants reuse with
credit, but older metadata on data.gov.uk restricts Ordnance Survey geometry. A
person must compare both with the [current conditions](https://use-land-property-data.service.gov.uk/datasets/inspire/#conditions).
The page refused an automated request. The polygon records remain restricted.

A boundary polygon can appear in two authorities. The sample had 81 IDs in both
Rutland and Melton. Within one English or Welsh harvest, conform counts
each ID and identical footprint once under the lowest authority code. A
removal can name any originating authority. Investigate distinct footprints
of the same ID before computing totals. They stay separate, flagged as
[conflicts](../schema/parcel.md#keys), without sale facts. Rebuild older
work directories to obtain the aliases.

For a local sale join, copy the region's three JSON files to a private scratch
directory outside the checkout, preserving the `gb/eng` or `gb/wls` layout.
Put [pp-complete.csv](https://www.gov.uk/government/statistical-data-sets/price-paid-data-downloads)
in `gb/out`. Concatenate the available [monthly lookup CSVs](https://www.gov.uk/government/statistical-data-sets/transaction-unique-identifier-and-inspire-id-look-up-table-dataset)
in that directory as `pp-inspire-id-lookup.csv`. Keep both files headerless.
Pass both `--table` paths explicitly, one for `price-paid.json` and one for
`inspire-lookup.json`. Only transactions with one linked polygon qualify.
The whole price attaches to that polygon even when the sale includes other land.
Sale prices await legal review. Never commit the inputs or publish this output.

Scotland has no record. Registers of Scotland publishes by registration county,
while the contract takes a local authority code. Its download site names OGL v3
and its information sheet points to personal, non-commercial use. A person must
obtain written confirmation and settle the jurisdiction before adding a record.

## Parts and continuity

New records may give each part its [coordinate system or join keys](../schema/source.md#joins).
Keep the existing Florida zones and Utah county exceptions under their own IDs.
Combining them would change source credits, cache keys and selection by record
for existing builds. First compare county coverage, redactions and joins on a
fresh collection. The Virginia tables now share a download for identical URLs.

## Points that hold a release back

- **Florida** is `restricted`. The Department of Revenue's page on this data says that there
  are no restrictions on the use of tax rolls, and its Conditions of Use page forbids copying
  any state web site. The maintainer kept the stricter class on 2027-01-02, so Florida has no
  public file and its records are a recipe: a user runs the pipeline on their own machine.
- **Hawaii** is `presumed` in every record and waits for the legal review. The State's notice
  calls the data public domain and exempts it from the portal's Terms of Use, which forbid
  commercial use. The maintainer decided on 2027-01-01 to hold Hawaii until the review settles
  which text applies. This is an exception to the rule above that a record takes the more
  restrictive class. Kauai County's and Honolulu's tables carry terms of their own as well.
- **Montana** and **Ohio** are `presumed`. Each publisher offers the data to the public with a
  disclaimer and says nothing about redistribution. Both wait for the legal review. Montana's
  notice also cites a state law on lists of persons, and the dates in Ohio's layer that were
  sampled are from 2023.
- **New Jersey** grants redistribution, also in paid products, and asks a derivative product to
  say so, which the credit line does. A person must still read the policy and add
  `license.reviewed`. About 31,800 rows have the qualifier `QFARM` or `CONDO` in their number,
  and the rule for [public text](../schema/parcel.md#public-text) drops them. Most of them are
  the state's farmland.
- **Texas** remains unverified, though its licence has been reviewed. The download host answered HTTP 403. No official county
  archive was opened. [Check a local county archive](#check-a-texas-county-archive) before
  considering this source for a release.
- **Washington** has three known rows with a person's name in the address field. The record
  leaves those parcels out. The pipeline also checks [public text](../schema/parcel.md#public-text).
- **Wisconsin** lets a judicial officer ask for removal of personal information. The notes name
  the statute. Handle such a request through the [removal guide](../../docs/parcel-removal.md).

## Check a Texas county archive

Use this procedure for [issue 306](https://github.com/johnymontana/spatially-relate/issues/306).
Obtain an official TxGIO county zip only where the publisher permits access. Keep both the
archive and a private scratch directory outside the repository. In the archive listing, find
the name of the shapefile without its directory or `.shp` extension. Match the county and
vintage to [the record](us/tx/stratmap.json), then run from the repository root.

```sh
python3 -m parcels.sources.verify_texas "$county_fips" "$zip_path" \
  --layer "$shapefile_stem" --scratch "$scratch_directory"
```

The checker reads local files only. It compares the layer and `.prj` with the expected
layout, checks the declared text encoding, counts features before and after the source filter
and runs `conform`, `write` and `check`. It removes its temporary copies of both profiles on
exit. The JSON output gives counts and non-null percentages. The county count covers this
archive only. For a statewide total, sum one official count per listed county of one vintage.

Record the vintage, county, archive digest, confirmed field spelling, projection, encoding,
counts and fill rates. Keep raw values, paths, profiles and diagnostics private. Check all
five configured owner redactions, including the two with asterisks, the three general null
texts, three owner nulls, and year placeholders 1000 and 1799. A zero count leaves a marker
unconfirmed. Check locally that withheld addresses under Texas Tax Code §25.025 leave the
four configured address components blank or carry a recognised marker.

Separately, read the publisher's grant and confirm whether it covers the appraisal districts'
contributions. Record the exact applicable words and URL in `license.text` and `license.url`
after review. The catalogue label alone cannot settle that question. Keep the source a
candidate until a maintainer confirms the mapping and signs off on the terms.

## Add or change a record

1. Write the record by [`source.md`](../schema/source.md), with the status `candidate`.
2. Quote the terms word for word in `license.text`, from the page that `license.url` names.
3. Never commit real data: no parcel record, owner name, address or credential. Describe the
   shape of a name in `notes`, and do not quote it.
4. Run `python3 -m pytest parcels/tests/test_sources.py -q`.
