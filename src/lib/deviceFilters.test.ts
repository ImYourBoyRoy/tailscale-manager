import { describe, expect, it } from 'vitest';
import { FILTERS, filterCounts, matchesFilter, starredFirst, type FilterRow, type InsightOf } from './deviceFilters';
import type { PeerInsight } from './types';

const insight = (over: Partial<PeerInsight> = {}): PeerInsight => ({
  path: 'direct',
  key_days: 100,
  key_state: 'ok',
  subnet_router: false,
  tagged: false,
  ssh_command: null,
  ...over
});

const row = (id: string, over: Partial<FilterRow> = {}): FilterRow => ({
  ID: id,
  PublicKey: `k${id}`,
  HostName: id,
  DNSName: `${id}.x.ts.net.`,
  OS: 'linux',
  Online: true,
  ...over
});

const facts: Record<string, PeerInsight> = {
  nas: insight({ subnet_router: true, tagged: true }),
  exit: insight(),
  laptop: insight(),
  gone: insight({ path: 'offline' })
};
const insightOf: InsightOf = (r) => facts[r.ID];

const rows: FilterRow[] = [
  row('nas', { PrimaryRoutes: ['192.168.1.0/24'], Tags: ['tag:server'], ExitNodeOption: true }),
  row('exit', { ExitNodeOption: true }),
  row('laptop'),
  row('gone', { Online: false })
];

describe('matchesFilter', () => {
  it('uses the backend facts for live devices', () => {
    expect(matchesFilter(rows[0], 'subnet', insightOf)).toBe(true);
    expect(matchesFilter(rows[1], 'subnet', insightOf)).toBe(false);
    expect(matchesFilter(rows[0], 'tagged', insightOf)).toBe(true);
    expect(matchesFilter(rows[2], 'tagged', insightOf)).toBe(false);
  });

  it('trusts the backend over the raw row when both exist', () => {
    // Insight says not a subnet router even though the row carries a route: the backend decides.
    const r = row('x', { PrimaryRoutes: ['10.0.0.0/8'] });
    expect(matchesFilter(r, 'subnet', () => insight({ subnet_router: false }))).toBe(false);
  });

  it('reads snapshot rows (no insight) from their stored fields', () => {
    const snap = row('s', { _stale: true, _api: true, PrimaryRoutes: ['10.0.0.0/8'], Tags: ['tag:ci'] });
    expect(matchesFilter(snap, 'subnet', insightOf)).toBe(true);
    expect(matchesFilter(snap, 'tagged', insightOf)).toBe(true);
    expect(matchesFilter(row('s2', { _stale: true }), 'subnet', insightOf)).toBe(false);
  });

  it('online and offline only count devices whose state is known', () => {
    const local = row('l', { _stale: true, Online: true });
    const api = row('a', { _stale: true, _api: true, Online: false });
    expect(matchesFilter(local, 'online', insightOf)).toBe(false);
    expect(matchesFilter(local, 'offline', insightOf)).toBe(false);
    expect(matchesFilter(api, 'offline', insightOf)).toBe(true);
    expect(matchesFilter(rows[3], 'offline', insightOf)).toBe(true);
    expect(matchesFilter(rows[2], 'online', insightOf)).toBe(true);
  });

  it('exit nodes include the one in use', () => {
    expect(matchesFilter(row('u', { ExitNode: true }), 'exit', insightOf)).toBe(true);
    expect(matchesFilter(rows[2], 'exit', insightOf)).toBe(false);
  });
});

describe('filterCounts', () => {
  it('counts every chip and matches what matchesFilter would show', () => {
    const c = filterCounts(rows, insightOf);
    expect(c).toEqual({ all: 4, online: 3, offline: 1, exit: 2, subnet: 1, tagged: 1 });
    for (const { id } of FILTERS) expect(c[id]).toBe(rows.filter((r) => matchesFilter(r, id, insightOf)).length);
  });

  it('is zero for no rows', () => {
    expect(filterCounts([], insightOf)).toEqual({ all: 0, online: 0, offline: 0, exit: 0, subnet: 0, tagged: 0 });
  });
});

describe('starredFirst', () => {
  it('moves starred rows up and keeps the order inside each group', () => {
    const out = starredFirst(['a', 'b', 'c', 'd', 'e'], (x) => x === 'c' || x === 'e');
    expect(out).toEqual(['c', 'e', 'a', 'b', 'd']);
  });

  it('does not change anything when nothing is starred', () => {
    expect(starredFirst(['a', 'b'], () => false)).toEqual(['a', 'b']);
  });

  it('does not mutate its input', () => {
    const input = ['a', 'b', 'c'];
    starredFirst(input, (x) => x === 'c');
    expect(input).toEqual(['a', 'b', 'c']);
  });
});
