/** Render the same steps that ran in the worker. Keep the selected input
 * records at the end so the commands stay visible even for large areas. */
import storeUrl from "@relate/relate-wasm/relate_bg.wasm?url";
import spatialUrl from "../gen/relate_geo_web_bg.wasm?url";
import { portable } from "./live.ts?portable";
import { archiveDirectory } from "./ingest";
import type { recipe } from "./recipe";
import providers from "./credits/providers.txt?raw";
import apache from "./credits/Apache-2.0.txt?raw";
import notice from "./credits/Foursquare-NOTICE.txt?raw";
import addresses from "./credits/addresses.txt?raw";
import cdla from "./CDLA-Permissive-2.0.txt?raw";
import { LANDING_EDGES, LANDING_NODES } from "../store/queries";
import type { Options, Step } from "./model";

type Sources = Pick<
  ReturnType<typeof recipe>,
  "steps" | "release" | "parcels" | "parcelRelease" | "parcelCredit"
>;

/** Attribute what actually ran. A layer enabled in the UI can be empty. */
export function credits({ steps, release, parcels, parcelRelease, parcelCredit }: Sources): string {
  const layers = steps.flatMap((step) =>
    step.tool === "geo-import" && step.options.label !== "Parcel" ? [String(step.options.label)] : [],
  );
  const land = parcels.length
    ? [
        "Parcels " + parcelRelease + " · " + parcelCredit + ".",
        "https://parcels.spatially-relate.org/" + parcelRelease + "/ATTRIBUTION.md",
      ]
    : [];
  if (!layers.length) return land.join("\n\n");
  const lines = [
    "Overture Maps " + release + " · " + layers.join(", ") + ".",
    archiveDirectory(release),
    providers.trimEnd(),
  ];
  if (layers.includes("Place")) lines.push(cdla.trimEnd(), notice.trimEnd(), apache.trimEnd());
  if (layers.includes("Address")) lines.push(addresses.trimEnd());
  return [...lines, ...land].join("\n\n");
}

// One record per line, including in a shell heredoc. Large selections would
// otherwise turn into a single line longer than many terminals can paste.
function data(value: unknown): string {
  if (!Array.isArray(value)) return JSON.stringify(value);
  return "[\n" + value.map((row) => JSON.stringify(row)).join(",\n") + "\n]";
}

function documentText(source: Record<string, unknown>): string {
  const fields = Object.entries(source).map(([key, value]) => JSON.stringify(key) + ": " + data(value));
  return "{" + fields.join(", ") + "}";
}

// Wrap complete options, never values or quoted arguments.
function wrap(parts: string[], separator: string, continuation: string): string {
  const lines: string[] = [];
  let line = "";
  for (const part of parts) {
    if (line && line.length + part.length > 65) {
      lines.push(line);
      line = "";
    }
    line += (line ? separator + " " : "") + part;
  }
  return [...lines, line].join(separator + continuation);
}

function jsQuery(query: string) {
  return query
    .split("\n")
    .map((line, i) => JSON.stringify((i ? "\n" : "") + line))
    .join(" +\n      ");
}

function javascriptProgram(steps: Step[], setup: string, inputs?: string[]): string {
  const commands = steps.map((step, i) => {
    if (step.tool === "cypher") {
      const params = Object.entries(step.params).map(([key, value]) => {
        const file = JSON.stringify(`${key}-${i + 1}.json`);
        inputs?.push(`  ${file}: ${data(value)}`);
        return `${key}: input[${file}]`;
      });
      return `checked(db.execute(\n      ${jsQuery(step.query)},\n      JSON.stringify({ ${params.join(", ")} })\n    ));`;
    }
    const pairs = Object.entries(step.options).map(
      ([key, value]) => JSON.stringify(key) + ": " + JSON.stringify(value),
    );
    const options = `JSON.stringify({\n      ${wrap(pairs, ",", "\n      ")}\n    })`;
    if (step.tool === "geo-import") {
      const file = JSON.stringify(step.file);
      inputs?.push(`  ${file}: ${documentText(JSON.parse(step.content))}`);
      return `checked(importFile(db, "geojson", bytes(input[${file}]),\n      undefined, ${file}, JSON.stringify(${documentText(step.options)})\n    ));`;
    }
    if (step.tool === "geo-enrich") return `checked(enrich(db, ${options}));`;
    if (step.pairs === undefined) return `checked(route(db, ${options}));`;
    const file = JSON.stringify(step.options.pairs);
    inputs?.push(`  ${file}: ${JSON.stringify(step.pairs)}`);
    return `checked(route(db, ${options}, input[${file}]));`;
  });

  return `const db = await (async (${inputs ? "input" : ""}) => {
  ${setup}
  const bytes = data => new TextEncoder().encode(JSON.stringify(data));
  try {
    ${commands.join("\n    ")}

    console.table(checked(db.execute(
      ${jsQuery(LANDING_NODES)}
    )));
    console.table(checked(db.execute(
      ${jsQuery(LANDING_EDGES)}
    )));
    return db;
  } catch (error) {
    db.free();
    throw error;
  }

  function checked(json) {
    const { rows, error, status, message } = JSON.parse(json);
    if (error || (status && status !== "complete"))
      throw new Error(error || message || status);
    return rows;
  }
})(${inputs ? "{\n" + inputs.join(",\n") + "\n}" : ""});`;
}

export function javascript(plan: Sources, runtimeUrl: string): string {
  const sources = credits(plan);
  const setup = `const { openDemo } = await import(
    ${JSON.stringify(runtimeUrl)}
  );
  const { db, importFile, enrich, route } = await openDemo();`;
  return (
    "// Run in the docs console. Call db.free() when finished.\n" +
    javascriptProgram(plan.steps, setup, []) +
    (sources ? "\n\n// " + sources.replaceAll("\n", "\n// ") : "")
  );
}

function word(value: string): string {
  return /^[a-zA-Z0-9_.,:/-]+$/.test(value) ? value : "'" + value.replaceAll("'", "'\\''") + "'";
}

function flags(options: Options): string[] {
  return Object.entries(options).flatMap(([key, value]) => {
    const flag = word("--" + key);
    if (typeof value === "boolean") return value ? [flag] : [];
    return (Array.isArray(value) ? value : [value]).map((v) => flag + " " + word(String(v)));
  });
}

function shellProgram(steps: Step[], sources: string, load?: string): string {
  const continuation = " \\\n    ";
  const files: string[] = [];
  function file(name: string, content: string) {
    let end = "SPATIAL_DATA";
    while (content.includes(end)) end += "_";
    files.push(`cat > ${word(name)} <<'${end}'\n${content.trimEnd()}\n${end}`);
  }

  const commands = steps.map((step, i) => {
    if (step.tool === "cypher") {
      const params = Object.entries(step.params).map(([key, value]) => {
        const name = `${key}-${i + 1}.json`;
        if (!load) file(name, data(value));
        return "--fetch-params " + word(key + "=" + name);
      });
      return ["relate query -d ./graph", ...params].join(" ") + continuation + word(step.query);
    }
    const args = ["relate run", step.tool];
    if (step.tool === "geo-import") {
      if (!load) file(step.file, documentText(JSON.parse(step.content)));
      args.push(word(step.file));
    }
    if (!load && step.tool === "geo-route" && step.pairs !== undefined) {
      file(String(step.options.pairs), step.pairs);
    }
    return wrap([...args, ...flags(step.options), "-d ./graph"], "", continuation);
  });
  for (const query of [LANDING_NODES, LANDING_EDGES]) {
    commands.push("relate query -d ./graph --max-rows 0" + continuation + word(query));
  }

  // A quoted no-op heredoc keeps the license verbatim even in interactive
  // zsh, where # is not a comment by default.
  return `(
set -e
work=$(mktemp -d)
cd "$work"
build_graph() {
  ${commands.join("\n  ")}
}

${load ?? files.join("\n\n")}

build_graph
printf 'Graph saved in %s/graph\\n' "$PWD"${sources ? "\n\n: <<'DATA_SOURCES'\n" + sources + "\nDATA_SOURCES" : ""}
)`;
}

export function cli(plan: Sources): string {
  return shellProgram(plan.steps, credits(plan));
}

type Plan = Sources & Pick<ReturnType<typeof recipe>, "ring" | "settings">;
const quote = (value: unknown) => JSON.stringify(value);
const url = (path: string) => quote(new URL(path, document.baseURI).href);

// Only the query parameters travel in a live example. Keep the selection
// exact, even where a vertex is very close to a point or tile boundary.
function selection(plan: Plan) {
  const { layers, limit, kinds } = plan.settings;
  const pairs = plan.steps.flatMap((step) =>
    step.tool === "geo-route" && step.pairs ? [step.pairs] : [],
  );
  return `// Fetch fresh Overture tiles for this release. Vertices are [lon, lat].
// ${archiveDirectory(plan.release)}
// https://docs.overturemaps.org/attribution/
const selection = {
  release: ${quote(plan.release)},
  ring: [
    ${plan.ring.map(quote).join(",\n    ")}
  ],
  layers: ${quote(layers)},
  limit: ${limit}, // per layer
  kinds: ${quote(kinds)},${pairs.length ? "\n  pairs: " + quote(pairs[0]) + "," : ""}${
    plan.parcels.length ? "\n  parcels: parcelRecords()," : ""
  }
};`;
}

// The live module reads Overture's tiles only. The parcels of the drawing go
// along as records, at the end, with the command that imports all of them.
function parcelRecords({ ring, parcels, parcelRelease, parcelCredit }: Plan) {
  if (!parcels.length) return "";
  const lng = ring.map(([x]) => x);
  const lat = ring.map(([, y]) => y);
  const bbox = [Math.min(...lng), Math.min(...lat), Math.max(...lng), Math.max(...lat)];
  return `

// Parcels ${parcelRelease} · ${parcelCredit}.
// To import every parcel here:
// relate run parcel-to-graph --release ${parcelRelease} --bbox ${bbox.join(",")} -d ./graph
function parcelRecords() {
  return ${data(parcels)};
}`;
}

// Both Node and browsers support subresource integrity on fetch. Verify the
// published module and binaries before handing them to the JS/WASM runtimes.
function remoteHelper() {
  return `async function runtime() {
  const response = await fetch(
    ${url(portable.path)},
    { integrity: ${quote(portable.integrity)} }
  );
  if (!response.ok) throw new Error("Could not fetch the spatial runtime");
  const source = encodeURIComponent(await response.text());
  return import("data:text/javascript," + source);
}`;
}

function compressedLiteral(text: string) {
  // Keep terminal pastes well inside the maximum input line length.
  return "`\n" + text.replace(/.{96}/g, "$&\n") + "\n`";
}

function bundledHelper() {
  return `// Bundled spatially-relate tile reader and WASM bindings.
async function runtime() {
  const { gunzipSync } = await import("node:zlib");
  const packed = Buffer.from(${compressedLiteral(portable.compressed)}, "base64");
  return import("data:text/javascript;base64," + gunzipSync(packed).toString("base64"));
}`;
}

const binaries = [
  [storeUrl, portable.store],
  [spatialUrl, portable.spatial],
];

function liveProgram(plan: Plan, assets: string) {
  const setup = `const { fetchSelection, openDemo } = await runtime();
  const [input, wasm] = await Promise.all([fetchSelection(selection), binaries()]);
  const { db, importFile, enrich, route } = await openDemo(...wasm);`;
  return `${selection(plan)}

// Query db with db.execute(). Call db.free() when finished.
${javascriptProgram(plan.steps, setup)}

${assets}${parcelRecords(plan)}`;
}

export function liveJavaScript(plan: Plan): string {
  const args = binaries.map(
    ([path, digest]) => `get(
      ${url(path)},
      ${quote(digest)}
    )`,
  );
  const helper = import.meta.env.DEV
    ? `async function runtime() {
  return import(${url("./src/landing/live.ts")});
}`
    : remoteHelper();
  return liveProgram(
    plan,
    `${helper}

async function binaries() {
  async function get(url, integrity) {
    const response = await fetch(url, { integrity });
    if (!response.ok) throw new Error("Could not fetch " + url);
    return response.arrayBuffer();
  }
  return Promise.all([
    ${args.join(",\n    ")}
  ]);
}`,
  );
}

// Download includes compressed WASM binaries, so a local preview URL is
// never needed on the reader's computer. No Overture records are bundled.
export async function standaloneJavaScript(plan: Plan): Promise<string> {
  const packed = await Promise.all(
    binaries.map(async ([path, integrity]) => {
      const response = await fetch(path, { integrity });
      if (!response.ok || !response.body) throw new Error("Could not download WASM.");
      const reader = new Response(response.body.pipeThrough(new CompressionStream("gzip")));
      const bytes = new Uint8Array(await reader.arrayBuffer());
      const parts: string[] = [];
      for (let i = 0; i < bytes.length; i += 12288)
        parts.push(btoa(String.fromCharCode(...bytes.subarray(i, i + 12288))));
      return "unpack(" + compressedLiteral(parts.join("")) + ")";
    }),
  );
  return liveProgram(
    plan,
    `export { db };

${bundledHelper()}

async function binaries() {
  const { gunzipSync } = await import("node:zlib");
  const unpack = value => gunzipSync(Buffer.from(value, "base64"));
  return [
    ${packed.join(",\n    ")}
  ];
}`,
  );
}

export function liveCli(plan: Plan, standalone = false): string {
  const local = import.meta.env.DEV || ["localhost", "127.0.0.1", "[::1]"].includes(location.hostname);
  const load = `node --input-type=module <<'SPATIAL_FETCH'
import { writeFile } from "node:fs/promises";

${selection(plan)}
const { fetchSelection } = await runtime();
const files = await fetchSelection(selection);
for (const [file, value] of Object.entries(files)) {
  await writeFile(file, typeof value === "string" ? value : JSON.stringify(value));
}

${standalone || local ? bundledHelper() : remoteHelper()}${parcelRecords(plan)}
SPATIAL_FETCH`;
  return shellProgram(plan.steps, "", load);
}
