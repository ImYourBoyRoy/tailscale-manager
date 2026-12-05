# WCAG Auditor

An evidence-oriented accessibility quality gate for rendered web interfaces, framework diagnostics, native applications, and accountable manual review.

WCAG Auditor does not produce an invented compliance percentage and does not certify WCAG conformance. It collects reproducible evidence, separates automated failures from inconclusive checks, blocks false passes, and gives CI deterministic outcomes.

## Core guarantees

- A missing target, broken adapter, unavailable required dependency, or empty test surface cannot return a passing gate.
- Findings use `passed`, `failed`, `inapplicable`, `cantTell`, `untested`, or `executionError`.
- Suppressions require an owner, justification, ticket, creation date, and expiration date.
- The runtime web adapter uses Playwright and axe-core against rendered states.
- Svelte diagnostics come from the Svelte compiler, not source-code regular expressions.
- Bevy, Godot, Tauri-native, and other GUI harnesses can publish a versioned evidence document or execute through the command adapter.
- Reports are available as terminal output, JSON, SARIF, JUnit XML, accessible HTML, and Markdown.
- Exit codes distinguish accessibility defects from execution failures and unresolved evidence.

## Install

The core has no runtime dependencies beyond Node.js 20.11 or newer.

```bash
npm install --save-dev @roydawsoniv/wcag-auditor
npx wcag-auditor init
```

Install only the adapters a project uses:

```bash
npm install --save-dev playwright @axe-core/playwright
npx playwright install chromium

npm install --save-dev svelte
```

## Run

```bash
npx wcag-auditor run
```

Exit codes:

| Code | Meaning |
|---:|---|
| `0` | The configured gate passed. |
| `1` | Active findings matched the blocking severity and outcome policy. |
| `2` | Configuration, dependency, adapter execution, or empty-surface failure. |
| `3` | Required evidence remains untested or inconclusive. |

## Configuration

```js
export default {
  schemaVersion: 1,
  project: {
    name: 'my-application',
    root: '.'
  },
  profile: 'wcag22-aa',
  adapters: [
    {
      type: 'svelte',
      include: ['src/**/*.svelte'],
      required: false
    },
    {
      type: 'playwright-axe',
      baseURL: 'http://127.0.0.1:4173',
      browser: 'chromium',
      scenarios: [
        { name: 'home', path: '/', steps: [] },
        {
          name: 'settings-dialog',
          path: '/',
          steps: [
            { action: 'click', selector: '[data-testid="settings"]' },
            { action: 'expectVisible', selector: '[role="dialog"]' }
          ]
        }
      ],
      runOnly: ['wcag2a', 'wcag2aa', 'wcag21a', 'wcag21aa', 'wcag22a', 'wcag22aa'],
      probes: {
        targetSizeEnhanced: { enabled: true, minimum: 44 },
        focusIndicatorReview: { enabled: true, maxTabs: 80 }
      }
    },
    {
      type: 'manual-evidence',
      file: 'wcag-audit/manual-evidence.json'
    }
  ],
  gate: {
    failOnSeverities: ['critical', 'serious', 'moderate', 'minor'],
    failOnOutcomes: ['failed'],
    unresolvedOutcomes: ['cantTell', 'untested'],
    unresolvedEvidence: 'error',
    executionErrors: 'error',
    requireApplicableSurface: true
  },
  reporters: [
    { type: 'console' },
    { type: 'json', file: 'wcag-audit.json' },
    { type: 'sarif', file: 'wcag-audit.sarif' },
    { type: 'junit', file: 'wcag-audit.junit.xml' },
    { type: 'html', file: 'wcag-audit.html' }
  ],
  suppressions: []
};
```

The profile is reporting metadata. It never converts partial automation into a conformance claim.

### Managed application server

The `playwright-axe` adapter can start and stop a project command without invoking a shell. This keeps CI deterministic and prevents quoting or shell-injection ambiguity. Dependencies are resolved from the audited project, not from WCAG Auditor's installation directory.

```js
{
  type: 'playwright-axe',
  baseURL: 'http://127.0.0.1:4173',
  webServer: {
    command: 'npm',
    args: ['run', 'preview', '--', '--host', '127.0.0.1', '--port', '4173'],
    cwd: '.',
    url: 'http://127.0.0.1:4173',
    timeoutMs: 120000,
    shutdownTimeoutMs: 5000,
    reuseExistingServer: true
  },
  scenarios: [{ name: 'home', path: '/', steps: [] }]
}
```

A missing dependency, failed server command, readiness timeout, or unavailable route is an execution failure, not a passing audit.

## Adapters

### `playwright-axe`

Scans rendered routes and application states. Supported declarative steps are `click`, `fill`, `press`, `check`, `uncheck`, `selectOption`, `waitFor`, `expectVisible`, `waitForURL`, `waitForTimeout`, and `setViewport`. JavaScript configuration files may also provide step, setup, and teardown functions.

Axe violations become `failed`. Axe incomplete checks become `cantTell`, preserving the need for review. Optional geometry and focus probes are explicitly internal policy or secondary evidence, not standalone WCAG determinations.

### `svelte`

Compiles matching `.svelte` files and records compiler warnings whose code begins with `a11y_`. Compiler errors become execution errors because an unparseable component was not tested.

### `manual-evidence`

Loads versioned manual evidence. Passed and failed checks require a tester, timestamp, environment, and evidence. Expired evidence becomes untested and emits a governance failure.

### `native-evidence`

Loads one or more evidence documents emitted by Bevy, Godot, Tauri-native, platform accessibility harnesses, or other GUI systems. The contract is published at `@roydawsoniv/wcag-auditor/schema/native-evidence`.

### `command-evidence`

Runs an executable directly without a shell. The command must print a native evidence document to stdout or write the configured output file. Time and output limits are enforced.

### `module`

Loads a project-local ES module that exports `runAdapter(options, context)` or a default function. It must return `{ findings, surfaceCount, metadata? }`. This is the extension point for project-specific tools in `portable_web_toolkit` and other automation stacks.

## Framework strategy

| Stack | Primary evidence |
|---|---|
| Svelte | Compiler diagnostics plus rendered Playwright/axe scenarios |
| Astro | Rendered Playwright/axe scenarios and project-specific build diagnostics |
| Tauri | Browser-mode rendered tests plus release-binary WebDriver evidence |
| Bevy | AccessKit tree and interaction evidence emitted through native or command adapter |
| Godot | AccessibilityServer, focus-navigation, and interaction evidence emitted through native or command adapter |
| Other GUI stacks | Module adapter, command adapter, or native evidence contract |

## Suppressions

Prefer exact fingerprints. Broad rule suppressions are supported but should be rare.

```js
{
  fingerprint: '2a6f2ed482a8cbd04451ce13',
  justification: 'Upstream WebView defect; equivalent native label is exposed.',
  owner: 'accessibility-owner@example.com',
  ticket: 'A11Y-142',
  createdAt: '2026-07-30T00:00:00.000Z',
  expiresAt: '2026-08-30T00:00:00.000Z'
}
```

Expired or malformed suppressions fail governance. Suppression does not rewrite the underlying finding.

## Commands

```text
wcag-auditor init [directory] [--force]
wcag-auditor run [--config file] [--cwd directory] [--quiet] [--no-color]
wcag-auditor validate-config [--config file] [--cwd directory]
wcag-auditor list-rules
wcag-auditor explain <rule-id>
wcag-auditor version
```

## Verification

```bash
npm run verify
```

The verification suite performs syntax and repository linting, TypeScript declaration checks, schema/runtime consistency checks, thresholded code coverage, unit and adversarial tests, all four CLI exit-code tests, reporter escaping tests, empty-surface tests, optional-dependency tests, package-content inspection, and a real packed-install CLI smoke test.

## Documentation

- [Architecture](docs/ARCHITECTURE.md)
- [CI integration](docs/CI.md)
- [Manual testing](docs/MANUAL_TESTING.md)
- [Native integration](docs/NATIVE_INTEGRATION.md)
- [Rule authoring](docs/RULE_AUTHORING.md)
- [Evidence sources](docs/SOURCE_EVALUATION.md)
- [Migration](MIGRATION.md)

## Scope boundary

Automated testing can identify many defects, but it cannot establish that every user can complete every process with an assistive technology. Product conformance still requires complete-process evaluation, human judgment, supported-platform testing, and current manual evidence.
