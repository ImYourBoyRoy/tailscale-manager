<!-- ./src/lib/ui/AppUpdateCard.svelte -->
<!-- Updates of Tailscale Manager itself. The backend decides everything (what can be installed, progress,
     verification); this card only shows the state it publishes and calls its commands. -->
<script lang="ts">
  import { onMount } from 'svelte';
  import { CircleAlert, CircleCheck, Download, ExternalLink, RefreshCw, RotateCw } from '@lucide/svelte';
  import { errorMessage, getAppSettings, setAppSettings } from '../tauriApi';
  import { openLink } from '../links';
  import { formatBytes, relativeTime } from '../format';
  import { tailnet } from '../state/app.svelte';
  import { toasts } from '../state/toast.svelte';
  import type { AppSettings, InstallKind } from '../types';
  import Toggle from './Toggle.svelte';

  const KIND_LABEL: Record<InstallKind, string> = {
    app_image: 'AppImage',
    mac_app: 'macOS app',
    windows_install: 'Windows installer',
    linux_package: 'Linux package (.deb / .rpm)',
    mac_transient: 'Disk image (not installed)',
    development: 'Development build',
    other: 'Unpackaged copy'
  };

  const u = $derived(tailnet.appUpdate);
  const phase = $derived(u?.phase);
  const release = $derived(u?.release ?? null);
  const working = $derived(phase?.kind === 'checking' || phase?.kind === 'downloading' || phase?.kind === 'installing');
  const checked = $derived(u?.last_checked ? relativeTime(new Date(u.last_checked * 1000).toISOString()) : 'Not yet this session');

  let settings = $state<AppSettings | null>(null);
  let saving = $state(false);

  onMount(async () => {
    try {
      settings = (await getAppSettings()).settings;
    } catch (e) {
      toasts.error(errorMessage(e));
    }
  });

  async function setAuto(next: boolean) {
    if (!settings) return;
    saving = true;
    try {
      settings = (await setAppSettings({ ...settings, updates: { ...settings.updates, check_automatically: next } })).settings;
    } catch (e) {
      toasts.error(errorMessage(e));
    } finally {
      saving = false;
    }
  }
</script>

<section class="card" aria-label="Tailscale Manager updates">
  <div class="card-head">
    <h2>Tailscale Manager</h2>
    <button class="btn sm" onclick={() => tailnet.checkAppUpdate()} disabled={working}>
      <RefreshCw size={14} /> {phase?.kind === 'checking' ? 'Checking…' : 'Check now'}
    </button>
  </div>

  <div class="card-body stack">
    {#if u?.just_updated}
      <div class="banner" role="status">
        <CircleCheck size={16} class="text-ok" />
        <div class="grow"><strong>Updated to {u.current_version}.</strong> <span class="muted">You were on {u.just_updated}.</span></div>
        <button class="btn sm" onclick={() => openLink(`${u.releases_url}/tag/v${u.current_version}`)}><ExternalLink size={14} /> What's new</button>
        <button class="btn sm" onclick={() => tailnet.dismissUpdateNotice()}>Dismiss</button>
      </div>
    {/if}

    {#if !u}
      <div class="banner" role="status"><div class="grow muted">Reading update status…</div></div>
    {:else if phase?.kind === 'available' && release}
      <div class="banner info" role="status">
        <Download size={16} />
        <div class="grow">
          <strong>Version {release.version} is available.</strong>
          <span class="muted">You have {u.current_version}.{u.skipped ? ' You skipped this version.' : ''}</span>
        </div>
        {#if u.install.self_update}
          <button class="btn sm primary" onclick={() => tailnet.downloadAppUpdate()}><Download size={14} /> Download and install</button>
          {#if !u.skipped}<button class="btn sm" onclick={() => release && tailnet.skipAppUpdate(release.version)}>Skip this version</button>{/if}
        {:else}
          <button class="btn sm primary" onclick={() => release && openLink(release.url)}><ExternalLink size={14} /> Open release page</button>
        {/if}
      </div>
    {:else if phase?.kind === 'downloading'}
      <div class="banner info" role="status">
        <Download size={16} />
        <div class="grow stack gap-6">
          <div>
            <strong>Downloading version {release?.version}…</strong>
            <span class="muted">
              {#if phase.total}{formatBytes(phase.received)} of {formatBytes(phase.total)}{:else}{formatBytes(phase.received)}{/if}
            </span>
          </div>
          <div class="bar" role="progressbar" aria-label="Download progress" aria-valuemin="0" aria-valuemax="100" aria-valuenow={phase.percent ?? undefined}>
            <i style:--w="{phase.percent ?? 0}%"></i>
          </div>
        </div>
      </div>
    {:else if phase?.kind === 'ready' && release}
      <div class="banner info" role="status">
        <CircleCheck size={16} class="text-ok" />
        <div class="grow">
          <strong>Version {release.version} is downloaded and verified.</strong>
          <span class="muted">Restart to finish. Your Tailscale connection is not interrupted.</span>
        </div>
        <button class="btn sm primary" onclick={() => tailnet.installAppUpdate()}><RotateCw size={14} /> Restart and update</button>
      </div>
    {:else if phase?.kind === 'installing'}
      <div class="banner info" role="status"><RotateCw size={16} /><div class="grow"><strong>Installing…</strong> <span class="muted">Tailscale Manager will reopen by itself.</span></div></div>
    {:else if phase?.kind === 'failed'}
      <div class="banner danger" role="alert">
        <CircleAlert size={16} class="text-danger" />
        <div class="grow"><strong>The update did not complete.</strong> <span class="muted">{phase.message}</span></div>
        {#if u.release && u.install.self_update}
          <button class="btn sm" onclick={() => tailnet.downloadAppUpdate()}>Try again</button>
        {:else}
          <button class="btn sm" onclick={() => tailnet.checkAppUpdate()}>Check again</button>
        {/if}
      </div>
    {:else if phase?.kind === 'up_to_date'}
      {#if !u.just_updated}
        <div class="banner" role="status"><CircleCheck size={16} class="text-ok" /><div class="grow"><strong>Up to date.</strong> <span class="muted">Version {u.current_version} is the latest release.</span></div></div>
      {/if}
    {:else if phase?.kind === 'checking'}
      <div class="banner" role="status"><div class="grow muted">Checking for a newer release…</div></div>
    {:else}
      <div class="banner" role="status"><div class="grow"><strong>Version {u.current_version}.</strong> <span class="muted">Updates have not been checked yet this session.</span></div></div>
    {/if}

    {#if release?.notes && (phase?.kind === 'available' || phase?.kind === 'ready' || phase?.kind === 'downloading')}
      <div>
        <h3 class="subhead">What's new in {release.version}</h3>
        <pre class="code release-notes">{release.notes}</pre>
      </div>
    {/if}
  </div>

  <dl class="kv card-body">
    <dt>Installed version</dt><dd class="mono">{u?.current_version ?? '–'}</dd>
    <dt>Install type</dt><dd>{u ? KIND_LABEL[u.install.kind] : '–'}</dd>
    <dt>How updates work</dt><dd class="muted">{u?.install.detail ?? '–'}</dd>
    <dt>Last checked</dt><dd class="muted">{checked}</dd>
  </dl>

  <div class="setting">
    <div class="text">
      <div class="title">Check for updates automatically</div>
      <div class="desc">At startup and about twice a day. Only the public release list is fetched from GitHub; nothing about this device or your tailnet is sent. Nothing is ever installed without your approval.</div>
    </div>
    <Toggle checked={settings?.updates.check_automatically ?? true} label="Check for updates automatically" disabled={!settings || saving} onchange={setAuto} />
  </div>
</section>
