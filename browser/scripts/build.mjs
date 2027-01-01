// Build for npm without bundler-specific imports or a Rust install on the consumer.
import { cpSync, mkdirSync, readFileSync, readdirSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { pkg } from "./bridge.mjs";
import { buildKernel } from "./raster.mjs";

const dir = fileURLToPath(new URL("../generated/", import.meta.url));
const extensions = fileURLToPath(new URL("../../extensions/", import.meta.url));
mkdirSync(dir, { recursive: true });
buildKernel(dir, "raster");
buildKernel(dir, "local");
for (const name of readdirSync(pkg)) {
  if (name.startsWith("relate_geo_web") || name === "snippets") {
    cpSync(join(pkg, name), join(dir, name), { recursive: true });
  }
}

// Use the actual manifest flags for validation, discoverability and TS completion.
// Command dispatch coverage is checked against these names in the tests.
const commands = {};
// The manifest supplies flag names and scalar types. The native mode
// registry supplies the discriminant for route-command.d.ts.
const routeSource = readFileSync(join(extensions, "geo-route/src/lib.rs"), "utf8");
const modes = /const MODES: &str =\s*"([a-z|-]+)";/.exec(routeSource);
if (!modes) throw Error("Missing geo-route mode registry");
const routeModes = modes[1].split("|").map(mode => JSON.stringify(mode)).join(" | ");
const types = { string: "string", boolean: "boolean", integer: "number", repeatable: "readonly string[]" };
const fields = JSON.parse(readFileSync(join(extensions, "overture-to-graph/fields.json"), "utf8"));
const union = values => [...new Set(values)].sort().map(value => JSON.stringify(value)).join(" | ");
const predicateSource = readFileSync(join(extensions, "../crates/relate-geo/src/predicate.rs"), "utf8");
const registry = /pub const ALL:[^=]+= &\[([\s\S]*?)\];/.exec(predicateSource);
if (!registry) throw Error("Missing topology predicate registry");
const predicates = [...registry[1].matchAll(/"([a-zA-Z]+)"/g)].map(match => match[1]);
const lines = [
  "export type EnrichPredicate = " + union([...predicates, "knn", "dwithin", "match", "facts",
    "h3", "delaunay", "voronoi"]) + ";",
  "export type OvertureField = " + union(Object.values(fields).flat()) + ";",
  'export type OvertureType = "building" | "building_part" | "infrastructure" | "water" | "land" | "land_cover" | "land_use";',
  "export interface CommandFlags {",
];
for (const entry of readdirSync(extensions, {withFileTypes: true}).sort((a, b) => a.name.localeCompare(b.name))) {
  if (!entry.isDirectory()) continue;
  // Native geo-analyze wraps the typed store methods and separately loaded raster module.
  // The bridge does not import parcels.
  if (["geo-analyze", "parcel-to-graph"].includes(entry.name)) continue;
  const json = readFileSync(join(extensions, entry.name, "package/extension.json"), "utf8");
  const {name, flags: declared, positional} = JSON.parse(json);
  // store.plan() and execution options handle these outside the browser envelope.
  const flags = declared.filter(flag => !["plan", "max-transfer-bytes", "max-decoded-bytes", "max-features"].includes(flag.name));
  commands[name] = {flags, positional: positional?.name ?? null};
  lines.push(`  "${name}": {`);
  for (const flag of flags) {
    if (!Object.hasOwn(types, flag.kind)) throw Error(`Unsupported flag kind ${flag.kind}`);
    const selection = name === "overture-to-graph";
    const type = name === "geo-route" && flag.name === "mode" ? routeModes
      : name === "geo-route" && flag.name === "coverage" ? '"unknown" | "sampled" | "clipped" | "complete"'
      : name === "geo-route" && flag.name === "snap-mode" ? '"junction" | "edge"'
      : name === "geo-enrich" && flag.name === "predicate" ? "EnrichPredicate | (string & {})"
      : selection && flag.name === "field" ? "readonly OvertureField[]"
      : selection && flag.name === "type" ? "readonly OvertureType[]" : types[flag.kind];
    lines.push(`    "${flag.name}"?: ${type};`);
  }
  lines.push("  };");
}
lines.push("}", "");
writeFileSync(join(dir, "commands.js"), `export const commands = ${JSON.stringify(commands, null, 2)};\n`);
writeFileSync(join(dir, "flags.d.ts"), lines.join("\n"));
