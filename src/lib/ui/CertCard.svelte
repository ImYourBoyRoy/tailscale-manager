<!-- ./src/lib/ui/CertCard.svelte -->
<!-- HTTPS certificate files for this device's tailnet name (tailscale cert, see certs.rs). -->
<script lang="ts">
  import { tailnet } from '../state/app.svelte';
  import { latest } from '../latest';
  import { untrack } from 'svelte';
  import { Download } from '@lucide/svelte';
  import { certGet, certSave, errorMessage, pickFolder } from '../tauriApi';
  import { openLink } from '../links';
  import type { CertView, SavedCert } from '../types';
  import CopyButton from './CopyButton.svelte';
  import Dialog from './Dialog.svelte';

  let view = $state<CertView | null>(null);
  let error = $state('');
  let open = $state(false);
  let domain = $state('');
  let folder = $state('');
  let saving = $state(false);
  let saveError = $state('');
  let saved = $state<SavedCert | null>(null);

  const begin = latest();
  async function load() {
    const current = begin();
    try {
      const read = await certGet();
      if (!current()) return;
      view = read;
      error = '';
    } catch (e) {
      if (current()) error = errorMessage(e);
    }
  }
  // Read again when another account is connected, or Tailscale connects or disconnects.
  $effect(() => {
    void tailnet.connection;
    untrack(() => void load());
  });

  async function browse() {
    try {
      folder = (await pickFolder()) ?? folder;
    } catch (e) {
      saveError = errorMessage(e);
    }
  }

  function start() {
    domain = view?.domains[0] ?? '';
    saveError = '';
    saved = null;
    open = true;
  }

  async function save() {
    saving = true;
    saveError = '';
    try {
      saved = await certSave(domain, folder);
    } catch (e) {
      saveError = errorMessage(e);
    } finally {
      saving = false;
    }
  }
</script>

<section class="card" aria-label="HTTPS certificate">
  <div class="card-head">
    <h2>HTTPS certificate</h2>
    {#if view?.connected && view.domains.length}<button class="btn sm" onclick={start}><Download size={14} /> Save certificate files…</button>{/if}
  </div>
  <div class="card-body stack">
    {#if error}
      <div class="banner danger" role="alert"><div class="grow break-anywhere">{error}</div></div>
    {:else if !view}
      <p class="muted">Reading…</p>
    {:else if !view.connected}
      <p class="muted">Connect Tailscale to get a certificate.</p>
    {:else if view.domains.length === 0}
      <p>HTTPS certificates are off for your tailnet. A tailnet admin can turn them on in the admin console, under DNS.</p>
      <div><button class="btn sm" onclick={() => openLink('https://login.tailscale.com/admin/dns')}>Open DNS settings</button></div>
    {:else}
      <p>Services shared above get HTTPS on their own. For a web server you run yourself, save a browser-trusted certificate for:</p>
      <div class="row wrap">{#each view.domains as d (d)}<span class="mono break-anywhere">{d}</span><CopyButton value={d} label="Copy {d}" />{/each}</div>
    {/if}
  </div>
</section>

<Dialog {open} title="Save certificate files" description="Tailscale gets the certificate from Let's Encrypt and writes two files. The first time can take a minute." onclose={() => (open = false)}>
  {#if saved}
    <div class="banner info" role="status"><div class="grow">Saved. The certificate lasts 90 days; save it again to renew it, then restart your web server.</div></div>
    <dl class="kv">
      <dt>Certificate</dt>
      <dd><span class="mono">{saved.cert_file}</span><CopyButton value={saved.cert_file} label="Copy the certificate path" /></dd>
      <dt>Private key</dt>
      <dd><span class="mono">{saved.key_file}</span><CopyButton value={saved.key_file} label="Copy the private key path" /></dd>
    </dl>
    <p class="hint">Keep the private key to yourself: whoever has it can pose as this device's website.</p>
  {:else}
    {#if view && view.domains.length > 1}
      <div class="field">
        <label for="cert-domain">Name</label>
        <select id="cert-domain" class="select mono" bind:value={domain}>{#each view.domains as d (d)}<option value={d}>{d}</option>{/each}</select>
      </div>
    {/if}
    <div class="field">
      <label for="cert-folder">Save in folder</label>
      <div class="row"><input id="cert-folder" class="input mono" autocomplete="off" spellcheck="false" placeholder="~/certs" bind:value={folder} onkeydown={(e) => e.key === 'Enter' && folder.trim() && !saving && save()} /><button type="button" class="btn" onclick={browse}>Choose…</button></div>
      <span class="hint">An existing folder. Older files for the same name are replaced.</span>
    </div>
    <p class="hint">Certificates are listed in public logs, so <span class="mono break-anywhere">{domain}</span> becomes publicly known. The device itself does not become reachable.</p>
    {#if saveError}<div class="banner danger" role="alert"><div class="grow break-anywhere">{saveError}</div></div>{/if}
  {/if}
  {#snippet footer()}
    <button class="btn" onclick={() => (open = false)}>{saved ? 'Done' : 'Cancel'}</button>
    {#if !saved}<button class="btn primary" onclick={save} disabled={saving || !folder.trim()}>{saving ? 'Getting the certificate…' : 'Save files'}</button>{/if}
  {/snippet}
</Dialog>
