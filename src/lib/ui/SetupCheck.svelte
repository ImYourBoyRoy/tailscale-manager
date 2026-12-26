<!-- ./src/lib/ui/SetupCheck.svelte -->
<!-- Runs the backend setup check (diagnostics.rs) and shows actionable results. -->
<script lang="ts">
  import { onMount } from 'svelte';
  import { CircleAlert, CircleCheck, CircleX, ExternalLink, Info, RefreshCw } from '@lucide/svelte';
  import { errorMessage, runDiagnostics } from '../tauriApi';
  import { openLink } from '../links';
  import type { CheckState, Diagnostics } from '../types';

  interface Props {
    /** Run once on mount. */
    auto?: boolean;
  }
  let { auto = true }: Props = $props();

  let result = $state<Diagnostics | null>(null);
  let running = $state(false);
  let failure = $state('');

  const ICONS: Record<CheckState, typeof Info> = { ok: CircleCheck, info: Info, warn: CircleAlert, fail: CircleX };
  const LABEL: Record<CheckState, string> = { ok: 'Passed', info: 'Note', warn: 'Needs attention', fail: 'Problem' };

  async function run() {
    running = true;
    failure = '';
    try {
      result = await runDiagnostics();
    } catch (e) {
      failure = errorMessage(e);
    } finally {
      running = false;
    }
  }

  onMount(() => {
    if (auto) void run();
  });
</script>

<section class="card" aria-label="Setup check">
  <div class="card-head">
    <h2>Setup check</h2>
    <button class="btn sm" onclick={run} disabled={running}><RefreshCw size={14} /> {running ? 'Checking…' : 'Run again'}</button>
  </div>
  {#if failure}
    <div class="card-body"><span class="text-danger" role="alert">{failure}</span></div>
  {:else if !result}
    <div class="empty"><h3>{running ? 'Checking your setup…' : 'Not run yet'}</h3></div>
  {:else}
    <ul class="check-list">
      {#each result.checks as c (c.id)}
        {const Icon = $derived(ICONS[c.state])}
        <li class="check-row {c.state}">
          <Icon class="check-icon" size={18} aria-label={LABEL[c.state]} />
          <div class="check-body">
            <div class="check-title">{c.title}</div>
            <div class="muted break-anywhere">{c.detail}</div>
            {#if c.fix}<div class="check-fix">{c.fix}</div>{/if}
            {#if c.link}<button class="btn sm mt-8" onclick={() => openLink(c.link as string)}><ExternalLink size={14} /> Open</button>{/if}
          </div>
        </li>
      {/each}
    </ul>
  {/if}
</section>
