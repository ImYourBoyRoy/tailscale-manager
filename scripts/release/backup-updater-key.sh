#!/usr/bin/env bash
# ./scripts/release/backup-updater-key.sh
#
# Makes an encrypted offline copy of the update signing key and proves it can be restored.
# The key has no password of its own, so it is never copied anywhere unencrypted.
#
#   backup-updater-key.sh <destination-folder>          create and verify a backup
#   backup-updater-key.sh --verify <backup-file.gpg>    check an existing backup
#
# You are asked for a passphrase (by gpg). Keep it in your password manager, not beside the backup:
# without it the backup cannot be opened.
set -euo pipefail
umask 077

key="${TAURI_KEY_PATH:-$HOME/.tauri/tailscale-manager-updater.key}"
die() { printf 'error: %s\n' "$*" >&2; exit 1; }
usage() { sed -n '3,11s/^# \{0,1\}//p' "$0"; exit 2; }

[ -f "$key" ] || die "no signing key at $key"
command -v gpg >/dev/null || die "gpg is not installed"

# Decrypts into memory and compares hashes, so no readable copy is written during the check.
verify() {
  local archive="$1" want got
  want="$(sha256sum <"$key")"
  got="$(gpg --no-symkey-cache --quiet --decrypt "$archive" | sha256sum)" || die "could not decrypt $archive"
  [ "$got" = "$want" ] || die "$archive does not contain this signing key"
  printf 'Verified: %s opens with your passphrase and matches the signing key.\n' "$archive"
}

case "${1:-}" in
  --verify)
    [ $# -eq 2 ] && [ -f "$2" ] || usage
    verify "$2"
    ;;
  ''|-h|--help)
    usage
    ;;
  *)
    dest="$1"
    [ -d "$dest" ] || die "$dest is not a folder"
    if [ "$(stat -c %d "$dest")" = "$(stat -c %d "$key")" ]; then
      die "$dest is on the same disk as the key, so it is not a backup. Choose removable or separate storage."
    fi
    out="$dest/tailscale-manager-updater-key-$(date +%Y%m%d).gpg"
    [ -e "$out" ] && die "$out already exists; it is not overwritten"
    gpg --no-symkey-cache --symmetric --cipher-algo AES256 --s2k-digest-algo SHA512 --output "$out" "$key"
    verify "$out"
    sync
    printf 'Now unmount the drive and keep it somewhere other than this computer.\n'
    ;;
esac
