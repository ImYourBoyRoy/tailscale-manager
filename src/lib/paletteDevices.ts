// ./src/lib/paletteDevices.ts
/*
 * Which per-device commands the command palette offers, and how many it shows. Presentation only: every
 * command maps to an action that already exists (ping, copy, send file, exit node); this decides which of
 * them make sense for a device (an offline device cannot be pinged or sent a file) and bounds the list.
 */

import type { TailscalePeer } from './types';

export type DeviceAction = 'details' | 'ssh' | 'ping' | 'copy-ip' | 'copy-name' | 'send' | 'use-exit';

export interface DeviceCommandSpec {
  id: string;
  label: string;
  hint: string;
  action: DeviceAction;
  peer: TailscalePeer;
}

/** Most per-device commands shown at once, so a large tailnet cannot bury the page commands. */
export const MAX_DEVICE_RESULTS = 12;

const byOnlineThenName = (a: TailscalePeer, b: TailscalePeer) => Number(b.Online === true) - Number(a.Online === true) || a.HostName.localeCompare(b.HostName);

/** The MagicDNS name without the trailing dot, or the host name when there is none. */
export const deviceName = (p: TailscalePeer) => p.DNSName.replace(/\.$/, '') || p.HostName;

/** Every per-device command that applies, devices online first, then by name. */
export function deviceCommandSpecs(peers: readonly TailscalePeer[], offersSsh: (p: TailscalePeer) => boolean = () => false): DeviceCommandSpec[] {
  const out: DeviceCommandSpec[] = [];
  for (const peer of [...peers].sort(byOnlineThenName)) {
    const online = peer.Online === true;
    const hasIp = (peer.TailscaleIPs?.length ?? 0) > 0;
    const add = (action: DeviceAction, label: string, hint = 'Device') => out.push({ id: `dev:${peer.ID}:${action}`, label, hint, action, peer });
    add('details', `Show details of ${peer.HostName}`);
    if (online && offersSsh(peer)) add('ssh', `Open SSH session with ${peer.HostName}`, 'Terminal');
    if (online && hasIp) add('ping', `Ping ${peer.HostName}`);
    if (hasIp) add('copy-ip', `Copy IP of ${peer.HostName}`);
    add('copy-name', `Copy name of ${peer.HostName}`);
    if (online && hasIp && !peer.NoFileSharingReason) add('send', `Send file to ${peer.HostName}`);
    if (online && hasIp && peer.ExitNodeOption === true && peer.ExitNode !== true) add('use-exit', `Use ${peer.HostName} as exit node`, 'Exit node');
  }
  return out;
}

/** Lower-cased words of a search box. */
export const queryWords = (query: string): string[] => query.toLowerCase().split(/\s+/).filter(Boolean);

/** Whether every word appears somewhere in the label. */
export const matchesWords = (label: string, words: readonly string[]): boolean => {
  const l = label.toLowerCase();
  return words.every((w) => l.includes(w));
};

/**
 * Per-device commands for a query: none for an empty query (the page commands are what people expect to
 * see), otherwise the first `limit` matches.
 */
export function matchingDeviceCommands(specs: readonly DeviceCommandSpec[], words: readonly string[], limit = MAX_DEVICE_RESULTS): DeviceCommandSpec[] {
  if (words.length === 0) return [];
  const out: DeviceCommandSpec[] = [];
  for (const spec of specs) {
    if (!matchesWords(spec.label, words)) continue;
    out.push(spec);
    if (out.length >= limit) break;
  }
  return out;
}
