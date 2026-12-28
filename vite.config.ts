import tailwindcss from '@tailwindcss/vite'
import { defineConfig } from 'vite'
import react from '@vitejs/plugin-react'
import { VitePWA } from 'vite-plugin-pwa'

export default defineConfig({
  publicDir: 'web/public',
  plugins: [
    react(),
    tailwindcss(),
    VitePWA({
      injectRegister: 'script-defer',
      manifest: {
        id: '/',
        name: 'Picplat',
        short_name: 'Picplat',
        start_url: '/',
        scope: '/',
        display: 'standalone',
        background_color: '#faf8ef',
        theme_color: '#3d684c',
        icons: [
          { src: '/icon-192.png', sizes: '192x192', type: 'image/png' },
          { src: '/icon-512.png', sizes: '512x512', type: 'image/png' },
          { src: '/maskable-512.png', sizes: '512x512', type: 'image/png', purpose: 'maskable' },
        ],
      },
      workbox: {
        clientsClaim: true,
        cleanupOutdatedCaches: true,
        globPatterns: ['index.html', 'assets/*.{js,css,woff2}', 'apple-touch-icon.png', 'registerSW.js'],
        // Only the two app entry points can fall back to the shell. No runtime cache.
        navigateFallbackAllowlist: [/^\/(?:index\.html)?(?:\?.*)?$/],
      },
    }),
  ],
  build: {
    outDir: 'web/dist',
    emptyOutDir: true,
    rolldownOptions: {
      output: {
        codeSplitting: {
          groups: [
            { name: 'phosphor', test: /@phosphor-icons/ },
            { name: 'gsap', test: /node_modules\/gsap\// },
          ],
        },
      },
    },
  },
  server: {
    port: 5173,
    proxy: { '/api/': 'http://localhost:3000', '/i/': 'http://localhost:3000', '/v/': 'http://localhost:3000' },
  },
})
