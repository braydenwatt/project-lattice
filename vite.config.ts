import { rmSync } from 'node:fs'
import { defineConfig } from 'vite'
import react from '@vitejs/plugin-react'

export default defineConfig({
  plugins: [
    react(),
    {
      name: 'native-terrain-resources',
      apply: 'build',
      closeBundle() {
        // The native renderer reads the export from Tauri resources.
        for (const entry of ['tiles', 'textures.json.gz', 'settings.json', 'terrain-materials.json', 'terrain-spans.json.gz', 'terrain-spans-fine.json.gz', 'terrain-spans-fine-y2.json.gz', 'terrain-surfaces.bin.gz']) {
          rmSync(new URL(`./dist/world/forever/${entry}`, import.meta.url), { recursive: true, force: true })
        }
      },
    },
  ],
  clearScreen: false,
  server: { host: '127.0.0.1', port: 1420, strictPort: true },
})
