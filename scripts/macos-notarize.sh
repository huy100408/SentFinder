#!/usr/bin/env bash
# Sign + notarize the macOS release artifacts so Gatekeeper opens them without a warning.
#   bash scripts/macos-notarize.sh <dmg> [cli-binary ...]
# The .app inside the DMG is already signed and notarized by `tauri build` when these are set:
#   APPLE_SIGNING_IDENTITY  "Developer ID Application: <name> (<team>)" (in a keychain on the search list)
#   APPLE_API_KEY, APPLE_API_ISSUER, APPLE_API_KEY_PATH  (App Store Connect API key, for notarytool)
# This script signs/notarizes/staples the DMG itself and signs + notarizes the standalone CLI binaries
# (a bare Mach-O can't be stapled; Gatekeeper fetches its ticket online).
set -euo pipefail
: "${APPLE_SIGNING_IDENTITY:?}" "${APPLE_API_KEY:?}" "${APPLE_API_ISSUER:?}" "${APPLE_API_KEY_PATH:?}"
dmg=${1:?usage: macos-notarize.sh <dmg> [cli-binary ...]}; shift

notarize() {
  local out
  out=$(xcrun notarytool submit "$1" --key "$APPLE_API_KEY_PATH" --key-id "$APPLE_API_KEY" --issuer "$APPLE_API_ISSUER" \
    --wait --timeout 45m --output-format json) || true
  echo "$out" >&2
  grep -q '"status" *: *"Accepted"' <<<"$out" || {
    echo "notarization of $1 was not accepted; see: xcrun notarytool log <id> --key ..." >&2; exit 1; }
}

# 1. The app inside the DMG must already be Developer ID signed, hardened, and stapled.
mnt=$(mktemp -d)
hdiutil attach "$dmg" -readonly -nobrowse -mountpoint "$mnt" >/dev/null
trap 'hdiutil detach "$mnt" -quiet || true' EXIT
app=$(find "$mnt" -maxdepth 1 -name '*.app' | head -1)
codesign --verify --strict --deep "$app"
# Capture first: `codesign | grep -q` fails under pipefail when grep exits early (SIGPIPE).
info=$(codesign -dv --verbose=2 "$app" 2>&1)
grep -q "Authority=Developer ID Application" <<<"$info" || { echo "app is not Developer ID signed" >&2; exit 1; }
grep -q "flags=.*runtime" <<<"$info" || { echo "app lacks hardened runtime" >&2; exit 1; }
xcrun stapler validate "$app"
spctl -a -t exec -vv "$app"
hdiutil detach "$mnt" -quiet; trap - EXIT

# 2. The DMG: sign, notarize, staple.
codesign --force --timestamp --sign "$APPLE_SIGNING_IDENTITY" "$dmg"
notarize "$dmg"
xcrun stapler staple "$dmg"
xcrun stapler validate "$dmg"
spctl -a -t open --context context:primary-signature -vv "$dmg"

# 3. CLI binaries: hardened-runtime signature, then notarize as one zip.
if [ "$#" -gt 0 ]; then
  for bin in "$@"; do codesign --force --timestamp --options runtime --sign "$APPLE_SIGNING_IDENTITY" "$bin"; done
  stage=$(mktemp -d); mkdir "$stage/cli"; cp "$@" "$stage/cli/"
  zip="$stage/cli.zip"
  ditto -c -k --keepParent "$stage/cli" "$zip"
  notarize "$zip"
fi
echo "OK: $dmg signed, notarized and stapled${*:+; CLI signed + notarized: $*}"
