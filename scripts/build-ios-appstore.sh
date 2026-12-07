#!/usr/bin/env bash
# Signed App Store build of the iPhone companion, optionally uploaded to App Store Connect.
#   IOS_BUILD_NUMBER=1 bash scripts/build-ios-appstore.sh            # build + verify
#   IOS_BUILD_NUMBER=1 UPLOAD=1 bash scripts/build-ios-appstore.sh   # ...and upload to TestFlight
# Needs an App Store Connect API key: APPLE_API_KEY (key ID), APPLE_API_ISSUER,
# APPLE_API_KEY_PATH (.p8), APPLE_DEVELOPMENT_TEAM.
# Signing is manual: an "Apple Distribution" identity must be in a keychain on the search list
# and an IOS_APP_STORE profile installed (an App Manager key can't use cloud-managed signing).
#   EXPORT_OPTIONS=path/to/ExportOptions.plist  (method app-store-connect, signingStyle manual,
#   provisioningProfiles {dev.sentfinder.app: <profile uuid>})
set -euo pipefail
cd "$(dirname "$0")/.."

: "${IOS_BUILD_NUMBER:?set IOS_BUILD_NUMBER (must increase with every upload)}"
: "${APPLE_API_KEY:?}" "${APPLE_API_ISSUER:?}" "${APPLE_API_KEY_PATH:?}" "${APPLE_DEVELOPMENT_TEAM:?}"
export APPLE_API_KEY APPLE_API_ISSUER APPLE_API_KEY_PATH APPLE_DEVELOPMENT_TEAM IOS_BUILD_NUMBER

[ -f src-tauri/gen/apple/project.yml ] || npx tauri ios init --ci
python3 scripts/patch-ios-project.py
(cd src-tauri/gen/apple && xcodegen generate --spec project.yml)

: "${EXPORT_OPTIONS:?set EXPORT_OPTIONS to a manual-signing ExportOptions.plist}"
archive=src-tauri/gen/apple/build/sentfinder-app_iOS.xcarchive
out=src-tauri/gen/apple/build/appstore
rm -rf "$archive" "$out"
VITE_SENTFINDER_IOS=1 npx tauri ios build --ci --target aarch64 --archive-only --build-number "$IOS_BUILD_NUMBER"
xcodebuild -exportArchive -archivePath "$archive" -exportPath "$out" -exportOptionsPlist "$EXPORT_OPTIONS"
ipa="$out/SentFinder.ipa"

# Sanity checks on what Apple will receive.
work=$(mktemp -d); trap 'rm -rf "$work"' EXIT
unzip -q "$ipa" -d "$work"
app="$work/Payload/SentFinder.app"
plist(){ /usr/libexec/PlistBuddy -c "Print :$1" "$app/Info.plist"; }
test "$(plist CFBundleIdentifier)" = dev.sentfinder.app
case "$(plist CFBundleVersion)" in *"$IOS_BUILD_NUMBER") ;; *) echo "unexpected CFBundleVersion $(plist CFBundleVersion)"; exit 1;; esac
test "$(plist UIDeviceFamily:0)" = 1 && ! plist UIDeviceFamily:1 >/dev/null 2>&1
test -f "$app/PrivacyInfo.xcprivacy"
test -f "$app/embedded.mobileprovision"
codesign --verify --strict "$app"
codesign -dv --verbose=2 "$app" 2>&1 | grep -E "^(Authority=Apple Distribution|TeamIdentifier=$APPLE_DEVELOPMENT_TEAM)" | sort -u
echo "OK: $ipa  version $(plist CFBundleShortVersionString) ($(plist CFBundleVersion)), iPhone-only, privacy manifest, distribution-signed"

if [ "${UPLOAD:-0}" = 1 ]; then
  # altool finds the key in ~/.appstoreconnect/private_keys/AuthKey_<id>.p8
  xcrun altool --upload-app -f "$ipa" -t ios --apiKey "$APPLE_API_KEY" --apiIssuer "$APPLE_API_ISSUER"
fi