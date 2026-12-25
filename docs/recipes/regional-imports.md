# Choose regional layers and audit road evidence

The examples below use [synthetic extracts](../../fixtures/overture/README.md).
The [packed worker test](../../browser/test/consumer.ts) exercises the same
operations through the npm entry point. All imports run on the client's device.

## A corridor in five layers

Use the release, theme or type directory as the CLI path. For multiple layers,
keep the `type=…` directories. A flat file can stand for one selected type.
For a remote import, supply a bounded release in place of the path.

```sh
relate run overture-to-graph fixtures/overture/regional/base --theme base \
  --type water --type infrastructure --max-rows 2 -d roads.db
relate run overture-to-graph fixtures/overture/regional/base --theme base \
  --type water --type infrastructure --max-rows 2 --offset 2 -d roads.db
```

For a browser upload preserve the relative paths in `File.name` or use named byte
arrays. This example assumes the app serves the fixtures at `/fixtures/`.

```js
import { openSpatial } from "@johnymontana/spatially-relate";

const store = await openSpatial();
async function file(name) {
  const res = await fetch("/fixtures/" + name);
  if (!res.ok) throw Error(name);
  return new File([await res.blob()], name);
}
const layer = (theme, type) =>
  file(`overture/regional/${theme}/type=${type}/data.parquet`);
const base = await Promise.all(["water", "infrastructure"].map(t => layer("base", t)));
const summary = await store.run("overture-to-graph",
  { theme: "base", type: ["water", "infrastructure"] }, base);
console.log(summary.details.rowsByType);
console.log((await store.query(
  "MATCH (w:Water {class:'stream'}) RETURN w.key AS id, w.geom AS line"
)).rows);
```

Base requires at least one type. The order below defines the cursor even when
files or flags arrive in a different order. The `rowsByType` counts are accepted
rows in this window. Use `nodesCreated` to distinguish new nodes from merges.

| Source type | Label | Typical use |
| --- | --- | --- |
| `infrastructure` | `Infrastructure` | Identify candidate walls or lift stations |
| `water` | `Water` | Intersect streams, lakes and shorelines |
| `land` | `Land` | Find natural features |
| `land_cover` | `LandCover` | Test tree cover, preserving holes |
| `land_use` | `LandUse` | Exclude occupied parcels or car parks |

For Base, buildings and places, `polygon` accepts a stringified WGS84 GeoJSON
Polygon or MultiPolygon. The reader prunes with the supplied box or the polygon
bounds, then tests intersection with the actual geometry before counting the
window. It preserves the full feature. A release may also use the existing
`{ polygon }` input. For reproducible continuations, pin the release and keep the
area, selected types and projection fixed. Follow the reported `nextOffset` until
it is null.

## Building volumes

The default imports only parents. Use `type: ["building", "building_part"]` to
include both in one stream or select just `building_part` to load parts first.
For a separate pair of flat files pass the parent path plus CLI
`--parts parts.parquet`, or two browser uploads plus `parts: "parts.parquet"`.
Do not mix a separate parts path with `release`.

```js
const volumes = await Promise.all(["building", "building_part"].map(t => layer("buildings", t)));
const run = await store.run("overture-to-graph",
  { theme: "buildings", type: ["building", "building_part"] }, volumes);
console.log(run.details.orphanParts);
const buildings = await store.query(`
  MATCH (b:Building)
  OPTIONAL MATCH (p:BuildingPart)-[:PART_OF]->(b)
  RETURN b.key AS building, b.geom AS footprint, b.hasParts AS advertised,
         p.key AS part, p.geom AS partFootprint, p.height AS topM, p.minHeight AS baseM
  ORDER BY building, part`);
console.table(buildings.rows);
```

Each part references its parent by `buildingId`. Each building import refreshes
the links, including previously unmatched parts, in bounded pages. The orphan
count covers all stored parts. Missing measurements remain absent. Use the parent
for identity and joins. Render the parts alone if the extract is known to be
complete and contains the necessary heights. Otherwise render the parent alone.
The source flag `hasParts` is independent of the links in this store. A box can
cut through one building and omit some of its parts.

## Project just the fields the app needs

```js
const places = await store.run("overture-to-graph", {
  theme: "places", provenance: true,
  field: ["names.primary", "taxonomy.primary", "confidence", "operating_status"],
}, await file("overture/regional/places/data.parquet"));
console.log(places.details.unavailableFields);
const { rows } = await store.query(`
  MATCH (p:Place) RETURN p.key AS id, p.category AS kind, p.sourceVersion AS version,
    p.sourceRelease AS release, p.sourcesJson AS sources, p.operatingStatus AS status`);
console.log(rows.map(p => ({ ...p, sources: p.sources ? JSON.parse(p.sources) : [] })));
```

A nonempty `field` array replaces the default flattened fields. The reader
projects selected GeoParquet leaves, geometry, identity and required parent
or provenance columns. Choosing a nested path such as `taxonomy.primary`
skips its sibling fields in both the range plan and the decoder.
[Supported paths](../../extensions/overture-to-graph/fields.json) drive Rust
validation and generated TypeScript. `raw-props` and `field` are mutually exclusive.
The count at `unavailableFields[type][path]` records missing values among
selected records. Unknown operating status remains absent.

Scalar names use camelCase, with `basic_category` retaining its spelling.
`names.primary` becomes `name`. `taxonomy.primary` and `categories.primary` map to
`category`, with the first available selection winning. Alternates map to
`categoriesAlternate` and the taxonomy hierarchy to `categoryHierarchy`.
`brand.names.primary` becomes `brand`. `brand.wikidata` becomes `brandWikidata`.
`addresses.*`, `sources.dataset`, `phones`, `emails` and `websites` take the first
record as in the default mapping. `addresses.freeform` becomes `address`.

`provenance` adds `sourceId`, `sourceVersion`, `sourceRelease` and `sourcesJson`.
The release is known for a resolved public release. Local extracts do not imply a
release. The source list preserves order, including duplicate datasets.
Keep the release's [attribution](https://docs.overturemaps.org/attribution/) with
any redistributed data. A new version merges onto the same key. The stored
feature is the latest imported state. Historical versions require separate
snapshots. A narrower merge can leave earlier properties in place, including
contact values. Start with a clean store to minimize retained data.

## Directed roads and physical length

```js
await store.run("overture-to-graph", { theme: "transportation", intervals: true },
  await Promise.all(["segment", "connector"].map(t => layer("transportation", t))));
const arcs = await store.query(`
  MATCH ()-[r:SEGMENT {sourceKey:'seg-oak'}]->()
  RETURN r.key AS id, r.roadIntervals AS evidence ORDER BY id`);
for (const arc of arcs.rows) console.log(arc.id, JSON.parse(arc.evidence).fields);

await store.run("osm-to-graph", {
  "way-tag": ["surface", "width", "lanes:forward", "bridge", "layer"],
}, await file("osm/contract.osm.pbf"));
const audit = await store.run("geo-describe", {
  "rel-type": "SEGMENT", field: ["osm_surface", "roadSurface", "width"],
  "length-weighted": true,
});
console.table(audit.details.coverage.fields);
await store.close();
```

The [interval format](../../extensions/overture-to-graph/README.md#directed-road-intervals)
separates the original rule from its local range. The [way tag
mapping](../../extensions/osm-to-graph/README.md#selected-way-tags) keeps raw
strings separate from normalized measurements. Each field in this example has
the entire selected network as its denominator, including the other source.
For source-specific coverage, load each source into a separate store.

The [coverage report](../../extensions/geo-describe/README.md#field-coverage)
does one additional paged read and retains physical piece identities and
intervals for length weighting. A 100 m reported arc and a 900 m unreported arc
give 50% by count and 10% by length. The opposite arcs do not double the metres.
