import { defineConfig } from "vite";
import solidPlugin from "vite-plugin-solid";

export default defineConfig({
  plugins: [solidPlugin()],
  clearScreen: false,
  server: {
    port: 1420,
    strictPort: true,
    watch: {
      ignored: ["**/src-tauri/**"],
    },
  },
  build: {
    target: "es2024",
    sourcemap: false,
    rolldownOptions: {
      output: {
        codeSplitting: {
          groups: [
            {
              name: "vendor-solid",
              test: /node_modules[\\/]solid-js/,
            },
            {
              name: "vendor-tauri",
              test: /node_modules[\\/]@tauri-apps/,
            },
          ],
        },
      },
    },
  },
});
