// ./src/lib/clipboard.ts
/* Copies text from a user action in the window and says so (or says why not) with a toast. */

import { toasts } from './state/toast.svelte';

export async function copyText(text: string, done: string): Promise<boolean> {
  try {
    await navigator.clipboard.writeText(text);
    toasts.success(done);
    return true;
  } catch {
    toasts.error('Copy failed: clipboard access was denied');
    return false;
  }
}
