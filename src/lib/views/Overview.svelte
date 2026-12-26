<!-- ./src/lib/views/Overview.svelte -->
<script lang="ts">
  import { TriangleAlert, KeyRound, LogIn } from '@lucide/svelte';
  import { tailnet, peerPath } from '../state/app.svelte';
  import { formatBytes, osLabel, shortName } from '../format';
  import CopyButton from '../ui/CopyButton.svelte';
  import PageHeader from '../ui/PageHeader.svelte';
  import SetupCheck from '../ui/SetupCheck.svelte';

  const self = $derived(tailnet.self);
  const keyDays = $derived(tailnet.insights?.self_key_days ?? null);
  const ips = $derived(tailnet.status?.TailscaleIPs ?? self?.TailscaleIPs ?? []);
  const ipv4 = $derived(ips.find((i) => !i.includes(':')));
  const ipv6 = $derived(ips.find((i) => i.includes(':')));

  // Busiest connections first: this is the information Tailscale's own UI hides.
  const active = $derived(
    tailnet.online
      .filter((p) => (p.RxBytes ?? 0) + (p.TxBytes ?? 0) > 0 || p.Active)
      .sort((a, b) => (b.RxBytes ?? 0) + (b.TxBytes ?? 0) - ((a.RxBytes ?? 0) + (a.TxBytes ?? 0)))
      .slice(0, 6)
  );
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

  {#each tailnet.warnings.filter((w) => w.kind !== 'needs_login') as w, i (`${w.kind}:${w.subject}:${i}`)}
    <div class="banner {w.severity === 'danger' ? 'danger' : 'warn'}" role="status">
      {#if w.kind === 'key_expiry'}<KeyRound size={16} />{:else}<TriangleAlert size={16} />{/if}
      <div class="grow">
        {#if w.kind === 'key_expiry'}<strong>{w.self_node ? 'This device' : w.subject}</strong> <span class="muted">{w.message}</span>{:else}{w.message}{/if}
      </div>
    </div>
  {/each}

  <div class="stats">
    <div class="stat">
      <div class="k">Other devices online</div>
      <div class="v">{tailnet.online.length}<span class="faint">/{tailnet.peers.length}</span></div>
      <div class="s">{tailnet.peers.length - tailnet.online.length} offline</div>
    </div>
    <div class="stat">
      <div class="k">Connection paths</div>
      <div class="v">{tailnet.direct} <span class="faint">direct</span></div>
      <div class="s">{tailnet.relayed} relayed via DERP</div>
    </div>
    <div class="stat">
      <div class="k">Exit node</div>
      <div class="v">{tailnet.exitNodeInUse ? shortName(tailnet.exitNodeInUse.DNSName, tailnet.exitNodeInUse.HostName) : 'None'}</div>
      <div class="s">{tailnet.exitNodeInUse ? 'Routing all internet traffic' : `${tailnet.exitNodeOptions.length} available`}</div>
    </div>
    <div class="stat">
      <div class="k">Key expires</div>
      <div class="v">{keyDays === null ? '–' : keyDays < 0 ? 'Expired' : keyDays === 0 ? 'Today' : `${keyDays} day${keyDays === 1 ? '' : 's'}`}</div>
      <div class="s">{self?.KeyExpiry && keyDays !== null ? new Date(self.KeyExpiry).toLocaleDateString() : 'No expiry reported'}</div>
    </div>
  </div>

  <div class="cols-2">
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

    <section class="card" aria-labelledby="active-conns">
      <div class="card-head">
        <h2 id="active-conns">Busiest connections</h2>
        <button class="btn sm ghost" onclick={() => tailnet.go('devices')}>All devices</button>
      </div>
      {#if active.length === 0}
        <div class="empty"><h3>No traffic yet</h3><p>Connections appear here once devices start talking.</p></div>
      {:else}
        <div class="table-wrap">
          <table class="table">
            <thead>
              <tr><th>Device</th><th>Path</th><th class="num">Traffic</th></tr>
            </thead>
            <tbody>
              {#each active as p (p.ID)}
                {const path = $derived(peerPath(p))}
                <tr data-peer-id={p.ID}>
                  <td>
                    <div class="row"><span class="dot ok"></span><span class="truncate">{p.HostName}</span></div>
                  </td>
                  <td>
                    {#if path === 'direct'}<span class="badge ok">Direct</span>{:else if path === 'relay'}<span class="badge warn">DERP {(p.Relay ?? '').toUpperCase()}</span>{:else}<span class="badge">Idle</span>{/if}
                  </td>
                  <td class="num nowrap"><span title="Received">↓ {formatBytes(p.RxBytes)}</span> <span class="faint" title="Sent">↑ {formatBytes(p.TxBytes)}</span></td>
                </tr>
              {/each}
            </tbody>
          </table>
        </div>
      {/if}
    </section>
  </div>
  <p class="hint">Updates automatically while this window is open.</p>
</div>
