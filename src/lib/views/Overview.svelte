<!-- ./src/lib/views/Overview.svelte -->
<script lang="ts">
  import { Globe, KeyRound, LogIn, Monitor, Power, Route, TriangleAlert, UserRound } from '@lucide/svelte';
  import { tailnet } from '../state/app.svelte';
  import { osLabel } from '../format';
  import { MAP_LIMIT } from '../mapLayout';
  import CopyButton from '../ui/CopyButton.svelte';
  import PageHeader from '../ui/PageHeader.svelte';
  import SetupCheck from '../ui/SetupCheck.svelte';
  import TailnetMap from '../ui/TailnetMap.svelte';
  import TrafficReadings from '../ui/TrafficReadings.svelte';

  const self = $derived(tailnet.self);
  const keyDays = $derived(tailnet.insights?.self_key_days ?? null);
  const ips = $derived(tailnet.status?.TailscaleIPs ?? self?.TailscaleIPs ?? []);
  const ipv4 = $derived(ips.find((i) => !i.includes(':')));
  const ipv6 = $derived(ips.find((i) => i.includes(':')));

  const hidden = $derived(Math.max(0, tailnet.peers.length - MAP_LIMIT));
  const ICONS = { connection: Power, device: Monitor, path: Route, exit: Globe, account: UserRound };

  const today = new Date().toDateString();
  function clock(at: number): string {
    const d = new Date(at);
    const time = d.toLocaleTimeString([], { hour: '2-digit', minute: '2-digit' });
    return d.toDateString() === today ? time : `${d.toLocaleDateString([], { day: 'numeric', month: 'short' })} ${time}`;
  }
</script>

<div class="page">
  <PageHeader title="Overview" subtitle={tailnet.activeAccount ? `${tailnet.accountName(tailnet.activeAccount)}${tailnet.hasMultipleAccounts ? ` · ${tailnet.accounts.length} accounts signed in` : ''}` : tailnet.tailnet?.Name ? `Tailnet ${tailnet.tailnet.Name}` : 'Your Tailscale connection at a glance'} />

  {#if tailnet.error}
    <SetupCheck />
    <div class="banner danger" role="alert">
      <TriangleAlert size={16} />
      <div class="grow"><strong>Can't reach Tailscale.</strong> <span class="muted break-anywhere">{tailnet.error}</span></div>
    </div>
  {/if}

  {#if tailnet.needsLogin}
    <div class="banner info" role="status">
      <LogIn size={16} />
      <div class="grow">
        <strong>You're signed out.</strong> <span class="muted">Sign in to connect this device to your tailnet.</span>
      </div>
      <button class="btn sm primary" onclick={() => tailnet.go('account')}>Go to Accounts</button>
    </div>
  {/if}

  {#if tailnet.state === 'NeedsMachineAuth'}
    <div class="banner info" role="status">
      <KeyRound size={16} />
      <div class="grow"><strong>Waiting for approval.</strong> <span class="muted">An admin of this tailnet has to approve this device before it can connect.</span></div>
    </div>
  {/if}

  {#each tailnet.warnings.filter((w) => w.kind !== 'needs_login') as w, i (`${w.kind}:${w.subject}:${i}`)}
    <div class="banner {w.severity === 'danger' ? 'danger' : 'warn'}" role="status">
      {#if w.kind === 'key_expiry'}<KeyRound size={16} />{:else}<TriangleAlert size={16} />{/if}
      <div class="grow">
        {#if w.kind === 'key_expiry'}<strong>{w.self_node ? 'This device' : w.subject}</strong> <span class="muted">{w.message}</span>{:else}{w.message}{/if}
      </div>
    </div>
  {/each}

  <div class="cols-map">
    <section class="card map-card" aria-labelledby="map-title">
      <div class="card-head">
        <h2 id="map-title">Tailnet</h2>
        <div class="legend">
          <span><i class="direct"></i>Direct</span><span><i class="relay"></i>Relayed</span><span><i></i>Idle</span><span><i class="offline"></i>Offline</span>
        </div>
      </div>
      <TailnetMap />
      {#if hidden}<div class="card-foot row"><button class="btn sm ghost" onclick={() => tailnet.go('devices')}>{hidden} more on the Devices page</button></div>{/if}
    </section>

    <div class="stack side">
      <section class="card" aria-labelledby="traffic-title">
        <div class="card-head"><h2 id="traffic-title">Traffic now</h2></div>
        <div class="card-body stack"><TrafficReadings now={tailnet.live} samples={tailnet.traffic} /></div>
      </section>
      <section class="card" aria-label="Connection summary">
        <div class="card-body">
          <dl class="kv">
            <dt>Devices online</dt>
            <dd>{tailnet.onlineCount} of {tailnet.deviceCount}</dd>
            <dt>Connections</dt>
            <dd>{tailnet.direct} direct, {tailnet.relayed} relayed</dd>
            <dt>Exit node</dt>
            <dd><button class="link" onclick={() => tailnet.go('exitnodes')}>{tailnet.exitNodeInUse?.HostName ?? `None (${tailnet.exitNodeOptions.length} available)`}</button></dd>
            <dt>Key expires</dt>
            <dd title={self?.KeyExpiry && keyDays !== null ? new Date(self.KeyExpiry).toLocaleDateString() : undefined}>{keyDays === null ? (self ? 'Never' : '–') : keyDays < 0 ? 'Expired' : keyDays === 0 ? 'Today' : `In ${keyDays} day${keyDays === 1 ? '' : 's'}`}</dd>
          </dl>
        </div>
      </section>
    </div>
  </div>

  <div class="cols-2">
    <section class="card" aria-labelledby="history-title">
      <div class="card-head"><h2 id="history-title">History</h2><span class="hint">Since the app started</span></div>
      {#if tailnet.history.length === 0}
        <div class="empty"><h3>Nothing has changed yet</h3><p>Devices coming and going, and connections switching between direct and relayed, are listed here.</p></div>
      {:else}
        <!-- svelte-ignore a11y_no_noninteractive_tabindex: a scrollable list must be reachable by keyboard (WCAG 2.1.1) -->
        <ul class="history" tabindex="0" aria-label="History">
          {#each tailnet.history as h (h.id)}
            {const Icon = $derived(ICONS[h.kind])}
            <li class={h.tone} data-peer-id={h.peer ?? undefined}><Icon size={14} /><span class="truncate" title={h.text}>{h.text}</span><time datetime={new Date(h.at).toISOString()}>{clock(h.at)}</time></li>
          {/each}
        </ul>
      {/if}
    </section>

    <section class="card" aria-labelledby="this-device">
      <div class="card-head"><h2 id="this-device">This device</h2></div>
      <div class="card-body">
        <dl class="kv">
          <dt>Name</dt>
          <dd>{self?.HostName ?? '–'}</dd>
          <dt>MagicDNS</dt>
          <dd><span class="mono truncate">{self?.DNSName?.replace(/\.$/, '') ?? '–'}</span>{#if self?.DNSName}<CopyButton value={self.DNSName.replace(/\.$/, '')} label="Copy MagicDNS name" />{/if}</dd>
          <dt>IPv4</dt>
          <dd><span class="mono">{ipv4 ?? '–'}</span>{#if ipv4}<CopyButton value={ipv4} label="Copy IPv4 address" />{/if}</dd>
          <dt>IPv6</dt>
          <dd><span class="mono truncate">{ipv6 ?? '–'}</span>{#if ipv6}<CopyButton value={ipv6} label="Copy IPv6 address" />{/if}</dd>
          <dt>Operating system</dt>
          <dd>{osLabel(self?.OS)}</dd>
          <dt>Tailscale version</dt>
          <dd>{tailnet.status?.Version?.split('-')[0] ?? '–'}</dd>
          <dt>Home DERP relay</dt>
          <dd>{self?.Relay ? self.Relay.toUpperCase() : '–'}</dd>
          <dt>Network mode</dt>
          <dd>{tailnet.status?.TUN === false ? 'Userspace networking' : 'Kernel TUN device'}</dd>
        </dl>
      </div>
    </section>
  </div>
</div>
