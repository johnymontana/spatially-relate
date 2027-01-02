/** Overture's layers. Parcels have their own release, in parcels.ts.
 * Bounded reads from Overture's public vector archives. Each area keeps
 * its downloaded features apart from the graph, so a new processing
 * recipe can start from the same input without another network request. */
import { VectorTile, type VectorTileFeature } from "@mapbox/vector-tile";
import { PbfReader } from "pbf";
import { FetchSource, PMTiles } from "pmtiles";
import { anchor, inRing } from "../selection";
import type { Kind, Place, Ring } from "./model";
import { network } from "./network";
import type { Layer } from "./recipe";

export interface Segment {
  from: string;
  to: string;
  key: string;
  sourceKey: string;
  name: string;
  class: string;
  lengthM: number;
  foot: boolean;
  bike: boolean;
  car: boolean;
  oneway: boolean;
  geom: string;
  bbox: number[];
}

export type Dataset = Partial<Record<Layer, Place[]>> & {
  release: string;
  parcelRelease?: string;
  parcelCredit?: string;
  segments?: Segment[];
};

const themes = {
  Place: "places",
  Building: "buildings",
  Address: "addresses",
  Stop: "base",
  GreenSpace: "base",
  Junction: "transportation",
} as const;
type OvertureLayer = keyof typeof themes;
type Theme = (typeof themes)[OvertureLayer];
const layers = {
  places: ["place"],
  buildings: ["building"],
  addresses: ["address"],
  base: ["infrastructure", "land_use"],
  transportation: ["connector", "segment"],
} as const;

const radians = Math.PI / 180;
function windowFor(ring: Ring, zoom: number) {
  if (ring.length < 3 || ring.some(([x, y]) => !Number.isFinite(x) || !Number.isFinite(y)))
    throw new Error("Draw a box or a polygon with at least three points.");
  const lng = ring.map(([x]) => x);
  const lat = ring.map(([, y]) => y);
  const w = Math.min(...lng),
    e = Math.max(...lng);
  const s = Math.min(...lat),
    n = Math.max(...lat);
  if (w < -180 || e > 180 || s < -85.05112878 || n > 85.05112878 || e - w > 180)
    throw new Error("Draw inside a single map, away from the date line and poles.");
  const width = (e - w) * Math.cos(((n + s) / 2) * radians);
  if (Math.max(width, n - s) * 111_320 > 2000)
    throw new Error("Zoom in and draw an area up to 2 km across.");
  // Archive detail is independent of the map's current zoom.
  const size = 2 ** zoom;
  const x = (lon: number) => size * (lon / 360 + 0.5);
  const y = (lat: number) => (size / 2) * (1 - Math.asinh(Math.tan(lat * radians)) / Math.PI);
  const left = x(w),
    top = y(n),
    right = x(e),
    bottom = y(s);
  if (right - left > 2 || bottom - top > 2)
    throw new Error("This area spans too many data tiles. Zoom in and draw a few blocks.");
  const tiles: [number, number][] = [];
  for (let x = Math.max(0, Math.floor(left)); x <= Math.floor(right) && x < size; x++)
    for (let y = Math.max(0, Math.floor(top)); y <= Math.floor(bottom) && y < size; y++)
      tiles.push([x, y]);
  return { left, top, right, bottom, tiles, zoom };
}

function category(basic: string): Kind {
  if (["cafe", "coffee_shop", "tea_room"].includes(basic)) return "cafe";
  if (basic === "park" || basic.endsWith("_park") || basic === "botanical_garden") return "park";
  if (basic.endsWith("_store") || basic.startsWith("shopping") || basic === "supermarket") return "shop";
  if (
    basic.endsWith("restaurant") ||
    ["casual_eatery", "food_truck_stand", "food_court", "bakery", "bar"].includes(basic)
  )
    return "food";
  return "other";
}

const transit = new Set([
  "bus_stop",
  "railway_halt",
  "tram_stop",
  "station",
  "railway_station",
  "bus_station",
  "platform",
  "stop_position",
  "ferry_terminal",
]);
const parks = new Set([
  "park",
  "grass",
  "garden",
  "dog_park",
  "playground",
  "nature_reserve",
  "recreation_ground",
  "forest",
  "village_green",
]);
type Properties = VectorTileFeature["properties"];

// Match overture-to-graph's first-source convention and retain the full
// Overture attribution record for replay, including secondary providers.
function attribution(sources: unknown): Properties {
  if (typeof sources !== "string" || !sources) return {};
  const first = JSON.parse(sources)?.[0];
  const fields: Properties = { sources };
  if (first?.dataset) fields.source = first.dataset;
  if (first?.provider) fields.provider = first.provider;
  if (first?.license) fields.license = first.license;
  return fields;
}

const kinds = {
  Building: "building",
  GreenSpace: "green",
  Stop: "stop",
  Address: "address",
} as const;
type FeatureLayer = keyof typeof kinds | "Place";
function featureLayer(name: string, p: Properties): FeatureLayer | undefined {
  switch (name) {
    case "infrastructure":
      return transit.has(String(p.class)) ? "Stop" : undefined;
    case "land_use":
      return parks.has(String(p.class)) ? "GreenSpace" : undefined;
    case "building":
      return "Building";
    case "place":
      return p.operating_status !== "permanently_closed" ? "Place" : undefined;
    case "address":
      return "Address";
  }
}

function feature(
  label: FeatureLayer,
  p: Properties,
  geometry: GeoJSON.Geometry,
  ring: Ring,
): Place | undefined {
  const at = anchor(geometry);
  if (!at || !inRing(at, ring)) return;
  const area = label === "GreenSpace" || label === "Building";
  if (area && geometry.type !== "Polygon" && geometry.type !== "MultiPolygon") return;
  const basic = String(p.basic_category ?? p.class ?? p.subtype ?? label);
  const kind = label === "Place" ? category(basic) : kinds[label];
  const properties = attribution(p.sources);
  for (const key of [
    "basic_category",
    "confidence",
    "operating_status",
    "class",
    "subtype",
    "height",
    "num_floors",
    "number",
    "street",
    "unit",
    "postcode",
    "country",
  ])
    if (p[key] != null) properties[key] = p[key];
  if (typeof p.addresses === "string") {
    const address = JSON.parse(p.addresses)?.[0]?.freeform;
    if (typeof address === "string") properties.address = address;
  }
  const name = label === "Address" ? [p.number, p.street, p.unit].filter(Boolean).join(" ") : p["@name"];
  // GERS identifiers are strings. A vector tile's numeric feature id
  // can lose precision in JavaScript and is not the source's key.
  return {
    id: String(p.id),
    name: String(name || basic.replaceAll("_", " ")),
    kind,
    at,
    properties,
    geometry: area ? geometry : undefined,
  };
}

type Window = ReturnType<typeof windowFor>;
type Fragment = { record: Place; extent: number; index: number };

/** Use the drawn extent for a cheap tile-local test before converting
 * to WGS 84. The exact polygon test then runs on the feature's anchor.
 * For roads it runs on the connectors, preserving intermediate bends. */
function decode(
  data: ArrayBuffer,
  theme: Theme,
  bounds: Window,
  index: number,
  ring: Ring,
  features: Map<string, Fragment>,
) {
  const { left, top, right, bottom, tiles, zoom } = bounds;
  const [x, y] = tiles[index];
  const roads: GeoJSON.Feature[] = [];
  const tile = new VectorTile(new PbfReader(new Uint8Array(data)));
  for (const name of layers[theme]) {
    const layer = tile.layers[name];
    if (!layer) continue;
    for (let i = 0; i < layer.length; i++) {
      const row = layer.feature(i);
      const p = row.properties;
      if (!p.id) continue;
      const label = featureLayer(name, p);
      if (!label && theme !== "transportation") continue;
      const [w, n, e, s] = row.bbox();
      if (
        x + w / row.extent > right ||
        x + e / row.extent < left ||
        y + n / row.extent > bottom ||
        y + s / row.extent < top
      )
        continue;
      const f = row.toGeoJSON(x, y, zoom);
      if (!label) {
        p["@layer"] = name;
        roads.push(f);
        continue;
      }
      const record = feature(label, p, f.geometry, ring);
      if (!record) continue;
      // Adjacent tiles overlap. Keep one copy by GERS ID, preferring
      // the larger polygon fragment irrespective of response order.
      const extent = (e - w) * (s - n);
      const previous = features.get(record.id);
      if (
        !previous ||
        previous.extent < extent ||
        (previous.extent === extent && index < previous.index)
      )
        features.set(record.id, { record, extent, index });
    }
  }
  return roads;
}

/** Public PMTiles directory shared by the loader and the exported examples. */
export function archiveDirectory(release: string): string {
  return `https://overturemaps-extras-us-west-2.s3.us-west-2.amazonaws.com/tiles/${release}/`;
}

async function readTheme(
  theme: Theme,
  data: Dataset,
  ring: Ring,
  bounds: Window,
  live: AbortSignal,
  progress: (text: string) => void,
) {
  const source = new FetchSource(`${archiveDirectory(data.release)}${theme}.pmtiles`);
  // PMTiles' initial header read does not receive getZxy's signal.
  const archive = new PMTiles({
    getKey: () => source.getKey(),
    getBytes: (offset, length, _, etag) => source.getBytes(offset, length, live, etag),
  });
  const features = new Map<string, Fragment>();
  const roads: GeoJSON.Feature[][] = [];
  const total = bounds.tiles.length;
  let next = 0;
  let finished = 0;
  const read = async () => {
    while (next < total) {
      const index = next++;
      const [x, y] = bounds.tiles[index];
      const result = await archive.getZxy(bounds.zoom, x, y, live);
      live.throwIfAborted();
      if (result) roads[index] = decode(result.data, theme, bounds, index, ring, features);
      progress(`Downloading Overture ${theme} · ${++finished}/${total}`);
    }
  };
  progress(`Downloading Overture ${theme}…`);
  await Promise.all(Array.from({ length: Math.min(3, total) }, read));
  if (theme === "transportation") {
    const streets = roads.flat();
    const { Junction, segments } = network(streets, ring);
    const sources = new Map(streets.map((f) => [f.properties?.id, f.properties?.sources]));
    for (const point of Junction) point.properties = attribution(sources.get(point.id.slice(2)));
    for (const arc of segments) Object.assign(arc, attribution(sources.get(arc.sourceKey)));
    Object.assign(data, { Junction, segments });
    return;
  }
  // Base contains both layers. Keep both even if only one is visible.
  const sorted = Array.from(features.values(), (f) => f.record).sort((a, b) => a.id.localeCompare(b.id));
  switch (theme) {
    case "places":
      data.Place = sorted;
      break;
    case "buildings":
      data.Building = sorted;
      break;
    case "addresses":
      data.Address = sorted;
      break;
    case "base":
      data.Stop = sorted.filter((f) => f.kind === "stop");
      data.GreenSpace = sorted.filter((f) => f.kind === "green");
      break;
  }
}

let release: string | undefined;
let cached: { key: string; data: Dataset } | undefined;

const releaseFormat = /^\d{4}-\d\d-\d\d\.\d+$/;

async function currentRelease(signal: AbortSignal) {
  if (release) return release;
  // Keep one release across all layers and redraws. A busy catalog must
  // not trigger more catalog requests. The fallback is also a live archive.
  const verified = "2026-12-16.0";
  try {
    const response = await fetch("https://stac.overturemaps.org/catalog.json", { signal });
    const latest = response.ok ? (await response.json()).latest : undefined;
    release = typeof latest === "string" && releaseFormat.test(latest) ? latest : verified;
  } catch {
    signal.throwIfAborted();
    release = verified;
  }
  return release;
}

export async function download(
  ring: Ring,
  requested: OvertureLayer[],
  signal: AbortSignal,
  progress: (text: string) => void,
  pinnedRelease?: string,
): Promise<Dataset> {
  signal.throwIfAborted();
  if (pinnedRelease !== undefined && !releaseFormat.test(pinnedRelease))
    throw new Error("Invalid Overture release.");
  const key = JSON.stringify(ring);
  // A copied program must fetch its specific release afresh. Only the
  // interactive page reuses a prior drawing across processing changes.
  const previous = !pinnedRelease && cached?.key === key ? cached.data : undefined;
  const pending = new Set(requested.filter((label) => !previous?.[label]).map((label) => themes[label]));
  if (previous && !pending.size) return previous;
  const windows = [...pending].map((theme) => ({
    theme,
    bounds: windowFor(ring, theme === "base" ? 13 : 14),
  }));
  const cancel = new AbortController();
  const live = AbortSignal.any([signal, cancel.signal, AbortSignal.timeout(45000)]);
  let reading = "catalog";
  try {
    if (!pinnedRelease && !release) progress("Finding the latest Overture release…");
    const data: Dataset = { ...previous, release: pinnedRelease ?? (await currentRelease(live)) };
    for (const { theme, bounds } of windows) {
      reading = theme;
      await readTheme(theme, data, ring, bounds, live, progress);
      live.throwIfAborted();
      if (!pinnedRelease) cached = { key, data };
    }
    return data;
  } catch (error) {
    signal.throwIfAborted();
    if (live.aborted) throw new Error("The Overture download timed out. Try a smaller area.");
    if (error instanceof Error && /response code: (429|503)/.test(error.message))
      throw new Error("Overture is busy. Wait a moment before trying again.");
    throw new Error(`Could not load Overture ${reading}. Check your connection and try again.`, {
      cause: error,
    });
  } finally {
    cancel.abort();
  }
}
