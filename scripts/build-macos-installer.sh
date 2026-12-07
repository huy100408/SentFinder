#!/usr/bin/env bash
# Builds "Install SentFinder.app", a double-click wrapper around install-macos.sh,
# and zips it for GitHub Releases.
#
# usage: scripts/build-macos-installer.sh [output-dir]      (default: release-assets)
# env:   SF_INSTALL_COMMAND  override the command the app runs (used by tests)
#
# With APPLE_SIGNING_IDENTITY + APPLE_API_KEY/APPLE_API_ISSUER/APPLE_API_KEY_PATH set, the app is
# Developer ID signed (hardened runtime), notarized and stapled, so Gatekeeper opens it normally.
# Without them it is ad-hoc signed and a downloaded copy is blocked once (Open Anyway).
set -euo pipefail

root=$(cd "$(dirname "$0")/.." && pwd)
out=${1:-release-assets}
mkdir -p "$out"
out=$(cd "$out" && pwd)

version=$(sed -n 's/^  "version": "\(.*\)",$/\1/p' "$root/src-tauri/tauri.conf.json" | head -1)
[[ -n $version ]] || { echo "error: could not read version from src-tauri/tauri.conf.json" >&2; exit 1; }
cmd=${SF_INSTALL_COMMAND:-"curl -fsSL https://raw.githubusercontent.com/huy100408/SentFinder/main/scripts/install-macos.sh | bash"}

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
app="$work/Install SentFinder.app"

# Substitute the command, escaping it for an AppleScript string literal.
esc=$(printf '%s' "$cmd" | sed -e 's/\\/\\\\/g' -e 's/"/\\"/g')
CMD="$esc" perl -pe 's/INSTALL_COMMAND/$ENV{CMD}/g' "$root/scripts/macos-installer/install.applescript" > "$work/install.applescript"
grep -q INSTALL_COMMAND "$work/install.applescript" && { echo "error: command substitution failed" >&2; exit 1; }

osacompile -o "$app" "$work/install.applescript"

plist="$app/Contents/Info.plist"
cp "$root/src-tauri/icons/icon.icns" "$app/Contents/Resources/applet.icns"
/usr/libexec/PlistBuddy -c "Set :CFBundleName Install SentFinder" "$plist"
/usr/libexec/PlistBuddy -c "Add :CFBundleDisplayName string Install SentFinder" "$plist"
/usr/libexec/PlistBuddy -c "Add :CFBundleIdentifier string dev.sentfinder.installer" "$plist" 2>/dev/null \
  || /usr/libexec/PlistBuddy -c "Set :CFBundleIdentifier dev.sentfinder.installer" "$plist"
/usr/libexec/PlistBuddy -c "Add :CFBundleShortVersionString string $version" "$plist" 2>/dev/null \
  || /usr/libexec/PlistBuddy -c "Set :CFBundleShortVersionString $version" "$plist"
/usr/libexec/PlistBuddy -c "Add :LSMinimumSystemVersion string 11.0" "$plist" 2>/dev/null \
  || /usr/libexec/PlistBuddy -c "Set :LSMinimumSystemVersion 11.0" "$plist"

zip="$out/Install-SentFinder-macos.zip"
rm -f "$zip"
pack() { (cd "$work" && ditto -c -k --keepParent --sequesterRsrc "Install SentFinder.app" "$zip"); }

# Editing the bundle invalidates osacompile's signature; re-sign.
if [[ -n ${APPLE_SIGNING_IDENTITY:-} ]]; then
  codesign --force --deep --timestamp --options runtime --sign "$APPLE_SIGNING_IDENTITY" "$app"
  codesign --verify --strict "$app"
  pack
  result=$(xcrun notarytool submit "$zip" --key "$APPLE_API_KEY_PATH" --key-id "$APPLE_API_KEY" \
    --issuer "$APPLE_API_ISSUER" --wait --timeout 45m --output-format json) || true
  echo "$result"
  grep -q '"status" *: *"Accepted"' <<<"$result" || { echo "error: installer notarization failed" >&2; exit 1; }
  xcrun stapler staple "$app"
  spctl -a -t exec -vv "$app"
  rm -f "$zip"
else
  codesign --force --deep --sign - "$app"
  codesign --verify --strict "$app"
fi
pack
echo "built $zip (v$version)"
