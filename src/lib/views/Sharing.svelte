<!-- ./src/lib/views/Sharing.svelte
     Share local services over Tailscale. Rust (serve.rs) validates every input, builds the commands and
     decides what is allowed; this page lists, collects input and asks for confirmation. -->
<script lang="ts">
  import { untrack } from 'svelte';
  import { Ellipsis, Globe, Lock, Plus, RefreshCw, Trash2, TriangleAlert } from '@lucide/svelte';
  import { toasts } from '../state/toast.svelte';
  import { tailnet } from '../state/app.svelte';
  import { latest } from '../latest';
  import { errorMessage, serveAdd, serveGet, serveRemove, serveReset, serveSetFunnel } from '../tauriApi';
  import type { BackendScheme, ServeAddRequest, ServeEntry, ServeEntryRef, ServeMode, ServeView } from '../types';
  import CertCard from '../ui/CertCard.svelte';
  import CopyButton from '../ui/CopyButton.svelte';
  import Dialog from '../ui/Dialog.svelte';
  import DriveCard from '../ui/DriveCard.svelte';
  import Menu from '../ui/Menu.svelte';
  import PageHeader from '../ui/PageHeader.svelte';
  import Toggle from '../ui/Toggle.svelte';

  const MODES: [ServeMode, string][] = [
    ['https', 'HTTPS (recommended)'],
    ['http', 'HTTP'],
    ['tcp', 'TCP (raw)'],
    ['tls-terminated-tcp', 'TCP with TLS added by Tailscale']
  ];
  const MODE_LABEL: Record<ServeMode, string> = { https: 'HTTPS', http: 'HTTP', tcp: 'TCP', 'tls-terminated-tcp': 'TLS-terminated TCP' };
  const HANDLER_LABEL = { proxy: 'Local service', file: 'File or folder', text: 'Text', redirect: 'Redirect', tcp: 'TCP forward' } as const;

  let view = $state<ServeView | null>(null);
  let loadError = $state('');
  let loading = $state(true);
  let busy = $state(false);

  const entries = $derived(view?.entries ?? []);
  const publicEntries = $derived(entries.filter((e) => e.public));
  const removable = $derived(entries.filter((e) => e.removable));

  const begin = latest();
  async function load() {
    const current = begin();
    loading = true;
    try {
      const read = await serveGet();
      if (!current()) return;
      view = read;
      loadError = '';
    } catch (e) {
      if (!current()) return;
      view = null;
      loadError = errorMessage(e);
    } finally {
      if (current()) loading = false;
    }
  }
  // Read again when another account is connected, or Tailscale connects or disconnects.
  $effect(() => {
    void tailnet.connection;
    untrack(() => void load());
  });

  /** Runs one operation that returns the refreshed list; errors are shown where the user is looking. */
  async function run(op: () => Promise<ServeView>, onError: (message: string) => void = (m) => toasts.error(m)): Promise<boolean> {
    busy = true;
    try {
      view = await op();
      loadError = '';
      if (view.notice) toasts.success(view.notice);
      return true;
    } catch (e) {
      onError(errorMessage(e));
      // The list may have changed under us (or the change half-applied): show the truth.
      void serveGet().then((v) => (view = v)).catch(() => {});
      return false;
    } finally {
      busy = false;
    }
  }

  const refOf = (e: ServeEntry): ServeEntryRef => ({ mode: e.mode, port: e.port, path: e.path });

  // ----- Add -----
  let addOpen = $state(false);
  let addError = $state('');
  let mode = $state<ServeMode>('https');
  let targetPort = $state('');
  let path = $state('');
  let externalPort = $state('');
  let targetHost = $state('127.0.0.1');
  let targetScheme = $state<BackendScheme>('http');
  const isWeb = $derived(mode === 'https' || mode === 'http');

  function openAdd() {
    mode = 'https';
    targetPort = '';
    path = '';
    externalPort = '';
    targetHost = '127.0.0.1';
    targetScheme = 'http';
    addError = '';
    addOpen = true;
  }

  const num = (text: string) => Number.parseInt(text.trim(), 10) || 0;

  async function submitAdd() {
    const req: ServeAddRequest = { mode, target_port: num(targetPort), target_host: targetHost };
    if (externalPort.trim()) req.external_port = num(externalPort);
    if (isWeb) {
      req.target_scheme = targetScheme;
      if (path.trim()) req.path = path.trim();
    }
    addError = '';
    if (await run(() => serveAdd(req), (m) => (addError = m))) addOpen = false;
  }

  // ----- Remove / reset -----
  const stop = (e: ServeEntry) => run(() => serveRemove(refOf(e)));

  let resetOpen = $state(false);
  let resetError = $state('');
  async function confirmReset() {
    resetError = '';
    if (await run(() => serveReset(), (m) => (resetError = m))) resetOpen = false;
  }

  // ----- Funnel (public internet) -----
  let funnelTarget = $state<ServeEntry | null>(null);
  let ack = $state(false);
  let funnelError = $state('');
  const sameAddress = $derived(funnelTarget ? entries.filter((e) => e.port === funnelTarget?.port) : []);

  function askFunnel(e: ServeEntry) {
    funnelTarget = e;
    ack = false;
    funnelError = '';
  }

  async function confirmFunnel() {
    const target = funnelTarget;
    if (!target || !ack) return;
    // Rust only accepts this when the URL equals the address it computes itself.
    const ok = await run(() => serveSetFunnel(refOf(target), true, target.url), (m) => (funnelError = m));
    if (ok && funnelTarget === target) funnelTarget = null;
  }
</script>

<div class="page">
  <PageHeader title="Sharing" subtitle="Share services (Serve) and folders with your other devices, and optionally a service with the internet (Funnel).">
    {#snippet actions()}
      <button class="btn" onclick={load} disabled={loading || busy}><RefreshCw size={14} /> Refresh</button>
      <button class="btn danger-outline" onclick={() => { resetError = ''; resetOpen = true; }} disabled={busy || removable.length === 0}><Trash2 size={14} /> Reset all…</button>
      <button class="btn primary" onclick={openAdd} disabled={busy || !!loadError}><Plus size={14} /> Share a service</button>
    {/snippet}
  </PageHeader>

  {#if loadError}
    <div class="banner danger" role="alert"><div class="grow break-anywhere">{loadError}</div></div>
  {/if}

  {#if publicEntries.length > 0}
    <div class="banner warn" role="status">
      <TriangleAlert size={16} />
      <div class="grow">
        <strong>{publicEntries.length === 1 ? '1 entry is' : `${publicEntries.length} entries are`} public on the internet.</strong>
        Anyone can reach {publicEntries.length === 1 ? 'it' : 'them'} without a Tailscale account. Use the actions menu to make an entry private again.
      </div>
    </div>
  {/if}

  {#if view && view.services.length > 0}
    <div class="banner info" role="status"><div class="grow">{view.services.length} Tailscale {view.services.length === 1 ? 'Service is' : 'Services are'} configured on this device ({view.services.join(', ')}). They are managed with the <span class="mono">tailscale serve --service</span> command and are not shown or changed here.</div></div>
  {/if}

  <section class="card" aria-label="Shared services">
    <div class="card-head"><h2>Shared from this device</h2>{#if view}<span class="faint">{entries.length} {entries.length === 1 ? 'entry' : 'entries'}</span>{/if}</div>
    {#if loading && !view}
      <div class="empty"><h3>Reading what this device shares…</h3></div>
    {:else if view && entries.length === 0}
      <div class="empty">
        <h3>Nothing is shared</h3>
        <p>Share a web app, a dev server or a database port with the rest of your tailnet. It stays private to your devices unless you turn on Funnel.</p>
        <button class="btn primary" onclick={openAdd} disabled={busy}><Plus size={14} /> Share a service</button>
      </div>
    {:else if view}
      <div class="table-wrap">
        <table class="table">
          <thead><tr><th>Address on your tailnet</th><th>Points to</th><th>Access</th><th class="num"><span class="sr-only">Actions</span></th></tr></thead>
          <tbody>
            {#each entries as e (e.id)}
              <tr data-copy={e.url} data-copy-label="address">
                <td class="cell-medium">
                  <div class="row gap-0">
                    <span class="mono break-anywhere">{e.url}</span>
                    <CopyButton value={e.url} label="Copy address {e.url}" />
                  </div>
                  <div class="cell-sub">{MODE_LABEL[e.mode]}{#if e.foreground} · running session{/if}</div>
                </td>
                <td class="cell-medium">
                  <div class="mono break-anywhere">{e.target}</div>
                  <div class="cell-sub">{HANDLER_LABEL[e.handler]}</div>
                </td>
                <td>
                  {#if e.public}
                    <span class="badge danger"><Globe size={12} /> Public</span>
                  {:else}
                    <span class="badge"><Lock size={12} /> Tailnet only</span>
                  {/if}
                </td>
                <td class="num">
                  <Menu label="Actions for {e.url}" triggerLabel="Actions for {e.url}" triggerClass="btn ghost icon sm" disabled={busy}>
                    {#snippet trigger()}<Ellipsis size={16} />{/snippet}
                    {#snippet children({ close })}
                      {#if e.public}
                        <button type="button" role="menuitem" class="menu-item" onclick={() => { close(); void run(() => serveSetFunnel(refOf(e), false, null)); }}>
                          <span class="menu-check"><Lock size={14} /></span>
                          <span class="menu-text"><span class="menu-title">Make private</span><span class="menu-sub">Tailnet devices only</span></span>
                        </button>
                      {:else if !e.funnel_blocked}
                        <button type="button" role="menuitem" class="menu-item" onclick={() => { close(); askFunnel(e); }}>
                          <span class="menu-check"><Globe size={14} /></span>
                          <span class="menu-text"><span class="menu-title">Make public…</span><span class="menu-sub">Funnel: reachable from the internet</span></span>
                        </button>
                      {:else}
                        <div class="menu-note">Public sharing unavailable: {e.funnel_blocked}</div>
                      {/if}
                      {#if e.removable}
                        <div class="menu-sep" role="separator"></div>
                        <button type="button" role="menuitem" class="menu-item" onclick={() => { close(); void stop(e); }}>
                          <span class="menu-check"><Trash2 size={14} /></span>
                          <span class="menu-text"><span class="menu-title">Stop sharing</span></span>
                        </button>
                      {/if}
                    {/snippet}
                  </Menu>
                </td>
              </tr>
            {/each}
          </tbody>
        </table>
      </div>
    {/if}
  </section>

  <p class="hint">Only services on this device (localhost, 127.0.0.1, [::1]) can be shared. Tailnet access still follows your access controls. This page lists everything <span class="mono">tailscale serve</span> reports, including entries you made with the command line.</p>

  <DriveCard />

  <CertCard />
</div>

<!-- Add -->
<Dialog open={addOpen} title="Share a local service" description="Other devices on your tailnet can open it at this device's Tailscale address. It is not public." wide onclose={() => (addOpen = false)}>
  <div class="form-grid">
    <div class="field">
      <label for="share-port">Port of the service on this device</label>
      <input id="share-port" class="input mono" inputmode="numeric" autocomplete="off" placeholder="3000" bind:value={targetPort} onkeydown={(e) => e.key === 'Enter' && submitAdd()} />
    </div>
    <div class="field">
      <label for="share-mode">Share as</label>
      <select id="share-mode" class="select" bind:value={mode}>
        {#each MODES as [id, label] (id)}<option value={id}>{label}</option>{/each}
      </select>
    </div>
    {#if isWeb}
      <div class="field">
        <label for="share-path">Path (optional)</label>
        <input id="share-path" class="input mono" autocomplete="off" spellcheck="false" placeholder="/ (the root)" bind:value={path} />
      </div>
    {/if}
  </div>
  <details>
    <summary>More options</summary>
    <div class="form-grid mt-8">
      <div class="field">
        <label for="share-ext">Shared port (tailnet side)</label>
        <input id="share-ext" class="input mono" inputmode="numeric" autocomplete="off" placeholder={mode === 'https' ? '443' : mode === 'http' ? '80' : 'same as the service'} bind:value={externalPort} />
      </div>
      <div class="field">
        <label for="share-host">Local address</label>
        <select id="share-host" class="select mono" bind:value={targetHost}>
          <option value="127.0.0.1">127.0.0.1</option>
          <option value="localhost">localhost</option>
          <option value="[::1]">[::1]</option>
        </select>
      </div>
      {#if isWeb}
        <div class="field">
          <label for="share-scheme">The service speaks</label>
          <select id="share-scheme" class="select" bind:value={targetScheme}>
            <option value="http">HTTP</option>
            <option value="https">HTTPS</option>
            <option value="https+insecure">HTTPS with a self-signed certificate</option>
          </select>
        </div>
      {/if}
    </div>
  </details>
  <p class="hint">HTTPS needs HTTPS certificates to be enabled for your tailnet in the admin console. Sharing a path that already exists replaces it.</p>
  {#if addError}<div class="banner danger" role="alert"><div class="grow break-anywhere">{addError}</div></div>{/if}
  {#snippet footer()}
    <button class="btn" onclick={() => (addOpen = false)}>Cancel</button>
    <button class="btn primary" onclick={submitAdd} disabled={busy || !targetPort.trim()}>{busy ? 'Sharing…' : 'Share on my tailnet'}</button>
  {/snippet}
</Dialog>

<!-- Reset -->
<Dialog open={resetOpen} title="Stop sharing everything?" description="Removes every entry listed here, including any that are public. Your local services keep running; they just stop being shared." error={resetError} onclose={() => (resetOpen = false)}>
  <p class="muted">{removable.length} {removable.length === 1 ? 'entry' : 'entries'} will be removed. You can share them again afterwards.</p>
  {#snippet footer()}
    <button class="btn" onclick={() => (resetOpen = false)}>Cancel</button>
    <button class="btn danger" onclick={confirmReset} disabled={busy}><Trash2 size={14} /> {busy ? 'Removing…' : 'Stop sharing everything'}</button>
  {/snippet}
</Dialog>

<!-- Funnel: public internet -->
<Dialog open={funnelTarget !== null} title="Make this public on the internet?" wide onclose={() => (funnelTarget = null)}>
  {#if funnelTarget}
    <div class="banner danger" role="alert">
      <TriangleAlert size={16} />
      <div class="grow break-anywhere">
        <strong>Funnel makes <span class="mono">{funnelTarget.url}</span> reachable by anyone on the internet</strong>, with no Tailscale account or device. Search engines and scanners will find it too. Your local service at <span class="mono">{funnelTarget.target}</span> will answer strangers.
      </div>
    </div>
    {#if sameAddress.length > 1}
      <div>
        <p class="muted">Funnel applies to the whole port {funnelTarget.port}, so these entries become public together:</p>
        <ul class="mono">{#each sameAddress as s (s.id)}<li class="break-anywhere">{s.url}</li>{/each}</ul>
      </div>
    {/if}
    <p class="muted">Make sure the service has its own sign-in and is kept up to date. This needs HTTPS certificates and permission for Funnel on this device in your tailnet policy (the <span class="mono">funnel</span> node attribute); if either is missing Tailscale refuses and nothing changes.</p>
    <div class="ack">
      <Toggle checked={ack} label="I understand that {funnelTarget.url} will be public on the internet" disabled={busy} onchange={(v) => (ack = v)} />
      <span>I understand that <span class="mono break-anywhere">{funnelTarget.url}</span> will be public on the internet.</span>
    </div>
    {#if funnelError}<div class="banner danger" role="alert"><div class="grow break-anywhere">{funnelError}</div></div>{/if}
  {/if}
  {#snippet footer()}
    <button class="btn" onclick={() => (funnelTarget = null)}>Cancel</button>
    <button class="btn danger" onclick={confirmFunnel} disabled={busy || !ack}><Globe size={14} /> {busy ? 'Turning on…' : 'Make public'}</button>
  {/snippet}
</Dialog>
