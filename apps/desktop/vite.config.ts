import { defineConfig } from 'vitest/config';
import { svelte } from '@sveltejs/vite-plugin-svelte';

export default defineConfig(({ mode }) => ({
  plugins: [svelte()],
  build: {
    rollupOptions: {
      // The mini window is a second page in the same bundle.
      input: {
        main: 'index.html',
        mini: 'mini.html',
      },
    },
  },
  clearScreen: false,
  server: { port: 1420, strictPort: true },
  // Svelte must resolve its browser build under jsdom, otherwise mount() is unavailable.
  resolve: mode === 'test' ? { conditions: ['browser'] } : undefined,
  test: {
    environment: 'jsdom',
    include: ['src/**/*.test.ts'],
    setupFiles: ['src/test/setup.ts'],
    globals: false,
  },
}));
