<!-- ./src/lib/ui/DeviceInspector.svelte -->
<!-- Everything about one device, docked beside the list so the list stays usable. The page keys it by device ID, so
     a latency measurement never carries over to another device. -->
<script lang="ts">
  import { onDestroy } from 'svelte';
  import { ExternalLink, Gauge, Globe, Send, SquareTerminal, X } from '@lucide/svelte';
  import { tailnet } from '../state/app.svelte';
  import { errorMessage, pingPeer } from '../tauriApi';
  import { formatBytes, formatLatency, isUnset, keyExpiry, osLabel, relativeTime } from '../format';
  import { openLink } from '../links';
  import type { DeviceRow } from '../deviceRows';
  import CopyButton from './CopyButton.svelte';
  import DeviceAdminPanel from './DeviceAdminPanel.svelte';
  import DeviceGlyph from './DeviceGlyph.svelte';
  import LinePlot from './LinePlot.svelte';
  import TrafficReadings from './TrafficReadings.svelte';

  interface Props {
    device: DeviceRow;
    onclose: () => void;
  }
  let { device: d, onclose }: Props = $props();

  const live = $derived(!d._stale);
  const reachable = $derived(live && !d._self && d.Online === true && !!d.TailscaleIPs?.[0]);
  const ssh = $derived(live ? tailnet.sshCommand(d) : null);
  const expiry = $derived(keyExpiry(d.KeyExpiry, d.Expired));
  const owner = $derived(d._stale ? tailnet.accounts.find((a) => a.id === d._acctId) : undefined);
  const dns = $derived(d.DNSName.replace(/\.$/, ''));
  const samples = $derived(live && !d._self ? tailnet.trafficOf(d.ID) : []);
  const canExit = $derived(live && !d._self && d.ExitNodeOption === true);

  const stateText = $derived(d._stale ? `${d._api ? 'via API' : 'snapshot'} ${relativeTime(new Date(d._syncedAt ?? 0).toISOString())}` : d.Online ? 'online' : `offline, last seen ${relativeTime(d.LastSeen)}`);

  // ----- latency monitor: one ping after the other until it is stopped or the panel closes -----
  const KEEP = 90;
  let pings = $state.raw<{ t: number; ms: number | null }[]>([]);
  let via = $state('');
  let pingError = $state('');
  let monitoring = $state(false);
  let run = 0;

  const replies = $derived(pings.flatMap((p) => (p.ms === null ? [] : [p.ms])));
  const average = $derived(replies.length ? replies.reduce((a, b) => a + b, 0) / replies.length : null);
  const lost = $derived(pings.length - replies.length);
  const lastPing = $derived(pings[pings.length - 1]);

  async function monitor() {
    const ip = d.TailscaleIPs?.[0];
    if (!ip) return;
    const mine = ++run;
    monitoring = true;
    pings = [];
    pingError = '';
    while (run === mine) {
      if (!document.hidden) {
        try {
          const r = await pingPeer(ip);
          if (run !== mine) return;
          pings = [...pings.slice(1 - KEEP), { t: Date.now(), ms: r.latency_ms ?? null }];
          if (r.latency_ms != null) via = r.path === 'direct' ? 'direct connection' : `relayed via ${r.via}`;
          pingError = '';
        } catch (e) {
          if (run !== mine) return;
          pings = [...pings.slice(1 - KEEP), { t: Date.now(), ms: null }];
          pingError = errorMessage(e);
        }
      }
      await new Promise((r) => setTimeout(r, 1500));
    }
  }
  function stop() {
    run++;
    monitoring = false;
  }
  onDestroy(stop);
  $effect(() => {
    if (!reachable && monitoring) stop();
  });

  let switching = $state(false);
  async function toggleExit() {
    switching = true;
    try {
      await tailnet.useExitNode(d.ExitNode ? null : d);
    } finally {
      switching = false;
    }
  }
</script>

<aside class="inspector" aria-label="Details of {d.HostName}" data-peer-id={live && !d._self ? d.ID : undefined}>
  <div class="insp-head">
    <DeviceGlyph peer={d} large tone={d._stale && !d._api ? undefined : d.Online ? 'ok' : 'off'} />
    <div class="grow">
      <h2 class="truncate" title={d.HostName}>{d.HostName}</h2>
      <p class="hint">{osLabel(d.OS)}, {d._self ? 'this device' : stateText}</p>
    </div>
    <button type="button" class="btn ghost icon sm" aria-label="Close details" title="Close (Esc)" onclick={onclose}><X size={15} /></button>
  </div>

  <!-- svelte-ignore a11y_no_noninteractive_tabindex: a scrollable region must be reachable by keyboard (WCAG 2.1.1) -->
  <div class="inspector-body" tabindex="0" role="group" aria-label="Device details">
    {#if d._stale}
      <div class="banner info" role="note">
        <div class="grow">
          <strong>{d._acct}</strong> <span class="muted">is not the connected account. This is {d._api ? 'what the Tailscale API reports' : 'the last snapshot'}.</span>
          {#if owner}<div class="mt-8"><button class="btn sm" disabled={tailnet.accountBusy} onclick={() => tailnet.switchAccount(owner)}>Switch to this account</button></div>{/if}
        </div>
      </div>
    {:else if !d._self}
      <div class={{ 'insp-actions': true, three: !ssh || !canExit, two: !ssh && !canExit }}>
        <button type="button" class="tile" disabled={!reachable} aria-pressed={monitoring} onclick={() => (monitoring ? stop() : void monitor())}><Gauge size={17} />{monitoring ? 'Stop' : 'Ping'}</button>
        <button type="button" class="tile" disabled={!reachable} title={d.NoFileSharingReason || undefined} onclick={() => tailnet.requestSend(d)}><Send size={17} />Send file</button>
        {#if ssh}<button type="button" class="tile" disabled={!reachable} title="Open a terminal: {ssh}" onclick={() => tailnet.openSsh(d)}><SquareTerminal size={17} />SSH</button>{/if}
        {#if canExit}<button type="button" class="tile" disabled={switching || (!d.Online && !d.ExitNode)} aria-pressed={d.ExitNode === true} title={d.ExitNode ? 'Stop using it as exit node' : 'Send all internet traffic through it'} onclick={toggleExit}><Globe size={17} />{d.ExitNode ? 'In use' : 'Exit node'}</button>{/if}
      </div>
    {/if}

    {#if monitoring || pings.length}
      <section class="insp-section">
        <h3>Latency</h3>
        <div class="card pad stack">
          <div class="readings">
            <div class="reading"><div class="k">Now</div><div class="v">{lastPing ? (lastPing.ms === null ? 'No reply' : formatLatency(lastPing.ms)) : '…'}</div></div>
            <div class="reading"><div class="k">Average</div><div class="v">{formatLatency(average)}</div></div>
          </div>
          <LinePlot label="Ping times. Average {formatLatency(average)}, {lost} without reply." times={pings.map((p) => p.t)} series={[{ tone: 'in', name: 'Round trip', values: pings.map((p) => p.ms) }]} format={formatLatency} minSpan={30_000} floor={10} height="72px" />
          <p class="hint break-anywhere">{pingError || [via, lost ? `${lost} of ${pings.length} without reply` : ''].filter(Boolean).join(', ') || 'Waiting for the first reply…'}</p>
        </div>
      </section>
    {/if}

    {#if samples.length}
      <section class="insp-section">
        <h3>Traffic now</h3>
        <div class="card pad stack"><TrafficReadings now={tailnet.live.peers[d.ID] ?? { rx: 0, tx: 0 }} {samples} height="72px" /></div>
      </section>
    {/if}

    <section class="insp-section">
      <h3>Addresses</h3>
      <div class="card">
        <dl class="kv">
          {#each d.TailscaleIPs ?? [] as ip (ip)}
            <dt>{ip.includes(':') ? 'IPv6' : 'IPv4'}</dt>
            <dd><span class="mono truncate" title={ip}>{ip}</span><CopyButton value={ip} label="Copy {ip}" /></dd>
          {/each}
          {#if dns}<dt>Name</dt><dd><span class="mono truncate" title={dns}>{dns}</span><CopyButton value={dns} label="Copy MagicDNS name" /></dd>{/if}
          {#if ssh}<dt>SSH</dt><dd><span class="mono truncate" title={ssh}>{ssh}</span><CopyButton value={ssh} label="Copy SSH command" /></dd>{/if}
        </dl>
      </div>
    </section>

    <section class="insp-section">
      <h3>Details</h3>
      <div class="card">
        <dl class="kv">
          {#if live && !d._self}
            <dt>Connection</dt>
            <dd>{#if d.CurAddr}<span>Direct, <span class="mono">{d.CurAddr}</span></span>{:else if d.Relay && d.Active}Relayed via {d.Relay.toUpperCase()}{:else}<span class="muted">No active path</span>{/if}</dd>
            <dt>Received</dt><dd>{formatBytes(d.RxBytes)}</dd>
            <dt>Sent</dt><dd>{formatBytes(d.TxBytes)}</dd>
            <dt>Last handshake</dt><dd>{isUnset(d.LastHandshake) ? 'Never' : relativeTime(d.LastHandshake)}</dd>
          {/if}
          {#if d._self && d.Relay}<dt>Home relay</dt><dd>{d.Relay.toUpperCase()}</dd>{/if}
          {#if tailnet.ownerName(d)}<dt>Owner</dt><dd>{tailnet.ownerName(d)}</dd>{/if}
          {#if expiry}<dt>Node key</dt><dd><span class="badge {expiry.tone === 'muted' ? '' : expiry.tone}">{expiry.label}</span></dd>{/if}
          {#if d.Tags?.length}<dt>Tags</dt><dd class="wrap">{#each d.Tags as t (t)}<span class="badge">{t}</span>{/each}</dd>{/if}
          {#if d.PrimaryRoutes?.length}<dt>Subnet routes</dt><dd class="mono">{d.PrimaryRoutes.join(', ')}</dd>{/if}
          {#if d.Location?.City}<dt>Location</dt><dd>{d.Location.City}, {d.Location.Country}</dd>{/if}
          {#if live && d.NoFileSharingReason && !d._self}<dt>File sharing</dt><dd>{d.NoFileSharingReason}</dd>{/if}
          <dt>System</dt><dd>{osLabel(d.OS)}</dd>
        </dl>
      </div>
    </section>

    <DeviceAdminPanel accountKey={d._stale ? owner?.key : tailnet.activeAccount?.key} dnsName={d.DNSName} ondeleted={onclose} />
  </div>

  {#if live && tailnet.activeAccount?.admin_console}
    {const machines = $derived(tailnet.activeAccount.admin_console.machines)}
    <div class="insp-foot"><button class="btn sm" onclick={() => openLink(machines)}><ExternalLink size={14} /> Open admin console</button></div>
  {/if}
</aside>
