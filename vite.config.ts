import { defineConfig } from 'vite';
import { svelte } from '@sveltejs/vite-plugin-svelte';

// Tauri expects a fixed dev port and handles its own console output.
export default defineConfig({
  plugins: [svelte()],
  clearScreen: false,
  // three.js lives in its own lazily loaded viewer chunk (~560 kB).
  build: { chunkSizeWarningLimit: 700 },
  server: {
    port: 1420,
    strictPort: true,
    watch: { ignored: ['**/src-tauri/**', '**/crates/**', '**/target/**'] },
  },
});
