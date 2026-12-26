# Architecture

Tailscale Manager is a Tauri v2 desktop application: a Rust backend that owns all logic and a
Svelte 5 web view that only presents it. It is an unofficial front end for the official
`tailscale` command-line client.

This document describes the repository as of 2026-12-04 and was written from the source. Which
parts have been tested on real hardware is tracked separately in [SUPPORT_MATRIX.md](SUPPORT_MATRIX.md).

## Responsibilities

The rule is **Rust decides, the web layer presents.** Every decision (what the state is, which
warnings apply, whether a notification is due, whether an input is allowed) is made in Rust, in
pure, unit-tested functions where possible. The web layer receives ready-made results and renders them.

| Layer | Owns | Must not |
| --- | --- | --- |
| **Rust** (`src-tauri/src/`) | Everything with logic or side effects: the `tailscale` CLI, the daemon's LocalAPI, the Tailscale API, the OS keychain, input validation, privilege elevation, JSON parsing into typed structs, derived facts (connection path, key-expiry state, warnings), notification rules, persistence, status polling, tray, autostart and the MCP server. | Generate CSS or HTML. |
| **Svelte / TypeScript** (`src/`) | Presentation: rendering state, collecting input, keyboard shortcuts and the command palette, calling Tauri commands, theme and layout state (kept in local storage). | Duplicate validation or policy, derive business rules, build CLI arguments, or talk to Tailscale or the network directly. |
| **CSS** (`src/styles/`) | All styling, built on the tokens in [BRAND_GUIDE.md](../BRAND_GUIDE.md). | Appear anywhere else: no inline styles and no `<style>` blocks in components. |

Conventions that follow from this are in [CONTRIBUTING.md](../CONTRIBUTING.md).

## Module map

### Backend: `src-tauri/src/`

| File | Role |
| --- | --- |
| `main.rs` | Binary entry point. Hands the arguments to `cli.rs`; starts the app when there is no command. |
| `lib.rs` | Wiring only: registers plugins (single-instance first, window-state, opener, notification, dialog, autostart), managed state (`AppState`, `Monitor`, `ApiState`, stores), the IPC handler and "close to tray"; starts the MCP server, the tray and the monitor. |
| `commands.rs` | Every `#[tauri::command]`, kept thin, plus shared operations used by both the UI and the tray (toggle connection, stop exit node, switch account) and `ApiState` (Tailscale API client plus credential store). |
| `tailscale.rs` | `TailscaleCli`: binary discovery per OS, `run_cmd` and `run_cmd_elevated` (pkexec / osascript / UAC), input validation (`validate_target`, `validate_charset`, `is_elevation_safe`), argument redaction, JSON models (`TailscaleStatus`, `TailscalePeer`, `TailscalePrefs`, ...), ping parsing, browser sign-in handling. The only path that changes Tailscale state. |
| `localapi.rs` | Read-only client for the daemon's LocalAPI over a Unix socket (`status`, `prefs`, `profiles`, and the IPN bus `watch-ipn-bus`). Socket candidates are the Linux paths (`TS_SOCKET`, `/var/run/tailscale/tailscaled.sock`, `/run/tailscale/tailscaled.sock`); on non-Unix targets it returns an error and callers use the CLI. Never mutates daemon state. |
| `monitor.rs` | The single status poller shared by window, tray and notifications. Reads status through LocalAPI when it works (60 s cool-down after a failure) and the CLI otherwise; adaptive cadence (about 4 s with the window visible, 30 s hidden); the IPN bus wakes it immediately on daemon changes; derives insights, saves account snapshots, delivers notifications, updates the tray and emits `status-update` / `status-error`. |
| `insights.rs` | Pure functions that turn a raw status into a UI-ready `StatusBundle`: per-peer connection path (direct, relay, idle, offline), key-expiry state, tailnet counts, warnings. The bundle also carries `live` (traffic now), filled in by the monitor. |
| `live.rs` | Pure: what changes between two status reads. Traffic rates (total and per device, bytes per second; no spikes after sleep, a service restart or an account switch) and a short history of events (devices, paths, exit node, connection, account). In memory only, never written to disk. |
| `events.rs` | Pure decision of which desktop notifications a status change deserves (key-expiry thresholds, connection changes, exit node offline, optional device online/offline). At most 3 per change. |
| `settings.rs` | App preferences owned by Rust (launch at login, start in tray, close to tray, notification toggles), persisted to `settings.json`. |
| `taildrop.rs` | Taildrop inbox awareness: pure parser of the `files/` listing (`null`, CLI `# doing request` prefix), pure arrival rule (`ArrivalWatch`: notify once per new file name, batch arrivals closer than 30 s, silent when the inbox shrinks or the preference is off) and the throttled reader owned by the monitor (LocalAPI socket every 4 s at most, CLI `debug localapi` every 30 s, 5 min back-off after a failure). Publishes the `files-waiting` event and feeds the tray. Never runs `file get`. |
| `tray_menu.rs`, `clipboard.rs` | Pure decisions for the tray menu (exit-node submenu order and cap, labels, when to ask for Tailscale's suggestion) and the dependency-free clipboard tool selection (only an IP address is accepted). |
| `favorites.rs` | Starred devices by stable node ID in `favorites.json` (owner-only, atomic; separate from settings because the settings page saves its whole object). |
| `tray.rs` | Status-aware tray / menu-bar icon (on, off, attention), tooltip, and a menu rebuilt only when its content changes: status line, Open, Connect or Disconnect, Stop using exit node, Switch account submenu, Quit. |
| `accounts.rs` | Multi-account support: parses `tailscale switch --list`, friendly labels, per-account `api_enabled` flag, and per-account device snapshots (`source` is local or `api`) in `accounts.json` (`AccountStore`). |
| `tsapi.rs` | Client for the Tailscale control-plane API (`https://api.tailscale.com`, read-only device listing) with API-token and OAuth-client authentication; redacted `Debug`, fixed error text, no redirects. |
| `tsadmin.rs` | Write-capable Tailscale API client, separate from `tsapi.rs` (which stays read-only) but reusing its HTTP plumbing and OAuth token cache: devices, routes, policy (HuJSON, ETag, validate, `If-Match` write), device actions, auth keys, scope check. Errors name the OAuth scope that is missing; server text is sanitized (key-like words redacted, length capped). |
| `admin_logic.rs` | Pure rules with unit tests: capabilities (`Cap`, `AdminSettings` normalisation), route-approval planning (subset of advertised, union with enabled, never revokes), ETag handling, policy size limit, line diff, backup naming and pruning, auth-key request validation, text sanitising. |
| `admin_store.rs` | Disk side of the admin layer: one pending policy proposal per account (`policy-pending.json`, owner-only, atomic) and owner-only policy backups (`policy-backups/`, verified by reading back, last 20 kept); data-dir discovery for the headless MCP process. |
| `admin.rs` | `AdminHub` (all operations, used by IPC commands only) and `AgentAdmin` (the narrow agent-safe wrapper held by `McpState`). Checks the capability first, then fetches the credential from the keychain, then calls `tsadmin.rs`. A source-scan test fails if `mcp_server.rs` references a UI-only operation. |
| `credentials.rs` | `CredentialStore` over the OS keychain (macOS Keychain, Windows Credential Manager, Linux Secret Service through a pure-Rust client). Blocking calls; callers use `spawn_blocking`. |
| `diagnostics.rs` | Setup check: CLI present and recent enough (1.60.0 recommended), daemon reachable, permission to control it, sign-in state, operator, MCP port, keychain availability. |
| `operator.rs` | The Linux "operator" permission (control Tailscale without a password each time). Pure rules only: `OperatorStatus` (supported, OS user, whether a grant is needed, what the Permissions card shows). The commands that read the daemon and run the elevated grant live in `commands.rs` and `tailscale.rs`. |
| `pending_watch.rs` | Notices policy proposals in the shared app data folder, whichever process filed them, with every status read (file time and size first, content only when those changed). Each new proposal is announced once; those waiting since before the start are not. |
| `terminal.rs` | Opens a terminal window with `ssh <host>` for a device that offers Tailscale SSH. The web view sends a device ID only; the host comes from `insights::ssh_command` and is checked again. |
| `window_buttons.rs` | Linux AppImage only: reads the desktop's real titlebar button layout with the host's `gsettings` and hands it to GTK, because the bundled GTK copy defaults to a Close button only. Does nothing outside an AppImage. |
| `control_server.rs` | Pure rules for custom control servers (Headscale and similar): strict validation and normalisation of a `--login-server` address (https, or http for loopback only; no path, credentials, whitespace; length cap), whether a server is Tailscale's own service, the `ControlServer` shown per account, the admin-console links (none for a custom server), why the Tailscale-API live view does not apply, and which printed sign-in link may be opened automatically. `accounts.rs` stores the control URL learned from `ControlURL` of the connected account. |
| `metrics.rs` | `tailscale metrics print`: a tolerant Prometheus text parser that adds up bytes per path (direct or relayed) and dropped packets, and marks the harmless ones. Read-only. |
| `drive.rs` | Shared folders (Taildrive): parses `tailscale drive list` by its column rule, checks names and folders, refuses a name that is in use (Tailscale would replace the share) and reads every change back. Distinguishes "the tailnet policy does not allow it" from a missing permission. Never elevates: a share created as administrator would work with root's file access. |
| `certs.rs` | `tailscale cert`: only for this device's own names, into an existing folder. Tailscale writes the files; the private key never enters the app or its log. Never elevates. |
| `dns.rs` | `tailscale dns status` / `dns query`: pure parsers (JSON first, text second, raw text as the last resort), strict validation of the query name and record type, and the thin `TailscaleCli::dns_status` / `dns_query` wrappers. Read-only; `is_read_only` lets both run without elevation. |
| `bugreport.rs` | `tailscale bugreport [--diagnose]`: fixed arguments (no user text), ID extraction from either output stream. UI-only by design (not an MCP tool). |
| `cli.rs` | The app's own command line (`status`, `devices`, `ping`, `accounts`, `traffic`, `doctor`, `mcp`, `--help`, `--version`; `--json`). `parse` and the text and JSON output are pure and tested; `run` returns `None` when the window should open. Read-only. Control characters in names from other devices are removed before printing. On Windows it borrows the console it was started from. |
| `agent_schema.rs` | What each MCP tool says about itself: title, behaviour hints (`destructiveHint`, `idempotentHint`, `openWorldHint`), `outputSchema` for the tools agents build on, the opt-in list, and `json_result`, which returns every JSON result as text and as `structuredContent` (a list goes under `items`). A test compares each schema with what the code returns. |
| `mcp_server.rs` | Embedded axum HTTP server on `127.0.0.1:46382`, auth guard (bearer token, `Origin` and `Host` checks), JSON-RPC dispatch (`dispatch_with`; `run_tool` applies the agent controls and notes the call in the activity record), tool definitions, token creation, `write_private_file`, and the stdio transport. |
| `mcp_guide.rs` | What the server tells agents: the `initialize` instructions, the `tailscale://guide` resource (the embedded `skills/tailscale-manager-agent/SKILL.md`, one text for all three uses), the live read-only resources (`status`, `prefs`, `routes`, `serve`, `dns`, each backed by a read-only tool), the five prompts with validated arguments, and skill installation for Claude Code (`~/.claude/skills`) and the shared `~/.agents/skills` folder. A test fails if the guide names a tool that does not exist. |
| `agent_controls.rs` | What the person allows agents to do: `AgentControls` (read-only mode, switched-off tools), the pure `check` and `visible` rules, and `ControlStore` over `agent-controls.json` in the app data folder (owner-only, atomic, re-read when the file changes so the window and a headless `--mcp-stdio` process agree). The window's store *guards* its copy: it compares the file on every request, restores its own copy if the file was edited, deleted or corrupted, and the next `controls_now()` records an `altered` activity entry; a following store (the stdio process) only reads. Rust enforces it on every request; the page only edits it. |
| `agent_activity.rs` | A short record of what agents did: tool, time, write or read, outcome (done, failed, refused by the controls, or `altered` when the controls file was changed outside the app) a fixed failure category and argument names only, never values or results. `agent-activity.jsonl` in the app data folder (owner-only, writes guarded by the empty `agent-activity.lock`), trimmed to the last 300 entries above 256 KiB. Calls from the in-app tester are not recorded. |
| `serve.rs` | Tailscale Serve and Funnel. Pure functions: parse `serve status --json` into entries (HTTPS/HTTP proxies and path mounts, TCP and TLS-terminated TCP, file/text/redirect handlers, Funnel per host:port, foreground sessions, Services), strict validation (loopback targets only, ports, mount paths), argument builders, conflict planning, Funnel planning (exact public URL required), CLI version gate (1.60.0), and translation of CLI errors. Thin async wrappers run the CLI under a write lock, re-read, and verify. `Actor::Agent` (MCP) is a strict subset of `Actor::User` (app): no Funnel, no reset, no overwrite, no public entries. |
| `tailscale_update.rs` | Updates of the Tailscale client. Finds who owns the installed client (`Manager`: APT, DNF, Zypper, pacman, Homebrew formula or cask, winget, or unknown), asks that owner for the newest version and falls back to `tailscale version --upstream`. Upgrades only where one package can be upgraded safely without a terminal; otherwise returns the step to take (`advice`). Only a strictly newer version counts as an update. Queries time out after 30 s. |
| `app_update.rs` | Updates of this app. Classifies the install (AppImage, macOS app, Windows installer, Linux package, disk image, development, other) to decide whether it can replace itself; checks the signed release manifest through `tauri-plugin-updater` (about twice a day, or on demand); downloads with progress and signature verification; installs and restarts; remembers skipped and announced versions (`app-update.json`) and a "just updated" marker so the window reopens after a restart; sends one notification per version and feeds the tray entry. Publishes one `AppUpdateState` through the `app-update` event; the UI never infers anything. Tested end to end against a local release server (tampered package, downgrade attempt, unreachable server). |
| `debug_logger.rs` | `DebugLogger`: 500-entry in-memory ring buffer; emits `debug-log-event`. |

`build.rs` runs `tauri-build`. `tauri.conf.json` holds window, bundle and CSP settings.
`capabilities/default.json` grants the main window `core:event:default` only.

### Frontend: `src/`

| Path | Role |
| --- | --- |
| `main.ts`, `App.svelte` | Mounts the app; shell with the connection card, grouped navigation, status bar, file drops, global shortcuts and the debug console toggle. |
| `lib/nav.ts` | The page list shared by the sidebar, `Ctrl/Cmd 1-9` and `0` shortcuts and the command palette. |
| `lib/views/` | One file per page: `Overview`, `Devices`, `ExitNodes`, `Settings`, `Network`, `Accounts`, `Updates`, `Agents`, `Sharing`, `Policy`. |
| `lib/ui/` | Reusable pieces: `Dialog` (native `<dialog>`), `Menu`, `Toggle`, `Toasts`, `CopyButton`, `PageHeader`, `DebugConsole`, `AccountSwitcher`, `BrandMark`, `CommandPalette` (`Ctrl/Cmd K`), `SetupCheck`, `AppSettingsCard` ("This app"), `TailnetMap`, `DeviceInspector` (details beside the list), `SendDialog`, `LinePlot` and `TrafficReadings` (charts), `DeviceGlyph`. |
| `lib/state/` | Svelte 5 rune state: `app.svelte.ts` (status, theme, navigation, debug panel) and `toast.svelte.ts`. Status arrives from the `status-update` event; a 15 s watchdog refresh covers a stalled monitor, and accounts are re-read about every 30 s. |
| `lib/tauriApi.ts` | The only place that calls `invoke()` and `listen()`. Serves `mock.ts` data when not running inside Tauri. |
| `lib/types.ts` | TypeScript mirrors of the serialised Rust structs. |
| `lib/mock.ts` | Fictional tailnet for `npm run dev`. |
| `lib/platform.ts`, `lib/agentSnippets.ts` | The operating system the window runs on (⌘ or Ctrl labels) and the agent commands written for its shell (POSIX or PowerShell). Tested with vitest. |
| `lib/mapLayout.ts`, `lib/deviceKind.ts`, `lib/deviceRows.ts`, `lib/plot.ts` | Pure and tested: where devices sit on the map, which kind a device is, the rows of the device list and its CSV, chart scales and paths. |
| `lib/latest.ts`, `lib/links.ts` | Drops the answer of a request that a newer one replaced; opens links and reports a failure. |
| `lib/drafts.ts` | `followLive`: a text field that follows the live setting until the person edits it. |
| `lib/format.ts`, `lib/collections.ts` | Pure presentation helpers (bytes, durations, sorting). Tested with vitest (`npm test`, `src/**/*.test.ts`). |
| `styles/` | `tokens.css` (design tokens, light and dark), `base.css`, `layout.css`, `components.css`, `utilities.css`, imported through `index.css`. `scripts/check-tokens.mjs` verifies the light and dark token sets stay consistent and runs as part of `npm run check`. |

## Data flow

```mermaid
flowchart LR
  subgraph WebView["Web view (Svelte 5, presentation only)"]
    V["views / ui / state / command palette"] --> API["tauriApi.ts"]
    API -. "not in Tauri (npm run dev)" .-> MOCK["mock.ts (fictional data)"]
  end

  API -- "invoke(command, args)" --> CMD["commands.rs #[tauri::command]"]
  MON["monitor.rs (single shared poller)"] -- "events: status-update, status-error" --> API
  LOG["debug_logger.rs"] -- "event: debug-log-event" --> API
  OS_DROP["OS file drop"] -- "event: tauri://drag-drop" --> API

  subgraph Rust["Rust backend (Rust decides)"]
    CMD --> CLI["tailscale.rs (validate, then run)"]
    CMD --> ACC["accounts.rs"]
    CMD --> SET["settings.rs"]
    CMD --> UPD["tailscale_update.rs"]
    CMD --> APPUPD["app_update.rs"]
    CMD --> SERVE["serve.rs (Serve / Funnel rules)"] --> CLI
    CMD --> DIAG["diagnostics.rs"]
    CMD --> TSAPI["tsapi.rs (read-only API client)"]
    CMD --> CRED["credentials.rs"]
    MON -- "fast path (read-only)" --> LAPI["localapi.rs"]
    MON -- "fallback" --> CLI
    LAPI -- "IPN bus wakes monitor" --> MON
    MON --> INS["insights.rs"]
    MON --> EVT["events.rs"] --> NOTIF["desktop notifications"]
    MON --> TRAYM["tray.rs"]
    TRAYM -- "menu actions" --> CMD
    MCP["mcp_server.rs (axum 127.0.0.1:46382, or stdio)"] --> CLI
    CLI --> LOG
    ACC --> FILE1[("accounts.json (owner-only)")]
    SET --> FILE3[("settings.json (owner-only)")]
    MCP --> FILE2[("mcp-token (owner-only)")]
    CRED --> KC[("OS keychain: API credentials")]
  end

  CLI -- "argument vector, no shell" --> TS["tailscale CLI"]
  CLI -- "pkexec / osascript / UAC (allow-listed args)" --> TS
  TS --> D["tailscaled"]
  LAPI -- "Unix socket (Linux)" --> D
  TSAPI -- "HTTPS, Authorization header" --> TSCLOUD["api.tailscale.com"]
  AGENT["AI agent / curl"] -- "HTTP + Bearer token" --> MCP
  UPD -- "apt / brew / winget" --> PM["system package manager"]
```

Typical read: the monitor reads status through LocalAPI (or the CLI as a fallback), parses it,
derives insights, throttle-saves a snapshot of the active account, decides on notifications,
updates the tray, and emits `status-update`; the web view just renders the bundle. A view that
needs the latest value calls `get_status_bundle` (cached) or `refresh_status` (forced). A write
goes through a command and the CLI, is validated first, rejected with an error string if any value
is unsafe, and wakes the monitor so the UI updates without waiting for the next poll.

Live view of another account: the user saves a read-only credential (`set_account_api`). Rust
validates it against the API, stores it in the keychain and sets `api_enabled` in `accounts.json`.
`refresh_live_accounts` then reads that account's devices through `tsapi.rs` and saves them as a
snapshot with `source = "api"`, which the Devices and Accounts pages label "via API".

## IPC commands

Generated from the `#[tauri::command]` functions in `src-tauri/src/commands.rs` (96 commands, all
registered in `tauri::generate_handler!` in `lib.rs`). The frontend passes arguments in camelCase
(`filePath`); Tauri maps them to the snake_case parameters below. Fallible commands return
`Result<T, String>`; the error string is shown to the user.

| Command | Arguments | Returns | What it does (CLI call) |
| --- | --- | --- | --- |
| `get_waiting_files` | none | `Vec<WaitingFile>` | The Taildrop inbox as last read by the monitor (also pushed as the `files-waiting` event). |
| `get_favorites` / `set_favorite` | none / `id`, `favorite` | `Vec<String>` | Starred device IDs; stars or unstars one. |
| `get_status_bundle` | none | `StatusBundle` | Latest status from the shared monitor (one fetch if nothing is cached yet). |
| `refresh_status` | none | `StatusBundle` | Forces a fresh read now (LocalAPI, else `tailscale status --json`) through the monitor, so notifications, snapshots and the tray stay in step. |
| `get_history` | none | `Vec<HistoryEntry>` | What happened on the tailnet since the app started, newest first (`id`, `at`, `kind`, `tone`, `text`, `peer`). |
| `get_prefs` | none | `TailscalePrefs` | Live preferences: LocalAPI `prefs` where it works, else `tailscale debug prefs`. |
| `get_netcheck` | none | `NetcheckResult` | `tailscale netcheck --format=json`. |
| `get_derp_regions` | none | `Vec<DerpRegion>` | `tailscale debug derp-map` (region names). |
| `run_diagnostics` | none | `Diagnostics` | Setup check (CLI, version, daemon, permissions, sign-in, operator, MCP port, and a read-only keychain probe). |
| `tailscale_up` | `opts: TailscaleUpOptions` | `String` | `tailscale up` with validated flags. |
| `tailscale_down` | none | `String` | `tailscale down`. |
| `tailscale_set` | `opts: TailscaleSetOptions` | `String` | `tailscale set` with only the supplied, validated flags. |
| `suggest_exit_node` | none | `Option<String>` | `tailscale exit-node suggest`; `None` when there is no suggestion. |
| `tailscale_logout` | none | `String` | `tailscale logout`. |
| `grant_operator` | none | `String` | Elevated `tailscale set --operator=<current user>` (Linux). |
| `get_operator_status` | none | `OperatorStatus` | Whether this user can already control Tailscale without a password prompt (Linux only; the Accounts page draws the Permissions card from it, and hides it elsewhere). |
| `toggle_connection_cmd` | none | `()` | Connects when off, disconnects when on: the same action as the tray item. |
| `get_lock_status` | none | `String` | `tailscale lock status --json`. |
| `get_serve_status` | none | `String` | `tailscale serve status --json`. |
| `get_funnel_status` | none | `String` | `tailscale funnel status --json`. |
| `send_file` | `target`, `file_path` | `String` | Taildrop: `tailscale file cp <file> <target>:`. |
| `pick_files` | none | `Vec<String>` | System file chooser (several files); empty when cancelled. |
| `pick_folder` | none | `Option<String>` | System folder chooser; `null` when cancelled. |
| `open_ssh` | `id` | `()` | Opens a terminal with `ssh <host>` for the device with this ID, if it offers Tailscale SSH. |
| `receive_files` | none | `Vec<String>` | `tailscale file get --conflict=rename <Downloads>`; returns the new file names. |
| `ping_peer` | `target` | `PingResult` | `tailscale ping --c=3 --until-direct=false --timeout=5s <target>`. |
| `generate_auth_url` | none | `String` (URL) | Browser sign-in for a signed-out device (`tailscale up`); keeps the pending process so it can be cancelled. |
| `add_account` | `login_server?` | `String` (URL) | `tailscale login [--login-server=<url>]` for an additional account, keeping the current one signed in. The optional control-server address is validated in Rust first (`control_server.rs`). |
| `cancel_login` | none | `()` | Drops the pending sign-in process. |
| `list_accounts` | none | `Vec<AccountView>` | `tailscale switch --list --json` merged with labels and snapshot summaries. |
| `get_account_snapshots` | none | `HashMap<String, Snapshot>` | Reads stored per-account device snapshots (no CLI call). |
| `switch_account` | `id` | `String` | Snapshots the outgoing account, then `tailscale switch <id>`. |
| `remove_account` | `id` | `String` | `tailscale switch remove <id>`; forgets the stored label and snapshot. |
| `set_account_label` | `key`, `label` | `()` | Stores a friendly label (length-limited) in `accounts.json`. |
| `set_account_api` | `key`, `input: ApiCredentialInput` (`kind` = `api_key` or `oauth`, `secret`, `client_id?`) | `ApiCheckView` (device and online counts) | Validates the credential against the Tailscale API, stores it in the OS keychain and sets `api_enabled` for the account. |
| `remove_account_api` | `key` | `()` | Deletes the stored credential, clears the API token cache and clears `api_enabled`. |
| `refresh_live_accounts` | none | `Vec<LiveRefresh>` | For every non-connected account with a credential, reads its devices through the API and saves them as an `api` snapshot; reports per-account success or error. |
| `get_app_settings` | none | `AppSettingsView` | App settings plus whether the OS login item really exists. |
| `set_app_settings` | `settings: AppSettings` | `AppSettingsView` | Saves `settings.json` and enables or disables launch at login. |
| `test_notification` | none | none | Shows a test desktop notification. |
| `check_update` | none | `UpdateCheckResult` (adds `manager`, `can_upgrade`, `advice`) | `tailscale version`, the owning package manager, and `tailscale version --upstream --json` as the fallback (the Tailscale client, not this app). |
| `get_app_update` | none | `AppUpdateState` | Current state of this app's updates. |
| `check_app_update` | none | `AppUpdateState` | User-initiated check; failures are reported in the state. |
| `download_app_update` | none | `AppUpdateState` | Downloads and verifies the offered package; progress arrives as `app-update` events. Refused when this install cannot replace itself. |
| `install_app_update` | none | `()` | Installs the verified package and restarts; only returns when it failed. |
| `skip_app_update` | `version` | `AppUpdateState` | Stops offering and notifying about that version. |
| `dismiss_app_update_notice` | none | `AppUpdateState` | Clears the one-session "updated from" banner. |
| `upgrade_tailscale` | none | `String` | Elevated package-manager upgrade (apt via pkexec, brew, winget via UAC). |
| `open_url` | `url` | `()` | Opens an `https://` URL in the system browser; anything else is refused. |
| `get_debug_logs` | none | `Vec<LogEntry>` | Returns the ring buffer. |
| `clear_debug_logs` | none | none | Clears the ring buffer. |
| `get_mcp_info` | none | `McpInfo` (endpoint, port, token, listening, error, program) | What the AI agents page shows. `program` is the path that starts this copy (the AppImage file, not its temporary mount). |
| `rotate_mcp_token` | none | `McpInfo` | Replaces the bearer token, in the file first and then in memory; the old one stops working at once. |
| `mcp_local_call` | `method`, `params?` | JSON-RPC response | Runs a JSON-RPC request in process for the tool tester (no HTTP, no token). |
| `list_all_mcp_tools` | none | JSON array of tool definitions | Every tool, including ones switched off, so the page can switch them back on (`tools/list` over MCP shows only what the controls allow). |
| `get_agent_controls` | none | `{read_only, disabled_tools}` | Read-only mode and the list of switched-off tools. |
| `set_agent_controls` | `read_only`, `disabled_tools`, `enabled_tools` | `{read_only, disabled_tools, enabled_tools, opt_in_tools}` | Saves them; unknown tool names are dropped. Takes effect on the next agent request, in this process and in a `--mcp-stdio` one. |
| `get_agent_activity` | `limit?` | `Entry[]` | The recent agent calls, newest first (argument names only). |
| `clear_agent_activity` | none | none | Empties the record. |
| `get_agent_skill_status` | none | `SkillStatus[]` (target, label, path, state) | Whether the usage skill is missing, current or different for Claude Code and for the shared agents folder. |
| `install_agent_skill` | `target` | `SkillStatus[]` | Writes (or updates) `SKILL.md` for that target and reads the state back. |
| `get_dns_status` | none | `DnsStatus` | `tailscale dns status --json`, else `tailscale dns status` (text); `source` is `json`, `text` or `raw`. |
| `dns_query` | `name`, `record_type?` | `DnsQueryResult` | `tailscale dns query --json <name> [type]` (retried once without `--json` on old clients). Name and type validated first. |
| `create_bug_report` | `diagnose` | `BugReport` (`id`, `diagnose`) | `tailscale bugreport [--diagnose]`. Only after the confirmation dialog. |

`list_accounts` additionally learns the connected account's control server (`ControlURL` from the preferences) and `AccountView` carries `control` (`known`, `custom`, `url`, `host`), `admin_console` (links, `null` for a custom server) and `live_view_blocked` (reason, or `null`). `set_account_api` refuses accounts on a custom control server.
| `get_client_metrics` | none | `Metrics` | `tailscale metrics print`, parsed in `metrics.rs`. Needs client 1.78 or newer. |
| `drive_get` | none | `DriveView` | `tailscale status --json --peers=false` for the node attributes, then `drive list` when sharing is allowed. |
| `drive_share` | `name`, `path` | `DriveView` | `tailscale drive share <name> <path>` after the checks in `drive.rs`; read back. |
| `drive_rename` | `old_name`, `new_name` | `DriveView` | `tailscale drive rename`; read back. |
| `drive_unshare` | `name` | `DriveView` | `tailscale drive unshare`; read back. |
| `cert_get` | none | `CertView` | `CertDomains` from the status. |
| `cert_save` | `domain`, `folder` | `SavedCert` | `tailscale cert --cert-file=... --key-file=... <domain>` (up to two minutes). Returns the two paths only. |
| `serve_get` | none | `ServeView` | `tailscale version` and `serve status --json`, parsed in `serve.rs`. |
| `serve_add` | `request: AddRequest` | `ServeView` | Validated `tailscale serve --yes --bg --<mode>=<port> [--set-path=<p>] <loopback target>`; tailnet only. |
| `serve_remove` | `entry: EntryRef` | `ServeView` | `tailscale serve --yes --<mode>=<port> [--set-path=<p>] off`. |
| `serve_reset` | none | `ServeView` | `tailscale serve reset` (the UI asks first). |
| `serve_set_funnel` | `entry`, `enable`, `confirm_url?` | `ServeView` | Enable: `tailscale funnel --yes --bg --https=<port> ... <target>`, only when `confirm_url` equals the computed public address. Disable: re-applies the entry with `serve`. Both are read back and verified. |

Admin layer commands (all in `commands.rs`; each refuses before any network call when its capability is off):

| Command | Arguments | Returns | What it does |
| --- | --- | --- | --- |
| `get_admin_settings` | none | map account key to flags | Credential present and the four capability flags per account. |
| `get_admin_scopes` | none | `ScopeRow[]` | OAuth scopes per capability (the UI renders them from here). |
| `set_admin_credential` | `key`, `input` | `AdminCheck` | Checks a credential (API token or OAuth client), saves it to the keychain, flags it on with every capability off. |
| `remove_admin_credential` | `key` | none | Deletes the keychain item, clears flags and a pending proposal. |
| `set_admin_capabilities` | `key`, `caps` | `AdminSettings` | Normalised in Rust: no credential means all off, no "read" means no write capability. |
| `check_admin_access` | `key` | `AdminCheck` | Tries the reads for real; compares write scopes with an OAuth client's reported scopes. |
| `admin_list_devices` | `key` | `DevicesResult` | Devices with advertised, enabled and pending routes. |
| `admin_approve_routes` | `key`, `device`, `routes` | `RouteApproval` | Approves routes the device currently advertises (subset enforced live). |
| `admin_get_policy`, `admin_validate_policy` | `key` (, `policy`) | `PolicyView`, `ValidationView` | Reads the policy with its ETag; validates text with Tailscale. |
| `admin_get_pending`, `admin_pending_accounts` | `key`; none | `PendingView`; keys | The pending proposal with diff and stale flag; accounts that have one. |
| `admin_reject_pending` | `key`, `id` | none | Discards the proposal. |
| `admin_apply_pending` | `key`, `id` | `ApplyResult` | Re-reads, refuses if the ETag moved, backs up, writes with `If-Match`. |
| `admin_authorize_device`, `admin_expire_device`, `admin_delete_device` | `key`, `nodeId` | none | Window-only device actions (the UI asks for confirmation first). |
| `admin_set_device_tags` | `key`, `nodeId`, `tags` | none | Replaces a device's tags. |
| `admin_create_auth_key` | `key`, `request` | `AuthKeyCreated` | One-day single-use default, up to 90 days; the key is returned once, never stored or logged. |

To regenerate this list after a change:

```bash
grep -A2 '#\[tauri::command\]' src-tauri/src/commands.rs | grep -E 'fn [a-z_]+'
```

### MCP interface (not IPC)

- HTTP: `POST /mcp` (JSON-RPC 2.0, protocol `2025-11-25`, `2025-06-18` or `2024-11-05`, negotiated in `initialize`), `GET /mcp`, `GET /api/status` and
  `GET /api/peers` require the bearer token. Both follow the agent controls and are recorded like `get_status` and `list_peers`. `GET /` is an unauthenticated liveness probe.
- stdio: `tailscale-manager --mcp-stdio` serves the same JSON-RPC methods over stdin/stdout, one
  message per line, with no window and no token (the parent process owns the pipes). CI starts the built
  program this way on all three systems (`scripts/mcp-stdio-smoke.mjs`).
- Read-only tools: `get_status`, `list_peers`, `get_metrics`, `list_drive_shares`, `list_accounts`, `get_prefs`, `list_routes`, `whois`, `ping`, `get_serve_status`, `get_serve_config`, `get_dns_status`, `dns_query`, `suggest_exit_node`, `run_netcheck`, `run_diagnostics`, `get_derp_regions`, `get_lock_status`, `get_logs`.
- Write tools: `connect`, `disconnect`, `switch_account`, `set_exit_node`, `set_prefs`, `serve_proxy`, `serve_remove`, `send_file`. `send_file` is hidden and refused until the person switches it on, and `agent_tools::sendable_file` limits it to ordinary files in the home folder. No tool exposes Funnel or reset-all; a test asserts it.
- `serve.rs` holds the rules for the Serve tools (see its module row); `mcp_server.rs` passes `Actor::Agent`.
- Admin tools (only when admin access is switched on for an account; refused before any network call otherwise): `list_admin_devices`, `get_policy`, `validate_policy` (read-only) and `approve_routes`, `propose_policy` (change state). `propose_policy` files a pending change; only the window can apply it.
- `tool_definitions()` is the single source of the tool list. Every entry carries the standard `annotations.readOnlyHint`; the AI agents page reads it (through `list_all_mcp_tools`) instead of keeping its own copy. Over MCP, `tools/list` shows only what the agent controls allow, and `tools/call` refuses the rest, so a client that ignores the list is still held to it.
- Besides tools the server answers `initialize` with `instructions` and the `resources` and `prompts` capabilities (`resources/list`, `resources/read`, `prompts/list`, `prompts/get`; see the `mcp_guide.rs` row). Resource and prompt text comes from one embedded guide, so the guide, the installed skill and the instructions cannot drift apart.
- Agent controls are a soft limit: the settings file belongs to the same user as an agent that can edit files, so they keep a well-behaved agent inside the lines but are not a sandbox.
- `agent_tools.rs` holds the pure rules (no I/O): which settings `set_prefs` may change (an allow-list), CIDR validation, merging requested subnet routes with an existing exit-node offer (`--advertise-routes` replaces the whole list), the read-back comparison, and the presentation of preferences and routes. `mcp_server.rs` only runs the CLI calls around them.

## Events

| Event | Direction | Payload | Use |
| --- | --- | --- | --- |
| `status-update` | Rust to web view | `StatusBundle` | Emitted by the monitor after each successful poll; the UI applies it instead of polling. |
| `history-update` | Rust to web view | `Vec<HistoryEntry>` | The whole history, newest first, whenever something was added. |
| `files-waiting` | Rust to web view | `Vec<WaitingFile>` | Emitted when the Taildrop inbox listing changes (badge on Receive files, nav dot, palette entry). |
| `status-error` | Rust to web view | error string | Emitted when a poll fails. |
| `app-update` | Rust to web view | `AppUpdateState` | Every change of this app's update state (checking, available, download progress, ready, failed). |
| `navigate` | Rust to web view | page id | The tray's update entry opens the Updates page. |
| `debug-log-event` | Rust to web view | `LogEntry` | Live Debug console. |
| `admin-pending` | Rust to web view | none | A policy proposal was filed or cleared; the Policy page and nav dot re-read it (they also poll every 10 s, because the proposing MCP process may be headless). |
| `tauri://drag-drop` | Tauri core to web view | `{ paths: string[] }` | Dropping files on the Devices page starts a Taildrop send. |

`tauriApi.ts` subscribes to these events. The web view is granted `core:event:allow-listen` and `allow-unlisten` only; the updater plugin is used from Rust and exposes nothing to the window.

## Files written to disk

`<config dir>` and `<data dir>` are Tauri's `app_config_dir` and `app_data_dir` for the
identifier `com.imyourboyroy.tailscale-manager` (on Linux, `~/.config/...` and `~/.local/share/...`).

| File | Content | Permissions and handling |
| --- | --- | --- |
| `<config dir>/mcp-token` | 64 hex characters (256-bit bearer token) | Created owner-only (`0600`) on Unix; regenerated if missing or shorter than 32 characters. |
| `<config dir>/settings.json` | App settings: launch at login, start minimised, close to tray, notification toggles, automatic update checks | Owner-only, atomic write. No secrets. |
| `<config dir>/favorites.json` | Stable node IDs of starred devices | Owner-only, atomic write. No names, addresses or keys. |
| `<config dir>/app-update.json` | The version the user skipped and the version already announced by notification | Owner-only, atomic write. No secrets. |
| `<config dir>/update-marker.json` | Written just before an update installs (from and to versions), read and deleted on the next start | Short-lived; a failed install leaves nothing behind. |
| `<data dir>/policy-pending.json` | At most one pending policy proposal per account (text, diff base ETag, note, id). Written by the MCP process, read by the window. | Owner-only, atomic write. Contains policy text, no secrets. |
| `<data dir>/policy-backups/<account>-<hash>-<UTC time>.hujson` | The policy as it was just before each apply | Directory `0700`, files `0600`, read back after writing, last 20 per account kept. Written before the policy is sent; a failed backup aborts the apply. |
| `<data dir>/accounts.json` | Account labels, an `api_enabled` flag per account, and per-account device snapshots (local or via API) | Owner-only; written to a temporary file and renamed so a crash cannot leave a half-written store. Device names and addresses of your own tailnets only; no keys, tokens or passwords. |
| OS keychain item `admin-access\|<account key>` | The optional write-capable admin credential per account (distinct from the live-view one) | Managed by the OS keychain, never a file; never logged, serialized or returned over IPC or MCP. Capability flags (not secrets) are in `accounts.json`. |
| OS keychain item | The optional API credential per account (service `com.imyourboyroy.tailscale-manager`, user = the account key) | Managed by the OS keychain, never a file. Created only when you enable the live view; removed when you turn it off. |
| Window state | Window position and size (window-state plugin) | Written by the plugin to the app config directory; format and exact path not inspected in this review. |
| Login item | OS autostart entry (autostart plugin) | Created only when "launch at login" is enabled: XDG autostart on Linux, LaunchAgent on macOS, registry run key on Windows (expected; untested). |
| Web view local storage | Theme, last page, sidebar state | Managed by the web view. |

The application never writes to Tailscale's own state. `receive_files` moves Taildrop files into
the user's Downloads folder on request.

## Security model

Full policy and reporting instructions are in [SECURITY.md](../SECURITY.md). The design rules:

1. **Changes go through the CLI only.** The app shells out to the official client with an
   argument vector (never a shell string). The daemon's own authorisation (operator, root) applies.
   The LocalAPI client is read-only by design; mutations stay on the validated CLI path.
2. **Validate, never escape.** `validate_target` and `validate_charset` restrict every value that
   becomes a CLI argument to a narrow character set and refuse a leading `-`. Elevated calls
   additionally require every argument to match `[A-Za-z0-9._:/=,@+-]`; because the macOS and
   Windows helpers re-parse a string, anything else is refused instead of quoted.
3. **Fixed elevation.** Package upgrades elevate constant command strings only.
4. **MCP is local, authenticated and browser-hostile.** Loopback bind; bearer token compared in
   constant time; `Origin` header present means refuse; `Host` must be a loopback name; no CORS.
   The in-app tool tester bypasses HTTP entirely and needs no token. The stdio transport has no
   token because only the launching process can reach it.
5. **No passwords, minimal secrets.** Sign-in happens in the browser through `tailscale login`.
   Secrets the app handles: the MCP token (owner-only file) and the optional API credential
   (OS keychain only). Auth keys are masked in logs.
6. **API credential handling** (`tsapi.rs`, `credentials.rs`): secrets are sent only in the
   `Authorization` header or the OAuth token request body, never in a URL; `Debug` output is
   redacted; error text is fixed and never contains the credential or server text; redirects are
   not followed; only the fixed base URL `https://api.tailscale.com` is used (plain `http` is
   refused except for loopback in tests); the web layer never stores or logs the secret.
7. **Least privilege in the web view.** `core:event:default` only, https-only link opener, and a
   CSP in `tauri.conf.json` without `unsafe-inline` for styles or scripts.
8. **Honest data.** Data for inactive accounts is labelled as a snapshot or as read via the API,
   with its age; the daemon only reports the active account live.
