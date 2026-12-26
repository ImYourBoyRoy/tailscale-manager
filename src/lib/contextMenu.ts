// ./src/lib/contextMenu.ts
/*
 * What the right-click menu offers, as a pure function of where the click happened. The window's own web
 * menu (Reload, Back, Inspect) means nothing in this app, so it is replaced by actions that belong to the
 * thing under the pointer and to the page that is open. Every entry calls an action that already exists
 * elsewhere in the app; this module only chooses and orders them.
 */

import { deviceCommandSpecs, deviceName, type DeviceAction } from './paletteDevices';
import type { TailscalePeer } from './types';
import type { ViewId } from './state/app.svelte';

export interface MenuItem {
  id: string;
  label: string;
  run?: () => void;
  separator?: boolean;
}

export interface MenuInput {
  /** Text the user has selected on the page. */
  selection: string;
  /** A value the element under the pointer offers to copy (an address, a URL). */
  copy: { value: string; label: string } | null;
  /** The device row under the pointer, if any. */
  peer: TailscalePeer | null;
  favorite: boolean;
  /** The device accepts Tailscale SSH. */
  ssh?: boolean;
  view: ViewId;
  /** Whether Tailscale is connected. */
  running: boolean;
  filesWaiting: number;
  /** Host name of the exit node in use, if any. */
  exitNode: string | null;
}

export interface MenuActions {
  copy: (text: string, done: string) => void;
  device: (action: DeviceAction, peer: TailscalePeer) => void;
  toggleFavorite: (id: string) => void;
  refresh: () => void;
  toggleConnection: () => void;
  receiveFiles: () => void;
  stopExitNode: () => void;
  checkAppUpdate: () => void;
  openPalette: () => void;
}

/** The menu for a click. Groups are separated; empty groups leave no stray separator. */
export function buildMenu(input: MenuInput, a: MenuActions): MenuItem[] {
  const groups: MenuItem[][] = [];

  if (input.selection) {
    groups.push([{ id: 'copy-selection', label: 'Copy', run: () => a.copy(input.selection, 'Copied') }]);
  }
  if (input.copy) {
    const { value, label } = input.copy;
    groups.push([{ id: 'copy-value', label: `Copy ${label}`, run: () => a.copy(value, `${label[0].toUpperCase()}${label.slice(1)} copied`) }]);
  }
  if (input.peer) {
    const peer = input.peer;
    const device: MenuItem[] = deviceCommandSpecs([peer], () => input.ssh === true).map((s) => ({
      id: s.id,
      label: deviceLabel(s.action, peer),
      run: () => a.device(s.action, peer)
    }));
    device.push({ id: 'favorite', label: input.favorite ? 'Remove from favourites' : 'Add to favourites', run: () => a.toggleFavorite(peer.ID) });
    groups.push(device);
  }

  const page: MenuItem[] = [{ id: 'refresh', label: 'Refresh', run: a.refresh }];
  if (input.view === 'overview' || input.view === 'devices' || input.view === 'exitnodes') {
    page.push({ id: 'connection', label: input.running ? 'Disconnect Tailscale' : 'Connect Tailscale', run: a.toggleConnection });
  }
  if (input.filesWaiting > 0 && (input.view === 'devices' || input.view === 'overview')) {
    page.push({ id: 'receive', label: `Receive ${input.filesWaiting} waiting file${input.filesWaiting === 1 ? '' : 's'}`, run: a.receiveFiles });
  }
  if (input.exitNode && input.view === 'exitnodes') {
    page.push({ id: 'exit-off', label: `Stop using exit node (${input.exitNode})`, run: a.stopExitNode });
  }
  if (input.view === 'updates') {
    page.push({ id: 'check-update', label: 'Check for updates', run: a.checkAppUpdate });
  }
  groups.push(page);
  groups.push([{ id: 'palette', label: 'Command palette…', run: a.openPalette }]);

  const out: MenuItem[] = [];
  groups.forEach((g, i) => {
    if (i > 0) out.push({ id: `sep-${i}`, label: '', separator: true });
    out.push(...g);
  });
  return out;
}

/** Short labels: the menu already sits on the device's row, so the host name is implied. */
function deviceLabel(action: DeviceAction, peer: TailscalePeer): string {
  switch (action) {
    case 'details':
      return 'Show details';
    case 'ssh':
      return 'Open SSH in terminal';
    case 'ping':
      return 'Ping';
    case 'copy-ip':
      return 'Copy IP address';
    case 'copy-name':
      return `Copy name (${deviceName(peer)})`;
    case 'send':
      return 'Send file…';
    case 'use-exit':
      return 'Use as exit node';
  }
}
