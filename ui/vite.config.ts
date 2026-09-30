import { defineConfig } from 'vitest/config'
import react from '@vitejs/plugin-react'
import { readFileSync } from 'node:fs'
import { fileURLToPath } from 'node:url'
import type { Plugin } from 'vite'

function replaySeedPlugin(): Plugin {
  return {
    name: 'tasty6-replay-seed',
    apply: 'build',
    buildStart() {
      this.emitFile({
        type: 'asset',
        fileName: 'replay-view.json',
        source: readFileSync(fileURLToPath(new URL('./public/replay-view.json', import.meta.url))),
      })
    },
  }
}

export default defineConfig(({ command }) => ({
  publicDir: command === 'build' ? false : 'public',
  plugins: [react(), replaySeedPlugin()],
  server: {
    host: '127.0.0.1',
    port: 4173,
    strictPort: true,
    proxy: {
      '/api': 'http://127.0.0.1:4174',
      '/projection-api': 'http://127.0.0.1:4175',
      '/operator-api': 'http://127.0.0.1:4175',
    },
  },
  preview: {
    host: '127.0.0.1',
    port: 4173,
    strictPort: true,
  },
  test: {
    environment: 'jsdom',
    setupFiles: './tests/setup.ts',
    exclude: ['tests/e2e/**', 'node_modules/**', 'dist/**'],
    css: true,
  },
}))
