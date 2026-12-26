import { describe, expect, it } from 'vitest';
import { devicesCsv, matchesSearch, rowFromSnapshot, type DeviceRow } from './deviceRows';

const row = (over: Partial<DeviceRow> = {}): DeviceRow => ({ ID: 'n1', PublicKey: '', HostName: 'nas', DNSName: 'nas.x.ts.net.', OS: 'linux', Online: true, TailscaleIPs: ['100.64.0.1', 'fd7a::1'], Tags: ['tag:web'], ...over });

describe('device rows', () => {
  it('finds a device by name, address, system, tag or account', () => {
    for (const q of ['', 'nas', '64.0.1', 'fd7a', 'linux', 'tag:web', 'work']) expect(matchesSearch(row({ _acct: 'Work' }), q)).toBe(true);
    expect(matchesSearch(row(), 'laptop')).toBe(false);
  });
  it('gives snapshot rows an ID of their own', () => {
    const sp = { host_name: 'nas', dns_name: 'nas.y.ts.net.', os: 'linux', tailscale_ips: ['100.64.0.9'], tags: [], primary_routes: [], online: true, exit_node_option: false, expired: false, key_expiry: null, last_seen: null };
    const r = rowFromSnapshot({ key: 'k', id: 'i', name: 'Work' }, 5, sp, false);
    expect(r).toMatchObject({ ID: 'snap:k:nas.y.ts.net.:100.64.0.9', _stale: true, _acct: 'Work', _syncedAt: 5 });
  });
  it('writes CSV with quoted cells and no live formulas', () => {
    const [head, line] = devicesCsv([row({ HostName: '=HYPERLINK("x")', _acct: 'a,b' })]).split('\r\n');
    expect(head.startsWith('"Name","DNS name"')).toBe(true);
    expect(line.startsWith(`"'=HYPERLINK(""x"")","nas.x.ts.net","100.64.0.1 fd7a::1","Linux","yes"`)).toBe(true);
    expect(line.endsWith('"a,b"')).toBe(true);
  });
});
