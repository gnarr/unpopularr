import { defineConfig } from 'vitest/config'
import type { Plugin } from 'vite'
import react from '@vitejs/plugin-react'
import tailwindcss from '@tailwindcss/vite'
import { VitePWA } from 'vite-plugin-pwa'

function preserveDistGitkeep(): Plugin {
  return {
    name: 'preserve-dist-gitkeep',
    apply: 'build' as const,
    generateBundle() {
      this.emitFile({ type: 'asset', fileName: '.gitkeep', source: '' })
    },
  }
}

// The dev server proxies the API to the running Rust backend so the browser
// only ever talks to one origin — no CORS needed in dev or prod.
export default defineConfig({
  plugins: [
    react(),
    tailwindcss(),
    preserveDistGitkeep(),
    VitePWA({
      strategies: 'injectManifest',
      filename: 'sw.ts',
      srcDir: 'src',
      injectRegister: false,
      injectManifest: { globPatterns: ['**/*.{js,css,html,woff2}'] },
      includeAssets: ['apple-touch-icon.png'],
      manifest: {
        id: '/',
        name: 'unpopularr',
        short_name: 'unpopularr',
        description: 'Browse your media library, playback activity, and Refetch scores.',
        lang: 'en',
        start_url: '/',
        scope: '/',
        display: 'standalone',
        theme_color: '#0c0e14',
        background_color: '#0c0e14',
        icons: [
          { src: '/icon-192.png', sizes: '192x192', type: 'image/png' },
          { src: '/icon-512.png', sizes: '512x512', type: 'image/png' },
          { src: '/icon-maskable.png', sizes: '512x512', type: 'image/png', purpose: 'maskable' },
        ],
        shortcuts: [{ name: 'Activity', url: '/activity' }],
      },
    }),
  ],
  server: {
    port: 5173,
    proxy: {
      '/api': { target: 'http://127.0.0.1:3000' },
    },
  },
  build: {
    emptyOutDir: true,
  },
  test: {
    environment: 'node',
  },
})
