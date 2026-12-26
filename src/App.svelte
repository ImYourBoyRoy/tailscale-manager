<!-- ./src/App.svelte -->
<script lang="ts">
  import { onMount } from 'svelte';
  import { ArrowDown, ArrowUp, Check, Globe, Info, Moon, PanelLeftClose, PanelLeftOpen, Search, Send, Sun, SunMoon, Terminal } from '@lucide/svelte';
  import { NAV, NAV_GROUPS } from './lib/nav';
  import { pageKey, shortcut } from './lib/platform';
  import { tailnet } from './lib/state/app.svelte';
  import { ctxMenu } from './lib/state/contextmenu.svelte';
  import { buildMenu } from './lib/contextMenu';
  import { copyText } from './lib/clipboard';
  import { runDeviceAction } from './lib/deviceActions';
  import AccountSwitcher from './lib/ui/AccountSwitcher.svelte';
  import AboutDialog from './lib/ui/AboutDialog.svelte';
  import CommandPalette from './lib/ui/CommandPalette.svelte';
  import ContextMenu from './lib/ui/ContextMenu.svelte';
  import CopyButton from './lib/ui/CopyButton.svelte';
  import DebugConsole from './lib/ui/DebugConsole.svelte';
  import DeviceGlyph from './lib/ui/DeviceGlyph.svelte';
  import Menu from './lib/ui/Menu.svelte';
  import SendDialog from './lib/ui/SendDialog.svelte';
  import Toggle from './lib/ui/Toggle.svelte';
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
  import { toasts } from './lib/state/toast.svelte';
  import { formatRate } from './lib/format';
  import { subscribeFileDrag, type FileDrag } from './lib/tauriApi';

  // Right-click: no web page menu (Reload, Inspect...). Editable fields keep their own Cut/Copy/Paste menu; everything
  // else gets actions for what was clicked and the open page. In a dev build, Shift + right-click keeps the web menu.
  function onContext(e: MouseEvent) {
    const t = e.target instanceof Element ? e.target : null;
    if (t?.closest('input, textarea, [contenteditable=""], [contenteditable="true"]')) return;
    if (import.meta.env.DEV && e.shiftKey) return;
    e.preventDefault();
    // The app's menu would open behind a dialog, for a page that cannot be used right now.
    if (document.querySelector('dialog[open]')) return;
    const peerId = t?.closest<HTMLElement>('[data-peer-id]')?.dataset.peerId;
    const peer = peerId ? (tailnet.peers.find((p) => p.ID === peerId) ?? null) : null;
    const copyEl = t?.closest<HTMLElement>('[data-copy]');
    const items = buildMenu(
      {
        selection: window.getSelection()?.toString().trim() ?? '',
        copy: copyEl?.dataset.copy ? { value: copyEl.dataset.copy, label: copyEl.dataset.copyLabel ?? 'value' } : null,
        peer,
        ssh: peer ? tailnet.sshCommand(peer) !== null : false,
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

  /** Files dragged from the file manager: dropped on a device they are offered to it. */
  function onDrag(d: FileDrag) {
    const dialog = document.querySelector('dialog[open]');
    const under = d.type === 'leave' || dialog ? null : document.elementFromPoint(d.x, d.y)?.closest<HTMLElement>('[data-peer-id]')?.dataset.peerId;
    tailnet.dropTarget = d.type === 'over' ? (under ?? null) : null;
    if (d.type !== 'drop' || d.paths.length === 0) return;
    if (tailnet.sendRequest) tailnet.requestSend(tailnet.sendRequest.peer, d.paths);
    if (dialog) return; // the "Share a folder" dialog takes its own drops
    const peer = tailnet.peer(under ?? null);
    if (peer) tailnet.requestSend(peer, d.paths);
    else toasts.info('Drop files on a device to send them to it.');
  }

  onMount(() => {
    const stop = tailnet.init();
    admin.start();
    let gone = false;
    let stopDrag: (() => void) | null = null;
    void subscribeFileDrag(onDrag).then((u) => {
      if (gone) u?.();
      else stopDrag = u;
    });
    const onKey = (e: KeyboardEvent) => {
      if (!(e.ctrlKey || e.metaKey) || e.altKey || e.shiftKey) return;
      const dialogOpen = document.querySelector('dialog[open]') !== null;
      if (e.key.toLowerCase() === 'k') {
        e.preventDefault();
        if (!dialogOpen) tailnet.paletteOpen = true;
        return;
      }
      // Changing the page under an open dialog would leave it (and what was typed) without its page.
      if (dialogOpen) return;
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
      gone = true;
      stopDrag?.();
      window.removeEventListener('keydown', onKey);
    };
  });

  const statusTone = $derived(tailnet.error ? 'danger' : tailnet.running ? 'ok' : tailnet.canToggle ? 'off' : 'warn');
  const statusText = $derived(tailnet.error ? 'Unavailable' : tailnet.stateLabel);
</script>

{#snippet navItem(item: (typeof NAV)[number])}
  {const Icon = $derived(item.icon)}
  {const key = $derived(shortcut(pageKey(NAV.indexOf(item))))}
  <li>
    <button
      type="button"
      class="nav-item"
      aria-current={tailnet.view === item.id ? 'page' : undefined}
      aria-label={tailnet.sidebarCollapsed ? item.label : undefined}
      title={tailnet.sidebarCollapsed ? `${item.label} (${key})` : key}
      onclick={() => tailnet.go(item.id)}
    >
      <Icon size={16} />
      {#if !tailnet.sidebarCollapsed}<span>{item.label}</span>
        {#if item.id === 'devices' && tailnet.peers.length}<span class="count">{tailnet.onlineCount}</span>{/if}
      {/if}
      {#if item.id === 'devices' && tailnet.filesWaiting.length}<span class="attention" role="img" aria-label="{tailnet.filesWaiting.length} Taildrop {tailnet.filesWaiting.length === 1 ? 'file is' : 'files are'} waiting"></span>{/if}
      {#if item.id === 'updates' && tailnet.updateAttention}<span class="attention" role="img" aria-label="An update is waiting"></span>{/if}
      {#if item.id === 'policy' && admin.pending.length}<span class="attention" role="img" aria-label="A policy change is waiting for approval"></span>{/if}
    </button>
  </li>
{/snippet}

<div class={{ shell: true, collapsed: tailnet.sidebarCollapsed }}>
  <a class="skip" href="#content">Skip to content</a>

  <nav class="sidebar" aria-label="Main navigation">
    <div class="conn">
      {#if tailnet.sidebarCollapsed}
        <Toggle checked={tailnet.running} label="Tailscale connection" disabled={tailnet.busy || !tailnet.canToggle} onchange={() => tailnet.toggleConnection()} />
      {:else}
        <div class="conn-head">
          <DeviceGlyph peer={tailnet.self ?? { OS: '', HostName: '' }} tone={statusTone} />
          <div class="conn-text">
            <div class="conn-name truncate">{tailnet.self?.HostName || 'This device'}</div>
            <div class="conn-state truncate">{tailnet.busy ? 'Working…' : statusText}</div>
          </div>
          <Toggle checked={tailnet.running} label="Tailscale connection" disabled={tailnet.busy || !tailnet.canToggle} onchange={() => tailnet.toggleConnection()} />
        </div>
        {#if tailnet.localIp}
          <div class="conn-ip"><span class="mono">{tailnet.localIp}</span><CopyButton value={tailnet.localIp} label="Copy this device's Tailscale IP" /></div>
        {/if}
        {#if tailnet.accounts.length > 0}<AccountSwitcher />{/if}
      {/if}
    </div>

    <div class="nav">
      {#each NAV_GROUPS as g (g.label)}
        <div class="nav-group" id="nav-{g.label}">{g.label}</div>
        <ul aria-labelledby="nav-{g.label}">
          {#each g.pages as id (id)}
            {const item = $derived(NAV.find((n) => n.id === id))}
            {#if item}{@render navItem(item)}{/if}
          {/each}
        </ul>
      {/each}
    </div>

    <div class="side-foot">
      <Menu label="Theme" triggerLabel="Theme" triggerClass="btn ghost icon" align="start">
        {#snippet trigger()}{const Icon = $derived(THEMES.find((t) => t[0] === tailnet.theme)?.[2] ?? SunMoon)}<Icon size={16} />{/snippet}
        {#snippet children({ close })}
          {#each THEMES as [id, label, Icon] (id)}
            <button type="button" role="menuitemradio" aria-checked={tailnet.theme === id} class="menu-item" onclick={() => { close(); tailnet.setTheme(id); }}>
              <Icon size={15} /><span class="menu-text">{label}</span><span class="spacer"></span>{#if tailnet.theme === id}<Check size={14} />{/if}
            </button>
          {/each}
        {/snippet}
      </Menu>
      <button type="button" class="btn ghost icon" aria-label="About Tailscale Manager" title="About, GitHub and website" onclick={() => (tailnet.aboutOpen = true)}><Info size={16} /></button>
      {#if !tailnet.sidebarCollapsed}<span class="spacer"></span>{/if}
      <button type="button" class="btn ghost icon" aria-label={tailnet.sidebarCollapsed ? 'Expand sidebar' : 'Collapse sidebar'} title={tailnet.sidebarCollapsed ? 'Expand sidebar' : 'Collapse sidebar'} onclick={() => tailnet.toggleSidebar()}>
        {#if tailnet.sidebarCollapsed}<PanelLeftOpen size={16} />{:else}<PanelLeftClose size={16} />{/if}
      </button>
    </div>
  </nav>

  <div class="main">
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

  <footer class="statusbar">
    <span class="item" role="status"><span class="dot {statusTone === 'off' ? '' : statusTone}"></span>{statusText}</span>
    {#if tailnet.running}
      <span class="item optional">{tailnet.onlineCount} of {tailnet.deviceCount} online</span>
      <span class="item optional">{tailnet.direct} direct, {tailnet.relayed} relayed</span>
      {#if tailnet.exitNodeInUse}<button type="button" title="Exit nodes" onclick={() => tailnet.go('exitnodes')}><Globe size={13} />Exit node: {tailnet.exitNodeInUse.HostName}</button>{/if}
    {/if}
    {#each tailnet.sending as s (s.id)}
      <span class="item"><Send size={13} />Sending {s.total > 1 ? `file ${Math.min(s.done + 1, s.total)} of ${s.total} ` : ''}to {s.name}…</span>
    {/each}
    <span class="spacer"></span>
    {#if tailnet.running}
      <span class="item rate" title="Receiving"><ArrowDown size={13} />{formatRate(tailnet.live.rx)}</span>
      <span class="item rate" title="Sending"><ArrowUp size={13} />{formatRate(tailnet.live.tx)}</span>
    {/if}
    <button type="button" onclick={() => (tailnet.paletteOpen = true)}><Search size={13} />Commands <span class="faint">{shortcut('K')}</span></button>
    <button type="button" aria-pressed={tailnet.debugOpen} aria-label="Debug console" title={`Debug console (${shortcut('`')})`} onclick={() => (tailnet.debugOpen = !tailnet.debugOpen)}><Terminal size={13} /></button>
  </footer>
</div>

{#if tailnet.paletteOpen}<CommandPalette />{/if}
<ContextMenu />
<AboutDialog />
<SendDialog />
<Toasts />

<svelte:window oncontextmenu={onContext} />
