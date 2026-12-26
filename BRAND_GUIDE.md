# Design Guide — Tailscale Manager

Goal: look like a premium desktop application, never like a web page in a window. Information first, decoration last.

## Principles
- **Quiet depth**: neutral surfaces in layers (window chrome, page, card), 1 px borders, a fine top highlight and a small soft shadow. One accent colour. Gradients only as the barely visible light on raised controls (buttons, the selected page, switches), always from tokens. No glow, no blur, no decorative gradients.
- **An application frame**: the sidebar, page head and status bar stay put; only content scrolls. Details open beside a list, not over it. Text in the chrome is not selectable; data is.
- **Icon tiles carry information**: a device tile shows its kind and its online dot. No tiles for decoration.
- **Dense but legible**: tables for lists, definition lists for details, 13–14 px system font with tabular numbers.
- **Colour means something**: green = healthy/direct, amber = relayed/expiring, red = failed/expired. Never colour alone: pair with text.
- **Follows the OS**: `color-scheme: light dark` with an optional manual override (`[data-theme]`).
- **Reuse before adding**: look for an existing component class or utility first; add a semantic class when a pattern repeats.

## Where styles live
All visual styling lives in `src/styles/`, loaded through `src/styles/index.css` (the only stylesheet imported by `src/main.ts`):

| File | Holds |
|------|-------|
| `tokens.css` | Design tokens only: colours (light in `:root`, dark in two identical blocks), fonts, radii, sizes, z-index, the select chevron asset |
| `base.css` | Reset, document defaults, typography, `:focus-visible`, selection, reduced motion |
| `layout.css` | App shell, sidebar, top bar, page grid, `.row` / `.stack` / `.cols-2`, debug-console dock |
| `components.css` | Buttons, forms, search field, cards, key/value, stats, tables and table cells, badges, banners, switch, dialog, toasts, menu, code blocks, empty states, log lines |
| `utilities.css` | Tiny single-purpose helpers (`.muted`, `.faint`, `.text-ok` / `.text-warn` / `.text-danger`, `.gap-*`, `.mt-*`, `.w-*`, `.nowrap`, `.truncate`, `.sr-only`) |

**Rule: no inline styles, no `<style>` blocks, no CSS in Rust. Add or modify visuals only in `src/styles/`.** Markup and Svelte components carry classes only. The one exception is a data-driven value (for example a latency bar width) set with Svelte's `style:--w={...}` directive and read in CSS with `var(--w)`. This keeps the Content-Security-Policy free of `'unsafe-inline'` in `style-src`.

Compatibility: styles must work on older system WebViews (WebKitGTK, WebView2): no `light-dark()`, nesting, anchor positioning or Popover API.

## Tokens (`src/styles/tokens.css`)
Light values sit in `:root`; dark values are declared twice, in `@media (prefers-color-scheme: dark) { :root:not([data-theme='light']) {…} }` and in `:root[data-theme='dark'] {…}`. The two blocks must stay identical: `npm run check:tokens` (also run by `npm run check`) fails when they drift. Tokens: `--bg`, `--surface`, `--surface-2`, `--border`, `--text`, `--text-2`, `--text-3`, `--accent`, `--accent-fill`, `--ok`, `--warn`, `--danger` (+ `-soft` backgrounds). Do not hard-code colours elsewhere.
Verified contrast: body text ≥ 7:1, all other text ≥ 4.5:1 in both themes; white on filled buttons ≥ 4.5:1.

Type: `system-ui` stack for text, `ui-monospace` stack for addresses and keys. Radius 6–8 px. Shadows only from the `--shadow-*` tokens.

## Components
`.btn` (+ `primary`, `danger`, `danger-outline`, `ghost`, `sm`, `icon`), `.input`, `.select`, `.segmented`, `.card`, `.kv`, `.stats`, `.table`, `.badge`, `.banner`, `.switch` (Toggle), `.bar`, `.empty`, `.search`, `.cell-title` / `.cell-sub` / `.cell-link` (table cells), `.stat.compact` / `.stat-grid`, `.code-wrap`, `.menu` (`Menu.svelte`), native `<dialog>` (`.wide`), toasts.

## Charts and the map
One axis, thin lines, a legend for two or more series, and a hover readout. Receiving and sending use the two series tokens; path colours (direct, relayed) keep their status meaning and also differ by line style.

## Previewing pages
With `npm run dev` (fictional tailnet), open any page and theme directly: `http://127.0.0.1:1420/?view=devices&theme=dark&collapsed=1` (`view`: overview, devices, exitnodes, settings, network, account, updates, agents; `theme`: light, dark, system). Dev builds only.

## Accessibility
Keyboard operable everywhere, 2 px `:focus-visible` outline, native dialogs (focus trap, Esc), `aria-sort` on sortable columns, `role=status`/`alert` for live updates, `prefers-reduced-motion` and forced-colors support, interactive targets ≥ 24 px (buttons normally 30 px).
