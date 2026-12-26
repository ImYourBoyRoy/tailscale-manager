// ./src/lib/mock.ts
/*
 * Fictional tailnet used ONLY when the UI runs in a plain browser (npm run dev, no Tauri).
 * All names, keys and addresses are made up (example.com / RFC 5737-style data).
 */

import type {
  CertView,
  ClientMetrics,
  DriveShare,
  DriveView,
  SavedCert,
  AgentActivityEntry,
  AgentControls,
  AgentSkillStatus,
  AccountSnapshot,
  AccountView,
  AdminCheck,
  AdminDevice,
  AdminDevices,
  AdminSettings,
  ApplyResult,
  PendingPolicy,
  PolicyView,
  RouteApproval,
  ScopeRow,
  AppSettings,
  AppSettingsView,
  AppUpdateState,
  BugReport,
  Diagnostics,
  DnsQueryResult,
  DnsStatus,
  InstallInfo,
  Insights,
  McpTool,
  PathKind,
  StatusBundle,
  UpdatePhase,
  Warning,
  DerpRegion,
  HistoryEntry,
  Throughput,
  NetcheckResult,
  PingResult,
  ServeAddRequest,
  ServeEntry,
  ServeEntryRef,
  ServeHandler,
  ServeMode,
  ServeView,
  TailscalePeer,
  TailscalePrefs,
  TailscaleStatus,
  WaitingFile,
  OperatorStatus
} from './types';

const SUFFIX = 'tail-example.ts.net';
const now = Date.now();
const iso = (msAgo: number) => new Date(now - msAgo).toISOString();
const inDays = (d: number) => new Date(now + d * 86_400_000).toISOString();
const NEVER = '0001-01-01T00:00:00Z';

function peer(p: Partial<TailscalePeer> & { HostName: string; OS: string; ip: string }): TailscalePeer {
  const { ip, ...rest } = p;
  return {
    ID: `n${p.HostName}CNTRL`,
    PublicKey: `nodekey:${p.HostName.padEnd(16, '0')}`,
    DNSName: `${p.HostName.toLowerCase()}.${SUFFIX}.`,
    UserID: 1001,
    TailscaleIPs: [ip, `fd7a:115c:a1e0::${ip.split('.').pop()}`],
    Online: true,
    Active: false,
    RxBytes: 0,
    TxBytes: 0,
    LastHandshake: NEVER,
    KeyExpiry: inDays(160),
    TaildropTarget: 0,
    ...rest
  };
}

export const mockSelf = peer({
  HostName: 'workstation',
  OS: 'linux',
  ip: '100.64.0.10',
  CurAddr: '',
  Relay: 'nyc',
  Addrs: ['192.0.2.10:41641'],
  KeyExpiry: inDays(142)
});

const personalStatus = (): TailscaleStatus => ({
  Version: '1.96.2-t0000000-g0000000',
  TUN: true,
  BackendState: 'Running',
  HaveNodeKey: true,
  TailscaleIPs: mockSelf.TailscaleIPs,
  MagicDNSSuffix: SUFFIX,
  CertDomains: [`workstation.${SUFFIX}`],
  Health: [],
  CurrentTailnet: { Name: 'alex@example.com', MagicDNSSuffix: SUFFIX, MagicDNSEnabled: true },
  Self: mockSelf,
  User: {
    '1001': { ID: 1001, LoginName: 'alex@example.com', DisplayName: 'Alex Morgan' },
    '1002': { ID: 1002, LoginName: 'sam@example.com', DisplayName: 'Sam Rivera' }
  },
  Peer: {
    a: peer({
      HostName: 'macbook-pro',
      OS: 'macOS',
      ip: '100.64.0.11',
      CurAddr: '192.0.2.31:41641',
      Relay: 'nyc',
      Active: true,
      RxBytes: 18_204_113_920,
      TxBytes: 2_201_330_100,
      LastHandshake: iso(42_000)
    }),
    b: peer({
      HostName: 'nas',
      OS: 'linux',
      ip: '100.64.0.20',
      Tags: ['tag:server'],
      PrimaryRoutes: ['192.168.1.0/24'],
      AllowedIPs: ['100.64.0.20/32', '192.168.1.0/24'],
      CurAddr: '192.0.2.50:41641',
      Relay: 'nyc',
      Active: true,
      ExitNodeOption: true,
      RxBytes: 412_883_201_024,
      TxBytes: 98_112_454_656,
      LastHandshake: iso(9_000)
    }),
    c: peer({
      HostName: 'iphone',
      OS: 'iOS',
      ip: '100.64.0.12',
      Relay: 'chi',
      Active: true,
      RxBytes: 12_400_000,
      TxBytes: 3_100_000,
      LastHandshake: iso(180_000),
      KeyExpiry: inDays(3)
    }),
    d: peer({
      HostName: 'vps-frankfurt',
      OS: 'linux',
      ip: '100.64.0.30',
      Relay: 'fra',
      ExitNodeOption: true,
      Tags: ['tag:exit'],
      Location: { Country: 'Germany', CountryCode: 'DE', City: 'Frankfurt', CityCode: 'FRA' },
      RxBytes: 58_000_000,
      TxBytes: 9_400_000,
      LastHandshake: iso(600_000)
    }),
    e: peer({
      HostName: 'win-laptop',
      OS: 'windows',
      ip: '100.64.0.13',
      UserID: 1002,
      Online: false,
      LastSeen: iso(5 * 86_400_000),
      Expired: false,
      KeyExpiry: inDays(40)
    }),
    f: peer({
      HostName: 'old-tablet',
      OS: 'android',
      ip: '100.64.0.14',
      Online: false,
      Expired: true,
      LastSeen: iso(60 * 86_400_000),
      KeyExpiry: inDays(-12)
    })
  }
});

const WORK_SUFFIX = 'tail-acme.ts.net';
const workSelf = peer({ HostName: 'workstation', OS: 'linux', ip: '100.90.0.10', KeyExpiry: inDays(58) });
const workPeer = (p: Partial<TailscalePeer> & { HostName: string; OS: string; ip: string }) =>
  peer({ ...p, UserID: 2001, DNSName: `${p.HostName.toLowerCase()}.${WORK_SUFFIX}.` });

/** A second, fictional account so the multi-account UI can be developed in a browser. */
const workStatus = (): TailscaleStatus => ({
  Version: '1.96.2-t0000000-g0000000',
  TUN: true,
  BackendState: 'Running',
  HaveNodeKey: true,
  TailscaleIPs: workSelf.TailscaleIPs,
  MagicDNSSuffix: WORK_SUFFIX,
  Health: [],
  CurrentTailnet: { Name: 'acme-labs.org', MagicDNSSuffix: WORK_SUFFIX, MagicDNSEnabled: true },
  Self: { ...workSelf, UserID: 2001, DNSName: `workstation.${WORK_SUFFIX}.` },
  User: { '2001': { ID: 2001, LoginName: 'alex@acme-labs.org', DisplayName: 'Alex Morgan' } },
  Peer: {
    a: workPeer({ HostName: 'build-server', OS: 'linux', ip: '100.90.0.20', Tags: ['tag:ci'], CurAddr: '203.0.113.20:41641', Active: true, RxBytes: 9_400_000_000, TxBytes: 1_200_000_000, LastHandshake: iso(20_000) }),
    b: workPeer({ HostName: 'staging-db', OS: 'linux', ip: '100.90.0.21', Tags: ['tag:server'], PrimaryRoutes: ['10.20.0.0/16'], Relay: 'nyc', LastHandshake: iso(300_000) }),
    c: workPeer({ HostName: 'sam-laptop', OS: 'windows', ip: '100.90.0.30', Online: false, LastSeen: iso(2 * 86_400_000) })
  }
});

const HOME_SUFFIX = 'home.hs.example.net';
const homeSelf = peer({ HostName: 'workstation', OS: 'linux', ip: '100.64.0.10', KeyExpiry: inDays(300) });
const homePeer = (p: Partial<TailscalePeer> & { HostName: string; OS: string; ip: string }) =>
  peer({ ...p, UserID: 3001, DNSName: `${p.HostName.toLowerCase()}.${HOME_SUFFIX}.` });

/** A third, fictional account on a self-hosted (Headscale) control server. */
const homeStatus = (): TailscaleStatus => ({
  Version: '1.96.2-t0000000-g0000000',
  TUN: true,
  BackendState: 'Running',
  HaveNodeKey: true,
  TailscaleIPs: homeSelf.TailscaleIPs,
  MagicDNSSuffix: HOME_SUFFIX,
  Health: [],
  CurrentTailnet: { Name: 'homelab', MagicDNSSuffix: HOME_SUFFIX, MagicDNSEnabled: true },
  Self: { ...homeSelf, UserID: 3001, DNSName: `workstation.${HOME_SUFFIX}.` },
  User: { '3001': { ID: 3001, LoginName: 'alex@hs.example.net', DisplayName: 'Alex Morgan' } },
  Peer: {
    a: homePeer({ HostName: 'nas', OS: 'linux', ip: '100.64.0.40', CurAddr: '198.51.100.40:41641', Active: true, RxBytes: 2_100_000_000, TxBytes: 400_000_000, LastHandshake: iso(30_000) }),
    b: homePeer({ HostName: 'pi-hole', OS: 'linux', ip: '100.64.0.41', Relay: 'nyc', LastHandshake: iso(600_000) })
  }
});

interface MockAccountDef {
  id: string;
  tailnet: string;
  account: string;
  label: string | null;
  /** Control server of a self-hosted account; absent means Tailscale's own service. */
  controlUrl?: string;
  api?: boolean;
  build: () => TailscaleStatus;
  /** When this account's devices were last captured while it was active (ms ago). */
  syncedAgo: number;
}

let activeId = '5708';
let accountDefs: MockAccountDef[] = [
  { id: '5708', tailnet: 'alex@example.com', account: 'alex@example.com', label: 'Personal', build: personalStatus, syncedAgo: 0 },
  { id: '9001', tailnet: 'acme-labs.org', account: 'alex@acme-labs.org', label: null, build: workStatus, syncedAgo: 3 * 3_600_000 },
  { id: '9002', tailnet: 'homelab', account: 'alex@hs.example.net', label: 'Homelab', controlUrl: 'https://hs.example.net', build: homeStatus, syncedAgo: 26 * 3_600_000 }
];
const keyOf = (d: MockAccountDef) => `${d.tailnet}|${d.account}`;

export const mockStatus = (): TailscaleStatus => (accountDefs.find((d) => d.id === activeId) ?? accountDefs[0]).build();

function snapshotOf(def: MockAccountDef): AccountSnapshot {
  const st = def.build();
  return {
    source: def.api && def.id !== activeId ? 'api' : 'local',
    taken_at: Date.now() - (def.api ? 0 : def.syncedAgo),
    tailnet: def.tailnet,
    account: def.account,
    self_name: st.Self?.HostName ?? '',
    self_ips: st.Self?.TailscaleIPs ?? [],
    peers: Object.values(st.Peer ?? {}).map((p) => ({
      host_name: p.HostName,
      dns_name: p.DNSName,
      os: p.OS,
      tailscale_ips: p.TailscaleIPs ?? [],
      tags: p.Tags ?? [],
      primary_routes: p.PrimaryRoutes ?? [],
      online: p.Online === true,
      exit_node_option: p.ExitNodeOption === true,
      expired: p.Expired === true,
      key_expiry: p.KeyExpiry ?? null,
      last_seen: p.LastSeen ?? null
    }))
  };
}

export const mockAccounts = (): AccountView[] =>
  accountDefs.map((d) => {
    const snap = snapshotOf(d);
    return {
      key: keyOf(d),
      id: d.id,
      nickname: d.tailnet,
      tailnet: d.tailnet,
      account: d.account,
      selected: d.id === activeId,
      label: d.label,
      synced_at: snap.taken_at,
      device_count: snap.peers.length,
      online_count: snap.peers.filter((p) => p.online).length,
      api_enabled: d.api === true,
      snapshot_source: snap.source,
      // Stand-ins for what control_server.rs decides.
      control: d.controlUrl
        ? { known: true, custom: true, url: d.controlUrl, host: new URL(d.controlUrl).hostname }
        : { known: true, custom: false, url: 'https://controlplane.tailscale.com', host: 'controlplane.tailscale.com' },
      admin_console: d.controlUrl
        ? null
        : {
            machines: 'https://login.tailscale.com/admin/machines',
            acls: 'https://login.tailscale.com/admin/acls',
            dns: 'https://login.tailscale.com/admin/dns',
            keys: 'https://login.tailscale.com/admin/settings/keys'
          },
      live_view_blocked: d.controlUrl
        ? `Live view uses the Tailscale API (api.tailscale.com), which does not manage devices on your own control server (${new URL(d.controlUrl).hostname}). Switch to this account to see its devices; the app keeps a snapshot while it is connected.`
        : null
    };
  });

export const mockSnapshots = (): Record<string, AccountSnapshot> =>
  Object.fromEntries(accountDefs.map((d) => [keyOf(d), snapshotOf(d)]));

export const mockSetApi = (key: string, on: boolean) => {
  const d = accountDefs.find((x) => keyOf(x) === key);
  if (d) d.api = on;
  const st = (d ?? accountDefs[0]).build();
  const peers = Object.values(st.Peer ?? {});
  return { device_count: peers.length, online_count: peers.filter((p) => p.Online).length };
};
export const mockSwitch = (id: string) => {
  const target = accountDefs.find((d) => d.id === id);
  if (!target) return;
  // The account being left becomes a snapshot of "now"; the one entered becomes live.
  const leaving = accountDefs.find((d) => d.id === activeId);
  if (leaving) leaving.syncedAgo = 0;
  activeId = id;
  target.syncedAgo = 0;
};
export const mockRemove = (id: string) => {
  if (id !== activeId) accountDefs = accountDefs.filter((d) => d.id !== id);
};
export const mockLabel = (key: string, label: string) => {
  const d = accountDefs.find((x) => keyOf(x) === key);
  if (d) d.label = label.trim() || null;
};

export const mockPrefs = (): TailscalePrefs => ({
  RouteAll: false,
  ExitNodeID: '',
  ExitNodeAllowLANAccess: false,
  CorpDNS: true,
  RunSSH: false,
  RunWebClient: false,
  WantRunning: true,
  ShieldsUp: false,
  AdvertiseRoutes: null,
  Hostname: '',
  OperatorUser: 'alex',
  AutoUpdate: { Check: true, Apply: true }
});

export const mockNetcheck = (): NetcheckResult => ({
  UDP: true,
  IPv4: true,
  IPv6: false,
  MappingVariesByDestIP: false,
  Hairpinning: true,
  PreferredDERP: 1,
  RegionLatency: {
    '1': 18_400_000,
    '12': 41_900_000,
    '2': 71_000_000,
    '4': 96_300_000,
    '9': 38_200_000,
    '3': 231_000_000
  }
});

export const mockDerp: DerpRegion[] = [
  { id: 1, code: 'nyc', name: 'New York City' },
  { id: 2, code: 'sfo', name: 'San Francisco' },
  { id: 3, code: 'sin', name: 'Singapore' },
  { id: 4, code: 'fra', name: 'Frankfurt' },
  { id: 9, code: 'dfw', name: 'Dallas' },
  { id: 12, code: 'ord', name: 'Chicago' }
];

export const mockPing = (target: string): PingResult => ({
  raw: `pong from ${target} via 192.0.2.31:41641 in 4ms`,
  latency_ms: 4.2,
  path: 'direct',
  via: '192.0.2.31:41641'
});

// ---------------------------------------------------------------------------
// Dev-only stand-ins for what Rust computes (insights.rs, diagnostics.rs, settings.rs).
// Real builds never use these.
// ---------------------------------------------------------------------------

/** Stand-in for Tailscale SSH host keys, which the backend turns into `ssh_command` (never sent to the UI). */
const SSH_HOSTS = new Set(['nas', 'vps-frankfurt', 'build-server']);

const DAY = 86_400_000;
const daysUntilIso = (iso?: string) => (!iso || iso.startsWith('0001-') ? null : Math.floor((new Date(iso).getTime() - Date.now()) / DAY));

function insightsOf(status: TailscaleStatus): Insights {
  const peers: Insights['peers'] = {};
  const warnings: Warning[] = [];
  let online = 0;
  let direct = 0;
  let relayed = 0;
  let exits = 0;
  let exitInUse: string | null = null;
  const list = Object.values(status.Peer ?? {});
  for (const p of list) {
    const path: PathKind = p.Online !== true ? 'offline' : p.CurAddr ? 'direct' : p.Active && (p.Relay || p.PeerRelay) ? 'relay' : 'idle';
    const days = daysUntilIso(p.KeyExpiry);
    if (p.Online) online++;
    if (path === 'direct') direct++;
    if (path === 'relay') relayed++;
    if (p.ExitNodeOption) exits++;
    if (p.ExitNode) exitInUse = p.ID;
    if (!p.Expired && days !== null && days <= 14) {
      warnings.push({ kind: 'key_expiry', severity: days <= 1 ? 'danger' : 'warn', subject: p.HostName, message: days <= 0 ? 'key expires today. Re-authenticate it to stay connected.' : `key expires in ${days} day${days === 1 ? '' : 's'}. Re-authenticate it to stay connected.`, self_node: false, days });
    }
    peers[p.ID] = {
      path,
      key_days: days,
      key_state: p.Expired || (days !== null && days < 0) ? 'expired' : days === null ? 'unknown' : days === 0 ? 'today' : days <= 7 ? 'soon' : days <= 14 ? 'notice' : 'ok',
      subnet_router: (p.PrimaryRoutes?.length ?? 0) > 0,
      tagged: (p.Tags?.length ?? 0) > 0,
      ssh_command: SSH_HOSTS.has(p.HostName) ? `ssh ${p.DNSName.replace(/\.$/, '')}` : null
    };
  }
  const selfDays = daysUntilIso(status.Self?.KeyExpiry);
  for (const h of status.Health ?? []) warnings.push({ kind: 'health', severity: 'warn', subject: '', message: h, self_node: true, days: null });
  return { total: list.length, online, offline: list.length - online, direct, relayed, exit_nodes_available: exits, exit_node_in_use: exitInUse, self_key_days: selfDays, warnings, peers };
}

export const mockBundle = (): StatusBundle => {
  const status = mockStatus();
  return { status, insights: insightsOf(status), live: liveOf(status), updated_at: Date.now() };
};

/** A believable, repeatable traffic curve per device. */
let tick = 0;
function liveOf(status: TailscaleStatus): Throughput {
  tick++;
  const peers: Throughput['peers'] = {};
  const wave = (n: number, speed: number) => Math.max(0, Math.sin(tick / speed + n) + Math.sin(tick / (speed * 2.7) + n * 2) * 0.6 + 0.5);
  Object.values(status.Peer ?? {}).forEach((p, i) => {
    if (!p.Online || !p.Active) return;
    const size = Math.min(1, (p.RxBytes ?? 0) / 4e11) + 0.08;
    peers[p.ID] = { rx: wave(i, 3) * size * 9e6, tx: wave(i + 4, 5) * size * 2.6e6 };
  });
  const sum = (k: 'rx' | 'tx') => Object.values(peers).reduce((n, r) => n + r[k], 0);
  return { rx: sum('rx'), tx: sum('tx'), peers };
}

export const mockHistory = (): HistoryEntry[] => {
  const e = (id: number, minutes: number, kind: HistoryEntry['kind'], tone: HistoryEntry['tone'], text: string, host?: string): HistoryEntry => ({ id, at: now - minutes * 60_000, kind, tone, text, peer: host ? `n${host}CNTRL` : null });
  return [
    e(8, 2, 'path', 'ok', 'nas is now connected directly', 'nas'),
    e(7, 3, 'path', 'warn', 'nas fell back to a relay', 'nas'),
    e(6, 11, 'device', 'ok', 'iphone came online', 'iphone'),
    e(5, 48, 'exit', 'muted', 'Exit node turned off'),
    e(4, 95, 'exit', 'ok', 'Internet traffic now goes through vps-frankfurt', 'vps-frankfurt'),
    e(3, 130, 'device', 'muted', 'win-laptop went offline', 'win-laptop'),
    e(2, 190, 'connection', 'ok', 'Connected to your tailnet'),
    e(1, 191, 'connection', 'warn', 'Disconnected from your tailnet')
  ];
};

export const mockDiagnostics = (): Diagnostics => ({
  overall: 'ok',
  cli_path: '/usr/bin/tailscale',
  cli_version: '1.96.2',
  checks: [
    { id: 'cli', title: 'Tailscale command-line tool', state: 'ok', detail: 'Found at /usr/bin/tailscale (version 1.96.2).', fix: null, link: null },
    { id: 'version', title: 'Tailscale version', state: 'ok', detail: 'Recent enough for every feature.', fix: null, link: null },
    { id: 'daemon', title: 'Tailscale service', state: 'ok', detail: 'The background service is running and reachable.', fix: null, link: null },
    { id: 'login', title: 'Connection', state: 'ok', detail: 'Signed in and connected.', fix: null, link: null },
    { id: 'mcp', title: 'AI agent server', state: 'ok', detail: 'Listening on 127.0.0.1 (token required).', fix: null, link: null }
  ]
});

let settingsState: AppSettings = {
  launch_at_login: false,
  start_minimized: true,
  close_to_tray: false,
  notifications: { key_expiry: true, connection: true, exit_node: true, devices: false, app_update: true, files: true, starting: true },
  updates: { check_automatically: true }
};
export const mockSettings = (): AppSettingsView => ({ settings: settingsState, autostart_enabled: settingsState.launch_at_login });
export const mockSetSettings = (s: AppSettings): AppSettingsView => {
  settingsState = s;
  return mockSettings();
};

// ---- App updates (browser preview only). `?appupdate=` seeds a scenario for screenshots. ----
const NOTES = `Added a first-run setup check that explains what is missing.
Fixed the tray menu showing a stale account after switching.

- New: Taildrop receive from the tray
- Changed: device rows load faster on large tailnets`;

const INSTALLS: Record<string, InstallInfo> = {
  self: { kind: 'app_image', self_update: true, detail: 'Updates replace this AppImage file in place.' },
  package: {
    kind: 'linux_package',
    self_update: false,
    detail: 'This copy was installed from a .deb or .rpm package, so your package manager owns its files. Download the newer package from the release page and install it over this one.'
  }
};

function seed(): AppUpdateState {
  const scenario = typeof window === 'undefined' ? '' : (new URLSearchParams(window.location.search).get('appupdate') ?? 'available');
  const base: AppUpdateState = {
    current_version: '1.1.1',
    install: scenario === 'package' ? INSTALLS.package : INSTALLS.self,
    phase: { kind: 'available' },
    release: { version: '9.9.0', notes: NOTES, published: '2026-12-01T12:00:00+00:00', url: 'https://github.com/imyourboyroy/tailscale-manager/releases/tag/v9.9.0' },
    last_checked: Math.floor(Date.now() / 1000) - 300,
    skipped: false,
    just_updated: null,
    releases_url: 'https://github.com/imyourboyroy/tailscale-manager/releases'
  };
  const phases: Record<string, UpdatePhase> = {
    uptodate: { kind: 'up_to_date' },
    downloading: { kind: 'downloading', received: 12_400_000, total: 31_000_000, percent: 40 },
    ready: { kind: 'ready' },
    failed: { kind: 'failed', message: 'Could not reach GitHub. Check your internet connection and try again.' }
  };
  if (scenario in phases) base.phase = phases[scenario];
  if (scenario === 'uptodate') base.release = null;
  if (scenario === 'updated') {
    base.phase = { kind: 'up_to_date' };
    base.release = null;
    base.just_updated = '0.9.0';
  }
  return base;
}

let appUpdate = seed();
const appUpdateListeners = new Set<(s: AppUpdateState) => void>();
const pushAppUpdate = (patch: Partial<AppUpdateState>) => {
  appUpdate = { ...appUpdate, ...patch };
  for (const cb of appUpdateListeners) cb(appUpdate);
  return appUpdate;
};
const wait = (ms: number) => new Promise((r) => setTimeout(r, ms));

export const mockAppUpdate = (): AppUpdateState => appUpdate;
export const mockOnAppUpdate = (cb: (s: AppUpdateState) => void) => {
  appUpdateListeners.add(cb);
  return () => appUpdateListeners.delete(cb);
};
export const mockCheckAppUpdate = async () => {
  pushAppUpdate({ phase: { kind: 'checking' } });
  await wait(600);
  return pushAppUpdate({ phase: appUpdate.release ? { kind: 'available' } : { kind: 'up_to_date' }, last_checked: Math.floor(Date.now() / 1000) });
};
export const mockDownloadAppUpdate = async () => {
  const total = 31_000_000;
  for (let p = 0; p <= 100; p += 10) {
    pushAppUpdate({ phase: { kind: 'downloading', received: Math.floor((total * p) / 100), total, percent: p } });
    await wait(150);
  }
  return pushAppUpdate({ phase: { kind: 'ready' } });
};
export const mockInstallAppUpdate = async () => {
  pushAppUpdate({ phase: { kind: 'installing' } });
  await wait(900);
  pushAppUpdate({ phase: { kind: 'up_to_date' }, release: null, just_updated: appUpdate.current_version, current_version: appUpdate.release?.version ?? appUpdate.current_version });
};
export const mockSkipAppUpdate = (version: string) => pushAppUpdate({ skipped: appUpdate.release?.version === version });
export const mockDismissAppUpdateNotice = () => pushAppUpdate({ just_updated: null });

/** Browser-preview stand-in for the MCP server's `tools/list` (the desktop app asks Rust). */
export function mockMcpTools(): McpTool[] {
  const read = { readOnlyHint: true };
  const write = { readOnlyHint: false };
  return [
    { name: 'get_status', description: 'Get current Tailscale status, local IPs, active tailnet, and account details', annotations: read },
    { name: 'list_peers', description: 'List all devices in the Tailnet with online status, IPs, OS, and key expiry', annotations: read },
    { name: 'get_prefs', description: "Read this device's Tailscale settings. More detail in the desktop app.", annotations: read },
    { name: 'list_routes', description: 'Subnet routes and exit nodes from this device\'s point of view.', annotations: read },
    { name: 'whois', description: 'Which device and user owns a tailnet IP address.', inputSchema: { properties: { target: { type: 'string' } }, required: ['target'] }, annotations: read },
    { name: 'get_dns_status', description: "This device's DNS setup: MagicDNS, resolvers, split-DNS routes and search domains.", annotations: read },
    { name: 'dns_query', description: "Look up a name through Tailscale's DNS resolver. Read-only.", inputSchema: { properties: { name: { type: 'string' }, type: { type: 'string' } }, required: ['name'] }, annotations: read },
    { name: 'switch_account', description: 'WRITE: switch the active Tailscale account. Only one account is connected at a time.', inputSchema: { properties: { account: { type: 'string' } }, required: ['account'] }, annotations: write },
    { name: 'set_prefs', description: "WRITE: change this device's settings (routes, DNS, exit-node offer).", annotations: write },
    { name: 'get_serve_config', description: 'Structured list of what this device shares with Tailscale Serve.', annotations: read },
    { name: 'serve_proxy', description: 'WRITE: share a LOCAL service with the other devices on your tailnet (tailnet only; never public).', inputSchema: { properties: { target_port: { type: 'integer' } }, required: ['target_port'] }, annotations: write },
    { name: 'serve_remove', description: 'WRITE: stop sharing one entry from get_serve_config.', inputSchema: { properties: { mode: { type: 'string' }, port: { type: 'integer' } }, required: ['mode', 'port'] }, annotations: write },
    { name: 'list_admin_devices', description: 'Devices read through the Tailscale API with the admin credential: advertised versus approved subnet routes, tags, authorization. Needs "read" turned on for the account.', inputSchema: { properties: { account: { type: 'string' } } }, annotations: read },
    { name: 'get_policy', description: "The tailnet's policy file as text, plus its ETag. Needs \"read\" turned on for the account.", inputSchema: { properties: { account: { type: 'string' } } }, annotations: read },
    { name: 'validate_policy', description: 'Ask Tailscale whether a policy is valid, without changing anything.', inputSchema: { properties: { policy: { type: 'string' }, account: { type: 'string' } }, required: ['policy'] }, annotations: read },
    { name: 'get_metrics', description: 'Traffic counters since the Tailscale service started: bytes per path (direct or relayed) and dropped packets.', annotations: read },
    { name: 'list_drive_shares', description: 'Folders this device shares with the tailnet (Taildrive), or why it cannot share any.', annotations: read },
    { name: 'send_file', description: "WRITE: send one file from this computer to another device on the tailnet (Taildrop). Off until the person switches it on in the app.", inputSchema: { properties: { path: { type: 'string' }, target: { type: 'string' } }, required: ['path', 'target'] }, annotations: write },
    { name: 'approve_routes', description: 'WRITE: approve subnet routes or an exit-node offer that a device currently advertises. Anything it does not advertise is refused.', inputSchema: { properties: { device: { type: 'string' }, routes: { type: 'array' }, account: { type: 'string' } }, required: ['device', 'routes'] }, annotations: write },
    { name: 'propose_policy', description: 'WRITE: file a policy change as PENDING. It is NOT applied: a person approves it in the app window.', inputSchema: { properties: { policy: { type: 'string' }, note: { type: 'string' }, account: { type: 'string' } }, required: ['policy'] }, annotations: write }
  ];
}

// ---- Taildrop inbox and favourites (stand-ins for taildrop.rs and favorites.rs) ----
let inbox: WaitingFile[] = [
  { name: 'trip-photos.zip', size: 48_300_000 },
  { name: 'notes.txt', size: 1_200 }
];
export const mockWaitingFiles = (): WaitingFile[] => inbox;
export const mockReceiveFiles = (): string[] => {
  const names = inbox.map((f) => f.name);
  inbox = [];
  return names;
};

let favorites: string[] = ['nnasCNTRL'];
export const mockFavorites = (): string[] => favorites;
export const mockSetFavorite = (id: string, on: boolean): string[] => {
  favorites = favorites.filter((f) => f !== id);
  if (on) favorites.push(id);
  return favorites;
};

// ---- DNS tools and bug report (fictional stand-ins for dns.rs / bugreport.rs) ----
export const mockDnsStatus = (): DnsStatus => ({
  source: 'json',
  tailscale_dns: true,
  magic_dns: true,
  magic_dns_suffix: SUFFIX,
  self_dns_name: `workstation.${SUFFIX}`,
  resolvers: ['192.0.2.53', '2001:db8::53'],
  split_routes: [
    { domain: 'corp.example.com.', resolvers: ['198.51.100.7'] },
    { domain: 'ts.net.', resolvers: ['192.0.2.53', '2001:db8::53'] }
  ],
  fallback_resolvers: ['203.0.113.1'],
  search_domains: [SUFFIX, 'corp.example.com'],
  raw: '(browser preview)'
});

export const mockDnsQuery = (name: string, type: string | null): DnsQueryResult => {
  const known = name.replace(/\.$/, '').toLowerCase().endsWith(SUFFIX);
  const t = (type || 'A').toUpperCase();
  return {
    source: 'json',
    name,
    query_type: t,
    response_code: known ? 'Success' : 'NameError',
    ok: known,
    resolvers: ['192.0.2.53', '2001:db8::53'],
    answers: known && t === 'A' ? [{ name: `${name.replace(/\.$/, '')}.`, ttl: 5, record_type: 'A', body: '100.64.0.10' }] : [],
    raw: '(browser preview)'
  };
};

export const mockBugReport = (diagnose: boolean): BugReport => ({
  id: 'BUG-0000000000000000000000000000000000000000000000000000000000000000-20260101000000Z-00000000example',
  diagnose
});

// ----- Traffic, shared folders, certificates. The real rules live in metrics.rs, drive.rs and certs.rs. -----

export const mockClientMetrics = (): ClientMetrics => ({
  rx_bytes: 4_479_635_467,
  tx_bytes: 2_975_799_480,
  direct_percent: 96.4,
  paths: [
    { path: 'direct_ipv4', label: 'Direct (IPv4)', relayed: false, rx_bytes: 4_310_000_000, tx_bytes: 2_876_000_000, percent: 96.4 },
    { path: 'derp', label: 'Tailscale relay (DERP)', relayed: true, rx_bytes: 169_635_467, tx_bytes: 99_799_480, percent: 3.6 }
  ],
  dropped: [
    { direction: 'out', reason: 'multicast', packets: 87_524, harmless: true },
    { direction: 'out', reason: 'error', packets: 105, harmless: false }
  ],
  health_warnings: 0,
  advertised_routes: 0,
  approved_routes: 0
});

let driveShares: DriveShare[] = [
  { name: 'documents', path: '/home/alex/Documents', run_as: 'alex' },
  { name: 'photos', path: '/home/alex/Pictures', run_as: 'alex' }
];
// `?drive=off` in the preview's address shows the state before the tailnet policy allows shared folders.
const driveOff = () => new URLSearchParams(window.location.search).get('drive') === 'off';
const driveSnapshot = (notice: string | null = null): DriveView => ({
  availability: driveOff() ? 'not_allowed' : 'ready',
  shares: driveOff() ? [] : driveShares.map((s) => ({ ...s })),
  can_open: !driveOff(),
  address: 'http://100.100.100.100:8080',
  policy_example: '"nodeAttrs": [\n  {\n    "target": ["autogroup:member"],\n    "attr": ["drive:share", "drive:access"]\n  }\n],\n"grants": [\n  {\n    "src": ["autogroup:member"],\n    "dst": ["autogroup:self"],\n    "app": {\n      "tailscale.com/cap/drive": [{ "shares": ["*"], "access": "rw" }]\n    }\n  }\n]',
  notice
});
export const mockDriveGet = (): DriveView => driveSnapshot();
export const mockDriveShare = (name: string, path: string): DriveView => {
  const n = name.trim().toLowerCase();
  if (driveShares.some((s) => s.name === n)) throw `'${n}' is already shared. (browser preview)`;
  driveShares = [...driveShares, { name: n, path, run_as: 'alex' }].sort((a, b) => a.name.localeCompare(b.name));
  return driveSnapshot(`Sharing ${path} as '${n}'.`);
};
export const mockDriveRename = (oldName: string, newName: string): DriveView => {
  driveShares = driveShares.map((s) => (s.name === oldName ? { ...s, name: newName.trim().toLowerCase() } : s));
  return driveSnapshot(`'${oldName}' is now called '${newName}'.`);
};
export const mockDriveUnshare = (name: string): DriveView => {
  driveShares = driveShares.filter((s) => s.name !== name);
  return driveSnapshot(`Stopped sharing '${name}'.`);
};

export const mockCertGet = (): CertView => ({ domains: [`workstation.${SUFFIX}`], connected: true });
export const mockCertSave = (domain: string, folder: string): SavedCert => ({ cert_file: `${folder}/${domain}.crt`, key_file: `${folder}/${domain}.key` });

// ----- Sharing (Serve / Funnel): a small stateful stand-in. The real rules live in serve.rs. -----

const SERVE_HOST = `workstation.${SUFFIX}`;
const FUNNEL_PORTS = [443, 8443, 10000];

function serveEntry(mode: ServeMode, port: number, path: string | null, handler: ServeHandler, target: string, pub = false): ServeEntry {
  const web = mode === 'https' || mode === 'http';
  const defaultPort = mode === 'https' ? 443 : 80;
  const url = web ? `${mode}://${SERVE_HOST}${port === defaultPort ? '' : `:${port}`}${path ?? ''}` : `${SERVE_HOST}:${port}`;
  return { id: `${mode}:${port}:${path ?? ''}`, mode, port, path, host: SERVE_HOST, handler, target, url, public: pub, foreground: false, removable: true, funnel_blocked: null };
}

let serveEntries: ServeEntry[] = [
  serveEntry('https', 443, null, 'proxy', 'http://127.0.0.1:3000'),
  serveEntry('https', 443, '/docs', 'proxy', 'http://127.0.0.1:8000'),
  serveEntry('https', 8443, null, 'proxy', 'http://127.0.0.1:5173', true),
  serveEntry('tcp', 5432, null, 'tcp', '127.0.0.1:5432')
];

function serveSnapshot(notice?: string): ServeView {
  serveEntries = serveEntries.map((e) => ({
    ...e,
    funnel_blocked: e.mode !== 'https' || e.handler !== 'proxy' ? 'The app only switches Funnel for HTTPS shares of a local service.' : !e.public && !FUNNEL_PORTS.includes(e.port) ? 'Funnel only works on ports 443, 8443 and 10000.' : null
  }));
  return { entries: serveEntries.map((e) => ({ ...e })), services: [], public_count: serveEntries.filter((e) => e.public).length, cli_version: '1.106.4', funnel_ports: FUNNEL_PORTS, notice };
}

const sameEntry = (e: ServeEntry, r: ServeEntryRef) => e.mode === r.mode && e.port === r.port && (e.path ?? null) === (r.path ?? null);

export const mockServeGet = (): ServeView => serveSnapshot();
export const mockServeAdd = (req: ServeAddRequest): ServeView => {
  const mode = req.mode ?? 'https';
  const port = req.external_port ?? (mode === 'https' ? 443 : mode === 'http' ? 80 : req.target_port);
  const path = req.path && req.path !== '/' ? req.path : null;
  if (serveEntries.some((e) => e.port === port && e.public)) throw `Port ${port} is shared publicly with Funnel. (browser preview)`;
  const web = mode === 'https' || mode === 'http';
  const target = web ? `${req.target_scheme ?? 'http'}://${req.target_host ?? '127.0.0.1'}:${req.target_port}` : `${req.target_host ?? '127.0.0.1'}:${req.target_port}`;
  serveEntries = [...serveEntries.filter((e) => !sameEntry(e, { mode, port, path: web ? path : null })), serveEntry(mode, port, web ? path : null, web ? 'proxy' : 'tcp', target)].sort((a, b) => a.port - b.port || (a.path ?? '').localeCompare(b.path ?? ''));
  return serveSnapshot(`Sharing ${serveEntries.find((e) => e.port === port && (e.path ?? null) === (web ? path : null))?.url} on your tailnet.`);
};
export const mockServeRemove = (ref: ServeEntryRef): ServeView => {
  serveEntries = serveEntries.filter((e) => !sameEntry(e, ref));
  return serveSnapshot('Stopped sharing the entry.');
};
export const mockServeReset = (): ServeView => {
  serveEntries = [];
  return serveSnapshot('Stopped sharing everything.');
};
export const mockServeSetFunnel = (ref: ServeEntryRef, enable: boolean, confirmUrl: string | null): ServeView => {
  const entry = serveEntries.find((e) => sameEntry(e, ref));
  if (!entry) throw 'That share no longer exists. The list has been refreshed.';
  if (enable && confirmUrl !== entry.url) throw `Confirmation does not match the public address ${entry.url}. Nothing was changed.`;
  serveEntries = serveEntries.map((e) => (e.port === entry.port ? { ...e, public: enable } : e));
  return serveSnapshot(enable ? `${entry.url} is now public on the internet.` : `${entry.url} is now tailnet-only.`);
};

// ---- Admin layer stand-ins (fictional data; nothing here talks to Tailscale) ----

const adminOff: AdminSettings = { credential: false, read: false, approve_routes: false, propose_policy: false, devices: false };
const adminFlags: Record<string, AdminSettings> = {
  'acme-labs.org|alex@acme-labs.org': { credential: true, read: true, approve_routes: true, propose_policy: true, devices: false }
};
const mockPolicyText = `{
  // Everyone can reach everything: tighten before adding guests.
  "acls": [
    {"action": "accept", "src": ["*"], "dst": ["*:*"]}
  ]
}
`;
const mockProposedText = `{
  // Everyone can reach everything: tighten before adding guests.
  "acls": [
    {"action": "accept", "src": ["autogroup:member"], "dst": ["*:*"]},
    {"action": "accept", "src": ["tag:ci"], "dst": ["tag:server:22,443"]}
  ],
  "tagOwners": {"tag:ci": ["autogroup:admin"], "tag:server": ["autogroup:admin"]}
}
`;
let adminPending: Record<string, PendingPolicy | null> = {
  'acme-labs.org|alex@acme-labs.org': {
    id: 'a1b2c3d4e5f60718',
    account_key: 'acme-labs.org|alex@acme-labs.org',
    proposed_at: Date.now() - 12 * 60_000,
    note: 'Limit CI to SSH and HTTPS on tagged servers; members keep full access.',
    policy: mockProposedText,
    base_etag: '"9f3a"',
    stale: false,
    diff: {
      added: 6,
      removed: 1,
      lines: [
        { op: 'ctx', text: '{' },
        { op: 'ctx', text: '  // Everyone can reach everything: tighten before adding guests.' },
        { op: 'ctx', text: '  "acls": [' },
        { op: 'del', text: '    {"action": "accept", "src": ["*"], "dst": ["*:*"]}' },
        { op: 'add', text: '    {"action": "accept", "src": ["autogroup:member"], "dst": ["*:*"]},' },
        { op: 'add', text: '    {"action": "accept", "src": ["tag:ci"], "dst": ["tag:server:22,443"]}' },
        { op: 'ctx', text: '  ]' },
        { op: 'add', text: '  ,"tagOwners": {"tag:ci": ["autogroup:admin"], "tag:server": ["autogroup:admin"]}' },
        { op: 'ctx', text: '}' }
      ]
    }
  }
};

export const mockAdminScopes = (): ScopeRow[] => [
  { capability: 'read', scopes: ['devices:core:read', 'devices:routes:read', 'policy_file:read'] },
  { capability: 'approve_routes', scopes: ['devices:routes'] },
  { capability: 'propose_policy', scopes: ['policy_file:read', 'policy_file'] },
  { capability: 'devices', scopes: ['devices:core', 'auth_keys'] }
];
export const mockAdminSettings =(): Record<string, AdminSettings> => ({ ...adminFlags });
export const mockSetAdminCredential = (key: string): AdminCheck => {
  adminFlags[key] = { ...adminOff, credential: true };
  return mockAdminCheck();
};
export const mockRemoveAdminCredential = (key: string) => {
  delete adminFlags[key];
  adminPending[key] = null;
};
export const mockSetAdminCapabilities = (key: string, caps: Omit<AdminSettings, 'credential'>): AdminSettings => {
  const next: AdminSettings = { credential: true, ...caps };
  if (!next.read) Object.assign(next, { approve_routes: false, propose_policy: false, devices: false });
  adminFlags[key] = next;
  return next;
};
export const mockAdminCheck = (): AdminCheck => ({
  kind: 'oauth_client',
  device_count: 4,
  granted_scopes: ['devices:core:read', 'devices:routes', 'policy_file:read'],
  checks: [
    { capability: 'read', scope: 'devices:core:read', ok: true, message: 'works' },
    { capability: 'read', scope: 'devices:routes:read', ok: true, message: 'works' },
    { capability: 'read', scope: 'policy_file:read', ok: true, message: 'works' },
    { capability: 'approve_routes', scope: 'devices:routes', ok: true, message: "Listed in the OAuth client's scopes." },
    { capability: 'propose_policy', scope: 'policy_file', ok: false, message: "Not listed in the OAuth client's scopes." },
    { capability: 'devices', scope: 'devices:core', ok: false, message: "Not listed in the OAuth client's scopes." },
    { capability: 'devices', scope: 'auth_keys', ok: false, message: "Not listed in the OAuth client's scopes." }
  ]
});

let adminRoutes: Record<string, string[]> = { nROUTER: ['192.168.50.0/24'] };
export const mockAdminDevices = (key: string): AdminDevices => {
  const def = accountDefs.find((d) => keyOf(d) === key) ?? accountDefs[0];
  const peers = Object.values(def.build().Peer ?? {});
  const devices: AdminDevice[] = peers.map((p, i) => {
    const router = i === 0;
    const advertised = router ? ['192.168.50.0/24', '10.77.0.0/16', '0.0.0.0/0', '::/0'] : (p.PrimaryRoutes ?? []);
    const enabled = router ? (adminRoutes.nROUTER ?? []) : advertised;
    const pending = advertised.filter((r) => !enabled.includes(r));
    return {
      node_id: router ? 'nROUTER' : `nPEER${i}`,
      name: p.DNSName.replace(/\.$/, ''),
      hostname: p.HostName,
      addresses: p.TailscaleIPs ?? [],
      os: p.OS,
      user: def.account,
      tags: p.Tags ?? [],
      authorized: true,
      online: p.Online === true,
      key_expiry_disabled: false,
      key_expires: p.KeyExpiry ?? null,
      advertised_routes: advertised,
      enabled_routes: enabled,
      pending_routes: pending,
      exit_node: !advertised.includes('0.0.0.0/0') ? 'none' : pending.includes('0.0.0.0/0') ? 'pending' : 'approved'
    };
  });
  return { account: key, devices };
};
export const mockApproveRoutes = (key: string, device: string, routes: string[]): RouteApproval => {
  const dev = mockAdminDevices(key).devices.find((d) => d.node_id === device || d.name === device || d.hostname === device);
  if (!dev) throw new Error(`No device matches '${device}'.`);
  const bad = routes.filter((r) => !dev.advertised_routes.includes(r));
  if (bad.length) throw new Error(`Refused: ${bad.join(', ')} is not advertised by this device, and only advertised routes can be approved.`);
  if (dev.node_id === 'nROUTER') adminRoutes.nROUTER = [...new Set([...(adminRoutes.nROUTER ?? []), ...routes])];
  return {
    account: key,
    device: dev.name,
    approved_now: routes,
    already_approved: [],
    advertised_routes: dev.advertised_routes,
    enabled_routes: adminRoutes.nROUTER ?? [],
    message: 'Approved.'
  };
};
export const mockPolicy = (key: string): PolicyView => ({ account: key, etag: '"9f3a"', policy: mockPolicyText });
export const mockPending = (key: string): PendingPolicy | null => adminPending[key] ?? null;
export const mockPendingAccounts = (): string[] => Object.entries(adminPending).filter(([, v]) => v).map(([k]) => k);
export const mockRejectPending = (key: string) => {
  adminPending[key] = null;
};
export const mockApplyPending = (key: string): ApplyResult => {
  adminPending[key] = null;
  return { backup: '~/.local/share/com.imyourboyroy.tailscale-manager/policy-backups/preview.hujson', new_etag: '"a77c"' };
};

// ---- Operator permission (stand-in for operator.rs) ----
let operatorGranted = false;
export const mockOperatorStatus = (): OperatorStatus => ({ supported: true, user: 'alex', current: operatorGranted ? 'alex' : null, granted: operatorGranted });
export const mockGrantOperator = (): string => {
  if (operatorGranted) return 'alex already has operator permission; nothing was changed';
  operatorGranted = true;
  return 'Operator permission granted to alex';
};

// ---- Agent controls, activity and skill (browser preview stand-ins; the desktop app asks Rust) ----
let agentControls: AgentControls = { read_only: false, disabled_tools: [], opt_in_tools: ['send_file'], enabled_tools: [] };
let agentActivity: AgentActivityEntry[] = [
  { time_ms: Date.now() - 4 * 60_000, tool: 'get_status', write: false, outcome: 'ok', arg_names: [], note: '' },
  { time_ms: Date.now() - 3 * 60_000, tool: 'ping', write: false, outcome: 'ok', arg_names: ['target'], note: '' },
  { time_ms: Date.now() - 90_000, tool: 'set_prefs', write: true, outcome: 'error', arg_names: ['subnet_routes'], note: 'Invalid route: 192.168.1.5/24 has bits set; use 192.168.1.0/24' }
];
let skillStates: Record<AgentSkillStatus['target'], AgentSkillStatus['state']> = { claude: 'missing', agents: 'missing' };

export const mockAgentControls = (): AgentControls => ({ ...agentControls, disabled_tools: [...agentControls.disabled_tools], enabled_tools: [...agentControls.enabled_tools] });
export const mockSetAgentControls = (c: AgentControls): AgentControls => {
  agentControls = { ...agentControls, read_only: c.read_only, disabled_tools: [...c.disabled_tools], enabled_tools: [...c.enabled_tools] };
  return mockAgentControls();
};
export const mockAgentActivity = (): AgentActivityEntry[] => [...agentActivity].sort((a, b) => b.time_ms - a.time_ms);
export const mockClearAgentActivity = (): void => {
  agentActivity = [];
};
export const mockSkillStatus = (): AgentSkillStatus[] => [
  { target: 'claude', label: 'Claude Code', path: '~/.claude/skills/tailscale-manager-agent/SKILL.md', state: skillStates.claude },
  { target: 'agents', label: 'Other agents (~/.agents)', path: '~/.agents/skills/tailscale-manager-agent/SKILL.md', state: skillStates.agents }
];
export const mockInstallSkill = (target: AgentSkillStatus['target']): AgentSkillStatus[] => {
  skillStates[target] = 'current';
  return mockSkillStatus();
};
