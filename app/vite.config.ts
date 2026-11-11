import { defineConfig } from "vite";
import react from "@vitejs/plugin-react";

// Tauri expects a stable dev port and no auto-clear of the terminal.
export default defineConfig({
  plugins: [react()],
  clearScreen: false,
  server: {
    port: 5173,
    strictPort: true,
  },
  envPrefix: ["VITE_", "TAURI_"],
});
