import { defineConfig } from 'vitest/config';

export default defineConfig({
  clearScreen: false,
  test: { environment: 'jsdom', include: ['src/**/*.test.tsx'] },
});
