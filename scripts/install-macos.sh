#!/usr/bin/env bash
# SentFinder — one-line install & build for macOS (Apple Silicon or Intel).
#
#   curl -fsSL https://raw.githubusercontent.com/huy100408/SentFinder/main/scripts/install-macos.sh | bash
#
# Installs what's missing (Xcode Command Line Tools, Rust via rustup, Node.js LTS into
# ~/.sentfinder/node), builds SentFinder.app from source, installs it to /Applications
# (or ~/Applications), and puts the `sentfinder` CLI in ~/.local/bin.
# Nothing needs sudo. Re-running updates to the latest source.
#
# Options (env vars):  SENTFINDER_REF=v0.1.0   build a tag/branch instead of main
#                      SENTFINDER_HOME=~/.sentfinder   where sources and tools live
set -euo pipefail

# Everything runs inside main() so bash parses the whole file before executing — safe for
# `curl | bash`, where child processes could otherwise read the rest of the script from stdin.
main() {

REPO_URL="https://github.com/huy100408/SentFinder.git"
REF="${SENTFINDER_REF:-main}"
SF_HOME="${SENTFINDER_HOME:-$HOME/.sentfinder}"
SRC="$SF_HOME/src"
NODE_DIR="$SF_HOME/node"
BIN_DIR="$HOME/.local/bin"

say()  { printf '\033[1;34m==>\033[0m %s\n' "$*"; }
ok()   { printf '\033[1;32m ✓\033[0m %s\n' "$*"; }
die()  { printf '\033[1;31merror:\033[0m %s\n' "$*" >&2; exit 1; }

[ "$(uname -s)" = "Darwin" ] || die "this installer is for macOS"
case "$(uname -m)" in
  arm64) NODE_ARCH=arm64 ;;
  x86_64) NODE_ARCH=x64 ;;
  *) die "unsupported CPU: $(uname -m)" ;;
esac
mkdir -p "$SF_HOME" "$BIN_DIR"

# 1. Xcode Command Line Tools (clang, git, codesign)
if ! xcode-select -p >/dev/null 2>&1; then
  say "Installing Xcode Command Line Tools — click \"Install\" in the dialog that opens…"
  xcode-select --install >/dev/null 2>&1 || true
  until xcode-select -p >/dev/null 2>&1; do sleep 10; done
fi
ok "Xcode Command Line Tools"

# 2. Rust
if [ -f "$HOME/.cargo/env" ]; then . "$HOME/.cargo/env"; fi
if ! command -v cargo >/dev/null 2>&1; then
  say "Installing Rust (rustup)…"
  curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y --profile minimal
  . "$HOME/.cargo/env"
fi
ok "Rust $(rustc --version | cut -d' ' -f2)"

# 3. Node.js (>= 20). Use the system one if new enough, else a private LTS copy.
node_ok() { command -v node >/dev/null 2>&1 && [ "$(node -p 'process.versions.node.split(".")[0]')" -ge 20 ]; }
if [ -x "$NODE_DIR/bin/node" ]; then export PATH="$NODE_DIR/bin:$PATH"; fi
if ! node_ok; then
  say "Installing Node.js LTS into $NODE_DIR…"
  BASE="https://nodejs.org/dist/latest-v22.x"
  TMP="$(mktemp -d)"
  curl -fsSL "$BASE/SHASUMS256.txt" -o "$TMP/SHASUMS256.txt"
  TARBALL="$(grep -o "node-v[0-9.]*-darwin-$NODE_ARCH.tar.gz" "$TMP/SHASUMS256.txt" | head -1)"
  [ -n "$TARBALL" ] || die "could not find a Node.js build for darwin-$NODE_ARCH"
  curl -fsSL "$BASE/$TARBALL" -o "$TMP/$TARBALL"
  (cd "$TMP" && grep " $TARBALL\$" SHASUMS256.txt | shasum -a 256 -c - >/dev/null) || die "Node.js checksum mismatch"
  rm -rf "$NODE_DIR" && mkdir -p "$NODE_DIR"
  tar -xzf "$TMP/$TARBALL" -C "$NODE_DIR" --strip-components 1
  rm -rf "$TMP"
  export PATH="$NODE_DIR/bin:$PATH"
fi
ok "Node.js $(node --version)"

# 4. Source
if [ -d "$SRC/.git" ]; then
  say "Updating source ($REF)…"
  git -C "$SRC" fetch --quiet --tags origin
  git -C "$SRC" checkout --quiet "$REF"
  git -C "$SRC" reset --quiet --hard "origin/$REF" 2>/dev/null || git -C "$SRC" reset --quiet --hard "$REF"
else
  say "Downloading source ($REF)…"
  git clone --quiet --branch "$REF" "$REPO_URL" "$SRC"
fi
ok "Source at $SRC ($(git -C "$SRC" rev-parse --short HEAD))"

# 5. Build (first build takes ~5–10 minutes)
cd "$SRC"
say "Installing JavaScript dependencies…"
npm ci --no-audit --no-fund --loglevel=error
say "Building SentFinder.app (first build takes several minutes)…"
npx --no-install tauri build --bundles app
say "Building the sentfinder CLI…"
cargo build --release --locked -p sentfinder-cli 2>/dev/null || cargo build --release -p sentfinder-cli

APP_BUILT="$SRC/target/release/bundle/macos/SentFinder.app"
[ -d "$APP_BUILT" ] || die "build finished but $APP_BUILT is missing"

# 6. Install
DEST_DIR="/Applications"
[ -w "$DEST_DIR" ] || DEST_DIR="$HOME/Applications"
mkdir -p "$DEST_DIR"
pkill -x sentfinder-app >/dev/null 2>&1 || true
rm -rf "$DEST_DIR/SentFinder.app"
ditto "$APP_BUILT" "$DEST_DIR/SentFinder.app"
codesign --force --deep --sign - "$DEST_DIR/SentFinder.app" >/dev/null 2>&1 || true
xattr -cr "$DEST_DIR/SentFinder.app" 2>/dev/null || true
ok "Installed $DEST_DIR/SentFinder.app"

install -m 0755 "$SRC/target/release/sentfinder" "$BIN_DIR/sentfinder"
ok "Installed CLI $BIN_DIR/sentfinder"
case ":$PATH:" in
  *":$BIN_DIR:"*) ;;
  *)
    PROFILE="$HOME/.zprofile"
    if ! grep -qs 'SentFinder CLI' "$PROFILE"; then
      printf '\n# SentFinder CLI\nexport PATH="$HOME/.local/bin:$PATH"\n' >> "$PROFILE"
      ok "Added ~/.local/bin to PATH in $PROFILE (open a new terminal to use \`sentfinder\`)"
    fi
    ;;
esac

say "Done! Launching SentFinder…"
open "$DEST_DIR/SentFinder.app"
}

main "$@" </dev/null
