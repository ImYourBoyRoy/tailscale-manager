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
  getHistory,
  onHistoryUpdate,
  openSsh,
  sendFile,
  fetchStatusBundle,
  getAccountSnapshots,
  getFavorites,
  getWaitingFiles,
  isTauri,
  listAccounts,
  onFilesWaiting,
  onStatusError,
  onStatusUpdate,
  pingPeer,
  receiveFiles as receiveFilesCmd,
  refreshStatusBundle,
  removeAccount as removeAccountCmd,
  setAccountLabel,
  setFavorite as setFavoriteCmd,
  tailscaleSet,
  switchAccount as switchAccountCmd,
  toggleConnection as toggleConnectionCmd,
  errorMessage
} from '../tauriApi';
import type {
  AccountSnapshot,
  AccountView,
  AppUpdateState,
  HistoryEntry,
  Throughput,
  Insights,
  StatusBundle,
  TailscalePeer,
  TailscalePrefs,
  TailscaleStatus,
  TailscaleUser,
  WaitingFile
} from '../types';
import { formatLatency } from '../format';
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
  | 'sharing'
  | 'policy';

export type ThemeChoice = 'system' | 'light' | 'dark';
export type PeerPath = 'direct' | 'relay' | 'idle' | 'offline';

const PREFS_MAX_AGE_MS = 10_000;

/** One reading of the traffic rate, in bytes per second. */
export interface TrafficSample {
  t: number;
  rx: number;
  tx: number;
}
/** Readings kept for the graphs: about five minutes at the visible cadence. */
export const TRAFFIC_SAMPLES = 75;
const NO_TRAFFIC: Throughput = { rx: 0, tx: 0, peers: {} };

/** What the send dialog should open with. */
export interface SendRequest {
  peer: TailscalePeer;
  paths: string[];
  error?: string;
}
/** A transfer running in the background. */
export interface Sending {
  id: number;
  name: string;
  done: number;
  total: number;
}

const fileName = (path: string) => path.split(/[\\/]/).pop() || path;

const VIEWS: ViewId[] = ['overview', 'devices', 'exitnodes', 'settings', 'network', 'account', 'updates', 'agents', 'sharing', 'policy'];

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
  // Raw state: these objects are only ever replaced, and wrapping every device in a proxy on each push is wasted work.
  status = $state.raw<TailscaleStatus | null>(null);
  /** Counts, per-device path/key state and warnings, all computed by the backend. */
  insights = $state.raw<Insights | null>(null);
  prefs = $state.raw<TailscalePrefs | null>(null);
  /** Traffic right now, and the readings behind the graphs. */
  live = $state.raw<Throughput>(NO_TRAFFIC);
  traffic = $state.raw<TrafficSample[]>([]);
  #peerTraffic = new Map<string, TrafficSample[]>();
  /** What happened since the app started, newest first. */
  history = $state.raw<HistoryEntry[]>([]);
  loaded = $state(false);
  busy = $state(false);
  error = $state<string | null>(null);
  lastUpdated = $state(0);

  /** Accounts signed in on this device (Tailscale connects to one at a time). */
  accounts = $state.raw<AccountView[]>([]);
  /** Last-seen devices per account key, captured while each account was active. */
  snapshots = $state.raw<Record<string, AccountSnapshot>>({});
  accountBusy = $state(false);

  /** Updates of this app: the backend owns the flow and pushes the whole state. */
  appUpdate = $state<AppUpdateState | null>(null);

  /** Files waiting in the Taildrop inbox (the backend watches it and pushes changes). */
  filesWaiting = $state<WaitingFile[]>([]);
  /** Stable IDs of starred devices (stored by the backend). */
  favorites = $state<string[]>([]);
  /** Opens the send dialog (from a row, the map, the palette, a right-click or dropped files). */
  sendRequest = $state.raw<SendRequest | null>(null);
  /** Transfers running in the background. */
  sending = $state<Sending[]>([]);
  /** The device shown in the inspector on the Devices page. */
  selectedDevice = $state<string | null>(null);
  /** The device that files are being dragged over. */
  dropTarget = $state<string | null>(null);

  view = $state<ViewId>('overview');
  theme = $state<ThemeChoice>('system');
  sidebarCollapsed = $state(false);
  debugOpen = $state(false);
  paletteOpen = $state(false);
  aboutOpen = $state(false);

  // ----- derived -----
  state = $derived(this.status?.BackendState ?? 'Unknown');
  running = $derived(this.status?.BackendState === 'Running');
  self = $derived(this.status?.Self ?? null);
  peers = $derived(Object.values(this.status?.Peer ?? {}));
  online = $derived(this.peers.filter((p) => p.Online === true));
  /** Counts with this device included, as every page shows them. */
  deviceCount = $derived(this.peers.length + (this.self ? 1 : 0));
  onlineCount = $derived(this.online.length + (this.self?.Online ? 1 : 0));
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

  /** Changes when another account is connected, or on connect and disconnect: what a page read before is then out of date. */
  connection = $derived(`${this.status?.CurrentTailnet?.Name ?? ''}|${this.running}`);

  needsLogin = $derived(this.state === 'NeedsLogin');
  /** The connection switch can do something: signing in and an admin's approval happen elsewhere. */
  canToggle = $derived(this.state !== 'NeedsLogin' && this.state !== 'NeedsMachineAuth');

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
    void this.refreshFilesWaiting();
    void getHistory().then((h) => (this.history = h)).catch(() => {});
    void getFavorites().then((f) => (this.favorites = f)).catch(() => (this.favorites = []));

    // The Rust monitor owns polling and pushes updates; the UI only listens.
    const unsubs: Promise<(() => void) | null>[] = [
      onAppUpdate((s) => (this.appUpdate = s)),
      onFilesWaiting((f) => (this.filesWaiting = f)),
      onHistoryUpdate((h) => (this.history = h)),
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
  #appliedAt = 0;

  /** Takes a bundle from the backend (cached, pushed or freshly read). */
  apply(b: StatusBundle) {
    this.error = null;
    this.lastUpdated = Date.now();
    this.loaded = true;
    // An on-demand refresh delivers the same reading twice (as its answer and as an event); an older one can arrive late.
    if (b.updated_at <= this.#appliedAt) return;
    this.#appliedAt = b.updated_at;
    this.status = b.status;
    this.insights = b.insights;
    // A different tailnet means the active account changed (here or via the CLI): re-read accounts.
    const tn = b.status.CurrentTailnet?.Name;
    if (this.#lastTailnet !== undefined && tn !== this.#lastTailnet) {
      void this.refreshAccounts();
      void this.refreshPrefs(); // every setting belongs to the account
      this.traffic = [];
      this.#peerTraffic.clear();
      this.selectedDevice = null;
    }
    this.#lastTailnet = tn;
    this.sampleTraffic(b);
    this.refreshPrefsIfShown();
  }

  private sampleTraffic(b: StatusBundle) {
    const t = b.updated_at;
    this.live = b.live ?? NO_TRAFFIC;
    for (const id of Object.keys(this.live.peers)) if (!this.#peerTraffic.has(id)) this.#peerTraffic.set(id, []);
    for (const [id, samples] of this.#peerTraffic) {
      const r = this.live.peers[id];
      samples.push({ t, rx: r?.rx ?? 0, tx: r?.tx ?? 0 });
      if (samples.length > TRAFFIC_SAMPLES) samples.shift();
      if (samples.every((s) => s.rx === 0 && s.tx === 0)) this.#peerTraffic.delete(id);
    }
    this.traffic = [...this.traffic.slice(1 - TRAFFIC_SAMPLES), { t, rx: this.live.rx, tx: this.live.tx }];
  }

  /** Recent readings of one device; empty when it has been quiet. */
  trafficOf(id: string): TrafficSample[] {
    void this.traffic; // updates with every reading
    return [...(this.#peerTraffic.get(id) ?? [])];
  }

  peer(id: string | null): TailscalePeer | undefined {
    return id ? this.peers.find((p) => p.ID === id) : undefined;
  }

  #prefsAt = 0;

  /** Settings can be changed from the CLI or by an agent: keep the pages that show them current while they are open. */
  private refreshPrefsIfShown() {
    if ((this.view === 'settings' || this.view === 'exitnodes') && Date.now() - this.#prefsAt > PREFS_MAX_AGE_MS) void this.refreshPrefs();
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
    this.#prefsAt = Date.now();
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
      // One failed read keeps the last good list. A CLI without `switch` never gave one: single-account behaviour.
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

  // ----- Taildrop, favourites and exit nodes (the work is done in Rust; these call it and report) -----
  async refreshFilesWaiting() {
    try {
      this.filesWaiting = await getWaitingFiles();
    } catch {
      this.filesWaiting = [];
    }
  }

  /** Receives the waiting files into Downloads (the same flow as the tray item). Returns whether it worked. */
  async receiveFiles(): Promise<boolean> {
    try {
      const got = await receiveFilesCmd();
      toasts.success(got.length ? `Received ${got.length} file${got.length === 1 ? '' : 's'} in Downloads: ${got.join(', ')}` : 'No files are waiting');
      return true;
    } catch (e) {
      toasts.error(errorMessage(e));
      return false;
    } finally {
      await this.refreshFilesWaiting();
    }
  }

  isFavorite(id: string): boolean {
    return this.favorites.includes(id);
  }

  async toggleFavorite(id: string) {
    try {
      this.favorites = await setFavoriteCmd(id, !this.isFavorite(id));
    } catch (e) {
      toasts.error(errorMessage(e));
    }
  }

  /** Routes internet traffic through `p`, or stops using an exit node when `p` is null. Returns whether it worked. */
  async useExitNode(p: TailscalePeer | null): Promise<boolean> {
    try {
      await tailscaleSet({ exit_node: p ? (p.TailscaleIPs?.[0] ?? p.HostName) : '' });
      toasts.success(p ? `Routing internet traffic through ${p.HostName}` : 'Exit node turned off');
      await this.refresh();
      await this.refreshPrefs();
      return true;
    } catch (e) {
      toasts.error(errorMessage(e));
      return false;
    }
  }

  /** Pings a device and reports the round trip in a toast (the same `tailscale ping` the details panel uses). */
  async pingDevice(p: TailscalePeer) {
    const ip = p.TailscaleIPs?.[0];
    if (!ip) return;
    toasts.info(`Pinging ${p.HostName}…`);
    try {
      const r = await pingPeer(ip);
      if (r.latency_ms != null) toasts.success(`${p.HostName}: ${formatLatency(r.latency_ms)} · ${r.path === 'direct' ? 'direct connection' : 'relayed'}`);
      else toasts.info(r.raw.trim() || `No reply from ${p.HostName}`);
    } catch (e) {
      toasts.error(`Ping failed: ${errorMessage(e)}`);
    }
  }

  /** Why files cannot go to a device right now, or null when they can. */
  sendBlocked(p: TailscalePeer): string | null {
    if (p.ID === this.self?.ID) return 'That is this device.';
    if (!this.peer(p.ID)) return 'Switch to the account of that device first: files can only be sent from the connected one.';
    if (!p.Online) return `${p.HostName} is offline. Try again when it is connected.`;
    return p.NoFileSharingReason || null;
  }

  /** Opens the send dialog for a device, optionally with files already chosen. */
  requestSend(p: TailscalePeer, paths: string[] = []) {
    const why = this.sendBlocked(p);
    if (why) {
      toasts.info(why);
      return;
    }
    // Files dropped while the dialog is open for this device are added to the ones already there.
    const open = this.sendRequest?.peer.ID === p.ID ? this.sendRequest.paths : [];
    this.sendRequest = { peer: p, paths: [...new Set([...open, ...paths])] };
  }

  #nextSend = 1;

  /** Sends files one by one in the background. What could not be sent is offered again, with the reason. */
  async sendFiles(peer: TailscalePeer, paths: string[]) {
    const id = this.#nextSend++;
    this.sending.push({ id, name: peer.HostName, done: 0, total: paths.length });
    // The IP is unambiguous and always passes backend validation (names can contain spaces or apostrophes).
    const target = peer.TailscaleIPs?.[0] ?? peer.HostName;
    let sent = 0;
    try {
      for (const path of paths) {
        await sendFile(target, path);
        sent++;
        const job = this.sending.find((s) => s.id === id);
        if (job) job.done = sent;
      }
      toasts.success(`Sent ${sent === 1 ? fileName(paths[0]) : `${sent} files`} to ${peer.HostName}`);
    } catch (e) {
      const error = `${fileName(paths[sent])} was not sent${sent ? ` (${sent} of ${paths.length} arrived)` : ''}. ${errorMessage(e)}`;
      if (this.sendRequest || document.querySelector('dialog[open]')) toasts.error(error);
      else this.sendRequest = { peer, paths: paths.slice(sent), error };
    } finally {
      this.sending = this.sending.filter((s) => s.id !== id);
    }
  }

  /** `ssh …` for a device that accepts Tailscale SSH, else null. */
  sshCommand(p: TailscalePeer): string | null {
    return this.insights?.peers[p.ID]?.ssh_command ?? null;
  }

  /** Opens a terminal with an SSH session to the device. */
  async openSsh(p: TailscalePeer) {
    try {
      await openSsh(p.ID);
    } catch (e) {
      toasts.error(errorMessage(e));
    }
  }

  /** Shows a device in the inspector. */
  inspect(id: string) {
    this.selectedDevice = id;
    this.go('devices');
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
    if (v !== this.view) document.getElementById('content')?.scrollTo(0, 0);
    this.view = v;
    save('view', v);
    this.refreshPrefsIfShown();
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
