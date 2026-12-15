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
import { fileURLToPath } from 'node:url';

export default defineConfig({
  plugins: [svelte()],
  // @dragonglass/instruments brings its 3-D instruments (three, threlte),
  // which do not load here: what the components under test take from it
  // (the context menu) is a plain stand-in.
  resolve: {
    conditions: ['browser'],
    alias: { '@dragonglass/instruments': fileURLToPath(new URL('./src/test/instruments-stub.ts', import.meta.url)) },
  },
  test: { include: ['src/**/*.test.ts'], environment: 'node' },
});
