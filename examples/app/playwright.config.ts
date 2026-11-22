import { defineConfig } from "@playwright/test";

/** Smoke suite: the built app, served by `vite preview`, driven in the
 * system Chrome (channel "chrome" — no Playwright browser download; OPFS,
 * which the relate-wasm stores need, works in headless Chrome). */
export default defineConfig({
  testDir: "test",
  testMatch: "smoke.spec.ts",
  timeout: 60_000,
  use: {
    channel: "chrome",
    baseURL: "http://localhost:5198",
  },
  webServer: {
    command: "npm run build && npm run preview",
    url: "http://localhost:5198",
    timeout: 180_000,
  },
});
