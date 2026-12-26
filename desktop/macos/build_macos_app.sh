#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "$0")/../.." && pwd)"
WORKSPACE_VERSION="$(awk -F'"' '/^\[workspace\.package\]/{in_sec=1; next} /^\[/{in_sec=0} in_sec && /^version *=/{print $2; exit}' "${ROOT_DIR}/Cargo.toml")"
VERSION="${S3_HIVE_VERSION:-${WORKSPACE_VERSION:-0.1.2}}"
ARCH="$(uname -m)"
DIST_DIR="${ROOT_DIR}/dist/macos"
APP_DIR="${DIST_DIR}/S3-Hive.app"
ENTITLEMENTS_PLIST="${ROOT_DIR}/desktop/macos/entitlements.plist"
DESKTOP_BIN="${ROOT_DIR}/target/release/s3-fly-desktop"
NODE_BIN="${ROOT_DIR}/target/release/s3-fly-node"
HIVE_BIN="${ROOT_DIR}/target/release/s3-hive"

if [[ ! -f "${DESKTOP_BIN}" ]]; then
  echo "Missing ${DESKTOP_BIN}; run cargo build --release -p s3-fly-desktop -p s3-fly-server -p s3-hive first." >&2
  exit 1
fi

rm -rf "${DIST_DIR}"
mkdir -p "${APP_DIR}/Contents/MacOS" "${APP_DIR}/Contents/Resources"

install -m 0755 "${DESKTOP_BIN}" "${APP_DIR}/Contents/MacOS/s3-fly-desktop"
if [[ -f "${NODE_BIN}" ]]; then
  install -m 0755 "${NODE_BIN}" "${APP_DIR}/Contents/MacOS/s3-fly-node"
fi
if [[ -f "${HIVE_BIN}" ]]; then
  install -m 0755 "${HIVE_BIN}" "${APP_DIR}/Contents/MacOS/s3-hive"
fi
install -m 0644 "${ROOT_DIR}/desktop/assets/s3-hive.svg" "${APP_DIR}/Contents/Resources/s3-hive.svg"

cat > "${APP_DIR}/Contents/Info.plist" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleName</key>
  <string>S3-Hive</string>
  <key>CFBundleDisplayName</key>
  <string>S3-Hive</string>
  <key>CFBundleIdentifier</key>
  <string>com.s3hive.desktop</string>
  <key>CFBundleVersion</key>
  <string>${VERSION}</string>
  <key>CFBundleShortVersionString</key>
  <string>${VERSION}</string>
  <key>CFBundleExecutable</key>
  <string>s3-fly-desktop</string>
  <key>CFBundlePackageType</key>
  <string>APPL</string>
  <key>LSMinimumSystemVersion</key>
  <string>13.0</string>
  <key>NSHighResolutionCapable</key>
  <true/>
</dict>
</plist>
EOF

sign_target() {
  local target="$1"
  local -a args=(--force)
  if [[ -n "${APPLE_SIGNING_IDENTITY:-}" ]]; then
    args+=(--options runtime --timestamp --sign "${APPLE_SIGNING_IDENTITY}")
    if [[ -f "${ENTITLEMENTS_PLIST}" ]]; then
      args+=(--entitlements "${ENTITLEMENTS_PLIST}")
    fi
    if [[ -n "${APPLE_KEYCHAIN_PATH:-}" ]]; then
      args+=(--keychain "${APPLE_KEYCHAIN_PATH}")
    fi
  else
    args+=(--sign -)
  fi
  codesign "${args[@]}" "${target}"
}

archive_app() {
  local out_zip="$1"
  rm -f "${out_zip}"
  if command -v ditto >/dev/null 2>&1; then
    ditto -c -k --sequesterRsrc --keepParent "${APP_DIR}" "${out_zip}"
  else
    (cd "${DIST_DIR}" && zip -r -y "${out_zip}" S3-Hive.app)
  fi
}

# Sign inside-out (nested executables first, then outer .app bundle) per Apple TN3127.
# Uses Developer ID + Hardened Runtime when APPLE_SIGNING_IDENTITY is configured,
# otherwise falls back to ad-hoc signing so Apple Silicon does not reject the bundle as damaged.
if command -v codesign >/dev/null 2>&1; then
  if [[ -n "${APPLE_SIGNING_IDENTITY:-}" ]]; then
    echo "Signing S3-Hive.app with Developer ID identity (Hardened Runtime + secure timestamp)..."
  else
    echo "APPLE_SIGNING_IDENTITY not set; applying ad-hoc signature (see desktop/CODE_SIGNING.md)."
  fi

  for bin in "${APP_DIR}/Contents/MacOS/s3-fly-node" "${APP_DIR}/Contents/MacOS/s3-hive" "${APP_DIR}/Contents/MacOS/s3-fly-desktop"; do
    if [[ -f "${bin}" ]]; then
      sign_target "${bin}"
    fi
  done
  sign_target "${APP_DIR}"
  codesign --verify --deep --strict --verbose=2 "${APP_DIR}"
fi

ZIP_OUT="${DIST_DIR}/S3-Hive-macOS-${ARCH}.zip"
archive_app "${ZIP_OUT}"

# Optional Apple notarization & stapling when Developer ID signing and notary credentials are present.
if [[ -n "${APPLE_SIGNING_IDENTITY:-}" ]] && command -v xcrun >/dev/null 2>&1; then
  NOTARY_MODE=""
  NOTARY_ARGS=()
  if [[ -n "${APPLE_NOTARY_PROFILE:-}" ]]; then
    NOTARY_MODE="keychain profile"
    NOTARY_ARGS=(--keychain-profile "${APPLE_NOTARY_PROFILE}")
  elif [[ -n "${APPLE_API_KEY_PATH:-}" && -n "${APPLE_API_KEY_ID:-}" && -n "${APPLE_API_ISSUER_ID:-}" ]]; then
    NOTARY_MODE="App Store Connect API key"
    NOTARY_ARGS=(--key "${APPLE_API_KEY_PATH}" --key-id "${APPLE_API_KEY_ID}" --issuer "${APPLE_API_ISSUER_ID}")
  elif [[ -n "${APPLE_ID:-}" && -n "${APPLE_APP_SPECIFIC_PASSWORD:-}" && -n "${APPLE_TEAM_ID:-}" ]]; then
    NOTARY_MODE="Apple ID app-specific password"
    NOTARY_ARGS=(--apple-id "${APPLE_ID}" --password "${APPLE_APP_SPECIFIC_PASSWORD}" --team-id "${APPLE_TEAM_ID}")
  fi

  if [[ -n "${NOTARY_MODE}" ]]; then
    echo "Submitting ${ZIP_OUT} for Apple notarization via ${NOTARY_MODE}..."
    xcrun notarytool submit "${ZIP_OUT}" "${NOTARY_ARGS[@]}" --wait
    xcrun stapler staple "${APP_DIR}"
    xcrun stapler validate "${APP_DIR}"
    if command -v spctl >/dev/null 2>&1; then
      spctl --assess --type execute --verbose=4 "${APP_DIR}"
    fi
    archive_app "${ZIP_OUT}"
    echo "Notarized, stapled, and re-archived ${ZIP_OUT}"
  else
    echo "Developer ID signed, but no notarization credentials configured; skipping notarytool."
  fi
fi

echo "Built macOS app bundle archive: ${ZIP_OUT}"
ls -lh "${ZIP_OUT}"
