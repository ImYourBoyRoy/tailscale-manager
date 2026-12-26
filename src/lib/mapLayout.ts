// ./src/lib/mapLayout.ts
/* Where devices sit on the tailnet map: evenly around this device, in an order that does not depend on traffic,
 * so nothing jumps while you look at it. Presentation only. */

import type { TailscalePeer } from './types';

/** More than this and labels start to touch; the rest stay on the Devices page. */
export const MAP_LIMIT = 12;

export interface MapNode {
  peer: TailscalePeer;
  /** Percent of the map's width and height. */
  x: number;
  y: number;
}

/** Online devices are kept first when there are too many; positions then follow the name. */
export function mapLayout(peers: readonly TailscalePeer[], limit = MAP_LIMIT): { nodes: MapNode[]; hidden: number } {
  const byName = (a: TailscalePeer, b: TailscalePeer) => a.HostName.localeCompare(b.HostName) || a.ID.localeCompare(b.ID);
  const kept = [...peers].sort((a, b) => Number(b.Online === true) - Number(a.Online === true) || byName(a, b)).slice(0, limit).sort(byName);
  const nodes = kept.map((peer, i) => {
    // Half a step off the vertical: the space straight above and below this device stays free for its label.
    const angle = ((i + 0.5) / kept.length) * 2 * Math.PI - Math.PI / 2;
    const round = (n: number) => Math.round(n * 100) / 100;
    return { peer, x: round(50 + 39 * Math.cos(angle)), y: round(48 + 35 * Math.sin(angle)) };
  });
  return { nodes, hidden: peers.length - kept.length };
}
