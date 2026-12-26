<!-- ./src/lib/ui/TrafficReadings.svelte -->
<!-- Received and sent right now, with the last few minutes as a plot. -->
<script lang="ts">
  import { formatRate } from '../format';
  import type { TrafficSample } from '../state/app.svelte';
  import type { Rate } from '../types';
  import LinePlot from './LinePlot.svelte';

  interface Props {
    now: Rate;
    samples: TrafficSample[];
    height?: string;
  }
  let { now, samples, height }: Props = $props();
</script>

<div class="readings">
  <div class="reading"><div class="k"><i class="in"></i>Receiving</div><div class="v">{formatRate(now.rx)}</div></div>
  <div class="reading"><div class="k"><i class="out"></i>Sending</div><div class="v">{formatRate(now.tx)}</div></div>
</div>
<LinePlot
  label="Traffic over the last minutes. Now receiving {formatRate(now.rx)} and sending {formatRate(now.tx)}."
  times={samples.map((s) => s.t)}
  series={[
    { tone: 'in', name: 'Received', values: samples.map((s) => s.rx) },
    { tone: 'out', name: 'Sent', values: samples.map((s) => s.tx) }
  ]}
  format={formatRate}
  floor={1024}
  bytes
  {height}
/>
