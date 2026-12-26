<!-- ./src/lib/ui/SendDialog.svelte -->
<!-- Send files to a device with Taildrop. Opened from anywhere through tailnet.requestSend; the transfer itself runs
     in the background, so the window stays usable while a large file is on its way. -->
<script lang="ts">
  import { File, FilePlus, Send, X } from '@lucide/svelte';
  import { tailnet } from '../state/app.svelte';
  import { errorMessage, pickFiles } from '../tauriApi';
  import Dialog from './Dialog.svelte';

  const request = $derived(tailnet.sendRequest);
  let typed = $state('');
  let error = $state('');

  const close = () => {
    tailnet.sendRequest = null;
    typed = '';
    error = '';
  };

  function setPaths(paths: string[]) {
    if (request) tailnet.sendRequest = { peer: request.peer, paths: [...new Set(paths)] };
  }

  async function pick() {
    const peer = request?.peer;
    error = '';
    try {
      const picked = await pickFiles();
      // The dialog may have been closed, or opened for another device, while the picker was up.
      if (request && request.peer.ID === peer?.ID && picked.length) setPaths([...request.paths, ...picked]);
    } catch (e) {
      error = errorMessage(e);
    }
  }

  function addTyped() {
    if (request && typed.trim()) setPaths([...request.paths, typed.trim()]);
    typed = '';
  }

  function send() {
    if (!request) return;
    const { peer } = request;
    const paths = [...new Set([...request.paths, ...(typed.trim() ? [typed.trim()] : [])])];
    close();
    void tailnet.sendFiles(peer, paths);
  }
  const base = (path: string) => path.split(/[\\/]/).pop() || path;
</script>

<Dialog open={request !== null} title="Send to {request?.peer.HostName ?? ''}" description="Files go straight to the device, encrypted end to end (Taildrop)." error={error || request?.error} onclose={close}>
  {#if request?.paths.length}
    <ul class="file-list" aria-label="Files to send">
      {#each request.paths as path (path)}
        <li>
          <File size={15} /><span class="truncate" title={path}>{base(path)}</span><span class="spacer"></span>
          <button type="button" class="btn ghost icon sm" aria-label="Remove {base(path)}" title="Remove" onclick={() => setPaths(request.paths.filter((p) => p !== path))}><X size={14} /></button>
        </li>
      {/each}
    </ul>
  {/if}
  <div class="row wrap">
    <button type="button" class="btn" onclick={pick}><FilePlus size={14} /> {request?.paths.length ? 'Add more files…' : 'Choose files…'}</button>
    <span class="hint">or drop them on this window</span>
  </div>
  <div class="field">
    <label for="send-path">Or enter a full path</label>
    <input id="send-path" class="input mono" autocomplete="off" spellcheck="false" bind:value={typed} onkeydown={(e) => e.key === 'Enter' && addTyped()} />
  </div>
  {#snippet footer()}
    <button class="btn" onclick={close}>Cancel</button>
    <button class="btn primary" disabled={!request?.paths.length && !typed.trim()} onclick={send}><Send size={14} /> Send</button>
  {/snippet}
</Dialog>
