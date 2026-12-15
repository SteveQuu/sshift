import { readFileSync } from "node:fs";
import path from "node:path";
import tailwindcss from "@tailwindcss/vite";
import react from "@vitejs/plugin-react";
import { defineConfig } from "vite";

const pkg = JSON.parse(
  readFileSync(path.resolve(__dirname, "./package.json"), "utf8"),
) as { version: string };

const host = process.env.TAURI_DEV_HOST;

export default defineConfig({
  plugins: [react(), tailwindcss()],
  define: {
    __APP_VERSION__: JSON.stringify(pkg.version),
  },
  resolve: {
    alias: {
      "@": path.resolve(__dirname, "./src"),
    },
  },
  clearScreen: false,
  server: {
    port: 1420,
    strictPort: true,
    host: host || false,
    hmr: host
      ? {
          protocol: "ws",
          host,
          port: 1421,
        }
      : undefined,
    watch: {
      ignored: ["**/src-tauri/**"],
    },
  },
  build: {
    target: process.env.TAURI_ENV_PLATFORM === "windows" ? "chrome111" : "safari16.4",
    minify: !process.env.TAURI_ENV_DEBUG ? "esbuild" : false,
    sourcemap: Boolean(process.env.TAURI_ENV_DEBUG),
    chunkSizeWarningLimit: 700,
    rollupOptions: {
      output: {
        manualChunks(id) {
          const normalized = id.replace(/\\/g, "/");
          const marker = "/node_modules/";
          const idx = normalized.lastIndexOf(marker);
          if (idx === -1) return undefined;
          const pkgPath = normalized.slice(idx + marker.length);
          if (
            pkgPath.startsWith("react/") ||
            pkgPath.startsWith("react-dom/") ||
            pkgPath.startsWith("scheduler/") ||
            pkgPath.startsWith("zustand/") ||
            pkgPath.startsWith("use-sync-external-store/")
          ) {
            return "vendor-react";
          }
          if (pkgPath.startsWith("@radix-ui/")) {
            return "vendor-radix";
          }
          if (pkgPath.startsWith("lucide-react/")) {
            return "vendor-icons";
          }
          if (pkgPath.startsWith("@tauri-apps/")) {
            return "vendor-tauri";
          }
          return undefined;
        },
      },
    },
  },
});
