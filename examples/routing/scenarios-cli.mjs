import { execFileSync } from "node:child_process";
import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { scenarios } from "./scenarios.mjs";

const root = mkdtempSync(join(tmpdir(), "route-scenarios-"));
try {
  const results = await scenarios(async config => {
    const folder = mkdtempSync(join(root, config.dataset + "-"));
    writeFileSync(join(folder, "scenario.json"), JSON.stringify(config));
    const cli = (...args) => execFileSync("relate", [...args, "-d", join(folder, "db")], { encoding: "utf8" });
    return {
      query(statement) {
        const data = cli("query", "--mode", "jsonl", statement).trim();
        return { rows: data ? data.split("\n").map(line => JSON.parse(line)) : [] };
      },
      async run(command, flags, input) {
        const args = [];
        for (const [name, value] of Object.entries(flags)) {
          for (const item of [value].flat()) {
            args.push("--" + name);
            if (item !== true) args.push(String(item));
          }
        }
        if (input) {
          const path = join(folder, "jobs.csv");
          writeFileSync(path, await input.text());
          args.push("--pairs", path);
        }
        return JSON.parse(cli("run", command, ...args, "--json"));
      },
      close() {} // Each CLI process closes its own handle.
    };
  });
  console.table(results.map(([network, metresPerSecond, seconds]) => ({ network, metresPerSecond, seconds })));
} finally {
  rmSync(root, { recursive: true, force: true });
}
