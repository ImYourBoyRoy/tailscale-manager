import { defineConfig } from 'vite';
import { svelte } from '@sveltejs/vite-plugin-svelte';

// https://vite.dev/config/
export default defineConfig({
  plugins: [svelte()],

  // Conservative output so older system WebViews (WebKitGTK, WebView2) keep working.
  build: {
    target: ['es2021', 'chrome105', 'safari15'],
    cssTarget: ['chrome105', 'safari15'],
  },

  // Vite options tailored for Tauri development
  clearScreen: false,
  server: {
    port: 1420,
    strictPort: true,
    host: "127.0.0.1",
    watch: {
      ignored: ['**/src-tauri/**'],
    },
  },
});
