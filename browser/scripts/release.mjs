// Run from browser/. Only a new dated heading on main requests publication.
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { appendFileSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";

const read = (path) => readFileSync(path, "utf8");
const { name, version } = JSON.parse(read("package.json"));
const lock = JSON.parse(read("package-lock.json"));
assert.equal(name, "@johnymontana/spatially-relate");
assert.equal(lock.name, name);
assert.equal(lock.packages[""].name, name);
assert.match(version, /^\d+\.\d+\.\d+$/);
assert.equal(lock.version, version);
assert.equal(lock.packages[""].version, version);

const log = read("CHANGELOG.md");
const [title, pending, ...history] = log.split(/^## /m);
assert.ok(pending?.startsWith("Unreleased\n"), "Expected an Unreleased section");
const [latest] = history;
if (latest !== undefined) {
  const header = latest.split("\n")[0];
  assert.match(header, /^\d+\.\d+\.\d+ - \d{4}-\d{2}-\d{2}$/);
  assert.equal(header.split(" ")[0], version, "Changelog and package versions differ");
  assert.ok(latest.slice(header.length).trim(), "Release notes cannot be empty");
}

function prepare(bump) {
  const notes = pending.slice("Unreleased".length).trim();
  assert.ok(notes, "Add release notes under Unreleased first");
  let next = version;
  if (bump === "initial") {
    assert.ok(!latest, "Only the first release may use the existing version");
  } else {
    assert.ok(["patch", "minor", "major"].includes(bump), "Expected patch, minor or major");
    execFileSync("npm", ["version", bump, "--no-git-tag-version", "--ignore-scripts"]);
    next = JSON.parse(read("package.json")).version;
    const guide = "../examples/site/runtime.qmd";
    writeFileSync(guide, read(guide).replace(`npm package ${version}`, `npm package ${next}`));
    // Keep the primary installation instructions aligned. The stand-alone
    // worker lockfile stays on a published build until the new one is live.
    for (const path of ["README.md", "../README.md", "../examples/site/index.qmd", "../examples/site/javascript.qmd"]) {
      const command = (v) => `npm install --save-exact ${name}@${v}`;
      const source = read(path);
      assert.ok(source.includes(command(version)), "Check npm install command in " + path);
      writeFileSync(path, source.replaceAll(command(version), command(next)));
    }
    // Keep the local archive examples in sync with npm pack.
    for (const path of ["README.md", "../examples/roadside/package.json", "../examples/site/javascript-setup.qmd"]) {
      const filename = (v) => `johnymontana-spatially-relate-${v}.tgz`;
      writeFileSync(path, read(path).replaceAll(filename(version), filename(next))
        .replaceAll(`browser-v${version}`, `browser-v${next}`).replaceAll(`a ${version} checkout`, `a ${next} checkout`));
    }
  }
  const date = new Date().toISOString().slice(0, 10);
  const release = `${next} - ${date}\n\n${notes}\n\n`;
  const updated = [title, "Unreleased\n\n", release, ...history].join("## ");
  writeFileSync("CHANGELOG.md", updated.trimEnd() + "\n");
  console.log(next);
}

function check() {
  // An ordinary push, including edits to Unreleased, must never republish.
  if (!latest || process.env.GITHUB_EVENT_NAME !== "push" ||
      process.env.GITHUB_REF !== "refs/heads/main") return;
  const before = process.env.PREVIOUS_SHA;
  assert.match(before, /^[0-9a-f]{40}$/);
  const previous = execFileSync("git", ["show", `${before}:./CHANGELOG.md`], { encoding: "utf8" });
  if (previous.includes(`## ${version} - `)) return;

  const notes = latest.slice(latest.indexOf("\n")).trim();
  const dir = `../dist/browser-v${version}`;
  mkdirSync(dir, { recursive: true });
  writeFileSync(`${dir}/notes.md`, notes + "\n");
  appendFileSync(process.env.GITHUB_OUTPUT, `version=${version}\n`);
}

const [, , command, bump] = process.argv;
if (command === "prepare") prepare(bump);
else if (command === "check") check();
else throw new Error("Expected prepare or check");
