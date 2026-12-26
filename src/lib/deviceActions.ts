// ./src/lib/deviceActions.ts
/* Runs one per-device action (see paletteDevices.ts). Shared by the command palette and the right-click menu,
 * so both do exactly what the Devices and Exit nodes pages already do. */

import { copyText } from './clipboard';
import { deviceName, type DeviceAction } from './paletteDevices';
import { tailnet } from './state/app.svelte';
import type { TailscalePeer } from './types';

export function runDeviceAction(action: DeviceAction, peer: TailscalePeer): unknown {
  switch (action) {
    case 'details':
      return tailnet.inspect(peer.ID);
    case 'ssh':
      return tailnet.openSsh(peer);
    case 'ping':
      return tailnet.pingDevice(peer);
    case 'copy-ip':
      return copyText(peer.TailscaleIPs?.[0] ?? '', 'IP address copied');
    case 'copy-name':
      return copyText(deviceName(peer), 'Device name copied');
    case 'send':
      return tailnet.requestSend(peer);
    case 'use-exit':
      return tailnet.useExitNode(peer);
  }
}
