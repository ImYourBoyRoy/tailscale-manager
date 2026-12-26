<!-- ./src/lib/views/Policy.svelte -->
<script lang="ts">
  import { onMount, untrack } from 'svelte';
  import { Check, ExternalLink, RefreshCw, ShieldCheck, X } from '@lucide/svelte';
  import { admin } from '../state/admin.svelte';
  import { tailnet } from '../state/app.svelte';
  import { toasts } from '../state/toast.svelte';
  import { adminApplyPending, adminGetPending, adminGetPolicy, adminRejectPending, adminValidatePolicy, errorMessage } from '../tauriApi';
  import { latest } from '../latest';
  import { openLink } from '../links';
  import { relativeTime } from '../format';
  import type { PendingPolicy, PolicyValidationView, PolicyView } from '../types';
  import CopyButton from '../ui/CopyButton.svelte';
  import Dialog from '../ui/Dialog.svelte';
  import PageHeader from '../ui/PageHeader.svelte';

  let selectedKey = $state('');
  const keys = $derived(admin.readable);
  const active = $derived(keys.includes(selectedKey) ? selectedKey : (keys[0] ?? ''));
  const canApply = $derived(admin.allows(active, 'propose_policy'));

  const nameOf = (key: string) => {
    const a = tailnet.accounts.find((x) => x.key === key);
    return a ? tailnet.accountName(a) : (key.split('|')[1] ?? key);
  };

  let policy = $state<PolicyView | null>(null);
  let pending = $state<PendingPolicy | null>(null);
  let loadError = $state('');
  let loading = $state(false);
  let validation = $state<(PolicyValidationView & { what: string }) | null>(null);
  let validating = $state(false);

  const beginPolicy = latest();
  const beginPending = latest();

  async function loadPending() {
    const key = active;
    const current = beginPending();
    if (!key) return;
    try {
      const read = await adminGetPending(key);
      if (current()) pending = read;
    } catch (e) {
      if (current()) loadError = errorMessage(e);
    }
  }

  let shownKey = '';
  async function load() {
    const key = active;
    const current = beginPolicy();
    if (key !== shownKey) {
      // Never show one tailnet's policy, or its proposal, under the name of another.
      shownKey = key;
      policy = null;
      pending = null;
      confirmOpen = false;
      rejectOpen = false;
    }
    validation = null;
    loadError = '';
    loading = key !== '';
    void loadPending();
    if (!key) return;
    try {
      const read = await adminGetPolicy(key);
      if (current()) policy = read;
    } catch (e) {
      if (!current()) return;
      policy = null;
      loadError = errorMessage(e);
    } finally {
      if (current()) loading = false;
    }
  }

  // Reload when the account changes or an agent files (or withdraws) a proposal. Compared by content: the list is
  // read again every few seconds, and an equal one is no reason to fetch the policy again.
  const filed = $derived(admin.pending.join());
  $effect(() => {
    void active;
    void filed;
    untrack(() => void load());
  });

  // A proposal filed by the headless MCP process arrives as a file, not an event: re-read now and then.
  onMount(() => {
    const timer = setInterval(() => !document.hidden && void admin.refresh().then(loadPending), 10_000);
    return () => clearInterval(timer);
  });

  async function validate(text: string, what: string) {
    const key = active;
    validating = true;
    validation = null;
    try {
      const result = await adminValidatePolicy(key, text);
      if (key === active) validation = { ...result, what };
    } catch (e) {
      toasts.error(errorMessage(e));
    } finally {
      validating = false;
    }
  }

  // ---- approve / reject the pending change (the only way a policy change is ever applied) ----
  let confirmOpen = $state(false);
  let applying = $state(false);
  let applyError = $state('');
  let rejectOpen = $state(false);
  let rejectError = $state('');

  async function apply() {
    if (!pending) return;
    applying = true;
    applyError = '';
    try {
      const res = await adminApplyPending(pending.account_key, pending.id);
      confirmOpen = false;
      toasts.success(`Policy updated. The previous policy was saved to ${res.backup}`);
      if (res.warning) toasts.error(res.warning);
      await admin.refresh();
      await load();
    } catch (e) {
      applyError = errorMessage(e);
    } finally {
      applying = false;
    }
  }

  async function reject() {
    if (!pending) return;
    rejectError = '';
    try {
      await adminRejectPending(pending.account_key, pending.id);
      rejectOpen = false;
      toasts.info('Proposed change rejected');
      await admin.refresh();
      await load();
    } catch (e) {
      rejectError = errorMessage(e);
    }
  }
</script>

<div class="page">
  <PageHeader title="Policy" subtitle="Read the access-control policy of any account you gave admin access to, and review changes AI agents propose.">
    {#snippet actions()}
      {#if keys.length > 1}
        <select class="select" aria-label="Account" value={active} onchange={(e) => (selectedKey = e.currentTarget.value)}>
          {#each keys as k (k)}<option value={k}>{nameOf(k)}</option>{/each}
        </select>
      {/if}
      <button class="btn" onclick={load} disabled={loading || !active}><RefreshCw size={14} /> Refresh</button>
      <button class="btn" onclick={() => openLink('https://login.tailscale.com/admin/acls')}><ExternalLink size={14} /> Admin console</button>
    {/snippet}
  </PageHeader>

  {#if keys.length === 0}
    <section class="card">
      <div class="empty">
        <h3>No account has admin access turned on</h3>
        <p>Add an admin credential and turn on “Read” for an account (Accounts, Admin access). Reading works for accounts you are not connected to, too.</p>
        <button class="btn primary" onclick={() => tailnet.go('account')}>Open Accounts</button>
      </div>
    </section>
  {:else}
    {#if loadError}<div class="banner danger" role="alert"><div class="grow break-anywhere">{loadError}</div></div>{/if}

    {#if pending}
      <section class="card" aria-label="Pending policy change">
        <div class="card-head">
          <h2>Pending policy change</h2>
          <span class="badge warn">Not applied</span>
        </div>
        <div class="card-body stack">
          <p class="muted">
            An AI agent proposed this {relativeTime(new Date(pending.proposed_at).toISOString())} for <strong>{nameOf(pending.account_key)}</strong>. Tailscale checked that it is valid. Nothing changes until you approve it.
          </p>
          {#if pending.note}<p class="break-anywhere"><strong>Note from the agent:</strong> {pending.note}</p>{/if}
          {#if pending.stale === true}
            <div class="banner warn" role="alert"><div class="grow"><strong>The policy changed since this was proposed.</strong> <span class="muted">It cannot be applied. Reject it and ask the agent to propose again against the current policy.</span></div></div>
          {:else if pending.stale === null}
            <div class="banner info" role="note"><div class="grow muted">Could not check whether the policy changed since. Applying re-checks it and refuses a stale change.</div></div>
          {/if}
          <div class="diff" role="region" aria-label="Changes: {pending.diff.added} added, {pending.diff.removed} removed">
            {#each pending.diff.lines as l, i (i)}
              <div class="diff-line {l.op}"><span class="diff-mark" aria-hidden="true">{l.op === 'add' ? '+' : l.op === 'del' ? '−' : l.op === 'gap' ? '…' : ' '}</span><span class="diff-text">{l.op === 'gap' ? l.text : l.text || ' '}</span>{#if l.op === 'add' || l.op === 'del'}<span class="sr-only">{l.op === 'add' ? ' (added)' : ' (removed)'}</span>{/if}</div>
            {/each}
          </div>
          <div class="muted">{pending.diff.added} line{pending.diff.added === 1 ? '' : 's'} added, {pending.diff.removed} removed.</div>
          {#if validation && validation.what === 'pending'}
            <div class="banner {validation.valid ? 'info' : 'danger'}" role="status"><div class="grow break-anywhere">{#if validation.valid}Tailscale says this policy is valid.{:else}{validation.problems.join(' · ')}{/if}</div></div>
          {/if}
        </div>
        <div class="card-foot row">
          <button class="btn" onclick={() => validate(pending!.policy, 'pending')} disabled={validating}><ShieldCheck size={14} /> {validating ? 'Validating…' : 'Validate again'}</button>
          <span class="spacer"></span>
          <button class="btn danger-outline" onclick={() => { rejectError = ''; rejectOpen = true; }}><X size={14} /> Reject</button>
          <button class="btn primary" onclick={() => { applyError = ''; confirmOpen = true; }} disabled={pending.stale === true || !canApply} title={canApply ? '' : 'Turn on “Propose policy changes” for this account to apply changes'}><Check size={14} /> Approve and apply</button>
        </div>
      </section>
    {/if}

    <section class="card" aria-label="Current policy">
      <div class="card-head">
        <h2>Current policy</h2>
        {#if policy}<span class="muted mono">ETag {policy.etag.replace(/"/g, '')}</span>{/if}
      </div>
      {#if policy}
        <div class="card-body stack">
          <div class="code-wrap"><pre class="code policy-text">{policy.policy}</pre><div class="code-copy"><CopyButton value={policy.policy} label="Copy policy" /></div></div>
          {#if validation && validation.what === 'current'}
            <div class="banner {validation.valid ? 'info' : 'danger'}" role="status"><div class="grow break-anywhere">{#if validation.valid}Tailscale says the current policy is valid.{:else}{validation.problems.join(' · ')}{/if}</div></div>
          {/if}
        </div>
        <div class="card-foot row">
          <button class="btn" onclick={() => validate(policy!.policy, 'current')} disabled={validating}><ShieldCheck size={14} /> Validate</button>
          <span class="muted">Read-only. Edit the policy in the admin console, or let an agent propose a change.</span>
        </div>
      {:else if !loading && !loadError}
        <div class="empty"><p>Nothing loaded.</p></div>
      {:else if loading}
        <div class="empty"><p>Loading…</p></div>
      {/if}
    </section>
  {/if}
</div>

<!-- Approve and apply -->
<Dialog open={confirmOpen} title="Apply this policy change to {pending ? nameOf(pending.account_key) : ''}?" description="This replaces the tailnet's policy file with the proposed one. The current policy is saved to a backup file on this computer first, and the change is refused if the policy has changed since it was proposed." onclose={() => (confirmOpen = false)}>
  {#if pending}<p class="muted">{pending.diff.added} line{pending.diff.added === 1 ? '' : 's'} added, {pending.diff.removed} removed. A wrong policy can lock devices out of each other; you can restore the backup in the admin console.</p>{/if}
  {#if applyError}<div class="banner danger" role="alert"><div class="grow break-anywhere">{applyError}</div></div>{/if}
  {#snippet footer()}
    <button class="btn" onclick={() => (confirmOpen = false)}>Cancel</button>
    <button class="btn primary" onclick={apply} disabled={applying}><Check size={14} /> {applying ? 'Applying…' : 'Apply change'}</button>
  {/snippet}
</Dialog>

<!-- Reject -->
<Dialog open={rejectOpen} title="Reject the proposed change?" description="The proposal is discarded. Nothing was changed in Tailscale." error={rejectError} onclose={() => (rejectOpen = false)}>
  <span class="muted">The agent can propose again.</span>
  {#snippet footer()}
    <button class="btn" onclick={() => (rejectOpen = false)}>Cancel</button>
    <button class="btn danger" onclick={reject}><X size={14} /> Reject</button>
  {/snippet}
</Dialog>
