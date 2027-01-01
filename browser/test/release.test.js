import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { resolve } from "node:path";
import test from "node:test";

test("only a new release on main emits the version and its notes", (t) => {
  mkdirSync("out", { recursive: true });
  const root = mkdtempSync(resolve("out/release-test-"));
  t.after(() => rmSync(root, { recursive: true, force: true }));
  const cwd = resolve(root, "browser");
  mkdirSync(cwd, { recursive: true });
  const write = (file, text) => writeFileSync(resolve(cwd, file), text);
  const read = (file) => readFileSync(resolve(cwd, file), "utf8");
  const env = {
    ...process.env, GITHUB_EVENT_NAME: "push", GITHUB_REF: "refs/heads/main",
    GITHUB_OUTPUT: resolve(root, "output"),
  };
  const run = (cmd, ...args) => execFileSync(cmd, args, {
    cwd, env, encoding: "utf8", stdio: "pipe",
  }).trim();
  const release = (...args) => run(process.execPath, resolve("scripts/release.mjs"), ...args);
  const pkg = { name: "@johnymontana/spatially-relate", version: "0.4.0" };
  write("package.json", JSON.stringify(pkg));
  write("package-lock.json", JSON.stringify({ ...pkg, lockfileVersion: 3, packages: { "": pkg } }));
  for (const path of ["README.md", "../examples/roadside/package.json", "../examples/site/javascript-setup.qmd"]) {
    mkdirSync(resolve(cwd, path, ".."), { recursive: true });
    write(path, "johnymontana-spatially-relate-0.4.0.tgz");
  }
  const entryPoints = ["README.md", "../README.md", "../examples/site/index.qmd", "../examples/site/javascript.qmd"];
  for (const path of entryPoints) {
    write(path, "npm install --save-exact @johnymontana/spatially-relate@0.4.0\njohnymontana-spatially-relate-0.4.0.tgz");
  }
  write("../examples/site/runtime.qmd", "npm package 0.4.0 and Python helper 0.3.0");
  write("CHANGELOG.md", "# Changes\n\n## Unreleased\n\n- First release\n");
  run("git", "init", "-q");
  run("git", "add", "CHANGELOG.md");
  run("git", "-c", "user.name=Test", "-c", "user.email=test@example.org", "commit", "-qm", "base");
  env.PREVIOUS_SHA = run("git", "rev-parse", "HEAD");
  write(env.GITHUB_OUTPUT, "");
  assert.equal(release("prepare", "initial"), "0.4.0");
  env.GITHUB_EVENT_NAME = "pull_request";
  release("check");
  assert.equal(read(env.GITHUB_OUTPUT), "");
  env.GITHUB_EVENT_NAME = "push";
  release("check");
  assert.equal(read(env.GITHUB_OUTPUT), "version=0.4.0\n");
  assert.equal(read("../dist/browser-v0.4.0/notes.md"), "- First release\n");
  assert.throws(() => release("prepare", "patch"), /Add release notes/);

  run("git", "-c", "user.name=Test", "-c", "user.email=test@example.org", "commit", "-qam", "release");
  env.PREVIOUS_SHA = run("git", "rev-parse", "HEAD");
  write(env.GITHUB_OUTPUT, "");
  write("CHANGELOG.md", read("CHANGELOG.md").replace("Unreleased", "Unreleased\n\n- Fix"));
  release("check");
  assert.equal(read(env.GITHUB_OUTPUT), "");
  assert.equal(release("prepare", "patch"), "0.4.1");
  release("check");
  assert.equal(read(env.GITHUB_OUTPUT), "version=0.4.1\n");
  assert.equal(read("../dist/browser-v0.4.1/notes.md"), "- Fix\n");
  for (const path of entryPoints) assert.ok(read(path).includes("spatially-relate@0.4.1"));
  assert.ok(read("README.md").includes("johnymontana-spatially-relate-0.4.1.tgz"));
  assert.equal(read("../examples/site/runtime.qmd"), "npm package 0.4.1 and Python helper 0.3.0");
  assert.ok(read("CHANGELOG.md").includes("- First release"));
});
