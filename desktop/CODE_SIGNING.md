# Desktop Code Signing & Notarization Guide (macOS & Windows)

This guide explains how to enable **signed + Apple-notarized macOS `.app` bundles** and **Authenticode-signed Windows `.exe` binaries and installers** for S3-Hive — both locally and automatically in GitHub Actions (`.github/workflows/desktop-build.yml` and `.github/workflows/release.yml`).

When signing secrets are **not** configured, CI gracefully falls back to ad-hoc macOS signing and unsigned Windows packages so PRs and forks continue to build without disruption. Once you add the repository secrets below, the next tagged release (`v*`) or workflow run automatically produces signed, timestamped, Gatekeeper- and SmartScreen-ready installers with zero workflow edits.

---

## Signing Coverage Matrix

| Platform | Artifacts Signed | Signing Mechanism | Fallback When Secrets Unset |
|---|---|---|---|
| **macOS (`arm64`)** | `s3-fly-node`, `s3-hive`, `s3-fly-desktop`, outer `S3-Hive.app` (inside-out) + stapled `.zip` | Developer ID Application + Hardened Runtime (`desktop/macos/entitlements.plist`) + `xcrun notarytool` + `xcrun stapler` | Ad-hoc (`codesign --sign -`); users run `xattr -cr /Applications/S3-Hive.app` once |
| **Windows (`x86_64`)** | `s3-fly-desktop.exe`, `s3-fly-node.exe`, `s3-hive.exe` (in both portable `.zip` and Inno Setup payload) + `S3-Hive-Setup-<ver>-x64.exe` | Windows SDK `signtool.exe` SHA-256 + RFC 3161 timestamping | Unsigned binaries + installer |
| **Linux (`x86_64`)** | `.deb` + `.tar.gz` | Published with `SHA256SUMS.txt` on every GitHub Release | `sha256sum -c SHA256SUMS.txt` |

---

## 1. macOS Developer ID Signing & Apple Notarization

### 1.1 Prerequisites
1. An active **Apple Developer Program** membership.
2. A **Developer ID Application** certificate issued in Apple Developer Portal (`Certificates, Identifiers & Profiles` → `+` → `Developer ID Application`) and installed in your local macOS Keychain alongside its private key.
3. Either:
   - An **App Store Connect API Key** (recommended for CI — no Apple ID password or 2FA churn): in App Store Connect → `Users and Access` → `Integrations` → `App Store Connect API`, create a key (role `Developer` or `App Manager`), download the `.p8` file, and record the **Key ID** and **Issuer ID**; **or**
   - An **Apple ID** + **App-Specific Password** (from `appleid.apple.com`) + your 10-character **Team ID**.

### 1.2 Export Certificate & Encode Secrets
Find your exact signing identity name:

```bash
security find-identity -v -p codesigning
# Example output:
# 1) ABC123... "Developer ID Application: Your Name (TEAMID1234)"
```

Export the certificate and private key from **Keychain Access** as `s3hive-devid.p12` with a strong export password, then base64-encode the `.p12` (and `.p8` API key if using App Store Connect API):

```bash
base64 -i s3hive-devid.p12 | tr -d '\n' | pbcopy
# Paste into GitHub secret APPLE_CERTIFICATE_P12_BASE64

base64 -i AuthKey_XXXXXXXXXX.p8 | tr -d '\n' | pbcopy
# Paste into GitHub secret APPLE_API_KEY_BASE64
```

### 1.3 GitHub Actions Secrets (macOS)
Add these under **Repository Settings → Secrets and variables → Actions**:

| Secret | Required? | Description |
|---|---|---|
| `APPLE_CERTIFICATE_P12_BASE64` | Yes (for signing) | Base64-encoded Developer ID Application `.p12` bundle |
| `APPLE_CERTIFICATE_PASSWORD` | Yes (for signing) | Password protecting the `.p12` file |
| `APPLE_SIGNING_IDENTITY` | Yes (for signing) | Full identity string, e.g. `Developer ID Application: Your Name (TEAMID1234)` |
| `APPLE_API_KEY_BASE64` | Recommended (notarization) | Base64-encoded App Store Connect `.p8` private key |
| `APPLE_API_KEY_ID` | Recommended (notarization) | 10-character Key ID for the `.p8` key |
| `APPLE_API_ISSUER_ID` | Recommended (notarization) | UUID Issuer ID from App Store Connect |
| `APPLE_ID` | Alternative (notarization) | Apple ID email (used only if API key secrets are omitted) |
| `APPLE_APP_SPECIFIC_PASSWORD` | Alternative (notarization) | App-specific password generated at `appleid.apple.com` |
| `APPLE_TEAM_ID` | Alternative (notarization) | 10-character Apple Developer Team ID |

### 1.4 Local macOS Signing & Notarization Run
Store a local `notarytool` keychain profile once:

```bash
xcrun notarytool store-credentials "s3hive-notary" \
  --key /path/to/AuthKey_XXXXXXXXXX.p8 \
  --key-id XXXXXXXXXX \
  --issuer 00000000-0000-0000-0000-000000000000
```

Build, sign inside-out with Hardened Runtime (`desktop/macos/entitlements.plist`), notarize, staple, verify Gatekeeper, and re-zip:

```bash
cargo build --release -p s3-fly-desktop -p s3-fly-server -p s3-hive

APPLE_SIGNING_IDENTITY="Developer ID Application: Your Name (TEAMID1234)" \
APPLE_NOTARY_PROFILE="s3hive-notary" \
  ./desktop/macos/build_macos_app.sh
```

### 1.5 Verify a Signed & Notarized macOS Bundle
```bash
# 1. Verify code signature, Hardened Runtime flags, and secure timestamp
codesign --verify --deep --strict --verbose=2 dist/macos/S3-Hive.app
codesign -dv --verbose=4 dist/macos/S3-Hive.app

# 2. Verify stapled notarization ticket
xcrun stapler validate dist/macos/S3-Hive.app

# 3. Verify Gatekeeper acceptance
spctl --assess --type execute --verbose=4 dist/macos/S3-Hive.app
```

> **Why inside-out signing?** `desktop/macos/build_macos_app.sh` signs `s3-fly-node`, `s3-hive`, and `s3-fly-desktop` individually before signing `S3-Hive.app` (instead of relying on Apple's deprecated `codesign --deep`), following Apple Technical Note TN3127 so every nested binary carries Hardened Runtime and a secure timestamp.

---

## 2. Windows Authenticode Code Signing

### 2.1 Prerequisites
Obtain a code signing certificate from a Windows-trusted Certificate Authority (OV/EV `.pfx`, hardware token/HSM, or **Microsoft Azure Trusted Signing** / SignPath):
- **CI (`.pfx` export)**: Export as a password-protected PKCS#12 (`.pfx`) file containing the full intermediate certificate chain.
- **Local hardware token / HSM**: Install the certificate into the Windows CurrentUser/LocalMachine certificate store and note its SHA-1 thumbprint (`Get-ChildItem Cert:\CurrentUser\My -CodeSigningCert`).

Base64-encode the `.pfx` for GitHub Actions:

```powershell
[Convert]::ToBase64String([IO.File]::ReadAllBytes("s3hive-codesign.pfx")) | Set-Clipboard
# Paste into GitHub secret WINDOWS_CERT_PFX_BASE64
```

### 2.2 GitHub Actions Secrets (Windows)
Add these under **Repository Settings → Secrets and variables → Actions**:

| Secret | Required? | Description |
|---|---|---|
| `WINDOWS_CERT_PFX_BASE64` | Yes (for signing) | Base64-encoded Authenticode `.pfx` certificate + private key |
| `WINDOWS_CERT_PASSWORD` | If `.pfx` has a password | Password unlocking the `.pfx` file |
| `WINDOWS_TIMESTAMP_URL` | Optional | RFC 3161 timestamp server URL (defaults to `http://timestamp.digicert.com`) |

### 2.3 Local Windows Signing Run
`desktop/windows/build_windows_packages.ps1` automatically signs all staged executables (`s3-fly-desktop.exe`, `s3-fly-node.exe`, `s3-hive.exe`) **before** zipping the portable archive and passes `/DSourceDir=$PortableDir` to Inno Setup (`desktop/windows/s3-hive.iss`) so the installer bundles the signed binaries, then signs the generated `S3-Hive-Setup-<version>-x64.exe` installer as well.

**Using a `.pfx` file:**

```powershell
cargo build --release -p s3-fly-desktop -p s3-fly-server -p s3-hive

$env:WINDOWS_CERT_PFX_PATH = "C:\secrets\s3hive-codesign.pfx"
$env:WINDOWS_CERT_PASSWORD = "<your-pfx-password>"
$env:WINDOWS_TIMESTAMP_URL = "http://timestamp.digicert.com"
./desktop/windows/build_windows_packages.ps1
```

**Using a local certificate store / EV hardware token thumbprint:**

```powershell
$env:WINDOWS_CERT_THUMBPRINT = "0123456789ABCDEF0123456789ABCDEF01234567"
./desktop/windows/build_windows_packages.ps1
```

*(For local testing with a self-signed certificate only, set `$env:WINDOWS_ALLOW_UNTRUSTED_CERT = "1"` so `Get-AuthenticodeSignature` allows an untrusted test root.)*

### 2.4 Verify Signed Windows Artifacts
```powershell
Get-AuthenticodeSignature dist\windows\S3-Hive-Setup-*-x64.exe | Format-List Status, StatusMessage, SignerCertificate, TimeStamperCertificate
signtool verify /pa /v dist\windows\S3-Hive-Setup-*-x64.exe
```

---

## 3. CI Security Hygiene & Maintenance
- **Ephemeral keychains & secrets**: `.github/workflows/desktop-build.yml` writes decoded `.p12`, `.p8`, and `.pfx` files only to `${RUNNER_TEMP}` (with `chmod 600` on macOS and a random per-run keychain password) and deletes them in `if: always()` cleanup steps.
- **Never commit certificates or keys**: Keep `.p12`, `.p8`, `.pfx`, and `.key` files outside the repository.
- **Timestamping preserves signatures after expiry**: Both `codesign --timestamp` and `signtool /tr ... /td SHA256` embed cryptographic timestamps so previously released binaries remain valid even after the signing certificate expires or is rotated.
- **Checksums**: `.github/workflows/release.yml` computes `SHA256SUMS.txt` over all signed release assets after signing and notarization finish.

---

## 4. Troubleshooting

| Symptom | Likely Cause | Fix |
|---|---|---|
| `xcrun notarytool submit` returns `Invalid` | Unsigned nested executable, missing secure timestamp, or missing Hardened Runtime | Inspect detailed Apple JSON report with `xcrun notarytool log <submission-id> --keychain-profile "s3hive-notary"` (or `--key`/`--key-id`/`--issuer`) |
| `codesign: errSecInternalComponent` in CI | Ephemeral keychain locked or missing `set-key-partition-list` | Verify `APPLE_CERTIFICATE_PASSWORD` matches the `.p12` export password and that the cert includes its private key |
| `spctl --assess` fails with `rejected` | Bundle not yet stapled or signed with ad-hoc identity | Confirm `APPLE_SIGNING_IDENTITY` uses **Developer ID Application** (not `Apple Development`) and `xcrun stapler validate` succeeds |
| `signtool.exe` timestamp error `0x80072EE7` | Transient RFC 3161 timestamp server outage | Set `WINDOWS_TIMESTAMP_URL` to an alternate RFC 3161 server such as `http://timestamp.sectigo.com` or `http://time.certum.pl` |
| Windows SmartScreen warning on a newly signed OV cert | New OV certificate has not yet built SmartScreen download reputation | Verify `Get-AuthenticodeSignature` shows `Status: Valid`; reputation clears automatically with downloads, or upgrade to EV / Azure Trusted Signing |
