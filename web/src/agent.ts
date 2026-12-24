/** The Ask tab: a question answered by a language model that runs in
 * this tab, using the open store through a handful of typed tools.
 *
 * Nothing leaves the browser: the model's weights are downloaded once
 * (WebLLM, WebGPU) and inference is local, so there is no API key and no
 * server (ADR 0018). A model small enough for that is weak at geometry
 * and fair at following a schema — which is the point of the store: the
 * spatial work was done when the graph was built, so the model's job is
 * to pick the relationship to follow.
 *
 * The model never calls a tool directly. Each turn it must emit one JSON
 * action that matches `ACTION_SCHEMA` (the decoder is constrained to it);
 * the loop runs the action and hands back what happened. Every step is
 * shown with its Cypher and its timing, and draws on the map. */

import type { Envelope } from "./store/client";

export interface Message {
  role: "system" | "user" | "assistant";
  content: string;
}

/** A model that completes a conversation with JSON matching a schema. */
export interface ChatModel {
  readonly name: string;
  complete(messages: Message[], schema: object): Promise<string>;
}

const thought = { type: "string" };
const variant = (tool: string, fields: Record<string, object>): object => ({
  type: "object",
  properties: { thought, tool: { const: tool }, ...fields },
  required: ["thought", "tool", ...Object.keys(fields)],
});

/** One action per turn: one of five shapes, each with the fields its
 * tool needs marked required, so the constrained decoder cannot emit a
 * `cypher` action without a query. */
export const ACTION_SCHEMA = {
  anyOf: [
    variant("cypher", { query: { type: "string" } }),
    variant("show_layer", { layer: { type: "string" } }),
    variant("fly_to", { lon: { type: "number" }, lat: { type: "number" }, zoom: { type: "number" } }),
    variant("reach", {
      lon: { type: "number" },
      lat: { type: "number" },
      minutes: { type: "array", items: { type: "number" } },
    }),
    variant("answer", { text: { type: "string" } }),
  ],
};

export interface Action {
  thought?: string;
  tool: "cypher" | "show_layer" | "fly_to" | "reach" | "answer";
  query?: string;
  layer?: string;
  lon?: number;
  lat?: number;
  zoom?: number;
  minutes?: number[];
  text?: string;
}

/** What the agent can see and do in the page. */
export interface AgentContext {
  /** The store's schema, as text for the prompt. */
  schema: () => Promise<string>;
  /** Run a read statement (loading the pack parts it names). */
  query: (cypher: string) => Promise<{ envelope: Envelope; elapsedMs: number }>;
  /** Put a result on the map and in the console table. */
  draw: (cypher: string, envelope: Envelope, elapsedMs: number) => void;
  /** Switch a layer on by label or relationship type; false if unknown. */
  showLayer: (name: string) => Promise<boolean>;
  flyTo: (lon: number, lat: number, zoom: number) => void;
  /** Walking reach around a point, in minutes. Returns a one-line result. */
  reach: (lon: number, lat: number, minutes: number[]) => Promise<string>;
}

/** One step of a run, as the transcript shows it. */
export interface Step {
  action: Action;
  /** What the tool returned to the model. */
  observation: string;
  ms: number;
  ok: boolean;
}

const MAX_STEPS = 6;
const MAX_ROWS = 20;
const MAX_CELL = 160;

/** A statement the `cypher` tool will run: reads only. The check is on
 * the statement with its strings and comments removed, so a keyword in a
 * literal is not a refusal and a write hidden in one is not a pass. */
export function isReadOnly(cypher: string): boolean {
  const bare = cypher
    .replace(/\/\/[^\n]*/g, " ")
    .replace(/\/\*[\s\S]*?\*\//g, " ")
    .replace(/'(?:[^'\\]|\\.)*'|"(?:[^"\\]|\\.)*"/g, "''");
  return !/\b(CREATE|MERGE|SET|DELETE|DETACH|REMOVE|DROP|APPLY|LOAD|FOREACH|ALTER|GRANT|DENY|REVOKE)\b/i.test(
    bare,
  );
}

function cell(value: unknown): unknown {
  if (value === null || typeof value !== "object") return value;
  const v = value as Record<string, unknown>;
  // A node: its label, key and name are what a model can use.
  if (v.kind === "node" && v.properties) {
    const p = v.properties as Record<string, unknown>;
    return { label: (v.labels as string[])?.[0], key: p.key, name: p.name };
  }
  if (typeof v.longitude === "number") return [v.longitude, v.latitude];
  const text = JSON.stringify(value);
  return text.length > MAX_CELL ? `${text.slice(0, MAX_CELL)}…` : value;
}

/** A result as the model reads it: a few rows, long values cut. */
export function summarize(envelope: Envelope): string {
  if (envelope.error) return `error: ${envelope.error}`;
  const rows = envelope.rows.slice(0, MAX_ROWS).map((row) => {
    const out: Record<string, unknown> = {};
    for (const [k, v] of Object.entries(row)) {
      const c = cell(v);
      out[k] = typeof c === "string" && c.length > MAX_CELL ? `${c.slice(0, MAX_CELL)}…` : c;
    }
    return out;
  });
  const more =
    envelope.rows.length > MAX_ROWS ? ` (first ${MAX_ROWS} of ${envelope.rows.length} rows)` : "";
  return `${envelope.rows.length} rows${more}: ${JSON.stringify(rows)}`;
}

function systemPrompt(schema: string): string {
  return [
    "You answer questions about a spatial knowledge graph stored in a Cypher database.",
    "Each turn, reply with ONE JSON object: a short `thought`, a `tool`, and that tool's fields.",
    "",
    "Tools:",
    '- cypher: run a read-only Cypher query. Field: `query`. Results with nodes are drawn on the map.',
    '- show_layer: show a label or relationship type on the map. Field: `layer`.',
    "- fly_to: move the map. Fields: `lon`, `lat`, `zoom`.",
    "- reach: draw how far a walk gets from a point. Fields: `lon`, `lat`, `minutes` (a list).",
    "- answer: finish. Field: `text`, the answer in plain words, with the numbers you found.",
    "",
    "Rules for Cypher:",
    "- Use only the labels, relationship types and properties in the schema below.",
    "- Spatial questions are already relationships: follow them (for example IN_WALKSHED or",
    "  WITHIN) instead of computing geometry. `n.loc` is a point; `point.distance(a.loc, b.loc)`",
    "  is metres.",
    "- Return counts and names, not whole geometries. Add LIMIT to lists. Return a node (RETURN n)",
    "  when it should be drawn.",
    "- If a query errors or returns nothing, fix it and try once more. Then answer with what you have.",
    "",
    "Example. Question: how many places are there of each category?",
    '{"thought": "count Place nodes by category", "tool": "cypher", "query": "MATCH (p:Place) RETURN p.category AS category, count(*) AS places ORDER BY places DESC LIMIT 10"}',
    "Result: 3 rows: [{\"category\":\"cafe\",\"places\":4}, …]",
    '{"thought": "I have the counts", "tool": "answer", "text": "There are 4 cafes, …"}',
    "",
    "Schema:",
    schema,
  ].join("\n");
}

export class Agent {
  private schemaLines: string[] = [];

  constructor(private ctx: AgentContext) {}

  /** Answer a question: ask the model for an action, run it, tell it what
   * happened, and repeat until it answers (or runs out of steps). `onStep`
   * sees each step as it lands. */
  async ask(model: ChatModel, question: string, onStep: (step: Step) => void): Promise<string> {
    const schema = await this.ctx.schema();
    this.schemaLines = schema.split("\n");
    const messages: Message[] = [
      { role: "system", content: systemPrompt(schema) },
      { role: "user", content: question },
    ];
    for (let i = 0; i < MAX_STEPS; i++) {
      const raw = await model.complete(messages, ACTION_SCHEMA);
      let action: Action;
      try {
        action = JSON.parse(raw) as Action;
      } catch {
        messages.push({ role: "assistant", content: raw });
        messages.push({ role: "user", content: "That was not one JSON object. Reply with one." });
        continue;
      }
      if (action.tool === "answer") {
        const text = action.text?.trim() || "I could not find an answer in this store.";
        onStep({ action, observation: text, ms: 0, ok: true });
        return text;
      }
      const started = performance.now();
      let { observation, ok } = await this.run(action);
      // A model that repeats itself is told so, once per repeat.
      const said = JSON.stringify(action);
      if (messages.some((m) => m.role === "assistant" && m.content === said)) {
        observation += " You already tried exactly this. Do something different, or answer.";
        ok = false;
      }
      onStep({ action, observation, ms: performance.now() - started, ok });
      messages.push({ role: "assistant", content: JSON.stringify(action) });
      messages.push({ role: "user", content: `Result: ${observation}` });
    }
    const text = "I ran out of steps before reaching an answer. The steps above show what I found.";
    onStep({ action: { tool: "answer", text }, observation: text, ms: 0, ok: false });
    return text;
  }

  private async run(action: Action): Promise<{ observation: string; ok: boolean }> {
    try {
      switch (action.tool) {
        case "cypher": {
          const query = action.query?.trim();
          if (!query) return { observation: "error: the cypher tool needs `query`", ok: false };
          if (!isReadOnly(query)) {
            return {
              observation: "error: this tool only reads. Use MATCH … RETURN; no CREATE, MERGE, SET or DELETE.",
              ok: false,
            };
          }
          const { envelope, elapsedMs } = await this.ctx.query(query);
          this.ctx.draw(query, envelope, elapsedMs);
          let observation = summarize(envelope);
          // Nothing came back (or it failed): show the model how the
          // schema writes the names it used. A reversed relationship or a
          // property that does not exist is the usual cause.
          if (envelope.error || envelope.rows.length === 0) {
            const names = [...query.matchAll(/:\s*`?([A-Za-z_][A-Za-z0-9_]*)/g)].map((m) => m[1]);
            const lines = this.schemaLines.filter((line) =>
              names.some((n) => new RegExp(`:${n}\\b`).test(line)),
            );
            if (lines.length > 0) {
              observation +=
                " Check the direction of each relationship and the property names against the schema: " +
                lines.slice(0, 6).join(" | ");
            }
          }
          return { observation, ok: !envelope.error };
        }
        case "show_layer": {
          const shown = action.layer ? await this.ctx.showLayer(action.layer) : false;
          return shown
            ? { observation: `the ${action.layer} layer is on the map`, ok: true }
            : { observation: `error: there is no layer '${action.layer}'`, ok: false };
        }
        case "fly_to": {
          if (typeof action.lon !== "number" || typeof action.lat !== "number") {
            return { observation: "error: fly_to needs `lon` and `lat`", ok: false };
          }
          this.ctx.flyTo(action.lon, action.lat, action.zoom ?? 14);
          return { observation: "the map moved", ok: true };
        }
        case "reach": {
          if (typeof action.lon !== "number" || typeof action.lat !== "number") {
            return { observation: "error: reach needs `lon` and `lat`", ok: false };
          }
          const minutes = (action.minutes ?? [5, 10, 15]).filter((m) => m > 0).slice(0, 5);
          return { observation: await this.ctx.reach(action.lon, action.lat, minutes), ok: true };
        }
        default:
          return { observation: `error: unknown tool '${String(action.tool)}'`, ok: false };
      }
    } catch (e) {
      return { observation: `error: ${e instanceof Error ? e.message : String(e)}`, ok: false };
    }
  }
}

/** The models offered, best first: small instruction-tuned ones that run
 * in a browser tab and follow a JSON schema. Matched against WebLLM's own
 * list, so an id it no longer ships is simply not offered. */
const PREFERRED = [
  /^Hermes-3-Llama-3\.2-3B-q4f16_1-MLC$/,
  /^Llama-3\.2-3B-Instruct-q4f16_1-MLC$/,
  /^Qwen[\d.]+-[\d.]+B-Instruct-q4f16_1-MLC$/,
  /^Phi-3\.5-mini-instruct-q4f16_1-MLC$/,
  /^SmolLM3-3B-q4f16_1-MLC$/,
  /^Llama-3\.2-1B-Instruct-q4f16_1-MLC$/,
];

export interface ModelChoice {
  id: string;
  /** Roughly what it needs of the GPU, in MB. */
  vramMB: number | null;
}

/** The WebLLM models this tab offers (loads the library on first call). */
export async function modelChoices(): Promise<ModelChoice[]> {
  const webllm = await import("@mlc-ai/web-llm");
  const all = webllm.prebuiltAppConfig.model_list;
  const out: ModelChoice[] = [];
  for (const pattern of PREFERRED) {
    for (const record of all) {
      if (pattern.test(record.model_id) && !out.some((m) => m.id === record.model_id)) {
        out.push({ id: record.model_id, vramMB: record.vram_required_MB ?? null });
      }
    }
  }
  return out;
}

/** Load a WebLLM model into this tab (its weights are cached by the
 * browser after the first download). Needs WebGPU. */
export async function loadWebLlm(
  id: string,
  onProgress: (fraction: number, text: string) => void,
): Promise<ChatModel> {
  if (!("gpu" in navigator)) {
    throw new Error("this browser has no WebGPU, which the in-browser model needs");
  }
  const webllm = await import("@mlc-ai/web-llm");
  const engine = await webllm.CreateMLCEngine(id, {
    initProgressCallback: (report) => onProgress(report.progress, report.text),
  });
  return {
    name: id,
    async complete(messages, schema) {
      const reply = await engine.chat.completions.create({
        messages,
        temperature: 0.1,
        max_tokens: 400,
        response_format: { type: "json_object", schema: JSON.stringify(schema) },
      });
      return reply.choices[0]?.message?.content ?? "";
    },
  };
}
