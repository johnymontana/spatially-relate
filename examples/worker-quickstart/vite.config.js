import { defineConfig } from "vite";

export default defineConfig({
  base: "/field/",
  build: { target: "esnext" },
  worker: { format: "es" },
  optimizeDeps: { exclude: ["@johnymontana/spatially-relate", "@relate/relate-wasm"] },
});
