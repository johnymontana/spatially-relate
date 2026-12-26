import { execFileSync } from "node:child_process";
import { readFileSync } from "node:fs";
import { explain } from "./lineage.mjs";

const [path, selector, value] = process.argv.slice(2);
if (!path || !["source", "assertion", "diff"].includes(selector) || !value) {
  throw Error("Usage: node lineage-cli.mjs STORE source KEY | assertion ID | diff PREVIEW.json");
}

const store = {
  query(statement, params = {}) {
    const args = Object.entries(params).flatMap(([k, v]) => ["--param", k + "=" + JSON.stringify(v)]);
    const rows = execFileSync("relate", ["query", "--read-only", "--mode", "jsonl", "-d", path,
      ...args, statement], { encoding: "utf8", maxBuffer: 32 * 1024 * 1024 }).trim();
    return { rows: rows ? rows.split("\n").map(line => JSON.parse(line)) : [] };
  }
};

const input = selector === "diff"
  ? { diff: JSON.parse(readFileSync(value, "utf8")).details.diff }
  : { [selector]: value };
const report = await explain(store, input);
console.log(JSON.stringify(report, null, 2));
if (report.blocked.length) process.exitCode = 2;
