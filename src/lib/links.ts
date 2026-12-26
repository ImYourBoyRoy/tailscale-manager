// ./src/lib/links.ts
/* Opens a web page in the browser and says so when that fails, instead of a button that seems to do nothing. */

import { toasts } from './state/toast.svelte';
import { errorMessage, openUrl } from './tauriApi';

export async function openLink(url: string): Promise<void> {
  try {
    await openUrl(url);
  } catch (e) {
    toasts.error(`Could not open your browser: ${errorMessage(e)}`);
  }
}
