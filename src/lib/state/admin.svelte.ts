// ./src/lib/state/admin.svelte.ts
/*
 * Shared state of the admin layer. Rust owns every decision (which capability is on, what is refused,
 * which scope is missing); this only keeps the latest answers so several views can show them.
 */

import { adminListDevices, adminPendingAccounts, getAdminSettings, onAdminPending } from '../tauriApi';
import type { AdminCapability, AdminDevice, AdminSettings } from '../types';

const OFF: AdminSettings = { credential: false, read: false, approve_routes: false, propose_policy: false, devices: false };

class AdminState {
  settings = $state<Record<string, AdminSettings>>({});
  /** Account keys that have a pending policy change filed by an agent. */
  pending = $state<string[]>([]);
  /** Devices per account, as last read through the API (only for accounts with "read" on). */
  devices = $state<Record<string, AdminDevice[]>>({});
  deviceErrors = $state<Record<string, string>>({});
  #started = false;

  of(key: string | undefined | null): AdminSettings {
    return (key ? this.settings[key] : undefined) ?? OFF;
  }

  allows(key: string | undefined | null, cap: AdminCapability): boolean {
    return this.of(key)[cap];
  }

  /** Accounts the admin layer can read (the Policy page and the routes panel use these). */
  readable = $derived(Object.entries(this.settings).filter(([, s]) => s.credential && s.read).map(([k]) => k));

  async refresh() {
    try {
      const [settings, pending] = await Promise.all([getAdminSettings(), adminPendingAccounts()]);
      this.settings = settings;
      this.pending = pending;
    } catch {
      /* the admin layer is optional: stay quiet when it is not available */
    }
  }

  async refreshDevices(key: string) {
    if (!this.allows(key, 'read')) return;
    try {
      const out = await adminListDevices(key);
      this.devices = { ...this.devices, [key]: out.devices };
      const { [key]: _gone, ...rest } = this.deviceErrors;
      this.deviceErrors = rest;
    } catch (e) {
      this.deviceErrors = { ...this.deviceErrors, [key]: typeof e === 'string' ? e : e instanceof Error ? e.message : String(e) };
    }
  }

  /** Looks a device up by MagicDNS name (how the Devices page identifies its rows). */
  deviceByDns(key: string | undefined | null, dnsName: string): AdminDevice | undefined {
    if (!key) return undefined;
    const want = dnsName.replace(/\.$/, '').toLowerCase();
    return this.devices[key]?.find((d) => d.name.toLowerCase() === want);
  }

  /** Called once by the shell: loads the flags and listens for proposals filed while the window is open. */
  start() {
    if (this.#started) return;
    this.#started = true;
    void this.refresh();
    void onAdminPending(() => void this.refresh());
  }
}

export const admin = new AdminState();
