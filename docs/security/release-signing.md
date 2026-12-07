# Release signing and notarization

**Status: macOS done (v0.5.1), Windows not done.** `release.yml` imports the Developer ID
certificate and App Store Connect key from the `APPLE_*` secrets; `tauri build` signs (hardened
runtime) and notarizes the app, `scripts/build-macos-installer.sh` does the same for *Install
SentFinder*, and `scripts/macos-notarize.sh` signs, notarizes and staples the DMG and notarizes the
CLI binaries. Without the secrets the build falls back to unsigned. The rest of this page describes
the situation before v0.5.1 and the Windows options. Prices were checked in November–December 2026.

## Why this matters

The published macOS and Windows binaries are **unsigned**.

- The DMG's app is ad-hoc (linker-signed), with no Team ID:
  `Signature=adhoc`, `TeamIdentifier=not set`, and `spctl -a -vvv -t exec` reports
  `rejected / source=no usable signature`.
- macOS therefore shows **"SentFinder" Not Opened — Apple could not verify "SentFinder" is free of
  malware that may harm your Mac**, with only *Done* and *Move to Trash* (verified on macOS 27.2
  with a Chrome download). The way out, System Settings → Privacy & Security → **Open Anyway**,
  is hidden two screens away. That message reads as malware to a first-time user. The
  double-click `Install SentFinder` app has the same problem; it only removes the Terminal step.
- Windows shows SmartScreen's **"Windows protected your PC"** blue screen.

Right now the only path that works without friction is `curl … | bash` or `irm … | iex`, because
`scripts/install-macos.sh` silently clears the quarantine flag (`xattr -dr com.apple.quarantine`).
That is a fine path for developers and a dead end for everyone else — and it rules out every
package manager, which is how most people install desktop tools.

Signing is what converts "impressive repo" into "installed users".

## macOS — required, and there is no way around it

Notarization needs an **Apple Developer Program** membership: **US$99/year**. A free Apple ID can
create certificates for local testing but **cannot notarize**, and the app still shows as unverified.

1. Enroll in the Apple Developer Program, then create a **Developer ID Application** certificate
   (Certificates, IDs & Profiles → Create a certificate). Only the Account Holder can create it.
   Export it as a `.p12` with a password.
2. Base64 the `.p12` for CI: `openssl base64 -A -in certificate.p12 -out certificate-base64.txt`
3. Notarization credentials — use an **App Store Connect API key** (recommended over an Apple ID,
   because app-specific passwords expire and break releases silently):
   App Store Connect → Users and Access → Integrations → Add, with **Developer** access.

Add these repository secrets:

| Secret | Value |
| --- | --- |
| `APPLE_CERTIFICATE` | contents of `certificate-base64.txt` |
| `APPLE_CERTIFICATE_PASSWORD` | the `.p12` export password |
| `APPLE_SIGNING_IDENTITY` | e.g. `Developer ID Application: Brian Nguyen (TEAMID)` — see `security find-identity -v -p codesigning` |
| `APPLE_API_ISSUER` | Issuer ID above the keys table |
| `APPLE_API_KEY` | the Key ID |
| `APPLE_API_KEY_PATH` | path to the downloaded `.p8` private key |

Tauri signs and notarizes automatically when these are present — no change to the build command
beyond what `release.yml` already runs. Tauri's note applies: *"Notarization is required when using
a Developer ID Application certificate."* If a first pass fails on stapling, add `--skip-stapling`
and re-run.

**Also add to `src-tauri/tauri.conf.json`** so local builds match CI:

```json
"bundle": {
  "macOS": {
    "signingIdentity": "Developer ID Application: Brian Nguyen (TEAMID)",
    "hardenedRuntime": true,
    "minimumSystemVersion": "11.0"
  }
}
```

SentFinder needs Screen Recording, notifications, and an `open`/`launchctl` login item. Under the
hardened runtime these generally work without entitlements, but **verify approvals, notifications,
screen sharing and the login item on a notarized build before you ship it** — a hardened-runtime
regression here would be worse than the signing gap, because it would break existing users.

Once notarized, delete the `xattr` paragraph from `README.md` and `docs/guide.md`, and drop the
quarantine-stripping line from the installer once you are confident nobody is on an old build.
Keep the code that strips it — it is harmless and helps users on older releases.

## Windows — pick one

Windows 11 **Smart App Control** blocks unknown unsigned apps even when they were not downloaded
from a browser, and users cannot allow a single app — they can only turn Smart App Control off.
An unsigned Windows release is therefore not just a warning, it is a hard block on some machines.

Note that since 2024 an **EV certificate no longer buys instant SmartScreen reputation**; Microsoft
removed the special treatment. Any new certificate builds reputation the same way, so do not pay
extra for EV on that basis.

Pick one, cheapest useful option first:

### Option A — SignPath Foundation (free, built for OSS)

Free code signing for open-source projects, with the private key held in SignPath's HSM and every
release requiring a manual approval. SentFinder looks eligible:

- OSI-approved license, no dual licensing, no proprietary components — MIT, ✓
- Actively maintained and already released ✓
- Signing your own source-built artifacts ✓

Two preconditions to handle first:

1. **Publish a code signing policy.** SignPath requires the exact term **"Code signing policy"** on
   the project home page and on download/release pages, plus Author / Reviewer / Approver roles
   defined for the team. As a solo maintainer you have to write this down explicitly.
2. **The publisher shown to users is "SignPath Foundation", not you.** That is the trade-off for
   free. It is still a recognised OSS signer and clears the scary warning.

Apply at <https://signpath.org/apply> with the repo URL, download page URL and a description.
Acceptance is discretionary.

SignPath signs Windows artifacts. It is not a macOS notarization route — you still need Apple.

### Option B — Certum Open Source certificate (~€49)

A cheap commercial certificate for individuals with a public open-source project; the publisher
shown is "Open Source Developer" plus your name. It is revoked if the project becomes commercial.
If you want your own name on the Windows binary instead of SignPath's, this is the cheapest route.

### Option C — Azure Artifact Signing ($9.99/month)

Formerly Trusted Signing. Basic is **$9.99/month for up to 5,000 signatures**; Premium is
$99.99/month for 100,000. Two restrictions to check before you pay: it requires a **paid** Azure
subscription (free and trial subscriptions are refused), and **individual** developers qualify
**only in the United States and Canada**. Outside those countries you would need an organization
with **three or more years of verifiable tax history**. Identity validation takes 1–20 business
days, and the account bills from creation.

### Wiring it up

For a certificate in the Windows store, use `tauri.conf.json`:

```json
"bundle": {
  "windows": {
    "certificateThumbprint": "A1B1…B0B0",
    "digestAlgorithm": "sha256",
    "timestampUrl": "http://timestamp.digicert.com"
  }
}
```

SignPath and Azure Artifact Signing are not store-based, so they sign through a **custom sign
command** (`bundle.windows.signCommand`) that shells out to SignTool / the service's signer. Keep
that in `tauri.conf.json` or pass it with `--config` from `release.yml` so unsigned local builds
still work.

## Distribution this unlocks

Sign first, then these become one-command installs — and they are how most people actually install
desktop tools:

- **Homebrew cask:** `brew install --cask sentfinder`. Add a cask to
  `Homebrew/homebrew-cask`, or ship your own tap immediately (no review, works today).
- **winget:** `winget install SentFinder` via a manifest PR to `microsoft/winget-pkgs`.
- **Scoop:** a manifest in `ScoopInstaller/Extras` or your own bucket.
- **A Direct download that just opens.** The whole point.

## Order of work

1. **Today, free:** publish the code signing policy, apply to SignPath Foundation, and add the
   macOS secrets to the repo so notarization starts working on the next tag.
2. **When Apple enrollment clears (~1–2 weeks):** cut a patch release and verify a clean DMG
   double-click on a Mac that has never run SentFinder, plus a clean install on Windows.
3. **Then:** Homebrew cask, winget, Scoop manifests, and remove the interim first-run warnings.
4. **Also consider** the Microsoft Store (free signing is bundled) and TestFlight for the iOS
   companion — a sideloaded, re-signed-every-7-days IPA is a heavy ask that undercuts the phone
   approvals story for anyone who is not already an iOS developer.

## Interim user-facing copy

Until step 3 lands, the first-run instructions in `README.md` and `docs/guide.md` must stay. Do not
remove them early — an unsigned download with no warning is worse than an unsigned download with a
one-line fix.
