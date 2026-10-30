/// <reference types="vitest/config" />
import { defineConfig } from 'vite';
import preact from '@preact/preset-vite';

// Two pages, both loaded by the Tauri app from ui/dist: the dashboard (index.html) and the live
// panel (panel.html). In development the app points its windows at this dev server.
export default defineConfig({
  plugins: [preact()],
  base: '/',
  // Tauri prints its own logs to the same terminal; keep Vite's screen-clearing out of the way.
  clearScreen: false,
  build: {
    outDir: 'dist',
    assetsDir: 'assets',
    // The app's CSP has no inline scripts, so keep the module preload polyfill out.
    modulePreload: { polyfill: false },
    sourcemap: false,
    rollupOptions: {
      input: {
        dashboard: 'index.html',
        panel: 'panel.html',
      },
    },
  },
  // The panel's skin contract test reads panel.css, legend.css and the skins' CSS as text (?raw);
  // Vitest blanks CSS it isn't told to keep.
  // Every test starts from the first-party providers' registry (test-setup.ts).
  test: { css: { include: [/\/panel\/(panel\.css|legend\.css|skins\/[\w-]+\.css)/] }, setupFiles: ['src/test-setup.ts'] },
  server: {
    host: '127.0.0.1',
    port: 5173,
    strictPort: true,
  },
});
