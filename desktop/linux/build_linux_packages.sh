#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "$0")/../.." && pwd)"
WORKSPACE_VERSION="$(awk -F'"' '/^\[workspace\.package\]/{in_sec=1; next} /^\[/{in_sec=0} in_sec && /^version *=/{print $2; exit}' "${ROOT_DIR}/Cargo.toml")"
VERSION="${S3_HIVE_VERSION:-${WORKSPACE_VERSION:-0.1.2}}"
ARCH="$(dpkg --print-architecture 2>/dev/null || echo amd64)"
DIST_DIR="${ROOT_DIR}/dist/linux"
STAGE_DEB="${DIST_DIR}/deb-stage"
STAGE_TAR="${DIST_DIR}/s3-hive-${VERSION}-linux-${ARCH}"

DESKTOP_BIN="${ROOT_DIR}/target/release/s3-fly-desktop"
NODE_BIN="${ROOT_DIR}/target/release/s3-fly-node"
HIVE_BIN="${ROOT_DIR}/target/release/s3-hive"

if [[ ! -f "${DESKTOP_BIN}" ]]; then
  echo "Missing ${DESKTOP_BIN}; run cargo build --release -p s3-fly-desktop -p s3-fly-server -p s3-hive first." >&2
  exit 1
fi

rm -rf "${DIST_DIR}"
mkdir -p "${STAGE_DEB}/DEBIAN" \
  "${STAGE_DEB}/usr/bin" \
  "${STAGE_DEB}/usr/share/applications" \
  "${STAGE_DEB}/usr/share/icons/hicolor/scalable/apps" \
  "${STAGE_TAR}"

# 1. Debian package (.deb)
install -m 0755 "${DESKTOP_BIN}" "${STAGE_DEB}/usr/bin/s3-fly-desktop"
if [[ -f "${NODE_BIN}" ]]; then
  install -m 0755 "${NODE_BIN}" "${STAGE_DEB}/usr/bin/s3-fly-node"
fi
if [[ -f "${HIVE_BIN}" ]]; then
  install -m 0755 "${HIVE_BIN}" "${STAGE_DEB}/usr/bin/s3-hive"
fi
install -m 0644 "${ROOT_DIR}/desktop/linux/s3-hive.desktop" \
  "${STAGE_DEB}/usr/share/applications/s3-hive.desktop"
install -m 0644 "${ROOT_DIR}/desktop/assets/s3-hive.svg" \
  "${STAGE_DEB}/usr/share/icons/hicolor/scalable/apps/s3-hive.svg"

cat > "${STAGE_DEB}/DEBIAN/control" <<EOF
Package: s3-hive
Version: ${VERSION}
Section: utils
Priority: optional
Architecture: ${ARCH}
Depends: libc6, libfontconfig1, libxkbcommon0, libvulkan1 | libgl1
Maintainer: S3-Hive Contributors <dev@s3-hive.local>
Description: S3-Hive Bio-Distributed Zero-Knowledge Cloud Storage
 Native GPU-accelerated S3-Hive desktop drive and headless S3-compatible
 peer-to-peer storage node with Reed-Solomon erasure coding and iroh QUIC sync.
EOF

DEB_OUT="${DIST_DIR}/s3-hive_${VERSION}_${ARCH}.deb"
if command -v dpkg-deb >/dev/null 2>&1; then
  dpkg-deb --build --root-owner-group "${STAGE_DEB}" "${DEB_OUT}"
  echo "Built Debian package: ${DEB_OUT}"
fi

# 2. Portable tarball (.tar.gz)
install -m 0755 "${DESKTOP_BIN}" "${STAGE_TAR}/s3-fly-desktop"
if [[ -f "${NODE_BIN}" ]]; then
  install -m 0755 "${NODE_BIN}" "${STAGE_TAR}/s3-fly-node"
fi
if [[ -f "${HIVE_BIN}" ]]; then
  install -m 0755 "${HIVE_BIN}" "${STAGE_TAR}/s3-hive"
fi
install -m 0644 "${ROOT_DIR}/desktop/linux/s3-hive.desktop" "${STAGE_TAR}/s3-hive.desktop"
install -m 0644 "${ROOT_DIR}/desktop/assets/s3-hive.svg" "${STAGE_TAR}/s3-hive.svg"
cat > "${STAGE_TAR}/install-local.sh" <<'EOF'
#!/usr/bin/env bash
set -euo pipefail
HERE="$(cd "$(dirname "$0")" && pwd)"
mkdir -p "${HOME}/.local/bin" "${HOME}/.local/share/applications" "${HOME}/.local/share/icons/hicolor/scalable/apps"
install -m 0755 "${HERE}/s3-fly-desktop" "${HOME}/.local/bin/s3-fly-desktop"
if [[ -f "${HERE}/s3-fly-node" ]]; then
  install -m 0755 "${HERE}/s3-fly-node" "${HOME}/.local/bin/s3-fly-node"
fi
if [[ -f "${HERE}/s3-hive" ]]; then
  install -m 0755 "${HERE}/s3-hive" "${HOME}/.local/bin/s3-hive"
fi
sed "s|Exec=/usr/bin/s3-fly-desktop|Exec=${HOME}/.local/bin/s3-fly-desktop|" "${HERE}/s3-hive.desktop" \
  > "${HOME}/.local/share/applications/s3-hive.desktop"
install -m 0644 "${HERE}/s3-hive.svg" "${HOME}/.local/share/icons/hicolor/scalable/apps/s3-hive.svg"
echo "Installed S3-Hive to ~/.local/bin and desktop launcher to ~/.local/share/applications/s3-hive.desktop"
EOF
chmod +x "${STAGE_TAR}/install-local.sh"

TAR_OUT="${DIST_DIR}/s3-hive-linux-${ARCH}.tar.gz"
tar -C "${DIST_DIR}" -czf "${TAR_OUT}" "s3-hive-${VERSION}-linux-${ARCH}"
echo "Built portable Linux archive: ${TAR_OUT}"
ls -lh "${DIST_DIR}"/*.deb "${DIST_DIR}"/*.tar.gz 2>/dev/null || ls -lh "${DIST_DIR}"
