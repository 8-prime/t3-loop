import { defineConfig } from "vite";
import { svelte } from "@sveltejs/vite-plugin-svelte";

// In development the UI runs on Vite and proxies API calls to a local t3loop.
const backend = process.env.T3LOOP_URL ?? "http://127.0.0.1:7373";

export default defineConfig({
  plugins: [svelte()],
  server: {
    proxy: {
      "/v1": backend,
      "/oauth": backend,
      "/healthz": backend,
    },
  },
  build: { outDir: "dist", emptyOutDir: true },
});
