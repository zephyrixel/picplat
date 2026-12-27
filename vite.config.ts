import { defineConfig } from 'vite'
import react from '@vitejs/plugin-react'
import { VitePWA } from 'vite-plugin-pwa'

export default defineConfig({
  publicDir: 'web/public',
  plugins: [
    react(),
    VitePWA({
      injectRegister: 'script-defer',
      manifest: {
        id: '/',
        name: 'Picplat',
        short_name: 'Picplat',
        start_url: '/',
        scope: '/',
        display: 'standalone',
        background_color: '#080b16',
        theme_color: '#0b1020',
        icons: [
          { src: '/icon-192.png', sizes: '192x192', type: 'image/png' },
          { src: '/icon-512.png', sizes: '512x512', type: 'image/png' },
          { src: '/maskable-512.png', sizes: '512x512', type: 'image/png', purpose: 'maskable' },
        ],
      },
      workbox: {
        clientsClaim: true,
        cleanupOutdatedCaches: true,
        globPatterns: ['index.html', 'assets/*.{js,css}', 'apple-touch-icon.png', 'registerSW.js'],
        // Only the two app entry points can fall back to the shell. No runtime cache.
        navigateFallbackAllowlist: [/^\/(?:index\.html)?(?:\?.*)?$/],
      },
    }),
  ],
  build: { outDir: 'web/dist', emptyOutDir: true },
  server: {
    port: 5173,
    proxy: { '/api/': 'http://localhost:3000', '/i/': 'http://localhost:3000', '/v/': 'http://localhost:3000' },
  },
})
