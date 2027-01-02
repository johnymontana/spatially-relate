# spatially-relate: parcel data plan

*2026-12-31. Status: **proposed**. Nothing in this plan is built. It covers a parcel importer
(`parcel-to-graph`), a catalogue of public parcel sources for the United States, Canada and
the United Kingdom, a pipeline that normalises them, and prebuilt Relate stores per county
and city. The maintainer took the decisions of §9 on 2026-12-31; where an earlier
section and §9 differ, §9 wins. Milestone 0 was measured the same day; §10 records it.*

The source findings in §2 come from web research done on 2026-12-31. Each is marked:

- **live**: the agency's page or service was opened during the research.
- **secondary**: seen only in a search result or a third party's quotation.
- **recalled**: not checked.

None of it is legal advice. §9 lists what a person must confirm before anything is published.

## 1. Summary

1. **There is no free national parcel layer in any of the three countries.** The feature is
   a catalogue of many sources with many licences, so the catalogue and its licence record
   are the product as much as the importer is.
2. **The United States is the richest and the most uneven.** About 30 states publish a
   statewide parcel layer, covering roughly 55 % of parcels. Sixteen of them include owner
   names. Fewer than ten carry an explicit open licence. California, Pennsylvania, Illinois,
   Georgia and Michigan have nothing statewide and need county-by-county harvesting.
3. **Canada is closed where most people live.** Ontario, Alberta and Saskatchewan sell
   their parcel fabric and forbid redistribution. New Brunswick is the one province with
   open polygons, values, tax and sales together. British Columbia opens polygons only.
   Québec and Nova Scotia open assessment data as points. No open dataset anywhere in
   Canada carries an owner's name.
4. **The United Kingdom has open title polygons and sale prices, and little else that can be
   redistributed.** Company ownership, address text, council tax bands and business rates
   are all under licences that forbid republication.
5. **So the design has two paths.** Sources whose licence allows it are normalised and
   published as a parcel release, and stores are prebuilt from it. Every other source ships
   as a recipe: the user runs the same pipeline on their own machine and the data never
   passes through us.
6. **Natural-person owner names stay out of everything we publish.** Several US statutes
   create takedown duties with statutory damages, UK and Canadian privacy law treat the
   data as personal, and two states already blank the field for this reason. Organisation
   and government names are published once a legal review has passed (D10); the first
   release carries no owner names. Full ownership stays available through the user-run
   path.
7. **Budget an hour or more to prepare a state.** Wisconsin took about 61 minutes through
   writing both profiles, excluding fetch, area preparation and checks (§11).
   Build one source per job. Cloudflare R2 is the planned release host.
8. **Memory decides the size of a prebuilt store, not disk.** A store is about 300 bytes a
   parcel on disk, but Relate holds the graph in memory: about 3 GB per million parcels to
   open, and nearly 6 GB with adjacency. A county is the right unit and a state is not.
   §10 has the measurements.

## 2. What is available

### 2.1 United States

**Statewide layers that are open to download or query.** Attribute letters: A situs address,
O owner name, M mailing address, V assessed or market value, T tax amount, L land use,
B building facts, S last sale.

| State | Parcels | Attributes | Terms as published | Checked |
| --- | ---: | --- | --- | --- |
| TX | about 14 M (count recalled) | A O M V L B | CC0 | live |
| FL | 10.95 M | A O M V L B S | "No restrictions on use" beyond the public records act; exempt owners already removed | live |
| OH | 6.31 M | A M L | "Available for public use" | live |
| NC | 5.95 M | A O M V L S | Terms page not read | live |
| NY | 3.83 M (38 of 62 counties) | A O M V L B | Disclaimer; counties control redistribution | live |
| IN | 3.70 M | A L | Citation requested | live |
| WI | 3.57 M | A O M V T L | "The data is in the public domain. There are no use restrictions." | live |
| NJ | 3.48 M | A V T L B S | Free including commercial use; owner field blank | live |
| WA | 3.32 M | A V L | Open, commercial use and redistribution stated | live |
| AZ | 3.20 M | parcel number only | None stated; may be vendor-derived | live |
| MN | 2.71 M (55 of 87 counties) | A O M V T L B S | Per-county approval | live |
| CO | 2.60 M (44 of 64 counties) | A O M V L S | Resale forbidden | live |
| MA | 2.56 M | A O M V L B S | "Free"; no named licence found | live |
| MD | 2.29 M | A M V L B S | Distributable with metadata and credit | live, terms secondary |
| AR | 2.15 M | A O V L | No licence text found | live |
| TN | 2.15 M (86 of 95 counties) | A O | Service "not intended for commercial use" | live |
| MS | about 2.0 M | A O M V | "No restrictions on the use of this data" | live |
| UT | 1.61 M | A, owner type; values per county | "No constraints" | live |
| WV | 1.39 M | A O M | Disclaimer only | live |
| CT | 1.32 M | A O M V L B S | CC0 | live |
| NE | 1.15 M | A V L B S | "For official, internal use" | live |
| MT | 0.92 M | A O M V L | Disclaimer only; state law limits use as a mailing list | live |
| ND | 0.74 M | ownership class | Limits in metadata, not read | live |
| NH | 0.62 M | A L | None stated | live |
| DE | 0.46 M | parcel number only | None stated | live |
| HI | 0.38 M | parcel number only | "Public domain" | live |
| VT | 0.34 M | A O M V L | Disclaimer only | live |
| DC | 0.14 M | A O M V T L S | DC open data terms | live |
| VA | about 4 M (count recalled) | parcel number only | CC0 | live |

Partial or unofficial layers also exist for Alaska, Idaho, Maine and Iowa (a 2017 snapshot).

**No open statewide layer:** Alabama, California, Georgia, Illinois, Kansas, Kentucky,
Louisiana, Michigan, Missouri, Nevada, New Mexico, Oklahoma, Oregon, Pennsylvania, Rhode
Island, South Carolina, South Dakota, and Wyoming (unreachable). These rows come from the
NSGIC 2025 maturity assessment and were not checked agency by agency. California's
13 million-parcel public view is commercially licensed data with no download or
redistribution.

**Coverage.** About 88 million of roughly 155 to 160 million parcels sit in an open statewide
layer. Layers with an explicit open licence and owner and value fields (Texas, Connecticut,
Mississippi, Wisconsin) cover about 13 % of the population. Adding Florida on its stated
terms brings that to about 20 %. Most of the rest is "public, disclaimer only", which grants
nothing explicitly and is the main redistribution risk.

**Where each attribute comes from.**

| Attribute | Typical source | Availability |
| --- | --- | --- |
| Geometry, parcel number, situs address | Statewide layer | Nearly every layer |
| Owner name and mailing address | Assessor roll | Sixteen statewide layers (§2.1). Blanked in NJ, MD, WA, OH and others |
| Land, improvement and total value | Assessor roll | Most layers with attributes. The meaning differs: market in FL and WI, a fraction of market in Cook County, acquisition-based in California |
| Tax amount | Treasurer | Rare: WI, MN, NJ, DC |
| Year built, living area, units | Assessor CAMA tables | FL, CT, MA, NJ, MD, TX, NY and richer county sources. Bedrooms are uncommon |
| Last sale | Assessor or recorder | FL, CT, MA, NJ, MD, NC, CO, MN, DC |
| Full sales and tax history | County open data | A few counties: Cook, DC, Maricopa, Philadelphia |

**County sources.** OpenAddresses is the only machine-readable catalogue. A clone taken
during the research holds 1,165 US source files with a `parcels` layer, 1,052 of them
ArcGIS REST services, and 601 map an owner field. Its source definitions are CC0. Two
limits matter. Only 294 of those files record a licence. Several statewide entries were
already broken when tested (Texas returns 404, Ohio points at one county). It is a list of
candidates to verify, not a list to trust.

**Estimated value.** The only free per-parcel value is the assessor's own. Commercial
valuation models are proprietary. The FHFA publishes a house price index by census tract
and ZIP code, which can roll a dated assessment or sale forward. That is an index
adjustment and must be labelled as one.

### 2.2 Canada

**Provinces and territories.**

| Province | Open polygons | Open attributes | Licence | Checked |
| --- | --- | --- | --- | --- |
| New Brunswick | Yes, province-wide, weekly | Assessed value by year, tax levy, sale date and price, civic location. No owners | Open Government Licence (NB); the download's own file names a "GeoNB Open Data Licence" | live |
| British Columbia | Yes, ParcelMap BC, over 2 M parcels, weekly | Parcel identifiers, status, class, owner type (private, Crown, municipal). No address or value | OGL British Columbia | live |
| Manitoba | Yes outside Winnipeg, 438,000 assessment polygons | Roll number, address, total value, dwelling units | Reported open; the service shows only a disclaimer | live, licence secondary |
| Québec | No. The cadastre is queryable but under Crown copyright with no open licence | The assessment roll, 2012 to 2026, as **points**: use, values, building data. Names, mailing addresses and lot numbers are redacted | CC-BY 4.0, with re-identification expressly prohibited | live |
| Nova Scotia | No. Restricted, fee | Assessment accounts as **points**: address, value history, sale, year built, bedrooms, living area | The assessor's open licence; text not read | live, licence secondary |
| Yukon, Northwest Territories, Nunavut | Yes, surveyed parcels through the federal Canada Lands system | Lot, block and plan only | OGL Yukon and OGL Canada | live and secondary |
| Ontario | No. The record says the data "is not and will not be made available" | None | Restricted agreement | live |
| Alberta | No. Commercial product | None | Commercial | secondary |
| Saskatchewan | No. $52,755 a year, "cannot be re-distributed" | None | Signed agreement | live |
| Prince Edward Island | No. $12,500 for the province | None | Licensing agreement | live |
| Newfoundland and Labrador | None found | None | | secondary |

**Cities that fill the gaps.** None carries owner names.

| City | Geometry | Attributes | Licence | Checked |
| --- | --- | --- | --- | --- |
| Vancouver | Polygons | Address, land and improvement value, year built, tax levy, zoning | OGL Vancouver | live |
| Calgary | Polygons | Address, assessed value, class, land use, year built, land size | City terms; not read | live |
| Winnipeg | Polygons | Address, assessed value, year built, living area, rooms, zoning | OGL Winnipeg | live |
| Montréal | Polygons of assessment units | Use, dimensions; values by joining the provincial roll | CC-BY 4.0 | live |
| Edmonton | Points | Address, assessed value, year built, lot size | City terms; not read | live |
| Toronto | Polygons | None. Assessment belongs to the provincial assessor and is closed | OGL Toronto | live |
| Victoria, Saskatoon | Polygons | Address and zoning, no values | Not read | live |

Three consequences:

- **Ownership is a category at most.** British Columbia's owner type and a few city-owned
  parcel layers are the only open ownership signal. Land titles are sold per search.
- **Some sources value a point, not a polygon.** Québec, Nova Scotia and Edmonton publish
  the assessed unit as a point. §4.4 says how the model treats that.
- **Toronto and the rest of Ontario are geometry only today**, and Alberta outside
  Calgary and Edmonton is not available at all.

Addresses and areas are in better shape. Statistics Canada publishes the National Address
Register and the 2021 census boundaries (provinces, census divisions and subdivisions,
tracts, dissemination areas and blocks, forward sortation areas) under its open licence.
That licence forbids linking its data to identify individuals. Six-character postal code
boundaries belong to Canada Post and are not open.

### 2.3 United Kingdom

| Dataset | What it gives | Licence | Can we republish it? | Checked |
| --- | --- | --- | --- | --- |
| HM Land Registry INSPIRE Index Polygons | About 22.8 M freehold title extents in England and Wales, with an INSPIRE ID and nothing else. Monthly | OGL v3 with a two-part HMLR and Ordnance Survey attribution | Yes with attribution. MHCLG already republishes the whole set under OGL. The live HMLR conditions page could not be opened | live, terms secondary |
| Price Paid Data | Every residential sale since 1995: price, date, type, tenure, address | OGL v3, but address fields are limited to non-commercial use or property price information services | Only with address columns removed, and after a privacy assessment | live |
| Price Paid to UPRN and to INSPIRE ID lookups | Links a sale to an address point or a title polygon. Published from August 2026, not backdated | OGL v3 | Yes | live |
| CCOD and OCOD | Titles owned by UK and overseas companies, with company number and price paid | HMLR's own licence: account, end-user records, audit | No. User-run only | secondary |
| Energy Performance Certificates | Floor area, built form, age band, ratings, keyed by UPRN | OGL for non-address fields; address fields limited to energy purposes | Non-address fields only, after a privacy assessment | live |
| OS Open UPRN, Open USRN, Code-Point Open | Address points with identifiers and coordinates, no address text | OGL | Yes | live |
| ONS boundaries, OS Boundary-Line, ONSUD | Admin areas and the UPRN-to-area lookup | OGL. Northern Ireland postcode rows need a separate licence | Yes for Great Britain | live |
| VOA council tax bands | Band per dwelling | No bulk release; VOA has refused it in writing | No | live |
| VOA rating list | Rateable value of business premises | Restricted to rating purposes; onward disclosure prohibited | No | live |
| Registers of Scotland cadastral parcels | About 70 % of Land Register titles, ID only. Quarterly | OGL v3 click-through, but the information sheet still cites an older non-commercial licence | Unclear. Needs written confirmation from RoS | live |
| Northern Ireland | No open parcel polygons | | Boundaries and aggregates only | live and secondary |

Three consequences:

- **Natural-person owners are never published in bulk in the UK.** Title ownership is sold
  per title. The only bulk ownership is corporate, and it cannot be republished.
- **A polygon has no attributes of its own.** Attributes arrive by placing an open UPRN
  point inside a polygon, then joining certificate or sale records on the UPRN. Flats give
  many UPRNs per polygon, and leaseholds have no polygon at all.
- **There is no property tax value to publish.** Council tax and rates data are closed.

### 2.4 What the three countries have in common

| | Geometry | Address | Owner | Value | Tax | Improvements |
| --- | --- | --- | --- | --- | --- | --- |
| US | Open in about 30 states, plus counties | Usually | Sixteen statewide layers; restricted by statute for some people | Assessed, in most attributed layers | Rare | Some states |
| Canada | Open in NB, BC, MB, the territories and several cities | Where an assessment source exists | A category at most | NB, MB, QC and NS, plus several cities | NB and Vancouver | QC, NS and several cities |
| UK | Open for England and Wales freeholds | Points only; text is restricted | Companies only, user-run | Sale prices only | None | Energy certificates, non-address fields |

## 3. Law and policy that shape the design

**Owner names (US).** Assessment rolls are public records, but several laws bind whoever
republishes them:

| Law | Effect on a republisher | Checked |
| --- | --- | --- |
| New Jersey Daniel's Law | Remove a covered judge's or officer's home address within 10 business days of notice. $1,000 per violation. Mass litigation is under way | secondary |
| Federal judicial security act of 2022 | Remove a federal judge's covered information within 72 hours of a written request | secondary |
| California Government Code 7928.205 | On written demand, remove an official's home address and stop transferring it | secondary |
| Texas Tax Code 25.025 | Home addresses of electing officers, judges and victims are confidential; the appraisal district suppresses them before release | secondary |
| Washington RCW 42.56.070(8) | Lists of individuals may not be supplied for commercial purposes; the open state layer has no owners | live |
| Kansas, Idaho, South Carolina, Montana | Name-and-address lists may not be used for solicitation | secondary |
| Wisconsin Acts 235 and 25 | Judicial officers may opt out of name display on land records sites | secondary |

A free, non-commercial project is probably outside the state data broker registration laws,
because those need a sale and a business. The takedown statutes apply regardless.

**UK and Canada.** Open licences do not license personal data. The ICO's position is that
public availability does not remove UK GDPR duties, so a republisher of address-level sale
prices or certificates is a data controller.

**What other projects do.**

- OpenAddresses maps owner names only where the source licence permits, and records a
  licence object per source.
- Geofabrik removed user identifiers from its public OpenStreetMap extracts in 2018 and
  keeps the full files behind a login. That is a direct precedent for a reduced public tier.
- New Jersey and Wisconsin redact at the source.
- Regrid offers no opt-out and forbids all redistribution, so nothing commercial can be an
  upstream.

**Policy this plan adopts.**

1. Every source carries a licence record and one of five classes: `open`, `attribution`,
   `share-alike`, `presumed` or `restricted`. A source that is public with a disclaimer and
   no licence is `presumed` once a person has read its terms and found nothing that forbids
   redistribution. A source whose terms forbid redistribution, resale or commercial use is
   `restricted`: Colorado, Tennessee, Nebraska and California's public view are examples.
2. `open` and `attribution` sources enter the published release. `presumed` sources enter
   it after the legal review of §9, carry the flag in the licence table, and are removed
   on the agency's request. `share-alike` sources are published as separate artefacts and
   never merged into the release. `restricted` sources ship as recipes.
3. Published artefacts carry no natural-person owner name and no owner mailing address.
   They carry an owner kind (government, company, individual, unknown) and, after the
   legal review, the names of government bodies and organisations. A name is published
   only when it is positively recognised as one, by a corporate form (LLC, Inc, Corp, LP,
   Ltd) or a government pattern. A trust, an estate and anything unrecognised count as an
   individual. The share of people's names that still pass is measured on a labelled
   sample before the first release that carries names.
4. An upstream redaction is never undone, and a blanked name is never filled from another
   source.
5. Removal requests arrive through the repository's private vulnerability reporting, with
   a 72-hour target. The channel is private, but a requester needs a GitHub account, so the
   documentation also says how to ask without one. Suppressed parcels are held in a
   private list that is applied at build time. The list itself identifies protected people,
   so it is never committed to the public repository.
6. The release and every prebuilt store carry the attribution each source requires, the
   retrieval date and the roll year.
7. The documentation states that the data is not a consumer report and must not be used for
   credit, employment, insurance or tenancy decisions.
8. No search index over owner names is built.

## 4. Design

### 4.1 Three parts

```
parcels/sources/**.json        the catalogue: one record per upstream source
        │
        ▼
parcels pipeline (Python)      probe → fetch → conform → stamp areas → write
        │                      runs in CI for open sources, on the user's machine for the rest
        ▼
parcel release (GeoParquet)    partitioned by country, region and assessing jurisdiction,
        │                      with a manifest, a licence table and an area index
        ▼
parcel-to-graph (Rust)         the eleventh extension: reads the release or a local
        │                      normalised file, selects by box, polygon or area
        ▼
Relate store                   built by the user, or prebuilt per county and city
```

**Why harvesting is not inside the extension.** AGENTS.md allows a dependency that is not
pure Rust only as a named exception, and requires an ADR for a new network capability. `docs/source-matrix.md`
already says no ArcGIS or OGC pagination is implied. Statewide layers arrive as file
geodatabases and county layers as ArcGIS REST services, and both need GDAL. Keeping that
work in a Python pipeline means the extension reads only GeoParquet, local or over HTTPS
range requests, which `relate-geo-io` already does behind its `remote` feature. The
extension gains no dependency. It reads one new host over the transport it already has,
which the pipeline and hosting record notes.

**Why a release, and not reading the agencies directly.** A release is pinned, hashed and
reproducible. An import can be planned and windowed against it. Agencies change URLs and
schemas without notice, which the pipeline can absorb and an importer cannot.

### 4.2 The source catalogue

One JSON file per source under `parcels/sources/<country>/<region>/<name>.json`. The
licence fields follow OpenAddresses so its entries can be imported as candidates.

```json
{
  "id": "us-wi-statewide",
  "coverage": {"country": "us", "region": "wi"},
  "status": "verified",
  "access": {"protocol": "http", "url": "https://…/V12.gdb.zip", "format": "fgdb", "layer": "V12"},
  "cadence": "annual",
  "license": {
    "class": "open",
    "url": "https://www.sco.wisc.edu/parcels/data/",
    "text": "The data is in the public domain. There are no use restrictions.",
    "attribution": false,
    "share-alike": false,
    "reviewed": {"by": "…", "on": "2027-01-15"}
  },
  "owners": {"present": true, "upstream_redaction": "NOT AVAILABLE"},
  "conform": {
    "srs": "EPSG:3071",
    "parcel_id": "PARCELID",
    "jurisdiction": {"from": "CONAME", "lookup": "us-county-fips"},
    "site_address": "SITEADRESS",
    "total_value": {"field": "CNTASSDVALUE", "kind": "assessed"},
    "land_value": "LNDVALUE",
    "improvement_value": "IMPVALUE",
    "tax_amount": "NETPRPTA",
    "use_code": "PROPCLASS",
    "owner_name": ["OWNERNME1", "OWNERNME2"]
  }
}
```

The example is illustrative. Its field names come from Wisconsin's published schema; the
URL, layer name and projection are not checked.

`status` is `candidate`, `verified`, `broken` or `retired`. A candidate has not been probed
or licence-reviewed and is never harvested in CI. A check in CI refuses a `verified` source
whose licence has no `reviewed` entry.

A table source (Florida's tax roll, a UK sales file) is its own record with `"joins":
"<geometry source id>"` and a key mapping. The pipeline joins it during conform.

### 4.3 The normalised parcel schema

One row per parcel. The columns are a small common core, because every state's schema is
different and only this much can be filled widely.

| Group | Columns |
| --- | --- |
| Identity | `key`, `parcel_id`, `country`, `region`, `jurisdiction`, `source_id`, `roll_year`, `retrieved` |
| Geometry | `geometry` (WKB, WGS 84), `bbox` |
| Address | `address`, `number`, `street`, `unit`, `locality`, `postcode` |
| Use | `use_code`, `use_desc`, `use_class` (residential, commercial, industrial, agricultural, vacant, public, mixed, other, unknown) |
| Value | `land_value`, `improvement_value`, `total_value`, `value_kind` (market, assessed, taxable, acquisition), `value_year`, `currency` |
| Tax | `tax_amount`, `tax_year` |
| Improvements | `year_built`, `building_area_m2`, `building_count`, `units`, `bedrooms` |
| Lot | `lot_area_m2` as the source records it |
| Sale | `last_sale_date`, `last_sale_price` |
| Owner | `owner_kind`; `owner_name` for government bodies and organisations. A person's name and `owner_mailing` exist only in user-run output |
| Areas | one code column per area kind, see §4.5 |

- `key` is `<country>/<jurisdiction>/<parcel_id>`, for example `us/55025/0709-231-0101-4`.
  The jurisdiction is the body that assigns the parcel number: a county in most of the US,
  a town in New England, a province or municipality in Canada. The key must stay the same
  from one release to the next, because every write merges on it.
- Source values are kept as published. `value_kind` says what a value means so that a
  California acquisition value is never read as a market value.
- A source column with no place in the core is kept in a `raw` struct when the source's
  licence allows, and is imported only on request.
- The schema has a version. The release manifest records it and the importer refuses a
  major version it does not know.

### 4.4 The graph the importer writes

`Parcel` already appears in the `pdx` example as a generic feature. This plan makes it a
defined shape, which adds to the convention and needs an ADR.

```
(:Parcel {key, loc, geom, geomType, bbox, areaM2, perimeterM,
          parcelId, country, region, jurisdiction, source, rollYear,
          address, number, street, unit, locality, postcode,
          useCode, useDesc, useClass,
          landValue, improvementValue, totalValue, valueKind, valueYear, currency,
          taxAmount, taxYear, yearBuilt, buildingAreaM2, buildingCount, units, bedrooms,
          lotAreaM2, lastSaleDate, lastSalePrice, ownerKind,
          state, county, place, zcta, tract, blockGroup, block})

(:Parcel)-[:OWNED_BY]->(:Owner {key, name, kind})             with --owners
(:Parcel)-[:HAS_ASSESSMENT]->(:Assessment {key, year, …})     with --history
(:Parcel)-[:HAS_SALE]->(:Sale {key, date, price, …})          with --sales
```

- **Address properties reuse the names of the `Address` label** (ADR 0073), so one Cypher
  pattern matches both.
- **Current values are properties on the parcel.** That answers the common question in one
  match. `Assessment` nodes are keyed `<parcel key>/<year>`, so importing next year's
  release adds a year and leaves the earlier ones. History accumulates without special
  handling, because every write merges on a stable key.
- **`Owner` is a node because ownership is the graph question**: which parcels one owner
  holds, and who owns the parcels next to this one. The key is a hash of the normalised
  name within one jurisdiction. Owners are not matched across jurisdictions, with one
  exception: a UK company number is a real identifier and keys the owner directly.
- **`Owner`, `Assessment` and `Sale` have no geometry.** They are records, like `StopTime`,
  not features.
- **Area codes are properties in the first version.** A parcel is linked to boundary
  polygons the existing way, with `geo-enrich --predicate within` against imported
  divisions or census shapes.
- **A source that publishes the valued unit as a point is still a `Parcel`**, with a point
  geometry and no area. This covers Québec, Nova Scotia and Edmonton. Stacked
  condominium units are kept as the source publishes them, one node per unit. The
  alternative was two labels, a valued `Property` on a land `Parcel`. It is more faithful
  and costs every query a hop. The maintainer chose one label.
- **The UK shape differs** because attributes attach to address points, not polygons. A
  sale becomes a `Sale` node linked to its title polygon through HM Land Registry's
  transaction-to-INSPIRE lookup, which starts in August 2026. Milestone 6 decides whether
  a UPRN becomes an `Address` node linked to its parcel.

The relationship names above are proposals for the ADR, not settled vocabulary.

### 4.5 Selecting what to import

```sh
# a box, a polygon, or a named area of a published release
relate run parcel-to-graph --release latest --bbox -89.45,43.03,-89.30,43.12 -d dane.db
relate run parcel-to-graph --release latest --polygon downtown.geojson -d dane.db
relate run parcel-to-graph --release latest --area us/county/55025 -d dane.db
relate run parcel-to-graph --release latest --area us/zcta/53703 --area us/zcta/53715 -d dane.db

# find an area's code; reads the release's area index and writes nothing
relate run parcel-to-graph --release latest --list-areas "Madison"

# a file the user harvested themselves, with owners
relate run parcel-to-graph ./us-fl-statewide/ --owners -d florida.db
```

**How an area is resolved.** The pipeline stamps every parcel with the codes of the areas
its interior point falls in. `--area` is then a partition prune and a column filter. The
importer does no polygon arithmetic for an area, and a windowed import selects exactly what
a full one does.

| Country | Stamped by one point-in-polygon test against | Codes that follow from it | Boundary source |
| --- | --- | --- | --- |
| US | 2020 census blocks | state, county, tract, block group and block are prefixes of the block code; place and ZCTA come from the Census block assignment and relationship files | TIGER/Line, public domain (recalled) |
| Canada | 2021 dissemination blocks | province, census division and dissemination area are prefixes of the block code; census subdivision and tract come from the block's attributes; forward sortation area from the census FSA file (recalled) | Statistics Canada, open licence |
| UK | 2021 output areas | LSOA, MSOA, local authority, region and country from the ONS lookup; ward from Boundary-Line; postcode district from the UPRNs inside the polygon | ONS and OS, OGL |

- A ZIP code is not a ZCTA. The selector is named `zcta` and the documentation says so.
- An area is given by code. A name is looked up with `--list-areas`, which lists matches and
  leaves the choice to the caller. This follows ADR 0073: no guessing.
- `--bbox` and `--polygon` behave as they do in `overture-to-graph`: a box prunes on the
  `bbox` column, a polygon is an exact intersection.

**Flags.** The extension follows `overture-to-graph`, and every flag does something.

| Flag | Meaning |
| --- | --- |
| `PATH_OR_URL` | A normalised file, directory or URL. Not needed with `--release` |
| `--release` | A release id or `latest` |
| `--area` (repeatable), `--bbox`, `--polygon` | The selection. `--release` needs one of them |
| `--list-areas` | Read-only lookup of area codes by name |
| `--max-rows`, `--offset` | The window, counted in parcels in release order |
| `--field` (repeatable) | Keep only these property groups |
| `--owners`, `--history`, `--sales` | Write the related nodes when the data carries them |
| `--raw-props`, `--provenance` | Keep unmapped source columns; keep source id, roll year and release id |
| `--simplify-m`, `--max-vertices` | As in `geo-import` |
| `--plan`, `--max-transfer-bytes`, `--max-decoded-bytes`, `--max-features` | Preflight and budgets, as in `overture-to-graph` |
| `--strict`, `--json` | As elsewhere |

The run record names each source read, its licence class and its required attribution, so
a store can always say what it holds and whom to credit.

### 4.6 The release

```
<host>/parcels/release/2027-04-01.0/
  manifest.json      schema version, every object with its bbox, rows, bytes and SHA-256
  sources.json       every source: URL, licence, attribution, retrieval time, roll year, raw digest
  areas.parquet      code, kind, name, parent, bbox, parcel count, the objects that hold it
  ATTRIBUTION.md
  country=us/region=wi/jurisdiction=55025/part-0.parquet
  country=gb/region=eng/jurisdiction=E09000033/part-0.parquet
```

- GeoParquet 1.1 with the `bbox` covering column, zstd, rows sorted along a space-filling
  curve. GeoParquet 2.0 exists, but tooling has not caught up, and the repository's reader
  already handles 1.1.
- The manifest lists every object, because a public bucket cannot be listed anonymously.
  The importer prunes by partition and by each object's box from the manifest. That reader
  is new code: the existing pinned index accepts only Overture's bucket. It reuses the
  range-request transport.
- One licence class per object. A `share-alike` source goes under its own prefix.
- A release is immutable. A takedown publishes a new release and withdraws the old one.
- The manifest is signed with a GitHub artifact attestation. That proves which workflow
  built it. It does not prove the source data is right.

### 4.7 The pipeline

A Python package in `parcels/`, one command per stage, each usable alone:

| Stage | What it does |
| --- | --- |
| `probe` | Reads only metadata: ETag, Last-Modified, a service's last edit date and row count. Decides whether a source changed |
| `fetch` | Downloads a bulk file, or pages an ArcGIS REST layer. Records the raw digest |
| `conform` | Reprojects to WGS 84, maps columns through the source record, joins table sources, normalises addresses and values, classifies owner kind, drops what the licence class forbids |
| `stamp` | One point-in-polygon pass that writes the area codes |
| `write` | Sorted, partitioned GeoParquet and the per-source manifest entry |
| `suppress` | Applies the private suppression list |
| `check` | Row counts against the last run, geometry validity, key uniqueness, required columns |

- **GDAL goes first, into a GeoPackage.** Wisconsin stores 5.5 % of its parcels with true
  curves, which DuckDB refuses. `ogr2ogr` linearises and reprojects them. FlatGeobuf as
  the intermediate gave two corrupt record batches when read back; GeoPackage did not.
- **Non-parcel rows are named in the source record.** Wisconsin carries 63,498 rows of
  roads, gaps and water under placeholder ids such as `ROW` and `GAP`, up to 5,454 rows on
  one id. The conform rule for a source says which ids are not parcels. They are dropped,
  counted and reported.
- **Tools.** GDAL for file geodatabases and awkward formats. DuckDB with its spatial
  extension for conform and stamping, with spill to disk. `pyesridump` for ArcGIS REST: it
  picks the cheapest paging strategy and already pauses between requests.
- **Politeness.** One connection per host, backoff on errors, a User-Agent naming the
  project, bulk downloads preferred over services, conditional requests so an unchanged
  source costs one metadata call.
- **A rejected record is counted and named**, as the importers do. A source whose row count
  falls by more than a set share fails its run and keeps the previous output.
- **The user-run path is the same code.** `parcels harvest us-co-statewide --out ./co`
  runs every stage locally for a restricted source, or with `--owners` for a source whose
  names we do not publish.

Python and GDAL sit outside the Rust workspace, as `examples/conversions` already does. The
pure-Rust rule covers the extensions and is not relaxed.

### 4.8 Continuous integration

| Workflow | Trigger | Does |
| --- | --- | --- |
| `parcels-check` | Pull request | Validates source records and licence review. Runs conform on small synthetic fixtures. No network |
| `parcels-probe` | Weekly | Probes every verified source. Writes a status page. Opens an issue when a source breaks or changes shape |
| `parcels-harvest` | Monthly, and by hand | A matrix by state, counties looped inside each job. Runs only sources whose probe changed. One failure does not stop the others. Output goes to a staging prefix |
| `parcels-release` | Quarterly, behind an approval | Assembles staging into a release, applies suppression, runs the checks, publishes and attests |
| `parcels-stores` | After a release | Builds stores with the released extension and uploads them |

Limits that shape this, checked against GitHub's documentation on 2026-12-31:

- A hosted runner on a public repository has 4 cores, 16 GB of memory and 14 GB of
  guaranteed disk. In practice about 66 GB more is free on a second mount, without a
  guarantee.
- A job may run 6 hours. A matrix may hold 256 jobs, so 3,100 counties must be grouped by
  state.
- A schedule in a public repository is disabled after 60 days without activity.
- GitHub's terms forbid using Actions as a content delivery network or for work unrelated
  to the project's software. Building the project's own data is defensible. A constant
  national scrape is not. Sources change yearly, so a monthly conditional harvest and a
  quarterly release keep the volume small.
- A release asset must be under 2 GiB. Git LFS and Pages are too small to matter.

What fits a hosted runner, from the measurements in §10:

| Job | Fits a hosted runner? |
| --- | --- |
| Normalising a whole state | Wisconsin fits in a four-core, 16 GiB environment. The audited pipeline takes about an hour before validation (§11). The three-minute trial used a draft schema |
| A county store without adjacency | Yes up to about 3.5 M parcels, which is every US county |
| A county store with adjacency | Yes up to about 2 M parcels. Los Angeles County (about 2.4 M) must be cut into cities |
| Adjacency for a county | About half an hour per 200,000 parcels. A million-parcel county is hours, inside the 6-hour limit only with stacks removed |
| A statewide store | No, beyond about 3 M parcels, and no user could open it on an ordinary machine |
| County services that refuse cloud addresses | Left as a recipe |

Florida and Texas were first deferred on an estimate that they would not fit. The
measurements showed that their county stores do, and the maintainer put them back in the
first release (D11). Since 2027-01-01 Florida is a recipe only, because of its terms (section 9, D11). Each is normalised as one job with the sort run per county, and its
stores are built county by county.

### 4.9 Hosting

| Option | Cost and limits | Role |
| --- | --- | --- |
| Cloudflare R2 | $0.015 per GB a month, rising to $0.0185. No egress charge. 500 GB is about $9 a month | Primary. Range requests work, and nothing depends on a sponsor |
| Source Cooperative | Free for open, cloud-optimised data. By application | Mirror |
| GitHub Releases | Under 2 GiB per file, no bandwidth limit | Small stores, with attestations |
| Zenodo | 50 GB per record, gives a DOI | A citable copy of each release manifest |
| Hugging Face, AWS Open Data | Best-effort or by application | Not needed at first |

Measured on Wisconsin: a normalised parcel is about 217 bytes, so the 88 million parcels in
open US statewide layers come to about 19 GB a release. A store is about 300 bytes a
parcel, and adjacency adds about 11 bytes a link.

### 4.10 Prebuilt stores

- **The unit is the assessing jurisdiction**: a US county, a Canadian municipality, a UK
  local authority. A city store is cut from its county by place code. No state store is
  built: Wisconsin's needs 10 GB of memory to open. Each store's manifest states the
  memory it needs.
- **A stack of identical polygons is one footprint for adjacency.** Condominium units and
  parking stalls are published as identical polygons, 529 deep in one Madison building,
  and each one touches every other. The pipeline stamps a stack id and size on every
  parcel. Adjacency runs between distinct footprints, and units in a stack share the
  stack id instead of a link each.
- **A store is a compressed archive of a store directory**, with a manifest: release id,
  Relate version, area code, counts, digest, sources and attribution. It is tied to the
  Relate version that wrote it and rebuilt when the pinned host changes.
- **Counts come from the run record.** The store manifest's numbers are the host's own, as
  the hard rules require.
- **A prebuilt store is enriched from the start.** It holds the parcels, `TOUCHES`
  between neighbouring parcels, and Overture buildings and addresses for the same area
  joined to the parcel they fall in. An import from the release already takes minutes, so
  a plain store would save little.
- **Overture's terms enter every store.** Its buildings are under ODbL, which is
  share-alike, and its addresses carry a licence per country. The parcel release stays
  free of them. Each store's manifest names the terms of every layer, and the publication-policy record must
  say what licence a combined store is offered under before the first one is published.
- **Browser packs are for curated areas only.** By the memory figures of §10 a tab holds a small city at most. One city
  story could replace the Portland taxlot example, which is under a licence the attribution page
  already marks for local review only.

## 5. What changes in the repository

| Area | Change |
| --- | --- |
| `extensions/parcel-to-graph/` | New extension, manifest, README, tests |
| `crates/relate-geo-child/src/statements/parcel.rs` | Its statements, and nowhere else |
| `docs/conventions.md` | A parcels section |
| `docs/adr/ADR/` | Four records, §6 |
| `parcels/` | Sources, pipeline, schema, tests |
| `fixtures/parcels/` | Synthetic parcels in each country's shape. No real records |
| `.github/workflows/` | The five workflows of §4.8 |
| `tests/e2e/tests/parcel.rs` | End to end against a local normalised fixture |
| Release tooling | `release.yml`, `tests/release/rehearse.py`, `install.sh` and `version.py` name ten executables and become eleven |
| `mcp/`, `skills/spatially-relate/flags.md`, `examples/site/_reference.py`, `browser/ontology/` | The new command, its flags and its labels |
| `docs/attribution.md`, `docs/privacy.md` | The parcel sources and the publication policy |
| `AGENTS.md` | Status, layout, the new exception to the window rule if one arises |

The browser bridge does not gain parcel imports in this plan. A browser user loads a
prebuilt pack or uploads a normalised file through the existing GeoParquet path.
ADR 0113 amends this: the bridge imports from a published release.

## 6. Decision records to write

Each record takes the next free number when it is written, because other work takes
numbers in the meantime. This plan calls them by name.

| Record | Decides | Why it needs a record |
| --- | --- | --- |
| Parcel shape | The parcel shape: labels, key, properties, relationship types | Adds to the convention |
| Importer | `parcel-to-graph` reads a published release; owners, history and sales are off by default | A new package and defaults that alter what an import writes. Amends ADR 0075's count of ten |
| Publication policy | Publication policy: licence classes, owner names, takedown, suppression, what is prebuilt | A standing rule about what the project distributes |
| Pipeline and hosting | The pipeline's tools and where releases are hosted | Python, GDAL and DuckDB outside the workspace; a new host the importer reads from |

## 7. Milestones

Sizes use the scale of the remediation plan: S up to half a day, M one to two days, L three
to five days, XL more than a week. They are estimates.

| Milestone | Goal | Exit gate | Size |
| --- | --- | --- | --- |
| 0 | Measure and decide | **Done 2026-12-31, see §10.** An import over range requests was not run and moves to Milestone 3. Store bytes and import rate per million parcels, from a real county and a real state through `geo-import`. One statewide source normalised by hand. Block stamping timed for one state. The §9 decisions taken | M |
| 1 | Schema, catalogue, pipeline core | Schema v0 fits one source from each country on paper. Five US sources of different shapes run end to end: a statewide geodatabase, a geometry layer joined to a tax roll, a per-town layer, a partial state, one county REST service. `parcels-check` runs in CI | XL |
| 2 | The extension, on local files | The parcel-shape and importer records. `parcel-to-graph` imports a normalised file with every selector except `--release`. Manifest, unit and end-to-end tests pass. Release tooling builds eleven | L |
| 3 | The first release | Hosting live. The publication-policy and hosting records. Manifest, area index, attribution and attestation. `--release`, `--area`, `--list-areas` and `--plan` against the bucket. Removal route and suppression path tested with a synthetic request. The release holds US sources with an explicit grant and no owner names | L |
| 3b | The reviewed release | After the legal review: organisation and government names, with the classifier's error measured, and `presumed` sources | M |
| 4 | Prebuilt stores | Enriched county and city stores for the first release, a catalogue page on the site, one browser pack with a story | L |
| 5 | Canada | New Brunswick whole. British Columbia polygons with Vancouver's tax report joined. Calgary and Winnipeg. Québec and Nova Scotia as points. Statistics Canada areas | L |
| 6 | United Kingdom | England and Wales polygons with output-area stamping. Sale prices without address text, after the legal review. Recipes for certificates and company ownership. A decision on UPRN nodes | L |
| 7 | Breadth | Remaining US statewide layers. County harvest for the largest counties of states with no layer, seeded from OpenAddresses. The status page | XL, ongoing |
| 8 | Extras | An index-adjusted value from the FHFA tract index, labelled as such. Sales history where a source has it | M |

Milestones 1 and 2 can run in parallel once the schema is fixed. Milestone 3 needs both.
Milestone 3b waits for the legal review and blocks nothing else. Milestones 5 and 6 need 3
and are independent of each other and of 4.

**Suggested first sources.** Wisconsin first: public domain, 3.57 million parcels, owner,
value and tax fields, a documented schema and known upstream redaction. Then Connecticut
(CC0), Mississippi, Washington (no owners, explicit redistribution grant), and Utah and
Virginia for geometry. Texas (CC0) follows in the same release and is the largest source.
Two sources first listed here are out of the first release since 2027-01-01: Hawaii is
classed `presumed` and waits for the legal review, and Florida is a recipe that users run
themselves until its terms are settled (section 9, D2 and D11). Florida remains the first
source that joins geometry to a separate tax roll.

## 8. Risks

| Risk | Consequence | Mitigation |
| --- | --- | --- |
| Most US layers publish a disclaimer and no licence | We cannot show a right to republish a `presumed` source | Start with explicit grants. Publish `presumed` sources only after the legal review, flagged, and remove on request |
| A person's name is published as an organisation's | Statutory damages in New Jersey; removal duties elsewhere | Publish only positively recognised organisations. Measure the error first. Removal route. Never fill an upstream redaction |
| An enriched store mixes ODbL layers with permissive parcels | The store's licence is unclear to a user | Keep the release free of ODbL. State each layer's terms in the store manifest. Settle the combined licence in the publication-policy record |
| UK sale prices are personal data in the regulator's view | Duties of a data controller | Publish only after the legal review, without address text, and honour HM Land Registry's change and delete records at each release |
| A store needs far more memory than disk | A large store cannot be built on a runner or opened by a user | County stores, city cuts for the largest counties, the memory need stated in each manifest |
| Stacked units make adjacency quadratic | Hours of build time and millions of meaningless links | Stamp stacks in the pipeline and link distinct footprints only |
| Sources move or change schema | Silent gaps | Weekly probe, row-count checks, keep the last good output |
| Parcel numbers change between rolls | Keys break; history splits | Record the roll year; report key churn per release; document it per source |
| Stacked condominiums and multipart parcels | Duplicate keys or lost units | A per-source rule in conform; a uniqueness check that fails the source |
| HMLR and RoS conditions were not read from the live pages | The UK plan may rest on stale terms | A person captures the wording before the publication-policy record |
| GitHub treats the harvest as outside acceptable use | Workflows throttled or disabled | Low volume, conditional requests, one job per state |
| The project is taken for a data broker | Registration duties | Free, no sale, no name search, published policy. Get advice before adding any paid tier |

## 9. Decisions taken, and what is still needed

**Decisions taken by the maintainer on 2026-12-31.** Where one differs from what this plan
first recommended, the recommendation is noted.

| | Decision | Taken | Note |
| --- | --- | --- | --- |
| D1 | Owner names in published artefacts | Owner kind for every parcel, and the names of government bodies and organisations. No person's name | The plan recommended government names only at first |
| D2 | Sources with a disclaimer and no licence | Published as `presumed`, removed on request | The plan recommended recipe-only until confirmed in writing. Decided on 2027-01-01: Hawaii is classed `presumed`, because the State's public-domain notice and the portal's Terms of Use disagree, and waits for the legal review |
| D3 | Hosting | Cloudflare R2, with an application to Source Cooperative for a mirror | |
| D4 | Unit of a prebuilt store | County, with city cuts. Milestone 0 showed that state stores do not fit | |
| D5 | Where the pipeline lives | This repository, under `parcels/` | |
| D6 | UK sale prices and certificates | Sale prices are published without address text. Certificates stay a recipe | The plan recommended polygons only at first |
| D7 | What a prebuilt store holds | Parcels, adjacency, and Overture buildings and addresses | The plan recommended adjacency only at first |
| D8 | Graph shape | One `Parcel` label, with a point where the source has no polygon | |
| D9 | Removal requests | The repository's private vulnerability reporting | The plan recommended a dedicated email address. Confirmed on 2027-01-01: this form is the only route for now, and a valid request is acted on within 72 hours |
| D10 | Legal review | Staged. Explicit-grant US sources with no owner names are published without one. Organisation names, `presumed` sources and UK sale prices wait for a review | The plan recommended a review before any release |
| D11 | Florida and Texas | In the first release, as county stores built on free runners | First deferred as user-run recipes, on an estimate that they would not fit. Reversed after Milestone 0 showed that they do. Note of 2027-01-01: every Florida source record has the class `restricted`, because the Conditions of Use of the Department of Revenue forbid redistribution. So Florida is a user-run recipe until a person settles the terms. Texas is unchanged. The maintainer confirmed this on 2027-01-01 |

**Actions only the maintainer can take.**

- Enable private vulnerability reporting in the repository's settings.
- Create the R2 bucket and give the release workflows its credentials as secrets.
- Apply to Source Cooperative.
- Arrange the legal review before Milestone 3b and before UK sale prices are published.

**To confirm before publishing.**

- The licence text of every first-release source, read by a person and stored with the
  source record.
- North Carolina, Massachusetts, Minnesota, Arkansas and North Dakota terms, which were not
  read.
- The live HMLR INSPIRE conditions and the CCOD and OCOD licence, which returned errors.
- Which licence Registers of Scotland regards as in force.
- Which of New Brunswick's two licence names applies, and the terms for Manitoba's
  assessment layer, Nova Scotia's assessment data, Calgary and Edmonton.
- Whether Québec's ban on re-identification limits joining its roll points to other layers.
- The wording of the New Jersey and federal judicial privacy statutes, seen only in
  secondary sources.
- That TIGER/Line data is free of restrictions for this use.
- A lawyer's view of organisation names, `presumed` sources, UK sale prices and the
  licence of an enriched store, before each is published.

## 10. Milestone 0 results

Measured on 2026-12-31 on a machine with 4 cores and 16 GB of memory, the size of a hosted
runner on a public repository. Relate 1.7.0, the extensions of this checkout built in
release mode, GDAL 3.8.4, DuckDB 2.0.1. The source is Wisconsin's statewide parcel layer
V12: a 760 MB download, 3,574,646 features in EPSG:3071. Each number is from one run. The
Dane County adjacency run and part of the statewide import shared the machine with other
jobs, so both would be somewhat faster alone.

| Step | Input | Time | Peak memory | Output |
| --- | --- | ---: | ---: | --- |
| Linearise and reproject with `ogr2ogr` to GeoPackage | 3.57 M features | 139 s | 81 MB | 2.8 GB |
| Drop empty geometry, add boxes, map columns, sort by county and Hilbert curve | 3.57 M rows | 33 s | 6.4 GB | 777 MB GeoParquet, 217 bytes a parcel, 175 row groups |
| Stamp each parcel with its 2020 census block | 3.57 M points, 203,059 blocks | 10 s | 0.7 GB | 89 parcels unmatched |
| `geo-import` Dane County | 218,857 parcels, 31 properties each | 134 s | 0.8 GB | 73 MB store, 334 bytes a parcel |
| `geo-import --bbox` central Madison from the state file | 38,302 of 3.57 M | 19 s | 0.2 GB | Read 25 of 175 row groups |
| `geo-import` the whole state | 3,574,635 rows, 3,514,602 nodes | 56 min | 10.3 GB | 1.03 GB store, 294 bytes a parcel |
| `geo-enrich --predicate touches` on Madison | 38,302 parcels | 154 s | 0.3 GB | 518,889 links |
| `geo-enrich --predicate touches` on Dane County | 218,857 parcels | 31 min | 1.3 GB | 1,703,952 links, 19 MB more on disk |
| Open the Dane County store and count | 92 MB on disk | 4.6 s | 1.2 GB | |
| Open the statewide store and count | 1.03 GB on disk | 48 s | 10.1 GB | |

**What follows from it.**

- **Disk is not the constraint.** Every open US statewide layer as stores is about 26 GB.
- **Memory is.** Opening a store costs about 2.9 GB per million parcels, and about 5.7 GB
  with adjacency. An import peaks at the same level. An 8 GB laptop opens about a million
  parcels with adjacency.
- **Import rate falls with store size**: 1,640 parcels a second for a county and 1,070 for
  the state.
- **The draft timings apply only to this trial.** See §11 for the cost of privacy
  checks, two profiles and complete area assignments.
- **A box import from a state-wide file prunes well**: one seventh of the row groups for
  central Madison.
- **Adjacency is the expensive step**, about 120 to 250 parcels a second, and stacked
  units distort it. In Madison the median parcel has 4 neighbours and the mean is 27,
  because 7,351 parcels sit in 284 stacks.

**What the source showed.**

- 197,223 features (5.5 %) are curved surfaces.
- 63,498 rows are roads, gaps and water under 3,460 placeholder ids.
- Nine features exceeded the 50,000-vertex cap and were skipped. All were road polygons.
- Owner is "NOT AVAILABLE" on 90,652 rows and empty on 59,681.
- Fill rates: site address 70 %, assessed value 91 %, tax amount 93 %, estimated market
  value 67 %.

**Not measured.**

- An import over HTTPS range requests. The path is the one `overture-to-graph` uses, but it
  was not run against the parcel file.
- A store with Overture buildings and addresses joined in, which D7 calls for. It will be
  larger and need more memory than the figures above.
- Adjacency with stacks collapsed.
- A second source. Every figure here is Wisconsin's.


## 11. Wisconsin through the parcel pipeline

On 2027-01-01 the pipeline fetched the statewide V12 geodatabase from the
Wisconsin source record. The download was 759,926,092 bytes. Fetch time was not recorded.
The input matched §10 at 3,574,646 features in EPSG:3071. This run used a four-core,
16 GiB limit, GDAL 3.10.3, DuckDB 2.0.1 and Relate 1.7.0. Other builds and
tests shared the machine. Times are wall times for a single run. Peak RSS
is the largest individual process reported by the operating system, so it
can understate concurrent memory use.

### Time and coverage

| Stage | Seconds | Peak RSS (KiB) | Result |
| --- | ---: | ---: | --- |
| Prepare areas from cached Census inputs | 113.49 | 1,326,652 | 203,059 blocks, 72 counties, 804 places, 1,542 tracts, 783 ZCTAs |
| Conform, including linearisation through GeoPackage | 3,264.38 | 1,911,120 | 3,514,190 parcels in 72 jurisdictions |
| Stamp by representative point | 108.73 | 873,088 | 19 outside every block, 1,761,594 without place, 1,468 without ZCTA |
| Write both profiles | 288.41 | 1,322,216 | 144 files, 1,690,786,680 bytes |
| Check both profiles and the private decisions | 1,451.30 | 1,281,996 | 6,899,131 rows across the two profiles, zero problems or warnings |

The draft took 139 s to linearise and 33 s to map and sort. The production
run includes geometry repair, privacy decisions, duplicate handling and
stack assignment. Linearisation was not timed separately. The earlier
10 s block-only trial left 89 unmatched on a different population.
100,060 blocks have a place assignment and 202,224 have a ZCTA. Of the
conformed parcels, 1,752,596 (49.87%) have a place, compared with 1,653,780
(48.86%) after public filtering.

The pipeline excluded 51,645 non-parcels, 7,451 missing identifiers, two
empty geometries and 1,358 exact duplicates. There were zero unreadable
features, missing jurisdictions or geometries lost in repair. It repaired
1,528 geometries, counted 1,862 suffixed keys and recorded 1,689 lookup
misses (1,688 use classes and one jurisdiction). The 63,498 placeholder
rows in §10 came from a separate inventory. The explicit non-parcel and
missing-number rules together excluded 59,096 rows.

Keep the 2020 county jurisdiction for Milwaukee. Both profiles had 349
repeated parcel numbers over 698 rows. Giving the suppression matcher
one key per repeated number matched all 698 rows in each profile.
Changing a jurisdiction would require migrating existing removal keys.

| Measure | Full, local only | Public before release |
| --- | ---: | ---: |
| Parcels | 3,514,190 | 3,384,941 |
| GeoParquet bytes | 974,015,126 | 716,771,554 |
| Stacks | 10,830 | 9,347 |
| Parcels in stacks | 131,509 | 115,008 |
| Tallest stack | 642 | 642 |
| Company | 378,560 | 366,940 |
| Government | 99,720 | 97,508 |
| Individual | 2,941,193 | 2,825,834 |
| Unknown | 94,717 | 94,659 |
| Site address | 70.92% | 68.60% |
| Street number / street / unit | 69.49% / 70.93% / 2.28% | 67.18% / 68.60% / 1.64% |
| Locality / postcode | 99.94% / 66.71% | 69.14% / 63.22% |
| Use code / use class | 99.22% / 100% | 99.23% / 100% |
| Land / improvement / total value | 89.28% / 92.09% / 89.45% | 89.08% / 91.96% / 89.25% |
| Market value / tax amount | 68.53% / 94.02% | 67.67% / 93.97% |
| Roll, valuation and tax year | 99.25% | 99.27% |
| Lot area | 76.16% | 77.62% |

The draft held 3,574,644 rows in 777 MB (217 bytes a parcel, compared
with 212 public and 277 full here), with 70% address, 91% assessed
value, 93% tax and 67% estimated market value coverage. Zero land and total
values map to null. Sale and building attributes are empty in this mapping.

### Privacy and removal

The conform report counted 90,753 owner and 1,078,894 address redactions.
Its counters overlap. The source withheld 1,007,991 addresses. Owner matches
withheld 34,421 localities, 8,221 addresses, 594 owner names and eight uses.
Address shape withheld 44,506 lines (24,163 without a street cue, 16,149
malformed parts, 4,137 trailing text, 55 roles and two place values).

Identity checks excluded 129,249 whole rows from public output, including
129,234 for free text, 12 for owner matches and three for roles. Of those
excluded, 116,007 began with at least four letters followed by an optional separator
and digits. This concentrates the loss in a few counties. In county 55133
alone 104,738 of 162,818 rows were omitted. Review the identifier formats
before publishing. Do not treat every omitted identifier as a confirmed leak.

The first write took 181.70 s. The first check stopped after 1,298.61 s
with 76 findings involving 797 numbers, 59 units and ten address lines.
When owner tokens spanned columns the initial check could remove just the
street and leave another component visible. Reapplying the whole-line rule
to the same stamped data removed 42 lines, 993 numbers, 204 streets and
82 units on 1,052 rows. The table above uses the corrected write. There
were no changes to parcel keys, geometry, stacks or county assignments.

An independent pattern screen found 562,692 ordinary addresses agreeing
with their source components. Of these, 9,929 lost the entire parcel.
Of the remaining 552,763, the guard withheld 4,998 addresses (0.904%,
an upper bound on false withholding for this subset). Including the lost
rows gives 2.65% unavailable. A broader screen found 18,200 withheld lines
among 2,238,853 surviving addresses. Subtracting 7,051 deliberate owner
matches from the withheld count leaves at most 11,149 apparent false
positives among those 2,238,853 (0.498%), including
460 of 40,763 unit addresses (1.13%). Pattern screens cannot prove anonymity.

Before the release gate, 366,437 company and 97,417 government names
remained. Of the surviving rows 503 company and 91 government names were
withheld. No individual or unknown name remained. Separate deterministic
samples ordered by salted key digest covered 300 named rows (241 corporate
suffixes and 59 government forms) and 300 distinct addresses. Automated
review found no confirmed personal name. Some corporate strings were
ambiguous. The first release must still strip every owner name.

The check compared every public jurisdiction to the matching full files
and private decisions. It cannot detect every personal name absent from the
source ownership fields. The default release attempt stopped in 1.50 s
because the source licence has no human review. It created no pointer.
A release-based Wisconsin import and store build must wait for #311.

A local exercise of the release copy routine with the default gate removed
all 463,854 names from 3,384,941 rows in 128.44 s, including rereading the
counts. This measured only that routine. In a separate synthetic rehearsal
five listed keys suppressed six rows, including a repeat. In-memory withdrawal
replaced a 49-row release with 43 rows and verified its pointer. No real
suppression list, publication or withdrawal was used.

### Dane County

Selection by stamped area included 218,861 parcels in 19 row groups.
Of 218,857 rows numbered in Dane, four fall outside and eight numbered
elsewhere fall inside. Of the selected rows, 31,461 belong to 1,739 stacks.
Using only leads excludes 29,722 units from adjacency and leaves 189,139
eligible parcels, with all units still available through their stack IDs.

The importer read local public files directly. The Rust development build
used level 2 optimisation for the geospatial crates and two cores for the
host run. Each plan, import and independent read-only count agreed on
218,861 nodes with zero warnings.

| Run | Plan | Import | Peak import bytes | Store bytes | Open and count | Peak open bytes |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Initial write | 108.45 s | 810.24 s | 1,218,670,592 | 65,341,458 | 13.23 s | 883,712,000 |
| Corrected addresses | 244.68 s | 754.72 s | 1,204,215,808 | 65,342,197 | 12.00 s | 883,376,128 |

The §10 release build took 134 s for 218,857 parcels in 73 MB. The build,
workload and selection changed, so these times do not isolate importer cost.
The corrected store used about 299 bytes per parcel on disk. Opening it
took 39% more memory than the linear estimate of 634,696,900 bytes. Allow
extra headroom and check actual memory before distributing each cut.

The correction affected 192 Dane rows. Keys, geometries, stack IDs and
lead flags matched byte for byte. Adjacency ran on the first import only.
The store builder's adjacency step produced 372,298 touches in 1,103.99 s
(18 min 24 s), peaking at 1,056,661,504 bytes. This is 78.15% fewer links
than 1,703,952 in 31 min in §10, with a mean degree of 3.94 per lead.
The comparison also includes selection, build and machine-load differences.
The store grew by 7,627,215 bytes to 72,968,673. Reopening and counting
parcels took 71.07 s and peaked at 1,030,176,768 bytes, about 4.71 GB per
million parcels. A separate count confirmed all 372,298 links. Neither
count reported warnings. Keep the conservative 5.7 GB per million estimate
for adjacency until there are measurements from more counties.

### Synthetic transfer control

A separate, local test used the fixture generator and production partition
sorter for 393,216 synthetic rows. With one CPU and a 300 MB DuckDB budget,
the default release took 43.01 s and peaked at 762,212 KiB. It removed
157,288 names and retained zero. The object held 20 row groups in 60,846,720
bytes. A bounding box plan selected one group. Over loopback HTTP the debug
importer created 8,192 nodes in 34.15 s with none skipped. Four requests,
including two partial responses, transferred 162,940 metadata bytes and
3,229,123 planned data bytes. No request fetched the whole object. This
exercises range selection locally. Production HTTPS, caching and real
release performance still need a separate test.

### County identifier review and second statewide run

The maintainer kept the 2020 county keys and requested a narrower review
of the 129,249 omitted rows. In Washington and Waukesha counties, 20 of 25
candidate municipal prefixes matched a Census subdivision and had over
99% of their bounding box centres inside it. Those 20 groups accounted for
98,458 identifiers before privacy checks. [ADR 0097](docs/adr/ADR/0097.md)
records the exact locality and numeric requirements. The five other
groups and all other counties retain the four-letter rule.

Independent synthetic tests found that digits could mask reversed owner
initials. They also found owner names beside digits and names split across
fields. The revised guard rejects disguised municipal prefixes, checks
permutations of owner initials and withholds distinctive personal tokens
across sources. Run conform again from raw inputs after this change.

The second run used the same pipeline download, in a separate private work
directory, from conform onwards. It reused the Census boundaries. The
first run above remains the baseline for comparison. Input, geometry
repair, drop counts before public filtering, suffixes, full-profile counts,
block assignments and the 19 unmatched parcels stayed the same.

| Stage | Seconds | Peak RSS (KiB) | Result |
| --- | ---: | ---: | --- |
| Conform with the revised rules | 2,346.17 | 1,895,864 | 3,514,190 parcels |
| Stamp | 131.75 | 949,464 | 72 jurisdictions |
| Write both profiles | 207.64 | 1,267,248 | 144 files, 1,708,181,184 bytes |
| Check both profiles and private decisions | 1,059.79 | 1,277,500 | 6,990,155 rows, zero problems or warnings |

The new public profile regained 91,024 parcels (70.43% of the omissions).
Washington County contributed 8,214 and Waukesha County 82,810. Of the
newly included parcels, 89,109 had addresses. All 3,384,941 previously
retained keys remained. Their geometry, county and stack fields agreed.
Text changed on 1,331 of them, including 174 in Dane. The remaining
38,225 omissions comprised 38,205 free text decisions, 17 owner matches
and three roles. A withheld identifier does not establish a leak.

| Revised public profile before release | Result |
| --- | ---: |
| Parcels / GeoParquet bytes | 3,475,965 / 734,166,058 |
| Stacks / parcels in stacks / tallest | 10,498 / 125,507 / 642 |
| Company / government | 373,293 / 97,624 |
| Individual / unknown | 2,910,384 / 94,664 |
| Site address / number / street / unit | 69.34% / 67.94% / 69.34% / 1.70% |
| Locality / postcode / place assignment | 69.94% / 64.17% / 49.69% |
| Use code / use class | 99.23% / 100% |
| Land / improvement / total value | 89.32% / 92.13% / 89.49% |
| Market value / tax amount | 68.42% / 94.08% |
| Roll, valuation and tax years / lot area | 99.26% / 76.38% |

Source redactions stayed the same. Owner matches withheld 34,775 localities,
9,540 addresses, 597 owner names and eight uses. Shape checks withheld
46,078 addresses, including 25,663 without a street cue, 16,157 malformed
parts, 4,201 with trailing text, 55 with roles and two place values.
The public profile retained 372,788 company and 97,532 government names,
withholding 505 and 92 respectively. No individual or unknown name remained.

The same strict screen found 562,692 ordinary addresses. Whole-row
omissions accounted for 8,675. Of the 554,017 surviving parcels, 5,394 lost
their address, an upper bound of 0.974% for false withholding in that set.
Including whole-row omissions, 2.50% were unavailable. The broader screen
found 19,893 withheld lines on 2,325,001 retained rows. After excluding
8,130 owner matches, at most 11,763 (0.506%) were apparent false positives.
This included 462 of 42,361 unit addresses (1.09%).

The repeat sample covered 300 named rows (242 legal suffixes and 58
government forms) and 300 distinct addresses, all with a street or route
term. Automated checks found no confirmed personal name. In seven sampled rows,
part of a company label also appeared as an individual owner in the
private file. Those matches remain ambiguous. Keep organisation names out of the release.

One suppression key per repeated Milwaukee number again matched all 698
rows in both profiles. The default release refused the unreviewed licence
in 2.15 s, with no pointer written. In a separate local run the default
copy routine removed all 470,320 names from 3,475,965 rows in 32.39 s
including count verification. The copy test does not measure a complete
release or an upload.

The same two-core setup read the local public files for Dane again.
Planning took 111.83 s. Importing 218,861 parcels took 531.02 s and
peaked at 1,216,688,128 bytes. Opening and counting the 65,342,887-byte
store took 9.12 s and peaked at 883,470,336 bytes. Linking 189,139 leads
reproduced all 372,298 touches in 812.60 s (13 min 33 s) with a peak of
1,052,016,640 bytes. The resulting store held 72,970,129 bytes. Opening
and counting parcels took 19.08 s and peaked at 1,030,156,288 bytes.
The separate relationship count agreed in 17.17 s. No warnings were
reported. Shared load varied between runs. A real release and a county
archive built from that release still require licence clearance.
