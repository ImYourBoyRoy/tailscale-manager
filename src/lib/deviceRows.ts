// ./src/lib/deviceRows.ts
/* A row of the device list: a live device of the connected account, or a snapshot of another account's device. */

import { formatBytes, osLabel } from './format';
import type { SnapshotPeer, TailscalePeer } from './types';

export type DeviceRow = TailscalePeer & {
  _self?: boolean;
  /** Name, id and key of the account it belongs to. */
  _acct?: string;
  _acctId?: string;
  /** Not live: last known (or read through the API) while another account is connected. */
  _stale?: boolean;
  _api?: boolean;
  _syncedAt?: number;
};

export function rowFromSnapshot(account: { key: string; id: string; name: string }, syncedAt: number, sp: SnapshotPeer, api: boolean): DeviceRow {
  return {
    ID: `snap:${account.key}:${sp.dns_name || sp.host_name}:${sp.tailscale_ips[0] ?? ''}`,
    PublicKey: '',
    HostName: sp.host_name,
    DNSName: sp.dns_name,
    OS: sp.os,
    TailscaleIPs: sp.tailscale_ips,
    Tags: sp.tags,
    PrimaryRoutes: sp.primary_routes,
    Online: sp.online,
    ExitNodeOption: sp.exit_node_option,
    Expired: sp.expired,
    KeyExpiry: sp.key_expiry ?? undefined,
    LastSeen: sp.last_seen ?? undefined,
    _acct: account.name,
    _acctId: account.id,
    _stale: true,
    _api: api,
    _syncedAt: syncedAt
  };
}

/** Whether a row matches the search box: name, address, system, tag or account. `q` is trimmed and lower case. */
export function matchesSearch(p: DeviceRow, q: string): boolean {
  if (!q) return true;
  return [p.HostName, p.DNSName, osLabel(p.OS), p._acct ?? '', ...(p.Tags ?? []), ...(p.TailscaleIPs ?? [])].some((t) => t.toLowerCase().includes(q));
}

/** A cell that starts like a formula is run by spreadsheets; device names are chosen by other people. */
const cell = (v: string) => `"${(/^[=+\-@\t\r]/.test(v) ? `'${v}` : v).replace(/"/g, '""')}"`;

/** The list as CSV, for a spreadsheet or a ticket. */
export function devicesCsv(rows: readonly DeviceRow[]): string {
  const head = ['Name', 'DNS name', 'Addresses', 'System', 'Online', 'Tags', 'Subnet routes', 'Received', 'Sent', 'Last seen', 'Key expiry', 'Account'];
  const lines = rows.map((p) =>
    [
      p.HostName,
      p.DNSName.replace(/\.$/, ''),
      (p.TailscaleIPs ?? []).join(' '),
      osLabel(p.OS),
      p._stale && !p._api ? 'unknown' : p.Online ? 'yes' : 'no',
      (p.Tags ?? []).join(' '),
      (p.PrimaryRoutes ?? []).join(' '),
      p._stale ? '' : formatBytes(p.RxBytes),
      p._stale ? '' : formatBytes(p.TxBytes),
      p.LastSeen?.startsWith('0001-') ? '' : (p.LastSeen ?? ''),
      p.KeyExpiry?.startsWith('0001-') ? '' : (p.KeyExpiry ?? ''),
      p._acct ?? ''
    ]
      .map(cell)
      .join(',')
  );
  return [head.map(cell).join(','), ...lines].join('\r\n');
}
