<!-- ./src/lib/ui/Dialog.svelte -->
<script lang="ts">
  import type { Snippet } from 'svelte';

  interface Props {
    open: boolean;
    title: string;
    description?: string;
    onclose: () => void;
    wide?: boolean;
    /** Shown inside the dialog: a toast would lie behind it. */
    error?: string;
    children: Snippet;
    footer?: Snippet;
  }
  let { open, title, description, onclose, wide = false, error, children, footer }: Props = $props();
  let el: HTMLDialogElement | undefined = $state();
  const uid = $props.id();

  $effect(() => {
    if (!el) return;
    if (open && !el.open) el.showModal();
    if (!open && el.open) el.close();
  });
</script>

<!-- Native <dialog>: focus trap, Esc to close and inert background come from the platform. -->
<dialog bind:this={el} aria-labelledby="{uid}-title" aria-describedby={description ? `${uid}-desc` : undefined} class={{ wide }} {onclose}>
  <div class="dlg-head">
    <h2 id="{uid}-title">{title}</h2>
    {#if description}<p id="{uid}-desc" class="muted">{description}</p>{/if}
  </div>
  <div class="dlg-body">
    {@render children()}
    {#if error}<div class="banner danger" role="alert"><div class="grow break-anywhere">{error}</div></div>{/if}
  </div>
  {#if footer}<div class="dlg-foot">{@render footer()}</div>{/if}
</dialog>
