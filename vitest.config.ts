import path from "node:path";
import { defineConfig } from "vitest/config";
import react from "@vitejs/plugin-react";

export default defineConfig({
  plugins: [react()],
  resolve: {
    alias: {
      "@": path.resolve(__dirname, "./src"),
    },
  },
  test: {
    include: ["{src,tests}/**/*.{test,spec}.{ts,tsx,js,jsx}"],
    environment: "jsdom",
    setupFiles: ["./tests/setupGlobals.ts", "./tests/setupTests.ts"],
    globals: true,
    // 全量并发（350+ 文件）下 5s 默认超时会把纯 UI 交互用例误判为失败，
    // 单文件运行时同一批用例只要 1~2s；放宽到 20s 只影响慢用例的判定。
    testTimeout: 20000,
    coverage: {
      reporter: ["text", "lcov"],
    },
  },
});
