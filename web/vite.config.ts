import { fileURLToPath } from 'node:url'
import { defineConfig } from 'vite'
import react from '@vitejs/plugin-react'
import tailwind from '@tailwindcss/vite'

export default defineConfig({
  plugins: [react(), tailwind()],
  resolve: { alias: { 'rvfc-polyfill': fileURLToPath(new URL('./src/player/frames.ts', import.meta.url)) } },
  build: {
    outDir: 'dist',
    emptyOutDir: true,
    sourcemap: !!process.env.YORU_COVER,
    chunkSizeWarningLimit: 3600,
  },
  server: {
    port: 5173,
    proxy: {
      '/api': { target: 'http://127.0.0.1:4321', ws: true },
      '/callback': 'http://127.0.0.1:4321',
      '/mal': 'http://127.0.0.1:4321',
    },
  },
})
