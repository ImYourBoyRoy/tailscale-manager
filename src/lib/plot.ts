// ./src/lib/plot.ts
/* Geometry of the small line plots, in percent of the plot's width and height. Presentation only. */

export type Value = number | null;

/** A round number at or above `max`, so the scale does not twitch with every reading. Bytes are round in steps of 1024. */
export function niceMax(max: number, floor: number, bytes = false): number {
  const unit = bytes ? 1024 ** Math.max(0, Math.floor(Math.log(Math.max(max, floor)) / Math.log(1024))) : 1;
  const m = Math.max(max, floor) / unit;
  const power = 10 ** Math.floor(Math.log10(m));
  const step = [1, 2, 5, 10].find((s) => s * power >= m) ?? 10;
  return step * power * unit;
}

/** Where each time sits: the newest at the right edge, the plot covering at least `minSpan` ms. */
export function xPositions(times: readonly number[], minSpan: number): number[] {
  const last = times[times.length - 1] ?? 0;
  const span = Math.max(minSpan, last - (times[0] ?? last));
  return times.map((t) => 100 - ((last - t) / span) * 100);
}

const r = (n: number) => Math.round(n * 100) / 100;

/** An SVG path through the values; a missing value leaves a gap. */
export function linePath(xs: readonly number[], values: readonly Value[], max: number): string {
  let pen = false;
  let d = '';
  values.forEach((v, i) => {
    if (v === null) {
      pen = false;
      return;
    }
    d += `${pen ? 'L' : 'M'}${r(xs[i])} ${r(100 - (v / max) * 100)}`;
    pen = true;
  });
  return d;
}

/** The index whose position is closest to `x`. */
export function nearest(xs: readonly number[], x: number): number {
  let best = 0;
  xs.forEach((v, i) => {
    if (Math.abs(v - x) < Math.abs(xs[best] - x)) best = i;
  });
  return best;
}
