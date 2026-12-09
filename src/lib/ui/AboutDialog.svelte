<!-- ./src/lib/ui/AboutDialog.svelte
     What this app is, who made it and where to find them. Links open in the system browser (https only, in Rust). -->
<script lang="ts">
  import { ExternalLink } from '@lucide/svelte';
  import { ABOUT_LINKS, AUTHOR } from '../about';
  import { tailnet } from '../state/app.svelte';
  import { errorMessage, openUrl } from '../tauriApi';
  import { toasts } from '../state/toast.svelte';
  import BrandMark from './BrandMark.svelte';
  import Dialog from './Dialog.svelte';

  const version = $derived(tailnet.appUpdate?.current_version);

  async function open(url: string) {
    try {
      await openUrl(url);
    } catch (e) {
      toasts.error(errorMessage(e));
    }
  }
</script>

<Dialog open={tailnet.aboutOpen} title="About Tailscale Manager" description={version ? `Version ${version}` : undefined} onclose={() => (tailnet.aboutOpen = false)}>
  <div class="about">
    <BrandMark />
    <p>
      An unofficial desktop console for Tailscale. It drives the official <span class="mono">tailscale</span> command-line tool you already have installed, and is not affiliated with or endorsed by Tailscale Inc.
    </p>
    <p class="muted">Made by {AUTHOR}. Free and open source under the MIT License.</p>
  </div>
  <ul class="about-links">
    {#each ABOUT_LINKS as l (l.id)}
      <li>
        <button type="button" class="btn" onclick={() => open(l.url)}>
          <ExternalLink size={14} />
          <span class="menu-text"><span class="menu-title">{l.label}</span><span class="menu-sub">{l.note}</span></span>
        </button>
      </li>
    {/each}
  </ul>
  {#snippet footer()}
    <span class="spacer"></span>
    <button class="btn sm" onclick={() => (tailnet.aboutOpen = false)}>Close</button>
  {/snippet}
</Dialog>
