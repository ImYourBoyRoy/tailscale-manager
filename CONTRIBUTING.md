# Contributing to Tailscale Manager

Thank you for helping. This is a small, security-sensitive desktop app (Tauri v2, Rust, Svelte 5),
so the rules below are strict where they protect users and relaxed everywhere else.

By contributing you agree that your contribution is licensed under the project's [MIT license](LICENSE).
Vulnerabilities must be reported privately; see [SECURITY.md](SECURITY.md). Please read
[docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) before a non-trivial change.

## Development setup

You need Node.js 26 or newer (`engines` in `package.json`), a stable Rust toolchain
([rustup](https://rustup.rs)), Git, and the platform prerequisites below. You do **not** need
Tailscale installed to work on the UI: `npm run dev` serves it in a browser against a fictional
tailnet.

```bash
git clone https://github.com/imyourboyroy/tailscale-manager.git
cd tailscale-manager
npm ci
npm run dev          # UI only, http://127.0.0.1:1420, fictional data
npm run tauri dev    # the real desktop app with hot reload (needs the Tailscale client)
```

### Linux

Tested on Ubuntu. Install the Tauri system packages (the same list CI uses):

```bash
sudo apt install build-essential pkg-config libwebkit2gtk-4.1-dev libayatana-appindicator3-dev librsvg2-dev libxdo-dev libssl-dev patchelf
```

For the tray icon on stock GNOME you also need an AppIndicator extension; see
[docs/SUPPORT_MATRIX.md](docs/SUPPORT_MATRIX.md).

### macOS

Install the Xcode command line tools (`xcode-select --install`), Rust and Node. No other system
packages are needed; the app uses the system WKWebView. Not yet verified by the maintainer; if a
step fails, please update this section.

### Windows

Install the Visual Studio Build Tools with the "Desktop development with C++" workload, Rust
(MSVC toolchain) and Node. The WebView2 runtime ships with Windows 11 and current Windows 10.
Not yet verified by the maintainer; if a step fails, please update this section.

The general Tauri v2 prerequisites are documented at <https://v2.tauri.app/start/prerequisites/>.

## Quality gates

A pull request must pass all of these with **zero warnings**. CI runs the same checks
(`.github/workflows/build-release.yml`).

```bash
# Frontend
npm run check        # design-token consistency, version agreement across package.json / Cargo / tauri.conf.json, then svelte-check: 0 errors, 0 warnings
npm test             # vitest: presentation helpers (src/**/*.test.ts)
npm run build        # production bundle
node scripts/wcag_auditor/wcag-auditor.mjs ./src   # accessibility audit (also: npm run wcag:static)

# Backend (Rust)
cargo check  --manifest-path src-tauri/Cargo.toml --all-targets --all-features
cargo clippy --manifest-path src-tauri/Cargo.toml --all-targets --all-features -- -D warnings
cargo test   --manifest-path src-tauri/Cargo.toml --all-targets
```

`cargo test -- --ignored` runs live tests against your own real tailnet. Run it when you touch
CLI parsing, and never paste its output into an issue or PR without removing tailnet data.

The Rust crate denies warnings (`#![deny(clippy::all, warnings)]`), so a warning is a build error.
Do not silence a warning to get a clean run; fix it or explain it in the PR.

### Native builds and CI

Native release builds and the maintainer's heavy build/test runs happen on the author's private
build server, which is not available to contributors. **Contributors should rely on CI**: open a
pull request and CI runs the frontend checks on Ubuntu, clippy and the Rust tests on Linux, macOS and Windows, and a dependency audit. macOS and Windows release bundles are
produced by CI only for version tags. If you can test on macOS or Windows by hand, the checklist
in [docs/PLATFORM_TESTING.md](docs/PLATFORM_TESTING.md) is the most valuable contribution you can make.

## Project conventions

**Division of labour: Rust decides, the web layer presents.** Rust owns all business logic: CLI, LocalAPI and API access, validation,
derived facts (status insights, warnings), notification rules, persistence, MCP, tray and keychain. Svelte/TypeScript is presentation only: it renders
state, collects input and calls Tauri commands. Do not duplicate validation, parsing or policy in
the frontend; the frontend may validate for convenience, but Rust is the authority.

**Frontend.**
- Svelte 5 runes only (`$state`, `$derived`, `$effect`, `$props`, snippets). No `export let`, no `$:`, no `on:` directives, no stores from `svelte/store`.
- All CSS lives in `src/styles/`, using the design tokens described in [BRAND_GUIDE.md](BRAND_GUIDE.md). No inline `style=""` attributes and no `<style>` blocks in components. Use classes and CSS custom properties instead.
- No CSS or HTML generated in Rust; Rust returns data, never markup.
- Never colour alone: pair colour with text. Keep keyboard operation, visible focus and the WCAG 2.2 AA contrast targets in the brand guide.

**Backend.**
- Never build CLI arguments from unvalidated input. Use `validate_target` / `validate_charset` in `src-tauri/src/tailscale.rs`, pass arguments as a vector (never through a shell string), and put anything that reaches an elevation helper through the allow-list in `run_cmd_elevated`.
- Never log secrets. Auth keys and tokens must be redacted (`redact_args`) before they reach the debug logger.
- Never store passwords, auth keys or API tokens in files. The only secret the app creates is the MCP token (owner-only file); any Tailscale API credential belongs in the OS keychain through `credentials.rs`.
- New persisted files must be written owner-only and atomically (see `write_private_file` and `AccountStore::persist`).

**Data hygiene.**
- Mock and test data is **fictional only**: `example.com`, `*.ts.net` placeholders, RFC 5737 / `100.64.0.x` addresses, invented names. See `src/lib/mock.ts`.
- Never commit real tailnet data: device names, MagicDNS suffixes, IPs, emails, auth keys, node keys, MCP tokens, logs or screenshots that contain them.
- `MEMORY.md` is the maintainer's local working memory. It is Git-ignored and must never be committed or uploaded.
- Generated files are not edited by hand: icons come from `src-tauri/icons/icon.svg` and `tray-template.svg` via `npm run icons`.

**Dependencies.** Prefer no new dependency. When one is justified, use a current stable release,
explain it in the PR, and keep version ranges in the existing `^` style.

## Commit and PR style

- One logical change per commit; imperative, present-tense subject of 72 characters or fewer ("Validate hostname before tailscale set"). Add a body when the *why* is not obvious.
- Reference issues with `Fixes #123` where relevant.
- Keep PRs small and focused; do not mix refactors with behaviour changes.
- Update `README.md`, `CHANGELOG.md` and `docs/` in the same PR when behaviour, commands, configuration or platform support change.
- Do not commit generated output (`dist/`, `src-tauri/target/`, `app/`), secrets, or editor state.
- Fill in the pull request template; it mirrors the gates above.

## Adding a Tauri command end to end

Example: a new read-only command `get_foo`.

1. **Rust logic** in `src-tauri/src/` (usually `tailscale.rs`): add a `TailscaleCli::get_foo` method (or a function in the matching domain module). Validate every input, call `run_cmd` with an argument vector, parse the output into a typed `serde` struct (`#[serde(rename_all = ...)]` as needed), and return `Result<T, String>`. Add unit tests for parsing and validation in the same file.
2. **Command** in `src-tauri/src/commands.rs`: add an `async fn get_foo(app: AppHandle, state: State<'_, AppState>) -> Res<Foo>` annotated with `#[tauri::command]`, delegating to the method, and register it in `tauri::generate_handler![...]` in `src-tauri/src/lib.rs`. Without registration the call fails at runtime.
3. **Types** in `src/lib/types.ts`: add the TypeScript interface that mirrors the serialised Rust struct (field names exactly as serialised).
4. **API wrapper** in `src/lib/tauriApi.ts`: add `export async function fetchFoo()` that calls `invoke<Foo>('get_foo')` inside Tauri and returns the mock otherwise.
5. **Mock** in `src/lib/mock.ts`: add fictional data and a `mockFoo()` so `npm run dev` keeps working without Tailscale.
6. **View**: consume it from a view in `src/lib/views/` (or state in `src/lib/state/`) with runes, using existing primitives from `src/lib/ui/` and styles from `src/styles/`. Show loading, empty and error states.
7. **Docs and gates**: add the command to the IPC table in `docs/ARCHITECTURE.md`, note user-visible changes in `CHANGELOG.md`, and run all quality gates.

A new **MCP tool** additionally needs an entry in `tool_definitions()`, a branch in `call_tool()`, and
membership in `READ_TOOLS` or `WRITE_TOOLS` in `src-tauri/src/mcp_server.rs`. Write tools are
sensitive: keep them few, validated and documented in the README security section.

## Reporting bugs and requesting features

Use the issue templates. For bugs, include the Debug console capture described in
[docs/PLATFORM_TESTING.md](docs/PLATFORM_TESTING.md#capturing-a-bug-report), with tailnet data removed.
