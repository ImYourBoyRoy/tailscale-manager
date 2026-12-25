# Support matrix

What Tailscale Manager is designed for, what each feature needs from the operating system, and,
separately and honestly, what has actually been tested.

Status legend used throughout:

- **Tested**: exercised on real hardware by the maintainer.
- **Partly tested**: some behaviour exercised (for example unit tests and read-only commands), not the full checklist in [PLATFORM_TESTING.md](PLATFORM_TESTING.md).
- **Untested**: compiles in CI (or is expected to), never run on real hardware.
- **Implemented in code**: the code path exists and passes unit tests and CI; it says nothing about behaviour on that OS.

Last reviewed: 2026-12-25, against the source tree.

## Operating systems and web views

| OS | Target | Web view | Release artifacts | Tested |
| --- | --- | --- | --- | --- |
| Linux (Ubuntu and derivatives) | Current Ubuntu LTS and newer | WebKitGTK 4.1 (`libwebkit2gtk-4.1`) | `.deb`, `.rpm`, AppImage for x64 and arm64 | **Partly tested** on one Linux desktop: unit tests, read-only CLI calls and the browser preview. The full checklist has not been run by a human. arm64 untested. |
| macOS | macOS 13 (Ventura) or newer (`minimumSystemVersion` is `13.0` in `src-tauri/tauri.conf.json`) | WKWebView (system WebKit) | Universal `.dmg` (Apple silicon and Intel) | **Untested** |
| Windows | Windows 10 and Windows 11, x64 and arm64 | Microsoft Edge WebView2 runtime | `.msi` and `.exe` installers | **Untested** |

Notes:

- **CSS and older web views.** The design tokens in `src/styles/tokens.css` deliberately avoid `light-dark()` (the dark palette is declared twice, for the media query and for the manual theme attribute) and `src/lib/collections.ts` avoids newer array methods, so that older WebViews work. That the interface renders correctly in Safari 15-class WebKit has not been verified on real hardware.
- **Linux binaries are built on Ubuntu 26.04 runners.** They may require a newer glibc and WebKitGTK than older distributions provide. Untested on other distributions; the AppImage and the source installer are the fallbacks.
- **Builds are unsigned.** macOS Gatekeeper (System Settings, Privacy & Security, Open Anyway) and Windows SmartScreen will warn.
- **CI coverage.** Clippy and the Rust tests run on Linux, macOS and Windows runners on every push; and the built program is started with `--mcp-stdio` on each; that proves the code compiles, the unit tests pass and the headless server answers there, not that the app behaves correctly on those systems.
- Wayland and X11 on Linux are both expected to work through GTK; only one session type has been used by the maintainer.

## Tailscale versions

| Component | Assumption | Notes |
| --- | --- | --- |
| Tailscale client and daemon | A current stable release (the UI was developed against 1.96.x). The setup check warns below **1.60.0**, because multi-account (`switch --json`) and `exit-node suggest` need a reasonably recent client. | Older clients are untested. The app reads the output of `status --json`, `debug prefs`, `debug derp-map`, `netcheck --format=json`, `lock status --json`, `serve status --json` and `funnel status --json`; a client that changes these formats can break parsing. |
| `tailscale switch` | Required for multiple accounts. **Alpha**; its output and flags may change. | `switch --list --json` is used first; the text form is the fallback for older clients. If it fails, the Accounts page cannot list profiles, while single-account use is unaffected. |
| `tailscale set` flags | `--accept-dns`, `--accept-routes`, `--advertise-exit-node`, `--advertise-routes`, `--exit-node`, `--exit-node-allow-lan-access`, `--shields-up`, `--ssh`, `--webclient`, `--update-check`, `--auto-update`, `--hostname`, `--operator` | A flag unknown to an older client makes that toggle fail with the CLI's error message. |
| Install location | Standard locations only | Linux `/usr/bin`, `/usr/local/bin`, `/bin`; macOS `/usr/local/bin`, `/opt/homebrew/bin`, the app bundle binary; Windows `C:\Program Files\Tailscale` (and the x86 variant). Otherwise `tailscale` must be on `PATH`. |
| macOS App Store / standalone variants | Untested | These distribute the CLI differently from Homebrew and the open-source `tailscaled`. The CLI inside `Tailscale.app` is started with `TAILSCALE_BE_CLI=1`, so it acts as the command line instead of opening the app. Whether every command works against each variant has not been verified. |
| Tailscale API (live view) | Public API at `https://api.tailscale.com`, `GET /api/v2/tailnet/-/devices` | A read-only API access token (expires after at most 90 days) or an OAuth client with the `devices:core:read` scope. Not exercised against a real tailnet yet. |

## Feature requirements

| Feature | Linux | macOS | Windows | Tested |
| --- | --- | --- | --- | --- |
| Status, devices, netcheck, prefs, DERP regions (read-only) | `tailscale` CLI reachable by the current user | `tailscale` CLI reachable | `tailscale.exe` reachable | Linux: yes (read-only). Others: no. |
| **LocalAPI fast path** (status, prefs and profiles read straight from the daemon; IPN bus wakes the monitor) | Unix socket at `TS_SOCKET`, `/var/run/tailscale/tailscaled.sock` or `/run/tailscale/tailscaled.sock`, readable by the user | Designed for Linux. The code is Unix-wide and would use a socket found at `/var/run/tailscale/tailscaled.sock` (for example from the open-source `tailscaled`), but that is untested; the Mac App Store and standalone apps use other transports, so the CLI is used | Not used (no Unix socket): the CLI is used | Linux: unit tests plus read-only use; not the full checklist. On any failure the monitor falls back to the CLI for 60 s. |
| Settings toggles, exit nodes, connect and disconnect | **Operator permission** (`tailscale set --operator=<user>`) or root, otherwise the CLI refuses | CLI access as the current user | CLI access as the current user | Linux: partly. Others: no. |
| Grant operator permission | `pkexec` with a polkit agent (any desktop that provides one) | Not applicable (no operator concept) | Not applicable | Linux: not by a human. |
| In-app update of Tailscale Manager (Updates page) | AppImage replaces itself; `.deb` / `.rpm` only when the release carries a package for it (administrator prompt) | App bundle replaced in place | Per-user installer, app reopens | Not tested on any OS (download, signature and version checks are tested against a local server on Linux). |
| Update of the Tailscale client (Updates page) | APT, DNF or Zypper through `pkexec`. pacman, image-based systems and other installs: the version is checked and the step to take is shown | Homebrew formula. Homebrew cask, App Store and downloaded app: the step to take is shown | `winget` and UAC; other installs: the step to take is shown | Parsing, version comparison and messages are unit-tested; no upgrade has been run on any OS. |
| Elevated actions | `pkexec` | `osascript` "with administrator privileges" (shows the macOS password prompt) | PowerShell `Start-Process -Verb RunAs` (UAC prompt) | Not tested on any OS. |
| Browser sign-in, add account | A default browser reachable through the system opener | Same | Same | Linux: sign-in partly. Add, switch and remove never run against a real multi-account setup. |
| Taildrop send (including drag and drop) and receive | `tailscale file cp` / `tailscale file get` (received files go to the Downloads folder) | Same | Same | Not tested by a human. |
| Suggest best exit node | A client that supports `tailscale exit-node suggest` | Same | Same | Not tested by a human. |
| **System tray** (status-aware icon, tooltip, Connect/Disconnect, exit node, account menu) | An **AppIndicator / StatusNotifier** host. Stock GNOME has none; install the AppIndicator and KStatusNotifierItem Support extension (other desktops that implement a system tray, such as KDE Plasma, are expected to work but are untested). Left-click behaviour and menu rendering differ by host. | Menu bar (monochrome template icon) | Notification area (the icon may be hidden in the overflow area) | Implemented in code; not tested by a human on any OS. |
| Close to tray (off by default) | Needs a visible tray; on stock GNOME without the extension the hidden window would be unreachable | Menu bar | Notification area | Implemented in code; untested. |
| Notifications (key expiry, connection changes, exit node offline, optional device online/offline) | Desktop notification daemon (any freedesktop-compliant one) | The OS asks for permission on first use; if denied, the app logs a warning and shows nothing | Windows notifications (Focus Assist / Do Not Disturb can suppress them) | Implemented in code; untested on any OS. |
| Launch at login (optionally starting hidden in the tray) | XDG autostart `.desktop` entry | LaunchAgent | Registry run key | Implemented in code; untested on any OS. |
| Single instance (a second launch focuses the running window) | Session D-Bus | Same process check | Named mutex | Implemented in code; untested on any OS. |
| **API live view of other accounts** (credential in the OS keychain) | A **Secret Service provider** (GNOME Keyring, KeePassXC, KDE Wallet) running and unlocked; without one the feature is unavailable and the setup check says so, everything else keeps working | Keychain (may show an access prompt) | Credential Manager | Implemented in code and unit-tested with a fake store; not exercised against a real keychain or tailnet on any OS. |
| MCP server (HTTP) | Loopback networking, port 46382 free | Same | Same | Linux: unit tests of the guard and dispatch only; real client run not recorded. |
| MCP over stdio (`--mcp-stdio`) | Launch the binary as a subprocess (full path for an AppImage) | Same (full path into the app bundle) | Same (full path; a program without a console still has its pipes) | CI starts the built program and lists the tools on all three. Not tested with a real client. |
| Command palette (`Ctrl/Cmd K`) | Any | Any | Any | Not tested by a human. |
| Browser preview (`npm run dev`) | Any current browser, no Tailscale needed | Same | Same | Linux: yes. |

## Updating this matrix

1. Run the relevant section of [PLATFORM_TESTING.md](PLATFORM_TESTING.md) on real hardware.
2. Change the **Tested** column only for what you ran, naming the OS version and Tailscale version.
3. Never promote a status from "untested" on the basis of CI compiling the code.
