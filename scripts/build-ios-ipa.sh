#!/usr/bin/env bash
# Build an UNSIGNED iOS app with the Tauri CLI and package it as release-assets/SentFinder-ios-unsigned.ipa.
# Requires macOS + Xcode and an initialised project (`npx tauri ios init --ci`).
# Sideloaders (AltStore, SideStore, Sideloadly) re-sign the IPA with the user's own Apple ID.
set -euo pipefail
cd "$(dirname "$0")/.."

TMPDIR_SF="${RUNNER_TEMP:-${TMPDIR:-/tmp}}"
OUT="release-assets"
APP_NAME="SentFinder"

# xcodebuild honours XCODE_XCCONFIG_FILE for every project it builds, including the one the Tauri CLI
# drives: this switches code signing off without touching the generated project.
cat > "$TMPDIR_SF/sentfinder-unsigned.xcconfig" <<'EOF'
CODE_SIGNING_ALLOWED = NO
CODE_SIGNING_REQUIRED = NO
CODE_SIGN_IDENTITY =
DEVELOPMENT_TEAM =
PROVISIONING_PROFILE_SPECIFIER =
EOF
export XCODE_XCCONFIG_FILE="$TMPDIR_SF/sentfinder-unsigned.xcconfig"

# Belt and braces: also turn signing off in the generated XcodeGen spec (automatic signing otherwise
# fails with "requires a development team") and regenerate the Xcode project from it.
python3 - <<'PY'
import pathlib
p = pathlib.Path("src-tauri/gen/apple/project.yml")
s = p.read_text()
marker = "        ALWAYS_EMBED_SWIFT_STANDARD_LIBRARIES: true\n"
extra = (
    "        CODE_SIGN_STYLE: Manual\n"
    "        CODE_SIGNING_ALLOWED: \"NO\"\n"
    "        CODE_SIGNING_REQUIRED: \"NO\"\n"
    "        CODE_SIGN_IDENTITY: \"\"\n"
    "        DEVELOPMENT_TEAM: \"\"\n"
)
assert marker in s, "project.yml layout changed; update scripts/build-ios-ipa.sh"
if "CODE_SIGNING_ALLOWED" not in s:
    p.write_text(s.replace(marker, marker + extra, 1))
PY
( cd src-tauri/gen/apple && xcodegen generate --spec project.yml )

# The CLI archives the app and then tries to export a signed IPA; without a certificate the export
# step fails, which is expected. The unsigned .app inside the archive is what we package.
set +e
npx tauri ios build --ci --target aarch64 --export-method debugging 2>&1 | tee "$TMPDIR_SF/ios-build.log"
status=${PIPESTATUS[0]}
set -e
echo "tauri ios build exit status: $status"

app=$(find src-tauri/gen/apple -type d -name "$APP_NAME.app" -path '*.xcarchive/*' 2>/dev/null | head -n 1 || true)
if [ -z "$app" ]; then
  app=$(find src-tauri/gen/apple -type d -name "$APP_NAME.app" 2>/dev/null | head -n 1 || true)
fi
if [ -z "$app" ]; then
  echo "::error::no $APP_NAME.app was produced (tauri ios build status $status)"
  find src-tauri/gen/apple -maxdepth 4 | head -n 80
  exit 1
fi
echo "Using $app"

rm -rf "$TMPDIR_SF/ipa" "$OUT"
mkdir -p "$TMPDIR_SF/ipa/Payload" "$OUT"
cp -R "$app" "$TMPDIR_SF/ipa/Payload/$APP_NAME.app"
# Sideloaders sign the whole bundle themselves; drop any stale signature leftovers.
rm -rf "$TMPDIR_SF/ipa/Payload/$APP_NAME.app/_CodeSignature" "$TMPDIR_SF/ipa/Payload/$APP_NAME.app/embedded.mobileprovision"
( cd "$TMPDIR_SF/ipa" && zip -qry "$PWD/SentFinder-ios-unsigned.ipa" Payload )
mv "$TMPDIR_SF/ipa/SentFinder-ios-unsigned.ipa" "$OUT/"
( cd "$OUT" && shasum -a 256 SentFinder-ios-unsigned.ipa > SentFinder-ios-unsigned.ipa.sha256 )
ls -la "$OUT"
