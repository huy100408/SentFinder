#!/usr/bin/env python3
"""Adjust the Tauri-generated XcodeGen spec (src-tauri/gen/apple/project.yml) for shipping.

Run after `npx tauri ios init` and before `xcodegen generate`. Idempotent.
- links the native libraries iroh's DNS resolver / interface detection need
- bundles the Apple privacy manifest (src-tauri/ios/PrivacyInfo.xcprivacy)
- ships iPhone-only (TARGETED_DEVICE_FAMILY = 1): no iPad screenshots or iPad review
"""
import shutil
from pathlib import Path

root = Path(__file__).resolve().parent.parent
apple = root / "src-tauri/gen/apple"
p = apple / "project.yml"
spec = p.read_text()

# 1. Native libraries for iroh (DNS + network interfaces).
anchor = "      - sdk: WebKit.framework\n"
libs = "      - sdk: SystemConfiguration.framework\n      - sdk: libresolv.tbd\n"
if libs not in spec:
    if spec.count(anchor) != 1:
        raise SystemExit("Tauri iOS XcodeGen SDK list changed; cannot add DNS libraries")
    spec = spec.replace(anchor, libs + anchor)

# 2. Privacy manifest: the app target already includes the sentfinder-app_iOS folder as a source,
#    and XcodeGen bundles .xcprivacy files from source folders as resources.
src_manifest = root / "src-tauri/ios/PrivacyInfo.xcprivacy"
shutil.copyfile(src_manifest, apple / "sentfinder-app_iOS/PrivacyInfo.xcprivacy")
if "      - path: sentfinder-app_iOS\n" not in spec:
    raise SystemExit("project.yml no longer lists sentfinder-app_iOS as a source; add the privacy manifest explicitly")

# 3. iPhone only.
base_anchor = "        ENABLE_BITCODE: false\n"
if "TARGETED_DEVICE_FAMILY" not in spec:
    if spec.count(base_anchor) != 1:
        raise SystemExit("cannot find the app target build settings to set TARGETED_DEVICE_FAMILY")
    spec = spec.replace(base_anchor, base_anchor + '        TARGETED_DEVICE_FAMILY: "1"\n')

p.write_text(spec)
print(f"patched {p.relative_to(root)}")