<!-- ./src/lib/ui/AdminAccessCard.svelte -->
<script lang="ts">
  import { onMount } from 'svelte';
  import { CircleAlert, CircleCheck, CircleHelp, ExternalLink, KeyRound, ShieldCheck, Trash2 } from '@lucide/svelte';
  import { admin } from '../state/admin.svelte';
  import { tailnet } from '../state/app.svelte';
  import { toasts } from '../state/toast.svelte';
  import { adminCreateAuthKey, checkAdminAccess, errorMessage, getAdminScopes, removeAdminCredential, setAdminCapabilities, setAdminCredential } from '../tauriApi';
  import { openLink } from '../links';
  import type { AccountView, AdminCapability, AdminCheck, AuthKeyCreated, ScopeRow } from '../types';
  import CopyButton from './CopyButton.svelte';
  import Dialog from './Dialog.svelte';
  import Toggle from './Toggle.svelte';

  let scopeRows = $state<ScopeRow[]>([]);
  /** The OAuth scopes a capability needs; Rust owns the list so the UI, the errors and the docs agree. */
  const scopesFor = (cap: AdminCapability) => scopeRows.find((r) => r.capability === cap)?.scopes ?? [];
  onMount(() => {
    getAdminScopes().then((r) => (scopeRows = r)).catch(() => {});
  });

  // ---- credential setup (stored in the OS keychain only; separate from the live-view credential) ----
  let setupTarget = $state<AccountView | null>(null);
  let kind = $state<'api_key' | 'oauth'>('oauth');
  let secret = $state('');
  let clientId = $state('');
  let busy = $state(false);
  let error = $state('');

  function openSetup(a: AccountView) {
    setupTarget = a;
    kind = 'oauth';
    secret = '';
    clientId = '';
    error = '';
  }
  function closeSetup() {
    setupTarget = null;
    secret = ''; // never keep a pasted secret around longer than needed
  }
  async function saveSetup() {
    if (!setupTarget) return;
    busy = true;
    error = '';
    try {
      const target = setupTarget;
      const result = await setAdminCredential(target.key, { kind, secret, client_id: kind === 'oauth' ? clientId : undefined });
      closeSetup();
      await admin.refresh();
      checkResult = result;
      checkTarget = target;
      toasts.success('Admin credential saved. Every capability is still off: turn on what you need.');
    } catch (e) {
      error = errorMessage(e);
    } finally {
      busy = false;
    }
  }

  // ---- capability toggles ----
  /** Account whose switches are being saved: a second flip would be computed from the old set and undo the first. */
  let savingCaps = $state('');
  async function setCap(a: AccountView, cap: AdminCapability, on: boolean) {
    const cur = admin.of(a.key);
    const next = { read: cur.read, approve_routes: cur.approve_routes, propose_policy: cur.propose_policy, devices: cur.devices, [cap]: on };
    savingCaps = a.key;
    try {
      admin.settings = { ...admin.settings, [a.key]: await setAdminCapabilities(a.key, next) };
      if (cap === 'read' && on) void admin.refreshDevices(a.key);
    } catch (e) {
      toasts.error(errorMessage(e));
    } finally {
      savingCaps = '';
    }
  }

  const CAPS: { cap: AdminCapability; title: string; desc: string; agents: boolean }[] = [
    { cap: 'read', title: 'Read devices, routes and policy', desc: 'Shows advertised versus approved routes and the policy file, here and to AI agents.', agents: true },
    { cap: 'approve_routes', title: 'Approve routes', desc: 'Approve subnet routes and exit nodes a device already advertises. AI agents may too, but only for routes the device advertises.', agents: true },
    { cap: 'propose_policy', title: 'Propose policy changes', desc: 'AI agents can file a change for you to review; nothing is applied until you approve it on the Policy page.', agents: true },
    { cap: 'devices', title: 'Device management', desc: 'Authorize, expire, delete and tag devices, and create auth keys. Only you, in this window; never AI agents.', agents: false }
  ];

  // ---- check ----
  let checkTarget = $state<AccountView | null>(null);
  let checkResult = $state<AdminCheck | null>(null);
  let checking = $state(false);
  async function runCheck(a: AccountView) {
    checking = true;
    checkTarget = a;
    checkResult = null;
    try {
      checkResult = await checkAdminAccess(a.key);
    } catch (e) {
      toasts.error(errorMessage(e));
      checkTarget = null;
    } finally {
      checking = false;
    }
  }

  // ---- remove ----
  let removing = $state.raw<AccountView | null>(null);
  let removeError = $state('');
  let removeBusy = $state(false);
  async function confirmRemove() {
    const target = removing;
    if (!target) return;
    removeError = '';
    removeBusy = true;
    try {
      await removeAdminCredential(target.key);
      await admin.refresh();
      toasts.success(`Admin access removed for ${tailnet.accountName(target)}`);
      if (removing === target) removing = null;
    } catch (e) {
      removeError = errorMessage(e);
    } finally {
      removeBusy = false;
    }
  }

  // ---- auth keys (shown once, never stored) ----
  let keyTarget = $state.raw<AccountView | null>(null);
  let keyDays = $state(1);
  let keyReusable = $state(false);
  let keyEphemeral = $state(false);
  let keyPreauth = $state(false);
  let keyTags = $state('');
  let keyDescription = $state('');
  let keyBusy = $state(false);
  let keyError = $state('');
  let created = $state<AuthKeyCreated | null>(null);

  function openKey(a: AccountView) {
    keyTarget = a;
    keyDays = 1;
    keyReusable = keyEphemeral = keyPreauth = false;
    keyTags = keyDescription = '';
    keyError = '';
    created = null;
  }
  function closeKey() {
    keyTarget = null;
    created = null; // the secret leaves memory with the dialog
  }
  async function createKey() {
    const target = keyTarget;
    if (!target) return;
    keyBusy = true;
    keyError = '';
    try {
      const tags = keyTags.split(/[\s,]+/).filter(Boolean);
      const key = await adminCreateAuthKey(target.key, { expiry_days: keyDays, reusable: keyReusable, ephemeral: keyEphemeral, preauthorized: keyPreauth, tags, description: keyDescription });
      if (keyTarget === target) created = key;
      else toasts.info('An auth key was created after its window was closed, so it cannot be shown. Revoke it in the admin console.');
    } catch (e) {
      keyError = errorMessage(e);
    } finally {
      keyBusy = false;
    }
  }
</script>

<section class="card" aria-label="Admin access">
  <div class="card-head"><h2>Admin access</h2></div>
  <div class="banner info" role="note">
    <div class="grow">
      <strong>Off by default.</strong>
      <span class="muted">
        Lets this app (and, within strict limits, AI agents) manage a tailnet through the Tailscale API, even when you are connected to a different account. It uses its own credential, separate from the read-only live view, kept only in your system keychain. Agents can read, approve routes a device already advertises, and propose policy changes you review here. They can never apply a policy, delete or expire devices, or create keys.
      </span>
    </div>
  </div>
  {#if tailnet.accounts.length === 0}
    <div class="empty"><p>Sign in to an account to set up admin access.</p></div>
  {:else}
    {#each tailnet.accounts as a (a.key)}
      {const s = $derived(admin.of(a.key))}
      <div class="admin-account">
        <div class="setting start">
          <div class="text">
            <div class="title">{tailnet.accountName(a)} {#if a.selected}<span class="badge ok">Connected</span>{/if}</div>
            <div class="desc">
              {#if s.credential}Credential saved in the keychain.{:else}No admin credential.{/if}
              {#if s.credential && !s.read}Turn on at least “Read” to use it.{/if}
            </div>
          </div>
          {#if s.credential}
            <button class="btn sm" onclick={() => runCheck(a)} disabled={checking}><ShieldCheck size={14} /> {checking && checkTarget?.key === a.key ? 'Checking…' : 'Check'}</button>
            {#if s.devices}<button class="btn sm" onclick={() => openKey(a)}><KeyRound size={14} /> Auth key</button>{/if}
            <button class="btn sm danger-outline" onclick={() => { removeError = ''; removing = a; }}><Trash2 size={14} /> Remove</button>
          {:else}
            <button class="btn sm" onclick={() => openSetup(a)}><ShieldCheck size={14} /> Set up</button>
          {/if}
        </div>
        {#if s.credential}
          {#each CAPS as c (c.cap)}
            <div class="setting admin-cap">
              <div class="text">
                <div class="title">{c.title} {#if !c.agents}<span class="badge">window only</span>{/if}</div>
                <div class="desc">{c.desc} {#if scopesFor(c.cap).length}Scopes: {#each scopesFor(c.cap) as sc, i (sc)}<span class="mono">{sc}</span>{i < scopesFor(c.cap).length - 1 ? ', ' : '.'}{/each}{/if}</div>
              </div>
              <Toggle checked={s[c.cap]} label="{c.title} for {tailnet.accountName(a)}" disabled={savingCaps === a.key || (c.cap !== 'read' && !s.read)} onchange={(on) => setCap(a, c.cap, on)} />
            </div>
          {/each}
        {/if}
      </div>
    {/each}
  {/if}
</section>

<!-- Credential setup -->
<Dialog
  open={setupTarget !== null}
  title="Admin access for {setupTarget ? tailnet.accountName(setupTarget) : ''}"
  description="A credential that can change this tailnet. Create it in that account's admin console with only the scopes you need; every capability stays off until you turn it on."
  wide
  onclose={closeSetup}
>
  <div class="segmented" role="group" aria-label="Credential type">
    <button type="button" aria-pressed={kind === 'oauth'} onclick={() => (kind = 'oauth')}>OAuth client</button>
    <button type="button" aria-pressed={kind === 'api_key'} onclick={() => (kind = 'api_key')}>API access token</button>
  </div>
  <p class="hint">
    {#if kind === 'oauth'}Recommended: it does not expire and its scopes are limited to what you pick. Typical scopes: <span class="mono">devices:core:read</span>, <span class="mono">devices:routes</span>, <span class="mono">policy_file</span> (read, validate and apply), and for device management <span class="mono">devices:core</span> and <span class="mono">auth_keys</span> (Tailscale requires tags on those).{:else}Acts with your whole user's permissions and expires after at most 90 days; it cannot be limited to scopes.{/if}
    <button class="btn sm ghost" onclick={() => openLink(kind === 'oauth' ? 'https://login.tailscale.com/admin/settings/trust-credentials' : 'https://login.tailscale.com/admin/settings/keys')}><ExternalLink size={13} /> Open admin console</button>
  </p>
  {#if kind === 'oauth'}
    <div class="field">
      <label for="adm-client-id">Client ID</label>
      <input id="adm-client-id" class="input mono" autocomplete="off" spellcheck="false" bind:value={clientId} />
    </div>
  {/if}
  <div class="field">
    <label for="adm-secret">{kind === 'api_key' ? 'Access token' : 'Client secret'}</label>
    <input id="adm-secret" class="input mono" type="password" autocomplete="off" spellcheck="false" bind:value={secret} />
    <span class="hint">Stored only in your system keychain: never in a file, a log, or MCP output, and cleared from this window as soon as it is saved.</span>
  </div>
  {#if error}<div class="banner danger" role="alert"><div class="grow break-anywhere">{error}</div></div>{/if}
  {#snippet footer()}
    <button class="btn" onclick={closeSetup}>Cancel</button>
    <button class="btn primary" onclick={saveSetup} disabled={busy || !secret.trim() || (kind === 'oauth' && !clientId.trim())}>{busy ? 'Checking…' : 'Check and save'}</button>
  {/snippet}
</Dialog>

<!-- Check result -->
<Dialog open={checkTarget !== null && checkResult !== null} title="What works for {checkTarget ? tailnet.accountName(checkTarget) : ''}" description="Reads are tried for real. Write scopes cannot be tried without changing something, so they are compared with the OAuth client's scopes when Tailscale reports them." wide onclose={() => { checkTarget = null; checkResult = null; }}>
  {#if checkResult}
    <ul class="check-list">
      {#each checkResult.checks as c (c.scope)}
        <li class="check-row {c.ok === true ? 'ok' : c.ok === false ? 'fail' : 'info'}">
          <span class="check-icon">{#if c.ok === true}<CircleCheck size={18} />{:else if c.ok === false}<CircleAlert size={18} />{:else}<CircleHelp size={18} />{/if}</span>
          <div class="check-body">
            <div class="check-title"><span class="mono">{c.scope}</span> <span class="muted">· {c.capability.replace('_', ' ')}</span></div>
            <div class="muted break-anywhere">{c.message}</div>
          </div>
        </li>
      {/each}
    </ul>
    {#if checkResult.device_count !== null}<p class="muted">The tailnet has {checkResult.device_count} device{checkResult.device_count === 1 ? '' : 's'}.</p>{/if}
  {/if}
  {#snippet footer()}
    <button class="btn" onclick={() => { checkTarget = null; checkResult = null; }}>Close</button>
  {/snippet}
</Dialog>

<!-- Remove -->
<Dialog open={removing !== null} title="Remove admin access for {removing ? tailnet.accountName(removing) : ''}?" description="Deletes the credential from your keychain, turns every capability off and discards a pending policy change. The credential itself stays valid in Tailscale: revoke it there too if you no longer need it." error={removeError} onclose={() => (removing = null)}>
  <span class="muted">The read-only live view credential is not affected.</span>
  {#snippet footer()}
    <button class="btn" onclick={() => (removing = null)}>Cancel</button>
    <button class="btn danger" onclick={confirmRemove} disabled={removeBusy}><Trash2 size={14} /> {removeBusy ? 'Removing…' : 'Remove'}</button>
  {/snippet}
</Dialog>

<!-- Auth key -->
<Dialog
  open={keyTarget !== null}
  title="Create an auth key for {keyTarget ? tailnet.accountName(keyTarget) : ''}"
  description="An auth key lets a new device join this tailnet without a browser sign-in. It is shown once, here, and never stored or logged."
  onclose={closeKey}
>
  {#if created}
    <div class="banner warn" role="status"><div class="grow"><strong>Copy it now.</strong> <span class="muted">It cannot be shown again. Anyone who has it can add a device to this tailnet until it expires{created.expires ? ` (${new Date(created.expires).toLocaleString()})` : ''}.</span></div></div>
    <div class="row gap-6">
      <span class="mono truncate" aria-label="New auth key">{created.key}</span>
      <CopyButton value={created.key} label="Copy auth key" />
    </div>
  {:else}
    <div class="field">
      <label for="key-days">Expires after (days, 1 to 90)</label>
      <input id="key-days" class="input inline" type="number" min="1" max="90" bind:value={keyDays} />
    </div>
    <div class="setting"><div class="text"><div class="title">Reusable</div><div class="desc">Off: the key works for one device, once.</div></div><Toggle checked={keyReusable} label="Reusable" onchange={(v) => (keyReusable = v)} /></div>
    <div class="setting"><div class="text"><div class="title">Ephemeral</div><div class="desc">Devices that join with it are removed when they go offline.</div></div><Toggle checked={keyEphemeral} label="Ephemeral" onchange={(v) => (keyEphemeral = v)} /></div>
    <div class="setting"><div class="text"><div class="title">Pre-authorized</div><div class="desc">Skips device approval if your tailnet requires it.</div></div><Toggle checked={keyPreauth} label="Pre-authorized" onchange={(v) => (keyPreauth = v)} /></div>
    <div class="field">
      <label for="key-tags">Tags (optional, separated by spaces)</label>
      <input id="key-tags" class="input mono" placeholder="tag:server" autocomplete="off" spellcheck="false" bind:value={keyTags} />
    </div>
    <div class="field">
      <label for="key-desc">Description (optional, up to 50 characters)</label>
      <input id="key-desc" class="input" maxlength="50" autocomplete="off" bind:value={keyDescription} />
    </div>
    {#if keyError}<div class="banner danger" role="alert"><div class="grow break-anywhere">{keyError}</div></div>{/if}
  {/if}
  {#snippet footer()}
    {#if created}
      <button class="btn primary" onclick={closeKey}>Done</button>
    {:else}
      <button class="btn" onclick={closeKey}>Cancel</button>
      <button class="btn primary" onclick={createKey} disabled={keyBusy}><KeyRound size={14} /> {keyBusy ? 'Creating…' : 'Create key'}</button>
    {/if}
  {/snippet}
</Dialog>
