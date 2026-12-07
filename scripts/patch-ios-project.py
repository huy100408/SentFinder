#!/usr/bin/env python3
"""Adjust the Tauri-generated XcodeGen spec (src-tauri/gen/apple/project.yml) for shipping.

Run after `npx tauri ios init` and before `xcodegen generate`. Idempotent.
- links the native libraries iroh's DNS resolver / interface detection need
- bundles the Apple privacy manifest (src-tauri/ios/PrivacyInfo.xcprivacy)
- replaces Tauri's default app icon with SentFinder's (src-tauri/icons/ios)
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

# 3. App icon: `tauri ios init` fills AppIcon.appiconset with Tauri's default logo.
#    Replace every image with SentFinder's (src-tauri/icons/ios, same file names, no alpha).
icon_src = root / "src-tauri/icons/ios"
icon_dst = apple / "Assets.xcassets/AppIcon.appiconset"
wanted = sorted(f.name for f in icon_dst.glob("*.png"))
missing = [n for n in wanted if not (icon_src / n).exists()]
if missing:
    raise SystemExit(f"src-tauri/icons/ios is missing icons the Xcode asset expects: {missing}")
for n in wanted:
    shutil.copyfile(icon_src / n, icon_dst / n)

# 4. iPhone only.
base_anchor = "        ENABLE_BITCODE: false\n"
if "TARGETED_DEVICE_FAMILY" not in spec:
    if spec.count(base_anchor) != 1:
        raise SystemExit("cannot find the app target build settings to set TARGETED_DEVICE_FAMILY")
    spec = spec.replace(base_anchor, base_anchor + '        TARGETED_DEVICE_FAMILY: "1"\n')

p.write_text(spec)
print(f"patched {p.relative_to(root)}")