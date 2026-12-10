<!-- ./src/lib/ui/AgentActivityCard.svelte -->
<!-- What agents did through the server: tool, time and outcome. Only argument names are recorded, never values. -->
<script lang="ts">
  import { onMount } from 'svelte';
  import { RefreshCw, Trash2 } from '@lucide/svelte';
  import { argsLabel, outcomeLabel } from '../agentControls';
  import { clearAgentActivity, errorMessage, getAgentActivity } from '../tauriApi';
  import { relativeTime } from '../format';
  import { toasts } from '../state/toast.svelte';
  import type { AgentActivityEntry } from '../types';

  let entries = $state<AgentActivityEntry[]>([]);
  let loaded = $state(false);
  let busy = $state(false);

  async function load() {
    busy = true;
    try {
      entries = await getAgentActivity(50);
      loaded = true;
    } catch (e) {
      toasts.error(errorMessage(e));
    } finally {
      busy = false;
    }
  }

  async function clear() {
    try {
      await clearAgentActivity();
      entries = [];
    } catch (e) {
      toasts.error(errorMessage(e));
    }
  }

  onMount(load);
</script>

<section class="card" aria-label="Agent activity">
  <div class="card-head">
    <h2>Recent activity</h2>
    <div class="row gap-8">
      <button class="btn ghost sm" onclick={load} disabled={busy}><RefreshCw size={14} /> Refresh</button>
      <button class="btn ghost sm" onclick={clear} disabled={busy || entries.length === 0}><Trash2 size={14} /> Clear</button>
    </div>
  </div>
  {#if loaded && entries.length === 0}
    <div class="empty"><h3>No agent activity yet</h3><p>Calls from connected agents show up here. Only the tool and the argument names are kept, never what was asked or returned.</p></div>
  {:else}
    <div class="table-wrap">
      <table class="table">
        <thead><tr><th scope="col">When</th><th scope="col">Tool</th><th scope="col">Result</th></tr></thead>
        <tbody>
          {#each entries as e (e.time_ms + e.tool + e.outcome + e.arg_names.join())}
            <tr>
              <td class="nowrap muted">{relativeTime(new Date(e.time_ms).toISOString())}</td>
              <td>
                <span class="mono">{e.tool}</span>
                {#if e.write}<span class="badge warn">Changes state</span>{/if}
                {#if e.outcome !== 'altered'}<div class="hint">{argsLabel(e)}</div>{/if}
              </td>
              <td>
                <span class="badge {e.outcome === 'ok' ? 'ok' : e.outcome === 'blocked' ? 'warn' : 'danger'}">{outcomeLabel(e.outcome)}</span>
                {#if e.note}<div class="hint break-anywhere">{e.note}</div>{/if}
              </td>
            </tr>
          {/each}
        </tbody>
      </table>
    </div>
  {/if}
</section>
