import { defineConfig } from 'vitest/config';

// Business logic lives in Rust (cargo test); these cover the small presentation helpers and the
// release scripts. No DOM environment is needed.
export default defineConfig({
  test: {
    include: ['src/**/*.test.ts', 'scripts/release/*.test.mjs'],
    environment: 'node'
  }
});
