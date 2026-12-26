<p align="center"><img src="src-tauri/icons/128x128@2x.png" alt="Tailscale Manager icon" width="96" height="96"></p>

<h1 align="center">Tailscale Manager</h1>

<p align="center">
  <a href="https://github.com/imyourboyroy/tailscale-manager/actions/workflows/build-release.yml"><img src="https://github.com/imyourboyroy/tailscale-manager/actions/workflows/build-release.yml/badge.svg?branch=main" alt="CI status"></a>
  <a href="https://github.com/imyourboyroy/tailscale-manager/releases/latest"><img src="https://img.shields.io/github/v/release/imyourboyroy/tailscale-manager" alt="Latest release"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-MIT-blue" alt="MIT license"></a>
</p>

A fast, native-feeling desktop app that shows what Tailscale's own UI doesn't: **how every device is actually connected** (direct or relayed, which DERP region, how much traffic), key expiry, health warnings, relay latency and the real state of your preferences. It runs on Linux, macOS and Windows, and embeds an [MCP](https://modelcontextprotocol.io) server so AI agents can inspect and control your tailnet.

> Unofficial. Not affiliated with or endorsed by Tailscale Inc. It drives the official `tailscale` CLI that you already have installed.

**Status:** actively developed. It has been partly tested by hand on Linux; macOS and Windows are built and unit-tested in CI but have had no hands-on testing yet. [What has been tested](docs/SUPPORT_MATRIX.md) is listed honestly, and reports are welcome.

**Contents:** [Install](#install) · [Features](#features) · [Command line](#command-line) · [Troubleshooting](#troubleshooting) · [Sharing](#sharing-serve-and-funnel) · [AI agents and security](#security) · [Admin access](#admin-access) · [Headscale](#headscale--custom-control-server) · [Build from source](#build-from-source) · [Development](#development) · [Changelog](CHANGELOG.md)

## Screenshots

All screenshots use a fictional tailnet.

![Overview page in the light theme](docs/images/overview-light.png)

![Devices page in the dark theme](docs/images/devices-dark.png)

![Accounts page in the dark theme](docs/images/accounts-dark.png)

![AI agents page in the light theme](docs/images/agents-light.png)

## Features

- **Overview**: a live map of your tailnet (each line shows whether that device is reached directly, through a relay, or is idle or offline), traffic right now, health and key-expiry warnings, and a history of what changed since the app started. The history is kept in memory only.
- **Devices**: sortable, searchable list with connection path, live traffic and key expiry. Choosing a device opens a details panel beside the list: repeated ping with a latency chart, traffic now, addresses, **Open SSH in a terminal** (for devices running Tailscale SSH), use as exit node. Taildrop: choose files, or drop them on a device in the list; **receive** the inbox into Downloads. Copy the list as CSV.
- **Exit nodes**: one-click use / stop, "suggest best node" (Tailscale's own recommendation), location, local-network access toggle.
- **Settings**: toggles read the *live* preferences (`tailscale debug prefs`) and apply instantly with `tailscale set`: DNS, accept subnet routes, shields up, SSH, exit-node advertising, advertised subnet routes, web client, auto-update, hostname. Serve / Funnel / Tailnet Lock status.
- **Network**: UDP / IPv4 / IPv6 / NAT diagnostics and relay latency with real region names from the live DERP map. A **DNS** card shows whether this device uses Tailscale DNS, MagicDNS and its suffix, resolvers, split-DNS routes, fallback resolvers and search domains (from `tailscale dns status`), plus a small tester that looks up a name through Tailscale's resolver (`tailscale dns query`). Both are read-only; if a future client prints a format the app does not recognise, the card shows the raw text instead of failing. A **Traffic** card shows how much went directly or through a relay, and what was dropped.
- **Sharing** (see [below](#sharing-serve-and-funnel)): list, add and remove what this device shares with Tailscale Serve, reset everything, and (with a confirmation that names the public address) switch Funnel for an entry.
- **Shared folders** (Taildrive) and **HTTPS certificates**, also on the Sharing page: share, rename and stop sharing folders, and save a browser-trusted certificate for this device's tailnet name (see [below](#shared-folders-and-certificates)).
- **Multiple accounts**: stay signed in to several Tailscale accounts and switch between them in one click (top-bar menu or the Accounts page). Add an account without signing out of the current one, give accounts friendly names, remove or sign out. Tailscale connects **one account at a time**; Tailscale itself remembers each sign-in, so switching never asks for a password. The Devices page can show **all accounts** side by side: the connected account live, the others from a snapshot taken while they were active (clearly marked, with its age).
- **Live view of other accounts** (optional): to see another account's devices live without switching to it, you create a **read-only** credential yourself in that account's admin console (an API access token, or an OAuth client with only the `devices:core:read` scope) and paste it in the Accounts page. It is checked against the Tailscale API and stored only in your operating system's keychain; `accounts.json` records just an on/off flag. Without a credential the other accounts keep showing snapshots. This feature has not yet been tested on real hardware.
- **Custom control server (Headscale and similar)**: **Add account → Advanced: control server** signs in with `tailscale login --login-server=<url>`. See [Headscale / custom control server](#headscale--custom-control-server) for what is and is not supported.
- **Bug report ID**: **Updates → Create bug report** runs `tailscale bugreport` after an explicit confirmation that explains what it does, and gives you the ID to copy for Tailscale support.
- **Admin access** (optional, off by default): manage a tailnet through the Tailscale API, for any signed-in account, connected or not. You give each account its own **write-capable** credential (an OAuth client with only the scopes you need is recommended; an API access token also works) and switch on capabilities one by one: read devices, routes and policy; approve routes; propose policy changes; device management. The credential is separate from the read-only live-view credential and lives only in the OS keychain. The device details panel shows advertised versus approved subnet routes and exit-node routes with an **Approve** button; the **Policy** page shows the access-control policy, validates it against Tailscale, and holds a change proposed by an AI agent as a diff you approve or reject. Authorize, expire, delete and tag devices and create auth keys are available in this window only. None of this has been exercised against the real Tailscale API yet (see [Admin access](#admin-access)).
- **Updates**: Tailscale Manager updates itself (see [In-app updates](#in-app-updates)); the same page checks the Tailscale client and says who manages it. It can upgrade a client installed with APT, DNF, Zypper, Homebrew (formula) or winget; for pacman, the Homebrew cask, the App Store and anything else it shows the exact step to take instead. It never offers a downgrade. Operator permission (Linux) and admin-console shortcuts live on the Accounts and Devices pages.
- **Setup check**: when Tailscale is missing, stopped, signed out, too old or the Linux operator permission is absent, the app says so in plain words with the fix (also under Updates).
- **Taildrop inbox awareness**: files sent to this device are detected and announced (desktop notification, tray entry **Receive N waiting files**, a count on **Receive files**); nothing is received until you choose to. Toggle under Settings, This app, Notifications.
- **Devices conveniences**: star favourite devices (listed first), filter chips with counts (All, Online, Offline, Exit nodes, Subnet routers, Tagged), and a row menu. Arrow keys move through the list and `Esc` closes the details. The command palette (`Ctrl/⌘ K`) also opens details and SSH, pings, copies, sends files to and picks exit nodes by device name.
- **Tray / menu bar** with a status-aware icon (connected, off, needs attention), tooltip, and a menu to connect / disconnect, pick or stop an exit node (suggested node first), copy this device's IP, receive waiting Taildrop files and switch account. Optional launch at login, start in the tray and close to tray (Settings → This app). A second launch just focuses the running window.
- **Desktop notifications** (all configurable): a key about to expire, Tailscale connecting / disconnecting, the exit node going offline, optionally devices coming and going. One shared background monitor polls Tailscale (fast while the window is visible, slow in the tray), so nothing else hits the CLI.
- Light, dark and system themes (Settings, or the sidebar footer). A status bar shows the connection and live traffic on every page. Keyboard: `Ctrl/⌘ K` command palette, `Ctrl/⌘ 1–9` and `0` switch pages, `/` searches devices, ``Ctrl/⌘ ` `` toggles the debug console.
- **AI agents**: local MCP server over HTTP with bearer-token auth, or headless over stdio with `tailscale-manager --mcp-stdio` (see [Security](#security)). Tools return structured data, describe its shape, and say which ones can disrupt a connection.
- **Command line**: `status`, `devices`, `ping`, `accounts` and `doctor` for terminals and scripts, with `--json` (see [Command line](#command-line)).

## Headscale / custom control server

Self-hosters can sign in to a control server other than Tailscale's, such as [Headscale](https://headscale.net). On the Accounts page choose **Add account**, open **Advanced: control server** and enter the server's base address. The app runs `tailscale login --login-server=<address>` (the flag is listed in the client's own `tailscale login --help`; Headscale documents the same flow for `tailscale up`).

- **Address rules** (checked in Rust before anything runs): `https://` only, or `http://` for `localhost`, `127.0.0.1` and `[::1]` (development servers); host and optional port only (no path, query, user name or password); at most 255 characters; no spaces. Tailscale's own address is treated as "no custom server".
- **Which server an account uses** is shown on the Accounts page. The daemon reports it only for the connected account (`ControlURL` in `tailscale debug prefs`), so the app learns it while the account is connected and remembers it in `accounts.json`; an account it has never seen connected shows no server.
- **Not applicable to a custom server, and therefore hidden or refused:** the Tailscale admin-console shortcuts (they would open the wrong place), the optional live view of other accounts (it uses the Tailscale API at api.tailscale.com), and the admin-console link in the setup check. The setup check names the server instead.
- **Registration** is finished on your server: Tailscale Manager opens the link the client prints (only when it points at the server you typed) and waits; approving the device is done with the server's own tools.
- Funnel is not available on Headscale (see Headscale's [feature list](https://headscale.net/stable/about/features/)); Serve, MagicDNS, split DNS, exit nodes and routes are.
- **Not yet verified on real hardware:** the author tested the validation, argument passing and sign-in-link handling with unit tests and a stand-in script, never against a real Headscale server. [docs/PLATFORM_TESTING.md](docs/PLATFORM_TESTING.md) has a manual test.

## Install

Requirements: the [Tailscale client](https://tailscale.com/download) installed (signed in or not); macOS 13+, Windows 10+ (WebView2), or Linux with WebKitGTK 4.1. The UI is written for older WebViews (Safari 15-class) as well; see [docs/SUPPORT_MATRIX.md](docs/SUPPORT_MATRIX.md) for what has and has not been tested.

Builds are not code-signed, so macOS and Windows warn the first time; see [Troubleshooting](#troubleshooting).

### Linux

1. **Recommended: a package from [Releases](../../releases).** They pull in the system libraries for you.
   ```bash
   sudo apt install ./<downloaded-file>.deb        # Debian / Ubuntu
   sudo dnf install ./<downloaded-file>.rpm        # Fedora / RHEL
   chmod +x ./<downloaded-file>.AppImage && ./<downloaded-file>.AppImage   # anything else
   ```
2. **From a source build** (`npm run build:app`, see below): install the binary, icons and launcher into your home directory, no root needed.
   ```bash
   ./scripts/install-linux.sh                        # -> ~/.local  (bin, icons, app-menu entry)
   sudo ./scripts/install-linux.sh --prefix /usr/local   # system-wide
   ./scripts/install-linux.sh --dry-run              # preview
   ./scripts/install-linux.sh --uninstall            # remove (settings are kept)
   ```
   It warns, but never fails, when the `tailscale` CLI or WebKitGTK is missing.

### macOS and Windows

Download the `.dmg` (macOS, universal) or `.msi` / `.exe` (Windows x64 and arm64) from [Releases](../../releases) and run it.

### In-app updates

Tailscale Manager checks GitHub Releases for a newer version at startup and about twice a day (turn that off under **Updates**), tells you with one desktop notification per version, and shows a dot on the Updates page and an entry in the tray menu. Nothing is downloaded or installed until you press **Download and install**, and you can **Skip this version**.

- **How it installs** depends on how you installed the app, and the page says which applies: an **AppImage** replaces itself, a **macOS app** in Applications replaces its bundle, a **Windows** install runs the new per-user installer, then the app reopens. **.deb / .rpm** installs are updated with a package: when the release carries one the app installs it after the system's administrator prompt, otherwise the page links to the release. Running from a disk image, a debug build or a bare binary cannot replace itself.
- **Verification**: update packages are signed with the project's own update key, whose public half is built into the app. A package that does not verify is discarded, and each signature is bound to the version it was made for, so an old build cannot be offered as a new one. This is separate from operating-system code signing (current builds are unsigned).
- **Privacy**: a check fetches one public file (`latest.json`) from github.com. Your tailnet, devices and account are not sent, and nothing is installed silently.
- **Your connection is not touched**: the update replaces this app only, never Tailscale or its settings. After a restart the window reopens so you can see the result, even when the app was set to start in the tray.

Maintainers: see [docs/RELEASING.md](docs/RELEASING.md) for the signing key and release steps.

### Where your data lives

| What | Where |
| --- | --- |
| MCP token (owner-only) | `<config dir>/com.imyourboyroy.tailscale-manager/mcp-token` |
| Account labels and device snapshots (owner-only, no keys or tokens) | `<data dir>/com.imyourboyroy.tailscale-manager/accounts.json` |
| API credentials for the optional live view (never written to a file) | the system keychain: macOS Keychain, Windows Credential Manager, or a Secret Service provider on Linux |
| App settings (launch at login, tray, notifications, automatic update checks), owner-only | `<config dir>/com.imyourboyroy.tailscale-manager/settings.json` |
| Which update version you skipped or were told about (owner-only) | `<config dir>/com.imyourboyroy.tailscale-manager/app-update.json` |
| Window size and position | the window-state plugin's file in the config directory |
| Theme, last page, sidebar state | the app's local storage |

On Linux the directories are `~/.config` and `~/.local/share`. Removing the app never touches Tailscale's own state.

### Build from source

Prerequisites: Node.js 26+ (current LTS), a stable Rust toolchain, and on Linux the Tauri system packages:

```bash
sudo apt install build-essential pkg-config libwebkit2gtk-4.1-dev libayatana-appindicator3-dev librsvg2-dev libxdo-dev libssl-dev patchelf
```

```bash
npm ci
npm run tauri dev      # run the app with hot reload
npm run tauri build    # installers in src-tauri/target/release/bundle
npm run build:app      # single release binary at ./app/tailscale-manager
```

`npm run dev` serves the UI alone in a browser with a **fictional tailnet** (no Tailscale needed), which is handy for UI work.

## Command line

The same program answers in a terminal, without opening the window. These commands only read; use Tailscale's own `tailscale` command, or the app, to change things.

| Command | Shows |
| --- | --- |
| `tailscale-manager status` | This device, its tailnet, exit node, and warnings such as keys about to expire |
| `tailscale-manager devices` | Every other device: address, direct or relayed, key expiry, role. `--online` leaves out the rest |
| `tailscale-manager ping <device>` | Latency, and whether the path is direct or relayed |
| `tailscale-manager accounts` | Accounts signed in on this device (`*` marks the connected one) |
| `tailscale-manager traffic` | Bytes sent directly and through relays since the Tailscale service started, and dropped packets |
| `tailscale-manager doctor` | The setup check, with the fix for each problem |
| `tailscale-manager mcp` | The MCP server on stdin/stdout (same as `--mcp-stdio`) |

Add `--json` for scripts. Exit codes: `0` fine, `1` failed or something needs attention (not connected, no reply, a problem found by `doctor`), `2` wrong usage.

```bash
tailscale-manager devices --online --json | jq -r '.[] | select(.path == "relay") | .name'
```

On Windows the app is not a console program, so a terminal does not wait for it: the prompt may appear before the output. In PowerShell, `& tailscale-manager.exe status | Out-Host` waits.

## Troubleshooting

Start with **Updates → Setup check**, or `tailscale-manager doctor` in a terminal: it names the problem and the fix. The **debug console** (``Ctrl/⌘ ` ``) shows every command the app ran and what came back.

| What you see | What to do |
| --- | --- |
| "Could not run tailscale" although it is installed | The app looks in the standard install locations and on `PATH`. Install the client from [tailscale.com/download](https://tailscale.com/download), or on Linux link your binary to `/usr/local/bin/tailscale`. |
| Linux: switches ask for a password or say access is denied | **Accounts → Permissions → Grant** makes your user the Tailscale operator (once). If no prompt appears, your desktop has no polkit agent; run `sudo tailscale set --operator=$USER` in a terminal. |
| Linux: no tray icon on GNOME | GNOME needs the *AppIndicator and KStatusNotifierItem Support* extension. Leave **Close to tray** off without it. |
| Linux: the AppImage does not start | Some distributions no longer ship FUSE 2. Run it with `--appimage-extract-and-run`, or use the `.deb` / `.rpm`. |
| macOS: "cannot be opened" | Builds are not notarised. Try to open it once, then allow it under **System Settings → Privacy & Security → Open Anyway**. |
| Windows: SmartScreen warns | Builds are not signed. Check that the file came from this repository's Releases, then **More info → Run anyway**. |
| Settings switches are greyed out | The app could not read this device's preferences, so it does not guess. Press **Try again** on the page; the debug console has the reason. |
| AI agents: "Not listening" | Another program is using port 46382. Close it; the app retries every 10 seconds, no restart needed. |
| AI agents: `401 Unauthorized` | The token was replaced or not set in that terminal. Copy the token command from the AI agents page again. |

Still stuck? [Open an issue](https://github.com/imyourboyroy/tailscale-manager/issues) with the debug console output. Remove device names, addresses and keys first.

## Sharing (Serve and Funnel)

The **Sharing** page edits what `tailscale serve` shares. It reads `tailscale serve status --json`, so entries you made on the command line show up too, and it runs `tailscale serve ... --bg` / `... off` / `serve reset` for changes. It needs Tailscale **1.60.0 or newer** (the page says so when the client is older) and, for HTTPS shares, HTTPS Certificates enabled in the admin console.

- **Add** a local service: a port on this device, shared as HTTPS (default), HTTP, raw TCP or TLS-terminated TCP, with an optional path and shared port. Only `localhost`, `127.0.0.1` and `[::1]` targets are accepted; every input is validated in Rust before a command is built.
- **Remove** one entry, or **Reset all** (asks first).
- **Funnel** (public internet) is off unless you switch it on for an HTTPS entry on port 443, 8443 or 10000: a dialog names the exact public address, lists every other entry on that port (Funnel applies per port), and needs an explicit acknowledgement. Public entries carry a red **Public** badge and a banner. **Make private** re-applies the entry as tailnet-only and checks the result.
- CLI failures are turned into plain advice (HTTPS certificates not enabled, Funnel not permitted by the tailnet policy, missing operator permission, port already in use). Serve and Funnel commands never trigger a password prompt.
- Entries owned by a running foreground `tailscale serve` session, and Tailscale Services, are listed (or counted) but not edited.

Verification status: the parser and every rule are unit-tested with fixture JSON, and the whole flow is tested against a stand-in `tailscale` script. See the [CHANGELOG](CHANGELOG.md) for what was run against the real CLI; Funnel has not been run for real.


### Shared folders and certificates

**Shared folders** use Tailscale's Taildrive, which Tailscale still labels alpha. Your tailnet's policy has to allow it (`drive:share` to share, `drive:access` to open); until then the card shows what an admin adds. A share works with the file permissions of the user who created it, so the app never runs these commands as administrator, and it refuses to share a whole disk or everyone's home folders. Tailscale replaces a share when its name is used again; the app refuses that. On a Mac the Tailscale app manages shared folders itself.

**HTTPS certificate** saves the certificate and private key that `tailscale cert` provides, for a web server you run yourself. Tailscale writes the files, so the key never passes through this app or its debug log. HTTPS must be on for the tailnet, the name appears in public certificate logs, and certificates last 90 days. Agents can neither share folders nor get certificates.

## Security

The MCP server can reconfigure your VPN, so it is locked down:

- Listens on `127.0.0.1:46382` only.
- Every request needs `Authorization: Bearer <token>`. The token is random, stored owner-only in the app config directory, and shown on the **AI agents** page.
- Browser requests (any `Origin` header) and non-loopback `Host` headers are refused, which blocks drive-by web pages and DNS rebinding. No CORS headers are sent.
- Auth keys are redacted from logs. Arguments to elevated Tailscale commands (`pkexec` / UAC / macOS admin prompt) are allow-listed rather than escaped; the Tailscale package updater runs fixed, non-user-controlled commands.
- **App updates** are accepted only when their signature verifies against the public key compiled into the app and matches the announced version; the web view has no updater permissions and cannot install anything on its own.
- The Content-Security-Policy forbids inline styles and scripts; only the dev server relaxes it.
- `window.open` is not used; links open through an https-only command.
- **Credentials**: the optional live-view credential lives only in the OS keychain (macOS Keychain, Windows Credential Manager, Linux Secret Service), is sent only to `https://api.tailscale.com` in an `Authorization` header or the OAuth token request, and is never logged or written to a file. Passwords are never handled: sign-in happens in your browser.

The bug-report helper is deliberately not an MCP tool: it marks diagnostic logs that Tailscale can read, so it only runs from a click in the app.

Anyone holding the token can use every tool you have not switched off, including the ones that change state (`connect`, `disconnect`, `switch_account`, `set_exit_node`, `set_prefs`, `serve_proxy`, `serve_remove` and, only for accounts where you enabled the capability, `approve_routes` and `propose_policy`). Treat it like a password. If it may have leaked, press **Replace** next to it on the AI agents page: the old token stops working at once.

### Connect Claude Code

The **AI agents** page shows these commands ready to copy, written for your operating system's shell.

Linux and macOS:

```bash
export TAILSCALE_MANAGER_MCP_TOKEN='<token from the AI agents page>'
claude mcp add --transport http tailscale http://127.0.0.1:46382/mcp \
  --header "Authorization: Bearer $TAILSCALE_MANAGER_MCP_TOKEN"
```

Windows (PowerShell):

```powershell
$env:TAILSCALE_MANAGER_MCP_TOKEN = '<token from the AI agents page>'
claude mcp add --transport http tailscale http://127.0.0.1:46382/mcp `
  --header "Authorization: Bearer $env:TAILSCALE_MANAGER_MCP_TOKEN"
```

Or let the client start the server itself, with no token and no window:

```bash
claude mcp add tailscale -- <path to tailscale-manager> --mcp-stdio
```

`tailscale-manager` is on your `PATH` only after a `.deb` or `.rpm` install (or a source install, if `~/.local/bin` is on it). For an AppImage, macOS or Windows use the full path; the AI agents page fills it in. CI starts the built program this way on Linux, macOS and Windows.

Tools (the list comes from the server itself, so the AI agents page always matches it):

- Read-only: `get_status`, `list_peers`, `get_metrics`, `list_drive_shares`, `list_accounts`, `get_prefs`, `list_routes`, `whois`, `ping`, `get_serve_status`, `get_serve_config`, `get_dns_status`, `dns_query` (name, optional record type), `suggest_exit_node`, `run_netcheck`, `run_diagnostics`, `get_derp_regions`, `get_lock_status`, `get_logs`, and, when admin access is enabled for an account, `list_admin_devices`, `get_policy` and `validate_policy`.
- Change state: `connect`, `disconnect`, `switch_account`, `set_exit_node`, `set_prefs`, `serve_proxy`, `serve_remove` and `send_file` (off until you allow it), plus `approve_routes` and `propose_policy` (admin access, see below).

### What agents are told, and what you control

Beyond the tool list the server sends agents its own guidance, so a client that connects already knows the rules:

- **Instructions** in the `initialize` reply: read before you write, change one thing at a time, read the result back, refusals are final, and what agents can never do (Funnel, applying a policy, deleting devices, creating keys).
- **Resources** (`resources/list`, `resources/read`): `tailscale://guide` (the full usage guide) and live read-only views `tailscale://status`, `tailscale://prefs`, `tailscale://routes`, `tailscale://serve` and `tailscale://dns`.
- **Prompts** (`prompts/list`, `prompts/get`): ready-made workflows with validated arguments: `diagnose_connectivity`, `advertise_subnet_route`, `use_exit_node`, `share_local_service` and `review_policy_change`.
- **A skill** that teaches the same guide to your agent: **AI agents, Teach your agent** installs it to `~/.claude/skills/tailscale-manager-agent/` (Claude Code) or `~/.agents/skills/tailscale-manager-agent/` (other agents). The source is `skills/tailscale-manager-agent/SKILL.md`; the app embeds it, so the page, the server and the skill never disagree.

On the **AI agents** page you decide what agents may do. **Read-only mode** hides every tool that changes state and refuses it if called; a switch beside each tool turns single tools off. **Sending files** (`send_file`, Taildrop) can move data off your computer, so it is off until you switch it on in the tools table; even then an agent can send only regular files from your home folder, never hidden files or app data, up to 256 MB. Rust enforces all of this on every request, from HTTP and from `--mcp-stdio` alike (the choice lives in `agent-controls.json` in the app data folder). **Recent activity** lists what agents did: tool, time and outcome. Only argument *names* are kept, never values or results (`agent-activity.jsonl`, owner-only, newest 300 kept). Calls made with the in-app tester are not counted as agent activity.

**These controls are a guard rail, not a sandbox.** They stop a well-behaved or mistaken agent from using a tool you switched off. An agent that can run commands as you can still call `tailscale` directly or edit the settings file. While the window is open it keeps its own copy, puts it back if the file is edited, and lists "Settings changed outside the app" under Recent activity; a `--mcp-stdio` process started by the agent's own client cannot be protected that way. To hold back an agent you do not trust, keep it away from your shell, run it as another user or in a sandbox, and limit it with your tailnet's access rules (see [SECURITY.md](SECURITY.md)).

`serve_proxy` shares a **local** service (`localhost`, `127.0.0.1` or `[::1]` only) with your tailnet and `serve_remove` stops sharing one entry; `get_serve_config` lists the entries as structured data. Agents cannot turn on Funnel (public internet access), cannot reset everything, cannot overwrite an existing entry, and cannot touch an entry or port that is already public: those are done in the app (see [Sharing](#sharing-serve-and-funnel)).

`set_prefs` changes only a short allow-list on this device: `accept_routes`, `accept_dns`, `advertise_exit_node`, `exit_node_allow_lan_access`, `shields_up` and `subnet_routes` (the complete list of ranges to advertise; `[]` clears them, and an existing exit-node offer is kept). SSH, the web client, the hostname and update settings are not available to agents, through `connect` either. Ranges are validated first (for example `192.168.1.5/24` is refused with the correct network address), the settings are read back afterwards, and anything that did not stick is reported. Routes offered with `set_prefs` still have to be approved: by you in the admin console or the Devices page, or by an agent with `approve_routes` when admin access is on (next section).

### Admin access

What an AI agent can and cannot do through this app (this answers "can the agent approve a subnet route or edit the ACL?"):

| | Without admin access (the default) | With admin access switched on for an account |
| --- | --- | --- |
| Offer a subnet route or exit node from this device (`set_prefs`) | Yes | Yes |
| **Approve** a subnet route or exit node | No | Yes, with `approve_routes`, only for routes the device **currently advertises**, only when "Approve routes" is on for that account. It never revokes existing approvals. |
| Read devices (advertised and approved routes) and the policy | No | Yes, with `list_admin_devices` and `get_policy` ("Read" on) |
| **Change the ACL policy** | No | **Not directly.** `propose_policy` validates the text with Tailscale and files a *pending change with a diff*; nothing is applied. You approve it on the Policy page in this window. |
| Apply a policy, delete, expire or authorize a device, set tags, create an auth key | No | **No, never.** These tools do not exist in the MCP server (a test fails the build if they appear there). They are buttons in this window, each with a confirmation. |

Applying a pending policy re-reads the current policy first and **refuses** if it changed since the proposal (ETag), saves an owner-only backup of the current policy (`policy-backups/` in the app data folder, the last 20 per account are kept) before writing, sends `If-Match`, and shows Tailscale's validation errors if it rejects the change.

Set it up in **Accounts → Admin access**: choose the account, paste the credential (checked and stored only in the OS keychain), then turn on only the capabilities you want. Each capability maps to OAuth scopes: Read `devices:core:read`, `devices:routes:read`, `policy_file:read`; Approve routes `devices:routes`; Propose policy `policy_file:read` and `policy_file`; Device management `devices:core` and `auth_keys`. A refused call names the scope it needs. A disabled capability is refused before any network call. The **Check** button reports which scopes work; it can only try reads for real, so write scopes are compared with what an OAuth client reports.

**Verification status:** the endpoints, methods and scopes were taken from Tailscale's documentation, and the code is tested against a local fake server (request shapes, `If-Match`, stale-ETag refusal, route-subset enforcement, backup-before-write, refusal of disabled capabilities, error mapping, secrets absent from logs and output). It has not been run against the real Tailscale API; see [docs/PLATFORM_TESTING.md](docs/PLATFORM_TESTING.md) section 16.

## Development

| Layer | Location |
| --- | --- |
| Logic, persistence, tray, notifications, MCP | `src-tauri/src/` (`tailscale.rs`, `insights.rs`, `events.rs`, `diagnostics.rs`, `settings.rs`, `accounts.rs`, `monitor.rs`, `tray.rs`, `mcp_server.rs`); wiring in `lib.rs` |
| IPC commands (thin) | `src-tauri/src/commands.rs` |
| Shell, pages | `src/App.svelte`, `src/lib/views/` |
| State, toasts | `src/lib/state/` (Svelte 5 runes) |
| All styling | `src/styles/` (tokens, base, layout, components, utilities): the only place CSS lives |
| Reusable UI | `src/lib/ui/` (Menu, Dialog, Toggle, CommandPalette, SetupCheck, …) |
| Icons | `src-tauri/icons/icon.svg` and the `tray-*.svg` variants are the sources; `npm run icons` regenerates every size, the favicon and the tray images |

Design rule: **Rust decides, the web layer presents.** Details and the per-module map are in [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md); contribution conventions in [CONTRIBUTING.md](CONTRIBUTING.md).

Quality gates (also run in CI, Rust on all three operating systems):

```bash
cargo check --manifest-path src-tauri/Cargo.toml --all-targets --all-features
cargo clippy --manifest-path src-tauri/Cargo.toml --all-targets --all-features -- -D warnings
cargo test --manifest-path src-tauri/Cargo.toml
npm run check      # design-token guard + version agreement + svelte-check
npm test           # vitest (presentation helpers, agent commands)
npm run build
node scripts/wcag_auditor/wcag-auditor.mjs ./src
cargo test --manifest-path src-tauri/Cargo.toml -- --ignored   # live tests against your real tailnet
```

For browser-only UI work, `npm run dev` serves a fictional tailnet; open `/?view=devices&theme=dark` (dev only) to jump straight to a page and theme.

## Accessibility

Real light and dark themes, keyboard operable throughout, visible focus rings, native `<dialog>` modals, `prefers-reduced-motion` and forced-colors support. Body text contrast is ≥ 7:1 and all UI text ≥ 4.5:1 (WCAG 2.2 AA; verified against the design tokens). Interactive targets are ≥ 30 px.

## License

[MIT](LICENSE) © Roy Dawson IV · [imyourboyroy.com](https://imyourboyroy.com) · [GitHub](https://github.com/imyourboyroy)
