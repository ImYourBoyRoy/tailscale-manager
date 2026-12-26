import { describe, expect, it } from 'vitest';
import { deviceKind } from './deviceKind';

const kind = (OS: string, HostName: string, more = {}) => deviceKind({ OS, HostName, ...more });

describe('deviceKind', () => {
  it('tells phones, tablets and televisions apart', () => {
    expect(kind('iOS', 'iphone')).toBe('phone');
    expect(kind('iOS', 'Sams-iPad')).toBe('tablet');
    expect(kind('android', 'living-room-tv')).toBe('tv');
    expect(kind('android', 'pixel')).toBe('phone');
  });
  it('shows infrastructure as a server', () => {
    expect(kind('linux', 'box', { Tags: ['tag:web'] })).toBe('server');
    expect(kind('linux', 'box', { ExitNodeOption: true })).toBe('server');
    expect(kind('linux', 'nas')).toBe('server');
  });
  it('falls back to a computer', () => {
    expect(kind('windows', 'win-laptop')).toBe('laptop');
    expect(kind('macOS', 'studio')).toBe('laptop');
    expect(kind('linux', 'workstation')).toBe('desktop');
    expect(kind('', '')).toBe('desktop');
  });
});
