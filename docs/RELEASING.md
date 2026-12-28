# Releasing Tailscale Manager

How a release is cut, how its in-app update is signed and rolled out, and what to do when something
goes wrong. The release pipeline is [`.github/workflows/build-release.yml`](../.github/workflows/build-release.yml).
It has never run yet (the repository has no remote), so the first release is also its first test;
the steps below say what to watch.

## The update signing key

In-app updates are accepted only if they verify against a public key compiled into the app
(`plugins.updater.pubkey` in `src-tauri/tauri.conf.json`). The matching private key signs every
release asset. It is **not** an Apple or Windows code-signing certificate and is unrelated to them.

| | |
| --- | --- |
| Private key | `~/.tauri/tailscale-manager-updater.key` on the maintainer's machine (owner-only), created with `tauri signer generate`, no password. Never commit it, paste it into an issue, or put it in the repository. |
| Public key | in `tauri.conf.json`; also `~/.tauri/tailscale-manager-updater.key.pub`. |
| CI | repository secret `TAURI_SIGNING_PRIVATE_KEY` (the file's contents) and `TAURI_SIGNING_PRIVATE_KEY_PASSWORD` (empty or unset for the current key). |
| Backup | an encrypted offline copy (below). **If the key is lost, installed copies can never be updated in place** and users must reinstall by hand. The GitHub secret is not a backup: it cannot be read back. |

Releases signed with this key have shipped, so treat it as permanent. To rotate it, ship one
release signed with the old key that carries the new public key, then switch. If the key leaks,
assume anyone can sign an update: publish a manual installer with a new key and tell users to
reinstall.

### Backing up the key

The key has no password, so never copy it anywhere as it is. Plug in storage you will keep away from
this computer, then run:

```bash
./scripts/release/backup-updater-key.sh /run/media/$USER/<drive-name>
```

It asks for a passphrase, writes `tailscale-manager-updater-key-<date>.gpg` and decrypts it again to
confirm it matches the key. Put the passphrase in your password manager: without it the backup cannot
be opened. To check an old backup, or before restoring one:

```bash
./scripts/release/backup-updater-key.sh --verify /run/media/$USER/<drive-name>/<file>.gpg
```

To restore on a new machine: `gpg --output ~/.tauri/tailscale-manager-updater.key --decrypt <file>.gpg`,
then `chmod 600` it.

## One-time repository setup

1. Create the GitHub repository `imyourboyroy/tailscale-manager` (the updater endpoint and the README links assume this name).
2. Add the two secrets above under **Settings, Secrets and variables, Actions**.
3. Under **Settings, Actions, General**, give workflows **Read and write permissions** so the release job can create the draft.

## Cutting a release

1. Pick the version (SemVer). Change it in `package.json`, `src-tauri/Cargo.toml`, `src-tauri/tauri.conf.json` and the `tailscale-manager` entry of `src-tauri/Cargo.lock` (a build updates the lock file). `npm run check` fails when they disagree.
2. In `CHANGELOG.md`, give the version its own `## [X.Y.Z] - date` section. Its text becomes the GitHub release body and the in-app "What's new", and the release fails when the section is missing or empty. Write it for users.
3. Run the gates in [AGENTS.md](../AGENTS.md#verification-workflow) and commit.
4. Tag and push: `git tag vX.Y.Z && git push origin vX.Y.Z`. The workflow re-checks that the tag matches every version, builds on native runners, signs the update packages and creates a **draft** release with `latest.json`.
5. Wait for the **Updater manifest** job. It first rewrites the draft's `latest.json` links from GitHub API links (which `tauri-action` writes for drafts and an installed app cannot download) to public download URLs, then fails the run, while the release is still a draft, if `latest.json` has the wrong version, lacks any of `linux-x86_64`, `linux-aarch64`, `darwin-x86_64`, `darwin-aarch64`, `windows-x86_64`, `windows-aarch64`, points outside this release, or carries a signature not bound to this version.
6. Test the update path before anyone else can receive it (see [PLATFORM_TESTING.md](PLATFORM_TESTING.md#15-in-app-updates)): install the previous release, then point it at the new one. Drafts are not served by `releases/latest`, so use the draft's assets directly or a local copy of `latest.json` (see below).
7. **Publish the draft.** Publishing is the rollout: `https://github.com/imyourboyroy/tailscale-manager/releases/latest/download/latest.json` starts serving the new manifest and installed apps find it at their next check (startup, then about every 12 hours).

## Rolling back

- **Withdraw an update before people take it**: set the release back to draft or delete it. `releases/latest` then resolves to the previous published release again. Apps that already downloaded the update keep it in memory until they quit or install it.
- **After people installed it**: the updater only moves forward, by design (a downgrade is exactly what a tampered manifest would try). Publish a fixed `X.Y.Z+1` instead.
- A **pre-release** is not served as `latest`, so marking a release as pre-release keeps it out of the updater while it can still be installed by hand.

## Rehearsing the update screens locally

Debug builds (never release builds) accept `TAILSCALE_MANAGER_UPDATE_URL` to read a manifest from
anywhere, for example a local one:

```bash
TAILSCALE_MANAGER_UPDATE_URL=http://127.0.0.1:8099/latest.json npm run tauri dev
```

That exercises the check, notification, tray entry and Updates page. A debug build still cannot
install (it reports itself as a development build and refuses). The signature, tamper and downgrade
logic is covered by `cargo test app_update`, which runs the real updater against a local server with a throwaway
test key (`src-tauri/tests/fixtures/update/`, whose private half was discarded).

For the browser-only preview, `npm run dev` with `?view=updates&appupdate=available|downloading|ready|failed|package|uptodate|updated` shows every state.

## What is not verified yet

- Verified on the `v1.0.0` draft (2026-12-06): CI signing with an empty key password, all six platform builds, `latest.json` with every platform key including universal macOS, arm64 and the `-deb` / `-rpm` entries, the link rewrite and manifest check, and the checksums. After publishing, `releases/latest/download/latest.json` served the manifest without a login (it took a few seconds to start working) and every platform download link returned 200. Not yet verified: an installed app actually updating from it.
- `v1.1.0` (2026-12-08) went through the same pipeline: all jobs green, manifest finalised and checked in CI, and after publishing `releases/latest/download/latest.json` served version 1.1.0 with every platform link returning 200. It is the first release a 1.0.0 install can update to, and that in-place update has not been observed yet.
- An actual in-place install on any OS. The download, signature and version checks are tested; replacing the AppImage, the macOS bundle or running the Windows installer is not, and the relaunch (including with the single-instance plugin) has not been observed.
- Installing a `.deb` / `.rpm` through the system administrator prompt.
