<!-- ./src/lib/ui/AppSettingsCard.svelte -->
<!-- Preferences of this app itself (launch at login, tray, notifications). Owned and persisted by Rust. -->
<script lang="ts">
  import { onMount } from 'svelte';
  import { BellRing } from '@lucide/svelte';
  import { errorMessage, getAppSettings, setAppSettings, testNotification } from '../tauriApi';
  import { tailnet, type ThemeChoice } from '../state/app.svelte';
  import { toasts } from '../state/toast.svelte';
  import type { AppSettings, NotificationPrefs } from '../types';
  import Toggle from './Toggle.svelte';

  let settings = $state<AppSettings | null>(null);
  let autostart = $state(false);
  let busy = $state(false);

  onMount(async () => {
    try {
      const v = await getAppSettings();
      settings = v.settings;
      autostart = v.autostart_enabled;
    } catch (e) {
      toasts.error(errorMessage(e));
    }
  });

  async function save(next: AppSettings) {
    busy = true;
    try {
      const v = await setAppSettings(next);
      settings = v.settings;
      autostart = v.autostart_enabled;
    } catch (e) {
      toasts.error(errorMessage(e));
    } finally {
      busy = false;
    }
  }

  const patch = (changes: Partial<AppSettings>) => settings && save({ ...settings, ...changes });
  const patchNotify = (changes: Partial<NotificationPrefs>) => settings && save({ ...settings, notifications: { ...settings.notifications, ...changes } });

  const THEMES: [ThemeChoice, string][] = [
    ['system', 'System'],
    ['light', 'Light'],
    ['dark', 'Dark']
  ];

  const NOTIFY: [keyof NotificationPrefs, string, string][] = [
    ['key_expiry', 'Key expiry', 'A node key (this device or a peer) is about to expire.'],
    ['connection', 'Connection changes', 'Tailscale connected, disconnected or signed out.'],
    ['exit_node', 'Exit node lost', 'The exit node you are using went offline.'],
    ['devices', 'Devices coming and going', 'Any device going online or offline. Can be noisy.'],
    ['app_update', 'App updates', 'A new version of Tailscale Manager is available.'],
    ['files', 'Taildrop files', 'Files sent to this device are waiting to be received.'],
    ['starting', 'Opening notice', 'A short notice while the window opens after you start the app.']
  ];
</script>

<section class="card" aria-label="This app">
  <div class="card-head"><h2>This app</h2></div>
  <div class="setting">
    <div class="text"><div class="title">Appearance</div><div class="desc">System follows your desktop's light or dark setting.</div></div>
    <div class="segmented" role="group" aria-label="Appearance">
      {#each THEMES as [id, label] (id)}<button type="button" aria-pressed={tailnet.theme === id} onclick={() => tailnet.setTheme(id)}>{label}</button>{/each}
    </div>
  </div>
  {#if !settings}
    <div class="empty"><h3>Loading…</h3></div>
  {:else}
    <div class="setting">
      <div class="text"><div class="title">Launch at login</div><div class="desc">Start Tailscale Manager when you sign in to your computer.{autostart !== settings.launch_at_login ? ' (The system login item is out of sync; saving again fixes it.)' : ''}</div></div>
      <Toggle checked={settings.launch_at_login} label="Launch at login" disabled={busy} onchange={(v) => patch({ launch_at_login: v })} />
    </div>
    <div class="setting">
      <div class="text"><div class="title">Start in the tray</div><div class="desc">When launched at login, keep the window hidden and run from the tray or menu bar.</div></div>
      <Toggle checked={settings.start_minimized} label="Start in the tray when launched at login" disabled={busy || !settings.launch_at_login} onchange={(v) => patch({ start_minimized: v })} />
    </div>
    <div class="setting">
      <div class="text"><div class="title">Close to tray</div><div class="desc">Closing the window keeps the app running in the tray. Only turn this on if your desktop shows tray icons (stock GNOME needs an AppIndicator extension).</div></div>
      <Toggle checked={settings.close_to_tray} label="Close to tray" disabled={busy} onchange={(v) => patch({ close_to_tray: v })} />
    </div>

    <div class="card-head compact"><h3>Notifications</h3><button class="btn sm" onclick={() => testNotification()}><BellRing size={14} /> Send a test</button></div>
    {#each NOTIFY as [key, title, desc] (key)}
      <div class="setting">
        <div class="text"><div class="title">{title}</div><div class="desc">{desc}</div></div>
        <Toggle checked={settings.notifications[key]} label={title} disabled={busy} onchange={(v) => patchNotify({ [key]: v })} />
      </div>
    {/each}
  {/if}
</section>
