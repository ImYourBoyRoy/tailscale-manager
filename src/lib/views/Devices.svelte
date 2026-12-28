<!-- ./src/lib/views/Devices.svelte -->
<script lang="ts">
  import { onMount, tick, untrack } from 'svelte';
  import { ArrowDown, ArrowUp, ArrowUpDown, ClipboardList, Copy, Download, Ellipsis, Gauge, Search, Send, SquareTerminal, Star } from '@lucide/svelte';
  import { tailnet, peerPath } from '../state/app.svelte';
  import { refreshLiveAccounts } from '../tauriApi';
  import { sorted } from '../collections';
  import { copyText } from '../clipboard';
  import { FILTERS, filterCounts, matchesFilter, starredFirst, type Filter } from '../deviceFilters';
  import { devicesCsv, matchesSearch, rowFromSnapshot, type DeviceRow } from '../deviceRows';
  import { formatBytes, formatRate, keyExpiry, osLabel, relativeTime, shortName } from '../format';
  import type { TailscalePeer } from '../types';
  import CopyButton from '../ui/CopyButton.svelte';
  import DeviceGlyph from '../ui/DeviceGlyph.svelte';
  import DeviceInspector from '../ui/DeviceInspector.svelte';
  import Menu from '../ui/Menu.svelte';
  import PageHeader from '../ui/PageHeader.svelte';

  type SortKey = 'name' | 'os' | 'traffic' | 'account' | 'status';
  type Scope = 'active' | 'all';

  let scope = $state<Scope>('active');
  let query = $state('');
  let filter = $state<Filter>('all');
  let sortKey = $state<SortKey>('status');
  let sortDir = $state<1 | -1>(1);
  let searchEl: HTMLInputElement | undefined = $state();
  let listEl: HTMLDivElement | undefined = $state();
  let receiving = $state(false);

  async function receive() {
    receiving = true;
    try {
      await tailnet.receiveFiles();
    } finally {
      receiving = false;
    }
  }

  const insightOf = (p: DeviceRow) => tailnet.insights?.peers[p.ID];
  const traffic = (p: TailscalePeer) => (p.RxBytes ?? 0) + (p.TxBytes ?? 0);
  const rate = (p: DeviceRow) => {
    const r = p._stale ? undefined : tailnet.live.peers[p.ID];
    return r ? r.rx + r.tx : 0;
  };

  const multi = $derived(tailnet.hasMultipleAccounts);

  // With a stored API credential, other accounts' devices are refreshed live (about once a minute).
  const wantsLive = $derived(multi && scope === 'all' && tailnet.accounts.some((a) => !a.selected && a.api_enabled));
  $effect(() => {
    if (!wantsLive) return;
    let stopped = false;
    const run = async () => {
      try {
        await refreshLiveAccounts();
        // Reading accounts here must not re-trigger this effect (it would loop back to back).
        if (!stopped) await untrack(() => tailnet.refreshAccounts());
      } catch {
        /* the Accounts page reports credential problems; keep showing the last data */
      }
    };
    void run();
    const timer = setInterval(() => !document.hidden && void run(), 60_000);
    return () => {
      stopped = true;
      clearInterval(timer);
    };
  });
  const showAll = $derived(multi && scope === 'all');
  const activeName = $derived(tailnet.activeAccount ? tailnet.accountName(tailnet.activeAccount) : '');

  // Live devices of the connected account, plus (in "All accounts") snapshots of the others.
  const sourceRows = $derived.by((): DeviceRow[] => {
    // This device comes first: it is part of the tailnet too, and people look for it.
    const me: DeviceRow[] = tailnet.self ? [{ ...tailnet.self, _self: true, _acct: activeName }] : [];
    const liveRows: DeviceRow[] = [...me, ...tailnet.peers.map((p) => ({ ...p, _acct: activeName }))];
    if (!showAll) return liveRows;
    const stale = tailnet.accounts
      .filter((a) => !a.selected)
      .flatMap((a) => {
        const snap = tailnet.snapshots[a.key];
        return snap ? snap.peers.map((sp) => rowFromSnapshot({ key: a.key, id: a.id, name: tailnet.accountName(a) }, snap.taken_at, sp, snap.source === 'api')) : [];
      });
    return [...liveRows, ...stale];
  });

  // The search narrows the list first; the filter chips then count and select within what matched.
  const searched = $derived.by(() => {
    const q = query.trim().toLowerCase();
    return sourceRows.filter((p) => matchesSearch(p, q));
  });
  const counts = $derived(filterCounts(searched, insightOf));

  const rows = $derived.by(() => {
    const list = searched.filter((p) => matchesFilter(p, filter, insightOf));
    const by: Record<SortKey, (a: DeviceRow, b: DeviceRow) => number> = {
      account: (a, b) => (a._acct ?? '').localeCompare(b._acct ?? '') || a.HostName.localeCompare(b.HostName),
      name: (a, b) => a.HostName.localeCompare(b.HostName),
      os: (a, b) => osLabel(a.OS).localeCompare(osLabel(b.OS)) || a.HostName.localeCompare(b.HostName),
      traffic: (a, b) => traffic(b) - traffic(a),
      status: (a, b) => Number(b.Online === true && !b._stale) - Number(a.Online === true && !a._stale) || a.HostName.localeCompare(b.HostName)
    };
    // Starred devices stay on top whatever the sort order, and this device always leads the list.
    const ordered = starredFirst(sorted(list, (a, b) => by[sortKey](a, b) * sortDir), starred);
    return [...ordered.filter((p) => p._self), ...ordered.filter((p) => !p._self)];
  });

  /** Snapshots of other accounts have no stable ID of this tailnet, so only live devices can be starred. */
  const starred = (p: DeviceRow) => !p._stale && !p._self && tailnet.isFavorite(p.ID);

  function sortBy(k: SortKey) {
    if (sortKey === k) sortDir = sortDir === 1 ? -1 : 1;
    else {
      sortKey = k;
      sortDir = 1;
    }
  }
  const ariaSort = (k: SortKey) => (sortKey === k ? (sortDir === 1 ? 'ascending' : 'descending') : 'none');

  function pathBadge(p: DeviceRow): { text: string; tone: string } {
    if (p._stale) return { text: p._api ? 'Via API' : 'Snapshot', tone: '' };
    switch (peerPath(p)) {
      case 'direct':
        return { text: 'Direct', tone: 'ok' };
      case 'relay':
        return { text: `Relay ${(p.Relay || p.PeerRelay || '').toUpperCase()}`.trim(), tone: 'warn' };
      case 'idle':
        return { text: 'Idle', tone: '' };
      default:
        return { text: 'Offline', tone: '' };
    }
  }

  function activity(p: DeviceRow): string {
    if (p._stale) return relativeTime(new Date(p._syncedAt ?? 0).toISOString());
    if (p._self) return p.Online ? 'connected' : 'disconnected';
    if (!p.Online) return relativeTime(p.LastSeen);
    const seen = relativeTime(p.LastHandshake);
    return seen === 'never' ? 'connected' : seen;
  }

  const selected = $derived(sourceRows.find((p) => p.ID === tailnet.selectedDevice) ?? null);

  const links = () => Array.from(listEl?.querySelectorAll<HTMLElement>('.cell-link') ?? []);

  function closeInspector() {
    const i = rows.findIndex((p) => p.ID === tailnet.selectedDevice);
    tailnet.selectedDevice = null;
    if (i >= 0) links()[i]?.focus({ preventScroll: true });
  }

  /** Arrow keys walk the list like in a file manager; an open inspector follows. */
  function onListKey(e: KeyboardEvent) {
    if (!(e.target instanceof HTMLElement) || !e.target.classList.contains('cell-link')) return;
    const all = links();
    const i = all.indexOf(e.target);
    const next = { ArrowDown: i + 1, ArrowUp: i - 1, Home: 0, End: all.length - 1 }[e.key];
    if (next === undefined || !all[next]) return;
    e.preventDefault();
    all[next].focus();
    if (selected) tailnet.selectedDevice = rows[next].ID;
  }

  onMount(() => {
    // Opened from the map or the palette: bring the row into view.
    if (tailnet.selectedDevice) void tick().then(() => listEl?.querySelector('tr.selected')?.scrollIntoView({ block: 'nearest' }));
    const onKey = (e: KeyboardEvent) => {
      if (document.querySelector('dialog[open], [role="menu"]')) return;
      const typing = e.target instanceof Element && e.target.closest('input, textarea, select') !== null;
      if (e.key === '/' && !typing) {
        e.preventDefault();
        searchEl?.focus();
      } else if (e.key === 'Escape' && tailnet.selectedDevice && !typing) {
        closeInspector();
      }
    };
    window.addEventListener('keydown', onKey);
    return () => window.removeEventListener('keydown', onKey);
  });
</script>

{#snippet sortHead(k: SortKey, label: string, cls = '')}
  <th class="sortable {cls}" aria-sort={ariaSort(k)}>
    <button type="button" onclick={() => sortBy(k)}>
      {label}
      {#if sortKey === k}{#if sortDir === 1}<ArrowUp size={12} />{:else}<ArrowDown size={12} />{/if}{:else}<ArrowUpDown size={12} class="faint" />{/if}
    </button>
  </th>
{/snippet}

<div class="page fill">
  <PageHeader title="Devices" subtitle={showAll ? `${tailnet.accounts.length} accounts, ${sourceRows.length} devices` : `${sourceRows.filter((p) => p.Online).length} of ${sourceRows.length} online`}>
    {#snippet actions()}
      <button class="btn" onclick={receive} disabled={receiving} aria-label={tailnet.filesWaiting.length ? `Receive files (${tailnet.filesWaiting.length} waiting)` : undefined}>
        <Download size={14} /> {receiving ? 'Receiving…' : 'Receive files'}
        {#if tailnet.filesWaiting.length && !receiving}<span class="badge accent">{tailnet.filesWaiting.length}</span>{/if}
      </button>
      <Menu label="More" triggerLabel="More" triggerClass="btn icon">
        {#snippet trigger()}<Ellipsis size={15} />{/snippet}
        {#snippet children({ close })}
          <button type="button" role="menuitem" class="menu-item" onclick={() => { close(); void copyText(devicesCsv(rows), `${rows.length} devices copied as CSV`); }}>
            <span class="menu-check"><ClipboardList size={14} /></span>
            <span class="menu-text"><span class="menu-title">Copy list as CSV</span><span class="menu-sub">The {rows.length} devices shown, for a spreadsheet</span></span>
          </button>
        {/snippet}
      </Menu>
    {/snippet}
  </PageHeader>

  <div class="filterbar">
    <div class="search">
      <Search size={14} class="search-icon" />
      <input bind:this={searchEl} class="input" type="search" placeholder="Search ( / )" title="Search by name, IP address, system or tag" aria-label="Search devices" bind:value={query} />
    </div>
    {#if multi}
      <div class="segmented" role="group" aria-label="Which accounts to show">
        <button type="button" aria-pressed={scope === 'active'} onclick={() => (scope = 'active')}>This account</button>
        <button type="button" aria-pressed={scope === 'all'} onclick={() => (scope = 'all')}>All accounts</button>
      </div>
    {/if}
    <div class="segmented wrap" role="group" aria-label="Filter devices">
      {#each FILTERS as f (f.id)}
        <button type="button" aria-pressed={filter === f.id} onclick={() => (filter = f.id)}>{f.label} <span class="count">{counts[f.id]}</span></button>
      {/each}
    </div>
  </div>

  <div class={{ split: true, open: selected !== null }}>
    <div class="split-list" bind:this={listEl}>
      {#if rows.length === 0}
        <div class="empty">
          <h3>{sourceRows.length === 0 ? 'No devices yet' : 'No devices match'}</h3>
          <p>{sourceRows.length === 0 ? 'Install Tailscale on another device and sign in to the same tailnet.' : 'Try a different search or filter.'}</p>
        </div>
      {:else}
        <table class="table flush" aria-label="Devices">
          <thead>
            <tr>
              {@render sortHead('name', 'Device')}
              {#if showAll}{@render sortHead('account', 'Account')}{/if}
              <th>Address</th>
              {#if !selected}{@render sortHead('os', 'System', 'col-extra')}{/if}
              {@render sortHead('status', 'Connection')}
              {#if !selected}{@render sortHead('traffic', 'Traffic', 'num col-extra')}<th class="col-extra">Last active</th>{/if}
              <th><span class="sr-only">Actions</span></th>
            </tr>
          </thead>
          <tbody>
            {#each rows as p (p.ID)}
              {const badge = $derived(pathBadge(p))}
              {const expiry = $derived(keyExpiry(p.KeyExpiry, p.Expired))}
              {const ssh = $derived(p._stale ? null : tailnet.sshCommand(p))}
              {const short = $derived(shortName(p.DNSName, p.HostName))}
              <tr
                class={{ clickable: true, stale: p._stale, selected: p.ID === selected?.ID, drop: p.ID === tailnet.dropTarget }}
                data-peer-id={p._self || p._stale ? undefined : p.ID}
                data-copy={p._self || p._stale ? p.TailscaleIPs?.[0] : undefined}
                data-copy-label="IP address"
                onclick={(e) => { if (!(e.target as Element).closest('button, [role="menu"]')) tailnet.selectedDevice = p.ID; }}
              >
                <td class="cell-device">
                  <div class="row">
                    <DeviceGlyph peer={p} tone={p._stale && !p._api ? undefined : p.Online ? 'ok' : 'off'} />
                    <button type="button" class="cell-link" aria-label="{p.HostName}, {p._stale && !p._api ? 'not live' : p.Online ? 'online' : 'offline'}. Show details" onclick={() => (tailnet.selectedDevice = p.ID)} onkeydown={onListKey}>
                      <span class="cell-title truncate">{p.HostName}</span>
                      {#if short.toLowerCase() !== p.HostName.toLowerCase()}<span class="cell-sub truncate">{short}</span>{/if}
                    </button>
                    {#if p._self}<span class="badge accent">This device</span>{/if}
                    {#if p.ExitNode}<span class="badge accent">Exit node in use</span>{/if}
                    {#if expiry && expiry.tone !== 'muted'}<span class="badge {expiry.tone}">{expiry.label}</span>{/if}
                    {#if !selected}
                      {#if p.ExitNodeOption && !p.ExitNode}<span class="badge">Exit node</span>{/if}
                      {#if p.PrimaryRoutes?.length}<span class="badge">Subnet router</span>{/if}
                      {#each (p.Tags ?? []).slice(0, 2) as t (t)}<span class="badge col-extra">{t.replace('tag:', '')}</span>{/each}
                      {#if (p.Tags?.length ?? 0) > 2}<span class="faint col-extra" title={p.Tags?.join(', ')}>+{(p.Tags?.length ?? 0) - 2}</span>{/if}
                    {/if}
                  </div>
                </td>
                {#if showAll}<td class="nowrap"><span class="badge {p._stale ? '' : 'accent'}">{p._acct}</span></td>{/if}
                <td class="nowrap">
                  {#if p.TailscaleIPs?.[0]}<span class="row gap-0"><span class="mono">{p.TailscaleIPs[0]}</span><CopyButton value={p.TailscaleIPs[0]} label="Copy IP of {p.HostName}" /></span>{/if}
                </td>
                {#if !selected}<td class="nowrap col-extra">{osLabel(p.OS)}</td>{/if}
                <td class="nowrap">{#if p._self}<span class="faint">–</span>{:else}<span class="badge {badge.tone}">{badge.text}</span>{/if}</td>
                {#if !selected}
                  <td class="num nowrap col-extra">
                    {#if rate(p) >= 1000}<strong title="Right now">{formatRate(rate(p))}</strong>
                    {:else if traffic(p) > 0}<span class="muted" title="Received {formatBytes(p.RxBytes)}, sent {formatBytes(p.TxBytes)}">{formatBytes(traffic(p))}</span>
                    {:else}<span class="faint">–</span>{/if}
                  </td>
                  <td class="nowrap faint col-extra">{activity(p)}</td>
                {/if}
                <td class="num nowrap">
                  {#if !p._stale && !p._self}
                    <button type="button" class="btn ghost icon sm star" aria-pressed={starred(p)} aria-label="Favourite {p.HostName}" title={starred(p) ? 'Remove from favourites' : 'Add to favourites'} onclick={() => tailnet.toggleFavorite(p.ID)}><Star size={14} /></button>
                    <Menu label="Actions for {p.HostName}" triggerLabel="Actions for {p.HostName}" triggerClass="btn ghost icon sm">
                      {#snippet trigger()}<Ellipsis size={14} />{/snippet}
                      {#snippet children({ close })}
                        {#if ssh && p.Online}
                          <button type="button" role="menuitem" class="menu-item" onclick={() => { close(); void tailnet.openSsh(p); }}>
                            <span class="menu-check"><SquareTerminal size={14} /></span><span class="menu-text"><span class="menu-title">Open SSH in terminal</span><span class="menu-sub mono truncate">{ssh}</span></span>
                          </button>
                        {/if}
                        {#if p.Online}
                          <button type="button" role="menuitem" class="menu-item" onclick={() => { close(); tailnet.requestSend(p); }}><span class="menu-check"><Send size={14} /></span>Send file…</button>
                          <button type="button" role="menuitem" class="menu-item" onclick={() => { close(); void tailnet.pingDevice(p); }}><span class="menu-check"><Gauge size={14} /></span>Ping</button>
                        {/if}
                        {#if p.DNSName}<button type="button" role="menuitem" class="menu-item" onclick={() => { close(); void copyText(p.DNSName.replace(/\.$/, ''), 'Device name copied'); }}><span class="menu-check"><Copy size={14} /></span>Copy name</button>{/if}
                      {/snippet}
                    </Menu>
                  {/if}
                </td>
              </tr>
            {/each}
          </tbody>
        </table>
      {/if}
    </div>
    {#if selected}{#key selected.ID}<DeviceInspector device={selected} onclose={closeInspector} />{/key}{/if}
  </div>
</div>
