// ./src/lib/format.ts
/* Small, dependency-free formatters used across views. */

const UNITS = ['B', 'KB', 'MB', 'GB', 'TB', 'PB'];

export function formatBytes(n: number | undefined | null): string {
  if (!n || n <= 0) return '0 B';
  const i = Math.min(UNITS.length - 1, Math.floor(Math.log(n) / Math.log(1024)));
  const v = n / 1024 ** i;
  return `${v >= 100 || i === 0 ? v.toFixed(0) : v.toFixed(1)} ${UNITS[i]}`;
}

/** A traffic rate in bytes per second. */
export const formatRate = (bytesPerSecond: number): string => `${formatBytes(Math.round(bytesPerSecond))}/s`;

/** Tailscale uses 0001-01-01 for "never". */
export function isUnset(iso: string | undefined | null): boolean {
  return !iso || iso.startsWith('0001-');
}

const rtf = new Intl.RelativeTimeFormat(undefined, { numeric: 'auto', style: 'short' });

export function relativeTime(iso: string | undefined | null, now = Date.now()): string {
  if (isUnset(iso)) return 'never';
  const diff = new Date(iso as string).getTime() - now;
  const abs = Math.abs(diff);
  if (abs < 45_000) return 'just now';
  const steps: [number, Intl.RelativeTimeFormatUnit][] = [
    [60_000, 'minute'],
    [3_600_000, 'hour'],
    [86_400_000, 'day'],
    [2_592_000_000, 'month'],
    [31_536_000_000, 'year']
  ];
  let unit: Intl.RelativeTimeFormatUnit = 'minute';
  let size = 60_000;
  for (const [s, u] of steps) {
    if (abs >= s) {
      size = s;
      unit = u;
    }
  }
  return rtf.format(Math.round(diff / size), unit);
}

export function daysUntil(iso: string | undefined | null, now = Date.now()): number | null {
  if (isUnset(iso)) return null;
  return Math.floor((new Date(iso as string).getTime() - now) / 86_400_000);
}

export type Tone = 'ok' | 'warn' | 'danger' | 'muted';

/** Key-expiry label and severity: expired / <=7d warn / otherwise ok. */
export function keyExpiry(
  iso: string | undefined | null,
  expired?: boolean,
  now = Date.now()
): { label: string; tone: Tone } | null {
  if (expired) return { label: 'Key expired', tone: 'danger' };
  const d = daysUntil(iso, now);
  if (d === null) return null;
  if (d < 0) return { label: 'Key expired', tone: 'danger' };
  if (d === 0) return { label: 'Expires today', tone: 'danger' };
  if (d <= 7) return { label: `Expires in ${d}d`, tone: 'warn' };
  if (d < 60) return { label: `Expires in ${d}d`, tone: 'muted' };
  return { label: `Expires ${new Date(iso as string).toLocaleDateString()}`, tone: 'muted' };
}

export function osLabel(os: string | undefined): string {
  switch ((os || '').toLowerCase()) {
    case 'macos':
    case 'darwin':
      return 'macOS';
    case 'ios':
      return 'iOS';
    case 'linux':
      return 'Linux';
    case 'windows':
      return 'Windows';
    case 'android':
      return 'Android';
    case 'freebsd':
      return 'FreeBSD';
    case '':
      return 'Unknown';
    default:
      return os as string;
  }
}

/** First DNS label, e.g. "nas.tail1234.ts.net." -> "nas". */
export function shortName(dns: string | undefined, fallback: string): string {
  const first = (dns || '').split('.')[0];
  return first || fallback;
}

export function formatLatency(ms: number | null | undefined): string {
  if (ms === null || ms === undefined) return '–';
  return ms < 10 ? `${ms.toFixed(1)} ms` : `${Math.round(ms)} ms`;
}

/** Latency in ms from a netcheck value (nanoseconds as emitted by Go) or ms. */
export function toMs(v: unknown): number | null {
  if (typeof v !== 'number' || !isFinite(v) || v <= 0) return null;
  return v > 100_000 ? v / 1_000_000 : v;
}
