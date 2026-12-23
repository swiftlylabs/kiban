import { fileURLToPath } from "node:url"
import tailwindcss from "@tailwindcss/vite"
import react from "@vitejs/plugin-react"
import { defineConfig } from "vite"

export default defineConfig(({ command }) => ({
  plugins: [react(), tailwindcss()],
  resolve: { alias: { "@": fileURLToPath(new URL("./src", import.meta.url)) } },
  define: command === "build" ? { "process.env.NODE_ENV": JSON.stringify("production") } : {},
  server: { proxy: { "/openapi.json": "http://localhost:8080", "/openapi.yaml": "http://localhost:8080" } },
  build: {
    outDir: "../docsui",
    emptyOutDir: true,
    lib: { entry: "src/main.tsx", formats: ["iife"], name: "minatoDocs", fileName: () => "docs.js", cssFileName: "docs" },
    target: "es2022",
    cssTarget: "chrome111",
  },
}))
