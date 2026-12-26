import { describe, expect, it } from 'vitest';
import { MAX_DEVICE_RESULTS, deviceCommandSpecs, deviceName, matchesWords, matchingDeviceCommands, queryWords } from './paletteDevices';
import type { TailscalePeer } from './types';

const peer = (name: string, over: Partial<TailscalePeer> = {}): TailscalePeer => ({
  ID: `n${name}`,
  PublicKey: `k${name}`,
  HostName: name,
  DNSName: `${name}.x.ts.net.`,
  OS: 'linux',
  Online: true,
  TailscaleIPs: ['100.64.0.1'],
  ...over
});

const labels = (peers: TailscalePeer[]) => deviceCommandSpecs(peers).map((s) => s.label);

describe('deviceCommandSpecs', () => {
  it('offers ping, copy, send and (for exit nodes) use-as-exit for an online device', () => {
    expect(labels([peer('nas', { ExitNodeOption: true })])).toEqual([
      'Show details of nas',
      'Ping nas',
      'Copy IP of nas',
      'Copy name of nas',
      'Send file to nas',
      'Use nas as exit node'
    ]);
  });

  it('leaves out what cannot work on an offline device', () => {
    expect(labels([peer('old', { Online: false, ExitNodeOption: true })])).toEqual(['Show details of old', 'Copy IP of old', 'Copy name of old']);
  });

  it('does not offer a file send to a device that cannot receive files', () => {
    expect(labels([peer('tv', { NoFileSharingReason: 'device is owned by another user' })])).not.toContain('Send file to tv');
  });

  it('offers an SSH session only where the device accepts one and is online', () => {
    const l = (p: TailscalePeer) => deviceCommandSpecs([p], () => true).map((s) => s.label);
    expect(l(peer('nas'))).toContain('Open SSH session with nas');
    expect(l(peer('nas', { Online: false }))).not.toContain('Open SSH session with nas');
    expect(labels([peer('nas')])).not.toContain('Open SSH session with nas');
  });

  it('does not offer to use the exit node that is already in use', () => {
    expect(labels([peer('vps', { ExitNodeOption: true, ExitNode: true })])).not.toContain('Use vps as exit node');
  });

  it('skips address commands for a device without an address', () => {
    expect(labels([peer('ghost', { TailscaleIPs: [] })])).toEqual(['Show details of ghost', 'Copy name of ghost']);
  });

  it('lists online devices first, then by name, and gives ids that are unique', () => {
    const specs = deviceCommandSpecs([peer('zed'), peer('alpha', { Online: false }), peer('beta')]);
    const names = specs.filter((s) => s.action === 'copy-name').map((s) => s.peer.HostName);
    expect(names).toEqual(['beta', 'zed', 'alpha']);
    expect(new Set(specs.map((s) => s.id)).size).toBe(specs.length);
  });

  it('does not reorder the caller list', () => {
    const input = [peer('b'), peer('a')];
    deviceCommandSpecs(input);
    expect(input.map((p) => p.HostName)).toEqual(['b', 'a']);
  });
});

describe('matching', () => {
  const many = Array.from({ length: 40 }, (_, i) => peer(`node${String(i).padStart(2, '0')}`));
  const specs = deviceCommandSpecs(many);

  it('shows no per-device commands for an empty query', () => {
    expect(matchingDeviceCommands(specs, queryWords('   '))).toEqual([]);
  });

  it('matches every word, in any order, case-insensitively', () => {
    const got = matchingDeviceCommands(specs, queryWords('NODE05 ping'));
    expect(got.map((s) => s.label)).toEqual(['Ping node05']);
  });

  it('caps the result list', () => {
    expect(matchingDeviceCommands(specs, queryWords('node')).length).toBe(MAX_DEVICE_RESULTS);
    expect(matchingDeviceCommands(specs, queryWords('node'), 3).length).toBe(3);
  });

  it('matchesWords needs all words', () => {
    expect(matchesWords('Copy IP of nas', ['copy', 'nas'])).toBe(true);
    expect(matchesWords('Copy IP of nas', ['copy', 'laptop'])).toBe(false);
  });
});

describe('deviceName', () => {
  it('prefers the MagicDNS name without its trailing dot', () => {
    expect(deviceName(peer('nas'))).toBe('nas.x.ts.net');
    expect(deviceName(peer('nas', { DNSName: '' }))).toBe('nas');
  });
});
