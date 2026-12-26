<!-- ./src/lib/ui/LinePlot.svelte -->
<!-- A small line plot over time with a crosshair that reads out the values. All on one scale; the caller names the
     series in text next to it, so colour never carries the meaning alone. -->
<script lang="ts">
  import { linePath, nearest, niceMax, xPositions, type Value } from '../plot';

  interface Props {
    /** What it shows, for assistive technology. */
    label: string;
    times: readonly number[];
    series: { tone: 'in' | 'out'; name: string; values: readonly Value[] }[];
    format: (v: number) => string;
    /** Shortest time the plot covers, in ms. */
    minSpan?: number;
    /** Smallest top of the scale. */
    floor?: number;
    height?: string;
    /** The values are bytes. */
    bytes?: boolean;
  }
  let { label, times, series, format, minSpan = 60_000, floor = 1, height, bytes = false }: Props = $props();

  const xs = $derived(xPositions(times, minSpan));
  const max = $derived(niceMax(Math.max(0, ...series.flatMap((s) => s.values.map((v) => v ?? 0))), floor, bytes));
  const lines = $derived(series.map((s) => ({ ...s, d: linePath(xs, s.values, max) })));
  const area = $derived.by(() => {
    const s = lines[0];
    if (!s || s.values.length < 2 || s.values.includes(null)) return '';
    return `${s.d}L100 100L${xs[0]} 100Z`;
  });

  let pointer = $state<number | null>(null);
  const at = $derived(pointer === null || xs.length === 0 ? null : nearest(xs, pointer));
  function move(e: PointerEvent & { currentTarget: HTMLElement }) {
    const r = e.currentTarget.getBoundingClientRect();
    pointer = ((e.clientX - r.left) / r.width) * 100;
  }
</script>

<div class="plot" role="img" aria-label={label} style:--plot-h={height} onpointermove={move} onpointerleave={() => (pointer = null)}>
  <svg viewBox="0 0 100 100" preserveAspectRatio="none" aria-hidden="true">
    {#each [0, 50, 100] as y (y)}<line class="grid" x1="0" x2="100" y1={y} y2={y} />{/each}
    {#if area}<path class="area" d={area} />{/if}
    {#each lines as l (l.tone)}<path class="line {l.tone}" d={l.d} />{/each}
    {#if at !== null}<line class="cursor" x1={xs[at]} x2={xs[at]} y1="0" y2="100" />{/if}
  </svg>
  <span class="plot-max">{format(max)}</span>
  {#if at !== null}
    <div class={{ 'plot-tip': true, flip: xs[at] > 50 }} style:--x="{xs[at]}%">
      <div class="faint">{new Date(times[at]).toLocaleTimeString()}</div>
      {#each series as s (s.tone)}
        {const v = $derived(s.values[at])}
        <div>{s.name} <strong>{v === null || v === undefined ? 'no reply' : format(v)}</strong></div>
      {/each}
    </div>
  {/if}
</div>
