## Summary

<!-- What does this change and why? Link the issue: Fixes #123 -->

## Type of change

- [ ] Bug fix
- [ ] New feature
- [ ] Refactor / maintenance (no behaviour change)
- [ ] Documentation
- [ ] CI / tooling

## Quality gates (zero warnings)

- [ ] `npm run check`
- [ ] `npm test`
- [ ] `npm run build`
- [ ] `node scripts/wcag_auditor/wcag-auditor.mjs ./src`
- [ ] `cargo check --manifest-path src-tauri/Cargo.toml --all-targets --all-features`
- [ ] `cargo clippy --manifest-path src-tauri/Cargo.toml --all-targets --all-features -- -D warnings`
- [ ] `cargo test --manifest-path src-tauri/Cargo.toml --all-targets`

Not run, or could not run (and why):

## Conventions

- [ ] Svelte 5 runes only (no `export let`, `$:` or `on:`).
- [ ] All CSS is in `src/styles/`; no inline `style` attributes and no `<style>` blocks.
- [ ] No CSS or HTML produced in Rust; business logic lives in Rust, not in the frontend.
- [ ] No CLI argument is built from unvalidated input; elevated arguments pass the allow-list.
- [ ] No secrets, tokens or passwords are logged or written to files.
- [ ] Mock and test data is fictional; no real tailnet data, emails, IPs or logs are included.
- [ ] New Tauri commands are wired end to end (Rust command, `generate_handler!`, `types.ts`, `tauriApi.ts`, `mock.ts`, view).
- [ ] `README.md`, `CHANGELOG.md` and `docs/` are updated for any user-visible change.
- [ ] No generated output, build artifacts, `MEMORY.md` or editor state is committed.

## Testing

<!-- How did you verify this? Which OS and Tailscale version? Anything untested on macOS or Windows? -->

## Screenshots (redacted)

<!-- UI changes: light and dark theme, with fictional data only. -->
