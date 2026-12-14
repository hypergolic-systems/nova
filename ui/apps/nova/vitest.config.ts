// The app's tests. Its own config, so the library build and the dev-server
// plugins in vite.config.ts stay out.
//
// Most are of pure logic (src/design, src/staging, src/vessel) and run in
// plain Node. The few that mount a component opt into happy-dom with a
// `@vitest-environment` docblock; the Svelte plugin and the `browser`
// condition are for them (under a DOM environment Svelte's client runtime
// is loaded, so effects run).
import { defineConfig } from 'vitest/config';
import { svelte } from '@sveltejs/vite-plugin-svelte';

export default defineConfig({
  plugins: [svelte()],
  resolve: { conditions: ['browser'] },
  test: { include: ['src/**/*.test.ts'], environment: 'node' },
});
