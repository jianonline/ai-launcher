import { defineConfig } from "vite";

// Tauri v2 前端：固定端口，HMR 不清屏，忽略 src-tauri 变更
export default defineConfig({
  clearScreen: false,
  server: {
    port: 5173,
    strictPort: true,
    watch: { ignored: ["**/src-tauri/**"] },
  },
  build: {
    target: "safari15",
    outDir: "dist",
  },
});