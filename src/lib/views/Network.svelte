<!-- ./src/lib/views/Network.svelte -->
<script lang="ts">
  import { onMount } from 'svelte';
  import { RefreshCw, Check, X } from '@lucide/svelte';
  import { tailnet } from '../state/app.svelte';
  import { errorMessage, fetchDerpRegions, fetchNetcheck } from '../tauriApi';
  import { formatLatency, toMs } from '../format';
  import type { DerpRegion, NetcheckResult } from '../types';
  import DnsCard from '../ui/DnsCard.svelte';
  import TrafficCard from '../ui/TrafficCard.svelte';
  import PageHeader from '../ui/PageHeader.svelte';

  let data = $state<NetcheckResult | null>(null);
  let regions = $state<DerpRegion[]>([]);
  let running = $state(false);
  let error = $state('');

  async function run() {
    running = true;
    error = '';
    try {
      const [nc, r] = await Promise.all([fetchNetcheck(), regions.length ? Promise.resolve(regions) : fetchDerpRegions().catch(() => [])]);
      data = nc;
      regions = r;
    } catch (e) {
      error = errorMessage(e);
    } finally {
      running = false;
    }
  }
  onMount(run);

  const rows = $derived.by(() => {
    const raw = data?.RegionLatency ?? (data?.DERPLatency as Record<string, unknown> | undefined) ?? {};
    return Object.entries(raw)
      .map(([id, v]) => {
        const r = regions.find((x) => String(x.id) === id);
        return { id, name: r?.name ?? `Region ${id}`, code: r?.code ?? '', ms: toMs(v) };
      })
      .filter((r) => r.ms !== null)
      .sort((a, b) => (a.ms as number) - (b.ms as number));
  });
  const best = $derived(rows[0]?.ms ?? 1);
  const preferred = $derived(String(data?.PreferredDERP ?? ''));
  const fastestName = $derived(regions.find((r) => String(r.id) === preferred)?.name ?? (preferred && preferred !== '0' ? `Region ${preferred}` : ''));
  const homeCode = $derived(tailnet.self?.Relay ?? '');
  const homeName = $derived(regions.find((r) => r.code === homeCode)?.name ?? homeCode.toUpperCase());
  // Bar fill as a percentage (4–100) of the slowest scale; applied through the --w custom property.
  const barWidth = (ms: number) => Math.max(4, Math.min(100, (ms / Math.max(best * 6, 120)) * 100));
  const tone = (ms: number) => (ms < 50 ? 'ok' : ms < 150 ? 'warn' : 'danger');
</script>

<div class="page">
  <PageHeader title="Network" subtitle="How this device reaches the Tailscale network, and which relay is closest.">
    {#snippet actions()}
      <button class="btn" onclick={run} disabled={running}><RefreshCw size={14} /> {running ? 'Testing…' : 'Run again'}</button>
    {/snippet}
  </PageHeader>

  {#if error}<div class="banner danger" role="alert"><div class="grow">{error}</div></div>{/if}

  <section class="card" aria-label="Connectivity">
    <div class="card-head"><h2>Connectivity</h2></div>
    <div class="card-body">
      {#snippet yn(label: string, v: boolean | undefined, goodWhenTrue = true, hint = '')}
        <div class="stat compact">
          <div class="k">{label}</div>
          <div class="v">
            {#if v === undefined}<span class="faint">–</span>
            {:else if v === goodWhenTrue}<span class="row text-ok"><Check size={16} /> {v ? 'Yes' : 'No'}</span>
            {:else}<span class="row text-warn"><X size={16} /> {v ? 'Yes' : 'No'}</span>{/if}
          </div>
          {#if hint}<div class="s">{hint}</div>{/if}
        </div>
      {/snippet}
      <div class="stat-grid">
        {@render yn('UDP', data?.UDP, true, 'Needed for direct connections')}
        {@render yn('IPv4', data?.IPv4)}
        {@render yn('IPv6', data?.IPv6)}
        {@render yn('Hairpinning', data?.Hairpinning)}
        {@render yn('NAT varies by destination', data?.MappingVariesByDestIP, false, 'Harder NAT limits direct paths')}
        <div class="stat compact">
          <div class="k">Home relay</div>
          <div class="v">{homeName || fastestName || '–'}</div>
          <div class="s">{homeName && fastestName && homeName !== fastestName ? `${fastestName} measured fastest just now` : ''}</div>
        </div>
      </div>
    </div>
  </section>

  <section class="card" aria-label="DERP relay latency">
    <div class="card-head"><h2>Relay latency</h2><span class="faint">{rows.length} regions reachable</span></div>
    {#if rows.length === 0}
      <div class="empty"><h3>{running ? 'Measuring…' : 'No latency data'}</h3><p>Relay measurements appear after a network check completes.</p></div>
    {:else}
      <div class="table-wrap">
        <table class="table">
          <thead><tr><th>Region</th><th class="w-45">Latency</th><th class="num">Round trip</th></tr></thead>
          <tbody>
            {#each rows as r (r.id)}
              <tr>
                <td>{r.name} {#if r.code}<span class="faint mono">{r.code}</span>{/if} {#if r.id === preferred}<span class="badge accent">Preferred</span>{/if}</td>
                <td><div class="bar" role="img" aria-label="{formatLatency(r.ms)}"><i class={tone(r.ms as number)} style:--w="{barWidth(r.ms as number)}%"></i></div></td>
                <td class="num nowrap">{formatLatency(r.ms)}</td>
              </tr>
            {/each}
          </tbody>
        </table>
      </div>
    {/if}
  </section>

  <TrafficCard />

  <DnsCard />
</div>
