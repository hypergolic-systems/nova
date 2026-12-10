import { defineConfig } from 'vitest/config';
import { svelte } from '@sveltejs/vite-plugin-svelte';

// Core tests run in plain Node. The Svelte-binding test opts into happy-dom
// with a `@vitest-environment` docblock: under a DOM environment the Svelte
// plugin compiles `.svelte.ts` for the client and, with the `browser`
// condition, Svelte's client runtime is loaded, so effects actually run.
export default defineConfig({
  plugins: [svelte()],
  resolve: { conditions: ['browser'] },
  test: { include: ['test/**/*.test.ts'] },
});
