# Platform testing checklist

A manual QA script for a real **Mac**, a real **Windows PC** and a real **Linux desktop**. Automated
checks cannot cover the tray, elevation prompts, installers or the web view on each OS, and only
Linux has had any hands-on use so far (see [SUPPORT_MATRIX.md](SUPPORT_MATRIX.md)).

How to use it:

- Run the whole list once per OS, using a **release artifact** from CI (not a dev build), then update the **Tested** column of the support matrix for exactly what you ran.
- Tick each box only when the expected result happened. When it did not, note the step number and capture a bug report (see [Capturing a bug report](#capturing-a-bug-report)).
- Some items depend on features that may not be in your build yet (notifications, autostart, single-instance enforcement, window state). Check [CHANGELOG.md](../CHANGELOG.md); mark an item **N/A (not in this build)** instead of failing it.
- Use a test tailnet or accounts you can afford to disconnect. Sections 7 to 9 change real Tailscale state (section 9 also stores a credential in your keychain).
- **Never** attach screenshots or logs with real tailnet names, emails, IPs, auth keys or the MCP token to a public issue.

Record the environment first:

| Field | Value |
| --- | --- |
| Date and tester | |
| OS and version, architecture | |
| Desktop environment / session (Linux) | |
| Tailscale client version (`tailscale version`) | |
| Tailscale Manager version and artifact name | |
| Official Tailscale client installed alongside? | |

## 1. Install from the release artifact

- [ ] **Download** the artifact for your OS from the GitHub Releases page: Linux `.deb`, `.rpm` or AppImage; macOS `.dmg`; Windows `.msi` or `.exe`. Expected: file name contains the release version.
- [ ] **Install**.
  - Linux: `sudo apt install ./<file>.deb` (or `dnf install ./<file>.rpm`, or `chmod +x` the AppImage and run it). Expected: no unmet-dependency errors; an app-menu entry named "Tailscale Manager" with the app icon.
  - macOS: open the `.dmg`, drag to Applications, right-click the app and choose Open (the build is unsigned). Expected: Gatekeeper warns once, then the app opens.
  - Windows: run the installer. Expected: SmartScreen may warn (unsigned build); installation completes; Start-menu entry created.
- [ ] **Launch** from the menu or launcher. Expected: a window titled "Tailscale Manager" appears (about 1280 x 830, at least 900 x 620) with no blank or unstyled content; the Overview page renders in your OS light or dark theme.

## 2. First launch in each Tailscale state

Test each state that you can create; the app must never crash or show a blank page. After each, open the Debug console (`Ctrl/Cmd + backtick`) and note any red errors. When Tailscale is unreachable the Overview page shows a **Setup check** card (the same card is on the Updates page); each failing check should name the problem in plain words and give a fix. Use **Run again** after changing the state.

| # | State | How to create it | Expected |
| --- | --- | --- | --- |
| 2.1 | Tailscale **not installed** | Test on a clean VM, or temporarily rename/uninstall the client | The app opens; the Setup check reports that the command-line tool could not be started; the Updates page says Tailscale isn't installed and offers a Download link (https://tailscale.com/download). No crash or blank page. [ ] |
| 2.2 | Installed, **daemon stopped** | Linux: `sudo systemctl stop tailscaled`; macOS/Windows: quit the Tailscale app or stop its service | The Setup check reports that the background service is not running, with a fix. No raw JSON, no blank page. Starting the daemon again recovers the app without restarting it (allow for the next refresh). [ ] |
| 2.3 | **Signed out** | `tailscale logout` | The Setup check says the device is signed out. A signed-out state is shown (the sidebar status reads "Signed out"). Pressing **Sign in** opens your browser to a Tailscale login URL on https://login.tailscale.com and the app waits. **Cancel** stops the pending sign-in. After completing the login, the app moves to the connected view by itself. [ ] |
| 2.4 | **Signed in, connected** | Normal state | Overview shows devices online, your Tailscale IP in the sidebar, no error banner; the Setup check (Updates page) shows OK or informational results only. [ ] |
| 2.5 | Signed in, **disconnected** | `tailscale down` | The status reads "Disconnected"; **Connect** (tray or sidebar button) brings it back. [ ] |
| 2.6 | **Not allowed to control Tailscale** (Linux) | Remove operator permission with `sudo tailscale set --operator=` and use a normal user | The Setup check says your user is not allowed to control Tailscale, or that changes will ask for administrator approval; **Grant** on the Accounts page fixes it after the polkit prompt. [ ] |

## 3. Status accuracy against the official client

Open the official Tailscale client (or `tailscale status`) next to the app.

- [ ] Self device name, Tailscale IPv4 and IPv6 match.
- [ ] The count of devices online matches the official client's list (allow for a few seconds of delay).
- [ ] Tailnet name and MagicDNS suffix match.
- [ ] A device you know is relayed shows **relayed** with a DERP region; one on the same LAN shows **direct**. Compare with `tailscale status`.
- [ ] Key expiry dates match the admin console (https://login.tailscale.com/admin/machines).
- [ ] After you disconnect a peer (or put it offline), it turns offline in the app within the refresh interval.
- [ ] Overview health warnings match `tailscale status` health output (or are absent when there are none).
- [ ] The UI updates by itself when state changes elsewhere: run `tailscale down` and `tailscale up` in a terminal and watch the status. Linux with the daemon socket: expected within about a second (the daemon's change feed wakes the app); elsewhere within the poll interval (about 4 s with the window visible). Record what you saw.
- [ ] Linux: the app reads status from the daemon socket when it can and falls back to the `tailscale` CLI otherwise. Either way the data must be correct. Record which path the Debug console shows (Query entries show CLI calls).

## 4. Devices table

- [ ] Sorting by each column header works, and `aria-sort` / the visual indicator updates.
- [ ] Press `/` to focus search. Typing filters by name, IP and OS. Clearing restores the list.
- [ ] Selecting a row opens the device details (names, addresses, OS, path, relay, traffic, handshake, key expiry).
- [ ] **Copy IP** and **Copy MagicDNS name** put the correct text on the clipboard (paste to verify).
- [ ] Rx and Tx traffic numbers increase while you transfer data to a peer.

## 5. Ping

- [ ] Select an online peer and press **Ping**. Expected: latency in ms and whether the path is direct or via a relay, within about 15 seconds.
- [ ] Ping an offline peer. Expected: a readable failure or timeout, not a hang; the button re-enables.
- [ ] While the ping is running, other pages remain usable.

## 6. Taildrop

- [ ] **Send**: select a peer, **Send file**, enter a path to a small file, **Send**. Expected: a success toast; the file arrives on the other device.
- [ ] **Drag and drop**: drag a small file from the OS file manager onto the Devices page. Expected: the send dialog opens with that path filled in; sending works.
- [ ] A path or target with odd characters (a leading `-`, a name containing `;`) is **rejected** with an error, and nothing is sent.
- [ ] **Receive**: send a file from another device to this one, then press **Receive files** on the Devices page. Expected: the file is moved into your Downloads folder (a name clash is renamed, not overwritten) and the app lists the received file names. Note any notification (may be N/A).

- [ ] **Waiting-file awareness** (needs a second device): send a file to this device and do not receive it. Expected within about 30 s (4 s on Linux): one notification "1 file waiting from Taildrop", a **1 waiting** count on **Receive files**, a dot on the Devices navigation entry and **Receive 1 waiting file** in the tray menu. Send two more quickly: one batched notification, not three. The tray entry (or the button) receives them into Downloads and the count and tray entry disappear. Turn **Taildrop files** off under Notifications and confirm no notification. Never judged from fixtures: record whether the Debug console shows a LocalAPI read (Linux) or `debug localapi` CLI calls (macOS, Windows), and that no console window flashes on Windows.

## 7. Exit node

Use a tailnet that has at least one exit node. Disconnecting will interrupt your own traffic.

- [ ] The Exit nodes page lists the available nodes with locations.
- [ ] **Use** on a node. Expected: the button shows "Applying...", then the node is marked in use; your public IP (check with a trusted IP-echo site or `curl`) changes to that node's.
- [ ] **Turn off**. Expected: public IP returns to normal.
- [ ] Toggle **local network access** while an exit node is active; LAN devices stay reachable when enabled.
- [ ] **Suggest best node**: the result names a node from your list with a **Use it** button, and it matches `tailscale exit-node suggest`. With no suggestion available the app says so instead of failing. **Use it** behaves like **Use**.
- [ ] The state shown matches `tailscale status` and the official client.

- [ ] **Tray exit-node submenu** (macOS and Windows especially): **Exit node** lists up to 10 nodes, Tailscale's suggestion first and marked, offline ones greyed. Choosing one switches (check `tailscale status` and your public IP); the ticked entry follows; **None** clears; clicking the ticked entry does not leave a wrong tick. **Copy this device's IP** puts the address on the clipboard (Linux needs `wl-copy`, `xclip` or `xsel`; otherwise a notification shows the address).

## 8. Settings with live preferences

For each toggle: flip it, confirm the toast, then confirm with `tailscale debug prefs` (or `tailscale status`) **and** by reopening the Settings page that the value persisted and matches. Flip it back.

- [ ] Use Tailscale DNS
- [ ] Use subnet routes from other devices
- [ ] Shields up
- [ ] Tailscale SSH
- [ ] Offer as exit node
- [ ] Web client
- [ ] Automatic updates
- [ ] Hostname: change it, **Save**, then restore the original.
- [ ] Change a preference from the official client or CLI and confirm the app reflects it after refresh (it reads live preferences, not a cache).
- [ ] Serve, Funnel and Tailnet Lock status panels show their status or "not configured" without errors.
- [ ] Network page: **Run again** completes; UDP, IPv4, IPv6, NAT and relay latencies are shown with real region names.
- [ ] Setup check (Updates page): it reports command-line tool, version, service, connection, operator (Linux), AI agent server (MCP port) and credential storage, each with a plain-language result and, when relevant, a fix. Repeat it in the states from section 2 and confirm each is named correctly.
- [ ] Credential storage check: with a keychain provider running it is OK; on Linux with no Secret Service running it is informational (the keychain is not available) and nothing else breaks.
- [ ] Linux only: if operator permission is missing, **Grant** shows the polkit prompt; after approval, toggles work. Cancelling the prompt gives a readable error.

## 9. Accounts

Needs at least two accounts you control. Use throwaway accounts where possible.

- [ ] **Add account**: Accounts page, **Add account**, **Open browser**, sign in as the second account. Expected: the first account stays signed in until you switch; no password is requested by Tailscale Manager.
- [ ] Both accounts appear in the list and in the top-bar account menu; the active one is marked.
- [ ] **Switch to** the other account (from the page and from the top-bar menu). Expected: connects without a password prompt; the Overview, sidebar IP and tailnet name update.
- [ ] **Rename**: give an account a friendly label, **Save**. Expected: the label shows everywhere; it survives an app restart. Labels over 40 characters are shortened.
- [ ] **All accounts** on the Devices page: the active account is live; the other account's devices show as a **snapshot with its age**. Switch accounts and confirm the previous account now shows as a snapshot.
- [ ] **Sign out** of the active account (confirm the dialog). Expected: that account signs out; others remain; the app shows the signed-out or switch state.
- [ ] **Remove** an inactive account (confirm). Expected: it disappears from the list and its stored snapshot is gone. Re-adding it works.
- [ ] **Live view with a read-only credential.** In the admin console of the account that is *not* connected, create either an API access token (Settings, Keys) or an OAuth client with only the `devices:core:read` scope. On the Accounts page press **Live view** for that account, choose the credential type, paste it and confirm. Expected: a success message with device and online counts; the button then reads **Live view on**; the secret is never shown again.
- [ ] Devices page, **All accounts**: the other account's rows are marked **Via API** with a real Online or Offline state and a recent time; they refresh about once a minute. Compare with the admin console.
- [ ] A wrong, expired or empty credential is rejected with a readable error and is not stored. With no keychain provider running (Linux), saving fails with a readable error and nothing is written to disk.
- [ ] Verify the secret is in the keychain only (macOS Keychain Access, Windows Credential Manager, Linux `secret-tool search service com.imyourboyroy.tailscale-manager` or your keyring viewer) and **not** in `accounts.json`, `settings.json`, the Debug console or the clipboard. `accounts.json` should show only an on/off flag for the account.
- [ ] Press **Live view on** to turn it off: the credential disappears from the keychain and the account returns to local snapshots. Revoke the test credential in the admin console afterwards.
- [ ] Enable the live view on a throwaway account, then **Remove** that account without turning the live view off. Expected: its keychain item (service `com.imyourboyroy.tailscale-manager`) is gone and its entry in `accounts.json` is deleted. (Untested.)
- [ ] `accounts.json` exists, contains labels, the live-view flag and device names only (no keys, tokens or passwords), and on Linux/macOS has mode `0600` (`ls -l`).
- [ ] If `tailscale switch` is unavailable on your client, the Accounts page shows an error and the rest of the app keeps working.

### 9a. Custom control server (Headscale), DNS card, bug report ID

Needs a Headscale server you run yourself (a throwaway one on localhost or a lab host is best). Never use this against a production tailnet, and note that none of this has been run against a real Headscale server yet.

- [ ] **Validation**: Add account, Advanced: control server. These must be refused with a readable message and nothing started: `http://hs.example.com`, `https://user:pw@hs.example.com`, `hs.example.com`, `https://hs.example.com/path`, an address with a space.
- [ ] **Sign in**: enter your server's `https://` address, **Open browser**. Expected: the browser opens the server's registration page (the link starts with your server's address); complete the registration on the server (Headscale: see its registration docs). The dialog closes by itself and the account appears with a **Control server: <host>** badge.
- [ ] A server that is down or wrong: expected an error after about 15 seconds that names the address; the browser does **not** open `login.tailscale.com`.
- [ ] `tailscale debug prefs` shows your server in `ControlURL`; after switching to another account and back, the badge is still there (stored in `accounts.json` as `control_url`).
- [ ] With the Headscale account connected: Accounts page shows no Tailscale **Admin console** card (a note instead), Devices details show no **Admin console** button, the setup check has a **Control server** note, and a **NeedsMachineAuth** state does not link to login.tailscale.com.
- [ ] With another (Tailscale) account connected, the Headscale account shows **No live view** with the explanation, and `set_account_api` for it is refused.
- [ ] Local dev server: `http://127.0.0.1:<port>` is accepted; its sign-in link opens.
- [ ] **DNS card** (Network page): MagicDNS, resolvers, split DNS and search domains match `tailscale dns status`; try with MagicDNS on and off and with a custom nameserver. Look up a tailnet device name (type A) and `example.com`; a name with a space or leading `-` is refused. The MCP tools `get_dns_status` and `dns_query` return the same data and need no password prompt.
- [ ] **Bug report** (Updates page): the dialog explains what is shared and nothing runs until **Create ID** is pressed; the ID (`BUG-...`) can be copied. Try with and without the extra system checks. If it fails with "access denied", grant operator permission first (Accounts page). Record whether the ID appeared on stdout or stderr on your client.

## 10. System tray

- [ ] A tray / menu-bar icon appears (Linux GNOME needs the AppIndicator extension; see the support matrix). macOS: icon is monochrome and adapts to light and dark menu bars.
- [ ] Hovering shows a tooltip with the current connection state, and it changes after connect/disconnect.
- [ ] Left-click (Windows/Linux) shows and focuses the window; if the window is minimised it is restored.
- [ ] The icon reflects the state: connected, off (disconnected) and needs attention (for example a health warning or expiring key) look different.
- [ ] Menu: the greyed-out status line matches the real state; **Open Tailscale Manager**, **Disconnect** / **Connect** (the label follows the state; disabled while signed out), **Quit** each do the right thing (verify with `tailscale status`). **Quit** exits the app completely (check the process list).
- [ ] With an exit node active, **Stop using exit node (...)** appears and works.
- [ ] With two accounts signed in, the **Switch account** submenu lists both with the active one checked, and choosing the other switches (verify in the app and with `tailscale switch --list`).
- [ ] Menu items update after a change made elsewhere (for example `tailscale down`) within about 30 seconds without opening the window.
- [ ] Closing the window with the window button quits the app by default. Enable **Close to tray** under Settings, **This app** and confirm the window then hides and can be reopened from the tray (only test this where a tray is visible).

- [ ] **Devices conveniences**: starring a device keeps it first across sorts and after a restart; the filter chips' counts match the rows; a device that runs Tailscale SSH (enable `tailscale set --ssh` on a peer) shows **Copy SSH command** in its row menu and the pasted `ssh <name>` connects. Not yet seen against a real peer: the status field `sshHostKeys` was confirmed only as a string in the Tailscale binary.

## 11. Command palette and shortcuts

- [ ] `Ctrl/Cmd + K` opens the command palette (`Ctrl` on Linux and Windows, `Cmd` on macOS); focus lands in the search box and `Esc` closes it and returns focus.
- [ ] Typing "devices" lists **Go to Devices** and `Enter` opens it; the same works for every page.
- [ ] **Connect Tailscale** / **Disconnect Tailscale** (the label follows the state), **Refresh status now**, **Switch to <account>** (when several accounts exist), **Copy this device's IP**, the theme commands and **Toggle debug console** each work.
- [ ] `Ctrl/Cmd + 1` to `9` switch pages, `/` focuses the device search, and `Ctrl/Cmd + backtick` toggles the Debug console. On macOS confirm none of these conflict with a system shortcut.
- [ ] The palette works with the keyboard alone, and a screen reader announces the list entries.

## 12. Notifications, launch at login, single instance, window state

Mark each **N/A (not in this build)** if the feature is not present in the UI of the build you are testing.

- [ ] **Notifications** (on macOS the first one triggers the OS permission prompt; also try Don't Allow, which should log a warning and show nothing): press **Send a test** under Settings, **This app**, Notifications. Expected: a native notification (on macOS, after the OS permission prompt). Then trigger real ones: `tailscale down` / `up` (connection), and, if you can, an expiring key or an offline exit node. At most three notifications appear per change, and each key-expiry threshold fires once. Turn each notification category off and confirm it stops.
- [ ] **Launch at login**: enable it, log out and back in. Expected: the app starts. With **Start in the tray** on, it starts hidden in the tray; with it off, the window opens. Disable launch at login, log out and in: it does not start. Confirm the setting matches the real login item (the app reads the OS state).
- [ ] **Single instance**: launch the app a second time (also from the launcher while it is hidden in the tray). Expected: no second window or tray icon; the first window is shown and focused.
- [ ] **Window state**: move and resize the window, quit and relaunch. Expected: same position and size.

## 13. MCP token and local server

Token path: Linux `~/.config/com.imyourboyroy.tailscale-manager/mcp-token`; macOS `~/Library/Application Support/com.imyourboyroy.tailscale-manager/mcp-token`; Windows expected under `%APPDATA%\com.imyourboyroy.tailscale-manager\mcp-token` (verify and record the real path).

- [ ] The **AI agents** page shows the endpoint `http://127.0.0.1:46382/mcp` and a token that is hidden until you press the eye button, and the copy button works.
- [ ] The token file exists and, on Linux/macOS, `ls -l` shows `-rw-------`. On Windows, record the ACL (`icacls <file>`). Do the same for `settings.json` (same folder) and `accounts.json` (data folder).
- [ ] With another program already bound to port 46382 (for example `python3 -m http.server 46382 --bind 127.0.0.1` started before the app), the setup check reports that the MCP port is taken, the Debug console logs the bind failure, and the rest of the app still works.
- [ ] The built-in tool tester runs `tools/list` and `get_status` successfully.
- [ ] Run these from a terminal (Linux/macOS shown; on Windows use `curl.exe` in PowerShell with the token pasted manually). Replace `TOKEN` handling to suit your shell.

```bash
TOKEN=$(cat "$HOME/.config/com.imyourboyroy.tailscale-manager/mcp-token")   # macOS: ~/Library/Application Support/...
curl -s http://127.0.0.1:46382/                                                           # liveness, no auth
curl -s -o /dev/null -w '%{http_code}\n' http://127.0.0.1:46382/mcp                       # expect 401
curl -s -o /dev/null -w '%{http_code}\n' -H "Authorization: Bearer wrong" http://127.0.0.1:46382/mcp   # expect 401
curl -s -o /dev/null -w '%{http_code}\n' -H "Origin: https://example.com" -H "Authorization: Bearer $TOKEN" http://127.0.0.1:46382/api/status   # expect 403
curl -s -o /dev/null -w '%{http_code}\n' -H "Host: evil.example" -H "Authorization: Bearer $TOKEN" http://127.0.0.1:46382/api/status           # expect 403
curl -s -H "Authorization: Bearer $TOKEN" http://127.0.0.1:46382/api/status | head -c 300   # expect {"success":true,...}
curl -s -H "Authorization: Bearer $TOKEN" -H 'Content-Type: application/json' \
  -d '{"jsonrpc":"2.0","id":1,"method":"tools/list"}' http://127.0.0.1:46382/mcp           # expect the full tool list (see the AI agents page)
```

- [ ] Results match the "expect" notes above.
- [ ] From another device on the tailnet, `curl http://<this device's Tailscale IP>:46382/` **fails to connect** (the server is bound to loopback only).
- [ ] With an MCP client (for example Claude Code, command on the AI agents page), the `get_status` tool returns data; a write tool such as `set_exit_node` with an invalid value such as `--bad` is refused with a validation error.
- [ ] Stdio mode: add the **stdio** command from the AI agents page to an MCP client and list the tools (Windows too). On Linux and macOS: `printf '%s\n' '{"jsonrpc":"2.0","id":1,"method":"tools/list"}' | tailscale-manager --mcp-stdio` prints one JSON response line listing the tools and exits when stdin closes, without opening a window.
- [ ] Occupy port 46382 before starting the app (for example `python3 -m http.server 46382 --bind 127.0.0.1`): the page says it is not listening. Stop the other program: within about 10 seconds it listens, without a restart.
- [ ] **Replace** the token on the AI agents page: a client with the old token gets 401, one with the new token works.
- [ ] Run each command shown on the AI agents page as copied, in the system's default terminal (PowerShell on Windows).
- [ ] In a terminal, `status`, `devices`, `ping <device>`, `accounts` and `doctor` print the same facts as the window, and no window opens. On Windows try both PowerShell and Command Prompt.
- [ ] `send_file` is missing from an agent's tool list. Allow it on the AI agents page: a file from Downloads arrives on the other device, and a file under `.ssh` is refused.
- [ ] Delete the token file with the app closed, start the app, and confirm a new token is generated and the old one no longer works.

## 14. Uninstall

- [ ] Quit the app, then uninstall: Linux `sudo apt remove tailscale-manager` (or the `.rpm` equivalent, or delete the AppImage / run `./scripts/install-linux.sh --uninstall` for a source install); macOS drag the app to the Trash; Windows Settings, Apps, Uninstall.
- [ ] The launcher entry, tray icon and any autostart entry are gone.
- [ ] Tailscale itself is untouched: `tailscale status` still works and you are still signed in.
- [ ] If you enabled the live view for testing, confirm no keychain item (service `com.imyourboyroy.tailscale-manager`) remains after uninstalling accounts, and revoke the test credential in the admin console.
- [ ] Note whether `mcp-token`, `settings.json` and `accounts.json` remain (expected: they remain, because settings are kept; document the exact paths you found).
- [ ] Reinstall the same version: previous labels and the token are picked up again.

## 15. In-app updates

Needs two releases: install the **older** release artifact first, then make the newer release's manifest reachable by publishing its draft. Only release builds can install an update (a debug build refuses), so rehearse with real artifacts and only against a release you intend to publish. Pipeline background: [RELEASING.md](RELEASING.md).

- [ ] **Updates page, nothing newer**: **Check now** reports "Up to date" and shows the installed version, install type and a last-checked time. Install type matches how you installed it (AppImage, macOS app, Windows installer, Linux package).
- [ ] **A newer release exists**: within the check interval (or after **Check now**) the page offers the new version with its release notes as plain text, an attention dot appears on **Updates** in the sidebar, one desktop notification appears (not again for the same version after a restart), and the tray menu shows "Update available: X".
- [ ] **Skip this version** removes the dot and tray entry and the notification does not return; **Check now** shows the version again ("You skipped this version") and it can still be installed. A newer release is offered again.
- [ ] **Turn off "Check for updates automatically"**, restart, and confirm no check happens on its own (the debug console shows no "Update check" line) while **Check now** still works.
- [ ] **Download and install** shows a progress bar that reaches 100%, then "downloaded and verified". The Tailscale connection stays up throughout (`tailscale status` is unchanged).
- [ ] **Restart and update**: the app closes and reopens by itself on the new version (macOS and Linux relaunch the app; Windows runs the installer for the current user and the app reopens). The window is shown even if "Start in the tray" is on, with an "Updated to X" banner and a working **What's new** link. Window size and position are kept. There is no second app instance left behind (one process, and the AI agents page shows the MCP server listening).
- [ ] **Tamper test** (optional, on a throwaway copy): serve a manifest whose package was modified; the page shows "failed its signature check" and nothing is installed.
- [ ] **Offline**: with no network, **Check now** shows "Could not reach GitHub" without hanging, and the automatic check stays silent.
- [ ] **Not installable**: on a `.deb` / `.rpm` install the page explains that the package manager owns the files and offers **Open release page** (or, when the release carries a package for it, installs it after an administrator prompt); from a mounted macOS disk image it explains moving the app to Applications.
- [ ] **No permission**: install the app in a folder you cannot write to (for example a system location as a standard user) and confirm the error says the app cannot replace itself, not a raw error.

### 15a. Updates of the Tailscale client

- [ ] The Updates page names the right package manager for how Tailscale was installed, and the installed version equals `tailscale version`.
- [ ] macOS with the App Store or downloaded app: opening the page does **not** open the Tailscale window, and the page says how to update instead of offering a button.
- [ ] With an older client from APT, DNF, Zypper, Homebrew (formula) or winget: **Update** asks for approval, then the page shows the new version.
- [ ] Dismiss the administrator prompt: the message says nothing was changed.

## 16. Sharing (Tailscale Serve and Funnel)

Changes real Tailscale state. Start with `tailscale serve status` and note what is already shared: **do not run "Reset all" on a device whose shares you want to keep.** Only a single plain-HTTP add, list and remove was run on real hardware (Linux, Tailscale 1.106.4; see the CHANGELOG); everything else below has **not** been run for real. Use a throwaway local server for every target, for example `python3 -m http.server 18765 --bind 127.0.0.1`. The Sharing page needs Tailscale 1.60.0 or newer and, for HTTPS shares, HTTPS Certificates enabled in the admin console (DNS).

Tailnet only:

- [ ] **Empty state**: with nothing shared, the **Sharing** page shows "Nothing is shared"; `Ctrl/Cmd + 9` and the palette's **Go to Sharing** open it.
- [ ] **Add**: **Share a service** with port `18765`, **Share as** HTTP, then open the shown address from another device on your tailnet. Expected: the directory listing loads; the row says **Tailnet only**; `tailscale serve status` agrees.
- [ ] **Path and port**: add a second entry with path `/files` and, under **More options**, a shared port. The new row appears with the matching address; the first entry is unchanged.
- [ ] **Not loopback**: the form offers only 127.0.0.1, localhost and [::1]; an MCP `serve_proxy` call with `target_host` `192.168.1.5` is refused before anything runs.
- [ ] **Copy address** copies the exact URL; **Stop sharing** removes just that row (`tailscale serve status` agrees).
- [ ] **Entries made on the command line** (`tailscale serve --bg 18765`, a path mount, `--tcp`) appear in the list with the right mode and target. An entry made with `tailscale serve` **without** `--bg` shows as a running session and cannot be removed from the app.
- [ ] **Reset all** asks for confirmation, then empties the list (`tailscale serve status` says "No serve config").
- [ ] **Errors read well**: on a tailnet without HTTPS Certificates enabled, adding an HTTPS share shows an actionable message (not raw CLI text); as a Linux user without operator permission the message points to the operator fix and no password prompt appears.
- [ ] **Old client**: with a Tailscale older than 1.60.0 (if you can), the page says which version is needed.

Funnel (public internet). Do this only on a throwaway service, and only if you accept it being public for a few minutes. Funnel also needs the `funnel` node attribute for this device in your tailnet policy.

- [ ] Add an **HTTPS** share of `18765` on port 443. **Actions, Make public…** opens a dialog that names the exact public address, warns that anyone on the internet can reach it, and keeps **Make public** disabled until you flip the acknowledgement switch.
- [ ] After confirming, the row shows a red **Public** badge and the banner at the top counts it. From a device **not** on your tailnet (a phone on mobile data), the address loads. `tailscale funnel status` agrees.
- [ ] If the tailnet policy does not allow Funnel, the dialog shows the "node attribute" message and nothing becomes public.
- [ ] **Make private** returns the entry to **Tailnet only**: the address no longer loads from outside the tailnet and `tailscale funnel status` shows nothing public. If the row stays **Public**, record the exact CLI version and `tailscale serve status --json`; the app reports "STILL PUBLIC" in that case.
- [ ] Add an entry on port 8080: **Make public…** is not offered and the menu says Funnel only works on ports 443, 8443 and 10000.
- [ ] With an entry public, an MCP `serve_proxy` to that port and an MCP `serve_remove` of that entry are both refused, and no MCP tool can enable Funnel.
- [ ] **Clean up**: **Reset all**, then confirm `tailscale serve status` and `tailscale funnel status` are empty.
- [ ] **Shared folders**: without `drive:share` the card explains the policy change. With it: share a test folder, open it from another device at `http://100.100.100.100:8080`, rename it, stop sharing it. No administrator prompt appears, and on Linux the share works as your user, not root. On a Mac with the Tailscale app the card points to that app.
- [ ] **HTTPS certificate** (makes the device's name public in certificate logs): both files appear in the chosen folder, the key is readable only by you, and the debug console shows no key.
- [ ] **Traffic** (Network page) matches `tailscale metrics print`.

## 17. Admin access (needs a real admin credential)

Nothing in this section has been run against the real Tailscale API; the code is only tested against a local fake server. Use a **test tailnet**, not production. Create an OAuth client in the admin console (Settings, Trust credentials) with the scopes you want to test: `devices:core:read`, `devices:routes`, `policy_file`, and for device management `devices:core` and `auth_keys` (Tailscale requires tags on those). Record what Tailscale actually returns where a step fails.

- [ ] Accounts, **Admin access**, Set up: pasting a wrong secret is refused and nothing is saved. A valid one is saved and every capability stays **off**. `accounts.json` (data folder) holds flags only; the secret is in the keychain only (search the data and config folders for it: nothing).
- [ ] **Check** shows the reads as working and names missing scopes. Remove a scope in the admin console and check again: the failing scope is named.
- [ ] With "Read" off, the Policy page offers nothing and `get_policy` over MCP is refused with a message (no network call). Turn on "Read": the policy and its ETag appear; `list_admin_devices` returns the devices.
- [ ] Have a device advertise a route (`tailscale set --advertise-routes=192.168.99.0/24`). It shows "waiting for approval" in Devices details. With "Approve routes" off, Approve is hidden and `approve_routes` is refused. Turn it on and approve: the admin console shows it approved. Try `approve_routes` with a route the device does not advertise: refused.
- [ ] Propose a policy through MCP (`propose_policy`) with a harmless edit: it appears on the Policy page with a diff and the nav dot, and the live policy is unchanged. Approve it: the admin console shows the new policy and a backup file exists in `policy-backups/` (`-rw-------`). Edit the policy in the admin console after proposing a second one: applying is refused as stale and nothing is written.
- [ ] Propose an invalid policy: Tailscale's validation error is shown and nothing is filed.
- [ ] Confirm the exact status code Tailscale returns when `If-Match` is stale (the code assumes 412) and that the policy ETag header is present on GET.
- [ ] Device management (window only): authorize, expire, tag and delete a throwaway device, each after a confirmation. Create an auth key: default one day, single use; it is shown once and not in any file or the debug console.
- [ ] Confirm with an OAuth client that the token response lists `scope` (the Check button relies on it when present) and note the result.
- [ ] Linux: with the app closed, `tailscale-manager --mcp-stdio` can read the keychain and use an enabled capability. macOS and Windows: record whether the headless process can reach the keychain item and whether a prompt appears.

## 18. Agent layer (instructions, resources, prompts, controls, skill)

Covered by unit tests against the dispatcher; nothing here has been run with a real agent client.

- [ ] Connect Claude Code (`claude mcp add ...`). `/mcp` shows the server with its tools; the server instructions are visible to the model; ask it to read `tailscale://guide` and it can.
- [ ] Ask the agent to "diagnose why <device> is slow": it follows the order get_status, ping, run_netcheck, run_diagnostics and changes nothing.
- [ ] Turn **Read-only mode** on: the agent's next `tools/list` has no write tools (a client may need a reconnect to refresh) and a forced `set_prefs` call comes back refused with the read-only message. Turn it off again.
- [ ] With the window open and read-only on, edit `agent-controls.json` by hand to `{"read_only":false}`: the next agent write is still refused, the file is put back, and Recent activity shows "Settings changed outside the app". Delete the file: same result.
- [ ] Switch a single tool off (for example `whois`): it vanishes from the agent's list and a direct call is refused. Do the same through `--mcp-stdio` while the window is open: both honour the same choice.
- [ ] **Recent activity** shows the calls with the right outcome (Done, Failed, Refused by your settings). Open `agent-activity.jsonl` in the data folder: it is `-rw-------` and holds no device names, addresses or output.
- [ ] **Teach your agent, Install** writes `SKILL.md` to `~/.claude/skills/tailscale-manager-agent/`; Claude Code lists the skill after a restart. After an app update the card offers **Update** when the guide changed.

## 19. Window, map, details panel, SSH and choosers

- [ ] **Map** (Overview): every device appears once. Expected: line styles match `tailscale status` (direct, relay, idle, offline); choosing a device opens its details.
- [ ] **Traffic**: copy a large file to another device. Expected: the Overview, the device row, the details panel and the status bar all show the rate, and it falls back when the copy ends.
- [ ] **History**: disconnect and connect a second device. Expected: one line for each change.
- [ ] **Details panel**: choose a device, use the arrow keys, press `Esc`. Expected: the panel follows the selection and closes. Ping draws a latency chart until stopped.
- [ ] **Open SSH in a terminal** on a device running Tailscale SSH. Expected: your terminal opens with a working, visible session (Windows: Windows Terminal, or a console window without it).
- [ ] **Choosers**: Send file, Share a folder and Save certificate files. Expected: the system chooser opens in front of the window; Cancel changes nothing.
- [ ] **Drop files** on a device row, also with display scaling at 150 %. Expected: the row under the pointer is highlighted and is the one the files go to.
- [ ] **Tray under load**: open the tray menu repeatedly while devices come and go. Expected: no freeze; when the Tailscale service stops, the menu says it is unavailable.
- [ ] **Smallest window** (drag it as narrow as it goes): the device list shows name, address and connection with nothing drawn over anything else; long names end in an ellipsis.
- [ ] **Permissions card** (Linux): shows your user name. Start the app with `USER` and `LOGNAME` unset: it still does.
- [ ] **Themes**: System, Light, Dark, and change the desktop's theme while on System. Expected: the window follows at once.

## Result summary (copy into an issue or PR)

| Section | Pass / Fail / N/A | Notes and issue links |
| --- | --- | --- |
| 1 Install | | |
| 2 Tailscale states | | |
| 3 Status accuracy | | |
| 4 Devices | | |
| 5 Ping | | |
| 6 Taildrop | | |
| 7 Exit node | | |
| 8 Settings | | |
| 9 Accounts | | |
| 10 Tray | | |
| 11 Command palette and shortcuts | | |
| 12 Notifications, launch at login, single instance, window state | | |
| 13 MCP | | |
| 14 Uninstall | | |
| 15 In-app updates | | |

## Capturing a bug report

1. Reproduce the problem with the **Debug console** open (`Ctrl/Cmd + backtick`, or the Debug console button in the sidebar). It keeps the last 500 entries in memory only; they are lost when the app quits, so copy them before closing.
2. Press **Clear log** (trash icon), reproduce the problem once more so the log contains only the relevant steps, then press **Copy visible log**. Use the level filter (All, Query, Info, Warn, Error) to narrow what is copied; keep **Query** entries, because they show the exact `tailscale ...` command lines.
3. Include: the first startup line ("Tailscale Manager vX.Y.Z initialized on OS=... Arch=..."; if it has scrolled out of the buffer, give the version and OS yourself), the **Warn** and **Error** entries around the failure, and the command output of any failing entry.
4. Also record: OS and version, desktop environment, `tailscale version`, how you installed the app, and what the **official** Tailscale client shows for the same thing.
5. **Redact** before sharing: tailnet names and MagicDNS suffixes, device names, emails, IP addresses, auth keys (`--auth-key=` is already masked; check anyway), sign-in URLs, and the MCP token. Replace values consistently (for example `device-a`, `100.64.0.x`) so the log stays readable.
6. Open an issue with the bug report template, paste the redacted log in the log field, and attach redacted screenshots. For a suspected vulnerability, do not post a public issue; follow [SECURITY.md](../SECURITY.md).

## Linux AppImage window buttons

- [ ] Launch the AppImage on a desktop whose titlebar normally shows minimize, maximize and close (Ubuntu, for example). Expected: all three buttons, in the desktop's usual positions. The Debug console shows "Titlebar buttons follow the desktop: ...". Verified only by log line so far (the applied layout was confirmed with a debug build with `APPIMAGE` set); the visible buttons were not yet seen in a real AppImage.
