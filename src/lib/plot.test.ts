import { describe, expect, it } from 'vitest';
import { linePath, nearest, niceMax, xPositions } from './plot';

describe('plot', () => {
  it('rounds the scale up to 1, 2, 5 or 10', () => {
    expect([0, 11, 21, 51, 100].map((n) => niceMax(n, 10))).toEqual([10, 20, 50, 100, 100]);
  });
  it('keeps byte scales round in the unit they are shown in', () => {
    expect(niceMax(3 * 1024 ** 2, 1024, true)).toBe(5 * 1024 ** 2);
    expect(niceMax(0, 1024, true)).toBe(1024);
  });
  it('puts the newest reading at the right edge', () => {
    expect(xPositions([0, 30, 60], 60)).toEqual([0, 50, 100]);
    expect(xPositions([0, 30], 60)).toEqual([50, 100]);
    expect(xPositions([5], 60)).toEqual([100]);
    expect(xPositions([], 60)).toEqual([]);
  });
  it('leaves a gap where a value is missing', () => {
    expect(linePath([0, 50, 100], [0, null, 10], 10)).toBe('M0 100M100 0');
    expect(linePath([0, 100], [5, 10], 10)).toBe('M0 50L100 0');
  });
  it('finds the closest reading', () => {
    expect(nearest([0, 40, 100], 65)).toBe(1);
  });
});
