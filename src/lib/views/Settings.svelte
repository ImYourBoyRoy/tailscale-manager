<!-- ./src/lib/views/Settings.svelte -->
<script lang="ts">
  import { RefreshCw } from '@lucide/svelte';
  import { tailnet } from '../state/app.svelte';
  import { toasts } from '../state/toast.svelte';
  import { errorMessage, getFunnelStatus, getLockStatus, getServeStatus, tailscaleSet } from '../tauriApi';
  import type { TailscaleSetOptions } from '../types';
  import AppSettingsCard from '../ui/AppSettingsCard.svelte';
  import PageHeader from '../ui/PageHeader.svelte';
  import Toggle from '../ui/Toggle.svelte';

  const EXIT_ROUTES = ['0.0.0.0/0', '::/0'];

  const prefs = $derived(tailnet.prefs);
  const advertisedRoutes = $derived(prefs?.AdvertiseRoutes ?? []);
  const advertisingExit = $derived(EXIT_ROUTES.every((r) => advertisedRoutes.includes(r)));
  const subnetRoutes = $derived(advertisedRoutes.filter((r) => !EXIT_ROUTES.includes(r)));

  let routesDraft = $state('');
  let hostnameDraft = $state('');
  let draftsSeeded = false;
  let busy = $state<string | null>(null);

  // Seed text fields once prefs arrive, without clobbering what the user is typing later.
  $effect(() => {
    if (prefs && !draftsSeeded) {
      routesDraft = subnetRoutes.join(', ');
      hostnameDraft = prefs.Hostname ?? '';
      draftsSeeded = true;
    }
  });

  async function apply(key: string, opts: TailscaleSetOptions, okMessage: string) {
    busy = key;
    try {
      await tailscaleSet(opts);
      await tailnet.refreshPrefs();
      await tailnet.refresh();
      toasts.success(okMessage);
    } catch (e) {
      toasts.error(errorMessage(e));
      await tailnet.refreshPrefs();
    } finally {
      busy = null;
    }
  }

  function saveRoutes() {
    const routes = routesDraft.split(/[\s,]+/).filter(Boolean);
    // `--advertise-routes` replaces everything, so keep the exit-node routes if they're on.
    const all = advertisingExit ? [...routes, ...EXIT_ROUTES] : routes;
    return apply('routes', { advertise_routes: all.join(',') }, routes.length ? 'Subnet routes updated. Approve them in the admin console.' : 'Subnet routes cleared');
  }

  // Read-only diagnostics, loaded on demand.
  let panels = $state<Record<string, { text: string; loading: boolean }>>({
    serve: { text: '', loading: false },
    funnel: { text: '', loading: false },
    lock: { text: '', loading: false }
  });
  const loaders: Record<string, () => Promise<string>> = { serve: getServeStatus, funnel: getFunnelStatus, lock: getLockStatus };
  async function load(id: string) {
    panels[id].loading = true;
    try {
      panels[id].text = (await loaders[id]()).trim() || '(empty)';
    } catch (e) {
      panels[id].text = errorMessage(e);
    } finally {
      panels[id].loading = false;
    }
  }
</script>

<div class="page">
  <PageHeader title="Settings" subtitle="Preferences for this device. Changes apply immediately." />

  {#if !prefs}
    <div class="banner warn" role="status"><div class="grow">Couldn't read current preferences, so toggles may not reflect the live state. Check that the Tailscale CLI is installed and up to date.</div></div>
  {/if}

  <AppSettingsCard />

  <section class="card" aria-label="Connection preferences">
    <div class="card-head"><h2>Connection</h2></div>
    <div class="setting">
      <div class="text"><div class="title">Use Tailscale DNS</div><div class="desc">Resolve MagicDNS names and use your tailnet's DNS settings.</div></div>
      <Toggle checked={prefs?.CorpDNS ?? true} label="Use Tailscale DNS" disabled={busy !== null} onchange={(v) => apply('dns', { accept_dns: v }, v ? 'Tailscale DNS on' : 'Tailscale DNS off')} />
    </div>
    <div class="setting">
      <div class="text"><div class="title">Use subnet routes from other devices</div><div class="desc">Reach networks (like a home LAN) advertised by subnet routers.</div></div>
      <Toggle checked={prefs?.RouteAll ?? false} label="Use subnet routes from other devices" disabled={busy !== null} onchange={(v) => apply('routeall', { accept_routes: v }, v ? 'Accepting subnet routes' : 'Ignoring subnet routes')} />
    </div>
    <div class="setting">
      <div class="text"><div class="title">Shields up</div><div class="desc">Block all incoming connections from other devices on your tailnet.</div></div>
      <Toggle checked={prefs?.ShieldsUp ?? false} label="Shields up" disabled={busy !== null} onchange={(v) => apply('shields', { shields_up: v }, v ? 'Shields up: incoming connections blocked' : 'Shields down')} />
    </div>
  </section>

  <section class="card" aria-label="Services this device offers">
    <div class="card-head"><h2>Services</h2></div>
    <div class="setting">
      <div class="text"><div class="title">Tailscale SSH</div><div class="desc">Let other devices SSH in using tailnet identity, governed by your ACLs.</div></div>
      <Toggle checked={prefs?.RunSSH ?? false} label="Tailscale SSH" disabled={busy !== null} onchange={(v) => apply('ssh', { ssh: v }, v ? 'Tailscale SSH enabled' : 'Tailscale SSH disabled')} />
    </div>
    <div class="setting">
      <div class="text"><div class="title">Offer as exit node</div><div class="desc">Let other devices route their internet traffic through this one. Approve it in the admin console.</div></div>
      <Toggle checked={advertisingExit} label="Offer as exit node" disabled={busy !== null} onchange={(v) => apply('exit', { advertise_exit_node: v }, v ? 'Advertising as an exit node' : 'No longer an exit node')} />
    </div>
    <div class="setting">
      <div class="text"><div class="title">Web client</div><div class="desc">Serve the Tailscale web interface to your tailnet on port 5252.</div></div>
      <Toggle checked={prefs?.RunWebClient ?? false} label="Web client" disabled={busy !== null} onchange={(v) => apply('web', { webclient: v }, v ? 'Web client on' : 'Web client off')} />
    </div>
    <div class="setting start">
      <div class="text">
        <div class="title"><label for="routes">Advertise subnet routes</label></div>
        <div class="desc">Comma-separated CIDRs this device shares with the tailnet, e.g. <span class="mono">192.168.1.0/24</span>.</div>
        <input id="routes" class="input inline mono" placeholder="192.168.1.0/24, 10.0.0.0/8" bind:value={routesDraft} />
      </div>
      <button class="btn" disabled={busy !== null} onclick={saveRoutes}>Save</button>
    </div>
  </section>

  <section class="card" aria-label="Device">
    <div class="card-head"><h2>Device</h2></div>
    <div class="setting">
      <div class="text"><div class="title">Automatic updates</div><div class="desc">Let Tailscale install client updates in the background where supported.</div></div>
      <Toggle checked={prefs?.AutoUpdate?.Apply ?? false} label="Automatic updates" disabled={busy !== null} onchange={(v) => apply('update', { auto_update: v }, v ? 'Automatic updates on' : 'Automatic updates off')} />
    </div>
    <div class="setting start">
      <div class="text">
        <div class="title"><label for="hostname">Hostname override</label></div>
        <div class="desc">The name this device uses on your tailnet. Leave empty to use the system hostname.</div>
        <input id="hostname" class="input inline mono" placeholder={tailnet.self?.HostName ?? 'hostname'} bind:value={hostnameDraft} />
      </div>
      <button class="btn" disabled={busy !== null} onclick={() => apply('host', { hostname: hostnameDraft.trim() }, 'Hostname updated')}>Save</button>
    </div>
  </section>

  <section class="card" aria-label="Diagnostics">
    <div class="card-head"><h2>Advanced status</h2><span class="faint">Read-only</span></div>
    {#each [['serve', 'Serve', 'Local services shared inside your tailnet'], ['funnel', 'Funnel', 'Services exposed to the public internet'], ['lock', 'Tailnet Lock', 'Cryptographic node-key signing']] as const as [id, title, desc] (id)}
      <details class="setting setting-details" ontoggle={(e) => { if ((e.currentTarget as HTMLDetailsElement).open && !panels[id].text) void load(id); }}>
        <summary><span class="title">{title}</span> <span class="muted">· {desc}</span></summary>
        <div class="setting-panel">
          <pre class="code">{panels[id].loading ? 'Loading…' : panels[id].text}</pre>
          <div><button class="btn sm" onclick={() => load(id)} disabled={panels[id].loading}><RefreshCw size={13} /> Refresh</button></div>
        </div>
      </details>
    {/each}
  </section>
</div>
