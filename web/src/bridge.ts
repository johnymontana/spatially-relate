/** Page-side client for the worker in worker.ts: one promise per op. */

/** The wire envelope `RelateDb.execute` returns (see @relate/relate-wasm). */
export interface Envelope {
  columns: string[];
  rows: Array<Record<string, unknown>>;
  stats: Record<string, number>;
  error: string | null;
}

/** A run summary as `importFile` returns it (the GeoImportRun record). */
export interface RunSummary {
  status: string;
  package?: string;
  starters?: unknown;
  [key: string]: unknown;
}

interface Pending {
  resolve: (value: unknown) => void;
  reject: (error: Error) => void;
}

export class Bridge {
  private worker: Worker;
  private nextId = 1;
  private pending = new Map<number, Pending>();

  constructor() {
    this.worker = new Worker(new URL("./worker.ts", import.meta.url), {
      type: "module",
    });
    this.worker.onmessage = (ev) => {
      const { id, ok, result, error } = ev.data;
      const p = this.pending.get(id);
      if (!p) return;
      this.pending.delete(id);
      if (ok) p.resolve(result);
      else p.reject(new Error(error));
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

  /** Resolves once the worker has both wasm modules up and the OPFS store open. */
  ready(): Promise<string> {
    return this.call<string>("ping");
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

  importFile(
    format: string,
    bytes: Uint8Array,
    sidecars: [string, Uint8Array][] | undefined,
    name: string,
  ): Promise<RunSummary> {
    return this.call("import", { format, bytes, sidecars, name });
  }

  /** Remote Overture import: a feature theme over the drawn area (a bbox
   * or polygon string, one of the two required) or `latest`/a release id. */
  importOverture(
    theme: string,
    release: string,
    bbox: string | undefined,
    polygon: string | undefined,
    optsJson: string | undefined,
  ): Promise<RunSummary> {
    return this.call("overture", { theme, release, bbox, polygon, optsJson });
  }

  /** Remote import of a http(s):// GeoParquet or GeoJSON URL (geo-import's
   * pipeline; optsJson its flags, e.g. a bbox or allow-full-remote). */
  importUrl(url: string, optsJson: string | undefined): Promise<RunSummary> {
    return this.call("url", { url, optsJson });
  }

  /** The exported document text (geojson FeatureCollection, geojsonl or CSV). */
  exportStore(optsJson: string): Promise<string> {
    return this.call<string>("export", { optsJson });
  }

  query(cypher: string): Promise<Envelope> {
    return this.call<Envelope>("query", { query: cypher });
  }
}
