#!/usr/bin/env bash
# macOS + Xcode; `npx tauri ios init --ci` must have generated the project.
set -euo pipefail
cd "$(dirname "$0")/.."

# Xcode links Tauri's Rust staticlib itself, so it also needs the native libraries
# used by iroh's DNS resolver and network-interface detection.
python3 - <<'PY'
from pathlib import Path
p = Path('src-tauri/gen/apple/project.yml')
spec = p.read_text()
anchor = '      - sdk: WebKit.framework\n'
libs = '      - sdk: SystemConfiguration.framework\n      - sdk: libresolv.tbd\n'
if libs not in spec:
    if spec.count(anchor) != 1:
        raise SystemExit('Tauri iOS XcodeGen SDK list changed; cannot add DNS libraries')
    p.write_text(spec.replace(anchor, libs + anchor))
PY
(cd src-tauri/gen/apple && xcodegen generate --spec project.yml)

# Keep the archive inside Tauri's build session so Xcode's Rust phase gets its IPC options.
# --no-sign passes CODE_SIGNING_ALLOWED=NO / CODE_SIGNING_REQUIRED=NO to xcodebuild
# and packages the archive without trying to export a signed build.
source_ipa=src-tauri/gen/apple/build/arm64/SentFinder.ipa
output=release-assets/SentFinder-ios-unsigned.ipa
rm -f "$source_ipa" "$output" "$output.sha256"
VITE_SENTFINDER_IOS=1 npx tauri ios build --ci --target aarch64 --no-sign
python3 scripts/verify_ios_ipa.py "$source_ipa"
mkdir -p release-assets
cp "$source_ipa" "$output"
(cd release-assets && shasum -a 256 SentFinder-ios-unsigned.ipa > SentFinder-ios-unsigned.ipa.sha256)