import { defineConfig } from "vite";
export default defineConfig({
  server: { port: 5173, strictPort: true },
  build: {
    rollupOptions: {
      input: ["index.html", "overlay.html"],
      onwarn(warn, report) {
        if (
          warn.code === "MODULE_LEVEL_DIRECTIVE" &&
          warn.message.includes("use client")
        )
          return;
        report(warn);
      },
      output: {
        manualChunks(id) {
          if (/node_modules\/(react|react-dom|scheduler)\//.test(id))
            return "react";
          if (id.includes("/node_modules/antd/")) return "antd";
          if (id.includes("/node_modules/")) return "vendor";
        },
      },
    },
  },
});
