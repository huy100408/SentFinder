#!/usr/bin/env bash
# Compile src-tauri/icons/AppIcon.icon (Icon Composer, Liquid Glass) into Assets.car with actool (Xcode 26+).
#
# Output (under target/macos-icon/):
#   Assets.car            the compiled icon catalog
#   tauri.icon.conf.json  Tauri config overlay that bundles it as Contents/Resources/Assets.car
#
# Use it:  bash scripts/build-macos-icon.sh && \
#          npm run tauri -- build --bundles app ${SF_ICON_CONFIG:+--config "$SF_ICON_CONFIG"}
# The script prints SF_ICON_CONFIG=<overlay path> on success (and appends it to $GITHUB_ENV in CI).
#
# Never fails the build: on anything but macOS + Xcode 26 it prints a note and exits 0, and the app
# falls back to the classic icon.icns. Set SF_ICON_STRICT=1 to turn "tool present but compile failed" into an error.
# SF_ICON_MIN_OS overrides --minimum-deployment-target (default 26.0, the first release that reads .icon files).
set -euo pipefail

note() { printf 'build-macos-icon: %s\n' "$*" >&2; }
skip() { note "$* -- skipping; the app will use the icon.icns fallback."; exit 0; }
fail() { note "$*"; if [[ ${SF_ICON_STRICT:-0} == 1 ]]; then exit 1; fi; note 'continuing with the icon.icns fallback.'; exit 0; }

root=$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)
icon="$root/src-tauri/icons/AppIcon.icon"
out="${SF_ICON_OUT:-$root/target/macos-icon}"
min_os=${SF_ICON_MIN_OS:-26.0}

[[ $(uname -s) == Darwin ]] || skip 'not macOS'
[[ -f $icon/icon.json && -d $icon/Assets ]] || fail "missing Icon Composer package at $icon"
command -v xcrun >/dev/null 2>&1 || skip 'xcrun not found (install Xcode 26)'

xcode_major() { # prints the major version of the Xcode at $1 (a Developer dir), or 0
  local v
  v=$(DEVELOPER_DIR=$1 xcodebuild -version 2>/dev/null | sed -n 's/^Xcode \([0-9][0-9]*\).*/\1/p' | head -n 1)
  printf '%s' "${v:-0}"
}

dev_dir=${DEVELOPER_DIR:-$(xcode-select -p 2>/dev/null || true)}
if [[ -z $dev_dir || $(xcode_major "$dev_dir") -lt 26 ]]; then
  # CI images ship several Xcodes side by side; look for a 26+ one.
  found=''
  for app in /Applications/Xcode_26*.app /Applications/Xcode-26*.app /Applications/Xcode.app; do
    [[ -d $app/Contents/Developer ]] || continue
    if [[ $(xcode_major "$app/Contents/Developer") -ge 26 ]]; then found="$app/Contents/Developer"; break; fi
  done
  [[ -n $found ]] || skip "Xcode 26 is required for .icon files (active: ${dev_dir:-none})"
  export DEVELOPER_DIR=$found
  note "using $DEVELOPER_DIR"
fi
actool=$(xcrun --find actool 2>/dev/null) || skip 'actool not found in the active Xcode'

rm -rf "$out"
mkdir -p "$out/compiled"
plist="$out/actool-partial-info.plist"
log="$out/actool.log"
if ! "$actool" "$icon" \
    --compile "$out/compiled" \
    --output-format human-readable-text --notices --warnings --errors \
    --output-partial-info-plist "$plist" \
    --app-icon AppIcon --include-all-app-icons \
    --enable-on-demand-resources NO --development-region en \
    --target-device mac --platform macosx \
    --minimum-deployment-target "$min_os" >"$log" 2>&1; then
  sed 's/^/  actool: /' "$log" >&2
  fail 'actool failed to compile AppIcon.icon'
fi
[[ -s $out/compiled/Assets.car ]] || { sed 's/^/  actool: /' "$log" >&2; fail 'actool produced no Assets.car'; }
cp "$out/compiled/Assets.car" "$out/Assets.car"

esc=${out//\/\\}; esc=${esc//\"/\\\"}
printf '{"bundle":{"macOS":{"files":{"Resources/Assets.car":"%s/Assets.car"}}}}\n' "$esc" > "$out/tauri.icon.conf.json"

note "compiled $(du -k "$out/Assets.car" | cut -f1) KB Assets.car -> $out/Assets.car"
printf 'SF_ICON_CONFIG=%s\n' "$out/tauri.icon.conf.json"
if [[ -n ${GITHUB_ENV:-} ]]; then printf 'SF_ICON_CONFIG=%s\n' "$out/tauri.icon.conf.json" >> "$GITHUB_ENV"; fi
