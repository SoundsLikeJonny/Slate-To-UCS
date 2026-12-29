import { defineConfig } from "vitest/config";
import react from "@vitejs/plugin-react";

// The Tauri shell serves the built assets from `dist`, and the dev server binds a fixed
// port so `tauri.conf.json` can point at it without guessing.
export default defineConfig({
  plugins: [react()],
  clearScreen: false,
  server: {
    port: 5173,
    strictPort: true,
    watch: {
      // `tauri dev` writes the shell's build output under `src-tauri/target` while this
      // server is watching the same tree. On Windows the linker still holds the freshly
      // written exe, so the watcher throws EBUSY and takes the dev server down with it.
      ignored: ["**/src-tauri/**"],
    },
  },
  build: {
    outDir: "dist",
    emptyOutDir: true,
    target: "chrome110",
    sourcemap: true,
  },
  test: {
    environment: "jsdom",
    globals: true,
    setupFiles: ["./src/test-setup.ts"],
    include: ["src/**/*.test.{ts,tsx}"],
  },
});
