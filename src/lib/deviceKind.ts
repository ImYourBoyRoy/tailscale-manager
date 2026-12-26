// ./src/lib/deviceKind.ts
/* Which picture stands for a device. A guess from what the device reports about itself, for looks only. */

import type { TailscalePeer } from './types';

export type DeviceKind = 'phone' | 'tablet' | 'tv' | 'laptop' | 'server' | 'desktop';

export function deviceKind(p: Pick<TailscalePeer, 'OS' | 'HostName' | 'Tags' | 'PrimaryRoutes' | 'ExitNodeOption'>): DeviceKind {
  const os = p.OS.toLowerCase();
  const name = p.HostName.toLowerCase();
  if (os === 'tvos' || /\btv\b|appletv|shield/.test(name)) return 'tv';
  if (/ipad|tablet/.test(name)) return 'tablet';
  if (os === 'ios' || os === 'android') return 'phone';
  if (/laptop|book|thinkpad/.test(name)) return 'laptop';
  if (p.Tags?.length || p.PrimaryRoutes?.length || p.ExitNodeOption || /\b(nas|server|srv|vps)\b/.test(name)) return 'server';
  return os === 'macos' || os === 'darwin' ? 'laptop' : 'desktop';
}
