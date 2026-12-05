#!/usr/bin/env bash
# ./scripts/list-upload-files.sh
# Prints the exact list of repository files that may be uploaded to the maintainer's private
# remote build server. Nothing is uploaded, copied or modified by this script.
#
#   ./scripts/list-upload-files.sh                 # list + summary
#   ./scripts/list-upload-files.sh --list-only     # just the file list (one path per line)
#
# The list starts from `git ls-files --cached --others --exclude-standard`, so .gitignore is
# honoured, then removes build output, dependencies, local-only files and anything that looks
# like a secret. Exit status: 0 = clean, 1 = a secret-looking file or a file larger than 5 MB
# was found (review it before any upload), 2 = usage or environment error.
set -euo pipefail

MAX_BYTES=$((5 * 1024 * 1024))
LIST_ONLY=0

case "${1:-}" in
  "") ;;
  --list-only) LIST_ONLY=1 ;;
  -h|--help) sed -n '2,12p' "${BASH_SOURCE[0]}" | sed 's/^# \{0,1\}//'; exit 0 ;;
  *) echo "error: unknown argument: $1" >&2; exit 2 ;;
esac

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"
git rev-parse --is-inside-work-tree >/dev/null 2>&1 || { echo "error: $ROOT is not a Git work tree" >&2; exit 2; }

# Path prefixes that are never uploaded (build output, dependencies, local-only data).
is_excluded_path() {
  case "$1" in
    node_modules/*|*/node_modules/*) return 0 ;;
    src-tauri/target/*|src-tauri/vendor/*) return 0 ;;
    dist/*|app/*|export/*|import/*) return 0 ;;
    .git/*|*/.git/*) return 0 ;;
    MEMORY.md|*/MEMORY.md) return 0 ;;
  esac
  return 1
}

# Paths whose names match a secret pattern but are reviewed and known to hold no secrets
# (design tokens, not credentials). Keep this list short and exact; never use wildcards here.
ALLOWED_PATHS=(
  "src/styles/tokens.css"
  "scripts/check-tokens.mjs"
)

# File names that look like credentials. `.env.example` is the one documented exception.
is_secret_looking() {
  local base lower allowed
  for allowed in "${ALLOWED_PATHS[@]}"; do
    [ "$1" = "$allowed" ] && return 1
  done
  base="${1##*/}"
  lower="$(printf '%s' "$base" | tr '[:upper:]' '[:lower:]')"
  [ "$lower" = ".env.example" ] && return 1
  case "$lower" in
    *.pem|*.key|.env*|*token*|*secret*) return 0 ;;
  esac
  return 1
}

declare -a LIST=() EXCLUDED=() SECRETS=() LARGE=()
declare -A SIZE=()

while IFS= read -r -d '' f; do
  [ -f "$f" ] || continue                  # tracked-but-deleted files and non-regular files
  if is_excluded_path "$f"; then EXCLUDED+=("$f"); continue; fi
  if is_secret_looking "$f"; then SECRETS+=("$f"); continue; fi
  bytes="$(wc -c < "$f" | tr -d '[:space:]')"
  SIZE["$f"]="$bytes"
  [ "$bytes" -gt "$MAX_BYTES" ] && LARGE+=("$f ($bytes bytes)")
  LIST+=("$f")
done < <(git ls-files --cached --others --exclude-standard -z)

mapfile -t SORTED < <(printf '%s\n' "${LIST[@]}" | LC_ALL=C sort)

if [ "$LIST_ONLY" -eq 1 ]; then
  printf '%s\n' "${SORTED[@]}"
else
  echo "# Files eligible for upload (relative to the repository root)"
  printf '%s\n' "${SORTED[@]}"
  echo
  echo "# Summary"
  total=0
  for f in "${SORTED[@]}"; do total=$((total + SIZE["$f"])); done
  echo "files:    ${#SORTED[@]}"
  echo "size:     $total bytes"
  echo "excluded: ${#EXCLUDED[@]} (build output, dependencies, MEMORY.md, .git)"
  echo
  echo "# Largest 10 files"
  for f in "${SORTED[@]}"; do printf '%s\t%s\n' "${SIZE["$f"]}" "$f"; done \
    | LC_ALL=C sort -t$'\t' -k1,1nr -k2,2 | head -n 10 | awk -F'\t' '{ printf "%10d  %s\n", $1, $2 }'
fi

status=0
if [ "${#SECRETS[@]}" -gt 0 ]; then
  echo >&2
  echo "FAIL: secret-looking files were found and left out of the list. Review them:" >&2
  printf '  %s\n' "${SECRETS[@]}" >&2
  status=1
fi
if [ "${#LARGE[@]}" -gt 0 ]; then
  echo >&2
  echo "FAIL: files larger than 5 MB are in the list. Review them:" >&2
  printf '  %s\n' "${LARGE[@]}" >&2
  status=1
fi
if [ "$LIST_ONLY" -eq 0 ]; then
  echo
  if [ "$status" -eq 0 ]; then echo "RESULT: OK (no secret-looking or oversized files)"; else echo "RESULT: REVIEW REQUIRED"; fi
fi
exit "$status"
