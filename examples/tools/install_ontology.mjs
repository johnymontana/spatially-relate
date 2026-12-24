// Use the same authored profiles in on-disk example stores and browser packs.
// Re-running this command must never replace a user's own ontology or config.
import { execFileSync } from "node:child_process";
import { existsSync, writeFileSync } from "node:fs";
import { basename, join } from "node:path";
import { spatialOntology, isSpatialOntology } from "../../browser/ontology/index.js";

const [, , dir, profile = dir && basename(dir)] = process.argv;
if (!dir || !existsSync(join(dir, "manifest.json"))) {
  throw Error("Pass an existing Relate example store directory and optionally its profile.");
}
const document = spatialOntology(profile);
const config = join(dir, "relate.yaml");
if (!existsSync(config)) {
  writeFileSync(config, "version: 1\npreview:\n  - ontology\n", {flag: "wx"});
}

function query(statement, args = []) {
  return execFileSync(process.env.RELATE_BIN || "relate",
    ["query", "-d", dir, "--preview", "ontology", "--mode", "jsonl", ...args, statement], {
      encoding: "utf8", maxBuffer: 32 * 1024 * 1024,
      env: { ...process.env, RELATE_MAX_OUTPUT_BYTES: "0" },
    });
}

const get = () => JSON.parse(JSON.parse(query("CALL db.ontology.get('json')")).ontology);
const existing = get();
if (existing && !isSpatialOntology(existing)) {
  console.log("Preserving custom ontology in " + dir);
} else {
  query("CALL db.ontology.set($doc)", ["--param", "doc=" + JSON.stringify(JSON.stringify(document))]);
  const installed = get();
  if (installed?.id !== document.id) throw Error("Could not verify ontology in " + dir);
  console.log("Installed " + installed.id + " in " + dir);
}
