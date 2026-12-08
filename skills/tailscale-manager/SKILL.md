---
name: tailscale-manager
description: Operates, builds, tests, and integrates the Tailscale Manager (Tauri v2 + Svelte 5 + Rust + embedded MCP server). Use when controlling Tailscale from an agent, checking tailnet status, running the quality gates, or changing the app's UI or IPC layer.
---

# Tailscale Manager — Skill Guide

Cross-platform desktop app (Linux, macOS, Windows) built with Tauri v2, Rust, Svelte 5 (runes) and TypeScript.
It shows what Tailscale's own UI hides (per-device connection path, relay, traffic, key expiry) and embeds an
MCP server on `127.0.0.1:46382/mcp` so agents can inspect and control a tailnet.

## Entry points

- Frontend: `src/App.svelte` (shell), `src/lib/views/` (one file per page), `src/lib/state/` (store + toasts),
  `src/lib/ui/` (primitives), `src/styles/` (design system: tokens, base, layout, components, utilities; light + dark tokens).
- Backend: `src-tauri/src/lib.rs` (IPC commands, tray), `tailscale.rs` (CLI wrapper, validation), `mcp_server.rs`, `app_update.rs` (updates of this app), `tailscale_update.rs` (Tailscale client updates).
- Browser preview with a fictional tailnet (no Tailscale needed): `npm run dev`, open http://127.0.0.1:1420.

## Quality gates (all must pass)

```bash
npm run check          # svelte-check: 0 errors, 0 warnings
npm run build          # production bundle
cargo clippy --manifest-path src-tauri/Cargo.toml --all-targets --all-features -- -D warnings
cargo test  --manifest-path src-tauri/Cargo.toml
node scripts/wcag_auditor/wcag-auditor.mjs ./src
npm run build:app      # release binary -> ./app/tailscale-manager
```

## MCP access

Every request needs `Authorization: Bearer <token>`. The token is shown on the "AI agents" page and stored
(0600) as `mcp-token` in the app config dir. Requests carrying an `Origin` header are refused.

```bash
curl -s http://127.0.0.1:46382/mcp \
  -H "Authorization: Bearer $TAILSCALE_MANAGER_MCP_TOKEN" -H "Content-Type: application/json" \
  -d '{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"get_status","arguments":{}}}'
```

Tools: `get_status`, `list_peers`, `list_accounts`, `get_prefs`, `list_routes`, `whois`, `ping`, `get_serve_status`, `suggest_exit_node`, `run_netcheck`, `get_logs` (read-only); `connect`, `disconnect`, `switch_account`, `set_exit_node`, `set_prefs` (change state; `set_prefs` accepts only `accept_routes`, `accept_dns`, `advertise_exit_node`, `exit_node_allow_lan_access`, `shields_up` and `subnet_routes`). Admin layer (per account, opt-in; see "Admin API layer" below): `list_admin_devices`, `get_policy`, `validate_policy` (read-only) and `approve_routes`, `propose_policy` (change state). Only one account is connected at a time. Offered subnet routes and exit-node status need approval: by the user in the admin console or the Devices page, or by an agent with `approve_routes` when "Approve routes" is on for that account.

## Admin API layer

- Pure rules in `admin_logic.rs` (capabilities, route-subset planning, ETag, diff, backup naming, auth-key request); HTTP in `tsadmin.rs`; files in `admin_store.rs` (`policy-pending.json`, `policy-backups/`); orchestration in `admin.rs`: `AdminHub` (everything, held by the IPC commands only) and `AgentAdmin` (the only type `mcp_server.rs` may hold: list devices, get/validate/propose policy, approve routes).
- The MCP server must never gain a way to apply a policy, delete/expire/authorize a device, set tags or create an auth key. A test scans `mcp_server.rs` for those names; keep it green.
- Credential: keychain entry `admin-access|<account key>`, separate from the live-view one. Never log, serialize or return it. Capability flags (not secrets) live in `accounts.json`.
- Every operation calls `require(cap)` before touching the keychain or network. Apply order: capability, proposal id, re-read policy, refuse if ETag moved, write backup (abort on error), POST with `If-Match`, clear pending.
- Tests use the in-process fake server in `fake_http.rs`; never call api.tailscale.com with writes from tests or experiments.

## IPC commands (Tauri)

`get_tailscale_status`, `get_prefs`, `list_accounts`, `get_account_snapshots`, `switch_account`, `add_account`, `cancel_login`, `remove_account`, `set_account_label`, `get_netcheck`, `get_derp_regions`, `tailscale_up`, `tailscale_set`, `tailscale_down`,
`tailscale_logout`, `generate_auth_url`, `grant_operator`, `get_lock_status`, `get_serve_status`, `get_funnel_status`,
`send_file`, `ping_peer` (structured: latency, direct/relay), `forget_peer`, `check_update`, `upgrade_tailscale`,
`open_url` (https only), the admin layer (`get_admin_settings`, `get_admin_scopes`, `set_admin_credential`, `remove_admin_credential`, `set_admin_capabilities`, `check_admin_access`, `admin_list_devices`, `admin_approve_routes`, `admin_get_policy`, `admin_validate_policy`, `admin_get_pending`, `admin_pending_accounts`, `admin_reject_pending`, `admin_apply_pending`, `admin_authorize_device`, `admin_expire_device`, `admin_delete_device`, `admin_set_device_tags`, `admin_create_auth_key`), `set_tray_status`, `get_mcp_info`, `mcp_local_call`, `get_debug_logs`, `clear_debug_logs`.

## Rules

- Never build a CLI command from unvalidated input: use `validate_target` / `validate_charset` in `tailscale.rs`.
- Use `tailscale set` for live preference changes, not `tailscale up` (which demands every non-default flag).
- Open URLs through the `open_url` command; `window.open` does nothing inside a Tauri webview.
- Never commit real tailnet data: the browser mock lives in `src/lib/mock.ts` and is fictional.
