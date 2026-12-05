<!-- ./src/lib/ui/Toasts.svelte -->
<script lang="ts">
  import { CircleAlert, CircleCheck, Info, X } from '@lucide/svelte';
  import { toasts } from '../state/toast.svelte';
</script>

<div class="toasts" role="region" aria-label="Notifications">
  {#each toasts.items as t (t.id)}
    <div class="toast {t.kind}" role={t.kind === 'error' ? 'alert' : 'status'}>
      {#if t.kind === 'success'}<CircleCheck size={16} />{:else if t.kind === 'error'}<CircleAlert size={16} />{:else}<Info size={16} />{/if}
      <span class="msg">{t.message}</span>
      <button type="button" class="btn ghost icon sm" aria-label="Dismiss notification" onclick={() => toasts.dismiss(t.id)}><X size={14} /></button>
    </div>
  {/each}
</div>
