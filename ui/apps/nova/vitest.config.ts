// Tests of the UI's pure logic (src/design). Its own config, so the
// library build and the dev-server plugins in vite.config.ts stay out.
import { defineConfig } from 'vitest/config';

export default defineConfig({
  test: { include: ['src/**/*.test.ts'], environment: 'node' },
});
