<!-- ./src/lib/views/ExitNodes.svelte -->
<script lang="ts">
  import { Globe, Check } from '@lucide/svelte';
  import { tailnet, peerPath } from '../state/app.svelte';
  import { toasts } from '../state/toast.svelte';
  import { errorMessage, suggestExitNode, tailscaleSet } from '../tauriApi';
  import { sorted } from '../collections';
  import { formatBytes, osLabel, shortName } from '../format';
  import type { TailscalePeer } from '../types';
  import DeviceGlyph from '../ui/DeviceGlyph.svelte';
  import PageHeader from '../ui/PageHeader.svelte';
  import Toggle from '../ui/Toggle.svelte';

  let pending = $state<string | null>(null);
  let suggestedId = $state('');
  // Looked up in the live list, so its online state is never the one from when the question was asked.
  const suggested = $derived(tailnet.exitNodeOptions.find((p) => p.ID === suggestedId && !p.ExitNode));
  let suggesting = $state(false);

  /** Asks Tailscale for the best exit node and matches it to a device in the list. */
  async function suggest() {
    suggesting = true;
    try {
      const name = await suggestExitNode();
      const match = name ? options.find((p) => p.DNSName.replace(/\.$/, '') === name || p.HostName === name) : undefined;
      suggestedId = match?.ID ?? '';
      if (!match) toasts.info(name ? `Tailscale suggests ${name}, which isn't in your list.` : "Tailscale has no suggestion right now.");
    } catch (e) {
      toasts.error(errorMessage(e));
    } finally {
      suggesting = false;
    }
  }

  const active = $derived(tailnet.exitNodeInUse);
  const options = $derived(
    sorted(
      tailnet.exitNodeOptions,
      (a, b) => Number(b.Online === true) - Number(a.Online === true) || a.HostName.localeCompare(b.HostName)
    )
  );
  let savingLan = $state(false);
  const allowLan = $derived(tailnet.prefs?.ExitNodeAllowLANAccess ?? false);

  async function use(p: TailscalePeer | null) {
    pending = p?.ID ?? 'none';
    try {
      await tailnet.useExitNode(p);
    } finally {
      pending = null;
    }
  }

  async function setLan(next: boolean) {
    savingLan = true;
    try {
      await tailscaleSet({ exit_node_allow_lan_access: next });
      await tailnet.refreshPrefs();
      toasts.success(next ? 'Local network access allowed while using an exit node' : 'Local network access blocked while using an exit node');
    } catch (e) {
      toasts.error(errorMessage(e));
    } finally {
      savingLan = false;
    }
  }
</script>

<div class="page">
  <PageHeader title="Exit nodes" subtitle="Route all internet traffic from this device through another device on your tailnet.">
    {#snippet actions()}
      <button class="btn" onclick={suggest} disabled={suggesting || options.length === 0}>{suggesting ? 'Asking…' : 'Suggest best node'}</button>
    {/snippet}
  </PageHeader>

  {#if suggested}
    <div class="banner info" role="status">
      <div class="grow"><strong>{suggested.HostName}</strong> <span class="muted">is the best exit node right now.</span></div>
      <button class="btn sm primary" disabled={pending !== null || !suggested.Online} onclick={() => use(suggested)}>Use it</button>
    </div>
  {/if}

  <div class="banner {active ? 'info' : ''}" role="status">
    <Globe size={16} />
    <div class="grow">
      {#if active}
        <strong>Using {active.HostName}</strong> <span class="muted">· all internet traffic leaves via this device.</span>
      {:else}
        <strong>No exit node.</strong> <span class="muted">Internet traffic uses this device's own connection.</span>
      {/if}
    </div>
    {#if active}
      <button class="btn sm" disabled={pending !== null} onclick={() => use(null)}>Turn off</button>
    {/if}
  </div>

  <section class="card" aria-label="Exit node settings">
    <div class="setting">
      <div class="text">
        <div class="title">Allow local network access</div>
        <div class="desc">Keep printers, NAS and other devices on your LAN reachable while an exit node is in use.</div>
      </div>
      <Toggle checked={allowLan} label="Allow local network access" disabled={!tailnet.prefs || savingLan} onchange={setLan} />
    </div>
  </section>

  <section class="card" aria-label="Available exit nodes">
    <div class="card-head"><h2>Available ({options.length})</h2></div>
    {#if options.length === 0}
      <div class="empty">
        <h3>No exit nodes available</h3>
        <p>A device must advertise itself as an exit node and be approved in the admin console. You can advertise this device from Settings.</p>
        <button class="btn sm" onclick={() => tailnet.go('settings')}>Open Settings</button>
      </div>
    {:else}
      <div class="table-wrap">
        <table class="table">
          <thead>
            <tr><th>Device</th><th>Location</th><th>Status</th><th class="num">Traffic</th><th><span class="sr-only">Action</span></th></tr>
          </thead>
          <tbody>
            {#each options as p (p.ID)}
              <tr data-peer-id={p.ID}>
                <td>
                  <div class="row">
                    <DeviceGlyph peer={p} tone={p.Online ? 'ok' : 'off'} />
                    <div><div class="cell-title">{p.HostName}</div><div class="cell-sub">{osLabel(p.OS)}{shortName(p.DNSName, p.HostName) === p.HostName ? '' : `, ${shortName(p.DNSName, p.HostName)}`}</div></div>
                  </div>
                </td>
                <td>{p.Location?.City ? `${p.Location.City}, ${p.Location.Country}` : p.Relay ? `Near DERP ${p.Relay.toUpperCase()}` : '–'}</td>
                <td>
                  {p.Online ? (peerPath(p) === 'direct' ? 'Online, direct' : 'Online') : 'Offline'}
                </td>
                <td class="num nowrap">{p.RxBytes || p.TxBytes ? `↓ ${formatBytes(p.RxBytes)}  ↑ ${formatBytes(p.TxBytes)}` : '–'}</td>
                <td class="num">
                  {#if p.ExitNode}
                    <span class="badge accent"><Check size={12} /> In use</span>
                  {:else}
                    <button class="btn sm" disabled={!p.Online || pending !== null} onclick={() => use(p)}>{pending === p.ID ? 'Applying…' : 'Use'}</button>
                  {/if}
                </td>
              </tr>
            {/each}
          </tbody>
        </table>
      </div>
    {/if}
  </section>
</div>
