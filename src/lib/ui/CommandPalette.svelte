<!-- ./src/lib/ui/CommandPalette.svelte -->
<!-- Ctrl/Cmd+K: jump to any page or run a common action from the keyboard. -->
<script lang="ts">
  import { tick } from 'svelte';
  import { copyText } from '../clipboard';
  import { NAV } from '../nav';
  import { deviceCommandSpecs, deviceName, matchesWords, matchingDeviceCommands, queryWords, type DeviceCommandSpec } from '../paletteDevices';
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

  const pageCommands = $derived.by((): Cmd[] => {
    const list: Cmd[] = NAV.map((n, i) => ({ id: `go:${n.id}`, label: `Go to ${n.label}`, hint: `Ctrl+${i + 1}`, run: () => tailnet.go(n.id) }));
    list.push({ id: 'toggle', label: tailnet.running ? 'Disconnect Tailscale' : 'Connect Tailscale', run: () => tailnet.toggleConnection() });
    list.push({ id: 'refresh', label: 'Refresh status now', run: () => tailnet.refresh() });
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
    list.push({ id: 'console', label: 'Toggle debug console', hint: 'Ctrl+`', run: () => {
        tailnet.debugOpen = !tailnet.debugOpen;
      }
    });
    return list;
  });

  const deviceSpecs = $derived(deviceCommandSpecs(tailnet.peers));

  /** The per-device commands reuse the actions the Devices and Exit nodes pages already have. */
  function runDevice({ action, peer }: DeviceCommandSpec) {
    switch (action) {
      case 'ping':
        return tailnet.pingDevice(peer);
      case 'copy-ip':
        return copyText(peer.TailscaleIPs?.[0] ?? '', 'IP address copied');
      case 'copy-name':
        return copyText(deviceName(peer), 'Device name copied');
      case 'send':
        return tailnet.requestSend(peer);
      case 'use-exit':
        return tailnet.useExitNode(peer);
    }
  }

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
    if (id) document.getElementById(`cmd-${id}`)?.scrollIntoView({ block: 'nearest' });
  });

  $effect(() => {
    if (dialog && !dialog.open) {
      dialog.showModal();
      void tick().then(() => input?.focus());
    }
  });

  function close() {
    tailnet.paletteOpen = false;
  }

  async function choose(c: Cmd | undefined) {
    if (!c) return;
    close();
    await c.run();
  }

  function onKey(e: KeyboardEvent) {
    if (e.key === 'ArrowDown') {
      e.preventDefault();
      index = Math.min(index + 1, Math.max(0, shown.length - 1));
    } else if (e.key === 'ArrowUp') {
      e.preventDefault();
      index = Math.max(index - 1, 0);
    } else if (e.key === 'Enter') {
      e.preventDefault();
      void choose(shown[index]);
    }
  }
</script>

<dialog bind:this={dialog} class="palette" aria-label="Command palette" onclose={close}>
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
      <li id="cmd-{c.id}" class="palette-item" role="option" aria-selected={i === index} onmousemove={() => (index = i)} onclick={() => choose(c)} onkeydown={() => {}}>
        <span>{c.label}</span>
        {#if c.hint}<span class="palette-hint">{c.hint}</span>{/if}
      </li>
    {:else}
      <li class="palette-item" role="presentation"><span class="faint">No matching command</span></li>
    {/each}
  </ul>
  <div class="palette-foot"><span>↑↓ choose</span><span>Enter run</span><span>Esc close</span></div>
</dialog>
