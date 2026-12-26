<!-- ./src/lib/views/Updates.svelte -->
<script lang="ts">
  import { onMount } from 'svelte';
  import { Download, RefreshCw } from '@lucide/svelte';
  import { toasts } from '../state/toast.svelte';
  import { checkUpdate, errorMessage, upgradeTailscale } from '../tauriApi';
  import { openLink } from '../links';
  import type { UpdateCheckResult } from '../types';
  import Dialog from '../ui/Dialog.svelte';
  import AppUpdateCard from '../ui/AppUpdateCard.svelte';
  import BugReportCard from '../ui/BugReportCard.svelte';
  import PageHeader from '../ui/PageHeader.svelte';
  import SetupCheck from '../ui/SetupCheck.svelte';

  let info = $state<UpdateCheckResult | null>(null);
  let checking = $state(false);
  let upgrading = $state(false);
  let confirmOpen = $state(false);
  let upgradeError = $state('');

  async function check() {
    checking = true;
    try {
      info = await checkUpdate();
    } catch (e) {
      toasts.error(errorMessage(e));
    } finally {
      checking = false;
    }
  }

  async function upgrade() {
    upgrading = true;
    upgradeError = '';
    try {
      await upgradeTailscale();
      confirmOpen = false;
      toasts.success('Tailscale upgraded');
      await check();
    } catch (e) {
      upgradeError = errorMessage(e);
    } finally {
      upgrading = false;
    }
  }

  onMount(check);
</script>

<div class="page form">
  <PageHeader title="Updates" subtitle="Tailscale Manager itself, and the Tailscale client on this device." />

  <AppUpdateCard />

  <div class="section-head"><h2>Tailscale client</h2><button class="btn sm" onclick={check} disabled={checking}><RefreshCw size={14} /> {checking ? 'Checking…' : 'Check now'}</button></div>
  <p class="hint">Checked against your system's package manager, or Tailscale's own release list when it is not managed by one.</p>

  {#if info && !info.is_installed}
    <div class="banner warn" role="status">
      <div class="grow"><strong>Tailscale isn't installed.</strong> <span class="muted">Install it to use this app.</span></div>
      <button class="btn sm primary" onclick={() => openLink('https://tailscale.com/download')}>Download</button>
    </div>
  {:else if info?.update_available}
    <div class="banner info" role="status">
      <div class="grow"><strong>Update available.</strong> <span class="muted">{info.installed_version} → {info.candidate_version}</span></div>
      {#if info.can_upgrade}
        <button class="btn sm primary" onclick={() => { upgradeError = ''; confirmOpen = true; }}><Download size={14} /> Update</button>
      {:else}
        <button class="btn sm" onclick={() => openLink('https://tailscale.com/download')}>Download page</button>
      {/if}
    </div>
    {#if info.advice}<p class="hint">{info.advice}</p>{/if}
  {:else if info?.candidate_version === 'Unknown'}
    <div class="banner warn" role="status"><div class="grow"><strong>Could not find the newest version.</strong> <span class="muted">Check your internet connection and try again.</span></div></div>
  {:else if info}
    <div class="banner" role="status"><div class="grow"><strong>Up to date.</strong> <span class="muted">No newer version was found.</span></div></div>
  {/if}

  <SetupCheck />

  <BugReportCard />

  <section class="card" aria-label="Version details">
    <div class="card-head"><h2>Version</h2></div>
    <div class="card-body">
      <dl class="kv">
        <dt>Installed</dt><dd class="mono">{info?.installed_version ?? '–'}</dd>
        <dt>Available</dt><dd class="mono">{info?.candidate_version ?? '–'}</dd>
        <dt>Managed by</dt><dd>{info?.is_installed ? info.manager : '–'}</dd>
      </dl>
    </div>
  </section>

  <p class="hint">
    Tailscale Manager is an unofficial app for managing Tailscale. It is not affiliated with, or endorsed by, Tailscale Inc. “Tailscale” is a trademark of Tailscale Inc.
  </p>
</div>

<Dialog open={confirmOpen} title="Update Tailscale?" description="Your system may ask for administrator approval. The connection may drop briefly." error={upgradeError} onclose={() => (confirmOpen = false)}>
  <span class="muted">{info?.installed_version} → {info?.candidate_version}</span>
  {#snippet footer()}
    <button class="btn" onclick={() => (confirmOpen = false)}>Cancel</button>
    <button class="btn primary" onclick={upgrade} disabled={upgrading}>{upgrading ? 'Updating…' : 'Update'}</button>
  {/snippet}
</Dialog>
