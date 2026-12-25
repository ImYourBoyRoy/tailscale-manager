<!-- ./src/lib/views/Devices.svelte -->
<script lang="ts">
  import { onMount, untrack } from 'svelte';
  import { ArrowDown, ArrowUp, ArrowUpDown, Download, Ellipsis, ExternalLink, Gauge, Globe, Search, Send, Star, Terminal, Trash2 } from '@lucide/svelte';
  import { tailnet, peerPath } from '../state/app.svelte';
  import { toasts } from '../state/toast.svelte';
  import { errorMessage, forgetPeer, openUrl, pingPeer, refreshLiveAccounts, sendFile, subscribeFileDrops } from '../tauriApi';
  import { sorted } from '../collections';
  import { copyText } from '../clipboard';
  import { FILTERS, filterCounts, matchesFilter, starredFirst, type Filter } from '../deviceFilters';
  import { formatBytes, formatLatency, isUnset, keyExpiry, osLabel, relativeTime, shortName } from '../format';
  import type { AccountView, PingResult, SnapshotPeer, TailscalePeer } from '../types';
  import CopyButton from '../ui/CopyButton.svelte';
  import DeviceAdminPanel from '../ui/DeviceAdminPanel.svelte';
  import Dialog from '../ui/Dialog.svelte';
  import Menu from '../ui/Menu.svelte';
  import PageHeader from '../ui/PageHeader.svelte';

  type SortKey = 'name' | 'status' | 'os' | 'traffic' | 'account';
  type Scope = 'active' | 'all';
  /** A device row: live (from the connected account) or a snapshot of another account's device. */
  type Row = TailscalePeer & { _self?: boolean; _acct?: string; _acctId?: string; _stale?: boolean; _api?: boolean; _syncedAt?: number };

  let scope = $state<Scope>('active');
  let query = $state('');
  let filter = $state<Filter>('all');
  let sortKey = $state<SortKey>('status');
  let sortDir = $state<1 | -1>(1);
  let searchEl: HTMLInputElement | undefined = $state();

  let selected = $state<Row | null>(null);
  let pinging = $state(false);
  let pingResult = $state<(PingResult & { error?: string }) | null>(null);

  let sendOpen = $state(false);
  let sendPath = $state('');
  let sending = $state(false);
  let forgetOpen = $state(false);
  let forgetting = $state(false);
  let receiving = $state(false);

  async function receive() {
    receiving = true;
    try {
      await tailnet.receiveFiles();
    } finally {
      receiving = false;
    }
  }

  const insightOf = (p: Row) => tailnet.insights?.peers[p.ID];

  const traffic = (p: TailscalePeer) => (p.RxBytes ?? 0) + (p.TxBytes ?? 0);

  function rowFromSnapshot(a: AccountView, syncedAt: number, sp: SnapshotPeer, api: boolean): Row {
    return {
      ID: `snap:${a.key}:${sp.dns_name || sp.host_name}:${sp.tailscale_ips[0] ?? ''}`,
      PublicKey: '',
      HostName: sp.host_name,
      DNSName: sp.dns_name,
      OS: sp.os,
      TailscaleIPs: sp.tailscale_ips,
      Tags: sp.tags,
      PrimaryRoutes: sp.primary_routes,
      Online: sp.online,
      ExitNodeOption: sp.exit_node_option,
      Expired: sp.expired,
      KeyExpiry: sp.key_expiry ?? undefined,
      LastSeen: sp.last_seen ?? undefined,
      _acct: tailnet.accountName(a),
      _acctId: a.id,
      _stale: true,
      _api: api,
      _syncedAt: syncedAt
    };
  }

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
    const timer = setInterval(run, 60_000);
    return () => {
      stopped = true;
      clearInterval(timer);
    };
  });
  const showAll = $derived(multi && scope === 'all');
  const activeName = $derived(tailnet.activeAccount ? tailnet.accountName(tailnet.activeAccount) : '');

  // Live devices of the connected account, plus (in "All accounts") snapshots of the others.
  const sourceRows = $derived.by((): Row[] => {
    // This device comes first: it is part of the tailnet too, and people look for it.
    const me: Row[] = tailnet.self ? [{ ...tailnet.self, _self: true, _acct: activeName }] : [];
    const liveRows: Row[] = [...me, ...tailnet.peers.map((p) => ({ ...p, _acct: activeName }))];
    if (!showAll) return liveRows;
    const stale = tailnet.accounts
      .filter((a) => !a.selected)
      .flatMap((a) => {
        const snap = tailnet.snapshots[a.key];
        return snap ? snap.peers.map((sp) => rowFromSnapshot(a, snap.taken_at, sp, snap.source === 'api')) : [];
      });
    return [...liveRows, ...stale];
  });

  // The search narrows the list first; the filter chips then count and select within what matched.
  const searched = $derived.by(() => {
    const q = query.trim().toLowerCase();
    return sourceRows.filter((p) => {
      if (!q) return true;
      return (
        p.HostName.toLowerCase().includes(q) ||
        p.DNSName.toLowerCase().includes(q) ||
        osLabel(p.OS).toLowerCase().includes(q) ||
        (p.Tags ?? []).some((t) => t.toLowerCase().includes(q)) ||
        (p._acct ?? '').toLowerCase().includes(q) ||
        (p.TailscaleIPs ?? []).some((ip) => ip.includes(q))
      );
    });
  });
  const counts = $derived(filterCounts(searched, insightOf));

  const rows = $derived.by(() => {
    const list = searched.filter((p) => matchesFilter(p, filter, insightOf));
    const by: Record<SortKey, (a: Row, b: Row) => number> = {
      account: (a, b) => (a._acct ?? '').localeCompare(b._acct ?? '') || a.HostName.localeCompare(b.HostName),
      name: (a, b) => a.HostName.localeCompare(b.HostName),
      os: (a, b) => osLabel(a.OS).localeCompare(osLabel(b.OS)) || a.HostName.localeCompare(b.HostName),
      traffic: (a, b) => traffic(b) - traffic(a),
      status: (a, b) => Number(b.Online === true && !b._stale) - Number(a.Online === true && !a._stale) || a.HostName.localeCompare(b.HostName)
    };
    // Starred devices stay on top whatever the sort order.
    const ordered = starredFirst(sorted(list, (a, b) => by[sortKey](a, b) * sortDir), (p) => starred(p));
    // ...but this device always leads the list.
    return [...ordered.filter((p) => p._self), ...ordered.filter((p) => !p._self)];
  });

  /** Snapshots of other accounts have no stable ID of this tailnet, so only live devices can be starred. */
  const starred = (p: Row) => !p._stale && !p._self && tailnet.isFavorite(p.ID);

  function sortBy(k: SortKey) {
    if (sortKey === k) sortDir = sortDir === 1 ? -1 : 1;
    else {
      sortKey = k;
      sortDir = 1;
    }
  }
  const ariaSort = (k: SortKey) => (sortKey === k ? (sortDir === 1 ? 'ascending' : 'descending') : 'none');

  function pathBadge(p: Row): { text: string; tone: string } {
    if (p._stale) return { text: p._api ? 'Via API' : 'Snapshot', tone: '' };
    switch (peerPath(p)) {
      case 'direct':
        return { text: 'Direct', tone: 'ok' };
      case 'relay':
        return { text: `DERP ${(p.Relay || p.PeerRelay || '').toUpperCase()}`.trim(), tone: 'warn' };
      case 'idle':
        return { text: 'Idle', tone: '' };
      default:
        return { text: 'Offline', tone: '' };
    }
  }

  function openDetails(p: Row) {
    selected = p;
    pingResult = null;
  }
  // Keep the open details dialog live as status refreshes.
  const live = $derived(selected ? (sourceRows.find((p) => p.ID === selected?.ID) ?? selected) : null);

  async function ping(p: TailscalePeer) {
    const ip = p.TailscaleIPs?.[0];
    if (!ip) return;
    pinging = true;
    pingResult = null;
    try {
      pingResult = await pingPeer(ip);
    } catch (e) {
      pingResult = { raw: '', error: errorMessage(e) };
    } finally {
      pinging = false;
    }
  }

  function openSend(p: Row, path = '') {
    if (p._stale) {
      toasts.info('Switch to that account first: files can only be sent from the connected one.');
      return;
    }
    selected = p;
    sendPath = path;
    sendOpen = true;
  }

  async function doSend() {
    if (!live || !sendPath.trim()) return;
    sending = true;
    try {
      const paths = sendPath.split('\n').map((s) => s.trim()).filter(Boolean);
      // The IP is unambiguous and always passes backend validation (names can contain spaces or apostrophes).
      const target = live.TailscaleIPs?.[0] ?? live.HostName;
      for (const path of paths) await sendFile(target, path);
      toasts.success(`Sent ${paths.length === 1 ? 'file' : `${paths.length} files`} to ${live.HostName}`);
      sendOpen = false;
    } catch (e) {
      toasts.error(errorMessage(e));
    } finally {
      sending = false;
    }
  }

  async function doForget() {
    if (!live) return;
    forgetting = true;
    try {
      await forgetPeer(live.TailscaleIPs?.[0] ?? live.HostName);
      toasts.success(`${live.HostName} removed from this device's cache`);
      forgetOpen = false;
      selected = null;
      await tailnet.refresh();
    } catch (e) {
      toasts.error(errorMessage(e));
    } finally {
      forgetting = false;
    }
  }

  // The command palette asks for the send dialog of a device ("Send file to ...").
  $effect(() => {
    const id = tailnet.sendRequest;
    if (!id) return;
    tailnet.sendRequest = null;
    const target = sourceRows.find((p) => p.ID === id && !p._stale);
    if (target) openSend(target);
  });

  onMount(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key === '/' && !(e.target instanceof HTMLInputElement) && !(e.target instanceof HTMLTextAreaElement)) {
        e.preventDefault();
        searchEl?.focus();
      }
    };
    window.addEventListener('keydown', onKey);
    let unlisten: (() => void) | null = null;
    let gone = false;
    void subscribeFileDrops((paths) => {
      if (live && paths.length) openSend(live, paths.join('\n'));
      else if (paths.length) toasts.info('Open a device first, then drop files to send them.');
    }).then((u) => {
      if (gone) u?.();
      else unlisten = u;
    });
    return () => {
      window.removeEventListener('keydown', onKey);
      gone = true;
      unlisten?.();
    };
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

<div class="page">
  <PageHeader title="Devices" subtitle={showAll ? `${tailnet.accounts.length} accounts · ${sourceRows.length} devices` : `${sourceRows.filter((p) => p.Online).length} of ${sourceRows.length} devices online`}>
    {#snippet actions()}
      <button class="btn" onclick={receive} disabled={receiving} aria-label={tailnet.filesWaiting.length ? `Receive files (${tailnet.filesWaiting.length} waiting)` : undefined}>
        <Download size={14} /> {receiving ? 'Receiving…' : 'Receive files'}
        {#if tailnet.filesWaiting.length && !receiving}<span class="badge accent">{tailnet.filesWaiting.length} waiting</span>{/if}
      </button>
    {/snippet}
  </PageHeader>

  <div class="row wrap">
    <div class="search">
      <Search size={15} class="search-icon" />
      <input bind:this={searchEl} class="input" type="search" placeholder="Search devices ( / )" title="Search by name, IP address, OS or tag" aria-label="Search devices" bind:value={query} />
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

  <section class="card" aria-label="Devices">
    {#if rows.length === 0}
      <div class="empty">
        <h3>{tailnet.peers.length === 0 ? 'No other devices yet' : 'No devices match'}</h3>
        <p>{tailnet.peers.length === 0 ? 'Install Tailscale on another device and sign in to the same tailnet.' : 'Try a different search or filter.'}</p>
      </div>
    {:else}
      <div class="table-wrap">
        <table class="table">
          <thead>
            <tr>
              <th class="cell-icon"><span class="sr-only">Favourite</span></th>
              {@render sortHead('status', 'Status')}
              {@render sortHead('name', 'Device')}
              {#if showAll}{@render sortHead('account', 'Account')}{/if}
              <th>Address</th>
              {@render sortHead('os', 'OS')}
              <th>Connection</th>
              {@render sortHead('traffic', 'Traffic', 'num')}
              <th>Activity</th>
              <th><span class="sr-only">Actions</span></th>
            </tr>
          </thead>
          <tbody>
            {#each rows as p (p.ID)}
              {const badge = $derived(pathBadge(p))}
              {const exp = $derived(keyExpiry(p.KeyExpiry, p.Expired))}
              {const facts = $derived(insightOf(p))}
              <tr class={{ clickable: true, stale: p._stale }} data-peer-id={p._self ? undefined : p.ID} data-copy={p._self ? p.TailscaleIPs?.[0] : undefined} data-copy-label="IP address" onclick={(e) => { if (!(e.target as Element).closest('button, [role="menu"]')) openDetails(p); }}>
                <td class="cell-icon nowrap">
                  {#if !p._stale && !p._self}
                    <button type="button" class="btn ghost icon sm star" aria-pressed={starred(p)} aria-label="Favourite {p.HostName}" title={starred(p) ? 'Remove from favourites' : 'Add to favourites'} onclick={() => tailnet.toggleFavorite(p.ID)}><Star size={14} /></button>
                  {/if}
                </td>
                <td class="nowrap">
                  {#if p._stale && p._api}
                    <span class="row" title="Read from the Tailscale API {new Date(p._syncedAt ?? 0).toLocaleString()}"><span class="dot {p.Online ? 'ok' : ''}"></span><span class={p.Online ? '' : 'muted'}>{p.Online ? 'Online' : 'Offline'}</span></span>
                  {:else if p._stale}
                    <span class="row" title="Last known state from {new Date(p._syncedAt ?? 0).toLocaleString()}"><span class="dot"></span><span class="muted">Not live</span></span>
                  {:else}
                    <span class="row"><span class="dot {p.Online ? 'ok' : ''}"></span><span class={p.Online ? '' : 'muted'}>{p.Online ? 'Online' : 'Offline'}</span></span>
                  {/if}
                </td>
                <td class="cell-narrow">
                  <button type="button" class="cell-link" onclick={(e) => { e.stopPropagation(); openDetails(p); }} aria-label="Open details for {p.HostName}">
                    <div class="row wrap gap-4"><span class="cell-title truncate">{p.HostName}</span>{#if p._self}<span class="badge accent">This device</span>{/if}</div>
                    <div class="row wrap gap-4">
                      {#if shortName(p.DNSName, p.HostName).toLowerCase() !== p.HostName.toLowerCase()}<span class="cell-sub truncate mono">{shortName(p.DNSName, p.HostName)}</span>{/if}
                      {#each p.Tags ?? [] as t (t)}<span class="badge">{t.replace('tag:', '')}</span>{/each}
                      {#if p.ExitNode}<span class="badge accent">Exit node in use</span>{:else if p.ExitNodeOption}<span class="badge">Exit node</span>{/if}
                      {#if (p.PrimaryRoutes?.length ?? 0) > 0}<span class="badge">Subnet router</span>{/if}
                    </div>
                  </button>
                </td>
                {#if showAll}<td class="nowrap"><span class="badge {p._stale ? '' : 'accent'}">{p._acct}</span></td>{/if}
                <td>
                  {#if p.TailscaleIPs?.[0]}
                    <span class="row gap-0"><span class="mono">{p.TailscaleIPs[0]}</span><CopyButton value={p.TailscaleIPs[0]} label="Copy IP of {p.HostName}" /></span>
                  {/if}
                </td>
                <td>{osLabel(p.OS)}</td>
                <td>{#if p._self}<span class="faint">–</span>{:else}<span class="badge {badge.tone}">{badge.text}</span>{/if}</td>
                <td class="num nowrap">
                  {#if traffic(p) > 0}<span title="Received">↓ {formatBytes(p.RxBytes)}</span> <span class="faint" title="Sent">↑ {formatBytes(p.TxBytes)}</span>{:else}<span class="faint">–</span>{/if}
                </td>
                <td class="nowrap">
                  {#if p._stale}<span class="faint">{p._api ? 'via API' : 'snapshot'} {relativeTime(new Date(p._syncedAt ?? 0).toISOString())}</span>
                  {:else if p._self}<span class="faint">{p.Online ? 'connected' : 'disconnected'}</span>
                  {:else if p.Online}<span class="faint" title="Last handshake: {relativeTime(p.LastHandshake)}">{exp && exp.tone !== 'muted' ? exp.label : relativeTime(p.LastHandshake) === 'never' ? 'connected' : relativeTime(p.LastHandshake)}</span>
                  {:else}<span class="faint">{relativeTime(p.LastSeen)}</span>{/if}
                </td>
                <td class="nowrap">
                  {#if !p._self}
                  <button type="button" class="btn ghost icon sm" aria-label="Send file to {p.HostName}" title="Send file" disabled={!p.Online || p._stale} onclick={(e) => { e.stopPropagation(); openSend(p); }}><Send size={14} /></button>
                  {/if}
                  {#if !p._stale}
                    <Menu label="Actions for {p.HostName}" triggerLabel="More actions for {p.HostName}" triggerClass="btn ghost icon sm">
                      {#snippet trigger()}<Ellipsis size={14} />{/snippet}
                      {#snippet children({ close })}
                        {#if facts?.ssh_command}
                          {const ssh = $derived(facts.ssh_command)}
                          <button type="button" role="menuitem" class="menu-item" onclick={() => { close(); void copyText(ssh, 'SSH command copied'); }}>
                            <span class="menu-check"><Terminal size={14} /></span>
                            <span class="menu-text"><span class="menu-title">Copy SSH command</span><span class="menu-sub mono truncate">{ssh}</span></span>
                          </button>
                        {/if}
                        {#if p.TailscaleIPs?.[0]}
                          {const ip = $derived(p.TailscaleIPs[0])}
                          <button type="button" role="menuitem" class="menu-item" onclick={() => { close(); void copyText(ip, 'IP address copied'); }}>
                            <span class="menu-check"><Globe size={14} /></span>
                            <span class="menu-text"><span class="menu-title">Copy IP address</span><span class="menu-sub mono">{ip}</span></span>
                          </button>
                        {/if}
                        {#if p.Online && !p._self && p.TailscaleIPs?.[0]}
                          <button type="button" role="menuitem" class="menu-item" onclick={() => { close(); void tailnet.pingDevice(p); }}>
                            <span class="menu-check"><Gauge size={14} /></span>
                            <span class="menu-text"><span class="menu-title">Ping</span></span>
                          </button>
                        {/if}
                      {/snippet}
                    </Menu>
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

<!-- Device details -->
<Dialog open={!!live && !sendOpen && !forgetOpen} title={live?.HostName ?? ''} description={live ? (live._stale ? `${osLabel(live.OS)} · ${live._api ? 'via API' : 'snapshot'} ${relativeTime(new Date(live._syncedAt ?? 0).toISOString())}` : `${osLabel(live.OS)} · ${live.Online ? 'online' : 'offline'}`) : ''} wide onclose={() => { if (!sendOpen && !forgetOpen) selected = null; }}>
  {#if live}
    {const exp = $derived(keyExpiry(live.KeyExpiry, live.Expired))}
    {const owner = $derived(live._stale ? tailnet.accounts.find((a) => a.id === live._acctId) : undefined)}
    {#if live._stale}
      <div class="banner info" role="note">
        <div class="grow"><strong>{live._acct}</strong> <span class="muted">isn't the connected account, so you are seeing {live._api ? 'its devices as read through the Tailscale API' : 'the last snapshot'}. Switch to it for ping and file sending.</span></div>
        {#if owner}<button class="btn sm primary" onclick={() => { selected = null; void tailnet.switchAccount(owner); }}>Switch</button>{/if}
      </div>
    {/if}
    <dl class="kv">
      <dt>Addresses</dt>
      <dd class="wrap">{#each live.TailscaleIPs ?? [] as ip (ip)}<span class="mono">{ip}</span><CopyButton value={ip} label="Copy {ip}" />{/each}</dd>
      <dt>MagicDNS</dt>
      <dd><span class="mono truncate">{live.DNSName.replace(/\.$/, '')}</span><CopyButton value={live.DNSName.replace(/\.$/, '')} label="Copy MagicDNS name" /></dd>
      {#if tailnet.ownerName(live)}<dt>Owner</dt><dd>{tailnet.ownerName(live)}</dd>{/if}
      {#if !live._stale}
      <dt>Connection</dt>
      <dd>
        {#if live.CurAddr}Direct via <span class="mono">{live.CurAddr}</span>
        {:else if live.Relay}Relayed via DERP {live.Relay.toUpperCase()}
        {:else}<span class="muted">No active path</span>{/if}
      </dd>
      <dt>Traffic</dt>
      <dd>↓ {formatBytes(live.RxBytes)} received · ↑ {formatBytes(live.TxBytes)} sent</dd>
      <dt>Last handshake</dt>
      <dd>{isUnset(live.LastHandshake) ? 'never' : relativeTime(live.LastHandshake)}</dd>
      {/if}
      {#if !live.Online}<dt>Last seen</dt><dd>{relativeTime(live.LastSeen)}</dd>{/if}
      {#if exp}<dt>Node key</dt><dd><span class="badge {exp.tone === 'muted' ? '' : exp.tone}">{exp.label}</span></dd>{/if}
      {#if live.Tags?.length}<dt>Tags</dt><dd class="wrap">{#each live.Tags as t (t)}<span class="badge">{t}</span>{/each}</dd>{/if}
      {#if live.PrimaryRoutes?.length}<dt>Subnet routes</dt><dd class="mono">{live.PrimaryRoutes.join(', ')}</dd>{/if}
      {#if live.Location?.City}<dt>Location</dt><dd>{live.Location.City}, {live.Location.Country}</dd>{/if}
      {#if !live._stale}
      <dt>File sharing</dt>
      <dd>{live.NoFileSharingReason ? live.NoFileSharingReason : live.TaildropTarget === 1 ? 'Available' : 'Available when online'}</dd>
      {/if}
    </dl>

    <DeviceAdminPanel accountKey={live._stale ? owner?.key : tailnet.activeAccount?.key} dnsName={live.DNSName} ondeleted={() => (selected = null)} />

    {#if pingResult || pinging}
      <div class="banner {pingResult?.error ? 'danger' : pingResult?.path === 'relay' ? 'warn' : 'info'}" role="status">
        <Gauge size={16} />
        <div class="grow">
          {#if pinging}Pinging {live.HostName}…
          {:else if pingResult?.error}Ping failed: {pingResult.error}
          {:else if pingResult?.latency_ms != null}<strong>{formatLatency(pingResult.latency_ms)}</strong> <span class="muted">· {pingResult.path === 'direct' ? 'direct connection' : 'relayed'} via <span class="mono">{pingResult.via}</span></span>
          {:else}<span class="mono">{pingResult?.raw}</span>{/if}
        </div>
      </div>
    {/if}
  {/if}
  {#snippet footer()}
    {#if live}
      {#if !live._stale && !live._self}<button class="btn danger-outline sm" onclick={() => (forgetOpen = true)}><Trash2 size={14} /> Forget</button>{/if}
      <span class="spacer"></span>
      {#if tailnet.activeAccount?.admin_console}
        {const machines = $derived(tailnet.activeAccount.admin_console.machines)}
        <button class="btn sm" onclick={() => openUrl(machines)}><ExternalLink size={14} /> Admin console</button>
      {/if}
      {#if live.Online && !live._stale && !live._self}
        <button class="btn sm" onclick={() => ping(live)} disabled={pinging}><Gauge size={14} /> {pinging ? 'Pinging…' : 'Ping'}</button>
        <button class="btn sm" onclick={() => openSend(live)}><Send size={14} /> Send file</button>
      {/if}
      <button class="btn sm" onclick={() => (selected = null)}>Close</button>
    {/if}
  {/snippet}
</Dialog>

<!-- Send file -->
<Dialog open={sendOpen} title="Send file to {live?.HostName ?? ''}" description="Taildrop sends files end-to-end encrypted. Drop files onto this window, or paste absolute paths (one per line)." onclose={() => (sendOpen = false)}>
  <div class="field">
    <label for="send-path">File path(s)</label>
    <textarea id="send-path" class="input mono" rows="3" placeholder="/home/you/Documents/report.pdf" bind:value={sendPath}></textarea>
  </div>
  {#snippet footer()}
    <button class="btn" onclick={() => (sendOpen = false)}>Cancel</button>
    <button class="btn primary" disabled={sending || !sendPath.trim()} onclick={doSend}><Send size={14} /> {sending ? 'Sending…' : 'Send'}</button>
  {/snippet}
</Dialog>

<!-- Forget confirmation -->
<Dialog open={forgetOpen} title="Forget {live?.HostName ?? ''}?" description="This removes the device from this machine's local cache only. It does not delete it from your tailnet; use the admin console for that." onclose={() => (forgetOpen = false)}>
  <span class="muted">The device will reappear if it is still part of your tailnet.</span>
  {#snippet footer()}
    <button class="btn" onclick={() => (forgetOpen = false)}>Cancel</button>
    <button class="btn danger" disabled={forgetting} onclick={doForget}><Trash2 size={14} /> {forgetting ? 'Removing…' : 'Forget device'}</button>
  {/snippet}
</Dialog>
