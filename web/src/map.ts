/** The MapLibre map: a PMTiles basemap (a vector source over the
 * `pmtiles://` protocol; falls back to the blank background when its
 * archive is unreachable), and above it the store's layers — one
 * GeoJSON source per label or relationship type (`StoreLayers`) — then
 * the last query's results and the selection highlight. */

import * as maplibregl from "maplibre-gl";
import "maplibre-gl/dist/maplibre-gl.css";
// MapLibre 6 runs its tile work in a module worker it loads by URL; Vite
// bundles that worker (with what it imports) and hands the URL over.
import maplibreWorkerUrl from "maplibre-gl/dist/maplibre-gl-worker.mjs?worker&url";
import { FileSource, PMTiles, Protocol } from "pmtiles";
import { layers, namedFlavor } from "@protomaps/basemaps";
import { arcLayer, type DeckLayers } from "./deck";
import { scaleClass, scaleColor, scaleExpression, type Scale } from "./scale";

/** The pinned default basemap archive: Protomaps' v4 OpenStreetMap
 * build on Source Cooperative (CORS-open, range-request friendly —
 * `build.protomaps.com` archives ship no `access-control-allow-origin`
 * header, so the browser cannot read them). */
export const DEFAULT_BASEMAP_URL =
  "https://data.source.coop/protomaps/openstreetmap/v4.pmtiles";

/** The style source the basemap's vector tiles come from. */
const BASEMAP_SOURCE = "protomaps";

const GLYPHS = "https://cdn.protomaps.com/fonts/pbf/{fontstack}/{range}.pbf";

const ATTRIBUTION =
  '<a href="https://github.com/protomaps/basemaps">Protomaps</a> © ' +
  '<a href="https://osm.org/copyright">OpenStreetMap</a>';

// The pmtiles:// protocol: MapLibre hands every pmtiles:// URL to the
// protocol handler, which byte-serves the archive — remote ones over
// fetch, a picked local file through its FileSource.
maplibregl.setWorkerUrl(maplibreWorkerUrl);

const protocol = new Protocol();
maplibregl.addProtocol("pmtiles", protocol.tile);

/** The basemap flavors on offer (Protomaps' named flavors). */
export type Flavor = "dark" | "light" | "grayscale" | "white" | "black";
export const FLAVORS: Flavor[] = ["dark", "light", "grayscale", "white", "black"];

let flavor: Flavor = "dark";
/** The `pmtiles://` URL of the basemap in the style, or null on blank. */
let basemapUrl: string | null = null;

/** The Protomaps style's layers for a flavor — `lang` so the label
 * layers (roads, places, water) ship too — their ids prefixed `basemap-`
 * so they can be told apart from the app's own layers. */
function basemapLayers(f: Flavor) {
  return layers(BASEMAP_SOURCE, namedFlavor(f), { lang: "en" }).map((layer) => ({
    ...layer,
    id: `basemap-${layer.id}`,
  }));
}

/** Redraw the basemap in another flavor (a no-op on the blank background). */
export function setBasemapFlavor(map: maplibregl.Map, next: Flavor): void {
  flavor = next;
  if (basemapUrl) applyBasemap(map, basemapUrl);
}

/** The archive's magic number, as pmtiles' own header reader checks it. */
const PMTILES_MAGIC = 19792;

/** Probe a remote archive's header with one range request: a basemap
 * that cannot be reached never becomes the map's style. */
async function reachable(url: string): Promise<void> {
  const reply = await fetch(url, { headers: { range: "bytes=0-16383" } });
  if (!reply.ok && reply.status !== 206) {
    throw new Error(`HTTP ${reply.status}`);
  }
}

/** Swap the basemap for a remote pmtiles archive. Throws (after falling
 * back to the blank background) when the archive is unreachable. */
export async function setBasemapUrl(
  map: maplibregl.Map,
  raw: string,
): Promise<void> {
  const url = raw.startsWith("pmtiles://") ? raw.slice("pmtiles://".length) : raw;
  try {
    await reachable(url);
  } catch (e) {
    clearBasemap(map);
    throw new Error(`basemap ${url} unreachable: ${e instanceof Error ? e.message : e}`);
  }
  applyBasemap(map, `pmtiles://${url}`);
}

/** Swap the basemap for a picked local .pmtiles file. Throws (after
 * falling back to the blank background) when it is not an archive. */
export async function setBasemapFile(
  map: maplibregl.Map,
  file: File,
): Promise<void> {
  const magic = await file.slice(0, 2).arrayBuffer();
  if (new DataView(magic).getUint16(0, true) !== PMTILES_MAGIC) {
    clearBasemap(map);
    throw new Error(`basemap ${file.name} is not a PMTiles archive`);
  }
  protocol.add(new PMTiles(new FileSource(file)));
  applyBasemap(map, `pmtiles://${file.name}`);
}

/** Drop the basemap: the blank background is what remains. */
export function clearBasemap(map: maplibregl.Map): void {
  basemapUrl = null;
  removeBasemap(map);
}

function removeBasemap(map: maplibregl.Map): void {
  for (const layer of map.getStyle().layers) {
    if (layer.id.startsWith("basemap-") && map.getLayer(layer.id)) {
      map.removeLayer(layer.id);
    }
  }
  if (map.getSource(BASEMAP_SOURCE)) map.removeSource(BASEMAP_SOURCE);
}

/** Add the basemap source and its layers, beneath everything of the
 * app's own (the store anchor marks where those begin). */
function applyBasemap(map: maplibregl.Map, url: string): void {
  removeBasemap(map);
  basemapUrl = url;
  map.addSource(BASEMAP_SOURCE, {
    type: "vector",
    url,
    attribution: ATTRIBUTION,
  });
  const beforeId = map.getLayer(STORE_ANCHOR) ? STORE_ANCHOR : undefined;
  for (const layer of basemapLayers(flavor)) {
    map.addLayer(layer as maplibregl.LayerSpecification, beforeId);
  }
}

const EMPTY: GeoJSON.FeatureCollection = {
  type: "FeatureCollection",
  features: [],
};

// The style's layer order, bottom to top: background, basemap-*, the
// store anchor, the store's layers, the top anchor, the query results,
// the selection highlight, the sketch. The two anchors are empty layers
// that only mark a position to insert before.
const STORE_ANCHOR = "anchor-store";
export const TOP_ANCHOR = "anchor-top";
const RESULTS_SOURCE = "query-results";
const SELECTION_SOURCE = "selection";

/** The colour of query results on the map. */
export const RESULT_COLOR = "#ff922b";
const SELECTION_COLOR = "#ffffff";

export function createMap(container: HTMLElement): maplibregl.Map {
  const map = new maplibregl.Map({
    container,
    style: {
      version: 8,
      glyphs: GLYPHS,
      sources: {},
      layers: [
        {
          id: "background",
          type: "background",
          paint: { "background-color": "#0d1117" },
        },
      ],
    },
    center: [-122.677, 45.518],
    zoom: 13,
    // Room to look across the space-time cube.
    maxPitch: 80,
    attributionControl: { compact: true },
  });
  map.addControl(new maplibregl.NavigationControl(), "top-left");
  map.on("load", () => {
    map.addSource("anchors", { type: "geojson", data: EMPTY });
    for (const id of [STORE_ANCHOR, TOP_ANCHOR]) {
      map.addLayer({ id, type: "line", source: "anchors" });
    }
    // The basemap's own tile fetches may fail (an unreachable archive is
    // no fault of the app); the source stays in the style regardless.
    applyBasemap(map, `pmtiles://${DEFAULT_BASEMAP_URL}`);

    // The last query's results, above every store layer.
    map.addSource(RESULTS_SOURCE, { type: "geojson", data: EMPTY });
    map.addLayer({
      id: "results-fill",
      type: "fill",
      source: RESULTS_SOURCE,
      filter: ["==", ["geometry-type"], "Polygon"],
      paint: { "fill-color": RESULT_COLOR, "fill-opacity": 0.25 },
    });
    map.addLayer({
      id: "results-line",
      type: "line",
      source: RESULTS_SOURCE,
      filter: ["!=", ["geometry-type"], "Point"],
      paint: { "line-color": RESULT_COLOR, "line-width": 2.5 },
    });
    map.addLayer({
      id: "results-circle",
      type: "circle",
      source: RESULTS_SOURCE,
      filter: ["==", ["geometry-type"], "Point"],
      paint: {
        "circle-radius": 6,
        "circle-color": RESULT_COLOR,
        "circle-stroke-color": "#0d1117",
        "circle-stroke-width": 1.5,
      },
    });

    // The selection highlight: a ring for a point, a heavier outline for
    // a line or a polygon.
    map.addSource(SELECTION_SOURCE, { type: "geojson", data: EMPTY });
    map.addLayer({
      id: "features-selected-line",
      type: "line",
      source: SELECTION_SOURCE,
      filter: ["!=", ["geometry-type"], "Point"],
      paint: { "line-color": SELECTION_COLOR, "line-width": 4 },
    });
    map.addLayer({
      id: "features-selected-circle",
      type: "circle",
      source: SELECTION_SOURCE,
      filter: ["==", ["geometry-type"], "Point"],
      paint: {
        "circle-radius": 10,
        "circle-color": "rgba(0,0,0,0)",
        "circle-stroke-color": SELECTION_COLOR,
        "circle-stroke-width": 3,
      },
    });
  });
  return map;
}

function setSource(map: maplibregl.Map, id: string, fc: GeoJSON.FeatureCollection): void {
  (map.getSource(id) as maplibregl.GeoJSONSource | undefined)?.setData(fc);
}

/** Put a query result's geometry on the map (an empty collection clears it). */
export function setResults(map: maplibregl.Map, fc: GeoJSON.FeatureCollection): void {
  setSource(map, RESULTS_SOURCE, fc);
}

/** Highlight these features until the selection changes. */
export function setSelection(map: maplibregl.Map, features: GeoJSON.Feature[]): void {
  setSource(map, SELECTION_SOURCE, { type: "FeatureCollection", features });
}

/** The categorical colours layers take in turn (chosen to stay apart on
 * the dark basemap and from the orange of query results). */
export const LAYER_COLORS = [
  "#4dabf7",
  "#ffd43b",
  "#69db7c",
  "#f783ac",
  "#b197fc",
  "#3bc9db",
  "#ff8787",
  "#a9e34b",
  "#e599f7",
  "#63e6be",
];

/** One store layer on the map: a label's nodes or a relationship type. */
export interface MapLayer {
  /** `n:<label>` or `r:<type>`. */
  id: string;
  kind: "node" | "rel";
  name: string;
  color: string;
  visible: boolean;
  /** Features on the map (0 until the layer has been read). */
  count: number;
  /** Colour by a property, in place of the one colour. */
  scale?: Scale | null;
  /** Polygons stand up by this numeric property, times `factor` metres. */
  height?: { prop: string; factor: number } | null;
}

/** A feature hit under the pointer, with the store layer it belongs to. */
export interface Hit {
  layer: MapLayer;
  feature: GeoJSON.Feature;
}

/** The store's layers on the map: one GeoJSON source per layer, drawn
 * as a fill, a line and a circle layer by geometry kind, inserted beneath
 * the top anchor in the order added. A relationship drawn as the straight
 * line between its endpoints (it has no geometry of its own) goes to the
 * deck.gl overlay as an arc. */
export class StoreLayers {
  private layers = new Map<string, MapLayer>();
  private data = new Map<string, GeoJSON.FeatureCollection>();
  private deck: DeckLayers | null = null;

  constructor(private map: maplibregl.Map) {}

  /** Hand over the deck.gl overlay (it exists once the style has loaded). */
  attachDeck(deck: DeckLayers): void {
    this.deck = deck;
    for (const id of this.layers.keys()) this.syncArcs(id);
  }

  /** The straight (geometry-less) relationships of a layer. */
  private straight(id: string): GeoJSON.Feature[] {
    return this.features(id).filter((f) => f.properties?.straight === true);
  }

  private syncArcs(id: string): void {
    const layer = this.layers.get(id);
    if (!this.deck || !layer || layer.kind !== "rel") return;
    const arcs = this.straight(id);
    const scale = layer.scale;
    this.deck.set(
      `arcs:${id}`,
      arcs.length > 0
        ? arcLayer(
            `arcs:${id}`,
            arcs,
            layer.color,
            layer.visible,
            TOP_ANCHOR,
            this.muted ? 0.08 : 1,
            scale
              ? {
                  color: (f) => scaleColor(scale, f.properties?.[scale.prop]),
                  // A numeric scale also weights the arc: a flow map.
                  width: (f) =>
                    scale.kind === "numeric"
                      ? 1 + Math.max(0, scaleClass(scale, f.properties?.[scale.prop]))
                      : 1.5,
                  key: `${scale.prop}:${scale.colors.join()}:${scale.kind === "numeric" ? scale.breaks.join() : ""}`,
                }
              : undefined,
          )
        : null,
    );
  }

  private muted = false;

  /** Fade every store layer to a ghost (while the morph has the stage),
   * or bring them back. */
  setMuted(muted: boolean): void {
    if (muted === this.muted) return;
    this.muted = muted;
    const k = muted ? 0.15 : 1;
    for (const [id, layer] of this.layers) {
      const [fill, line, circle] = this.styleIds(id);
      if (this.map.getLayer(fill)) this.map.setPaintProperty(fill, "fill-opacity", 0.25 * k);
      if (this.map.getLayer(line)) {
        this.map.setPaintProperty(line, "line-opacity", (layer.kind === "rel" ? 0.7 : 0.9) * k);
      }
      if (this.map.getLayer(circle)) {
        this.map.setPaintProperty(circle, "circle-opacity", k);
        this.map.setPaintProperty(circle, "circle-stroke-opacity", k);
      }
      this.syncArcs(id);
    }
  }

  list(): MapLayer[] {
    return [...this.layers.values()];
  }

  get(id: string): MapLayer | undefined {
    return this.layers.get(id);
  }

  features(id: string): GeoJSON.Feature[] {
    return this.data.get(id)?.features ?? [];
  }

  private styleIds(id: string): string[] {
    return [`store:${id}:fill`, `store:${id}:line`, `store:${id}:circle`];
  }

  /** Add a layer, or replace its data and style. */
  set(layer: MapLayer, fc: GeoJSON.FeatureCollection): void {
    const { map } = this;
    const source = `store:${layer.id}`;
    layer.count = fc.features.length;
    this.layers.set(layer.id, layer);
    this.data.set(layer.id, fc);
    this.syncArcs(layer.id);
    const existing = map.getSource(source) as maplibregl.GeoJSONSource | undefined;
    if (existing) {
      existing.setData(fc);
      this.restyle(layer.id);
      return;
    }
    // The style layers are added below; apply any scale or height after.
    queueMicrotask(() => this.restyle(layer.id));
    map.addSource(source, { type: "geojson", data: fc });
    const visibility = layer.visible ? "visible" : "none";
    const [fill, line, circle] = this.styleIds(layer.id);
    if (layer.kind === "node") {
      map.addLayer(
        {
          id: fill,
          type: "fill",
          source,
          filter: ["==", ["geometry-type"], "Polygon"],
          layout: { visibility },
          paint: { "fill-color": layer.color, "fill-opacity": 0.25 },
        },
        TOP_ANCHOR,
      );
    }
    map.addLayer(
      {
        id: line,
        type: "line",
        source,
        // Straight relationships are arcs on the deck.gl overlay.
        filter: [
          "all",
          ["!=", ["geometry-type"], "Point"],
          ["!=", ["get", "straight"], true],
        ],
        layout: { visibility, "line-cap": "round", "line-join": "round" },
        paint: {
          "line-color": layer.color,
          "line-width": layer.kind === "rel" ? 1.5 : 1.25,
          "line-opacity": layer.kind === "rel" ? 0.7 : 0.9,
        },
      },
      TOP_ANCHOR,
    );
    if (layer.kind === "node") {
      map.addLayer(
        {
          id: circle,
          type: "circle",
          source,
          filter: ["==", ["geometry-type"], "Point"],
          layout: { visibility },
          paint: {
            "circle-radius": ["interpolate", ["linear"], ["zoom"], 10, 2, 16, 5],
            "circle-color": layer.color,
            "circle-stroke-color": "#0d1117",
            "circle-stroke-width": 1,
          },
        },
        TOP_ANCHOR,
      );
    }
  }

  private restyle(id: string): void {
    const layer = this.layers.get(id);
    if (!layer) return;
    const { map } = this;
    const [fill, line, circle] = this.styleIds(id);
    const extrude = `store:${id}:extrude`;
    const visibility = layer.visible ? "visible" : "none";
    const color = layer.scale ? scaleExpression(layer.scale) : layer.color;
    // Polygons standing up replace their flat fill.
    if (layer.kind === "node" && layer.height) {
      if (!map.getLayer(extrude)) {
        map.addLayer(
          {
            id: extrude,
            type: "fill-extrusion",
            source: `store:${id}`,
            filter: ["==", ["geometry-type"], "Polygon"],
            paint: { "fill-extrusion-opacity": 0.85 },
          },
          TOP_ANCHOR,
        );
      }
      map.setPaintProperty(extrude, "fill-extrusion-color", color);
      map.setPaintProperty(extrude, "fill-extrusion-height", [
        "*",
        layer.height.factor,
        ["to-number", ["get", layer.height.prop], 0],
      ]);
      map.setLayoutProperty(extrude, "visibility", visibility);
    } else if (map.getLayer(extrude)) {
      map.removeLayer(extrude);
    }
    for (const styleId of [fill, line, circle]) {
      if (map.getLayer(styleId)) {
        const flat = styleId === fill && layer.height ? "none" : visibility;
        map.setLayoutProperty(styleId, "visibility", flat);
      }
    }
    if (map.getLayer(fill)) map.setPaintProperty(fill, "fill-color", color);
    if (map.getLayer(line)) map.setPaintProperty(line, "line-color", color);
    if (map.getLayer(circle)) map.setPaintProperty(circle, "circle-color", color);
    this.syncArcs(id);
  }

  /** Colour a layer by a property (null: its one colour) and, for
   * polygons, stand them up by another (null: flat). */
  setStyle(
    id: string,
    style: { scale?: Scale | null; height?: { prop: string; factor: number } | null },
  ): void {
    const layer = this.layers.get(id);
    if (!layer) return;
    if ("scale" in style) layer.scale = style.scale;
    if ("height" in style) layer.height = style.height;
    this.restyle(id);
  }

  setVisible(id: string, visible: boolean): void {
    const layer = this.layers.get(id);
    if (!layer) return;
    layer.visible = visible;
    this.restyle(id);
  }

  setColor(id: string, color: string): void {
    const layer = this.layers.get(id);
    if (!layer) return;
    layer.color = color;
    this.restyle(id);
  }

  /** Drop every layer (a store switch). */
  clear(): void {
    for (const id of this.layers.keys()) {
      for (const styleId of [...this.styleIds(id), `store:${id}:extrude`]) {
        if (this.map.getLayer(styleId)) this.map.removeLayer(styleId);
      }
      if (this.map.getSource(`store:${id}`)) this.map.removeSource(`store:${id}`);
    }
    this.layers.clear();
    this.data.clear();
    this.deck?.clear("arcs:");
  }

  private renderedIds(): string[] {
    const ids: string[] = [];
    for (const id of this.layers.keys()) {
      for (const styleId of this.styleIds(id)) {
        if (this.map.getLayer(styleId)) ids.push(styleId);
      }
    }
    return ids;
  }

  /** The top store feature under a pixel point, or null over bare map:
   * an arc on the deck.gl overlay first, then MapLibre's own layers. */
  featureAt(point: maplibregl.Point): Hit | null {
    const picked = this.deck?.pick(point.x, point.y);
    if (picked?.object && picked.layer?.id.startsWith("arcs:")) {
      const layer = this.layers.get(picked.layer.id.slice("arcs:".length));
      if (layer) return { layer, feature: picked.object as GeoJSON.Feature };
    }
    const layers = this.renderedIds();
    if (layers.length === 0) return null;
    const hits = this.map.queryRenderedFeatures(point, { layers });
    if (hits.length === 0) return null;
    const id = hits[0].layer.id.split(":").slice(1, -1).join(":");
    const layer = this.layers.get(id);
    return layer ? { layer, feature: hits[0] } : null;
  }

  /** How many store features are drawn in the viewport right now. */
  renderedCount(): number {
    const layers = this.renderedIds();
    return layers.length === 0 ? 0 : this.map.queryRenderedFeatures({ layers }).length;
  }

  /** Every loaded, visible feature (the first fit after a load). */
  visibleFeatures(): GeoJSON.Feature[] {
    const out: GeoJSON.Feature[] = [];
    for (const layer of this.layers.values()) {
      if (layer.visible) out.push(...this.features(layer.id));
    }
    return out;
  }
}

/** Fit the map to the features' bounding box. */
export function fitToFeatures(map: maplibregl.Map, features: GeoJSON.Feature[]): void {
  const bounds = new maplibregl.LngLatBounds();
  const visit = (coords: unknown): void => {
    if (Array.isArray(coords) && coords.length >= 2 && typeof coords[0] === "number") {
      bounds.extend(coords as [number, number]);
    } else if (Array.isArray(coords)) {
      coords.forEach(visit);
    }
  };
  for (const f of features) {
    if (f.geometry && "coordinates" in f.geometry) visit(f.geometry.coordinates);
  }
  if (!bounds.isEmpty()) {
    map.fitBounds(bounds, { padding: 60, maxZoom: 16, duration: 0 });
  }
}
