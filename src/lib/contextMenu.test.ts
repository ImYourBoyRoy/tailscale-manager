// ./src/lib/contextMenu.test.ts
import { describe, expect, it, vi } from 'vitest';
import { buildMenu, type MenuActions, type MenuInput } from './contextMenu';
import type { TailscalePeer } from './types';

const peer = (over: Partial<TailscalePeer> = {}): TailscalePeer =>
  ({ ID: 'n1', HostName: 'laptop', DNSName: 'laptop.example.ts.net.', Online: true, TailscaleIPs: ['100.64.0.2'], ExitNodeOption: true, ExitNode: false, ...over }) as TailscalePeer;

const base: MenuInput = { selection: '', copy: null, peer: null, favorite: false, view: 'settings', running: true, filesWaiting: 0, exitNode: null };

const actions = (): MenuActions => ({
  copy: vi.fn(),
  device: vi.fn(),
  toggleFavorite: vi.fn(),
  refresh: vi.fn(),
  toggleConnection: vi.fn(),
  receiveFiles: vi.fn(),
  stopExitNode: vi.fn(),
  checkAppUpdate: vi.fn(),
  openPalette: vi.fn()
});

const labels = (items: ReturnType<typeof buildMenu>) => items.filter((i) => !i.separator).map((i) => i.label);

describe('right-click menu', () => {
  it('never offers web page actions, only app ones', () => {
    for (const view of ['overview', 'devices', 'settings', 'updates', 'agents'] as const) {
      const l = labels(buildMenu({ ...base, view }, actions())).join('|');
      expect(l).not.toMatch(/Reload|Back|Forward|Inspect|Save|Print|View source/i);
    }
  });

  it('a plain page gets Refresh and the palette, separated', () => {
    const items = buildMenu(base, actions());
    expect(labels(items)).toEqual(['Refresh', 'Command palette…']);
    expect(items.filter((i) => i.separator)).toHaveLength(1);
  });

  it('selected text comes first as Copy', () => {
    const a = actions();
    const items = buildMenu({ ...base, selection: 'hello' }, a);
    expect(items[0].label).toBe('Copy');
    items[0].run!();
    expect(a.copy).toHaveBeenCalledWith('hello', 'Copied');
  });

  it('an element that offers a value gets a labelled Copy', () => {
    const a = actions();
    const items = buildMenu({ ...base, copy: { value: 'https://x.ts.net', label: 'address' } }, a);
    expect(labels(items)[0]).toBe('Copy address');
    items[0].run!();
    expect(a.copy).toHaveBeenCalledWith('https://x.ts.net', 'Address copied');
  });

  it('an online device row offers its device actions and a favourite toggle', () => {
    const l = labels(buildMenu({ ...base, peer: peer(), view: 'devices' }, actions()));
    expect(l).toEqual(expect.arrayContaining(['Ping', 'Copy IP address', 'Send file…', 'Use as exit node', 'Add to favourites']));
    expect(labels(buildMenu({ ...base, peer: peer(), favorite: true }, actions()))).toContain('Remove from favourites');
  });

  it('offers SSH only for a device that accepts it', () => {
    expect(labels(buildMenu({ ...base, peer: peer(), ssh: true }, actions()))).toContain('Open SSH in terminal');
    expect(labels(buildMenu({ ...base, peer: peer() }, actions()))).not.toContain('Open SSH in terminal');
  });

  it('an offline device cannot be pinged, sent a file or used as an exit node', () => {
    const l = labels(buildMenu({ ...base, peer: peer({ Online: false }) }, actions()));
    expect(l).not.toContain('Ping');
    expect(l).not.toContain('Send file…');
    expect(l).not.toContain('Use as exit node');
    expect(l).toContain('Copy IP address');
  });

  it('device entries run the matching action for that device', () => {
    const a = actions();
    const p = peer();
    const items = buildMenu({ ...base, peer: p }, a);
    items.find((i) => i.label === 'Ping')!.run!();
    expect(a.device).toHaveBeenCalledWith('ping', p);
    items.find((i) => i.label === 'Add to favourites')!.run!();
    expect(a.toggleFavorite).toHaveBeenCalledWith('n1');
  });

  it('page entries follow the open page', () => {
    expect(labels(buildMenu({ ...base, view: 'overview', running: false }, actions()))).toContain('Connect Tailscale');
    expect(labels(buildMenu({ ...base, view: 'devices', running: true }, actions()))).toContain('Disconnect Tailscale');
    expect(labels(buildMenu({ ...base, view: 'devices', filesWaiting: 2 }, actions()))).toContain('Receive 2 waiting files');
    expect(labels(buildMenu({ ...base, view: 'devices', filesWaiting: 1 }, actions()))).toContain('Receive 1 waiting file');
    expect(labels(buildMenu({ ...base, view: 'settings', filesWaiting: 2 }, actions()))).not.toContain('Receive 2 waiting files');
    expect(labels(buildMenu({ ...base, view: 'exitnodes', exitNode: 'relay' }, actions()))).toContain('Stop using exit node (relay)');
    expect(labels(buildMenu({ ...base, view: 'updates' }, actions()))).toContain('Check for updates');
    expect(labels(buildMenu({ ...base, view: 'settings' }, actions()))).not.toContain('Check for updates');
  });

  it('has no stray or doubled separators', () => {
    const items = buildMenu({ ...base, selection: 'x', copy: { value: 'v', label: 'name' }, peer: peer(), view: 'devices' }, actions());
    expect(items[0].separator).not.toBe(true);
    expect(items[items.length - 1].separator).not.toBe(true);
    items.forEach((it, i) => {
      if (it.separator) expect(items[i - 1]?.separator).not.toBe(true);
    });
  });
});
