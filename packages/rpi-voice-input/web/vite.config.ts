import { defineConfig } from "vite";

export default defineConfig({
  base: "/extensions/rpi-voice-input/",
  build: {
    outDir: "../web-assets/rpi_voice_input/ui",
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
