import { checkRecovery } from "./check-recovery.mjs";
import assert from "node:assert/strict";
import { fileURLToPath } from "node:url";
import { chromium, expect } from "@playwright/test";

const project = new URL("../../examples/worker-quickstart/", import.meta.url);
const { createServer, preview } = await import(new URL("node_modules/vite/dist/node/index.js", project));
const options = { host: "127.0.0.1", port: 0 };
const root = fileURLToPath(project);
const browser = await chromium.launch(process.env.CHROME_BIN
  ? { executablePath: process.env.CHROME_BIN } : { channel: "chrome" });
try {
  for (const mode of ["dev", "preview"]) {
    const server = mode === "dev"
      ? await createServer({ root, server: options }) : await preview({ root, preview: options });
    const page = await browser.newPage();
    try {
      if (mode === "dev") await server.listen();
      const url = server.resolvedUrls.local[0];
      const wasm = new Map();
      const errors = [];
      page.on("pageerror", error => errors.push(error.message));
      page.on("response", response => {
        const path = new URL(response.url()).pathname;
        if (path.endsWith(".wasm") && response.headers()["content-type"]?.includes("application/wasm")) {
          wasm.set(path, response.status());
        }
      });
      await page.goto(url);
      assert.equal(new URL(page.url()).pathname, "/field/");
      await expect(page.locator("output")).toHaveText("Pioneer Courthouse", { timeout: 30_000 });
      assert.deepEqual(errors, []);
      assert.equal(wasm.size, 2, JSON.stringify([...wasm]));
      for (const [path, status] of wasm) {
        assert.ok(path.startsWith("/field/") && !path.includes("raster"));
        assert.equal(status, 200);
      }
      console.log(mode, [...wasm], await page.locator("output").innerText());
      await checkRecovery(page);
      await page.route("**/*.wasm", route =>
        route.fulfill({ status: 200, contentType: "text/html", body: "<html>Fallback</html>" }));
      await page.reload();
      await expect(page.locator("output")).toContainText("200 text/html");
      await expect(page.locator("output")).toContainText("serve application/wasm");
      assert.deepEqual(errors, []);
    } finally {
      await page.close();
      await server.close();
    }
  }
} finally {
  await browser.close();
}
