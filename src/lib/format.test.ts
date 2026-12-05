import { describe, expect, it } from 'vitest';
import { daysUntil, formatBytes, formatLatency, isUnset, keyExpiry, osLabel, relativeTime, shortName, toMs } from './format';
import { sorted } from './collections';

const NOW = Date.UTC(2026, 11, 4, 12, 0, 0);
const iso = (offsetMs: number) => new Date(NOW + offsetMs).toISOString();
const DAY = 86_400_000;

describe('formatBytes', () => {
  it('scales units', () => {
    expect(formatBytes(0)).toBe('0 B');
    expect(formatBytes(undefined)).toBe('0 B');
    expect(formatBytes(512)).toBe('512 B');
    expect(formatBytes(1536)).toBe('1.5 KB');
    expect(formatBytes(5 * 1024 ** 3)).toBe('5.0 GB');
    expect(formatBytes(150 * 1024 ** 2)).toBe('150 MB');
  });
});

describe('time helpers', () => {
  it('treats Go zero time as unset', () => {
    expect(isUnset('0001-01-01T00:00:00Z')).toBe(true);
    expect(isUnset(undefined)).toBe(true);
    expect(isUnset(iso(0))).toBe(false);
  });

  it('formats relative time', () => {
    expect(relativeTime('0001-01-01T00:00:00Z', NOW)).toBe('never');
    expect(relativeTime(iso(-10_000), NOW)).toBe('just now');
    expect(relativeTime(iso(-3 * 3_600_000), NOW)).toMatch(/3 hr/);
    expect(relativeTime(iso(2 * DAY), NOW)).toMatch(/2 days|in 2/);
  });

  it('counts whole days until a date', () => {
    expect(daysUntil(iso(3.4 * DAY), NOW)).toBe(3);
    expect(daysUntil(iso(-0.2 * DAY), NOW)).toBe(-1);
    expect(daysUntil('0001-01-01T00:00:00Z', NOW)).toBeNull();
  });

  it('labels key expiry by urgency', () => {
    expect(keyExpiry(iso(200 * DAY), false, NOW)?.tone).toBe('muted');
    expect(keyExpiry(iso(3.4 * DAY), false, NOW)).toEqual({ label: 'Expires in 3d', tone: 'warn' });
    expect(keyExpiry(iso(0.2 * DAY), false, NOW)?.tone).toBe('danger');
    expect(keyExpiry(iso(-3 * DAY), false, NOW)?.label).toBe('Key expired');
    expect(keyExpiry(iso(100 * DAY), true, NOW)?.label).toBe('Key expired');
    expect(keyExpiry(undefined)).toBeNull();
  });
});

describe('naming and numbers', () => {
  it('maps OS names', () => {
    expect(osLabel('darwin')).toBe('macOS');
    expect(osLabel('LINUX')).toBe('Linux');
    expect(osLabel('')).toBe('Unknown');
    expect(osLabel('plan9')).toBe('plan9');
  });

  it('shortens MagicDNS names', () => {
    expect(shortName('nas.tail1234.ts.net.', 'x')).toBe('nas');
    expect(shortName('', 'fallback')).toBe('fallback');
  });

  it('formats latency and converts netcheck values', () => {
    expect(formatLatency(null)).toBe('–');
    expect(formatLatency(4.2)).toBe('4.2 ms');
    expect(formatLatency(41.9)).toBe('42 ms');
    expect(toMs(18_400_000)).toBeCloseTo(18.4);
    expect(toMs(25)).toBe(25);
    expect(toMs(0)).toBeNull();
    expect(toMs('x')).toBeNull();
  });
});

describe('sorted', () => {
  it('returns a new array and leaves the input alone', () => {
    const input = [3, 1, 2];
    const out = sorted(input, (a, b) => a - b);
    expect(out).toEqual([1, 2, 3]);
    expect(input).toEqual([3, 1, 2]);
  });
});
