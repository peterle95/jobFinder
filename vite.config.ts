import { defineConfig } from 'vitest/config';

export default defineConfig({
  clearScreen: false,
  server: { watch: { ignored: ['**/src-tauri/target/**'] } },
  test: { environment: 'jsdom', include: ['src/**/*.test.tsx'] },
});
