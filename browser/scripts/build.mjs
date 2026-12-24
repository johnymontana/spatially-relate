// Build for npm without bundler-specific imports or a Rust install on the consumer.
import { cpSync, mkdirSync, readFileSync, readdirSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { pkg } from "./bridge.mjs";

const dir = fileURLToPath(new URL("../generated/", import.meta.url));
const extensions = fileURLToPath(new URL("../../extensions/", import.meta.url));
mkdirSync(dir, { recursive: true });
for (const name of readdirSync(pkg)) {
  if (name.startsWith("relate_geo_web") || name === "snippets") {
    cpSync(join(pkg, name), join(dir, name), { recursive: true });
  }
}

// Use the actual manifest flags for validation, discoverability and TS completion.
// Command dispatch coverage is checked against these names in the tests.
const commands = {};
const types = { string: "string", boolean: "boolean", integer: "number", repeatable: "readonly string[]" };
const lines = ["export interface CommandFlags {"];
for (const entry of readdirSync(extensions, {withFileTypes: true}).sort((a, b) => a.name.localeCompare(b.name))) {
  if (!entry.isDirectory()) continue;
  const json = readFileSync(join(extensions, entry.name, "package/extension.json"), "utf8");
  const {name, flags, positional} = JSON.parse(json);
  commands[name] = {flags, positional: positional?.name ?? null};
  lines.push(`  "${name}": {`);
  for (const flag of flags) {
    if (!Object.hasOwn(types, flag.kind)) throw Error(`Unsupported flag kind ${flag.kind}`);
    lines.push(`    "${flag.name}"?: ${types[flag.kind]};`);
  }
  lines.push("  };");
}
lines.push("}", "");
writeFileSync(join(dir, "commands.js"), `export const commands = ${JSON.stringify(commands, null, 2)};\n`);
writeFileSync(join(dir, "flags.d.ts"), lines.join("\n"));
