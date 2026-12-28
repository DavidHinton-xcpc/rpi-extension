import { defineConfig } from "vite";

export default defineConfig({
  base: "/extensions/web-voice/",
  build: {
    outDir: "../web-assets/web_voice/ui",
    emptyOutDir: true,
    sourcemap: false,
    rollupOptions: {
      output: {
        entryFileNames: "voice-input.js",
        assetFileNames: "voice-input.[ext]",
      },
    },
  },
});
