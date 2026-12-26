<!-- ./src/lib/ui/DnsCard.svelte -->
<!-- DNS status (tailscale dns status, parsed in dns.rs) and a small query tester (tailscale dns query). -->
<script lang="ts">
  import { tailnet } from '../state/app.svelte';
  import { latest } from '../latest';
  import { untrack } from 'svelte';
  import { RefreshCw, Search } from '@lucide/svelte';
  import { dnsQuery, errorMessage, fetchDnsStatus } from '../tauriApi';
  import type { DnsQueryResult, DnsStatus } from '../types';
  import CopyButton from './CopyButton.svelte';

  // Offered record types; Rust validates the choice again before anything runs.
  const TYPES = ['A', 'AAAA', 'CNAME', 'MX', 'NS', 'PTR', 'SRV', 'TXT'];

  let status = $state<DnsStatus | null>(null);
  let loading = $state(false);
  let error = $state('');
  let showRaw = $state(false);

  let name = $state('');
  let type = $state('A');
  let querying = $state(false);
  let queryError = $state('');
  let result = $state<DnsQueryResult | null>(null);

  const begin = latest();
  async function load() {
    const current = begin();
    loading = true;
    error = '';
    try {
      const read = await fetchDnsStatus();
      if (current()) status = read;
    } catch (e) {
      if (current()) error = errorMessage(e);
    } finally {
      if (current()) loading = false;
    }
  }

  async function lookup() {
    querying = true;
    queryError = '';
    result = null;
    try {
      result = await dnsQuery(name, type);
    } catch (e) {
      queryError = errorMessage(e);
    } finally {
      querying = false;
    }
  }

  // Read again when another account is connected, or Tailscale connects or disconnects.
  $effect(() => {
    void tailnet.connection;
    untrack(() => void load());
  });
</script>

<section class="card" aria-label="DNS">
  <div class="card-head">
    <h2>DNS</h2>
    <button class="btn sm" onclick={load} disabled={loading}><RefreshCw size={14} /> {loading ? 'Reading…' : 'Refresh'}</button>
  </div>

  {#if error}
    <div class="card-body"><div class="banner danger" role="alert"><div class="grow break-anywhere">{error}</div></div></div>
  {:else if !status}
    <div class="empty"><h3>{loading ? 'Reading DNS settings…' : 'No DNS information'}</h3></div>
  {:else if status.source === 'raw'}
    <div class="card-body stack">
      <div class="banner info" role="status"><div class="grow">This version of Tailscale prints its DNS information in a format this app does not recognise, so it is shown as the client printed it.</div></div>
      <pre class="code">{status.raw}</pre>
    </div>
  {:else}
    <div class="card-body">
      <dl class="kv">
        <dt>Tailscale DNS on this device</dt>
        <dd>
          {#if status.tailscale_dns === null}<span class="faint">Unknown</span>
          {:else if status.tailscale_dns}<span class="badge ok">On</span> <span class="muted">This device uses the DNS settings from your tailnet.</span>
          {:else}<span class="badge warn">Off</span> <span class="muted">This device keeps its own DNS resolver (Settings → “Use Tailscale DNS”).</span>{/if}
        </dd>
        <dt>MagicDNS</dt>
        <dd>
          {#if status.magic_dns === null}<span class="faint">Unknown</span>
          {:else if status.magic_dns}<span class="badge ok">Enabled</span> {#if status.magic_dns_suffix}<span class="mono">{status.magic_dns_suffix}</span>{/if}
          {:else}<span class="badge">Disabled</span> <span class="muted">Devices are reached by their Tailscale IP address.</span>{/if}
        </dd>
        {#if status.self_dns_name}
          <dt>This device's name</dt>
          <dd><span class="mono">{status.self_dns_name}</span> <CopyButton value={status.self_dns_name} label="Copy this device's DNS name" /></dd>
        {/if}
        <dt>Resolvers</dt>
        <dd class="wrap">
          {#each status.resolvers as r (r)}<span class="mono">{r}</span>{:else}<span class="muted">None from your tailnet; the system's resolver is used.</span>{/each}
        </dd>
        <dt>Split DNS</dt>
        <dd class="wrap">
          {#each status.split_routes as route (route.domain)}
            <span class="badge"><span class="mono">{route.domain}</span> → <span class="mono">{route.resolvers.join(', ') || 'no resolver'}</span></span>
          {:else}<span class="muted">No domain-specific resolvers.</span>{/each}
        </dd>
        {#if status.fallback_resolvers.length}
          <dt>Fallback resolvers</dt>
          <dd class="wrap">{#each status.fallback_resolvers as r (r)}<span class="mono">{r}</span>{/each}</dd>
        {/if}
        <dt>Search domains</dt>
        <dd class="wrap">
          {#each status.search_domains as d (d)}<span class="mono">{d}</span>{:else}<span class="muted">None.</span>{/each}
        </dd>
      </dl>
      <p class="hint mt-8">
        Read from <span class="mono">tailscale dns status</span> ({status.source === 'json' ? 'JSON' : 'text'} output; Tailscale marks this command as preliminary).
        <button class="btn sm ghost" aria-expanded={showRaw} onclick={() => (showRaw = !showRaw)}>{showRaw ? 'Hide' : 'Show'} raw output</button>
      </p>
      {#if showRaw}<pre class="code">{status.raw}</pre>{/if}
    </div>
  {/if}

  <div class="card-head compact"><h2>Look up a name</h2></div>
  <div class="card-body stack">
    <form
      class="row wrap"
      onsubmit={(e) => {
        e.preventDefault();
        void lookup();
      }}
    >
      <div class="field grow">
        <label for="dns-name">Name</label>
        <input id="dns-name" class="input mono" type="text" autocomplete="off" spellcheck="false" placeholder="example.com or a device's MagicDNS name" bind:value={name} />
      </div>
      <div class="field">
        <label for="dns-type">Record type</label>
        <select id="dns-type" class="select" bind:value={type}>
          {#each TYPES as t (t)}<option value={t}>{t}</option>{/each}
        </select>
      </div>
      <button class="btn primary" type="submit" disabled={querying || !name.trim()}><Search size={14} /> {querying ? 'Looking up…' : 'Look up'}</button>
    </form>
    <span class="hint">Asked of Tailscale's own resolver (100.100.100.100), the one this device uses for tailnet names.</span>

    {#if queryError}
      <div class="banner danger" role="alert"><div class="grow break-anywhere">{queryError}</div></div>
    {:else if result}
      {#if result.source === 'raw'}
        <div class="banner info" role="status"><div class="grow">The answer is in a format this app does not recognise; it is shown as the client printed it.</div></div>
        <pre class="code">{result.raw}</pre>
      {:else}
        <div class="banner {result.ok ? (result.answers.length ? 'info' : 'warn') : 'danger'}" role="status">
          <div class="grow">
            <strong>{result.ok ? (result.answers.length ? 'Answered' : 'No records of this type') : `Failed: ${result.response_code}`}</strong>
            <span class="muted">
              · <span class="mono">{result.name}</span> ({result.query_type}){#if result.resolvers.length} via {result.resolvers.join(', ')}{/if}
            </span>
          </div>
        </div>
        {#if result.answers.length}
          <div class="table-wrap">
            <table class="table">
              <thead><tr><th>Name</th><th>Type</th><th class="num">TTL</th><th>Value</th></tr></thead>
              <tbody>
                {#each result.answers as a, i (i)}
                  <tr>
                    <td class="mono break-anywhere">{a.name}</td>
                    <td>{a.record_type}</td>
                    <td class="num">{a.ttl ?? '–'}</td>
                    <td class="mono break-anywhere">{a.body}</td>
                  </tr>
                {/each}
              </tbody>
            </table>
          </div>
        {/if}
      {/if}
    {/if}
  </div>
</section>
