/** Page-side client for the worker in worker.ts: one promise per op, plus a
 * progress callback for the replay loader's `{type: "progress"}` events. */

import type { Envelope } from "./worker";

export type { Envelope };

export interface OpenResult {
  /** True when the OPFS store already holds data (no replay needed). */
  loaded: boolean;
  nodes: number;
}

export interface ReplayResult {
  nodes: number;
  statements: number;
}

export interface QueryResult {
  envelope: Envelope;
  elapsedMs: number;
}

interface Pending {
  resolve: (value: unknown) => void;
  reject: (error: Error) => void;
}

export class StoreClient {
  /** Called on each replayed chunk: `done` of `total` statements. */
  onProgress: ((store: string, done: number, total: number) => void) | null =
    null;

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
        this.onProgress?.(m.store, m.done, m.total);
        return;
      }
      const { id, ok, result, error } = m;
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

  /** Open (and select) a store's OPFS database. */
  open(store: string): Promise<OpenResult> {
    return this.call("open", { store });
  }

  /** Replay the store's `.cypher` script (fetched by the page) into it. */
  replay(store: string, script: string): Promise<ReplayResult> {
    return this.call("replay", { store, script });
  }

  /** Run one Cypher statement against the selected store. */
  query(cypher: string): Promise<QueryResult> {
    return this.call("query", { cypher });
  }
}
