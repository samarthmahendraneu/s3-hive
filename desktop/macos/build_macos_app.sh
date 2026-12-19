#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "$0")/../.." && pwd)"
WORKSPACE_VERSION="$(awk -F'"' '/^\[workspace\.package\]/{in_sec=1; next} /^\[/{in_sec=0} in_sec && /^version *=/{print $2; exit}' "${ROOT_DIR}/Cargo.toml")"
VERSION="${S3_HIVE_VERSION:-${WORKSPACE_VERSION:-0.1.2}}"
ARCH="$(uname -m)"
DIST_DIR="${ROOT_DIR}/dist/macos"
APP_DIR="${DIST_DIR}/S3-Hive.app"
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

# Sign bundle cleanly before archiving: Developer ID if configured, otherwise ad-hoc so
# Apple Silicon Gatekeeper does not treat unsigned binaries as corrupt/damaged.
if command -v codesign >/dev/null 2>&1; then
  if [[ -n "${APPLE_SIGNING_IDENTITY:-}" ]]; then
    codesign --force --deep --options runtime --timestamp --sign "${APPLE_SIGNING_IDENTITY}" "${APP_DIR}"
  else
    codesign --force --deep --sign - "${APP_DIR}"
  fi
  codesign --verify --deep --strict --verbose=2 "${APP_DIR}"
fi

ZIP_OUT="${DIST_DIR}/S3-Hive-macOS-${ARCH}.zip"
if command -v ditto >/dev/null 2>&1; then
  ditto -c -k --sequesterRsrc --keepParent "${APP_DIR}" "${ZIP_OUT}"
else
  (cd "${DIST_DIR}" && zip -r -y "${ZIP_OUT}" S3-Hive.app)
fi

if [[ -n "${APPLE_SIGNING_IDENTITY:-}" && -n "${APPLE_NOTARY_PROFILE:-}" ]] && command -v xcrun >/dev/null 2>&1; then
  xcrun notarytool submit "${ZIP_OUT}" --keychain-profile "${APPLE_NOTARY_PROFILE}" --wait
  xcrun stapler staple "${APP_DIR}"
  if command -v ditto >/dev/null 2>&1; then
    ditto -c -k --sequesterRsrc --keepParent "${APP_DIR}" "${ZIP_OUT}"
  else
    (cd "${DIST_DIR}" && zip -r -y "${ZIP_OUT}" S3-Hive.app)
  fi
fi

echo "Built macOS app bundle archive: ${ZIP_OUT}"
ls -lh "${ZIP_OUT}"
