import { defineConfig } from "vite";
import { fileURLToPath } from "node:url";

const page = (name) => fileURLToPath(new URL(`./src/${name}`, import.meta.url));

export default defineConfig({
  root: "src",
  base: "./",
  clearScreen: false,
  server: {
    host: "127.0.0.1",
    port: 5848,
    strictPort: true,
  },
  build: {
    outDir: "../dist",
    emptyOutDir: true,
    rollupOptions: {
      input: {
        main: page("index.html"),
        overlay: page("overlay.html"),
      },
    },
  },
});
