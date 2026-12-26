<!-- ./src/lib/ui/CopyButton.svelte -->
<script lang="ts">
  import { Check, Copy } from '@lucide/svelte';
  import { toasts } from '../state/toast.svelte';

  interface Props {
    /** The text, or a function that makes it when it is costly to keep ready. */
    value: string | (() => string);
    label?: string;
    size?: number;
    /** Visible text next to the icon, for a copy that needs explaining. */
    text?: string;
  }
  let { value, label = 'Copy', size = 14, text }: Props = $props();
  let copied = $state(false);

  async function copy(e: MouseEvent) {
    e.stopPropagation();
    try {
      await navigator.clipboard.writeText(typeof value === 'function' ? value() : value);
      copied = true;
      setTimeout(() => (copied = false), 1500);
    } catch {
      toasts.error('Copy failed: clipboard access was denied');
    }
  }
</script>

<button type="button" class="btn sm {text ? '' : 'ghost icon'}" onclick={copy} aria-label={copied ? 'Copied' : label} title={copied ? 'Copied' : label}>
  {#if copied}<Check {size} />{:else}<Copy {size} />{/if}{#if text}{copied ? 'Copied' : text}{/if}
</button>
