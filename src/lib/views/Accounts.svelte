<!-- ./src/lib/views/Accounts.svelte -->
<script lang="ts">
  import { onDestroy, onMount } from 'svelte';
  import { ChevronDown, ChevronRight, ExternalLink, LogIn, LogOut, Pencil, Plus, Radio, ShieldCheck, Trash2 } from '@lucide/svelte';
  import { tailnet } from '../state/app.svelte';
  import { toasts } from '../state/toast.svelte';
  import { addAccount, cancelLogin, errorMessage, fetchOperatorStatus, generateAuthUrl, grantOperator, listAccounts, refreshLiveAccounts, removeAccountApi, setAccountApi, tailscaleLogout } from '../tauriApi';
  import { openLink } from '../links';
  import { relativeTime } from '../format';
  import type { OperatorStatus } from '../types';
  import type { AccountView } from '../types';
  import AdminAccessCard from '../ui/AdminAccessCard.svelte';
  import CopyButton from '../ui/CopyButton.svelte';
  import Dialog from '../ui/Dialog.svelte';
  import PageHeader from '../ui/PageHeader.svelte';

  const signedIn = $derived(!tailnet.needsLogin && (tailnet.running || !!tailnet.currentUser));

  // ---- browser sign-in (add account / sign back in) ----
  type Flow = 'add' | 'signin';
  let flow = $state<Flow | null>(null);
  let authUrl = $state<string | null>(null);
  let starting = $state(false);
  // Advanced: a custom control server (Headscale and similar). Rust validates the address.
  let showAdvanced = $state(false);
  let loginServer = $state('');
  let flowError = $state('');
  let poll: ReturnType<typeof setInterval> | null = null;
  /** Counts sign-in attempts, so an answer that arrives after Cancel (or for an older attempt) is dropped. */
  let attempt = 0;
  let giveUp: ReturnType<typeof setTimeout> | null = null;

  function stopPoll() {
    if (poll) clearInterval(poll);
    if (giveUp) clearTimeout(giveUp);
    poll = giveUp = null;
  }
  onDestroy(() => {
    if (flow !== null) closeFlow(true);
  });

  async function startFlow(kind: Flow) {
    if (starting) return;
    const mine = ++attempt;
    starting = true;
    flowError = '';
    try {
      const before = tailnet.accounts.length;
      const beforeKey = tailnet.activeAccount?.key;
      const url = kind === 'add' ? await addAccount(loginServer) : await generateAuthUrl();
      if (mine !== attempt) {
        void cancelLogin().catch(() => {}); // cancelled while the link was being made
        return;
      }
      authUrl = url;
      stopPoll();
      poll = setInterval(async () => {
        try {
          const now = await listAccounts();
          await tailnet.refresh();
          if (mine !== attempt) return;
          const finished = kind === 'add' ? now.length > before || (now.find((a) => a.selected)?.key ?? '') !== (beforeKey ?? '') : tailnet.running;
          if (finished) {
            stopPoll();
            await Promise.all([tailnet.refreshAccounts(), tailnet.refreshPrefs()]);
            toasts.success(kind === 'add' ? 'Account added' : 'Signed in');
            closeFlow(false);
          }
        } catch {
          /* keep waiting; transient CLI errors while the login is in flight are expected */
        }
      }, 2000);
      giveUp = setTimeout(() => {
        stopPoll();
        toasts.info('Sign-in timed out. Start again when you are ready.');
        closeFlow(true);
      }, 300_000);
    } catch (e) {
      if (mine !== attempt) return;
      if (kind === 'add') {
        // Keep the dialog open so a mistyped server address can be corrected.
        flowError = errorMessage(e);
      } else {
        toasts.error(errorMessage(e));
        closeFlow(false);
      }
    } finally {
      starting = false;
    }
  }

  function openFlow(kind: Flow) {
    authUrl = null;
    flowError = '';
    loginServer = '';
    showAdvanced = false;
    flow = kind;
    if (kind === 'signin') void startFlow('signin');
  }

  function closeFlow(cancel: boolean) {
    attempt++;
    stopPoll();
    if (cancel) void cancelLogin().catch(() => {});
    flow = null;
    authUrl = null;
  }

  // ---- live view via the Tailscale API (credential kept in the OS keychain) ----
  let apiTarget = $state.raw<AccountView | null>(null);
  let apiKind = $state<'api_key' | 'oauth'>('api_key');
  let apiSecret = $state('');
  let apiClientId = $state('');
  let apiBusy = $state(false);
  let apiError = $state('');

  function openApi(a: AccountView) {
    apiTarget = a;
    apiKind = 'api_key';
    apiSecret = '';
    apiClientId = '';
    apiError = '';
  }
  function closeApi() {
    apiTarget = null;
    apiSecret = ''; // never keep a pasted secret around longer than needed
  }
  async function saveApi() {
    const target = apiTarget;
    if (!target) return;
    apiBusy = true;
    apiError = '';
    try {
      const check = await setAccountApi(target.key, { kind: apiKind, secret: apiSecret, client_id: apiKind === 'oauth' ? apiClientId : undefined });
      toasts.success(`Live view enabled: ${check.device_count} devices (${check.online_count} online)`);
      if (apiTarget === target) closeApi();
      await refreshLiveAccounts().catch(() => []);
      await tailnet.refreshAccounts();
    } catch (e) {
      apiError = errorMessage(e);
    } finally {
      apiBusy = false;
    }
  }
  async function removeApi(a: AccountView) {
    try {
      await removeAccountApi(a.key);
      await tailnet.refreshAccounts();
      toasts.success(`Live view turned off for ${tailnet.accountName(a)}`);
    } catch (e) {
      toasts.error(errorMessage(e));
    }
  }

  // ---- per-account actions ----
  let renaming = $state<AccountView | null>(null);
  /** What the row's second line adds to the name; nothing when it would only repeat it. */
  const accountDetail = (a: AccountView) => [a.account, a.tailnet === a.account ? '' : a.tailnet].filter((v) => v && v !== tailnet.accountName(a)).join(' · ');

  let labelDraft = $state('');
  let removing = $state<AccountView | null>(null);
  let signOutOpen = $state(false);
  let signOutError = $state('');
  let working = $state(false);
  // Accounts whose live view is not available (custom control server), with Rust's explanation.
  const liveViewBlocked = $derived(tailnet.accounts.filter((a) => a.live_view_blocked && !a.selected));

  function startRename(a: AccountView) {
    renaming = a;
    labelDraft = a.label ?? '';
  }
  async function saveRename() {
    if (!renaming) return;
    await tailnet.renameAccount(renaming, labelDraft);
    renaming = null;
  }
  async function confirmRemove() {
    if (!removing) return;
    working = true;
    await tailnet.removeAccount(removing);
    working = false;
    removing = null;
  }
  async function signOut() {
    working = true;
    signOutError = '';
    try {
      await tailscaleLogout();
      signOutOpen = false;
      toasts.success('Signed out of the active account');
      await Promise.all([tailnet.refresh(), tailnet.refreshAccounts()]);
    } catch (e) {
      signOutError = errorMessage(e);
    } finally {
      working = false;
    }
  }
  let operatorStatus = $state<OperatorStatus | null>(null);
  async function loadOperator() {
    try {
      operatorStatus = await fetchOperatorStatus();
    } catch {
      operatorStatus = null;
    }
  }
  onMount(() => void loadOperator());
  async function operator() {
    working = true;
    try {
      toasts.success(await grantOperator());
      await Promise.all([tailnet.refreshPrefs(), loadOperator()]);
    } catch (e) {
      toasts.error(errorMessage(e));
    } finally {
      working = false;
    }
  }
</script>

<div class="page">
  <PageHeader title="Accounts" subtitle="Accounts signed in on this device. Switching is instant and never asks for a password.">
    {#snippet actions()}
      <button class="btn primary" onclick={() => openFlow('add')}><Plus size={14} /> Add account</button>
    {/snippet}
  </PageHeader>

  <div class="banner info" role="note">
    <div class="grow">
      <strong>One account is connected at a time.</strong>
      <span class="muted">
        Tailscale remembers every account you sign in to, so you can switch between them without signing in again. Devices of accounts you aren't currently connected to are shown from their last snapshot.
      </span>
    </div>
  </div>

  {#if tailnet.needsLogin}
    <div class="banner warn" role="status">
      <div class="grow"><strong>This device is signed out.</strong> <span class="muted">Sign in to connect it to your tailnet.</span></div>
      <button class="btn sm primary" onclick={() => openFlow('signin')} disabled={starting}><LogIn size={14} /> Sign in</button>
    </div>
  {/if}

  <section class="card" aria-label="Signed-in accounts">
    <div class="card-head"><h2>Signed in ({tailnet.accounts.length})</h2></div>
    {#if tailnet.accounts.length === 0}
      <div class="empty">
        <h3>{signedIn ? 'Account list unavailable' : 'No accounts yet'}</h3>
        <p>{signedIn ? "Your Tailscale CLI doesn't support listing accounts. Update Tailscale to manage several accounts." : 'Add an account to get started.'}</p>
      </div>
    {:else}
      <div class="table-wrap">
        <table class="table">
          <thead>
            <tr><th>Account</th><th>Status</th><th>Devices</th><th><span class="sr-only">Actions</span></th></tr>
          </thead>
          <tbody>
            {#each tailnet.accounts as a (a.key)}
              <tr>
                <td class="cell-medium">
                  <div class="cell-title truncate">{tailnet.accountName(a)}</div>
                  {#if accountDetail(a)}<div class="cell-sub lg truncate">{accountDetail(a)}</div>{/if}
                  {#if a.control.custom}<div class="cell-sub truncate"><span class="badge accent">Control server: {a.control.host}</span></div>{/if}
                </td>
                <td class="nowrap">
                  {#if a.selected}<span class="badge ok"><span class="dot ok"></span> Connected</span>
                  {:else}<span class="badge">Signed in</span>{/if}
                </td>
                <td class="nowrap">
                  {#if a.selected}
                    {tailnet.onlineCount} of {tailnet.deviceCount} online
                  {:else if a.synced_at}
                    {a.device_count} <span class="faint">· {a.snapshot_source === 'api' ? 'via API' : 'snapshot'} {relativeTime(new Date(a.synced_at).toISOString())}</span>
                  {:else}<span class="faint">not synced yet</span>{/if}
                </td>
                <td class="num nowrap">
                  {#if !a.selected}
                    <button class="btn sm primary" disabled={tailnet.accountBusy} onclick={() => tailnet.switchAccount(a)}>Switch to</button>
                    {#if a.api_enabled}
                      <button class="btn sm" title="Stop reading this account's devices through the API and delete the stored credential" onclick={() => removeApi(a)}><Radio size={14} /> Live view on</button>
                    {:else if a.live_view_blocked}
                      <span class="faint">No live view</span>
                    {:else}
                      <button class="btn sm" title="See this account's devices live without switching to it" onclick={() => openApi(a)}><Radio size={14} /> Live view</button>
                    {/if}
                  {/if}
                  <button class="btn sm ghost icon" aria-label="Rename {tailnet.accountName(a)}" title="Rename" onclick={() => startRename(a)}><Pencil size={14} /></button>
                  {#if a.selected}
                    <button class="btn sm danger-outline" onclick={() => { signOutError = ''; signOutOpen = true; }}><LogOut size={14} /> Sign out</button>
                  {:else}
                    <button class="btn sm danger-outline" onclick={() => (removing = a)}><Trash2 size={14} /> Remove</button>
                  {/if}
                </td>
              </tr>
            {/each}
          </tbody>
        </table>
      </div>
      {#if liveViewBlocked.length}
        <div class="card-body">
          {#each liveViewBlocked as a (a.key)}
            <p class="hint"><strong>{tailnet.accountName(a)}:</strong> {a.live_view_blocked}</p>
          {/each}
        </div>
      {/if}
    {/if}
  </section>

  <AdminAccessCard />

  {#if operatorStatus?.supported}
    <section class="card" aria-label="Permissions">
      <div class="card-head"><h2>Permissions</h2></div>
      <div class="setting">
        <div class="text">
          <div class="title">Control Tailscale without root</div>
          <div class="desc">
            {#if operatorStatus.granted}
              <span class="mono">{operatorStatus.user}</span> is the Tailscale operator on this device, so changes here never ask for a password. Nothing more to do.
            {:else}
              {#if operatorStatus.current}The operator is currently <span class="mono">{operatorStatus.current}</span>, not <span class="mono">{operatorStatus.user}</span>.&nbsp;{/if}Lets <span class="mono">{operatorStatus.user}</span> make changes without a password prompt each time. Asks for administrator approval once.
            {/if}
          </div>
        </div>
        {#if operatorStatus.granted}
          <span class="badge ok"><span class="dot ok"></span> Granted</span>
        {:else}
          <button class="btn" onclick={operator} disabled={working}><ShieldCheck size={14} /> Grant</button>
        {/if}
      </div>
    </section>
  {/if}

  <!-- The links come from Rust: a custom control server has no Tailscale admin console. -->
  {#if tailnet.activeAccount?.admin_console}
    {const admin = $derived(tailnet.activeAccount.admin_console)}
    <section class="card" aria-label="Admin console">
      <div class="card-head"><h2>Admin console</h2></div>
      <div class="card-body row wrap">
        <button class="btn" onclick={() => openLink(admin.machines)}><ExternalLink size={14} /> Machines</button>
        <button class="btn" onclick={() => openLink(admin.acls)}><ExternalLink size={14} /> Access controls</button>
        <button class="btn" onclick={() => openLink(admin.dns)}><ExternalLink size={14} /> DNS</button>
        <button class="btn" onclick={() => openLink(admin.keys)}><ExternalLink size={14} /> Keys</button>
      </div>
    </section>
  {:else if tailnet.activeAccount?.control.custom}
    <section class="card" aria-label="Admin console">
      <div class="card-head"><h2>Admin console</h2></div>
      <div class="card-body">
        <p class="muted">
          The connected account uses your own control server (<span class="mono">{tailnet.activeAccount.control.host}</span>), so Tailscale's admin console does not apply. Manage its devices, routes, keys and access rules with that server's own tools.
        </p>
      </div>
    </section>
  {/if}
</div>

<!-- Add account / sign in -->
<Dialog
  open={flow !== null}
  title={flow === 'signin' ? 'Sign in to Tailscale' : 'Add another account'}
  description={flow === 'signin' ? 'Finish signing in in your browser.' : 'Your current account stays signed in, and you can switch back at any time.'}
  onclose={() => flow !== null && closeFlow(true)}
>
  {#if !authUrl && flow === 'add'}
    <p class="muted">A browser window opens so you can sign in with the other account (Google, Microsoft, Apple, GitHub, SSO, …). Nothing is typed into this app: Tailscale handles the sign-in.</p>
    <div>
      <button type="button" class="btn sm ghost" aria-expanded={showAdvanced} aria-controls="login-server-panel" onclick={() => (showAdvanced = !showAdvanced)}>
        {#if showAdvanced}<ChevronDown size={14} />{:else}<ChevronRight size={14} />{/if} Advanced: control server
      </button>
    </div>
    {#if showAdvanced}
      <div class="field" id="login-server-panel">
        <label for="login-server">Control server address</label>
        <input id="login-server" class="input mono" type="text" inputmode="url" autocomplete="off" spellcheck="false" placeholder="https://headscale.example.com" bind:value={loginServer} onkeydown={(e) => e.key === 'Enter' && startFlow('add')} />
        <span class="hint">
          Leave empty to use Tailscale. For a self-hosted server such as Headscale, enter its https:// address (http:// only for localhost). After the browser step you finish registering the device on your server. Tailscale's admin console and the live view of other accounts do not work with a custom server.
        </span>
      </div>
    {/if}
    {#if flowError}<div class="banner danger" role="alert"><div class="grow break-anywhere">{flowError}</div></div>{/if}
  {:else if !authUrl}
    <p class="muted">Preparing the sign-in link…</p>
  {:else}
    <div class="row gap-6">
      <span class="mono truncate">{authUrl}</span>
      <CopyButton value={authUrl} label="Copy sign-in link" />
      <button class="btn sm" onclick={() => openLink(authUrl as string)}><ExternalLink size={14} /> Open again</button>
    </div>
    {#if loginServer.trim()}<p class="hint">The page on your server explains how to approve this device (for Headscale, an administrator registers it on the server).</p>{/if}
    <p class="muted" role="status">Waiting for you to finish in the browser… this window closes by itself.</p>
  {/if}
  {#snippet footer()}
    <button class="btn" onclick={() => closeFlow(true)}>Cancel</button>
    {#if flow === 'add' && !authUrl}
      <button class="btn primary" onclick={() => startFlow('add')} disabled={starting}><LogIn size={14} /> {starting ? 'Starting…' : 'Open browser'}</button>
    {/if}
  {/snippet}
</Dialog>

<!-- Live view setup -->
<Dialog
  open={apiTarget !== null}
  title="Live view for {apiTarget ? tailnet.accountName(apiTarget) : ''}"
  description="Show this account's devices live, even while you are connected to another account. This uses the Tailscale API with a read-only credential that you create in that account's admin console."
  wide
  onclose={closeApi}
>
  <div class="segmented" role="group" aria-label="Credential type">
    <button type="button" aria-pressed={apiKind === 'api_key'} onclick={() => (apiKind = 'api_key')}>API access token</button>
    <button type="button" aria-pressed={apiKind === 'oauth'} onclick={() => (apiKind = 'oauth')}>OAuth client</button>
  </div>
  <p class="hint">
    {#if apiKind === 'api_key'}Simplest. Create a token in the admin console (Settings → Keys). Tokens expire after at most 90 days.{:else}Does not expire. Create an OAuth client with only the <span class="mono">devices:core:read</span> scope.{/if}
    <button class="btn sm ghost" onclick={() => openLink(apiKind === 'api_key' ? 'https://login.tailscale.com/admin/settings/keys' : 'https://login.tailscale.com/admin/settings/trust-credentials')}><ExternalLink size={13} /> Open admin console</button>
  </p>
  {#if apiKind === 'oauth'}
    <div class="field">
      <label for="api-client-id">Client ID</label>
      <input id="api-client-id" class="input mono" autocomplete="off" spellcheck="false" bind:value={apiClientId} />
    </div>
  {/if}
  <div class="field">
    <label for="api-secret">{apiKind === 'api_key' ? 'Access token' : 'Client secret'}</label>
    <input id="api-secret" class="input mono" type="password" autocomplete="off" spellcheck="false" bind:value={apiSecret} />
    <span class="hint">Stored only in your system keychain: never in a file or a log, and cleared from this window as soon as it is saved.</span>
  </div>
  {#if apiError}<div class="banner danger" role="alert"><div class="grow break-anywhere">{apiError}</div></div>{/if}
  {#snippet footer()}
    <button class="btn" onclick={closeApi}>Cancel</button>
    <button class="btn primary" onclick={saveApi} disabled={apiBusy || !apiSecret.trim() || (apiKind === 'oauth' && !apiClientId.trim())}>{apiBusy ? 'Checking…' : 'Check and save'}</button>
  {/snippet}
</Dialog>

<!-- Rename -->
<Dialog open={renaming !== null} title="Rename account" description="A friendly name shown in menus and tables. Only stored on this computer." onclose={() => (renaming = null)}>
  <div class="field">
    <label for="acct-label">Name</label>
    <input id="acct-label" class="input" maxlength="40" placeholder={renaming ? renaming.nickname || renaming.account : ''} bind:value={labelDraft} onkeydown={(e) => e.key === 'Enter' && saveRename()} />
    <span class="hint">Leave empty to use the account's own name.</span>
  </div>
  {#snippet footer()}
    <button class="btn" onclick={() => (renaming = null)}>Cancel</button>
    <button class="btn primary" onclick={saveRename}>Save</button>
  {/snippet}
</Dialog>

<!-- Remove (inactive accounts) -->
<Dialog open={removing !== null} title="Remove {removing ? tailnet.accountName(removing) : ''}?" description="This removes the account from this device only. The account itself is not deleted, and you can sign in again later." onclose={() => (removing = null)}>
  <span class="muted">Its saved device snapshot on this computer is deleted too.</span>
  {#snippet footer()}
    <button class="btn" onclick={() => (removing = null)}>Cancel</button>
    <button class="btn danger" onclick={confirmRemove} disabled={working}><Trash2 size={14} /> {working ? 'Removing…' : 'Remove account'}</button>
  {/snippet}
</Dialog>

<!-- Sign out (active account) -->
<Dialog open={signOutOpen} title="Sign out of the active account?" description="This disconnects the device and expires its node key. You will need to sign in again to reconnect with this account." error={signOutError} onclose={() => (signOutOpen = false)}>
  <span class="muted">Other signed-in accounts stay available to switch to.</span>
  {#snippet footer()}
    <button class="btn" onclick={() => (signOutOpen = false)}>Cancel</button>
    <button class="btn danger" onclick={signOut} disabled={working}>{working ? 'Signing out…' : 'Sign out'}</button>
  {/snippet}
</Dialog>
