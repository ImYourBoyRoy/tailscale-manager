# Changelog

## 2.0.0 — 2026-07-30

- Rebuilt the package around evidence-oriented outcomes and deterministic CI gates.
- Removed the source-regex auditor and all percentage-based conformance labels.
- Added rendered Playwright and axe-core scenarios.
- Added Svelte compiler diagnostics.
- Added native JSON, command, module, and manual-evidence adapters.
- Added expiring suppression governance.
- Added JSON, SARIF, JUnit, accessible HTML, Markdown, and console reporters.
- Added schemas, TypeScript declarations, adversarial tests, CLI exit-code tests, and package inspection.
- Resolve optional framework dependencies from the audited project root, including project-local Svelte, Playwright, and axe installations.
- Added managed web-server lifecycle support and made all non-advisory failures blocking by default.
