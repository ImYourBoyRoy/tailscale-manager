// scripts/release/lib.test.mjs
import { describe, expect, it } from 'vitest';
import { PLATFORMS, cargoVersion, extractNotes, finalizeManifest, lockVersion, manifestProblems, signedVersion, versionProblems } from './lib.mjs';

const sig = (version) =>
  Buffer.from(`untrusted comment: signature from tauri secret key\nRUQ...\ntrusted comment: timestamp:1\tfile:app.AppImage\tversion:${version}\nabc==\n`).toString('base64');

describe('versions', () => {
  it('reads Cargo.toml and Cargo.lock', () => {
    expect(cargoVersion('[package]\nname = "x"\nversion = "1.2.3"\n[dependencies]\nfoo = { version = "9.9.9" }')).toBe('1.2.3');
    expect(lockVersion('[[package]]\nname = "other"\nversion = "9.0.0"\n\n[[package]]\nname = "tailscale-manager"\nversion = "1.2.3"\n', 'tailscale-manager')).toBe('1.2.3');
  });
  it('reports disagreement and tag mismatch', () => {
    expect(versionProblems({ a: '1.0.0', b: '1.0.0' }, 'v1.0.0')).toEqual([]);
    expect(versionProblems({ a: '1.0.0', b: '1.0.1' })[0]).toMatch(/disagree/);
    expect(versionProblems({ a: '1.0.0' }, 'v1.1.0')[0]).toMatch(/tag is v1.1.0/);
    expect(versionProblems({ a: null })[0]).toMatch(/no version/);
  });
});

describe('release notes', () => {
  const log = '# Changelog\n\n## [Unreleased]\n\nNothing.\n\n## [1.1.0] - 2026-12-10\n\n### Added\n\n- A thing\n\n## [1.0.0] - 2026-12-01\n\nFirst.\n';
  it('extracts one section', () => {
    expect(extractNotes(log, '1.1.0')).toBe('### Added\n\n- A thing');
    expect(extractNotes(log, '1.0.0')).toBe('First.');
  });
  it('refuses missing or empty sections', () => {
    expect(extractNotes(log, '2.0.0')).toBeNull();
    expect(extractNotes('## [1.0.0]\n\n## [0.9.0]\nx', '1.0.0')).toBeNull();
  });
});

describe('updater manifest', () => {
  const repo = 'owner/app';
  const tag = 'v1.1.0';
  const good = () => ({
    version: '1.1.0',
    notes: 'Notes',
    platforms: Object.fromEntries(PLATFORMS.map((p) => [p, { url: `https://github.com/${repo}/releases/download/${tag}/app-${p}.bin`, signature: sig('1.1.0') }]))
  });
  const opts = { version: '1.1.0', repo, tag };

  it('reads the version a signature is bound to', () => {
    expect(signedVersion(sig('1.1.0'))).toBe('1.1.0');
    expect(signedVersion('not base64 !!')).toBeNull();
  });
  it('accepts a complete manifest', () => {
    expect(manifestProblems(good(), opts)).toEqual([]);
    const assets = PLATFORMS.map((p) => `app-${p}.bin`);
    expect(manifestProblems(good(), { ...opts, assets })).toEqual([]);
  });
  it('flags a missing platform, a foreign URL, a stale signature and a missing asset', () => {
    const m = good();
    delete m.platforms['darwin-aarch64'];
    m.platforms['linux-x86_64'].url = 'https://evil.example/app.bin';
    m.platforms['windows-x86_64'].signature = sig('1.0.0');
    const problems = manifestProblems(m, { ...opts, assets: [] });
    expect(problems.join('\n')).toMatch(/missing platform darwin-aarch64/);
    expect(problems.join('\n')).toMatch(/linux-x86_64: url must start with/);
    expect(problems.join('\n')).toMatch(/windows-x86_64: signature is bound to 1.0.0/);
    expect(problems.join('\n')).toMatch(/not an asset of the release/);
  });
  it('flags a wrong version and empty notes', () => {
    const m = { ...good(), version: '1.0.0', notes: ' ' };
    expect(manifestProblems(m, opts).join('\n')).toMatch(/expected 1.1.0/);
    expect(manifestProblems(m, opts).join('\n')).toMatch(/no release notes/);
  });
});

describe('finalizing a draft manifest', () => {
  const opts = { repo: 'o/r', tag: 'v1.1.0' };
  const api = (id) => `https://api.github.com/repos/O/r/releases/assets/${id}`;
  const draft = () => ({
    version: '1.1.0',
    notes: 'n',
    platforms: {
      'linux-x86_64': { url: api(11), signature: 'a' },
      'darwin-aarch64': { url: api(22), signature: 'b' },
      'darwin-x86_64': { url: api(22), signature: 'b' },
    },
  });
  const assets = [
    { apiUrl: api(11), name: 'App_1.1.0_amd64.AppImage' },
    { apiUrl: api(22), name: 'App_1.1.0_universal.app.tar.gz' },
  ];
  it('swaps API links for public download links, matching by asset id', () => {
    const { manifest, problems } = finalizeManifest(draft(), assets, opts);
    expect(problems).toEqual([]);
    expect(manifest.platforms['linux-x86_64'].url).toBe('https://github.com/o/r/releases/download/v1.1.0/App_1.1.0_amd64.AppImage');
    expect(manifest.platforms['darwin-aarch64'].url).toBe(manifest.platforms['darwin-x86_64'].url);
    expect(manifest.platforms['linux-x86_64'].signature).toBe('a');
  });
  it('does not change its input and leaves public links alone', () => {
    const input = draft();
    finalizeManifest(input, assets, opts);
    expect(input.platforms['linux-x86_64'].url).toBe(api(11));
    const done = finalizeManifest(finalizeManifest(draft(), assets, opts).manifest, assets, opts);
    expect(done.problems).toEqual([]);
  });
  it('reports a link it cannot map instead of guessing', () => {
    const m = draft();
    m.platforms['linux-x86_64'].url = api(99);
    m.platforms['darwin-x86_64'].url = 'https://elsewhere.example/app.bin';
    const { problems } = finalizeManifest(m, assets, opts);
    expect(problems).toHaveLength(2);
    expect(problems.join('\n')).toMatch(/linux-x86_64: cannot map/);
  });
});
