import { defineConfig } from "@playwright/test";

// The smoke check drives a real browser: OPFS (the store's persistence)
// only exists there. It uses the installed Google Chrome; if Chrome is
// absent, `npx playwright install chromium` and drop the `channel` line.
export default defineConfig({
  testDir: "./test",
  timeout: 120_000,
  use: {
    channel: "chrome",
    headless: true,
    baseURL: "http://localhost:5199",
  },
  webServer: {
    command: "npm run dev -- --port 5199 --strictPort",
    url: "http://localhost:5199",
    reuseExistingServer: !process.env.CI,
    timeout: 120_000,
  },
});
