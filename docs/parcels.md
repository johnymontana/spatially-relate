# Import parcels and query their owners

Load land parcels for one area, add their owners and ask three questions in Cypher.

The [parcel catalogue](parcel-catalogue.md) lists what is published, which is Wisconsin so
far. `relate run parcel-to-graph --release latest --bbox -89.395,43.066,-89.372,43.084
-d ./madison` imports about 5,500 parcels of downtown Madison. Published files name no owner, so this guide uses the repository's
[synthetic parcels](../fixtures/parcels/README.md). Every parcel, name and address in them is
invented, and state 99 is not a place. The same commands work on any file in
[the parcel schema](../parcels/schema/parcel.md). To load parcels you have in another
format, use [`geo-import`](../extensions/geo-import/README.md).

You need `parcel-to-graph` ([installation](../README.md#install-all-eleven-extensions)) and a
checkout of the repository. The output below was recorded from these commands with
Relate 1.7.0.

## 1. Find the area

An **area** is a county, a census tract, a municipality or a similar unit. Each parcel
carries the codes of the areas it lies in. List them for the files you have. Nothing is
written.

```console
$ relate run parcel-to-graph fixtures/parcels/normalised --list-areas \
    --area us/county/99003 -d ./parcels
12 parcels in 9 areas of fixtures/parcels/normalised: us/state/99 (12), us/county/99003 (12),
us/place/9900100 (12), us/zcta/99990 (9), us/zcta/99991 (3), us/tract/99003000100 (12), …
```

Without `--area` the list covers every parcel. An entry such as `us/county/99003` is what
`--area` takes. A ZIP code is not an area. The nearest thing is `us/zcta`, the Census
Bureau's approximation of one.

## 2. Check the size

```console
$ relate run parcel-to-graph fixtures/parcels/normalised --area us/county/99001 \
    --area us/county/99003 --plan -d ./parcels
estimate: 43 parcels from fixtures/parcels/normalised would be 43 nodes and 0 relationships,
and a store of them takes about 125 kB of memory to open (…). Nothing was written
```

Memory is the limit to watch. Opening a store takes about 2.9 GB per million parcels, so
import the counties you need and not a whole state.

## 3. Import the parcels

Two `--area` flags import the parcels of both areas.

```console
$ relate run parcel-to-graph fixtures/parcels/normalised --area us/county/99001 \
    --area us/county/99003 -d ./parcels
merged 43 parcels into :Parcel (43 created) from fixtures/parcels/normalised. Sources:
us-zz-example (open), us-zz-sample (attribution, credit: Synthetic data, Example Land Office); …
```

The run names each source, its licence class and the credit it requires. The store keeps
that line in the run's `message`.

## 4. Add owners, assessments and sales

Owners are left out unless you ask. Run the same selection again with the flags. It
merges on the parcels' keys, so no parcel is created twice.

```console
$ relate run parcel-to-graph fixtures/parcels/normalised --area us/county/99001 \
    --area us/county/99003 --owners --history --sales -d ./parcels
merged 43 parcels into :Parcel (0 created), 19 owner links, 42 assessments, 15 sales from …
```

These synthetic files use the public profile and name invented companies and public
bodies. A parcel owned by a person has an `ownerKind` and no owner link. The release
pipeline also removes names of companies and public bodies pending legal review.
Keep the full profile on the machine where you build it. See the
[publication policy](parcel-data-policy.md).

## 5. Ask

**How much land is in each use?** Several units can share one footprint. `stackLead` is true
for one parcel of each footprint, so the filter counts the land once.

```cypher
MATCH (p:Parcel)
WHERE p.stackLead
RETURN p.useClass AS use, count(p) AS parcels, round(sum(p.areaM2)) AS areaM2
ORDER BY parcels DESC, use LIMIT 3
```

| use | parcels | areaM2 |
| --- | ---: | ---: |
| commercial | 6 | 54175 |
| industrial | 6 | 63204 |
| residential | 6 | 54175 |

**Who owns the most parcels?** An `Owner` belongs to one jurisdiction, the body that numbers
the parcels. The same company in two counties is two nodes.

```cypher
MATCH (o:Owner)<-[:OWNED_BY]-(p:Parcel)
RETURN o.name AS owner, o.kind AS kind, p.jurisdiction AS jurisdiction, count(p) AS parcels
ORDER BY parcels DESC, owner, jurisdiction LIMIT 3
```

| owner | kind | jurisdiction | parcels |
| --- | --- | --- | ---: |
| ALDER ROW HOLDINGS, L.L.C. | company | 99001 | 7 |
| ALDER ROW HOLDINGS, L.L.C. | company | 99003 | 3 |
| Placeholder Bakery Inc | company | 99001 | 3 |

**What did parcels sell for, and what does the assessor say they are worth?**

```cypher
MATCH (p:Parcel)-[:HAS_ASSESSMENT]->(a:Assessment), (p)-[:HAS_SALE]->(s:Sale)
WHERE s.price IS NOT NULL AND a.marketValue IS NOT NULL
RETURN p.key AS parcel, s.date AS sold, s.price AS price, a.marketValue AS marketValue
ORDER BY price DESC LIMIT 3
```

| parcel | sold | price | marketValue |
| --- | --- | ---: | ---: |
| us/99001/010-100 | 2021-11-30 | 464000 | 496250 |
| us/99001/003-100 | 2020-08-25 | 435000 | 245000 |
| us/99001/000-100 | 2024-05-24 | 406000 | 367500 |

Compare like with like. `valueKind` says what `totalValue` means in each place: a market
value in one, a fraction of it in another. `marketValue` is the source's own estimate of
market value beside another kind of value, and many places do not publish one.

## Explore the synthetic city in a browser

The [local browser tour](../web/README.md#synthetic-parcel-city) uses just the public
fixture files. Count the 34 parcels in a place that spans two counties and see why
the three units of one building share a single set of neighbours.

## Read a release

A **release** is a published set of parcel files with a manifest, which lists them with
their sizes and digests, and an index of the areas in them. `--release` takes its address and
fetches only what the selection needs. The repository has a synthetic release, and a local
web server can stand in for its host:

```sh
python3 -m http.server 8123 --bind 127.0.0.1 -d fixtures/parcels/release
```

In another terminal, search the areas by name. The index has names, which the files do not.

```console
$ relate run parcel-to-graph --release http://127.0.0.1:8123 --list-areas \
    --area-name sample -d ./parcels
1 area with 'sample' in the name in release 2027.01 (http://127.0.0.1:8123/2027.01):
us/county/99003 Sample County (12)
```

Plan the import. The plan of a release reads no parcel, so it gives an upper bound.

```console
$ relate run parcel-to-graph --release http://127.0.0.1:8123 --area us/county/99001 \
    --plan -d ./parcels
estimate: at most 32 parcels from release 2027.01 (http://127.0.0.1:8123/2027.01). …
Nothing was written
```

Import it. Add the release id to the address when the same command must read the same
parcels later. `--provenance` stores the id on each parcel, as `releaseId`.

```console
$ relate run parcel-to-graph --release http://127.0.0.1:8123/2027.01 \
    --area us/county/99001 --provenance -d ./from-release
merged 32 parcels into :Parcel (32 created) from release 2027.01
(http://127.0.0.1:8123/2027.01). Sources: us-zz-commons (share-alike, credit: Synthetic data,
Example Land Office), us-zz-commons-roll (share-alike, credit: Synthetic data, Example Land
Office), us-zz-example (open); warning: some of the parcels are share-alike, …
```

One of the 32 parcels is numbered by another county, whose data is share-alike: what you
derive from it takes the same terms. The run credits `us-zz-commons-roll` too, which gave that
county's values and no boundary.

An address other than this machine's must be `https`. A release you downloaded works
without a server: `--release fixtures/parcels/release`. A withdrawn release cannot be read,
and a store made from it keeps the parcels that were taken down, so build it again from the
current one.

## Next

- Select by shape: `--bbox`, or `--polygon` with WKT or a GeoJSON file.
- Import in windows with `--max-rows`, and run the command each one prints.
- Link neighbours with [`geo-enrich --predicate touches`](../extensions/geo-enrich/README.md).
  Pass `--from-where "n.stackLead" --to-where "n.stackLead"`, or a
  neighbour is linked to every unit of a building.
- Every flag and the rules for re-runs are in the
  [command reference](../extensions/parcel-to-graph/README.md).
- Read [what the project publishes about parcels](parcel-data-policy.md) and [how to ask for a
  removal](parcel-removal.md).
