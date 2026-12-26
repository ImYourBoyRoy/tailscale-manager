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
  /** The control server of the connected account. */
  ControlURL?: string;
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
  /** Who manages the installed client ("APT", "Homebrew", ...). */
  manager: string;
  /** The app can run the upgrade itself; otherwise `advice` says what to do. */
  can_upgrade: boolean;
  advice: string | null;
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

/** What the person lets agents do (enforced in Rust). */
export interface AgentControls {
  read_only: boolean;
  disabled_tools: string[];
  /** Tools that are off until switched on, and which of them are on. */
  opt_in_tools: string[];
  enabled_tools: string[];
}

export interface AgentActivityEntry {
  time_ms: number;
  tool: string;
  write: boolean;
  outcome: 'ok' | 'error' | 'blocked' | 'altered';
  arg_names: string[];
  note: string;
}

export type SkillState = 'missing' | 'current' | 'different';

export interface AgentSkillStatus {
  target: 'claude' | 'agents';
  label: string;
  path: string;
  state: SkillState;
}

export interface McpInfo {
  endpoint: string;
  port: number;
  token: string;
  listening: boolean;
  error: string | null;
  /** Full path that starts this copy of the app (for `--mcp-stdio`). */
  program: string;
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
  /** Routes a subnet for the tailnet (non-empty primary routes). */
  subnet_router: boolean;
  /** Owned by ACL tags. */
  tagged: boolean;
  /** `ssh <host>` when the device runs Tailscale SSH (built by the backend; the UI only copies it). */
  ssh_command: string | null;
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

/** Bytes per second (live.rs). */
export interface Rate {
  rx: number;
  tx: number;
}
export interface Throughput extends Rate {
  /** Keyed by the peer's ID; idle devices are left out. */
  peers: Record<string, Rate>;
}

/** Something that happened on the tailnet since the app started (live.rs). Never stored on disk. */
export interface HistoryEntry {
  id: number;
  at: number;
  kind: 'connection' | 'device' | 'path' | 'exit' | 'account';
  tone: 'ok' | 'warn' | 'muted';
  text: string;
  peer: string | null;
}

/** What the backend monitor publishes: raw status plus derived insights. */
export interface StatusBundle {
  status: TailscaleStatus;
  insights: Insights;
  /** Traffic right now, measured by the backend between two readings. */
  live: Throughput;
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
  files: boolean;
  starting: boolean;
}

/** A file waiting in the Taildrop inbox (names and sizes only; nothing is received until the user asks). */
export interface WaitingFile {
  name: string;
  size: number;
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
  /** Which control server this account signs in to. */
  control: ControlServer;
  /** Admin-console shortcuts; null for a custom control server. */
  admin_console: AdminConsole | null;
  /** Why the Tailscale API live view does not apply (custom control server); null when it does. */
  live_view_blocked: string | null;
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

// ---- Operator permission (operator.rs): Linux only, lets this user control Tailscale without a password prompt ----
export interface OperatorStatus {
  supported: boolean;
  user: string;
  current: string | null;
  granted: boolean;
}

// ---- Control server (control_server.rs): Tailscale's own service or a custom one such as Headscale ----
export interface ControlServer {
  /** False when it could not be determined yet. */
  known: boolean;
  /** A server other than Tailscale's own service. */
  custom: boolean;
  url: string;
  host: string;
}

/** Tailscale admin-console shortcuts, decided in Rust (absent for a custom control server). */
export interface AdminConsole {
  machines: string;
  acls: string;
  dns: string;
  keys: string;
}

// ---- DNS tools (dns.rs) ----
export interface DnsSplitRoute {
  domain: string;
  resolvers: string[];
}

export interface DnsStatus {
  /** "json" or "text" when understood; "raw" when only `raw` is meaningful. */
  source: 'json' | 'text' | 'raw';
  tailscale_dns: boolean | null;
  magic_dns: boolean | null;
  magic_dns_suffix: string | null;
  self_dns_name: string | null;
  resolvers: string[];
  split_routes: DnsSplitRoute[];
  fallback_resolvers: string[];
  search_domains: string[];
  raw: string;
}

export interface DnsAnswer {
  name: string;
  ttl: number | null;
  record_type: string;
  body: string;
}

export interface DnsQueryResult {
  source: 'json' | 'text' | 'raw';
  name: string;
  query_type: string;
  response_code: string;
  ok: boolean;
  resolvers: string[];
  answers: DnsAnswer[];
  raw: string;
}

// ---- Bug report (bugreport.rs) ----
export interface BugReport {
  id: string;
  diagnose: boolean;
}

// ----- Sharing (Tailscale Serve / Funnel); mirrors serve.rs -----

export type ServeMode = 'https' | 'http' | 'tcp' | 'tls-terminated-tcp';
export type ServeHandler = 'proxy' | 'file' | 'text' | 'redirect' | 'tcp';
export type BackendScheme = 'http' | 'https' | 'https+insecure';

export interface ServeEntry {
  id: string;
  mode: ServeMode;
  /** Port on the tailnet side. */
  port: number;
  path: string | null;
  host: string;
  handler: ServeHandler;
  /** What it points at (proxy URL, file path, text or host:port). */
  target: string;
  /** Where tailnet users reach it. */
  url: string;
  /** Exposed to the whole internet with Funnel. */
  public: boolean;
  /** Belongs to a running foreground `tailscale serve` session. */
  foreground: boolean;
  removable: boolean;
  /** Why the app cannot switch Funnel for this entry (null: it can). */
  funnel_blocked: string | null;
}

export interface ServeView {
  entries: ServeEntry[];
  services: string[];
  public_count: number;
  cli_version: string;
  funnel_ports: number[];
  /** What the last operation did, for a toast. */
  notice?: string;
}

/** A request to share a local service on the tailnet. Validated in Rust. */
export interface ServeAddRequest {
  mode?: ServeMode;
  target_port: number;
  target_host?: string;
  target_scheme?: BackendScheme;
  external_port?: number;
  path?: string;
}

/** Identifies an existing entry (taken from the list). */
export interface ServeEntryRef {
  mode: ServeMode;
  port: number;
  path: string | null;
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
  /** The policy was applied, but tidying up afterwards failed. */
  warning?: string;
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

// ----- Traffic, shared folders and certificates (metrics.rs, drive.rs, certs.rs) -----

export interface ClientMetrics {
  rx_bytes: number;
  tx_bytes: number;
  direct_percent: number | null;
  paths: { path: string; label: string; relayed: boolean; rx_bytes: number; tx_bytes: number; percent: number }[];
  dropped: { direction: 'in' | 'out'; reason: string; packets: number; harmless: boolean }[];
  health_warnings: number;
  advertised_routes: number;
  approved_routes: number;
}

export interface DriveShare {
  name: string;
  path: string;
  run_as: string | null;
}

export interface DriveView {
  availability: 'ready' | 'not_allowed' | 'in_tailscale_app' | 'too_old' | 'not_connected';
  shares: DriveShare[];
  can_open: boolean;
  address: string;
  policy_example: string;
  notice: string | null;
}

export interface CertView {
  domains: string[];
  connected: boolean;
}

export interface SavedCert {
  cert_file: string;
  key_file: string;
}
