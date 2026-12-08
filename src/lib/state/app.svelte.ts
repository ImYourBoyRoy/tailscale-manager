// ./src/lib/state/app.svelte.ts
/*
 * Central reactive store: tailnet status, prefs, polling, navigation and theme.
 * Svelte 5 runes ($state / $derived) in a class so every view reads one source of truth.
 */

import {
  checkAppUpdate as checkAppUpdateCmd,
  dismissAppUpdateNotice,
  downloadAppUpdate as downloadAppUpdateCmd,
  getAppUpdate,
  installAppUpdate as installAppUpdateCmd,
  onAppUpdate,
  onNavigate,
  skipAppUpdate as skipAppUpdateCmd,
  fetchPrefs,
  fetchStatusBundle,
  getAccountSnapshots,
  isTauri,
  listAccounts,
  onStatusError,
  onStatusUpdate,
  refreshStatusBundle,
  removeAccount as removeAccountCmd,
  setAccountLabel,
  switchAccount as switchAccountCmd,
  toggleConnection as toggleConnectionCmd,
  errorMessage
} from '../tauriApi';
import type {
  AccountSnapshot,
  AccountView,
  AppUpdateState,
  Insights,
  StatusBundle,
  TailscalePeer,
  TailscalePrefs,
  TailscaleStatus,
  TailscaleUser
} from '../types';
import { toasts } from './toast.svelte';

export type ViewId =
  | 'overview'
  | 'devices'
  | 'exitnodes'
  | 'settings'
  | 'network'
  | 'account'
  | 'updates'
  | 'agents'
  | 'sharing';

export type ThemeChoice = 'system' | 'light' | 'dark';
export type PeerPath = 'direct' | 'relay' | 'idle' | 'offline';

const VIEWS: ViewId[] = ['overview', 'devices', 'exitnodes', 'settings', 'network', 'account', 'updates', 'agents', 'sharing'];

function load(key: string): string | null {
  try {
    return localStorage.getItem(key);
  } catch {
    return null;
  }
}
function save(key: string, value: string) {
  try {
    localStorage.setItem(key, value);
  } catch {
    /* storage unavailable (private mode): the UI still works without persistence */
  }
}

/** How traffic currently reaches a peer (derived in Rust; the UI only looks it up). */
export function peerPath(p: TailscalePeer): PeerPath {
  return tailnet.insights?.peers[p.ID]?.path ?? 'offline';
}

class TailnetStore {
  status = $state<TailscaleStatus | null>(null);
  /** Counts, per-device path/key state and warnings, all computed by the backend. */
  insights = $state<Insights | null>(null);
  prefs = $state<TailscalePrefs | null>(null);
  loaded = $state(false);
  busy = $state(false);
  error = $state<string | null>(null);
  lastUpdated = $state(0);

  /** Accounts signed in on this device (Tailscale connects to one at a time). */
  accounts = $state<AccountView[]>([]);
  /** Last-seen devices per account key, captured while each account was active. */
  snapshots = $state<Record<string, AccountSnapshot>>({});
  accountBusy = $state(false);

  /** Updates of this app: the backend owns the flow and pushes the whole state. */
  appUpdate = $state<AppUpdateState | null>(null);

  view = $state<ViewId>('overview');
  theme = $state<ThemeChoice>('system');
  sidebarCollapsed = $state(false);
  debugOpen = $state(false);
  paletteOpen = $state(false);

  // ----- derived -----
  state = $derived(this.status?.BackendState ?? 'Unknown');
  running = $derived(this.status?.BackendState === 'Running');
  self = $derived(this.status?.Self ?? null);
  peers = $derived(Object.values(this.status?.Peer ?? {}));
  online = $derived(this.peers.filter((p) => p.Online === true));
  tailnet = $derived(this.status?.CurrentTailnet ?? null);
  localIp = $derived(this.status?.TailscaleIPs?.[0] ?? this.self?.TailscaleIPs?.[0] ?? '');
  currentUser = $derived<TailscaleUser | null>(
    (this.status?.User &&
      this.self?.UserID !== undefined &&
      this.status.User[String(this.self.UserID)]) ||
      (this.status?.User ? (Object.values(this.status.User)[0] ?? null) : null)
  );
  exitNodeInUse = $derived(this.peers.find((p) => p.ExitNode === true) ?? null);
  exitNodeOptions = $derived(this.peers.filter((p) => p.ExitNodeOption === true));
  direct = $derived(this.insights?.direct ?? 0);
  relayed = $derived(this.insights?.relayed ?? 0);
  warnings = $derived(this.insights?.warnings ?? []);

  needsLogin = $derived(
    this.state === 'NeedsLogin' || this.state === 'NoState' || this.state === 'NeedsMachineAuth'
  );

  stateLabel = $derived(
    (
      {
        Running: 'Connected',
        Stopped: 'Disconnected',
        Starting: 'Connecting…',
        NeedsLogin: 'Signed out',
        NeedsMachineAuth: 'Awaiting approval',
        NoState: 'Not started'
      } as Record<string, string>
    )[this.state] ?? this.state
  );

  /** The Updates page deserves a dot: a version to download (not skipped) or a download waiting for a restart. */
  updateAttention = $derived(
    this.appUpdate !== null &&
      (this.appUpdate.phase.kind === 'ready' ||
        this.appUpdate.phase.kind === 'downloading' ||
        (this.appUpdate.phase.kind === 'available' && !this.appUpdate.skipped))
  );

  activeAccount = $derived(this.accounts.find((a) => a.selected) ?? null);
  hasMultipleAccounts = $derived(this.accounts.length > 1);

  /** Display name for an account: user label, else Tailscale nickname, else login. */
  accountName(a: AccountView): string {
    return a.label || a.nickname || a.account;
  }

  // ----- lifecycle -----
  init() {
    const v = load('view') as ViewId | null;
    if (v && VIEWS.includes(v)) this.view = v;
    const t = load('theme') as ThemeChoice | null;
    if (t === 'light' || t === 'dark' || t === 'system') this.theme = t;
    this.sidebarCollapsed = load('sidebar') === 'collapsed';
    this.applyTheme();

    void this.loadInitial();
    void this.refreshPrefs();
    void this.refreshAccounts();
    void getAppUpdate().then((s) => (this.appUpdate = s)).catch(() => (this.appUpdate = null));

    // The Rust monitor owns polling and pushes updates; the UI only listens.
    const unsubs: Promise<(() => void) | null>[] = [
      onAppUpdate((s) => (this.appUpdate = s)),
      onNavigate((v) => VIEWS.includes(v as ViewId) && this.go(v as ViewId)),
      onStatusUpdate((b) => this.apply(b)),
      onStatusError((m) => {
        this.error = m;
        this.loaded = true;
      })
    ];
    // Browser preview has no backend: poll the mock. In the desktop app a watchdog covers a stalled monitor.
    const timer = setInterval(() => {
      if (document.hidden) return;
      if (!isTauri() || Date.now() - this.lastUpdated > 20_000) void this.refresh();
    }, isTauri() ? 15_000 : 4_000);
    // Accounts change rarely (only by our own actions or the CLI): re-read about every 30 s.
    const accountsTimer = setInterval(() => !document.hidden && void this.refreshAccounts(), 30_000);
    const onVisible = () => {
      if (!document.hidden) void this.refresh();
    };
    document.addEventListener('visibilitychange', onVisible);
    return () => {
      clearInterval(timer);
      clearInterval(accountsTimer);
      document.removeEventListener('visibilitychange', onVisible);
      for (const u of unsubs) void u.then((fn) => fn?.());
    };
  }

  #lastTailnet: string | undefined;

  /** Takes a bundle from the backend (cached, pushed or freshly read). */
  apply(b: StatusBundle) {
    this.status = b.status;
    this.insights = b.insights;
    // A different tailnet means the active account changed (here or via the CLI): re-read accounts.
    const tn = b.status.CurrentTailnet?.Name;
    if (this.#lastTailnet !== undefined && tn !== this.#lastTailnet) void this.refreshAccounts();
    this.#lastTailnet = tn;
    this.error = null;
    this.lastUpdated = Date.now();
    this.loaded = true;
  }

  private async loadInitial() {
    try {
      this.apply(await fetchStatusBundle());
    } catch (e) {
      this.error = errorMessage(e);
      this.loaded = true;
    }
  }

  /** Forces a fresh read now (call after an action). */
  async refresh() {
    try {
      this.apply(await refreshStatusBundle());
    } catch (e) {
      this.error = errorMessage(e);
    } finally {
      this.loaded = true;
    }
  }

  async refreshPrefs() {
    try {
      this.prefs = await fetchPrefs();
    } catch {
      this.prefs = null; // older/unsupported CLI: views fall back to sensible defaults
    }
  }

  async refreshAccounts() {
    try {
      const [accounts, snapshots] = await Promise.all([listAccounts(), getAccountSnapshots()]);
      this.accounts = accounts;
      this.snapshots = snapshots;
    } catch {
      this.accounts = []; // CLI without `switch` support: the app behaves as single-account
    }
  }

  /** Switches the active account. Tailscale remembers each sign-in, so no password is needed. */
  async switchAccount(a: AccountView) {
    if (a.selected) return;
    this.accountBusy = true;
    try {
      await switchAccountCmd(a.id);
      await new Promise((r) => setTimeout(r, 900));
      await Promise.all([this.refresh(), this.refreshPrefs(), this.refreshAccounts()]);
      toasts.success(`Switched to ${this.accountName(a)}`);
    } catch (e) {
      toasts.error(errorMessage(e));
    } finally {
      this.accountBusy = false;
    }
  }

  async removeAccount(a: AccountView) {
    this.accountBusy = true;
    try {
      await removeAccountCmd(a.id);
      await this.refreshAccounts();
      toasts.success(`Removed ${this.accountName(a)} from this device`);
    } catch (e) {
      toasts.error(errorMessage(e));
    } finally {
      this.accountBusy = false;
    }
  }

  async renameAccount(a: AccountView, label: string) {
    try {
      await setAccountLabel(a.key, label);
      await this.refreshAccounts();
    } catch (e) {
      toasts.error(errorMessage(e));
    }
  }

  async toggleConnection() {
    this.busy = true;
    const wasRunning = this.running;
    try {
      await toggleConnectionCmd();
      await new Promise((r) => setTimeout(r, 600));
      await this.refresh();
      await this.refreshPrefs();
      if (wasRunning) toasts.info('Disconnected from your tailnet');
      else toasts.success('Connecting to your tailnet');
    } catch (e) {
      toasts.error(errorMessage(e));
    } finally {
      this.busy = false;
    }
  }

  // ----- updates of this app (every step runs in Rust; these only call it and report) -----
  async checkAppUpdate() {
    try {
      this.appUpdate = await checkAppUpdateCmd();
    } catch (e) {
      toasts.error(errorMessage(e));
    }
  }

  async downloadAppUpdate() {
    try {
      this.appUpdate = await downloadAppUpdateCmd();
      toasts.success('Update downloaded and verified');
    } catch (e) {
      toasts.error(errorMessage(e));
    }
  }

  /** Installs and restarts. On success the app exits, so this only ever reports a failure. */
  async installAppUpdate() {
    try {
      await installAppUpdateCmd();
    } catch (e) {
      toasts.error(errorMessage(e));
    }
  }

  async skipAppUpdate(version: string) {
    try {
      this.appUpdate = await skipAppUpdateCmd(version);
      toasts.info(`Version ${version} skipped. You will be told about the next release.`);
    } catch (e) {
      toasts.error(errorMessage(e));
    }
  }

  async dismissUpdateNotice() {
    try {
      this.appUpdate = await dismissAppUpdateNotice();
    } catch {
      /* purely cosmetic */
    }
  }

  // ----- ui prefs -----
  go(v: ViewId) {
    this.view = v;
    save('view', v);
  }

  setTheme(t: ThemeChoice) {
    this.theme = t;
    save('theme', t);
    this.applyTheme();
  }

  applyTheme() {
    const root = document.documentElement;
    if (this.theme === 'system') root.removeAttribute('data-theme');
    else root.setAttribute('data-theme', this.theme);
  }

  toggleSidebar() {
    this.sidebarCollapsed = !this.sidebarCollapsed;
    save('sidebar', this.sidebarCollapsed ? 'collapsed' : 'expanded');
  }

  ownerName(p: TailscalePeer): string {
    const u = p.UserID !== undefined ? this.status?.User?.[String(p.UserID)] : undefined;
    return u?.DisplayName || u?.LoginName || '';
  }
}

export const tailnet = new TailnetStore();
