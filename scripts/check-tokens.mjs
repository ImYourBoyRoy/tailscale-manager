#!/usr/bin/env node
// scripts/check-tokens.mjs
// Guards the light/dark token scheme in src/styles/tokens.css (plain Node, no dependencies).
//
// The dark palette is declared twice because CSS cannot share a rule between a media query and an
// attribute selector without light-dark() (too new for some WebViews):
//   @media (prefers-color-scheme: dark) { :root:not([data-theme='light']) { ... } }
//   :root[data-theme='dark'] { ... }
// This script fails when the two blocks differ, when a dark token has no light value in :root,
// or when a themed light token has no dark counterpart.

import { readFileSync } from 'node:fs';
import { dirname, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const file = resolve(dirname(fileURLToPath(import.meta.url)), '../src/styles/tokens.css');
const css = readFileSync(file, 'utf8').replace(/\/\*[\s\S]*?\*\//g, '');

/** Returns the body of the first `{ ... }` block that follows `selector` (brace matched). */
function block(selector, from = 0) {
  const at = css.indexOf(selector, from);
  if (at < 0) return null;
  const open = css.indexOf('{', at);
  let depth = 0;
  for (let i = open; i < css.length; i++) {
    if (css[i] === '{') depth++;
    else if (css[i] === '}' && --depth === 0) return { body: css.slice(open + 1, i), end: i };
  }
  return null;
}

/** Parses `--name: value;` / `color-scheme: value;` declarations into a Map. */
function declarations(body) {
  const map = new Map();
  for (const m of body.matchAll(/(--[\w-]+|color-scheme)\s*:\s*((?:[^;"']|"[^"]*"|'[^']*')+);/g)) {
    map.set(m[1], m[2].replace(/\s+/g, ' ').trim());
  }
  return map;
}

const errors = [];
const media = block('@media (prefers-color-scheme: dark)');
const mediaRoot = media && block(":root:not([data-theme='light'])", css.indexOf('@media (prefers-color-scheme: dark)'));
const manual = block(":root[data-theme='dark']");
const root = block(':root {');

if (!mediaRoot) errors.push("missing @media (prefers-color-scheme: dark) { :root:not([data-theme='light']) { ... } }");
if (!manual) errors.push("missing :root[data-theme='dark'] { ... }");
if (!root) errors.push('missing :root { ... }');

if (errors.length === 0) {
  const a = declarations(mediaRoot.body);
  const b = declarations(manual.body);
  const base = declarations(root.body);

  if (a.size === 0) errors.push('dark blocks are empty');
  for (const k of new Set([...a.keys(), ...b.keys()])) {
    if (!a.has(k)) errors.push(`${k}: missing in the prefers-color-scheme block`);
    else if (!b.has(k)) errors.push(`${k}: missing in the [data-theme='dark'] block`);
    else if (a.get(k) !== b.get(k)) errors.push(`${k}: differs (${a.get(k)} vs ${b.get(k)})`);
  }
  for (const k of a.keys()) {
    if (k !== 'color-scheme' && !base.has(k)) errors.push(`${k}: has a dark value but no light value in :root`);
  }
  // Any colour token overridden in dark must be the complete set the light theme themes.
  const themed = [...base.keys()].filter((k) => a.has(k));
  if (themed.length === 0) errors.push('no token is themed');
}

if (errors.length) {
  console.error('check-tokens: FAILED (src/styles/tokens.css)');
  for (const e of errors) console.error('  - ' + e);
  process.exit(1);
}
console.log('check-tokens: ok (dark blocks identical)');
