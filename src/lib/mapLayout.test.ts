import { describe, expect, it } from 'vitest';
import { mapLayout } from './mapLayout';
import type { TailscalePeer } from './types';

const p = (HostName: string, Online = true, RxBytes = 0) => ({ ID: HostName, HostName, DNSName: '', PublicKey: '', OS: 'linux', Online, RxBytes }) as TailscalePeer;

describe('mapLayout', () => {
  it('keeps positions when traffic or list order changes', () => {
    const a = mapLayout([p('a'), p('b'), p('c')]).nodes;
    const b = mapLayout([p('c', true, 9e9), p('a'), p('b')]).nodes;
    expect(b.map((n) => [n.peer.ID, n.x, n.y])).toEqual(a.map((n) => [n.peer.ID, n.x, n.y]));
  });
  it('drops offline devices first and says how many are hidden', () => {
    const { nodes, hidden } = mapLayout([p('off1', false), p('on1'), p('on2'), p('off2', false)], 3);
    expect(nodes.map((n) => n.peer.ID)).toEqual(['off1', 'on1', 'on2']);
    expect(hidden).toBe(1);
  });
  it('leaves room for the labels of a full map at the smallest window', () => {
    const { nodes } = mapLayout(Array.from({ length: 12 }, (_, i) => p(`d${i}`)));
    const [w, h] = [640, 340];
    for (const a of nodes) for (const b of nodes) if (a !== b) expect(Math.abs(a.x - b.x) * w / 100 >= 100 || Math.abs(a.y - b.y) * h / 100 >= 28).toBe(true);
    for (const n of nodes) expect(n.x > 8 && n.x < 92 && n.y > 6 && n.y < 88).toBe(true);
  });
  it('handles none and one', () => {
    expect(mapLayout([]).nodes).toEqual([]);
    expect(mapLayout([p('a')]).nodes).toHaveLength(1);
  });
});
