import { defineConfig } from "vite";

export default defineConfig({
  // The relate-wasm store and the relate-geo-web bridge run in a dedicated
  // module worker (OPFS needs one).
  worker: { format: "es" },
  // Relative asset URLs, so the built app serves from a sub-path (GitHub
  // Pages hosts it under the showcase site's /app/).
  base: "./",
  server: {
    port: 5199,
    strictPort: true,
    fs: {
      allow: [".."],
      // Vite's default deny list includes `.git`, but this checkout can
      // live under `.git/gbuild/…` (a git worktree) — serve it anyway.
      deny: ["node_modules/.vite"],
    },
  },
  preview: { port: 5199, strictPort: true },
});
