/// <reference types="node" />
import adapter from '@sveltejs/adapter-static'
import { sveltekit } from '@sveltejs/kit/vite'
import tailwindcss from '@tailwindcss/vite'
import { defineConfig } from 'vitest/config'

// The relay that `vite dev` sends /api to. The dashboard and the API share an
// origin in production, so the session cookie needs no CORS; the proxy keeps
// that true in development.
const relayUrl = process.env.SYNCDEN_RELAY_URL ?? 'http://localhost:9999'

export default defineConfig({
  plugins: [
    tailwindcss(),
    sveltekit({
      compilerOptions: {
        // Runes everywhere but in third-party components, which may predate
        // them.
        runes: ({ filename }) => (filename.split(/[/\\]/).includes('node_modules') ? undefined : true),
      },
      // A single-page app: the relay serves the build under /dashboard/, the
      // files as they are and 200.html for every page path.
      adapter: adapter({ fallback: '200.html' }),
      paths: { base: '/dashboard' },
    }),
  ],
  server: {
    proxy: { '/api': relayUrl },
  },
  test: {
    include: ['src/**/*.test.ts'],
    environment: 'node',
  },
})
