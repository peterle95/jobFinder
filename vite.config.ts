import { defineConfig } from 'vitest/config';

export default defineConfig({
  clearScreen: false,
  // Avoid crawling Rust build HTML and watching generated visual-check artifacts.
  optimizeDeps: { entries: ['index.html'] },
  server: { watch: { ignored: ['**/src-tauri/**', '**/test-results/**'] } },
  test: { environment: 'jsdom', include: ['src/**/*.test.tsx'] },
});
