// ./src/lib/latest.ts
/* Keeps a slow answer from overwriting a newer one: `const current = begin()` before the call, `if (!current()) return` after it. */

export function latest(): () => () => boolean {
  let newest = 0;
  return () => {
    const mine = ++newest;
    return () => mine === newest;
  };
}
