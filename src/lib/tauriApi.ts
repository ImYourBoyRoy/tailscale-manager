// ./src/lib/tauriApi.ts
/*
 * Tauri IPC wrapper. Inside the desktop app every call goes to a Rust command; in a plain
 * browser (npm run dev) a fictional tailnet from mock.ts is served so the UI can be developed
 * and screenshotted without Tailscale.
 */

import { invoke } from '@tauri-apps/api/core';
import { listen, type UnlistenFn } from '@tauri-apps/api/event';
import { platform } from './platform';
import type {
  CertView,
  ClientMetrics,
  DriveView,
  SavedCert,
  AccountSnapshot,
  AgentActivityEntry,
  AgentControls,
  AgentSkillStatus,
  AdminCheck,
  AdminDevices,
  AdminSettings,
  ApplyResult,
  AuthKeyCreated,
  AuthKeyRequest,
  PendingPolicy,
  PolicyValidationView,
  PolicyView,
  RouteApproval,
  ScopeRow,
  ApiCheck,
  AppUpdateState,
  ApiCredentialInput,
  BugReport,
  DnsQueryResult,
  DnsStatus,
  LiveRefresh,
  AppSettings,
  AppSettingsView,
  Diagnostics,
  StatusBundle,
  AccountView,
  DerpRegion,
  HistoryEntry,
  LogEntry,
  McpInfo,
  McpTool,
  NetcheckResult,
  PingResult,
  ServeAddRequest,
  ServeEntryRef,
  ServeView,
  TailscaleSetOptions,
  TailscalePrefs,
  TailscaleStatus,
  TailscaleUpOptions,
  UpdateCheckResult,
  WaitingFile,
  OperatorStatus
} from './types';

export const isTauri = (): boolean =>
  typeof window !== 'undefined' && '__TAURI_INTERNALS__' in window;

const mock = () => import('./mock');

/** Normalises Tauri's string errors / Error objects into a message. */
export function errorMessage(e: unknown): string {
  if (typeof e === 'string') return e;
  if (e instanceof Error) return e.message;
  try {
    return JSON.stringify(e);
  } catch {
    return String(e);
  }
}

/** The latest status the backend monitor has (fetching once when nothing is cached yet). */
export async function fetchStatusBundle(): Promise<StatusBundle> {
  if (isTauri()) return invoke<StatusBundle>('get_status_bundle');
  return (await mock()).mockBundle();
}

/** Forces a fresh read now (after an action) and returns it. */
export async function refreshStatusBundle(): Promise<StatusBundle> {
  if (isTauri()) return invoke<StatusBundle>('refresh_status');
  return (await mock()).mockBundle();
}

/** Pushed by the backend monitor whenever it reads a new status. */
export async function onStatusUpdate(cb: (b: StatusBundle) => void): Promise<UnlistenFn | null> {
  if (!isTauri()) return null;
  return listen<StatusBundle>('status-update', (e) => cb(e.payload));
}

export async function onStatusError(cb: (message: string) => void): Promise<UnlistenFn | null> {
  if (!isTauri()) return null;
  return listen<string>('status-error', (e) => cb(e.payload));
}

export async function runDiagnostics(): Promise<Diagnostics> {
  if (isTauri()) return invoke<Diagnostics>('run_diagnostics');
  return (await mock()).mockDiagnostics();
}

export async function getAppSettings(): Promise<AppSettingsView> {
  if (isTauri()) return invoke<AppSettingsView>('get_app_settings');
  return (await mock()).mockSettings();
}

export async function setAppSettings(settings: AppSettings): Promise<AppSettingsView> {
  if (isTauri()) return invoke<AppSettingsView>('set_app_settings', { settings });
  return (await mock()).mockSetSettings(settings);
}

export async function testNotification(): Promise<void> {
  if (isTauri()) await invoke('test_notification');
}

/** Moves files waiting in the Taildrop inbox to Downloads; returns their names. */
export async function receiveFiles(): Promise<string[]> {
  if (isTauri()) return invoke<string[]>('receive_files');
  return (await mock()).mockReceiveFiles();
}

/** Files waiting in the Taildrop inbox, as last read by the backend monitor. */
export async function getWaitingFiles(): Promise<WaitingFile[]> {
  if (isTauri()) return invoke<WaitingFile[]>('get_waiting_files');
  return (await mock()).mockWaitingFiles();
}

/** Pushed by the backend whenever the Taildrop inbox listing changes. */
export async function onFilesWaiting(cb: (files: WaitingFile[]) => void): Promise<UnlistenFn | null> {
  if (!isTauri()) return null;
  return listen<WaitingFile[]>('files-waiting', (e) => cb(e.payload));
}

/** Stable IDs of the devices the user starred (stored by the backend). */
export async function getFavorites(): Promise<string[]> {
  if (isTauri()) return invoke<string[]>('get_favorites');
  return (await mock()).mockFavorites();
}

/** Stars or unstars a device by stable node ID; returns the new list. */
export async function setFavorite(id: string, favorite: boolean): Promise<string[]> {
  if (isTauri()) return invoke<string[]>('set_favorite', { id, favorite });
  return (await mock()).mockSetFavorite(id, favorite);
}

/** Tailscale's suggested exit node, if it has one. */
export async function suggestExitNode(): Promise<string | null> {
  if (isTauri()) return invoke<string | null>('suggest_exit_node');
  return 'nas.tail-example.ts.net';
}

export async function fetchPrefs(): Promise<TailscalePrefs> {
  if (isTauri()) return invoke<TailscalePrefs>('get_prefs');
  return (await mock()).mockPrefs();
}

export async function fetchNetcheck(): Promise<NetcheckResult> {
  if (isTauri()) return invoke<NetcheckResult>('get_netcheck');
  return (await mock()).mockNetcheck();
}

export async function fetchDerpRegions(): Promise<DerpRegion[]> {
  if (isTauri()) return invoke<DerpRegion[]>('get_derp_regions');
  return (await mock()).mockDerp;
}

export async function tailscaleUp(opts: TailscaleUpOptions): Promise<string> {
  if (isTauri()) return invoke<string>('tailscale_up', { opts });
  return 'ok (browser preview)';
}

/** Connects when off, disconnects when on: the decision is made in Rust (same as the tray item). */
export async function toggleConnection(): Promise<void> {
  if (isTauri()) await invoke('toggle_connection_cmd');
}

export async function tailscaleSet(opts: TailscaleSetOptions): Promise<string> {
  if (isTauri()) return invoke<string>('tailscale_set', { opts });
  return 'ok (browser preview)';
}

export async function tailscaleDown(): Promise<string> {
  if (isTauri()) return invoke<string>('tailscale_down');
  return 'ok (browser preview)';
}

export async function tailscaleLogout(): Promise<string> {
  if (isTauri()) return invoke<string>('tailscale_logout');
  return 'ok (browser preview)';
}

export async function generateAuthUrl(): Promise<string> {
  if (isTauri()) return invoke<string>('generate_auth_url');
  return 'https://login.tailscale.com/a/example';
}

export async function grantOperator(): Promise<string> {
  if (isTauri()) return invoke<string>('grant_operator');
  return (await mock()).mockGrantOperator();
}

export async function fetchOperatorStatus(): Promise<OperatorStatus> {
  if (isTauri()) return invoke<OperatorStatus>('get_operator_status');
  return (await mock()).mockOperatorStatus();
}

export async function listAccounts(): Promise<AccountView[]> {
  if (isTauri()) return invoke<AccountView[]>('list_accounts');
  return (await mock()).mockAccounts();
}

export async function getAccountSnapshots(): Promise<Record<string, AccountSnapshot>> {
  if (isTauri()) return invoke<Record<string, AccountSnapshot>>('get_account_snapshots');
  return (await mock()).mockSnapshots();
}

export async function switchAccount(id: string): Promise<string> {
  if (isTauri()) return invoke<string>('switch_account', { id });
  (await mock()).mockSwitch(id);
  return 'switched (browser preview)';
}

/**
 * Starts a browser sign-in for another account while keeping the current one signed in. Returns the
 * sign-in URL. `loginServer` is an optional custom control server (Headscale and similar); Rust validates it.
 */
export async function addAccount(loginServer?: string): Promise<string> {
  const server = loginServer?.trim() || null;
  if (isTauri()) return invoke<string>('add_account', { loginServer: server });
  if (server && !/^https:\/\/[a-z0-9.-]+(:\d+)?\/?$/i.test(server)) throw 'Browser preview: enter an https:// address such as https://headscale.example.com';
  return server ? `${server.replace(/\/$/, '')}/register/mkey_example` : 'https://login.tailscale.com/a/example';
}

export async function cancelLogin(): Promise<void> {
  if (isTauri()) await invoke('cancel_login');
}

export async function removeAccount(id: string): Promise<string> {
  if (isTauri()) return invoke<string>('remove_account', { id });
  (await mock()).mockRemove(id);
  return 'removed (browser preview)';
}

export async function setAccountLabel(key: string, label: string): Promise<void> {
  if (isTauri()) return invoke<void>('set_account_label', { key, label });
  (await mock()).mockLabel(key, label);
}

/** Validates and stores an API credential for an account (keychain), enabling its live device list. */
export async function setAccountApi(key: string, input: ApiCredentialInput): Promise<ApiCheck> {
  if (isTauri()) return invoke<ApiCheck>('set_account_api', { key, input });
  return (await mock()).mockSetApi(key, true);
}

export async function removeAccountApi(key: string): Promise<void> {
  if (isTauri()) return invoke<void>('remove_account_api', { key });
  await (await mock()).mockSetApi(key, false);
}

/** Re-reads, through the API, the devices of non-connected accounts that have a credential. */
export async function refreshLiveAccounts(): Promise<LiveRefresh[]> {
  if (isTauri()) return invoke<LiveRefresh[]>('refresh_live_accounts');
  return [];
}

export async function getLockStatus(): Promise<string> {
  if (isTauri()) return invoke<string>('get_lock_status');
  return 'Tailnet Lock is not enabled. (browser preview)';
}

export async function getServeStatus(): Promise<string> {
  if (isTauri()) return invoke<string>('get_serve_status');
  return '{}\n(browser preview)';
}

export async function getFunnelStatus(): Promise<string> {
  if (isTauri()) return invoke<string>('get_funnel_status');
  return '{}\n(browser preview)';
}

export async function sendFile(target: string, filePath: string): Promise<string> {
  if (isTauri()) return invoke<string>('send_file', { target, filePath });
  return 'sent (browser preview)';
}

export async function pingPeer(target: string): Promise<PingResult> {
  if (isTauri()) return invoke<PingResult>('ping_peer', { target });
  return (await mock()).mockPing(target);
}

export async function checkUpdate(): Promise<UpdateCheckResult> {
  if (isTauri()) return invoke<UpdateCheckResult>('check_update');
  return {
    is_installed: true,
    installed_version: '1.96.2',
    candidate_version: '1.96.2',
    update_available: false,
    manager: 'APT',
    can_upgrade: true,
    advice: null
  };
}

export async function upgradeTailscale(): Promise<string> {
  if (isTauri()) return invoke<string>('upgrade_tailscale');
  return 'upgraded (browser preview)';
}

// ---- Updates of this app. The backend owns the whole flow and publishes `app-update` events. ----
export async function getAppUpdate(): Promise<AppUpdateState> {
  if (isTauri()) return invoke<AppUpdateState>('get_app_update');
  return (await mock()).mockAppUpdate();
}

export async function checkAppUpdate(): Promise<AppUpdateState> {
  if (isTauri()) return invoke<AppUpdateState>('check_app_update');
  return (await mock()).mockCheckAppUpdate();
}

export async function downloadAppUpdate(): Promise<AppUpdateState> {
  if (isTauri()) return invoke<AppUpdateState>('download_app_update');
  return (await mock()).mockDownloadAppUpdate();
}

/** Installs the downloaded update and restarts; only returns (with an error) when that failed. */
export async function installAppUpdate(): Promise<void> {
  if (isTauri()) return invoke<void>('install_app_update');
  return (await mock()).mockInstallAppUpdate();
}

export async function skipAppUpdate(version: string): Promise<AppUpdateState> {
  if (isTauri()) return invoke<AppUpdateState>('skip_app_update', { version });
  return (await mock()).mockSkipAppUpdate(version);
}

export async function dismissAppUpdateNotice(): Promise<AppUpdateState> {
  if (isTauri()) return invoke<AppUpdateState>('dismiss_app_update_notice');
  return (await mock()).mockDismissAppUpdateNotice();
}

export async function onAppUpdate(cb: (s: AppUpdateState) => void): Promise<UnlistenFn | null> {
  if (!isTauri()) return (await mock()).mockOnAppUpdate(cb);
  return listen<AppUpdateState>('app-update', (e) => cb(e.payload));
}

/** The backend asks the window to open a page (the tray's update entry). */
export async function onNavigate(cb: (view: string) => void): Promise<UnlistenFn | null> {
  if (!isTauri()) return null;
  return listen<string>('navigate', (e) => cb(e.payload));
}

/** Opens an https URL in the system browser (window.open is a no-op in a Tauri webview). */
export async function openUrl(url: string): Promise<void> {
  if (isTauri()) return invoke<void>('open_url', { url });
  window.open(url, '_blank', 'noopener');
}

export async function getMcpInfo(): Promise<McpInfo> {
  if (isTauri()) return invoke<McpInfo>('get_mcp_info');
  return {
    endpoint: 'http://127.0.0.1:46382/mcp',
    port: 46382,
    token: '0'.repeat(64),
    listening: true,
    error: null,
    program: '/usr/bin/tailscale-manager'
  };
}

/** Replaces the agent token; agents using the old one are refused from then on. */
export async function rotateMcpToken(): Promise<McpInfo> {
  if (isTauri()) return invoke<McpInfo>('rotate_mcp_token');
  return { ...(await getMcpInfo()), token: '1'.repeat(64) };
}

/** Runs a JSON-RPC request through the in-process MCP dispatcher (no HTTP, no token needed). */
export async function mcpLocalCall(method: string, params?: unknown): Promise<unknown> {
  if (isTauri()) return invoke<unknown>('mcp_local_call', { method, params });
  return { note: 'The MCP tool tester needs the desktop app.' };
}

/** The tools the MCP server offers, straight from the Rust side so the page never keeps its own copy. */
export async function listMcpTools(): Promise<McpTool[]> {
  // All tools, including any switched off, so the page can switch them back on.
  if (isTauri()) return invoke<McpTool[]>('list_all_mcp_tools');
  return (await mock()).mockMcpTools();
}

export async function getAgentControls(): Promise<AgentControls> {
  if (isTauri()) return invoke<AgentControls>('get_agent_controls');
  return (await mock()).mockAgentControls();
}

export async function setAgentControls(controls: AgentControls): Promise<AgentControls> {
  if (isTauri()) return invoke<AgentControls>('set_agent_controls', { readOnly: controls.read_only, disabledTools: controls.disabled_tools, enabledTools: controls.enabled_tools });
  return (await mock()).mockSetAgentControls(controls);
}

export async function getAgentActivity(limit = 50): Promise<AgentActivityEntry[]> {
  if (isTauri()) return invoke<AgentActivityEntry[]>('get_agent_activity', { limit });
  return (await mock()).mockAgentActivity();
}

export async function clearAgentActivity(): Promise<void> {
  if (isTauri()) return invoke<void>('clear_agent_activity');
  (await mock()).mockClearAgentActivity();
}

export async function getAgentSkillStatus(): Promise<AgentSkillStatus[]> {
  if (isTauri()) return invoke<AgentSkillStatus[]>('get_agent_skill_status');
  return (await mock()).mockSkillStatus();
}

export async function installAgentSkill(target: AgentSkillStatus['target']): Promise<AgentSkillStatus[]> {
  if (isTauri()) return invoke<AgentSkillStatus[]>('install_agent_skill', { target });
  return (await mock()).mockInstallSkill(target);
}

export async function getDebugLogs(): Promise<LogEntry[]> {
  if (isTauri()) return invoke<LogEntry[]>('get_debug_logs');
  return [
    {
      id: 'preview-1',
      timestamp: new Date().toISOString(),
      level: 'Info',
      source: 'Preview',
      message: 'Running in browser preview mode with a fictional tailnet.'
    }
  ];
}

export async function clearDebugLogs(): Promise<void> {
  if (isTauri()) await invoke('clear_debug_logs');
}

export async function subscribeDebugLogs(
  callback: (entry: LogEntry) => void
): Promise<UnlistenFn | null> {
  if (!isTauri()) return null;
  return listen<LogEntry>('debug-log-event', (event) => callback(event.payload));
}

export interface FileDrag {
  type: 'over' | 'drop' | 'leave';
  /** Pointer position in the window (CSS pixels). */
  x: number;
  y: number;
  /** The files, on a drop. */
  paths: string[];
}

/** Files dragged over or dropped on the window. The web view never sees real paths; the desktop shell does. */
export async function subscribeFileDrag(callback: (drag: FileDrag) => void): Promise<UnlistenFn | null> {
  if (!isTauri()) return null;
  type Payload = { paths?: string[]; position?: { x: number; y: number } };
  // Tauri labels the position "physical", but only Windows reports device pixels; GTK and macOS report CSS pixels.
  const scale = () => (platform === 'windows' ? window.devicePixelRatio : 1);
  const on = (event: string, type: FileDrag['type']) =>
    listen<Payload | null>(event, ({ payload }) =>
      callback({ type, x: (payload?.position?.x ?? -1) / scale(), y: (payload?.position?.y ?? -1) / scale(), paths: payload?.paths ?? [] })
    );
  const stops = await Promise.all([on('tauri://drag-enter', 'over'), on('tauri://drag-over', 'over'), on('tauri://drag-drop', 'drop'), on('tauri://drag-leave', 'leave')]);
  return () => stops.forEach((stop) => stop());
}

/** The system's file picker; empty when cancelled. */
export async function pickFiles(): Promise<string[]> {
  if (isTauri()) return invoke<string[]>('pick_files');
  return ['/home/alex/Documents/quarterly-report.pdf', '/home/alex/Pictures/site-photo.jpg'];
}

/** The system's folder picker; null when cancelled. */
export async function pickFolder(): Promise<string | null> {
  if (isTauri()) return invoke<string | null>('pick_folder');
  return '/home/alex/Documents';
}

/** Opens the user's terminal with an SSH session to a device that offers Tailscale SSH. */
export async function openSsh(id: string): Promise<void> {
  if (isTauri()) await invoke('open_ssh', { id });
}

/** What happened on the tailnet since the app started, newest first. */
export async function getHistory(): Promise<HistoryEntry[]> {
  if (isTauri()) return invoke<HistoryEntry[]>('get_history');
  return (await mock()).mockHistory();
}

export async function onHistoryUpdate(cb: (entries: HistoryEntry[]) => void): Promise<UnlistenFn | null> {
  if (!isTauri()) return null;
  return listen<HistoryEntry[]>('history-update', (e) => cb(e.payload));
}

/** `tailscale dns status`, parsed in Rust (raw text when the client's format is not understood). */
export async function fetchDnsStatus(): Promise<DnsStatus> {
  if (isTauri()) return invoke<DnsStatus>('get_dns_status');
  return (await mock()).mockDnsStatus();
}

/** One DNS lookup through Tailscale's resolver. Rust validates the name and the record type. */
export async function dnsQuery(name: string, recordType?: string): Promise<DnsQueryResult> {
  if (isTauri()) return invoke<DnsQueryResult>('dns_query', { name, recordType: recordType || null });
  return (await mock()).mockDnsQuery(name, recordType ?? null);
}

/** `tailscale bugreport`: marks Tailscale's diagnostic logs and returns the ID to give to support. Call only after an explicit click. */
export async function createBugReport(diagnose: boolean): Promise<BugReport> {
  if (isTauri()) return invoke<BugReport>('create_bug_report', { diagnose });
  return (await mock()).mockBugReport(diagnose);
}

// ----- Sharing (Tailscale Serve / Funnel). Rust validates and decides; these only forward. -----

/** What this device shares now. */
export async function serveGet(): Promise<ServeView> {
  if (isTauri()) return invoke<ServeView>('serve_get');
  return (await mock()).mockServeGet();
}

/** Shares a local service on the tailnet only. */
export async function serveAdd(request: ServeAddRequest): Promise<ServeView> {
  if (isTauri()) return invoke<ServeView>('serve_add', { request });
  return (await mock()).mockServeAdd(request);
}

export async function serveRemove(entry: ServeEntryRef): Promise<ServeView> {
  if (isTauri()) return invoke<ServeView>('serve_remove', { entry });
  return (await mock()).mockServeRemove(entry);
}

/** Stops sharing everything (Serve and Funnel). */
export async function serveReset(): Promise<ServeView> {
  if (isTauri()) return invoke<ServeView>('serve_reset');
  return (await mock()).mockServeReset();
}

/** Turns public internet access (Funnel) on or off. Enabling passes back the exact public URL the user confirmed. */
export async function serveSetFunnel(entry: ServeEntryRef, enable: boolean, confirmUrl: string | null): Promise<ServeView> {
  if (isTauri()) return invoke<ServeView>('serve_set_funnel', { entry, enable, confirmUrl });
  return (await mock()).mockServeSetFunnel(entry, enable, confirmUrl);
}

// ----- Traffic, shared folders and certificates. Rust validates; these only forward. -----

/** Traffic counters since the Tailscale service started. */
export async function fetchClientMetrics(): Promise<ClientMetrics> {
  if (isTauri()) return invoke<ClientMetrics>('get_client_metrics');
  return (await mock()).mockClientMetrics();
}

/** Folders this device shares, or why it cannot share any. */
export async function driveGet(): Promise<DriveView> {
  if (isTauri()) return invoke<DriveView>('drive_get');
  return (await mock()).mockDriveGet();
}

export async function driveShare(name: string, path: string): Promise<DriveView> {
  if (isTauri()) return invoke<DriveView>('drive_share', { name, path });
  return (await mock()).mockDriveShare(name, path);
}

export async function driveRename(oldName: string, newName: string): Promise<DriveView> {
  if (isTauri()) return invoke<DriveView>('drive_rename', { oldName, newName });
  return (await mock()).mockDriveRename(oldName, newName);
}

export async function driveUnshare(name: string): Promise<DriveView> {
  if (isTauri()) return invoke<DriveView>('drive_unshare', { name });
  return (await mock()).mockDriveUnshare(name);
}

/** Names this device can get an HTTPS certificate for. */
export async function certGet(): Promise<CertView> {
  if (isTauri()) return invoke<CertView>('cert_get');
  return (await mock()).mockCertGet();
}

/** Tailscale writes the certificate and private key into `folder`; only the paths come back. */
export async function certSave(domain: string, folder: string): Promise<SavedCert> {
  if (isTauri()) return invoke<SavedCert>('cert_save', { domain, folder });
  return (await mock()).mockCertSave(domain, folder);
}

// ---- Admin layer: Rust decides (capabilities, refusals, scopes); these wrappers only forward. ----

export async function getAdminSettings(): Promise<Record<string, AdminSettings>> {
  if (isTauri()) return invoke<Record<string, AdminSettings>>('get_admin_settings');
  return (await mock()).mockAdminSettings();
}

export async function getAdminScopes(): Promise<ScopeRow[]> {
  if (isTauri()) return invoke<ScopeRow[]>('get_admin_scopes');
  return (await mock()).mockAdminScopes();
}

/** Checks the credential, stores it in the keychain only, and leaves every capability off. */
export async function setAdminCredential(key: string, input: ApiCredentialInput): Promise<AdminCheck> {
  if (isTauri()) return invoke<AdminCheck>('set_admin_credential', { key, input });
  return (await mock()).mockSetAdminCredential(key);
}

export async function removeAdminCredential(key: string): Promise<void> {
  if (isTauri()) return invoke<void>('remove_admin_credential', { key });
  (await mock()).mockRemoveAdminCredential(key);
}

export async function setAdminCapabilities(key: string, caps: Omit<AdminSettings, 'credential'>): Promise<AdminSettings> {
  if (isTauri()) return invoke<AdminSettings>('set_admin_capabilities', { key, caps });
  return (await mock()).mockSetAdminCapabilities(key, caps);
}

export async function checkAdminAccess(key: string): Promise<AdminCheck> {
  if (isTauri()) return invoke<AdminCheck>('check_admin_access', { key });
  return (await mock()).mockAdminCheck();
}

export async function adminListDevices(key: string): Promise<AdminDevices> {
  if (isTauri()) return invoke<AdminDevices>('admin_list_devices', { key });
  return (await mock()).mockAdminDevices(key);
}

export async function adminApproveRoutes(key: string, device: string, routes: string[]): Promise<RouteApproval> {
  if (isTauri()) return invoke<RouteApproval>('admin_approve_routes', { key, device, routes });
  return (await mock()).mockApproveRoutes(key, device, routes);
}

export async function adminGetPolicy(key: string): Promise<PolicyView> {
  if (isTauri()) return invoke<PolicyView>('admin_get_policy', { key });
  return (await mock()).mockPolicy(key);
}

export async function adminValidatePolicy(key: string, policy: string): Promise<PolicyValidationView> {
  if (isTauri()) return invoke<PolicyValidationView>('admin_validate_policy', { key, policy });
  return { account: key, valid: true, problems: [] };
}

export async function adminGetPending(key: string): Promise<PendingPolicy | null> {
  if (isTauri()) return invoke<PendingPolicy | null>('admin_get_pending', { key });
  return (await mock()).mockPending(key);
}

export async function adminPendingAccounts(): Promise<string[]> {
  if (isTauri()) return invoke<string[]>('admin_pending_accounts');
  return (await mock()).mockPendingAccounts();
}

export async function adminRejectPending(key: string, id: string): Promise<void> {
  if (isTauri()) return invoke<void>('admin_reject_pending', { key, id });
  (await mock()).mockRejectPending(key);
}

export async function adminApplyPending(key: string, id: string): Promise<ApplyResult> {
  if (isTauri()) return invoke<ApplyResult>('admin_apply_pending', { key, id });
  return (await mock()).mockApplyPending(key);
}

export async function adminAuthorizeDevice(key: string, nodeId: string): Promise<void> {
  if (isTauri()) return invoke<void>('admin_authorize_device', { key, nodeId });
}

export async function adminExpireDevice(key: string, nodeId: string): Promise<void> {
  if (isTauri()) return invoke<void>('admin_expire_device', { key, nodeId });
}

export async function adminDeleteDevice(key: string, nodeId: string): Promise<void> {
  if (isTauri()) return invoke<void>('admin_delete_device', { key, nodeId });
}

export async function adminSetDeviceTags(key: string, nodeId: string, tags: string[]): Promise<void> {
  if (isTauri()) return invoke<void>('admin_set_device_tags', { key, nodeId, tags });
}

export async function adminCreateAuthKey(key: string, request: AuthKeyRequest): Promise<AuthKeyCreated> {
  if (isTauri()) return invoke<AuthKeyCreated>('admin_create_auth_key', { key, request });
  return { key: 'tskey-auth-EXAMPLE-fictional-preview-only', id: 'kPREVIEW', expires: new Date(Date.now() + request.expiry_days * 86_400_000).toISOString() };
}

/** A policy change was proposed (by an agent over MCP) while the window is open. */
export async function onAdminPending(cb: () => void): Promise<UnlistenFn | null> {
  if (!isTauri()) return null;
  return listen('admin-pending', () => cb());
}
