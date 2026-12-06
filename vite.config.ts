import path from "node:path";
import { mkdirSync, writeFileSync } from "node:fs";
import { codexProviderPresets } from "./src/config/codexProviderPresets";
import { defineConfig } from "vite";
import react from "@vitejs/plugin-react";
import { codeInspectorPlugin } from "code-inspector-plugin";

// The embedded Codex editor shares the same presets as the CRS provider form.
const presetFile = "codex-provider-presets.json";
const presets = JSON.stringify(
  codexProviderPresets
    .filter((preset) => !preset.hidden && !preset.isCustomTemplate)
    .map((preset) => ({
      name: preset.name,
      websiteUrl: preset.websiteUrl,
      category: preset.category,
      icon: preset.icon,
      iconColor: preset.iconColor,
      settingsConfig: {
        auth: preset.auth,
        config: preset.config,
        ...(preset.modelCatalog?.length
          ? { modelCatalog: { models: preset.modelCatalog } }
          : {}),
      },
      meta: {
        providerType: preset.providerType,
        apiFormat: preset.apiFormat,
        codexChatReasoning: preset.codexChatReasoning,
        promptCacheRouting: preset.promptCacheRouting,
      },
      endpointCandidates: preset.endpointCandidates || [],
    })),
);

export default defineConfig(({ command }) => ({
  root: "src",
  plugins: [
    {
      name: "codex-desktop-provider-presets",
      generateBundle() {
        this.emitFile({ type: "asset", fileName: presetFile, source: presets });
      },
      configureServer() {
        // Tauri's development asset resolver reads frontendDist from disk.
        const dist = path.resolve(__dirname, "dist");
        mkdirSync(dist, { recursive: true });
        writeFileSync(path.join(dist, presetFile), presets);
      },
    },
    command === "serve" &&
      codeInspectorPlugin({
        bundler: "vite",
      }),
    react(),
  ].filter(Boolean),
  base: "./",
  build: {
    outDir: "../dist",
    emptyOutDir: true,
    rollupOptions: {
      // 托盘面板是单独的入口，不加载主界面
      input: {
        main: path.resolve(__dirname, "src/index.html"),
        "codex-mobile": path.resolve(__dirname, "src/codex-mobile.html"),
        "tray-panel": path.resolve(__dirname, "src/tray-panel.html"),
      },
    },
  },
  server: {
    port: 3000,
    strictPort: true,
  },
  resolve: {
    alias: {
      "@": path.resolve(__dirname, "./src"),
    },
  },
  clearScreen: false,
  envPrefix: ["VITE_", "TAURI_"],
}));
