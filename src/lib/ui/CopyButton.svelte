<!-- ./src/lib/ui/CopyButton.svelte -->
<script lang="ts">
  import { Check, Copy } from '@lucide/svelte';
  import { toasts } from '../state/toast.svelte';

  interface Props {
    value: string;
    label?: string;
    size?: number;
  }
  let { value, label = 'Copy', size = 14 }: Props = $props();
  let copied = $state(false);

  async function copy(e: MouseEvent) {
    e.stopPropagation();
    try {
      await navigator.clipboard.writeText(value);
      copied = true;
      setTimeout(() => (copied = false), 1500);
    } catch {
      toasts.error('Copy failed: clipboard access was denied');
    }
  }
</script>

<button type="button" class="btn ghost icon sm" onclick={copy} aria-label={copied ? 'Copied' : label} title={copied ? 'Copied' : label}>
  {#if copied}<Check {size} />{:else}<Copy {size} />{/if}
</button>
