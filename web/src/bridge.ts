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

  importFile(
    format: string,
    bytes: Uint8Array,
    sidecars: [string, Uint8Array][] | undefined,
    name: string,
  ): Promise<RunSummary> {
    return this.call("import", { format, bytes, sidecars, name });
  }

  /** The exported document text (geojson FeatureCollection, geojsonl or CSV). */
  exportStore(optsJson: string): Promise<string> {
    return this.call<string>("export", { optsJson });
  }

  query(cypher: string): Promise<Envelope> {
    return this.call<Envelope>("query", { query: cypher });
  }
}
