# Tailscale Manager — Agent Operating Instructions

This repository contains Tailscale Manager, an unofficial cross-platform (Linux, macOS, Windows) desktop app and MCP server for Tailscale, built with **Tauri v2**, **Rust**, **Svelte 5**, **TypeScript**, and **Vite**.

## Instruction Precedence

1. Explicit user request
2. Repo-local `AGENTS.md` (this file)
3. `README.md` and `MEMORY.md`
4. Global rules & tool defaults

## Architectural Principles

- **Framework**: Tauri v2 (`src-tauri/`) with Svelte 5 frontend (`src/`).
- **Rust owns the logic, the web layer only presents.** Everything that decides something lives in Rust and is unit-tested there: CLI/LocalAPI access and argument validation (`tailscale.rs`), derived facts such as connection path, key-expiry state and warnings (`insights.rs`), notification rules (`events.rs`), setup diagnostics (`diagnostics.rs`), persistence (`settings.rs`, `accounts.rs`), the single shared status poller (`monitor.rs`: adaptive cadence, pushes `status-update` events; the UI never polls the CLI), the tray (`tray.rs`) and the MCP server (`mcp_server.rs`, HTTP and `--mcp-stdio`). IPC commands are thin and all live in `commands.rs`; `lib.rs` only wires plugins, state and setup. TypeScript may format, filter, sort and lay out, but must not re-implement a rule that Rust already computes. Rust contains no CSS, HTML or presentation strings beyond plain user-facing messages.
- **Styling**: hand-written CSS design system in `src/styles/` (real light/dark themes, system fonts, layered surfaces with quiet depth; gradients only from tokens on raised controls, no glow or blur). No TailwindCSS. See `BRAND_GUIDE.md`. Styling rules:
  - All visuals live in `src/styles/` only: `tokens.css` (design tokens), `base.css`, `layout.css`, `components.css`, `utilities.css`, imported in that order by `index.css` (the only stylesheet `src/main.ts` loads). Add or change a look there, never elsewhere.
  - No inline `style="..."` attributes, no `<style>` blocks in `.svelte` files, no CSS or style strings in Rust. Components and markup carry semantic classes (`.btn`, `.card`, `.cell-title`, ...) or utilities (`.gap-6`, `.text-danger`, ...). Reuse an existing class before adding one; add a semantic class when a pattern repeats.
  - Data-driven values use Svelte's `style:--name={value}` directive (CSSOM, allowed by the strict CSP) plus a CSS rule that reads `var(--name)` (see `.bar > i` and `.menu`). The CSP therefore has no `'unsafe-inline'` in `style-src` (only the Vite dev server's `devCsp` does).
  - Colours come from tokens (`var(--surface)`, `var(--accent)`, ...); never hard-code a colour in components. Dark values are declared twice in `tokens.css` and must stay identical (`npm run check:tokens`, part of `npm run check`).
  - Stay WebView-compatible: no `light-dark()`, CSS nesting, anchor positioning, Popover API or `:has()`-dependent layout; no ES2023+ runtime APIs (use `sorted()` from `src/lib/collections.ts` instead of `toSorted`). Vite `build.target` is `es2021`/`chrome105`/`safari15`.
- **Frontend**: Svelte 5 runes only (`$state`, `$derived`, `$props`, snippets); no legacy `export let` / `$:` / `on:`. Pages live in `src/lib/views/`, shared state in `src/lib/state/`, primitives in `src/lib/ui/`.
- **Runtime policy**: always the latest LTS toolchain (Node 26, stable Rust, Ubuntu 26.04 CI runners). CI runs Rust clippy and tests on Linux, macOS and Windows so every `cfg` path is compiled.
- **Security**: MCP requires a bearer token; never build CLI arguments from unvalidated input (`validate_target` / `validate_charset`); never commit real tailnet data (the browser mock is fictional).
- **IPC Layer**: thin `#[tauri::command]` functions in `commands.rs` calling domain modules; data reaches the UI as typed bundles (`StatusBundle` = status + insights) mirrored in `src/lib/types.ts`. To add a command: Rust command and unit tests, register it in `lib.rs`, wrapper in `src/lib/tauriApi.ts` (with a fictional stand-in in `src/lib/mock.ts`), types, then the view.
- **Logging & Debugging**: Centralized ring-buffer logger (`debug_logger.rs`) pushing events (`debug-log-event`) to Svelte `src/lib/ui/DebugConsole.svelte`.
- **Multi-account**: Tailscale connects one account (profile) at a time; accounts come from `tailscale switch --list --json`. `accounts.rs` keeps friendly labels and per-account device snapshots in `<app data dir>/accounts.json` (owner-only; never keys, tokens or passwords). The app never handles account passwords: sign-in is browser-based via `tailscale login`. Live data for inactive accounts is not available from the local daemon; the UI must label snapshots as such.
- **App updates** (`app_update.rs`): Rust owns the flow (install classification, signed-manifest check, download, verification, install, restart, skip memory, notifications, tray entry) and publishes one `AppUpdateState` via the `app-update` event; the UI renders it. The updater plugin is used from Rust only and the window gets no updater capability. Releases are signed with the update key described in `docs/RELEASING.md` (never commit or print the private key; the public key is in `tauri.conf.json`). `requireSignedVersion` stays on. `app_update.rs` is not the Tailscale package updater (that is `tailscale_update.rs`). Debug builds read `TAILSCALE_MANAGER_UPDATE_URL`; release builds ignore it. When you bump the version, `npm run check` verifies all four places agree.
- **Icons**: sources are `src-tauri/icons/icon.svg` and `tray-template.svg`; run `npm run icons` to regenerate everything (never hand-edit generated PNG/ICO/ICNS). The in-app mark is `src/lib/ui/BrandMark.svelte`.
- **Installation**: releases (CI) are the primary path; `scripts/install-linux.sh` installs a source build (`--prefix`, `--dry-run`, `--uninstall`). Keep it POSIX-friendly and idempotent.
- **Agent layer**: `mcp_guide.rs` holds what the server tells agents (instructions, resources, prompts with validated arguments, skill install) and embeds `skills/tailscale-manager-agent/SKILL.md` as the single guide text. `agent_controls.rs` (read-only mode, switched-off tools) and `agent_activity.rs` (argument names only, never values) are small file stores in the app data folder so the window and `--mcp-stdio` share them; `mcp_server.rs::run_tool` applies the controls and records every agent call. A guide that names a tool that does not exist fails a test. The in-app tester uses `dispatch_with(.., false)`: controls apply, activity is not recorded.
- **Command line**: `cli.rs`. Commands stay read-only; print through `clean()` anything that came from another device. An unknown argument is an error, never a window. A new MCP tool needs an entry in `agent_schema.rs`; one that can move data off the computer belongs in its `OPT_IN` list.
- **Docs stay in step with code**: `src-tauri/src/docs_check.rs` (test-only) fails when a tool is missing from the README or `docs/ARCHITECTURE.md`, a tool list names a tool that does not exist or sits under the wrong heading, a module or IPC command has no row in the architecture notes, or a CHANGELOG release has no compare link. When you add one of those, add its documentation in the same change.
- **MCP Server**: Embedded HTTP/JSON-RPC server on `127.0.0.1:46382/mcp` (bearer token; a taken port is reported in the setup check) and a headless stdio mode (`tailscale-manager --mcp-stdio`; CI starts the built program on all three systems with `scripts/mcp-stdio-smoke.mjs`) allowing AI agents to inspect status and run actions. Single instance is enforced so a second launch only focuses the window.
- **Line endings**: `.gitattributes` checks text out with LF everywhere. Text embedded with `include_str!` is also normalised in code (`mcp_guide::guide()`), so a CRLF checkout cannot change what a Windows build ships.
- **Child processes**: start them with `tailscale::new_command`, never a bare `Command::new` (the one exception, `window_buttons.rs`, runs before the async runtime and strips the variables itself). It hides consoles on Windows, sets `TAILSCALE_BE_CLI=1` on macOS and removes the AppImage's own library paths on Linux.
- **Zero Warnings Gate**:
  - Rust: `#![deny(clippy::all, warnings)]`
  - Frontend: `npm run check` (design-token guard + `svelte-check`), `npm test` (vitest) and `npm run build` with zero errors and zero warnings. Svelte deprecations count: use `{const x = $derived(...)}` and `class={{ ... }}`, not `{@const}` or `class:`.
- **Versioning**: Strict explicit package versions using `^` and `>=` range specifiers.

## Verification Workflow

Run native Tauri compile, Clippy, and test gates on the sibling Remote_Build
server using its remote-project-build skill and a reviewed project task
template. The live Remote_Build MCP project list checked 2026-12-08 contains no
Tailscale Manager project, so do not guess a generic task or upload the checkout
until its upload list is reviewed.
The repository has uncommitted source and a project Git root; check the exact
upload file list before transfer.

For UI-only browser work, use npm run dev with its fictional tailnet. Use npm
run tauri dev only for one interactive native QA session and close it after.
Reuse the exact remote project cache for ordinary edits. Cold builds and cache
purges are for toolchain/lockfile changes, a confirmed cache fault, the
configured age/high-water policy, or release acceptance. Purge only the exact
project target through Remote_Build's guarded policy after required artifacts
are collected and verified.

When reviewing old local outputs, src-tauri/target/debug is reproducible
compiler output and may be removed only after related processes stop and needed
artifacts are verified. Preserve src-tauri/target/release bundles and
app/tailscale-manager; they are locally used release outputs. Do not remove
configuration, logs, or app data as build cleanup.

Before declaring completion:
1. `cargo check --all-targets --all-features`
2. `cargo clippy --all-targets --all-features -- -D warnings`
3. `cargo test` (and `cargo test -- --ignored` for live tests when a tailnet is available)
4. `npm run check`
5. `npm test`
6. `npm run build`
7. Update `MEMORY.md` (local working notes; it is git-ignored and never committed) with current state, changes, and verification.
