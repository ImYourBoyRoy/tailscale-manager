// scripts/release/lib.mjs
// Pure helpers behind the release scripts (plain Node, no dependencies). The CLIs next to this file
// call them; scripts/release/lib.test.mjs covers them.

/** First `version = "x"` under `[package]` in Cargo.toml text. */
export function cargoVersion(toml) {
  const pkg = toml.split(/^\[(?!package\])/m)[0];
  return /^version\s*=\s*"([^"]+)"/m.exec(pkg)?.[1] ?? null;
}

/** Version of the named package in Cargo.lock text. */
export function lockVersion(lock, name) {
  const re = new RegExp(`\\[\\[package\\]\\]\\s*name = "${name.replace(/[.*+?^${}()|[\]\\]/g, '\\$&')}"\\s*version = "([^"]+)"`);
  return re.exec(lock)?.[1] ?? null;
}

/** Problems when the version sources disagree (or differ from the tag, when one is given). */
export function versionProblems(versions, tag) {
  const problems = [];
  const entries = Object.entries(versions);
  for (const [source, v] of entries) if (!v) problems.push(`${source}: no version found`);
  const found = entries.filter(([, v]) => v);
  if (new Set(found.map(([, v]) => v)).size > 1) {
    problems.push(`versions disagree: ${found.map(([s, v]) => `${s}=${v}`).join(', ')}`);
  }
  if (tag) {
    const want = tag.replace(/^v/, '');
    for (const [source, v] of found) if (v !== want) problems.push(`${source} is ${v} but the tag is ${tag}`);
  }
  return problems;
}

/** The body of the `## [version]` section of a Keep a Changelog file, or null. */
export function extractNotes(changelog, version) {
  const lines = changelog.replace(/\r\n/g, '\n').split('\n');
  const start = lines.findIndex((l) => l.startsWith(`## [${version}]`));
  if (start === -1) return null;
  let end = lines.findIndex((l, i) => i > start && /^## \[/.test(l));
  if (end === -1) end = lines.length;
  const body = lines.slice(start + 1, end).join('\n').trim();
  return body || null;
}

export const PLATFORMS = ['linux-x86_64', 'linux-aarch64', 'darwin-x86_64', 'darwin-aarch64', 'windows-x86_64', 'windows-aarch64'];

/** The version recorded in a minisign signature's trusted comment (`version:1.2.3`), or null. */
export function signedVersion(signatureB64) {
  try {
    const text = Buffer.from(signatureB64.trim(), 'base64').toString('utf8');
    return /^trusted comment:.*\bversion:([^\s\t]+)/m.exec(text)?.[1] ?? null;
  } catch {
    return null;
  }
}

/**
 * Checks a Tauri updater manifest (latest.json) before anyone can download it: right version, a
 * signed build for every platform we ship, https download links that belong to this release, and
 * signatures bound to that version. `assets` (file names attached to the release) is optional.
 */
export function manifestProblems(manifest, { version, repo, tag, assets }) {
  const problems = [];
  if (manifest.version?.replace(/^v/, '') !== version) problems.push(`manifest version is ${manifest.version}, expected ${version}`);
  if (!manifest.notes?.trim()) problems.push('manifest has no release notes');
  const platforms = manifest.platforms ?? {};
  for (const key of PLATFORMS) {
    const entry = platforms[key];
    if (!entry) {
      problems.push(`missing platform ${key}`);
      continue;
    }
    const prefix = `https://github.com/${repo}/releases/download/${tag}/`;
    if (!entry.url?.startsWith(prefix)) problems.push(`${key}: url must start with ${prefix} (got ${entry.url})`);
    else if (assets && !assets.includes(decodeURIComponent(entry.url.slice(prefix.length)))) problems.push(`${key}: ${entry.url} is not an asset of the release`);
    const bound = entry.signature ? signedVersion(entry.signature) : null;
    if (!entry.signature) problems.push(`${key}: no signature`);
    else if (bound !== version) problems.push(`${key}: signature is bound to ${bound ?? 'no version'}, expected ${version}`);
  }
  return problems;
}
