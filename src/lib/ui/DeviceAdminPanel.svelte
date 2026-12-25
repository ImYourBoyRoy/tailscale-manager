<!-- ./src/lib/ui/DeviceAdminPanel.svelte -->
<script lang="ts">
  import { onMount } from 'svelte';
  import { Check, Trash2, UserCheck, Timer, Tag } from '@lucide/svelte';
  import { admin } from '../state/admin.svelte';
  import { toasts } from '../state/toast.svelte';
  import { adminApproveRoutes, adminAuthorizeDevice, adminDeleteDevice, adminExpireDevice, adminSetDeviceTags, errorMessage } from '../tauriApi';
  import Dialog from './Dialog.svelte';

  interface Props {
    /** Account key the device belongs to (the connected account, or the owner of a snapshot row). */
    accountKey: string | undefined;
    /** MagicDNS name of the device; how the Devices page identifies its rows. */
    dnsName: string;
    /** Called after a device was deleted so the details dialog can close. */
    ondeleted?: () => void;
  }
  let { accountKey, dnsName, ondeleted }: Props = $props();

  const device = $derived(admin.deviceByDns(accountKey, dnsName));
  const canRead = $derived(admin.allows(accountKey, 'read'));
  const canApprove = $derived(admin.allows(accountKey, 'approve_routes'));
  const canManage = $derived(admin.allows(accountKey, 'devices'));
  const loadError = $derived(accountKey ? admin.deviceErrors[accountKey] : undefined);

  onMount(() => {
    if (accountKey && canRead) void admin.refreshDevices(accountKey);
  });

  let busy = $state(false);
  type Confirm = 'authorize' | 'expire' | 'delete' | null;
  let confirm = $state<Confirm>(null);
  let tagsOpen = $state(false);
  let tagsText = $state('');
  let tagsError = $state('');

  const isExit = (r: string) => r === '0.0.0.0/0' || r === '::/0';

  async function approveAll() {
    if (!accountKey || !device) return;
    busy = true;
    try {
      const out = await adminApproveRoutes(accountKey, device.node_id, device.pending_routes);
      toasts.success(out.message);
      await admin.refreshDevices(accountKey);
    } catch (e) {
      toasts.error(errorMessage(e));
    } finally {
      busy = false;
    }
  }

  async function runConfirmed() {
    if (!accountKey || !device || !confirm) return;
    const what = confirm;
    busy = true;
    try {
      if (what === 'authorize') await adminAuthorizeDevice(accountKey, device.node_id);
      else if (what === 'expire') await adminExpireDevice(accountKey, device.node_id);
      else await adminDeleteDevice(accountKey, device.node_id);
      toasts.success(what === 'authorize' ? 'Device authorized' : what === 'expire' ? 'Device key expired' : 'Device deleted from the tailnet');
      confirm = null;
      await admin.refreshDevices(accountKey);
      if (what === 'delete') ondeleted?.();
    } catch (e) {
      confirm = null;
      toasts.error(errorMessage(e));
    } finally {
      busy = false;
    }
  }

  function openTags() {
    tagsText = (device?.tags ?? []).join(' ');
    tagsError = '';
    tagsOpen = true;
  }
  async function saveTags() {
    if (!accountKey || !device) return;
    busy = true;
    tagsError = '';
    try {
      await adminSetDeviceTags(accountKey, device.node_id, tagsText.split(/[\s,]+/).filter(Boolean));
      tagsOpen = false;
      toasts.success('Tags updated');
      await admin.refreshDevices(accountKey);
    } catch (e) {
      tagsError = errorMessage(e);
    } finally {
      busy = false;
    }
  }

  const CONFIRM_TEXT = {
    authorize: { title: 'Authorize this device?', body: 'It will be allowed to join the tailnet and reach whatever your policy lets it reach.', action: 'Authorize', danger: false },
    expire: { title: 'Expire this device’s key?', body: 'The device is signed out and must authenticate again before it can reach the tailnet.', action: 'Expire key', danger: true },
    delete: { title: 'Delete this device from the tailnet?', body: 'It is removed from the tailnet for everyone. This cannot be undone; the device can only come back by signing in again.', action: 'Delete device', danger: true }
  } as const;
</script>

{#if accountKey && canRead}
  <section class="admin-panel" aria-label="Admin API">
    <h3>Tailscale API</h3>
    {#if !device}
      <p class="muted">{loadError ? loadError : 'This device is not in the API list yet.'}</p>
    {:else}
      <div class="route-head">
        <span class="muted">Subnet routes and exit node</span>
        {#if canApprove && device.pending_routes.length}
          <button class="btn sm primary" onclick={approveAll} disabled={busy}><Check size={14} /> Approve {device.pending_routes.length}</button>
        {/if}
      </div>
      {#if device.advertised_routes.length === 0}
        <p class="muted">This device advertises no routes.</p>
      {:else}
        <ul class="route-list">
          {#each device.advertised_routes as r (r)}
            {const on = $derived(device.enabled_routes.includes(r))}
            <li class="route-row">
              <span class="mono">{r}</span>
              {#if isExit(r)}<span class="badge">exit node</span>{/if}
              <span class="badge {on ? 'ok' : 'warn'}">{on ? 'approved' : 'waiting for approval'}</span>
            </li>
          {/each}
        </ul>
        {#if !canApprove && device.pending_routes.length}
          <p class="hint">Turn on “Approve routes” for this account (Accounts, Admin access) to approve these here.</p>
        {/if}
      {/if}

      {#if canManage}
        <div class="route-head">
          <span class="muted">Device management (this window only)</span>
        </div>
        <div class="row gap-6 wrap">
          {#if !device.authorized}<button class="btn sm" onclick={() => (confirm = 'authorize')} disabled={busy}><UserCheck size={14} /> Authorize</button>{/if}
          <button class="btn sm" onclick={openTags} disabled={busy}><Tag size={14} /> Tags</button>
          <button class="btn sm" onclick={() => (confirm = 'expire')} disabled={busy}><Timer size={14} /> Expire key</button>
          <button class="btn sm danger-outline" onclick={() => (confirm = 'delete')} disabled={busy}><Trash2 size={14} /> Delete</button>
        </div>
      {/if}
    {/if}
  </section>

  <Dialog open={confirm !== null} title={confirm ? CONFIRM_TEXT[confirm].title : ''} description={confirm ? CONFIRM_TEXT[confirm].body : ''} onclose={() => (confirm = null)}>
    <span class="muted">{device?.hostname ?? ''}</span>
    {#snippet footer()}
      <button class="btn" onclick={() => (confirm = null)}>Cancel</button>
      <button class="btn {confirm && CONFIRM_TEXT[confirm].danger ? 'danger' : 'primary'}" onclick={runConfirmed} disabled={busy}>{confirm ? CONFIRM_TEXT[confirm].action : ''}</button>
    {/snippet}
  </Dialog>

  <Dialog open={tagsOpen} title="Tags for {device?.hostname ?? ''}" description="Replaces the device's tags. Tags must be owned by your policy (tagOwners); an unknown tag is refused by Tailscale." onclose={() => (tagsOpen = false)}>
    <div class="field">
      <label for="dev-tags">Tags (separated by spaces)</label>
      <input id="dev-tags" class="input mono" placeholder="tag:server" autocomplete="off" spellcheck="false" bind:value={tagsText} />
    </div>
    {#if tagsError}<div class="banner danger" role="alert"><div class="grow break-anywhere">{tagsError}</div></div>{/if}
    {#snippet footer()}
      <button class="btn" onclick={() => (tagsOpen = false)}>Cancel</button>
      <button class="btn primary" onclick={saveTags} disabled={busy}>Save tags</button>
    {/snippet}
  </Dialog>
{/if}
