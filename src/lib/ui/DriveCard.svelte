<!-- ./src/lib/ui/DriveCard.svelte -->
<!-- Shared folders (Taildrive). Rust (drive.rs) checks every name and path and says why sharing is not possible. -->
<script lang="ts">
  import { onMount } from 'svelte';
  import { FolderPlus, Pencil, RefreshCw, Trash2 } from '@lucide/svelte';
  import { driveGet, driveRename, driveShare, driveUnshare, errorMessage, subscribeFileDrops } from '../tauriApi';
  import { tailnet } from '../state/app.svelte';
  import { toasts } from '../state/toast.svelte';
  import type { DriveShare, DriveView } from '../types';
  import CopyButton from './CopyButton.svelte';
  import Dialog from './Dialog.svelte';

  let view = $state<DriveView | null>(null);
  let loading = $state(true);
  let busy = $state(false);
  let error = $state('');

  // One dialog for sharing a folder and for renaming a share.
  let open = $state(false);
  let renaming = $state<DriveShare | null>(null);
  let name = $state('');
  let path = $state('');
  let formError = $state('');
  let removing = $state<DriveShare | null>(null);

  async function load() {
    loading = true;
    try {
      view = await driveGet();
      error = '';
    } catch (e) {
      error = errorMessage(e);
    } finally {
      loading = false;
    }
  }

  function edit(share: DriveShare | null) {
    renaming = share;
    name = share?.name ?? '';
    path = share?.path ?? '';
    formError = '';
    open = true;
  }

  async function run(op: () => Promise<DriveView>, onError: (m: string) => void): Promise<boolean> {
    busy = true;
    try {
      view = await op();
      if (view.notice) toasts.success(view.notice);
      return true;
    } catch (e) {
      onError(errorMessage(e));
      return false;
    } finally {
      busy = false;
    }
  }

  async function submit() {
    const old = renaming?.name;
    formError = '';
    if (await run(() => (old ? driveRename(old, name) : driveShare(name, path)), (m) => (formError = m))) open = false;
  }

  async function remove() {
    const share = removing;
    if (share && (await run(() => driveUnshare(share.name), (m) => toasts.error(m)))) removing = null;
  }

  onMount(() => {
    void load();
    let gone = false;
    let unlisten: (() => void) | null = null;
    // A folder dropped on the window while the dialog is open fills in its path.
    void subscribeFileDrops((paths) => {
      if (!open || renaming || !paths[0]) return;
      path = paths[0];
      if (!name.trim()) name = (paths[0].split(/[\\/]/).filter(Boolean).pop() ?? '').toLowerCase().replace(/[^a-z0-9_() ]+/g, '_');
    }).then((u) => {
      if (gone) u?.();
      else unlisten = u;
    });
    return () => {
      gone = true;
      unlisten?.();
    };
  });
</script>

<section class="card" aria-label="Shared folders">
  <div class="card-head">
    <h2>Shared folders</h2>
    <div class="row">
      <button class="btn sm" onclick={load} disabled={loading || busy}><RefreshCw size={14} /> {loading ? 'Reading…' : 'Refresh'}</button>
      {#if view?.availability === 'ready'}<button class="btn sm" onclick={() => edit(null)} disabled={busy}><FolderPlus size={14} /> Share a folder</button>{/if}
    </div>
  </div>

  {#if error}
    <div class="card-body"><div class="banner danger" role="alert"><div class="grow break-anywhere">{error}</div></div></div>
  {:else if !view}
    <div class="empty"><h3>Reading shared folders…</h3></div>
  {:else if view.availability === 'not_connected'}
    <div class="empty"><h3>Not connected</h3><p>Connect Tailscale to see and share folders.</p></div>
  {:else if view.availability === 'too_old'}
    <div class="empty"><h3>Needs a newer Tailscale</h3><p>The installed version cannot share folders. The Updates page shows how to update it.</p></div>
  {:else if view.availability === 'in_tailscale_app'}
    <div class="empty"><h3>Managed in the Tailscale app</h3><p>On a Mac, folders are shared from the Tailscale menu bar icon, under Settings.</p></div>
  {:else if view.availability === 'not_allowed'}
    <div class="card-body stack">
      <p>Taildrive lets your other devices open a folder on this one like a network drive. Your tailnet's policy does not allow it for this device yet.</p>
      <details>
        <summary>How to turn it on</summary>
        <div class="stack mt-8">
          <p class="muted">A tailnet admin adds this to the policy. As written, every member may share folders, and people can open only the folders on their own devices. If the policy already has <span class="mono">nodeAttrs</span> or <span class="mono">grants</span>, add the entries to those lists.</p>
          <pre class="code">{view.policy_example}</pre>
          <div class="row wrap">
            <CopyButton value={view.policy_example} label="Copy the policy example" />
            <button class="btn sm" onclick={() => tailnet.go('policy')}>Open Policy</button>
          </div>
        </div>
      </details>
    </div>
  {:else if view.shares.length === 0}
    <div class="empty"><h3>No folder is shared</h3><p>Share one and your other devices can open it like a network drive.</p></div>
  {:else}
    <div class="table-wrap">
      <table class="table">
        <thead><tr><th>Name</th><th>Folder on this device</th><th class="num"><span class="sr-only">Actions</span></th></tr></thead>
        <tbody>
          {#each view.shares as s (s.name)}
            <tr data-copy={s.path} data-copy-label="path">
              <td class="cell-medium break-anywhere">{s.name}</td>
              <td class="cell-medium">
                <div class="mono break-anywhere">{s.path}</div>
                {#if s.run_as}<div class="cell-sub">Opened with the file permissions of {s.run_as}</div>{/if}
              </td>
              <td class="num nowrap">
                <button class="btn ghost icon sm" aria-label="Rename {s.name}" title="Rename" onclick={() => edit(s)} disabled={busy}><Pencil size={14} /></button>
                <button class="btn ghost icon sm" aria-label="Stop sharing {s.name}" title="Stop sharing" onclick={() => (removing = s)} disabled={busy}><Trash2 size={14} /></button>
              </td>
            </tr>
          {/each}
        </tbody>
      </table>
    </div>
  {/if}

  {#if view?.can_open}
    <div class="card-body">
      <p class="hint">To open folders shared with you, connect to this address as a network drive (WebDAV) in your file manager: <span class="mono">{view.address}</span> <CopyButton value={view.address} label="Copy the network drive address" /></p>
    </div>
  {/if}
</section>

<Dialog
  {open}
  title={renaming ? `Rename ${renaming.name}` : 'Share a folder'}
  description={renaming ? 'Devices that opened it under the old name have to connect again.' : 'Who can open it, and whether they can change files, is set by the grants in your tailnet policy.'}
  onclose={() => (open = false)}
>
  {#if !renaming}
    <div class="field">
      <label for="drive-path">Folder</label>
      <input id="drive-path" class="input mono" autocomplete="off" spellcheck="false" placeholder="~/Documents" bind:value={path} />
      <span class="hint">Type the full path, or drop the folder onto this window.</span>
    </div>
  {/if}
  <div class="field">
    <label for="drive-name">Name</label>
    <input id="drive-name" class="input" autocomplete="off" spellcheck="false" placeholder="documents" bind:value={name} onkeydown={(e) => e.key === 'Enter' && submit()} />
    <span class="hint">Letters, digits, spaces, underscores and parentheses. Capitals become small letters.</span>
  </div>
  {#if !renaming}<p class="hint">Others work in it with your file permissions: with write access they can change and delete what is inside.</p>{/if}
  {#if formError}<div class="banner danger" role="alert"><div class="grow break-anywhere">{formError}</div></div>{/if}
  {#snippet footer()}
    <button class="btn" onclick={() => (open = false)}>Cancel</button>
    <button class="btn primary" onclick={submit} disabled={busy || !name.trim() || (!renaming && !path.trim())}>{busy ? 'Saving…' : renaming ? 'Rename' : 'Share folder'}</button>
  {/snippet}
</Dialog>

<Dialog open={removing !== null} title="Stop sharing {removing?.name ?? ''}?" description="Other devices lose access. The folder and its files stay where they are." onclose={() => (removing = null)}>
  <span class="mono break-anywhere">{removing?.path}</span>
  {#snippet footer()}
    <button class="btn" onclick={() => (removing = null)}>Cancel</button>
    <button class="btn danger" onclick={remove} disabled={busy}><Trash2 size={14} /> {busy ? 'Stopping…' : 'Stop sharing'}</button>
  {/snippet}
</Dialog>
