<!-- ./src/lib/ui/DebugConsole.svelte -->
<script lang="ts">
  import { onMount, tick } from 'svelte';
  import { Trash2, X } from '@lucide/svelte';
  import { tailnet } from '../state/app.svelte';
  import { clearDebugLogs, getDebugLogs, subscribeDebugLogs } from '../tauriApi';
  import type { LogEntry, LogLevel } from '../types';
  import CopyButton from './CopyButton.svelte';

  let logs = $state.raw<LogEntry[]>([]);
  let level = $state<LogLevel | 'All'>('All');
  let scroller: HTMLDivElement | undefined = $state();
  let stick = true;

  const shown = $derived(level === 'All' ? logs : logs.filter((l) => l.level === level));
  const asText = () => shown.map((l) => `${l.timestamp} [${l.level}] ${l.source}: ${l.message}${l.details ? '\n' + l.details : ''}`).join('\n');

  async function toBottom() {
    await tick();
    if (stick && scroller) scroller.scrollTop = scroller.scrollHeight;
  }

  onMount(() => {
    let unlisten: (() => void) | null = null;
    let gone = false;
    void getDebugLogs().then((l) => {
      // Entries that arrived while this was read are already in the list.
      const known = new Set(l.map((e) => e.id));
      logs = [...l, ...logs.filter((e) => !known.has(e.id))];
      void toBottom();
    });
    void subscribeDebugLogs((e) => {
      logs = [...logs.slice(-499), e];
      void toBottom();
    }).then((u) => {
      if (gone) u?.();
      else unlisten = u;
    });
    return () => {
      gone = true;
      unlisten?.();
    };
  });

  async function clear() {
    await clearDebugLogs();
    logs = [];
  }
  const tone = (l: LogLevel) => (l === 'Error' ? 'danger' : l === 'Warn' ? 'warn' : '');
</script>

<section class="console" aria-label="Debug console">
  <div class="card-head compact">
    <h2>Debug console</h2>
    <div class="row">
      <div class="segmented" role="group" aria-label="Log level">
        {#each ['All', 'Query', 'Info', 'Warn', 'Error'] as const as l (l)}
          <button type="button" aria-pressed={level === l} onclick={() => (level = l)}>{l}</button>
        {/each}
      </div>
      <CopyButton value={asText} label="Copy visible log" />
      <button class="btn ghost icon sm" aria-label="Clear log" onclick={clear}><Trash2 size={14} /></button>
      <button class="btn ghost icon sm" aria-label="Close console" onclick={() => (tailnet.debugOpen = false)}><X size={14} /></button>
    </div>
  </div>
  <!-- svelte-ignore a11y_no_noninteractive_tabindex: scrollable log must be keyboard-focusable (WCAG 2.1.1) -->
  <div
    class="log-lines"
    bind:this={scroller}
    role="log"
    aria-live="off"
    tabindex="0"
    onscroll={() => scroller && (stick = scroller.scrollHeight - scroller.scrollTop - scroller.clientHeight < 24)}
  >
    {#each shown as l (l.id)}
      <div class="log-line">
        <span class="faint">{new Date(l.timestamp).toLocaleTimeString()}</span>
        <span class="badge {tone(l.level)}">{l.level}</span>
        <span class="muted">{l.source}</span>
        <span class="log-msg">{l.message}</span>
      </div>
    {:else}
      <div class="empty"><h3>No log entries</h3></div>
    {/each}
  </div>
</section>
