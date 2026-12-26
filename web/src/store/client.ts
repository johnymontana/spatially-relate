/** Page-side client for the worker in worker.ts: one promise per op, plus
 * a progress callback for the pack loader's `{type: "progress"}` events. */

import type { Placement } from "../frames";
import type { Envelope } from "./worker";
import type { LayerRead } from "./layers";
import type { PackPart } from "./pack";

export type { Envelope, LayerRead };

export interface OpenResult {
  /** True when the OPFS store already holds data (no replay needed). */
  loaded: boolean;
  nodes: number;
  /** How long the engine took to open the OPFS database. */
  openMs: number;
}

export interface LoadResult {
  /** Nodes in the store after the load. */
  nodes: number;
  /** The parts that actually loaded (the rest were there already). */
  loaded: string[];
  relationships: number;
}

export interface QueryResult {
  envelope: Envelope;
  elapsedMs: number;
  scope?: string;
}

/** What a store can put on the map. */
export interface StoreLayers {
  nodes: Array<{ label: string; count: number }>;
  rels: Array<{ type: string; count: number; withGeom: number }>;
}

/** A run summary as the bridge returns it (the GeoImportRun record). */
export interface RunSummary {
  status: string;
  tool?: string;
  message?: string;
  starters?: string[];
  details?: Record<string, unknown>;
  /** A `no-write` route's `--out` document. */
  out?: GeoJSON.FeatureCollection;
  [key: string]: unknown;
}

/** One trip of the timetable: where it calls, in order, and when it
 * leaves each stop (seconds since the service day's midnight). */
export interface Trip {
  key: string;
  route: string;
  path: Array<[number, number]>;
  times: number[];
  stops: string[];
}

export interface Timetable {
  trips: Trip[];
  /** Located calls on drawable trips, before inserting dwell timestamps. */
  calls: number;
  /** Where each stop the timetable calls at is, and its name. */
  places: Record<string, { at: [number, number]; name: string }>;
  /** Walkable interchanges: `[from, to, seconds]`. */
  transfers: Array<[string, string, number]>;
  /** The first and the last departure in it. */
  first: number;
  last: number;
}

/** The in-memory network a routing tool reads once (bridge `Router`). */
export interface NetworkInfo {
  diagnostics: { turnRestrictions: string; coverage: string; snap: { maxM: number } };
  nodes: number;
  arcs: number;
  components: number;
  profile: string;
  weight: string;
  unit: string;
  /** The local frame the network is in (null: WGS 84). Positions still
   * cross the client in map coordinates. */
  frame: string | null;
  loadMs: number;
}

/** What the in-memory network looks like with some streets closed. */
export interface WhatIf {
  /** The closed streets: their junction keys and their lines. */
  closed: Array<{ from: string; to: string; line: Array<[number, number]> }>;
  components: number;
  componentsBefore: number;
  /** Junctions that were part of the main network and no longer are. */
  cutOff: number;
  /** Their positions, as flat `[lon, lat, …]`. */
  cutOffAt: number[];
}

/** The local frames of the open store and where each is drawn. */
export interface StoreFrames {
  frames: Placement[];
  /** Whether the store also holds located features that are in no frame. */
  wgs84: boolean;
}

/** Reachability from one point, computed in memory. */
export interface Reach {
  origin: { key: string; at: [number, number]; snapM: number };
  /** One polygon per band, ascending. */
  bands: GeoJSON.FeatureCollection;
  /** Every junction reached, as flat `[lon, lat, cost, …]`. */
  reached: number[];
}

interface Pending {
  resolve: (value: unknown) => void;
  reject: (error: Error) => void;
}

export class StoreClient {
  /** Called as pack parts load: `done` of `total` rows, in `part`. */
  onProgress: ((part: string, done: number, total: number, store: string) => void) | null = null;

  private worker: Worker;
  private nextId = 1;
  private pending = new Map<number, Pending>();

  constructor() {
    this.worker = new Worker(new URL("./worker.ts", import.meta.url), {
      type: "module",
    });
    this.worker.onmessage = (ev) => {
      const m = ev.data;
      if (m.type === "progress") {
        this.onProgress?.(m.part, m.done, m.total, m.store);
        return;
      }
      const p = this.pending.get(m.id);
      if (!p) return;
      this.pending.delete(m.id);
      if (m.ok) p.resolve(m.result);
      else p.reject(new Error(m.error));
    };
  }

  private call<T>(op: string, msg: Record<string, unknown> = {}): Promise<T> {
    const id = this.nextId++;
    return new Promise<T>((resolve, reject) => {
      this.pending.set(id, {
        resolve: resolve as (value: unknown) => void,
        reject,
      });
      this.worker.postMessage({ id, op, ...msg });
    });
  }

  /** Terminate the worker — its OPFS handles go with it — and reject
   * every pending call (the take-over path's release). */
  terminate(): void {
    this.worker.terminate();
    for (const p of this.pending.values()) {
      p.reject(new Error("store lost: the worker was terminated"));
    }
    this.pending.clear();
  }

  /** Open (and select) a store's OPFS database. */
  open(store: string): Promise<OpenResult> {
    return this.call("open", { store });
  }

  /** Load pack parts (nodes first) from the pack directory at `base`
   * into the store, skipping what it already holds. */
  loadParts(store: string, base: string, parts: PackPart[]): Promise<LoadResult> {
    return this.call("load-parts", { store, base, parts });
  }

  /** Clear a sample only if the same sample is still open. */
  reset(store: string): Promise<void> {
    return this.call("reset", {store});
  }

  /** Run one Cypher statement against the selected store. */
  query(cypher: string, params?: Record<string, unknown>, readOnly = false): Promise<QueryResult> {
    return this.call("query", { cypher, params, readOnly });
  }

  /** The same, as rows; an engine error rejects. */
  async rows(
    cypher: string,
    params?: Record<string, unknown>,
  ): Promise<Array<Record<string, unknown>>> {
    const { envelope } = await this.query(cypher, params);
    if (envelope.error) throw new Error(envelope.error);
    return envelope.rows;
  }

  layers(): Promise<StoreLayers> {
    return this.call("layers");
  }

  /** The store's local frames, each with its place on the map. */
  frames(): Promise<StoreFrames> {
    return this.call("frames");
  }

  /** The stored timetable, one polyline per trip. */
  trips(): Promise<Timetable> {
    return this.call("trips");
  }

  nodeLayer(label: string): Promise<LayerRead> {
    return this.call("node-layer", { label });
  }

  relLayer(type: string): Promise<LayerRead> {
    return this.call("rel-layer", { type });
  }

  /** Only read the GeoPackage catalog so the user can pick a layer. */
  geoPackageLayers(bytes: Uint8Array): Promise<{ name: string; label: string }[]> {
    return this.call("gpkg-layers", { bytes });
  }

  importFile(
    format: string,
    bytes: Uint8Array,
    sidecars: [string, Uint8Array][] | undefined,
    name: string,
    optsJson?: string,
  ): Promise<RunSummary> {
    return this.call("import", { format, bytes, sidecars, name, optsJson });
  }

  /** Remote Overture import: a feature theme over the drawn area (a bbox
   * or polygon string, one of the two required) for `latest` or a release id. */
  importOverture(
    theme: string,
    release: string,
    bbox: string | undefined,
    polygon: string | undefined,
    optsJson?: string,
  ): Promise<RunSummary> {
    return this.call("overture", { theme, release, bbox, polygon, optsJson });
  }

  /** Remote import of a http(s):// GeoParquet or GeoJSON URL. */
  importUrl(url: string, optsJson?: string): Promise<RunSummary> {
    return this.call("url", { url, optsJson });
  }

  /** The exported document text (GeoJSON, newline GeoJSON or CSV). */
  exportStore(optsJson: string): Promise<string> {
    return this.call("export", { optsJson });
  }

  /** `geo-enrich` over the store; `opts` are the package's flags. */
  enrich(opts: Record<string, unknown>): Promise<RunSummary> {
    return this.call("enrich", { optsJson: JSON.stringify(opts) });
  }

  /** `geo-route` over the store; a `no-write` run returns its geometry
   * as the summary's `out`. */
  route(opts: Record<string, unknown>, pairsCsv?: string): Promise<RunSummary> {
    return this.call("route", { optsJson: JSON.stringify(opts), pairsCsv });
  }

  /** Read the store's street network into memory for the tools below
   * (`geo-route`'s network flags: profile, weight, edge-type, …). */
  loadNetwork(opts: Record<string, unknown>): Promise<NetworkInfo> {
    return this.call("router-load", { optsJson: JSON.stringify(opts) });
  }

  /** Reachability bands around a point, from the loaded network. */
  isochrone(lon: number, lat: number, limits: number[]): Promise<Reach> {
    return this.call("router-isochrone", { lon, lat, limits });
  }

  /** The cheapest path between two points (null when unreachable). */
  path(from: [number, number], to: [number, number]): Promise<GeoJSON.Feature | null> {
    return this.call("router-path", { from, to });
  }

  /** What if: close the street nearest a point in the network in memory
   * (both directions). Nothing is written to the store. */
  closeStreet(lon: number, lat: number): Promise<WhatIf> {
    return this.call("router-close", { lon, lat });
  }

  /** Reopen every closed street. */
  reopenStreets(): Promise<WhatIf> {
    return this.call("router-reopen");
  }

  /** `geo-describe`: what the store holds, in the summary's `details`. */
  describe(opts: Record<string, unknown> = {}): Promise<RunSummary> {
    return this.call("describe", { optsJson: JSON.stringify(opts) });
  }
}
