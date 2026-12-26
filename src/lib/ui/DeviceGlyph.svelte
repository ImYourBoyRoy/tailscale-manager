<!-- ./src/lib/ui/DeviceGlyph.svelte -->
<!-- A small picture of the kind of device, with its state on the corner. Decorative: the state is always written too. -->
<script lang="ts">
  import { Laptop, Monitor, Server, Smartphone, Tablet, Tv } from '@lucide/svelte';
  import { deviceKind } from '../deviceKind';
  import type { TailscalePeer } from '../types';

  interface Props {
    peer: Pick<TailscalePeer, 'OS' | 'HostName' | 'Tags' | 'PrimaryRoutes' | 'ExitNodeOption'>;
    /** Colour of the corner dot; none when undefined. */
    tone?: 'ok' | 'warn' | 'danger' | 'off';
    large?: boolean;
  }
  let { peer, tone, large = false }: Props = $props();

  const ICONS = { phone: Smartphone, tablet: Tablet, tv: Tv, laptop: Laptop, server: Server, desktop: Monitor };
  const Icon = $derived(ICONS[deviceKind(peer)]);
</script>

<span class={{ glyph: true, lg: large, off: tone === 'off' }} aria-hidden="true">
  <Icon size={large ? 20 : 15} />
  {#if tone}<span class="dot {tone === 'off' ? '' : tone}"></span>{/if}
</span>
