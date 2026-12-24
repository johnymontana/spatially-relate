// Restore the published packs used by the four large Playwright stories.
// A PR still builds the native comparison pack using its own executables.
// The site workflow builds the large stories from source and tests those too.
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { mkdirSync, mkdtempSync, renameSync, rmSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { gunzipSync } from "node:zlib";

const root = fileURLToPath(new URL("../public/stores/", import.meta.url));
const base = "https://johnymontana.github.io/spatially-relate/app/stores/";

function fetchFile(store, name) {
  return execFileSync("curl", [
    "-fsSL", "--retry", "3", "--retry-all-errors", "--connect-timeout", "30",
    "--max-time", "120", base + store + "/" + name,
  ], { maxBuffer: 16 * 1024 * 1024 });
}

for (const store of ["conflation", "districts", "one-way-out", "trace"]) {
  const bytes = fetchFile(store, "manifest.json");
  const manifest = JSON.parse(bytes);
  assert.equal(manifest.format, 1);
  assert.equal(manifest.store, store);
  assert.ok(manifest.nodes > 0 && manifest.relationships > 0);
  // Publish a complete directory only. Never mix a partial download with
  // the results of a local dataset build.
  mkdirSync(root, { recursive: true });
  const tmp = mkdtempSync(join(root, ".download-"));
  try {
    const counts = { node: 0, rel: 0 };
    for (const part of manifest.parts) {
      assert.match(part.file, /^[nr]-[a-zA-Z0-9_-]+\.jsonl\.gz$/);
      assert.ok(Object.hasOwn(counts, part.kind));
      const compressed = fetchFile(store, part.file);
      assert.equal(compressed.length, part.bytes, part.file);
      const rows = gunzipSync(compressed).toString("utf8").trimEnd().split("\n");
      assert.equal(rows.length, part.count, part.file);
      counts[part.kind] += rows.length;
      writeFileSync(join(tmp, part.file), compressed, { flag: "wx" });
    }
    assert.equal(counts.node, manifest.nodes);
    assert.equal(counts.rel, manifest.relationships);
    writeFileSync(join(tmp, "manifest.json"), bytes);
    renameSync(tmp, join(root, store));
    console.log(store, counts);
  } finally {
    rmSync(tmp, { recursive: true, force: true });
  }
}
