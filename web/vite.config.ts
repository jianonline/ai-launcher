import { defineConfig } from "vite";
import vue from "@vitejs/plugin-vue";

// Tauri v2 前端：固定端口，HMR 不清屏，忽略 src-tauri 变更
export default defineConfig({
  plugins: [vue()],
  clearScreen: false,
  server: {
    port: 5173,
    strictPort: true,
    watch: { ignored: ["**/src-tauri/**"] },
  },
  build: {
    target: "safari15",
    outDir: "dist",
    // ECharts + Naive UI 全量打包，本地桌面应用不追求分包，只消掉噪音警告
    chunkSizeWarningLimit: 1800,
  },
});