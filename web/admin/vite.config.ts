/// <reference types="node" />
import adapter from '@sveltejs/adapter-static'
import { sveltekit } from '@sveltejs/kit/vite'
import tailwindcss from '@tailwindcss/vite'
import { defineConfig } from 'vitest/config'

// The relay that `vite dev` sends /api to, and the console's host on it
// (ADMIN_HOST): the relay serves the console's API only to requests for that
// host, so the proxy names it in each request's Host.
const relayUrl = process.env.SYNCDEN_RELAY_URL ?? 'http://localhost:9999'
const adminHost = process.env.SYNCDEN_ADMIN_HOST ?? 'admin.localhost'

export default defineConfig({
  plugins: [
    tailwindcss(),
    sveltekit({
      compilerOptions: {
        // Runes everywhere but in third-party components, which may predate
        // them.
        runes: ({ filename }) => (filename.split(/[/\\]/).includes('node_modules') ? undefined : true),
      },
      // A single-page app at the root of its own host: the relay serves the
      // files as they are and 200.html for every page path, and only to an
      // operator; anyone else gets static/sign-in.html.
      adapter: adapter({ fallback: '200.html' }),
    }),
  ],
  server: {
    port: 5174,
    // changeOrigin would replace the Host the relay routes on.
    proxy: { '/api': { target: relayUrl, headers: { host: adminHost } } },
  },
  test: {
    include: ['src/**/*.test.ts'],
    environment: 'node',
  },
})
