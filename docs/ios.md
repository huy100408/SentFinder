# SentFinder for iPhone

The iPhone companion is a separate SentFinder peer. It syncs the workspace and lets you read/send messages, view activity and statistics, decide approvals, and send signed controls to agents on your other devices. It does not run agents, autopilots, or live screen sharing. Keep a desktop peer online when joining or testing sync.

## Install from the App Store

SentFinder is free on the [App Store](https://apps.apple.com/app/sentfinder/id6843916856) (iPhone, iOS 15 or later). Install it, open it, then scan the desktop's invite QR or paste its `sf2-…` join code. App Store builds update automatically.

## Or sideload the unsigned IPA

For building it yourself or testing unreleased builds.


1. Download `SentFinder-ios-unsigned.ipa` and `SentFinder-ios-unsigned.ipa.sha256` from the same GitHub release (or the `sentfinder-ios` artifact on the exact **iOS** workflow run, for test builds). Extract the outer Actions artifact ZIP if using Actions; import the IPA itself. On macOS verify it with `shasum -a 256 -c SentFinder-ios-unsigned.ipa.sha256`; on Windows PowerShell compare `Get-FileHash .\SentFinder-ios-unsigned.ipa -Algorithm SHA256` with the checksum file.
2. Sign and install with your own Apple account: [AltStore Classic](https://altstore.io/) uses AltServer on a Mac or PC; [SideStore](https://sidestore.io/) uses its one-time pairing setup and refreshes from the phone; [Sideloadly](https://sideloadly.io/) can sign and install the IPA from a Mac or PC. Follow the chosen tool's official setup, including trusting the computer/profile and enabling Developer Mode on iOS versions that require it. Don't share your credentials, pairing file, or provisioning profile.
3. Free Apple accounts generally need to re-sign every seven days. Refresh before expiry using the same tool, Apple account and app identifier to retain the existing install and its workspace identity. iOS might assign a signing-tool-specific bundle identifier. Updating is another sideload; the desktop updater is not available on iOS.
4. On the phone, open SentFinder and paste the desktop's short universal `sf2-…` join code or scan its invite QR. Allow access to the local network for LAN discovery and to the camera if scanning. Treat join codes as secrets. For Pause/Resume/Stop, add the phone's displayed device ID as controller `user` on the receiving desktop (Autopilot settings, or `sentfinder trust <dir> add user <device-id>`). Steering is signed and subject to the receiving engine's workspace membership checks.

Notifications are local, not APNs. iOS can suspend SentFinder after it goes into the background. Reopen the app to catch up; don't use it for time-critical background alerts.

## Build verification vs. device testing

The macOS **iOS** workflow builds the ARM64 iPhoneOS app with code signing off and uploads the IPA and checksum. Its archive verifier checks the checksum, `Payload/SentFinder.app`, bundle metadata, camera/local-network descriptions, device Mach-O platform, and absence of provisioning/signing resources. `bash scripts/build-ios-ipa.sh` uses the same packaging path after `npm ci`, `brew install xcodegen`, `rustup target add aarch64-apple-ios`, and `npx tauri ios init --ci` on a Mac with Xcode.

A successful archive does not prove a signed install, a working camera, P2P connectivity, or background notifications. On an actual re-signed iPhone build, join a **disposable** workspace using both a pasted invite and a QR; verify the phone appears with its own ID, send/read a message on Wi‑Fi and cellular, inspect live steps/queue and read-only statistics, test both approval decisions, and check Pause/Resume/Stop fail before trust and work after trust. Also check Steer on a compatible desktop and approval notifications while the phone is active. Reopen after suspension and verify catch-up.
