<!-- ./src/lib/ui/AccountSwitcher.svelte
     Account menu in the sidebar: shows the active account and switches in one click. Built on Menu.svelte. -->
<script lang="ts">
  import { Check, ChevronDown, Plus, UsersRound } from '@lucide/svelte';
  import { tailnet } from '../state/app.svelte';
  import type { AccountView } from '../types';
  import Menu from './Menu.svelte';

  const active = $derived(tailnet.activeAccount);

  function choose(a: AccountView, close: () => void) {
    close();
    void tailnet.switchAccount(a);
  }

  function manage(close: () => void) {
    close();
    tailnet.go('account');
  }
</script>

<Menu
  label="Accounts"
  triggerLabel="Account: {active ? tailnet.accountName(active) : 'none'}. Switch account"
  triggerClass="btn sm switcher"
  align="start"
  disabled={tailnet.accountBusy}
>
  {#snippet trigger()}
    <UsersRound size={14} />
    <span class="truncate switcher-name">{tailnet.accountBusy ? 'Switching…' : active ? tailnet.accountName(active) : 'Accounts'}</span>
    <ChevronDown size={14} />
  {/snippet}

  {#snippet children({ close })}
    {#each tailnet.accounts as a (a.key)}
      <button type="button" role="menuitemradio" aria-checked={a.selected} class="menu-item" onclick={() => choose(a, close)}>
        <span class="menu-check">{#if a.selected}<Check size={14} />{/if}</span>
        <span class="menu-text">
          <span class="menu-title truncate">{tailnet.accountName(a)}</span>
          <span class="menu-sub truncate">{a.account}</span>
        </span>
      </button>
    {:else}
      <div class="menu-note">No accounts found</div>
    {/each}
    <div class="menu-sep" role="separator"></div>
    <button type="button" role="menuitem" class="menu-item" onclick={() => manage(close)}>
      <span class="menu-check"><Plus size={14} /></span>
      <span class="menu-text"><span class="menu-title">Add or manage accounts…</span></span>
    </button>
  {/snippet}
</Menu>
