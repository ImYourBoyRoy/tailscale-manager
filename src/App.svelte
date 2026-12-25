<!-- ./src/App.svelte -->
<script lang="ts">
  import { onMount } from 'svelte';
  import { ChevronsLeft, ChevronsRight, CircleAlert, Info, Moon, Power, Sun, SunMoon, Terminal } from '@lucide/svelte';
  import { NAV } from './lib/nav';
  import { pageKey, shortcut } from './lib/platform';
  import { tailnet } from './lib/state/app.svelte';
  import { ctxMenu } from './lib/state/contextmenu.svelte';
  import { buildMenu } from './lib/contextMenu';
  import { copyText } from './lib/clipboard';
  import { runDeviceAction } from './lib/deviceActions';
  import AccountSwitcher from './lib/ui/AccountSwitcher.svelte';
  import BrandMark from './lib/ui/BrandMark.svelte';
  import AboutDialog from './lib/ui/AboutDialog.svelte';
  import CommandPalette from './lib/ui/CommandPalette.svelte';
  import ContextMenu from './lib/ui/ContextMenu.svelte';
  import CopyButton from './lib/ui/CopyButton.svelte';
  import DebugConsole from './lib/ui/DebugConsole.svelte';
  import Toasts from './lib/ui/Toasts.svelte';
  import Overview from './lib/views/Overview.svelte';
  import Devices from './lib/views/Devices.svelte';
  import ExitNodes from './lib/views/ExitNodes.svelte';
  import Settings from './lib/views/Settings.svelte';
  import Network from './lib/views/Network.svelte';
  import Accounts from './lib/views/Accounts.svelte';
  import Updates from './lib/views/Updates.svelte';
  import Agents from './lib/views/Agents.svelte';
  import Sharing from './lib/views/Sharing.svelte';
  import Policy from './lib/views/Policy.svelte';
  import { admin } from './lib/state/admin.svelte';

  // Right-click: no web page menu (Reload, Inspect...). Editable fields keep their own Cut/Copy/Paste menu; everything
  // else gets actions for what was clicked and the open page. In a dev build, Shift + right-click keeps the web menu.
  function onContext(e: MouseEvent) {
    const t = e.target instanceof Element ? e.target : null;
    if (t?.closest('input, textarea, [contenteditable=""], [contenteditable="true"]')) return;
    if (import.meta.env.DEV && e.shiftKey) return;
    e.preventDefault();
    const peerId = t?.closest<HTMLElement>('[data-peer-id]')?.dataset.peerId;
    const peer = peerId ? (tailnet.peers.find((p) => p.ID === peerId) ?? null) : null;
    const copyEl = t?.closest<HTMLElement>('[data-copy]');
    const items = buildMenu(
      {
        selection: window.getSelection()?.toString().trim() ?? '',
        copy: copyEl?.dataset.copy ? { value: copyEl.dataset.copy, label: copyEl.dataset.copyLabel ?? 'value' } : null,
        peer,
        favorite: peer ? tailnet.isFavorite(peer.ID) : false,
        view: tailnet.view,
        running: tailnet.running,
        filesWaiting: tailnet.filesWaiting.length,
        exitNode: tailnet.exitNodeInUse?.HostName ?? null
      },
      {
        copy: (text, done) => void copyText(text, done),
        device: (action, p) => void runDeviceAction(action, p),
        toggleFavorite: (id) => void tailnet.toggleFavorite(id),
        refresh: () => void Promise.all([tailnet.refresh(), tailnet.refreshAccounts()]),
        toggleConnection: () => void tailnet.toggleConnection(),
        receiveFiles: () => void tailnet.receiveFiles(),
        stopExitNode: () => void tailnet.useExitNode(null),
        checkAppUpdate: () => void tailnet.checkAppUpdate(),
        openPalette: () => (tailnet.paletteOpen = true)
      }
    );
    ctxMenu.show(e.clientX, e.clientY, items);
  }

  const THEMES = [
    ['system', 'System theme', SunMoon],
    ['light', 'Light theme', Sun],
    ['dark', 'Dark theme', Moon]
  ] as const;

  onMount(() => {
    const stop = tailnet.init();
    const onKey = (e: KeyboardEvent) => {
      if (!(e.ctrlKey || e.metaKey) || e.altKey || e.shiftKey) return;
      if (e.key.toLowerCase() === 'k') {
        e.preventDefault();
        tailnet.paletteOpen = !tailnet.paletteOpen;
        return;
      }
      const page = NAV.findIndex((_, i) => pageKey(i) === e.key);
      if (page >= 0) {
        e.preventDefault();
        tailnet.go(NAV[page].id);
      }
      if (e.key === '`') {
        e.preventDefault();
        tailnet.debugOpen = !tailnet.debugOpen;
      }
    };
    window.addEventListener('keydown', onKey);
    return () => {
      stop();
      window.removeEventListener('keydown', onKey);
    };
  });

  const statusTone = $derived(tailnet.error ? 'danger' : tailnet.running ? 'ok' : tailnet.needsLogin ? 'warn' : '');
  const statusText = $derived(tailnet.error ? 'Unavailable' : tailnet.stateLabel);
</script>

<div class={{ shell: true, collapsed: tailnet.sidebarCollapsed }}>
  <a class="skip" href="#content">Skip to content</a>

  <nav class="sidebar" aria-label="Main navigation">
    <div class="brand">
      <BrandMark />
      {#if !tailnet.sidebarCollapsed}<span class="brand-name">Tailscale Manager</span>{/if}
    </div>

    <ul class="nav">
      {#each NAV as item, i (item.id)}
        {const Icon = $derived(item.icon)}
        <li>
          <button
            type="button"
            class="nav-item"
            aria-current={tailnet.view === item.id ? 'page' : undefined}
            aria-label={tailnet.sidebarCollapsed ? item.label : undefined}
            title={tailnet.sidebarCollapsed ? `${item.label} (${shortcut(pageKey(i))})` : shortcut(pageKey(i))}
            onclick={() => tailnet.go(item.id)}
          >
            <Icon size={17} />
            {#if !tailnet.sidebarCollapsed}<span>{item.label}</span>
              {#if item.id === 'devices' && tailnet.peers.length}<span class="count">{tailnet.online.length}</span>{/if}
            {/if}
            {#if item.id === 'devices' && tailnet.filesWaiting.length}<span class="attention" role="img" aria-label="{tailnet.filesWaiting.length} Taildrop {tailnet.filesWaiting.length === 1 ? 'file is' : 'files are'} waiting"></span>{/if}
            {#if item.id === 'updates' && tailnet.updateAttention}<span class="attention" role="img" aria-label="An update is waiting"></span>{/if}
            {#if item.id === 'policy' && admin.pending.length}<span class="attention" role="img" aria-label="A policy change is waiting for approval"></span>{/if}
          </button>
        </li>
      {/each}
    </ul>

    <div class="side-foot">
      <button type="button" class="nav-item" aria-label="About Tailscale Manager" title="About, GitHub and website" onclick={() => (tailnet.aboutOpen = true)}>
        <Info size={17} />{#if !tailnet.sidebarCollapsed}<span>About</span>{/if}
      </button>
      <button type="button" class="nav-item" aria-pressed={tailnet.debugOpen} aria-label="Toggle debug console" title={`Debug console (${shortcut('`')})`} onclick={() => (tailnet.debugOpen = !tailnet.debugOpen)}>
        <Terminal size={17} />{#if !tailnet.sidebarCollapsed}<span>Debug console</span>{/if}
      </button>
      {#if !tailnet.sidebarCollapsed}
        <div class="segmented full" role="group" aria-label="Theme">
          {#each THEMES as [id, label, Icon] (id)}
            <button type="button" aria-pressed={tailnet.theme === id} aria-label={label} title={label} onclick={() => tailnet.setTheme(id)}><Icon size={15} /></button>
          {/each}
        </div>
      {/if}
      <button type="button" class="nav-item" aria-label={tailnet.sidebarCollapsed ? 'Expand sidebar' : 'Collapse sidebar'} aria-expanded={!tailnet.sidebarCollapsed} onclick={() => tailnet.toggleSidebar()}>
        {#if tailnet.sidebarCollapsed}<ChevronsRight size={17} />{:else}<ChevronsLeft size={17} /><span>Collapse</span>{/if}
      </button>
    </div>
  </nav>

  <div class="main">
    <header class="topbar">
      <div class="row" role="status" aria-live="polite">
        <span class="dot {statusTone}"></span>
        <strong>{statusText}</strong>
        {#if tailnet.self && tailnet.running}<span class="muted truncate">· {tailnet.self.HostName}</span>{/if}
      </div>
      <span class="spacer"></span>
      {#if tailnet.localIp}
        <span class="row gap-0"><span class="mono">{tailnet.localIp}</span><CopyButton value={tailnet.localIp} label="Copy this device's Tailscale IP" /></span>
      {/if}
      {#if tailnet.error}
        <CircleAlert size={16} class="text-danger" />
      {/if}
      {#if tailnet.accounts.length > 0}<AccountSwitcher />{/if}
      <button class="btn sm {tailnet.running ? '' : 'primary'}" disabled={tailnet.busy || tailnet.needsLogin} onclick={() => tailnet.toggleConnection()}>
        <Power size={14} />{tailnet.busy ? 'Working…' : tailnet.running ? 'Disconnect' : 'Connect'}
      </button>
    </header>

    <main id="content" class="content" tabindex="-1">
      {#if !tailnet.loaded}
        <div class="page"><div class="empty"><h3>Connecting to Tailscale…</h3></div></div>
      {:else if tailnet.view === 'overview'}<Overview />
      {:else if tailnet.view === 'devices'}<Devices />
      {:else if tailnet.view === 'exitnodes'}<ExitNodes />
      {:else if tailnet.view === 'settings'}<Settings />
      {:else if tailnet.view === 'network'}<Network />
      {:else if tailnet.view === 'account'}<Accounts />
      {:else if tailnet.view === 'updates'}<Updates />
      {:else if tailnet.view === 'agents'}<Agents />
      {:else if tailnet.view === 'sharing'}<Sharing />
      {:else if tailnet.view === 'policy'}<Policy />
      {/if}
    </main>

    {#if tailnet.debugOpen}<DebugConsole />{/if}
  </div>
</div>

{#if tailnet.paletteOpen}<CommandPalette />{/if}
<ContextMenu />
<AboutDialog />
<Toasts />

<svelte:window oncontextmenu={onContext} />
