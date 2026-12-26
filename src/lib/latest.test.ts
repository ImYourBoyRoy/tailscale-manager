import { expect, it } from 'vitest';
import { latest } from './latest';

it('only the newest call is current', () => {
  const begin = latest();
  const first = begin();
  expect(first()).toBe(true);
  const second = begin();
  expect(first()).toBe(false);
  expect(second()).toBe(true);
});
