<!-- ./src/lib/ui/CommandPalette.svelte -->
<!-- Ctrl/Cmd+K: jump to any page or run a common action from the keyboard. -->
<script lang="ts">
  import { tick } from 'svelte';
  import { copyText } from '../clipboard';
  import { NAV } from '../nav';
  import { pageKey, shortcut } from '../platform';
  import { runDeviceAction } from '../deviceActions';
  import { deviceCommandSpecs, matchesWords, matchingDeviceCommands, queryWords, type DeviceCommandSpec } from '../paletteDevices';
  import { tailnet } from '../state/app.svelte';

  interface Cmd {
    id: string;
    label: string;
    hint?: string;
    run: () => unknown;
  }

  let dialog: HTMLDialogElement | undefined = $state();
  let input: HTMLInputElement | undefined = $state();
  let query = $state('');
  let index = $state(0);
  /** The highlight moved by keyboard: only then may the list scroll under the pointer. */
  let byKey = true;

  const pageCommands = $derived.by((): Cmd[] => {
    const list: Cmd[] = NAV.map((n, i) => ({ id: `go:${n.id}`, label: `Go to ${n.label}`, hint: shortcut(pageKey(i)), run: () => tailnet.go(n.id) }));
    list.push({ id: 'toggle', label: tailnet.running ? 'Disconnect Tailscale' : 'Connect Tailscale', run: () => tailnet.toggleConnection() });
    list.push({ id: 'refresh', label: 'Refresh status now', run: () => tailnet.refresh() });
    list.push({ id: 'about', label: 'About Tailscale Manager (GitHub, website)', run: () => (tailnet.aboutOpen = true) });
    list.push({ id: 'app-update', label: 'Check for Tailscale Manager updates', run: () => { tailnet.go('updates'); void tailnet.checkAppUpdate(); } });
    for (const a of tailnet.accounts.filter((x) => !x.selected)) {
      list.push({ id: `acct:${a.key}`, label: `Switch to ${tailnet.accountName(a)}`, hint: 'Account', run: () => tailnet.switchAccount(a) });
    }
    if (tailnet.localIp) {
      list.push({ id: 'copy-ip', label: `Copy this device's IP (${tailnet.localIp})`, run: () => copyText(tailnet.localIp, 'IP address copied') });
    }
    const waiting = tailnet.filesWaiting.length;
    if (waiting > 0) {
      list.push({ id: 'receive-files', label: `Receive ${waiting} waiting file${waiting === 1 ? '' : 's'}`, hint: 'Taildrop', run: () => tailnet.receiveFiles() });
    }
    if (tailnet.exitNodeInUse) {
      list.push({ id: 'exit-off', label: `Stop using exit node (${tailnet.exitNodeInUse.HostName})`, hint: 'Exit node', run: () => tailnet.useExitNode(null) });
    }
    list.push({ id: 'theme-light', label: 'Use light theme', run: () => tailnet.setTheme('light') });
    list.push({ id: 'theme-dark', label: 'Use dark theme', run: () => tailnet.setTheme('dark') });
    list.push({ id: 'theme-system', label: 'Follow system theme', run: () => tailnet.setTheme('system') });
    list.push({ id: 'console', label: 'Toggle debug console', hint: shortcut('`'), run: () => {
        tailnet.debugOpen = !tailnet.debugOpen;
      }
    });
    return list;
  });

  const deviceSpecs = $derived(deviceCommandSpecs(tailnet.peers, (p) => tailnet.sshCommand(p) !== null));

  /** The per-device commands reuse the actions the Devices and Exit nodes pages already have. */
  const runDevice = ({ action, peer }: DeviceCommandSpec) => runDeviceAction(action, peer);

  const shown = $derived.by((): Cmd[] => {
    const words = queryWords(query);
    const pages = pageCommands.filter((c) => matchesWords(c.label, words));
    const devices = matchingDeviceCommands(deviceSpecs, words).map((d): Cmd => ({ id: d.id, label: d.label, hint: d.hint, run: () => runDevice(d) }));
    return [...pages, ...devices];
  });

  $effect(() => {
    void query;
    index = 0;
  });

  // Keep the highlighted entry visible while arrowing through a long list.
  $effect(() => {
    const id = shown[index]?.id;
    if (id && byKey) document.getElementById(`cmd-${id}`)?.scrollIntoView({ block: 'nearest' });
  });

  $effect(() => {
    if (dialog && !dialog.open) {
      dialog.showModal();
      void tick().then(() => input?.focus());
    }
  });

  // Closing the dialog itself (not just removing it) gives the focus back to where it was.
  const close = () => dialog?.close();

  async function choose(c: Cmd | undefined) {
    if (!c) return;
    close();
    await c.run();
  }

  function onKey(e: KeyboardEvent) {
    byKey = true;
    if (e.key === 'ArrowDown') {
      e.preventDefault();
      index = Math.min(index + 1, Math.max(0, shown.length - 1));
    } else if (e.key === 'ArrowUp') {
      e.preventDefault();
      index = Math.max(index - 1, 0);
    } else if (e.key.toLowerCase() === 'k' && (e.ctrlKey || e.metaKey)) {
      e.preventDefault();
      e.stopPropagation(); // the same shortcut closes it again
      close();
    } else if (e.key === 'Enter') {
      e.preventDefault();
      void choose(shown[index]);
    }
  }
</script>

<dialog bind:this={dialog} class="palette" aria-label="Command palette" onclose={() => (tailnet.paletteOpen = false)}>
  <input
    bind:this={input}
    bind:value={query}
    class="palette-input"
    type="text"
    role="combobox"
    aria-expanded="true"
    aria-controls="palette-list"
    aria-activedescendant={shown[index] ? `cmd-${shown[index].id}` : undefined}
    aria-label="Command or page name"
    placeholder="Type a command or page name…"
    autocomplete="off"
    spellcheck="false"
    onkeydown={onKey}
  />
  <ul id="palette-list" class="palette-list" role="listbox" aria-label="Commands">
    {#each shown as c, i (c.id)}
      <li id="cmd-{c.id}" class="palette-item" role="option" aria-selected={i === index} onmousemove={() => { byKey = false; index = i; }} onclick={() => choose(c)} onkeydown={() => {}}>
        <span>{c.label}</span>
        {#if c.hint}<span class="palette-hint">{c.hint}</span>{/if}
      </li>
    {:else}
      <li class="palette-item" role="presentation"><span class="faint">No matching command</span></li>
    {/each}
  </ul>
  <div class="palette-foot"><span>↑↓ choose</span><span>Enter run</span><span>Esc close</span></div>
</dialog>
