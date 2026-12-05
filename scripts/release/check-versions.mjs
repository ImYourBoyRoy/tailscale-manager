#!/usr/bin/env node
// scripts/release/check-versions.mjs
// Fails when package.json, Cargo.toml, Cargo.lock and tauri.conf.json disagree about the version,
// or (with --tag vX.Y.Z) when they differ from the release tag. Part of `npm run check`.

import { readFileSync } from 'node:fs';
import { dirname, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { cargoVersion, lockVersion, versionProblems } from './lib.mjs';

const root = resolve(dirname(fileURLToPath(import.meta.url)), '../..');
const read = (p) => readFileSync(resolve(root, p), 'utf8');
const tagAt = process.argv.indexOf('--tag');
const tag = tagAt > -1 ? process.argv[tagAt + 1] : undefined;

const problems = versionProblems(
  {
    'package.json': JSON.parse(read('package.json')).version,
    'src-tauri/Cargo.toml': cargoVersion(read('src-tauri/Cargo.toml')),
    'src-tauri/Cargo.lock': lockVersion(read('src-tauri/Cargo.lock'), 'tailscale-manager'),
    'src-tauri/tauri.conf.json': JSON.parse(read('src-tauri/tauri.conf.json')).version
  },
  tag
);

if (problems.length) {
  console.error(`check-versions: ${problems.join('\n  ')}`);
  process.exit(1);
}
console.log(`check-versions: ok${tag ? ` (matches ${tag})` : ''}`);
