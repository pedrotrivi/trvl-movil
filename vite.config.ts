import { defineConfig } from "vite";
import react from "@vitejs/plugin-react";

// La WebView móvil carga el bundle compilado; el servidor de desarrollo solo se
// usa con `npm run dev` (sin Tauri) o `tauri dev` en el host.
export default defineConfig({
  plugins: [react()],
  clearScreen: false,
  server: {
    port: 1420,
    strictPort: true,
    host: false,
    watch: {
      ignored: ["**/src-tauri/**"],
    },
  },
});
