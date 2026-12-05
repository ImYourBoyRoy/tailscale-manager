#!/usr/bin/env node
// scripts/release/release-notes.mjs <tag>
// Prints the CHANGELOG.md section for a release tag. The release body (and so the in-app "What's
// new") comes from here, so a release without a changelog section fails instead of shipping blank.

import { readFileSync } from 'node:fs';
import { dirname, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { extractNotes } from './lib.mjs';

const tag = process.argv[2];
if (!tag) {
  console.error('usage: release-notes.mjs <tag>');
  process.exit(2);
}
const version = tag.replace(/^v/, '');
const changelog = readFileSync(resolve(dirname(fileURLToPath(import.meta.url)), '../../CHANGELOG.md'), 'utf8');
const notes = extractNotes(changelog, version);
if (!notes) {
  console.error(`release-notes: CHANGELOG.md has no "## [${version}]" section with content`);
  process.exit(1);
}
process.stdout.write(`${notes}\n`);
