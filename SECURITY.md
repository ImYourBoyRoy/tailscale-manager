# Security Policy

Tailscale Manager is an unofficial desktop GUI and local MCP server for Tailscale. It can change
the configuration of your VPN, so security reports are taken seriously.

## Reporting a vulnerability

Please report vulnerabilities **privately**. Do not open a public issue, pull request or discussion
for a suspected vulnerability.

1. Go to the repository's **Security** tab: <https://github.com/imyourboyroy/tailscale-manager/security>.
2. Choose **Report a vulnerability** (GitHub private vulnerability reporting / security advisories).
3. Include the app version, operating system, how you installed it, the steps to reproduce, the
   impact you expect, and any proof of concept. Remove real tailnet names, device names, IP
   addresses, auth keys, API tokens and MCP tokens from anything you attach.

If private reporting is unavailable for any reason, open a public issue that says only that you
need a private channel for a security report, with no technical details, and the maintainer will
arrange one.

What to expect (best effort; this is a single-maintainer project):

- Acknowledgement within 7 days.
- An initial assessment within 14 days.
- A fix or a documented mitigation, and a coordinated disclosure through a GitHub security
  advisory, once a fix is released. Reporters are credited unless they ask not to be.

## Supported versions

| Version | Supported |
| --- | --- |
| 1.x (latest release) | Yes |
| Anything older, or unreleased commits | No |

Only the latest 1.x release receives security fixes. See the
[latest release](https://github.com/imyourboyroy/tailscale-manager/releases/latest) and
[CHANGELOG.md](CHANGELOG.md).

## Scope and threat model

Tailscale Manager runs as your normal desktop user. It does not replace or modify the Tailscale
daemon; it calls the official `tailscale` command-line client and reads its output. Details of the
design are in [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md).

### What the application is designed to protect against

- **Other websites and browser tabs** talking to the local MCP server. The server listens on
  `127.0.0.1:46382` only, refuses any request that carries an `Origin` header, refuses any `Host`
  header that is not a loopback name (`127.0.0.1`, `localhost`, `[::1]`; this blocks DNS
  rebinding), and sends no CORS headers.
- **Unauthenticated local callers and other local users** of the MCP server. `/mcp`, `/api/status`
  and `/api/peers` require `Authorization: Bearer <token>`. The token is 256 random bits
  (from the operating system's random source) and is compared in constant time. It is stored in a file that
  is created owner-only (mode `0600` on Linux and macOS) in the application's config directory.
  Failed attempts are logged.
- **Command injection through the Tailscale CLI wrapper.** Every value that becomes a CLI argument
  (peer, exit node, routes, hostname, account, operator, auth key) is validated against a narrow
  character set and may not start with `-`, so user, UI or agent input cannot become a CLI option.
  Child processes are started with an argument vector, not through a shell.
- **Injection through privilege elevation.** Elevated commands go through `pkexec` (Linux),
  `osascript ... with administrator privileges` (macOS) or PowerShell `Start-Process -Verb RunAs`
  (Windows, UAC). Arguments are checked against an allow-list (`A-Z a-z 0-9 . _ : / = , @ + -`) and
  refused, never escaped, when they contain anything else. The package updater elevates fixed,
  constant command strings only.
- **Leakage or misuse of API credentials.** The optional "live view" of other accounts uses a
  read-only Tailscale API access token or OAuth client that you create yourself. It is stored
  only in the operating system keychain (macOS Keychain, Windows Credential Manager, Linux Secret
  Service), under the service name `com.imyourboyroy.tailscale-manager`; `accounts.json` records
  only an on/off flag. The secret is sent only to `https://api.tailscale.com`, in an
  `Authorization` header or the OAuth token request body, never in a URL. Redirects are not
  followed, plain `http` is refused (except loopback in tests), `Debug` output of credential types
  is redacted, and error text is fixed and never includes the credential or server-supplied text.
  The web layer passes the secret to Rust once and never stores or logs it. The app only needs the
  `devices:core:read` scope and only lists devices. If no keychain provider is available the
  feature is unavailable; the secret is never written to a file instead.
- **Accidental or agent-driven public exposure (Funnel).** Tailscale Funnel makes a service on this
  device reachable by anyone on the internet, with no Tailscale account. The app and MCP tools
  therefore treat it separately from tailnet-only Serve: only loopback targets (`localhost`,
  `127.0.0.1`, `[::1]`) can be shared; Funnel can be switched on only from the app's Sharing page,
  where Rust refuses unless the caller echoes the exact public URL it computed itself (the UI
  shows it and requires an explicit acknowledgement); and **no MCP tool can enable Funnel, reset
  everything, overwrite an existing entry, or change an entry or port that is already public**.
  Funnel applies per port, so the dialog lists every entry on that port. Serve and Funnel
  commands never use the elevation fallback, so a missing operator permission is reported, not
  escalated. Every change re-reads the live configuration first and verifies the result
  afterwards ("Make private" reports loudly if the entry is still public). This relies on the
  tailnet's own gates (HTTPS certificates, the `funnel` node attribute) for authorisation; the app
  cannot grant them.
- **A shared folder giving away more than intended.** Taildrive serves files with the permissions of the user
  who shared the folder. The app never creates shares as administrator, refuses a whole disk or the folder that
  holds everyone's home folders, and refuses a name already in use. Who may open a share is decided by the
  grants in your tailnet policy. Agents can list shares, not change them.
- **Leaking a certificate's private key.** `tailscale cert` writes the key straight to the folder you name; it
  never enters the app, the debug log or the agent interface.
- **An agent sending files off the computer.** `send_file` (Taildrop to a device on your tailnet) is hidden and
  refused until you switch it on. It resolves links first, then accepts only a regular file inside your home
  folder with no hidden or app-data folder in its path (where keys, tokens and browser profiles live), up to
  256 MB. Agents cannot switch on Tailscale SSH, through `connect` or `set_prefs`.
- **Secret leakage in logs.** `--auth-key` values are masked in the in-app debug log. The log is
  an in-memory ring buffer; it is not written to disk by the application.
- **Account passwords.** The application never asks for, receives, or stores a Tailscale or
  identity-provider password. Sign-in is performed by `tailscale login` / `tailscale up` in your
  browser.
- **Over-privileged web view.** The window has only the `core:event:default` capability; app
  commands are defined in Rust. Links open through a command that accepts `https://` URLs only.
  A content security policy is set in `src-tauri/tauri.conf.json` (no `unsafe-inline` for styles or scripts).

### Other entry points

- **MCP over stdio** (`tailscale-manager --mcp-stdio`) has no token: it is reachable only by the
  process that launched it and offers the same tools as the HTTP endpoint. Only configure it in
  clients you trust to run the binary. It follows the agent controls file but cannot defend it (see
  "Agent controls are a guard rail, not a sandbox" below).
- **Daemon LocalAPI socket.** On Linux the app reads status, preferences and profiles directly
  from `tailscaled`'s Unix socket (`TS_SOCKET`, `/var/run/tailscale/tailscaled.sock` or
  `/run/tailscale/tailscaled.sock`) and listens to its change feed. The client is hand-written and
  strictly read-only (GET requests); it deserialises only typed fields, never puts response bodies
  into error messages (except a daemon's own short plain-text error), and any failure falls back to
  the CLI. Access to the socket is governed by the file permissions and the daemon's own
  authorisation; the app gains no privilege from it. Changes to Tailscale are made only through the
  validated CLI path.
- **Outbound network use.** Besides the local daemon and the `tailscale` CLI, the app contacts
  `https://api.tailscale.com` only if you enable the live view or admin access, your package manager
  when the Updates page checks or upgrades the Tailscale client (and, when it cannot name a version,
  `pkgs.tailscale.com` through the client's own `tailscale version --upstream`), and `https://github.com` (the release manifest, and
  the package when you choose to install) for its own updates, at startup and about twice a day
  unless you turn that off. It opens no other network listener besides the MCP port.
- **App updates.** Packages are signed with a minisign key (`TAURI_SIGNING_PRIVATE_KEY`, held only as
  a repository secret and in the maintainer's backup). The matching public key is compiled into the
  app; a download that does not verify is never installed. `requireSignedVersion` binds each
  signature to its version, so a tampered manifest cannot pair a newer version number with an
  older, genuinely signed build (a downgrade). The manifest itself is fetched over HTTPS from the
  repository's releases. Installation happens only after the user presses the button, and the web
  view holds no updater permission. If the signing key is lost, existing installs cannot be updated
  in place and must be reinstalled; if it leaks, release a new key by shipping a manual installer.
  Operating-system code signing is a separate protection and is not in place yet.

### Data the application stores

| Data | Location | Notes |
| --- | --- | --- |
| MCP bearer token | `<config dir>/com.imyourboyroy.tailscale-manager/mcp-token` | Owner-only file on Linux and macOS. On Windows the file is created without an explicit ACL and inherits the permissions of your profile directory. |
| App settings (launch at login, close to tray, notification toggles) | `<config dir>/com.imyourboyroy.tailscale-manager/settings.json` | Owner-only, written atomically. No secrets. |
| Account labels, live-view on/off flag, and per-account device snapshots (local or read through the API) | `<data dir>/com.imyourboyroy.tailscale-manager/accounts.json` | Owner-only, written atomically. Holds device names and addresses of your own tailnets. Never keys, tokens or passwords. |
| Optional admin credential (write-capable) and its capability flags | Keychain entry `admin-access\|<account key>`; flags in `accounts.json` | The credential is never a file. Flags are not secrets. |
| Agent controls (read-only mode, switched-off tools) and the agent activity record | `<data dir>/com.imyourboyroy.tailscale-manager/agent-controls.json`, `agent-activity.jsonl`, `agent-activity.lock` (empty) | Owner-only. No secrets. The activity record keeps the tool, time, outcome, a fixed failure category and argument *names* only, never values or results; above 256 KiB it is trimmed to the last 300 entries. |
| Pending policy proposal and policy backups | `<data dir>/.../policy-pending.json`, `policy-backups/` | Owner-only; contain policy text. Last 20 backups per account kept. |
| Theme, last page, sidebar state | Web view local storage | Not sensitive. |
| Optional Tailscale API credential (live view) | Operating system keychain / Secret Service | Never a file. Removed from the keychain when you turn the live view off. Removing an account from the app also deletes its keychain item and its stored data in `accounts.json`. A Secret Service provider must be running on Linux; macOS may show a keychain access prompt (untested). |

### Admin access (optional credential class)

Off by default. When you enable it for an account, the app holds a **write-capable** Tailscale credential (an OAuth client or an API access token) in the operating system keychain under its own entry, separate from the read-only live-view credential. It is never written to a file, logged, returned over IPC or MCP, or shown after it is saved, and it is sent only to `https://api.tailscale.com`.

- Four capabilities are switched on separately per account. A disabled capability is refused before the keychain or the network is touched; write capabilities require "read".
- What the MCP server (and so an AI agent) can do with it: read devices, routes and the policy; validate policy text; approve subnet routes and exit nodes a device **currently advertises** (never revoking anything); and **file a pending policy change**. It has no tool that applies a policy, deletes, expires or authorizes a device, sets tags, or creates an auth key, and a test fails the build if one appears.
- Applying a policy happens only in the window: it re-reads the policy, refuses if its ETag changed since the proposal, writes an owner-only backup (`policy-backups/` in the data directory, last 20 per account) before writing, and sends `If-Match`. Backups and the pending proposal contain your policy text; they are owner-only files.
- Anyone holding the MCP bearer token (or able to run `--mcp-stdio` as you) can use the capabilities you enabled, so enable only what you need and prefer an OAuth client limited to those scopes. An API access token acts with your whole user's permissions.
- Not verified against the real Tailscale API; tested against a local fake server only.

### Known limitations (accepted or under review)

- **Same-user malware is out of scope.** Any process running as you can read the token file, call
  the `tailscale` CLI directly, or drive the app. The token protects against other users and
  against web pages, not against code already running as you.
- **Agent controls are a guard rail, not a sandbox.** Read-only mode and the per-tool switches
  (AI agents page) are enforced in Rust on every MCP request, so a well-behaved or mistaken agent
  cannot use a tool you turned off. They do not stop an agent that can run commands as you: it can
  call the `tailscale` CLI directly, read the token file, or edit `agent-controls.json`. The app
  makes that last case visible rather than impossible: while the window is open it keeps its own
  copy of the controls, checks the file on every request, puts its copy back if the file was edited,
  deleted or corrupted, and lists "Settings changed outside the app" under Recent activity. It
  cannot protect a `--mcp-stdio` process that the agent's own client starts (that process reads the
  file and nothing else), or any moment when the window is closed. To hold back an agent you do
  not trust: keep it away from your shell and files, run it as a different OS user or in a
  sandbox, give the admin API only the capabilities you need, and limit it with your tailnet's
  access rules and tags.
- **Port squatting.** If another local process binds `127.0.0.1:46382` before the app does, the
  MCP server cannot start (this is logged), and an MCP client configured with the real token
  would send that token to the squatter. Treat an unexpected "failed to bind" log line as a
  warning, and replace the token on the AI agents page once the port is free again. The app retries
  the port every 10 seconds.
- **The token is a long-lived credential.** There is no automatic rotation; **Replace** on
  the AI agents page issues a new one and the old one stops working at once. Anyone holding it can
  use the write tools (`connect`, `disconnect`, `switch_account`, `set_exit_node`, `set_prefs`,
  `serve_proxy`, `serve_remove`, and `send_file` if you allowed it). `serve_proxy` can expose any local port to your tailnet (never to
  the internet), so tailnet access controls still matter.
- **Unauthenticated liveness endpoint.** `GET /` returns the product name and version only.
- **Unsigned builds.** Release artifacts are currently unsigned (see the README). Verify that you
  downloaded them from this repository's Releases page.
- **Platform coverage.** The security controls are implemented for Linux, macOS and Windows, but
  only Linux has been exercised on real hardware so far (see
  [docs/SUPPORT_MATRIX.md](docs/SUPPORT_MATRIX.md)). The macOS and Windows elevation paths, the
  Windows token-file permissions, and the keychain integration on every platform are untested.
- **Custom control servers.** The address you enter for `tailscale login --login-server` is validated strictly (https, or http for loopback only; no credentials, path or whitespace) and passed as a single argument, never through a shell. A sign-in link the client prints is opened automatically only when it points at that same host; otherwise it is shown but not opened. The app cannot judge whether a server you choose is trustworthy: it will see your device's traffic metadata and can add devices to your network. Behaviour against a real Headscale server has not been tested.
- **Bug report IDs.** `tailscale bugreport` writes a marker into the diagnostic logs of the Tailscale client; whether those logs are uploaded to Tailscale is a setting of the client, not of this app. The app runs it only after a confirmation click and exposes it to agents nowhere. It has not been run against a real daemon by the author.
- **DNS lookups** go to Tailscale's own resolver (100.100.100.100) and may be visible to the resolvers configured for your tailnet. Names and record types are validated before they reach the CLI.
- **Credential scope is your responsibility.** The app cannot stop you pasting a token with broader
  scope than needed. Create a read-only credential (an OAuth client limited to `devices:core:read`
  does not expire; API access tokens expire after at most 90 days), and revoke it in the admin
  console if you stop using the feature or suspect exposure.

### Out of scope

- Vulnerabilities in Tailscale itself (the daemon, the official client, the coordination server,
  DERP relays). Report those to Tailscale through their own channels.
- Vulnerabilities in third-party dependencies with no demonstrated impact on this application.
  Please still tell us about a vulnerable dependency; Dependabot tracks updates.
- Attacks that need prior code execution as the same user, or physical access to an unlocked
  machine.
- Misconfiguration of your tailnet policy, ACLs or exit nodes.
- Denial of service against the local MCP server by a local user, social engineering, and
  findings from automated scanners without a working exploit.
- Issues in forks or modified builds.

## Safe harbour

Good-faith security research is welcome. If you follow this policy, the maintainer will not
pursue or support legal action against you for your research on this project. Good faith means:

- Test only on your own machines, tailnets and accounts. Do not access, modify or retain data
  that belongs to others, and do not degrade service for other people.
- Report promptly and privately, give a reasonable time to fix the issue before any public
  disclosure, and do not exploit an issue beyond what is needed to demonstrate it.
- Do not use social engineering, physical attacks, or attacks on infrastructure that is not part
  of this repository (including Tailscale's services and GitHub).

This is a statement of intent by an individual maintainer; it cannot bind third parties such as
Tailscale Inc. or GitHub, and it does not authorize testing of their systems.
