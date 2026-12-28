# Changelog

All notable changes to this project are documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and this project
adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

### Added

- **A new window.** Connection card with its switch, grouped navigation, a status bar with live traffic on every page, and redrawn light and dark themes with real depth. Appearance (System, Light, Dark) is also under Settings.
- **A live map of your tailnet** on the Overview: every device, and whether it is reached directly, through a relay, or is idle or offline.
- **Traffic right now**, in total and per device, with a chart of the last minutes.
- **History**: devices coming and going, direct or relayed, exit node, connection and account changes since the app started. Kept in memory only.
- **A details panel beside the device list** instead of a dialog, with a latency chart while you ping. Arrow keys move through the list, `Esc` closes the panel.
- **Open SSH in a terminal** for devices running Tailscale SSH (row menu, details panel, command palette).
- **File and folder choosers** for sending files, sharing folders and saving certificates. Files can be dropped on a device in the list.
- **Copy the device list as CSV.**
- **A notification when an agent proposes a policy change**, also when it came from a `--mcp-stdio` process.
- **Right-click menus that belong to the app.** The web page menu (Reload, Back, Inspect) is gone. Right-clicking a device row offers Ping, Copy IP address, Copy name, Send file, Use as exit node and Add to or Remove from favourites; selected text offers Copy; a Sharing row offers Copy address; every page offers Refresh, the Connect/Disconnect and page-specific actions (Receive waiting files, Stop using exit node, Check for updates) and the command palette. Text fields keep their own Cut, Copy and Paste menu. In a development build, Shift + right-click still shows the web menu.
- **Opening screen and notice.** The window paints an "Opening" screen in your theme the moment it loads, and a short "Opening Tailscale Manager" notification appears when you start the app by hand (not for the login item). The notice can be turned off under Notifications, Opening notice.
- **Agent layer for the MCP server.** The `initialize` reply now carries instructions (the safe-use rules), and the server offers resources (`tailscale://guide`, `status`, `prefs`, `routes`, `serve`, `dns`) and five prompt workflows (diagnose connectivity, advertise a subnet route, use an exit node, share a local service, review a policy change) with validated arguments.
- **Agent usage skill** (`skills/tailscale-manager-agent`), embedded in the app and installable from AI agents, Teach your agent, for Claude Code or the shared `~/.agents` folder.
- **Agent controls.** Read-only mode, a per-tool switch, and a Recent activity list (tool, time, outcome; argument names only, never values). Enforced in Rust for HTTP and `--mcp-stdio`.
- **Agent controls are honest about their limit.** The AI agents page says they are a guard rail, not a sandbox; `SECURITY.md` and the README say what they do and do not stop. While the window is open it keeps its own copy of the controls, restores the file if something else edits, deletes or corrupts it, and shows "Settings changed outside the app" under Recent activity (a `--mcp-stdio` process started by the agent's own client cannot be protected this way).
- **Three read-only MCP tools:** `run_diagnostics`, `get_derp_regions` and `get_lock_status` (agents could not see what the window shows).
- **About** (sidebar footer, or the command palette): version, a short description with the not-affiliated notice, and links to the author's website (imyourboyroy.com), GitHub profile, the source and releases, and the issue tracker. Package metadata now carries the same homepage, repository and MIT license.
- **This device** is listed first on the Devices page, with a badge (no ping, send or forget on it).
- **Tailscale client updates beyond APT, Homebrew and winget.** The Updates page says who manages the installed client, also upgrades through DNF and Zypper, and shows the exact step for pacman, the Homebrew cask, the App Store and other installs. When the package manager cannot name a version it asks Tailscale itself.
- **Replace the agent token** on the AI agents page; the old one stops working at once.
- **Agent commands for your own shell.** PowerShell commands on Windows, the full program path for an AppImage, macOS or Windows, and a button that copies the line that sets the token.
- **`Ctrl/⌘ 0`** opens the tenth page (Policy); shortcuts are labelled ⌘ on a Mac.
- **Shared folders** (Taildrive) on the Sharing page: share, rename and stop sharing folders, with a policy example when your tailnet does not allow it yet.
- **HTTPS certificate files** for your own web server, also on the Sharing page.
- **Traffic** on the Network page: how much went directly or through a relay, and dropped packets. Agents get it as `get_metrics`, and shared folders as `list_drive_shares` (both read-only).
- **A command line**: `tailscale-manager status`, `devices`, `ping`, `accounts`, `traffic` and `doctor`, with `--json` and meaningful exit codes, plus `--help` and `--version`. Read-only; no window opens.
- **Agents can send files** with the new `send_file` tool, off until you allow it and limited to ordinary files in your home folder.
- **Richer MCP tools**: results as structured data with a described shape, a title for each tool, and hints saying which ones can disrupt a connection, so clients can ask first. `list_peers` can be narrowed with `online_only` and `search`.
- README: contents, status and a troubleshooting table. CI now starts the built program with `--mcp-stdio` on Linux, macOS and Windows.

### Fixed

- **Agents: `whois` rejected device names**, although it said it accepted them. Names are now looked up first.
- **Agents: relay latency was missing or unreadable.** `run_netcheck` gives milliseconds with region names, nearest first; `get_derp_regions` no longer claims to include latency.
- **Agents are told at once when read-only mode is on**, and refusals say where a person can turn it off.
- **A security advisory in a dependency** (`zbus`, RUSTSEC-2026-0724: a D-Bus message could cut the app off from the desktop) is closed by updating it.
- **Signing in could give control of Tailscale to the wrong user.** When the system did not say who was running the app, Linux sign-in granted the operator permission to a user literally named `user`. The app now asks the system for the account name and leaves the permission alone when it cannot tell.
- **The Permissions card showed a blank user name** in the same situation.
- **The device list drew names over addresses in a small window.** System, Traffic, Last active and tag labels now step aside (they remain in each device's details), and a long name ends in an ellipsis.
- **Network showed two different "home relays".** It now names the relay in use, and mentions the fastest one only when they differ.
- **An account named after its email address was listed twice** in the same row.
- **The app could freeze** when the tray menu was used while the status was being updated.
- **The tray no longer claims "Connected" when Tailscale cannot be reached**, and follows account changes at once.
- **Connection notifications were missed or false** when Tailscale passed through "Starting"; leaving the tailnet is no longer reported as an exit node failure.
- **Signing in waits long enough for a slow sign-in link** and says so when none comes, instead of opening a general web page.
- **A password prompt appears only when a password helps**, and moving files never runs as administrator.
- **Agents: `connect` with an exit node failed on devices with other changed settings.** It now connects first and then sets the exit node.
- **Agents: `/api/status` and `/api/peers` ignored the agent controls**; both now follow them and are recorded.
- **Agents: one slow tool no longer blocks a `--mcp-stdio` client**, changes run one at a time, and a change finishes and is recorded even when the client hangs up.
- **The agent activity record could repeat what a caller sent** inside an error message; it now keeps a fixed category only.
- **Sharing `/docs/` silently replaced `/docs`**; this now counts as the same entry.
- **An applied policy is reported as applied** even if tidying up afterwards fails, and pruning old policy backups cannot touch those of an account with a similar name.
- **A failed app update can be retried** without downloading it again.
- **Pages could show another account's data** after switching account while something was loading.
- **Sending a file: large files are no longer stopped after two minutes**, and a failed send says plainly that the device is offline, unreachable or unknown.
- The Permissions card ("Control Tailscale without root") now shows **Granted** when your user is already the operator, instead of an always-available Grant button that did nothing visible. Granting reads the result back and says if it did not take effect. The card is hidden on macOS and Windows, where the permission does not exist.
- **macOS: commands no longer open the Tailscale window.** The CLI inside `Tailscale.app` is told to act as the command line, and Homebrew is found when the app is opened from Finder.
- **Windows: a refused or failed administrator command is reported as such.** It used to look successful.
- **Windows builds shipped the agent guide with its file header**, because the checkout changed line endings. Line endings are now fixed for every platform.
- **Linux AppImage: programs the app starts no longer inherit the bundle's own libraries**, which could break the system tools it calls.
- **Client updates never offer an older version**, and a dismissed administrator prompt says that nothing was changed.
- **Agents could switch on Tailscale SSH through `connect`**, although SSH is meant to be your choice only. That argument is now refused.
- `run_diagnostics` no longer reports the agent server as a problem to an agent that started the server itself.
- A mistyped command-line option opened the window; it is now an error with a hint.
- **Settings do not guess.** Switches are locked, with a Try again button, while this device's preferences cannot be read, and unsaved text no longer carries over to another account.
- The MCP server retries its port every 10 seconds when another program holds it, agrees on a protocol version with the client, and answers event-stream requests the way clients expect.
- Pages no longer scroll sideways in a small window (Devices, Accounts).

### Changed

- Dependencies refreshed (Tauri 2.13, Svelte 5.63, Vite 8.4, Tokio 1.55), and the Linux keychain library moved to version 2. Saved credentials stay readable.
- Status updates cost less: unchanged readings no longer redraw the window or rebuild the tray menu.

## [1.1.1] - 2026-12-09

### Fixed

- **Linux AppImage: the window showed only a Close button.** The AppImage carries its own copy of GTK, whose default titlebar layout is Close only, while desktops such as Ubuntu's set minimize and maximize through an override the bundle cannot see. The app now reads the layout the desktop really uses (the host's `gsettings`) and applies it, only when running from an AppImage. `.deb` and `.rpm` installs were not affected.

## [1.1.0] - 2026-12-08

A large feature release. Everything below was tested with unit tests, fixtures and stand-in servers
(and, where noted, read-only commands on a real Linux machine). **None of it has been run against a
real Headscale server, the real Tailscale admin API, a real incoming Taildrop file, the tray menu
or Funnel**, and macOS and Windows behaviour comes from CI only. Treat the admin, Sharing and
control-server features as new.

### Added

- **Taildrop awareness**: files waiting in this device's Taildrop inbox are detected (LocalAPI `GET /localapi/v0/files/` on Linux, otherwise `tailscale debug localapi GET /localapi/v0/files/`, read at most every 30 s) and announced with one desktop notification per arrival ("N files waiting from Taildrop", batched so a stream of files does not flood; new **Taildrop files** toggle under Notifications, on by default). The tray gets **Receive N waiting files**, the Devices page shows a count on **Receive files** and a dot on its navigation entry, and the command palette offers the same action. Detecting never moves a file; receiving stays your action.
- **Tray quick actions**: an **Exit node** submenu (Tailscale's suggested node first, then online nodes, then offline ones, at most 10, "None" clears) and **Copy this device's IP** (uses the OS clipboard tool: `pbcopy`, `clip`, or `wl-copy` / `xclip` / `xsel` on Linux; the address is shown in a notification if none is available).
- **Command palette** commands per device: Ping, Copy IP, Copy name, Send file to (opens the send dialog), Use as exit node, plus Stop using exit node and Receive waiting files.
- **Devices page**: star favourite devices (kept by stable node ID in `favorites.json`, listed first), filter chips with counts (All, Online, Offline, Exit nodes, Subnet routers, Tagged), and a row menu with **Copy SSH command** for devices that run Tailscale SSH, Copy IP address and Ping.
- **More for AI agents** over MCP: `get_prefs`, `list_routes`, `whois`, `ping`, `get_serve_status` and `suggest_exit_node` (read-only), and `set_prefs` (changes `accept_routes`, `accept_dns`, `advertise_exit_node`, `exit_node_allow_lan_access`, `shields_up` and `subnet_routes` on this device). Subnet ranges are validated, an existing exit-node offer is kept, and the result reads the settings back and reports anything that did not apply. SSH, the web client, the hostname and update settings are deliberately not available to agents.

- **Custom control server (Headscale and similar)**: Accounts, Add account, **Advanced: control server** signs in with `tailscale login --login-server=<url>`. The address is validated in Rust (https, or http for localhost only; no path, credentials or whitespace; length cap). The Accounts page shows which control server an account uses (learned from `ControlURL` while the account is connected). For a custom server the Tailscale admin-console shortcuts are hidden, the live view of other accounts is refused with an explanation, and the setup check names the server. The sign-in link is never replaced by Tailscale's login page. Tested with unit tests and a stand-in script only, not against a real Headscale server.
- **DNS card** on the Network page (`tailscale dns status`: Tailscale DNS, MagicDNS, resolvers, split DNS, fallback resolvers, search domains) and a name lookup tester (`tailscale dns query`), with MCP tools `get_dns_status` and `dns_query` (read-only, no elevation). Output is read as JSON first and text second; an unrecognised format is shown as raw text.
- **Bug report ID**: Updates, Create bug report runs `tailscale bugreport` (optionally `--diagnose`) after a confirmation that says what it does, and offers a copy button. Not available to agents.
- **Sharing page** (`Ctrl/Cmd 9`): a Serve and Funnel editor. Lists what the device shares (parsed from `tailscale serve status --json`: HTTPS/HTTP proxies, path mounts, TCP and TLS-terminated TCP forwards, files, text, Funnel state, foreground sessions), adds a share of a loopback service, removes one, resets all, and switches Funnel for an HTTPS entry behind a dialog that names the exact public address and needs an acknowledgement. Errors from the CLI are explained (HTTPS certificates, Funnel policy, operator permission, port in use); a Tailscale older than 1.60.0 is reported. Serve and Funnel commands never go through the elevation prompt.
  Verification: parser and rules are unit-tested with fixture JSON, and the add, remove, Funnel and reset flows are tested against a stand-in `tailscale` script. Against the real CLI (Linux, Tailscale 1.106.4) only one tailnet-only plain-HTTP share of a throwaway loopback port was added, listed and removed (`cargo test live_serve -- --ignored`, nothing was shared before or after). HTTPS shares, path mounts, TCP forwards and **all of Funnel** have not been run for real; the Funnel and "Make private" command syntax follows the CLI help and docs and still needs the manual test in docs/PLATFORM_TESTING.md.
- MCP tools `get_serve_config` (structured, read-only), `serve_proxy` and `serve_remove` (tailnet only, loopback targets only). Agents cannot enable Funnel, reset everything, overwrite an entry, or change a public one.
- **Admin access** (optional, off by default, per account): a separate write-capable credential (OAuth client or API token) stored only in the OS keychain, and four capabilities switched on separately: read devices/routes/policy, approve routes, propose policy changes, device management. A disabled capability is refused before any network call; refusals name the OAuth scope needed.
- **Subnet routes and exit nodes can be approved** from the Devices details dialog (advertised versus approved, **Approve**), and by AI agents with the new `approve_routes` tool, which accepts only routes the device currently advertises and never revokes.
- **Policy** page: read the access-control policy of any account with admin access, validate it against Tailscale, and review a change proposed by an AI agent as a diff before approving or rejecting it. Applying re-reads the policy, refuses if it changed since the proposal (ETag), writes an owner-only backup first (last 20 kept) and sends `If-Match`.
- New MCP tools `list_admin_devices`, `get_policy`, `validate_policy` (read-only), `approve_routes` and `propose_policy`. The MCP server has no tool to apply a policy, delete, expire or authorize a device, or create an auth key; a test enforces it.
- Window-only device management: authorize, expire, delete, set tags, and create auth keys (default one day, single use, shown once and never stored), each behind a confirmation.
- Not yet verified against the real Tailscale API (tested against a local fake server only).

### Changed

- The AI agents page now reads its tool list from the MCP server instead of keeping its own copy.

## [1.0.0] - 2026-12-06

First public release. Hands-on testing so far was done on Linux only, and even there much
interactive behaviour has not been exercised by hand; the macOS and Windows builds come from CI and
are untested on real hardware (see [docs/SUPPORT_MATRIX.md](docs/SUPPORT_MATRIX.md)). Installers are
not code-signed, so macOS Gatekeeper and Windows SmartScreen will warn on first launch.

### Added

- Desktop application for Linux, macOS (13 or newer) and Windows built with Tauri v2, Rust and Svelte 5. It drives the official `tailscale` CLI; it is unofficial and not affiliated with Tailscale Inc.
- **Overview** page: devices online, direct versus relayed paths, exit node, key expiry, health warnings and the busiest connections.
- **Devices** page: sortable, searchable table with connection path, DERP relay, traffic, last handshake and key expiry; per-device details; latency ping; Taildrop send (including drag and drop onto the window) and **Receive files** (moves the Taildrop inbox into Downloads, renaming on conflicts); copy IP or MagicDNS name; forget device.
- **Exit nodes** page: use or stop an exit node, **Suggest best node** (Tailscale's own recommendation), location, and the local-network access toggle.
- **Settings** page: toggles that read the live preferences and apply immediately with `tailscale set` (DNS, subnet routes, shields up, SSH, exit-node advertising, web client, auto-update, hostname); Serve, Funnel and Tailnet Lock status.
- **Network** page: UDP, IPv4, IPv6 and NAT diagnostics from `tailscale netcheck`, and relay latency with region names read from the live DERP map.
- **Multiple accounts**: list, switch, add (browser sign-in without signing out of the current account), rename, remove and sign out. The Devices page can show all accounts side by side; inactive accounts appear from clearly labelled snapshots that include their age.
- **Live view of other accounts** (optional): with a read-only credential you create yourself (a Tailscale API access token, or an OAuth client with the `devices:core:read` scope), an inactive account's devices are read through the Tailscale API and shown as "via API". The credential is stored only in the operating system's keychain; `accounts.json` records an on/off flag. Needs a running keychain provider (on Linux, a Secret Service such as GNOME Keyring or KeePassXC).
- **Setup check** that explains in plain language whether the Tailscale CLI is installed and recent enough (1.60.0 or newer recommended), the daemon is reachable, you may control it, the device is signed in, you are the operator (Linux), the MCP port is free and the keychain is available. Shown on the Overview page when Tailscale is unreachable and on the Updates page.
- **In-app updates** for Tailscale Manager itself: a signed release manifest is checked at startup and about twice a day (switchable), one desktop notification per version, an attention dot on the Updates page and a tray entry. **Download and install** shows progress, verifies the package against the update key built into the app (each signature bound to its version, so an old build cannot be passed off as a new one), then **Restart and update**. You can skip a version. Installs that cannot replace themselves (a `.deb` / `.rpm` without a matching package in the release, a disk image, a development build) say so and link to the release page. After an update the window reopens even when the app starts in the tray, with a "What's new" link. Release notes come from this changelog. See [docs/RELEASING.md](docs/RELEASING.md).
- **Updates** page: Tailscale version check and upgrade through apt, Homebrew or winget. Operator permission grant for Linux and shortcuts to the Tailscale admin console are available from the Accounts and Devices pages.
- **System tray** with a status-aware icon (connected, off, needs attention), a tooltip, and a menu with a status line, Open, Connect or Disconnect, Stop using exit node, a Switch account submenu and Quit. The macOS tray uses monochrome template images.
- **Desktop notifications** for key expiry, Tailscale connecting or disconnecting, the exit node going offline, and (off by default) devices coming online or going offline, each configurable, with a test button.
- **"This app" settings** stored in `settings.json`: launch at login, start in the tray when launched at login, close to tray (off by default). Single-instance enforcement (a second launch focuses the running window) and window position and size persistence.
- **Shared status monitor** in the backend: a single poller feeds the window, tray and notifications (faster while the window is visible, slower in the tray). On Linux it reads status, preferences and profiles directly from the daemon's LocalAPI socket (read-only) and wakes immediately on daemon changes through the IPN bus; the CLI is the fallback everywhere. Connection paths, key-expiry state and warnings are derived in Rust.
- **Command palette** (`Ctrl/Cmd K`) to jump to a page or run common actions; keyboard shortcuts `Ctrl/Cmd 1-8` for pages, `/` to search devices and `Ctrl/Cmd backtick` for the debug console.
- **Embedded MCP server** on `127.0.0.1:46382/mcp` (JSON-RPC over HTTP) with read tools (`get_status`, `list_peers`, `list_accounts`, `run_netcheck`, `get_logs`) and write tools (`connect`, `disconnect`, `switch_account`, `set_exit_node`), plus `GET /api/status` and `GET /api/peers`. An in-app tool tester runs requests in process without the token. The same tools are available headless over stdio with `tailscale-manager --mcp-stdio` (no window, no token; not usable from a Windows release build).
- **Debug console** backed by a 500-entry in-memory ring buffer, streamed live to the interface.
- Light and dark themes that follow the operating system, with a manual override, implemented without `light-dark()` so older web views work.
- Browser-only preview (`npm run dev`) with a fictional tailnet, for UI work without Tailscale.
- Linux installer script for source builds (`scripts/install-linux.sh`, with `--prefix`, `--dry-run` and `--uninstall`).
- Quality tooling: `npm run check` (design-token consistency plus `svelte-check`), `npm test` (vitest for presentation helpers), Rust unit tests, an accessibility audit (`npm run wcag:static`, `wcag:automated`, `wcag:audit`).
- GitHub Actions: frontend checks, Rust clippy and tests on Linux, macOS and Windows, a dependency audit (npm and RustSec), and on version tags release bundles for Linux (x64, arm64), macOS (universal) and Windows (x64, arm64) with a published SHA256SUMS file.

### Security

- The MCP server binds to loopback only, requires a 256-bit bearer token (constant-time comparison, token file created owner-only), rejects any request with an `Origin` header and any non-loopback `Host` header, and sends no CORS headers.
- CLI arguments are validated before use (`validate_target`, `validate_charset`) and refuse option-like values. Arguments passed to elevation helpers (`pkexec`, `osascript`, UAC through PowerShell) are checked against an allow-list rather than escaped. The updater elevates fixed command strings only.
- Auth keys are masked in the debug log. Account passwords are never handled; sign-in happens in the browser.
- API credentials are stored only in the OS keychain, sent only to `https://api.tailscale.com` in an `Authorization` header or the OAuth token request, never put in URLs, and redacted from `Debug` output and error text.
- The LocalAPI client is read-only and uses the daemon's local socket.
- The web view has only the `core:event:default` capability, opens external links through an https-only command, and runs under a Content-Security-Policy without `unsafe-inline` for styles.

### Known limitations

- Only Linux has been tested, and much of the interactive behaviour (tray, notifications, drag and drop, account switching against a real multi-account setup, the API live view) has not been exercised by hand. macOS and Windows are untested.
- `tailscale switch` (used for multiple accounts) is an alpha feature of the Tailscale CLI and may change.
- Tailscale connects one account at a time. Inactive accounts show snapshots, or API-read devices if you enable the live view; the local daemon cannot provide live data for them.
- The LocalAPI fast path is designed for Linux: it needs the daemon's Unix socket at `TS_SOCKET` or a standard path; on Windows, and wherever the socket is not found, the CLI is used.
- Release builds are unsigned (macOS Gatekeeper and Windows SmartScreen will warn).

[Unreleased]: https://github.com/imyourboyroy/tailscale-manager/compare/v1.1.1...HEAD
[1.1.1]: https://github.com/imyourboyroy/tailscale-manager/compare/v1.1.0...v1.1.1
[1.1.0]: https://github.com/imyourboyroy/tailscale-manager/compare/v1.0.0...v1.1.0
[1.0.0]: https://github.com/imyourboyroy/tailscale-manager/releases/tag/v1.0.0
