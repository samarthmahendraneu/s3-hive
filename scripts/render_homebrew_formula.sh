#!/usr/bin/env bash
set -euo pipefail

if [[ $# -lt 1 ]]; then
  echo "Usage: $0 <tag> [sha256] [output_path]" >&2
  exit 1
fi

TAG="$1"
SHA256="${2:-}"
OUT_PATH="${3:-}"
if [[ ! "${TAG}" =~ ^v[0-9]+\.[0-9]+\.[0-9]+([-.][0-9A-Za-z.]+)?$ ]]; then
  echo "Invalid release tag '${TAG}': expected semver tag like v0.1.2" >&2
  exit 1
fi
TARBALL_URL="https://github.com/samarthmahendraneu/s3-hive/archive/refs/tags/${TAG}.tar.gz"

if [[ -z "${SHA256}" ]]; then
  TMP_TAR="$(mktemp)"
  trap 'rm -f "${TMP_TAR}"' EXIT
  curl -fsSL "${TARBALL_URL}" -o "${TMP_TAR}"
  if command -v sha256sum >/dev/null 2>&1; then
    SHA256="$(sha256sum "${TMP_TAR}" | awk '{print $1}')"
  else
    SHA256="$(shasum -a 256 "${TMP_TAR}" | awk '{print $1}')"
  fi
fi

if [[ ! "${SHA256}" =~ ^[0-9a-f]{64}$ ]]; then
  echo "Invalid SHA256 '${SHA256}': expected 64 lowercase hexadecimal characters" >&2
  exit 1
fi

FORMULA="$(cat <<EOF
class S3Hive < Formula
  desc "Self-hosted, peer-to-peer S3-compatible object storage in pure Rust"
  homepage "https://github.com/samarthmahendraneu/s3-hive"
  url "${TARBALL_URL}"
  sha256 "${SHA256}"
  license "MIT"
  head "https://github.com/samarthmahendraneu/s3-hive.git", branch: "main"

  depends_on "rust" => :build

  def install
    system "cargo", "install", "--locked", *std_cargo_args(path: "crates/s3-hive")
  end

  test do
    assert_match "s3-hive", shell_output("#{bin}/s3-hive --help")
  end
end
EOF
)"

if [[ -n "${OUT_PATH}" ]]; then
  mkdir -p "$(dirname "${OUT_PATH}")"
  printf '%s\n' "${FORMULA}" > "${OUT_PATH}"
  echo "Wrote Homebrew formula to ${OUT_PATH} (sha256=${SHA256})"
else
  printf '%s\n' "${FORMULA}"
fi
