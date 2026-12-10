#!/usr/bin/env bash
set -euo pipefail

# Build the native macOS client and install it to /Applications, for local
# testing: the daemon (syncdend, from desktop/) and the SwiftUI GUI (from
# desktop/macos-app/), wrapped into Syncden.app with syncdend beside the GUI.
#
# The daemon uses the managed relay unless SYNCDEN_RELAY_URL overrides it. A
# Finder-launched app has no shell environment, so an override goes into the
# bundle's LSEnvironment; it defaults to RELEASE_RELAY_URL in relay/.env.prod.
#
# Usage: scripts/install_macos.sh [--no-build] [--relay-url URL]

RED='\033[0;31m'; GREEN='\033[0;32m'; YELLOW='\033[1;33m'
BLUE='\033[0;34m'; CYAN='\033[0;36m'; NC='\033[0m'
step()    { echo -e "\n${BLUE}[$1]${NC} ${CYAN}$2${NC}"; }
success() { echo -e "  ${GREEN}✓ $1${NC}"; }
warn()    { echo -e "  ${YELLOW}⚠ $1${NC}"; }
error()   { echo -e "  ${RED}✗ $1${NC}"; exit 1; }

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_DIR="$(dirname "$SCRIPT_DIR")"
DESKTOP_DIR="$REPO_DIR/desktop"   # Cargo workspace root (Cargo.toml + shared target/)
APP_DIR="$DESKTOP_DIR/macos-app"
INSTALL_DIR="/Applications"
BUNDLE_ID="app.syncden.desktop"

DO_BUILD=true
RELAY_URL_OVERRIDE=""
while [[ $# -gt 0 ]]; do
  case "$1" in
    --no-build|--skip-build) DO_BUILD=false; shift ;;
    --relay-url) RELAY_URL_OVERRIDE="${2:-}"; shift 2 ;;
    *) error "Unknown argument: $1 (usage: install_macos.sh [--no-build] [--relay-url URL])" ;;
  esac
done

[[ "$(uname -s)" == "Darwin" ]] || error "install_macos.sh must run on macOS"

# ── Version: the workspace version in desktop/Cargo.toml ──
VERSION="$(sed -n 's/^version = "\([^"]*\)".*/\1/p' "$DESKTOP_DIR/Cargo.toml" 2>/dev/null | head -1)"
[[ -n "$VERSION" ]] || VERSION="0.0.0"

# ── Resolve relay URL to bake: --relay-url → env → relay/.env.prod ──
RELAY_URL="${RELAY_URL_OVERRIDE:-${SYNCDEN_RELAY_URL:-}}"
if [[ -z "$RELAY_URL" ]]; then
  RELAY_ENV_FILE="$REPO_DIR/relay/.env.prod"
  if [[ -f "$RELAY_ENV_FILE" ]]; then
    # Read RELEASE_RELAY_URL without leaking the rest of .env.prod into our env.
    RELAY_URL="$(sed -n 's/^[[:space:]]*RELEASE_RELAY_URL[[:space:]]*=[[:space:]]*//p' "$RELAY_ENV_FILE" | tail -1 | tr -d '"'"'"'')"
  fi
fi

# ── Build ──
if $DO_BUILD; then
  step "1/4" "Building Rust daemon (syncdend) — release"
  command -v cargo >/dev/null 2>&1 || error "cargo not found (install Rust: https://rustup.rs)"
  cargo build --release --manifest-path "$DESKTOP_DIR/Cargo.toml" -p syncdend
  success "syncdend built"

  step "2/4" "Building native macOS GUI (SwiftUI) — release"
  command -v swift >/dev/null 2>&1 || error "swift not found (install Xcode command-line tools)"
  # A global git `safe.bareRepository` setting can block SwiftPM's package
  # cache; this override applies to this command only.
  env GIT_CONFIG_COUNT=1 GIT_CONFIG_KEY_0=safe.bareRepository GIT_CONFIG_VALUE_0=all \
    swift build -c release --package-path "$APP_DIR"
  success "Syncden (GUI) built"
else
  step "1/4" "Skipping build (--no-build)"
  warn "Reusing existing build artifacts"
fi

DAEMON_BIN="$DESKTOP_DIR/target/release/syncdend"
GUI_BIN="$APP_DIR/.build/release/Syncden"
[[ -f "$DAEMON_BIN" ]] || error "syncdend not found at $DAEMON_BIN (run without --no-build)"
[[ -f "$GUI_BIN" ]]    || error "GUI binary not found at $GUI_BIN (run without --no-build)"

# ── Assemble Syncden.app ──
step "3/4" "Assembling Syncden.app (v$VERSION)"
STAGE="$(mktemp -d)"
trap 'rm -rf "$STAGE"' EXIT
APP="$STAGE/Syncden.app"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"

cp "$GUI_BIN"    "$APP/Contents/MacOS/Syncden"
cp "$DAEMON_BIN" "$APP/Contents/MacOS/syncdend"
chmod +x "$APP/Contents/MacOS/Syncden" "$APP/Contents/MacOS/syncdend"

# Icon: the app's own if it has one, else the shared one in the Tauri app.
ICON_KEY=""
for c in "$APP_DIR/Resources/AppIcon.icns" \
         "$DESKTOP_DIR/tauri-app/src-tauri/icons/icon.icns"; do
  if [[ -f "$c" ]]; then
    cp "$c" "$APP/Contents/Resources/AppIcon.icns"
    ICON_KEY="AppIcon"
    break
  fi
done

# Info.plist via plutil + PlistBuddy (no fragile XML hand-editing).
PLIST="$APP/Contents/Info.plist"
PB=/usr/libexec/PlistBuddy
plutil -create xml1 "$PLIST"
"$PB" -c "Add :CFBundleName string Syncden" \
      -c "Add :CFBundleDisplayName string Syncden" \
      -c "Add :CFBundleIdentifier string $BUNDLE_ID" \
      -c "Add :CFBundleExecutable string Syncden" \
      -c "Add :CFBundlePackageType string APPL" \
      -c "Add :CFBundleInfoDictionaryVersion string 6.0" \
      -c "Add :CFBundleShortVersionString string $VERSION" \
      -c "Add :CFBundleVersion string $VERSION" \
      -c "Add :LSMinimumSystemVersion string 14.0" \
      -c "Add :NSHighResolutionCapable bool true" \
      "$PLIST" >/dev/null
[[ -n "$ICON_KEY" ]] && "$PB" -c "Add :CFBundleIconFile string $ICON_KEY" "$PLIST" >/dev/null
if [[ -n "$RELAY_URL" ]]; then
  "$PB" -c "Add :LSEnvironment dict" \
        -c "Add :LSEnvironment:SYNCDEN_RELAY_URL string $RELAY_URL" \
        "$PLIST" >/dev/null
  success "Baked SYNCDEN_RELAY_URL=$RELAY_URL into Info.plist"
else
  success "No relay URL override: the app uses the managed relay (override with --relay-url URL)"
fi

# Ad-hoc codesign so the locally built bundle launches cleanly (sign nested
# syncdend first, then seal the bundle). Best-effort: a sign failure shouldn't
# block a local install.
if command -v codesign >/dev/null 2>&1; then
  codesign --force -s - "$APP/Contents/MacOS/syncdend" 2>/dev/null \
    && codesign --force -s - "$APP" 2>/dev/null \
    && success "Ad-hoc code-signed" \
    || warn "Ad-hoc codesign failed (app may need right-click → Open on first launch)"
fi

# ── Install ──
step "4/4" "Installing to $INSTALL_DIR"

# Stop a syncdend left running by an earlier install, since the GUI reuses
# whatever holds the socket. Escalates from a shutdown request to SIGTERM to
# SIGKILL, because a wedged daemon may never exit on SIGTERM.
DAEMON_PATTERN="Syncden.app/Contents/MacOS/syncdend"
SOCK="$HOME/Library/Application Support/Syncden/daemon.sock"
stop_daemon() {
  pgrep -f "$DAEMON_PATTERN" >/dev/null 2>&1 || return 0
  [[ -S "$SOCK" ]] && curl -s --max-time 3 --unix-socket "$SOCK" -X POST http://localhost/api/shutdown >/dev/null 2>&1 || true
  pkill -TERM -f "$DAEMON_PATTERN" 2>/dev/null || true
  for _ in $(seq 1 15); do
    pgrep -f "$DAEMON_PATTERN" >/dev/null 2>&1 || return 0
    sleep 0.2
  done
  # Still alive after 3s of grace → force it.
  pkill -KILL -f "$DAEMON_PATTERN" 2>/dev/null || true
  for _ in $(seq 1 15); do
    pgrep -f "$DAEMON_PATTERN" >/dev/null 2>&1 || return 0
    sleep 0.2
  done
  return 1
}
if pgrep -f "$DAEMON_PATTERN" >/dev/null 2>&1; then
  if stop_daemon; then
    success "Stopped previous syncdend"
  else
    warn "Could not stop previous syncdend — quit Syncden and retry, or 'pkill -9 -f syncdend'"
  fi
fi

if [[ -d "$INSTALL_DIR/Syncden.app" ]]; then
  warn "Removing previous installation"
  rm -rf "$INSTALL_DIR/Syncden.app"
fi
cp -R "$APP" "$INSTALL_DIR/Syncden.app"
# Refresh Launch Services so a changed LSEnvironment (relay URL) takes effect.
/System/Library/Frameworks/CoreServices.framework/Versions/A/Frameworks/LaunchServices.framework/Versions/A/Support/lsregister \
  -f "$INSTALL_DIR/Syncden.app" 2>/dev/null || true

echo -e "\n${GREEN}═══ Installed Syncden $VERSION (native macOS) ═══${NC}"
echo -e "  GUI + daemon: ${CYAN}$INSTALL_DIR/Syncden.app${NC}"
[[ -n "$RELAY_URL" ]] && echo -e "  Relay:        ${CYAN}$RELAY_URL${NC} (baked into Info.plist)"
echo -e "  Launch:       ${CYAN}open -a Syncden${NC}  (or from Finder/Launchpad)"
echo -e "  ${YELLOW}Note: closing the window does not stop sync. Any previous syncdend was"
echo -e "  stopped above, so a fresh launch runs this build's daemon.${NC}"
