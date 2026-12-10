import { defineConfig } from 'vite'
import { svelte } from '@sveltejs/vite-plugin-svelte'
import tailwindcss from '@tailwindcss/vite'

// Tauri-tuned Vite config. The dev server runs on a fixed port that
// tauri.conf.json's build.devUrl points at; HMR and the build target are
// adjusted for the embedded webview. The host bridge is `src/lib/api/client.ts`.
const host = process.env.TAURI_DEV_HOST

export default defineConfig({
  plugins: [svelte(), tailwindcss()],
  // Prevent Vite from clearing Tauri's Rust build output.
  clearScreen: false,
  server: {
    port: 1420,
    strictPort: true,
    host: host || false,
    hmr: host
      ? { protocol: 'ws', host, port: 1421 }
      : undefined,
    watch: {
      // Don't watch the Rust host crate from the frontend dev server.
      ignored: ['**/src-tauri/**'],
    },
  },
  envPrefix: ['VITE_', 'TAURI_ENV_*'],
  build: {
    // The macOS webview is modern WebKit; match Tauri's default targets.
    target: 'safari15',
    // Vite's own minifier, off in a debug build so the webview's devtools read
    // the source.
    minify: !process.env.TAURI_ENV_DEBUG,
    sourcemap: !!process.env.TAURI_ENV_DEBUG,
  },
})
