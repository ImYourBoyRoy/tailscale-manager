// ./src/lib/types.ts
/*
 * TypeScript interfaces matching the Rust backend data structures (tailscale.rs).
 * Field names mirror `tailscale status --json` (PascalCase) for status data and
 * snake_case for options we send to the backend.
 */

export interface TailscaleUser {
  ID: number;
  LoginName: string;
  DisplayName: string;
  ProfilePicURL?: string;
}

export interface TailnetInfo {
  Name: string;
  MagicDNSSuffix: string;
  MagicDNSEnabled: boolean;
  StableID?: string;
}

export interface PeerLocation {
  Country?: string;
  CountryCode?: string;
  City?: string;
  CityCode?: string;
  Priority?: number;
}

export interface TailscalePeer {
  ID: string;
  NodeID?: number | string;
  PublicKey: string;
  HostName: string;
  DNSName: string;
  OS: string;
  UserID?: number;
  TailscaleIPs?: string[];
  AllowedIPs?: string[];
  Tags?: string[];
  PrimaryRoutes?: string[];
  Addrs?: string[];
  CurAddr?: string;
  Relay?: string;
  PeerRelay?: string;
  RxBytes?: number;
  TxBytes?: number;
  Created?: string;
  LastWrite?: string;
  LastSeen?: string;
  LastHandshake?: string;
  PeerAPIURL?: string[];
  TaildropTarget?: number;
  NoFileSharingReason?: string;
  InNetworkMap?: boolean;
  InMagicSock?: boolean;
  InEngine?: boolean;
  Location?: PeerLocation;
  Online?: boolean;
  ExitNode?: boolean;
  ExitNodeOption?: boolean;
  Active?: boolean;
  Expired?: boolean;
  KeyExpiry?: string;
}

export interface TailscaleStatus {
  Version?: string;
  TUN?: boolean;
  BackendState: string;
  HaveNodeKey?: boolean;
  AuthURL?: string;
  TailscaleIPs?: string[];
  Self?: TailscalePeer;
  Health?: string[];
  MagicDNSSuffix?: string;
  CurrentTailnet?: TailnetInfo;
  CertDomains?: string[];
  Peer?: Record<string, TailscalePeer>;
  User?: Record<string, TailscaleUser>;
  ClientVersion?: unknown;
}

export interface NetcheckResult {
  UDP?: boolean;
  IPv4?: boolean;
  IPv6?: boolean;
  MappingVariesByDestIP?: boolean;
  Hairpinning?: boolean;
  PreferredDERP?: number;
  DERPLatency?: Record<string, unknown>;
  RegionLatency?: Record<string, unknown>;
  GlobalConfig?: unknown;
}

export interface DerpRegion {
  id: number;
  code: string;
  name: string;
}

export interface TailscalePrefs {
  RouteAll?: boolean;
  ExitNodeID?: string;
  ExitNodeIP?: string;
  ExitNodeAllowLANAccess?: boolean;
  CorpDNS?: boolean;
  RunSSH?: boolean;
  RunWebClient?: boolean;
  WantRunning?: boolean;
  LoggedOut?: boolean;
  ShieldsUp?: boolean;
  AdvertiseRoutes?: string[] | null;
  Hostname?: string;
  OperatorUser?: string;
  AutoUpdate?: { Check?: boolean; Apply?: boolean };
}

/** Options for `tailscale up` (connect). */
export interface TailscaleUpOptions {
  accept_dns?: boolean;
  accept_routes?: boolean;
  advertise_routes?: string;
  advertise_exit_node?: boolean;
  exit_node?: string;
  exit_node_allow_lan_access?: boolean;
  shields_up?: boolean;
  ssh?: boolean;
  operator?: string;
  auth_key?: string;
  force_reauth?: boolean;
  reset?: boolean;
}

/** Options for `tailscale set` (live preference changes). Only provided keys are touched. */
export interface TailscaleSetOptions {
  accept_dns?: boolean;
  accept_routes?: boolean;
  advertise_routes?: string;
  advertise_exit_node?: boolean;
  exit_node?: string;
  exit_node_allow_lan_access?: boolean;
  shields_up?: boolean;
  ssh?: boolean;
  webclient?: boolean;
  auto_update?: boolean;
  hostname?: string;
}

export interface PingResult {
  raw: string;
  latency_ms?: number | null;
  path?: 'direct' | 'relay' | null;
  via?: string | null;
}

export interface UpdateCheckResult {
  is_installed: boolean;
  installed_version: string;
  candidate_version: string;
  update_available: boolean;
}

// ---- Updates of this app (app_update.rs): Rust decides, the UI only shows the state ----
export type InstallKind = 'app_image' | 'mac_app' | 'windows_install' | 'linux_package' | 'mac_transient' | 'development' | 'other';

export interface InstallInfo {
  kind: InstallKind;
  /** The app can replace itself in this install. */
  self_update: boolean;
  /** Plain-language explanation of how updates work for this install. */
  detail: string;
}

export type UpdatePhase =
  | { kind: 'idle' }
  | { kind: 'checking' }
  | { kind: 'up_to_date' }
  | { kind: 'available' }
  | { kind: 'downloading'; received: number; total: number | null; percent: number | null }
  | { kind: 'ready' }
  | { kind: 'installing' }
  | { kind: 'failed'; message: string };

export interface ReleaseInfo {
  version: string;
  /** Plain text, already cleaned by the backend. */
  notes: string;
  published: string | null;
  url: string;
}

export interface AppUpdateState {
  current_version: string;
  install: InstallInfo;
  phase: UpdatePhase;
  release: ReleaseInfo | null;
  last_checked: number | null;
  skipped: boolean;
  /** Set for one session after an update: the version the app came from. */
  just_updated: string | null;
  releases_url: string;
}

/** A tool as listed by the MCP server (`tools/list`); Rust owns this list. */
export interface McpTool {
  name: string;
  description: string;
  inputSchema?: { properties?: Record<string, { type?: string }>; required?: string[] };
  annotations?: { readOnlyHint?: boolean };
}

export interface McpInfo {
  endpoint: string;
  port: number;
  token: string;
  listening: boolean;
  error: string | null;
}

// ---- Derived by Rust (insights.rs): the UI renders these, it never re-derives them ----
export type PathKind = 'direct' | 'relay' | 'idle' | 'offline';
export type KeyState = 'ok' | 'notice' | 'soon' | 'today' | 'expired' | 'unknown';
export type Severity = 'info' | 'warn' | 'danger';

export interface Warning {
  kind: 'health' | 'key_expiry' | 'needs_login' | 'machine_auth';
  severity: Severity;
  /** Device name for key-expiry warnings, otherwise empty. */
  subject: string;
  message: string;
  self_node: boolean;
  days: number | null;
}

export interface PeerInsight {
  path: PathKind;
  key_days: number | null;
  key_state: KeyState;
}

export interface Insights {
  total: number;
  online: number;
  offline: number;
  direct: number;
  relayed: number;
  exit_nodes_available: number;
  /** ID of the peer used as exit node. */
  exit_node_in_use: string | null;
  self_key_days: number | null;
  warnings: Warning[];
  /** Keyed by the peer's ID. */
  peers: Record<string, PeerInsight>;
}

/** What the backend monitor publishes: raw status plus derived insights. */
export interface StatusBundle {
  status: TailscaleStatus;
  insights: Insights;
  updated_at: number;
}

// ---- Setup check (diagnostics.rs) ----
export type CheckState = 'ok' | 'info' | 'warn' | 'fail';

export interface Check {
  id: string;
  title: string;
  state: CheckState;
  detail: string;
  fix: string | null;
  link: string | null;
}

export interface Diagnostics {
  checks: Check[];
  overall: CheckState;
  cli_path: string;
  cli_version: string | null;
}

// ---- App settings (settings.rs) ----
export interface NotificationPrefs {
  key_expiry: boolean;
  connection: boolean;
  exit_node: boolean;
  devices: boolean;
  app_update: boolean;
}

export interface UpdatePrefs {
  check_automatically: boolean;
}

export interface AppSettings {
  launch_at_login: boolean;
  start_minimized: boolean;
  close_to_tray: boolean;
  notifications: NotificationPrefs;
  updates: UpdatePrefs;
}

export interface AppSettingsView {
  settings: AppSettings;
  autostart_enabled: boolean;
}

/** One account signed in on this device (`tailscale switch --list`) plus local label and snapshot summary. */
export interface AccountView {
  /** Stable key: "<tailnet>|<login>". */
  key: string;
  id: string;
  nickname: string;
  tailnet: string;
  account: string;
  selected: boolean;
  label: string | null;
  synced_at: number | null;
  device_count: number;
  online_count: number;
  /** A control-plane API credential is stored (in the OS keychain) for a live device list. */
  api_enabled: boolean;
  /** Where the stored snapshot came from. */
  snapshot_source: 'local' | 'api' | null;
}

export interface SnapshotPeer {
  host_name: string;
  dns_name: string;
  os: string;
  tailscale_ips: string[];
  tags: string[];
  primary_routes: string[];
  online: boolean;
  exit_node_option: boolean;
  expired: boolean;
  key_expiry: string | null;
  last_seen: string | null;
}

/** Devices of an account as last seen while it was the active one. */
export interface AccountSnapshot {
  /** "local" = captured while connected; "api" = read live through the Tailscale API. */
  source: 'local' | 'api';
  taken_at: number;
  tailnet: string;
  account: string;
  self_name: string;
  self_ips: string[];
  peers: SnapshotPeer[];
}

export interface ApiCredentialInput {
  kind: 'api_key' | 'oauth';
  /** The API access token, or the OAuth client secret. Sent to Rust once; never stored by the web layer. */
  secret: string;
  client_id?: string;
}

export interface ApiCheck {
  device_count: number;
  online_count: number;
}

export interface LiveRefresh {
  key: string;
  ok: boolean;
  error: string | null;
  devices: number;
}

export type LogLevel = 'Debug' | 'Info' | 'Query' | 'Warn' | 'Error';

export interface LogEntry {
  id: string;
  timestamp: string;
  level: LogLevel;
  source: string;
  message: string;
  details?: string;
}

// ---- Admin layer (managing a tailnet through the Tailscale API; see src-tauri/src/admin.rs) ----

/** Per-account admin flags. Flags only: the credential itself is in the OS keychain. */
export interface AdminSettings {
  credential: boolean;
  read: boolean;
  approve_routes: boolean;
  propose_policy: boolean;
  devices: boolean;
}

export type AdminCapability = 'read' | 'approve_routes' | 'propose_policy' | 'devices';

/** The OAuth scopes a capability needs, as listed by Rust. */
export interface ScopeRow {
  capability: AdminCapability;
  scopes: string[];
}

export interface ScopeCheck {
  capability: string;
  scope: string;
  /** true = works, false = does not, null = cannot be tested without making a change. */
  ok: boolean | null;
  message: string;
}

export interface AdminCheck {
  kind: 'api_key' | 'oauth_client';
  device_count: number | null;
  granted_scopes: string[] | null;
  checks: ScopeCheck[];
}

export interface AdminDevice {
  node_id: string;
  name: string;
  hostname: string;
  addresses: string[];
  os: string;
  user: string;
  tags: string[];
  authorized: boolean;
  online: boolean;
  key_expiry_disabled: boolean;
  key_expires: string | null;
  advertised_routes: string[];
  enabled_routes: string[];
  pending_routes: string[];
  exit_node: 'none' | 'pending' | 'approved';
}

export interface AdminDevices {
  account: string;
  devices: AdminDevice[];
}

export interface RouteApproval {
  account: string;
  device: string;
  approved_now: string[];
  already_approved: string[];
  advertised_routes: string[];
  enabled_routes: string[];
  message: string;
}

export interface PolicyView {
  account: string;
  etag: string;
  policy: string;
}

export interface PolicyValidationView {
  account: string;
  valid: boolean;
  problems: string[];
}

export interface DiffLine {
  op: 'add' | 'del' | 'ctx' | 'gap';
  text: string;
}

export interface PolicyDiff {
  lines: DiffLine[];
  added: number;
  removed: number;
}

export interface PendingPolicy {
  id: string;
  account_key: string;
  proposed_at: number;
  note: string;
  policy: string;
  base_etag: string;
  diff: PolicyDiff;
  /** true = the policy changed since the proposal; null = could not be checked. */
  stale: boolean | null;
}

export interface ApplyResult {
  backup: string;
  new_etag: string | null;
}

export interface AuthKeyRequest {
  expiry_days: number;
  reusable: boolean;
  ephemeral: boolean;
  preauthorized: boolean;
  tags: string[];
  description: string;
}

/** Shown once, never stored by the web layer. */
export interface AuthKeyCreated {
  key: string;
  id: string;
  expires: string | null;
}
