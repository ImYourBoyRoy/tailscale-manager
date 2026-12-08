<!-- ./src/lib/ui/BugReportCard.svelte -->
<!-- "Create bug report": tailscale bugreport marks Tailscale's diagnostic logs and prints an ID for support. Never automatic. -->
<script lang="ts">
  import { Bug } from '@lucide/svelte';
  import { createBugReport, errorMessage } from '../tauriApi';
  import type { BugReport } from '../types';
  import CopyButton from './CopyButton.svelte';
  import Dialog from './Dialog.svelte';
  import Toggle from './Toggle.svelte';

  let open = $state(false);
  let diagnose = $state(false);
  let busy = $state(false);
  let error = $state('');
  let report = $state<BugReport | null>(null);

  function show() {
    diagnose = false;
    error = '';
    report = null;
    open = true;
  }

  async function create() {
    busy = true;
    error = '';
    try {
      report = await createBugReport(diagnose);
    } catch (e) {
      error = errorMessage(e);
    } finally {
      busy = false;
    }
  }
</script>

<section class="card" aria-label="Bug report">
  <div class="card-head"><h2>Report a problem to Tailscale</h2></div>
  <div class="setting">
    <div class="text">
      <div class="title">Create a bug report ID</div>
      <div class="desc">Gives you a short ID that Tailscale support can use to find this device's diagnostic logs. Nothing happens until you confirm in the next step.</div>
    </div>
    <button class="btn" onclick={show}><Bug size={14} /> Create bug report…</button>
  </div>
</section>

<Dialog open={open} title="Create a bug report ID?" description="This marks Tailscale's diagnostic logs so support can find them." wide onclose={() => (open = false)}>
  {#if report}
    <div class="stack">
      <div class="banner info" role="status">
        <div class="grow">
          <strong>Your bug report ID</strong>
          <div class="row gap-6 mt-8"><span class="mono break-anywhere">{report.id}</span><CopyButton value={report.id} label="Copy bug report ID" /></div>
        </div>
      </div>
      <p class="muted">Give this ID to Tailscale support together with a description of the problem{report.diagnose ? '. The extra system checks were written to the logs as well' : ''}. This app has sent nothing.</p>
    </div>
  {:else}
    <div class="stack">
      <p>
        This runs <span class="mono">tailscale bugreport</span>. Tailscale writes a random marker into the diagnostic logs of the Tailscale client on this device and prints it as an ID.
      </p>
      <p>
        <strong>What is shared:</strong> neither the command nor this app sends anything. The Tailscale client, however, normally uploads its diagnostic logs to Tailscale's logging service by itself (unless log upload was turned off on this device), so the logs carrying this marker become findable by Tailscale staff who hold the ID. Logs can contain device names, network addresses and error messages. Logging is a setting of the Tailscale client, separate from your control server.
      </p>
      <div class="setting">
        <div class="text">
          <div class="title">Include extra system checks</div>
          <div class="desc">Runs <span class="mono">tailscale bugreport --diagnose</span>, which also writes detailed system and network information to the logs. Slower; off by default.</div>
        </div>
        <Toggle checked={diagnose} label="Include extra system checks" onchange={(v) => (diagnose = v)} />
      </div>
      {#if error}<div class="banner danger" role="alert"><div class="grow break-anywhere">{error}</div></div>{/if}
    </div>
  {/if}
  {#snippet footer()}
    {#if report}
      <button class="btn primary" onclick={() => (open = false)}>Done</button>
    {:else}
      <button class="btn" onclick={() => (open = false)}>Cancel</button>
      <button class="btn primary" onclick={create} disabled={busy}>{busy ? 'Creating…' : 'Create ID'}</button>
    {/if}
  {/snippet}
</Dialog>
