// ./src/lib/collections.ts
// Small array helpers that avoid ES2023+ runtime APIs (toSorted, toReversed, ...) so the UI keeps
// working on older WebViews. Keep this file dependency-free.

/** Returns a sorted copy; never mutates the input (replacement for Array.prototype.toSorted). */
export function sorted<T>(items: readonly T[], compare: (a: T, b: T) => number): T[] {
  return [...items].sort(compare);
}
