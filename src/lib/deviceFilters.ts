// ./src/lib/deviceFilters.ts
/*
 * Quick filters and pinned-first ordering for the Devices table. Presentation only: which facts a
 * device has (subnet router, tagged, exit node) are computed by the backend (`PeerInsight`); this just
 * selects and counts rows with them. Rows from another account's snapshot carry no live insight, so
 * for those the same facts are read from the fields the snapshot stores.
 */

import type { PeerInsight, TailscalePeer } from './types';

export type Filter = 'all' | 'online' | 'offline' | 'exit' | 'subnet' | 'tagged';

export const FILTERS: readonly { id: Filter; label: string }[] = [
  { id: 'all', label: 'All' },
  { id: 'online', label: 'Online' },
  { id: 'offline', label: 'Offline' },
  { id: 'exit', label: 'Exit nodes' },
  { id: 'subnet', label: 'Subnet routers' },
  { id: 'tagged', label: 'Tagged' }
];

/** A table row: a live device, or a snapshot of a device of another account. */
export type FilterRow = TailscalePeer & { _stale?: boolean; _api?: boolean };

/** Looks up the backend's facts for a live row (undefined for snapshot rows). */
export type InsightOf = (row: FilterRow) => PeerInsight | undefined;

const isSubnetRouter = (p: FilterRow, i?: PeerInsight) => i?.subnet_router ?? (p.PrimaryRoutes?.length ?? 0) > 0;
const isTagged = (p: FilterRow, i?: PeerInsight) => i?.tagged ?? (p.Tags?.length ?? 0) > 0;

export function matchesFilter(p: FilterRow, filter: Filter, insightOf: InsightOf): boolean {
  // Online state is only known for live devices and for devices read through the API, not for old local snapshots.
  const known = !p._stale || p._api === true;
  switch (filter) {
    case 'all':
      return true;
    case 'online':
      return p.Online === true && known;
    case 'offline':
      return p.Online !== true && known;
    case 'exit':
      return p.ExitNodeOption === true || p.ExitNode === true;
    case 'subnet':
      return isSubnetRouter(p, insightOf(p));
    case 'tagged':
      return isTagged(p, insightOf(p));
  }
}

/** How many rows each filter would show. */
export function filterCounts(rows: readonly FilterRow[], insightOf: InsightOf): Record<Filter, number> {
  const counts: Record<Filter, number> = { all: 0, online: 0, offline: 0, exit: 0, subnet: 0, tagged: 0 };
  for (const row of rows) {
    for (const { id } of FILTERS) if (matchesFilter(row, id, insightOf)) counts[id]++;
  }
  return counts;
}

/** Moves starred rows to the front, keeping the existing order inside each group. */
export function starredFirst<T>(rows: readonly T[], isStarred: (row: T) => boolean): T[] {
  const starred: T[] = [];
  const rest: T[] = [];
  for (const row of rows) (isStarred(row) ? starred : rest).push(row);
  return [...starred, ...rest];
}
