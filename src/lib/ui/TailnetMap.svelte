<!-- ./src/lib/ui/TailnetMap.svelte -->
<!-- The tailnet as a picture: this device in the middle, the others around it, and how traffic reaches each one. -->
<script lang="ts">
  import { peerPath, tailnet } from '../state/app.svelte';
  import { formatRate } from '../format';
  import { mapLayout } from '../mapLayout';
  import type { TailscalePeer } from '../types';
  import DeviceGlyph from './DeviceGlyph.svelte';

  /** Bytes per second from which a link is drawn as busy. */
  const BUSY = 20_000;

  const layout = $derived(mapLayout(tailnet.peers));
  const rate = (p: TailscalePeer) => {
    const r = tailnet.live.peers[p.ID];
    return r ? r.rx + r.tx : 0;
  };
  const PATH_TEXT = { direct: 'direct', relay: 'relayed', idle: 'idle', offline: 'offline' } as const;

  function sub(p: TailscalePeer): string {
    if (p.ExitNode) return 'Exit node';
    if (rate(p) >= BUSY) return formatRate(rate(p));
    return peerPath(p) === 'relay' ? `via ${(p.Relay || p.PeerRelay || 'relay').toUpperCase()}` : '';
  }
</script>

<div class="map">
  <svg class="links" viewBox="0 0 100 100" preserveAspectRatio="none" aria-hidden="true">
    {#each layout.nodes as n (n.peer.ID)}
      <line class={['link', peerPath(n.peer), { busy: rate(n.peer) >= BUSY }]} x1="50" y1="48" x2={n.x} y2={n.y} />
    {/each}
  </svg>
  {#if tailnet.self}
    <button type="button" class="map-node me" style:--x="50%" style:--y="48%" aria-label="{tailnet.self.HostName}, this device. Show details" onclick={() => tailnet.self && tailnet.inspect(tailnet.self.ID)}>
      <DeviceGlyph peer={tailnet.self} large />
      <span class="name truncate">{tailnet.self.HostName}</span>
    </button>
  {/if}
  {#each layout.nodes as n (n.peer.ID)}
    {const text = $derived(sub(n.peer))}
    <button
      type="button"
      class={{ 'map-node': true, off: !n.peer.Online }}
      style:--x="{n.x}%"
      style:--y="{n.y}%"
      data-peer-id={n.peer.ID}
      aria-label="{n.peer.HostName}, {PATH_TEXT[peerPath(n.peer)]}. Show details"
      onclick={() => tailnet.inspect(n.peer.ID)}
    >
      <DeviceGlyph peer={n.peer} tone={n.peer.Online ? 'ok' : 'off'} />
      <span class="name truncate">{n.peer.HostName}</span>
      {#if text}<span class="sub">{text}</span>{/if}
    </button>
  {/each}
</div>
