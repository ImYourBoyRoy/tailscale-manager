<!-- ./src/lib/ui/TrafficCard.svelte -->
<!-- Traffic counters of the Tailscale client (tailscale metrics print, parsed in metrics.rs). -->
<script lang="ts">
  import { untrack } from 'svelte';
  import { RefreshCw } from '@lucide/svelte';
  import { tailnet } from '../state/app.svelte';
  import { latest } from '../latest';
  import { errorMessage, fetchClientMetrics } from '../tauriApi';
  import { formatBytes } from '../format';
  import type { ClientMetrics } from '../types';

  let data = $state<ClientMetrics | null>(null);
  let loading = $state(true);
  let error = $state('');

  const real = $derived(data?.dropped.filter((d) => !d.harmless) ?? []);
  const noise = $derived((data?.dropped ?? []).filter((d) => d.harmless).reduce((n, d) => n + d.packets, 0));

  const begin = latest();
  async function load() {
    const current = begin();
    loading = true;
    try {
      const read = await fetchClientMetrics();
      if (!current()) return;
      data = read;
      error = '';
    } catch (e) {
      if (current()) error = errorMessage(e);
    } finally {
      if (current()) loading = false;
    }
  }
  // Read again when another account is connected, or Tailscale connects or disconnects.
  $effect(() => {
    void tailnet.connection;
    untrack(() => void load());
  });
</script>

<section class="card" aria-label="Traffic">
  <div class="card-head">
    <h2>Traffic</h2>
    <button class="btn sm" onclick={load} disabled={loading}><RefreshCw size={14} /> {loading ? 'Reading…' : 'Refresh'}</button>
  </div>
  {#if error}
    <div class="card-body"><div class="banner info" role="status"><div class="grow break-anywhere">{error}</div></div></div>
  {:else if !data}
    <div class="empty"><h3>Reading traffic counters…</h3></div>
  {:else if data.paths.length === 0}
    <div class="empty"><h3>No traffic yet</h3><p>Nothing has gone to or from another device since the Tailscale service started.</p></div>
  {:else}
    <div class="table-wrap">
      <table class="table">
        <thead><tr><th>Path</th><th class="w-45">Share</th><th class="num">Received</th><th class="num">Sent</th></tr></thead>
        <tbody>
          {#each data.paths as p (p.path)}
            <tr>
              <td>{p.label}</td>
              <td>
                <div class="bar" role="img" aria-label="{p.percent}% of all traffic"><i class={p.relayed ? 'warn' : 'ok'} style:--w="{Math.max(2, p.percent)}%"></i></div>
                <div class="cell-sub">{p.percent}%</div>
              </td>
              <td class="num nowrap">{formatBytes(p.rx_bytes)}</td>
              <td class="num nowrap">{formatBytes(p.tx_bytes)}</td>
            </tr>
          {/each}
        </tbody>
      </table>
    </div>
    <div class="card-body">
      <p class="hint">
        Counted since the Tailscale service started. Direct is fastest; a relay is used when two devices cannot reach each other directly.
        {#if real.length}Dropped packets: {real.map((d) => `${d.packets.toLocaleString()} ${d.direction === 'in' ? 'incoming' : 'outgoing'} (${d.reason})`).join(', ')}.{/if}
        {#if noise}{noise.toLocaleString()} broadcast and similar packets were not forwarded, which is normal.{/if}
      </p>
    </div>
  {/if}
</section>
