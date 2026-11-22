/// The dedicated worker: one `@relate/relate-wasm` OPFS store per registry
/// dataset (`opfs://showcase-<id>` — OPFS needs a dedicated worker), the
/// replay loader and ad-hoc queries. One request/response message protocol,
/// dispatched by `op`; replay progress travels as `{type: "progress", …}`
/// events alongside the responses.

import relateInit, { RelateDb } from "@relate/relate-wasm";
import relateWasmUrl from "@relate/relate-wasm/relate_bg.wasm?url";

export interface Request {
  id: number;
  op: "open" | "replay" | "query";
  store?: string;
  script?: string;
  cypher?: string;
}

/** One relate-wasm wire envelope (see the @relate/relate-wasm README). */
export interface Envelope {
  columns: string[];
  rows: Array<Record<string, unknown>>;
  stats: Record<string, number>;
  error: string | null;
}

/** Statements per `executeScript` call during replay: chunking is what makes
 * load progress reportable. */
const REPLAY_CHUNK = 25;

const ctx = self as unknown as DedicatedWorkerGlobalScope;

let wasmInit: Promise<unknown> | null = null;
const stores = new Map<string, RelateDb>();
let current: string | null = null;

function wasm(): Promise<unknown> {
  if (!wasmInit) wasmInit = relateInit(relateWasmUrl);
  return wasmInit;
}

function run(db: RelateDb, cypher: string): Envelope {
  return JSON.parse(db.execute(cypher, null)) as Envelope;
}

/** Open (and select) a store's OPFS database; report whether a previous
 * session's replay already persisted data in it. */
async function open(store: string): Promise<{ loaded: boolean; nodes: number }> {
  await wasm();
  let db = stores.get(store);
  if (!db) {
    db = await RelateDb.open(`opfs://showcase-${store}`);
    stores.set(store, db);
  }
  current = store;
  const env = run(db, "MATCH (n) RETURN count(n) AS n");
  if (env.error) throw new Error(env.error);
  const nodes = Number(env.rows[0]?.n ?? 0);
  return { loaded: nodes > 0, nodes };
}

/** Replay a dumped `.cypher` script (one statement per line, `//` header
 * comments, `;`-terminated — examples/tools/dump_replay.py's format) into the
 * store's OPFS database, chunk by chunk through `executeScript`. */
function replay(store: string, script: string): { nodes: number; statements: number } {
  const db = stores.get(store);
  if (!db || current !== store) throw new Error(`store '${store}' is not open`);
  const statements = script
    .split("\n")
    .map((line) => line.trim())
    .filter((line) => line !== "" && !line.startsWith("//"));
  let done = 0;
  for (let i = 0; i < statements.length; i += REPLAY_CHUNK) {
    const chunk = statements.slice(i, i + REPLAY_CHUNK).join("\n");
    // executeScript stops after the first error, returning one envelope per
    // statement it ran — so an envelope carrying an error is always last.
    for (const wire of db.executeScript(chunk, null)) {
      const env = JSON.parse(wire) as Envelope;
      if (env.error) {
        throw new Error(`replay statement ${done + 1} failed: ${env.error}`);
      }
      done += 1;
    }
    ctx.postMessage({ type: "progress", store, done, total: statements.length });
  }
  const count = run(db, "MATCH (n) RETURN count(n) AS n");
  return { nodes: Number(count.rows[0]?.n ?? 0), statements: done };
}

/** Run one ad-hoc query against the selected store, timed. */
function query(cypher: string): { envelope: Envelope; elapsedMs: number } {
  const db = current !== null ? stores.get(current) : undefined;
  if (!db) throw new Error("no store is open");
  const started = performance.now();
  const envelope = run(db, cypher);
  return { envelope, elapsedMs: performance.now() - started };
}

ctx.onmessage = async (ev: MessageEvent<Request>) => {
  const m = ev.data;
  try {
    let result: unknown;
    switch (m.op) {
      case "open":
        result = await open(m.store!);
        break;
      case "replay":
        result = replay(m.store!, m.script!);
        break;
      case "query":
        result = query(m.cypher!);
        break;
      default:
        throw new Error(`unknown op '${m.op}'`);
    }
    ctx.postMessage({ id: m.id, ok: true, result });
  } catch (e) {
    ctx.postMessage({
      id: m.id,
      ok: false,
      error: e instanceof Error ? e.message : String(e),
    });
  }
};
