#!/usr/bin/env bash
# ./scripts/install-linux.sh
# Installs (or removes) a locally built Tailscale Manager binary with its icons and launcher.
# Prefer the .deb / .rpm / AppImage from the GitHub Releases page when you can: they resolve
# dependencies for you. This script is for source builds (npm run build:app).
#
#   ./scripts/install-linux.sh                    # install to ~/.local (no root needed)
#   sudo ./scripts/install-linux.sh --prefix /usr/local
#   ./scripts/install-linux.sh --binary path/to/tailscale-manager
#   ./scripts/install-linux.sh --dry-run          # show what would happen
#   ./scripts/install-linux.sh --uninstall
set -euo pipefail

APP_ID="tailscale-manager"
APP_NAME="Tailscale Manager"
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
ICONS="$ROOT/src-tauri/icons"

PREFIX="${HOME}/.local"
BINARY=""
DRY=0
UNINSTALL=0

usage() { sed -n '2,12p' "${BASH_SOURCE[0]}" | sed 's/^# \{0,1\}//'; }
die() { echo "error: $*" >&2; exit 1; }
say() { echo "$*"; }
run() { if [ "$DRY" -eq 1 ]; then echo "[dry-run] $*"; else "$@"; fi; }

while [ $# -gt 0 ]; do
  case "$1" in
    --prefix) [ $# -ge 2 ] || die "--prefix needs a directory"; PREFIX="$2"; shift 2 ;;
    --binary) [ $# -ge 2 ] || die "--binary needs a path"; BINARY="$2"; shift 2 ;;
    --dry-run) DRY=1; shift ;;
    --uninstall) UNINSTALL=1; shift ;;
    -h|--help) usage; exit 0 ;;
    *) die "unknown option: $1 (try --help)" ;;
  esac
done

[ "$(uname -s)" = "Linux" ] || die "this installer is for Linux; use the release installers on macOS / Windows"

BIN_DIR="$PREFIX/bin"
APPS_DIR="$PREFIX/share/applications"
ICON_DIR="$PREFIX/share/icons/hicolor"
DESKTOP="$APPS_DIR/$APP_ID.desktop"

refresh_caches() {
  [ "$DRY" -eq 1 ] && return 0
  command -v update-desktop-database >/dev/null 2>&1 && update-desktop-database "$APPS_DIR" 2>/dev/null || true
  command -v gtk-update-icon-cache >/dev/null 2>&1 && gtk-update-icon-cache -q -f -t "$ICON_DIR" 2>/dev/null || true
}

if [ "$UNINSTALL" -eq 1 ]; then
  say "Removing $APP_NAME from $PREFIX"
  run rm -f "$BIN_DIR/$APP_ID" "$DESKTOP" "$ICON_DIR/scalable/apps/$APP_ID.svg"
  for size in 32x32 64x64 128x128 256x256 512x512; do
    run rm -f "$ICON_DIR/$size/apps/$APP_ID.png"
  done
  refresh_caches
  say "Done. App data and settings in ~/.config/com.imyourboyroy.$APP_ID were left in place."
  exit 0
fi

# ---- locate the binary -------------------------------------------------------------------
if [ -z "$BINARY" ]; then
  for candidate in "$ROOT/app/$APP_ID" "$ROOT/src-tauri/target/release/$APP_ID"; do
    if [ -x "$candidate" ]; then BINARY="$candidate"; break; fi
  done
fi
[ -n "$BINARY" ] || die "no built binary found. Build one with 'npm run build:app' or pass --binary PATH"
[ -x "$BINARY" ] || die "not an executable file: $BINARY"
for f in 32x32.png 64x64.png 128x128.png 128x128@2x.png icon.png icon.svg; do
  [ -f "$ICONS/$f" ] || die "missing icon $ICONS/$f (run 'npm run icons')"
done

# ---- preflight warnings (never fatal) ----------------------------------------------------
command -v tailscale >/dev/null 2>&1 || say "warning: the 'tailscale' CLI is not on PATH. Install Tailscale first: https://tailscale.com/download"
if command -v ldconfig >/dev/null 2>&1; then
  # Capture first: `grep -q` closing the pipe early would fail the pipeline under pipefail.
  libs="$(ldconfig -p 2>/dev/null || true)"
  case "$libs" in
    *libwebkit2gtk-4.1*) ;;
    *) say "warning: WebKitGTK 4.1 not found. On Debian/Ubuntu: sudo apt install libwebkit2gtk-4.1-0 libayatana-appindicator3-1" ;;
  esac
fi

# ---- install -----------------------------------------------------------------------------
say "Installing $APP_NAME to $PREFIX"
run install -Dm755 "$BINARY" "$BIN_DIR/$APP_ID"
run install -Dm644 "$ICONS/32x32.png"       "$ICON_DIR/32x32/apps/$APP_ID.png"
run install -Dm644 "$ICONS/64x64.png"       "$ICON_DIR/64x64/apps/$APP_ID.png"
run install -Dm644 "$ICONS/128x128.png"     "$ICON_DIR/128x128/apps/$APP_ID.png"
run install -Dm644 "$ICONS/128x128@2x.png"  "$ICON_DIR/256x256/apps/$APP_ID.png"
run install -Dm644 "$ICONS/icon.png"        "$ICON_DIR/512x512/apps/$APP_ID.png"
run install -Dm644 "$ICONS/icon.svg"        "$ICON_DIR/scalable/apps/$APP_ID.svg"

if [ "$DRY" -eq 1 ]; then
  echo "[dry-run] write $DESKTOP (Exec=$BIN_DIR/$APP_ID)"
else
  mkdir -p "$APPS_DIR"
  cat > "$DESKTOP" <<DESKTOP_EOF
[Desktop Entry]
Type=Application
Name=$APP_NAME
GenericName=Tailscale client
Comment=Unofficial desktop manager and MCP hub for Tailscale
Exec=$BIN_DIR/$APP_ID
Icon=$APP_ID
Terminal=false
Categories=Network;
Keywords=tailscale;vpn;mesh;tailnet;wireguard;
StartupWMClass=$APP_ID
StartupNotify=true
DESKTOP_EOF
  chmod 644 "$DESKTOP"
fi
refresh_caches

case ":$PATH:" in
  *":$BIN_DIR:"*) ;;
  *) say "note: $BIN_DIR is not on your PATH; launch from the app menu or run $BIN_DIR/$APP_ID" ;;
esac
say "Installed. Launch '$APP_NAME' from your app menu, or run: $APP_ID"
say "Uninstall with: $0 --uninstall${PREFIX:+ --prefix $PREFIX}"
