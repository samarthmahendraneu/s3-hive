#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "$0")/.." && pwd)"
cd "${ROOT_DIR}"

ALLOW_DIRTY=0
SKIP_COMPILE_VERIFY=0
SMOKE_BIN_DIR=""

while [[ $# -gt 0 ]]; do
  case "$1" in
    --allow-dirty)
      ALLOW_DIRTY=1
      shift
      ;;
    --skip-compile-verify)
      SKIP_COMPILE_VERIFY=1
      shift
      ;;
    --smoke-binaries)
      if [[ $# -lt 2 ]]; then
        echo "Missing argument for --smoke-binaries" >&2
        exit 1
      fi
      SMOKE_BIN_DIR="$2"
      shift 2
      ;;
    -h|--help)
      cat <<'EOF'
Usage: scripts/verify_packaging.sh [OPTIONS]

Verifies crates.io publish readiness, Homebrew formula validity, and desktop
installer script hygiene cleanly offline.

Options:
  --allow-dirty          Allow uncommitted working-tree changes in cargo package
  --skip-compile-verify  Skip standalone unpacked compilation of s3-fly-core
  --smoke-binaries DIR   Verify s3-hive and s3-fly-node --help in DIR
  -h, --help             Show this help
EOF
      exit 0
      ;;
    *)
      echo "Unknown argument: $1" >&2
      exit 1
      ;;
  esac
done

PUBLISHABLE_CRATES=(
  s3-fly-core
  s3-fly-cortex
  s3-fly-immune
  s3-fly-storage
  s3-fly-sim
  s3-fly-swarm
  s3-fly-server
  s3-hive
)

NON_PUBLISHABLE_CRATES=(
  s3-fly-android
  s3-fly-ios
  s3-fly-desktop
)

echo "==> [1/4] Validating crates.io workspace metadata & dependency graph"
META_JSON="$(cargo metadata --format-version 1 --no-deps --locked)"
WORKSPACE_VERSION="$(
  META_JSON="${META_JSON}" python3 - <<'PY'
import json
import os
import re
import sys
from pathlib import Path

meta = json.loads(os.environ["META_JSON"])
pkgs = {p["name"]: p for p in meta["packages"]}

publishable = [
    "s3-fly-core",
    "s3-fly-cortex",
    "s3-fly-immune",
    "s3-fly-storage",
    "s3-fly-sim",
    "s3-fly-swarm",
    "s3-fly-server",
    "s3-hive",
]
non_publishable = [
    "s3-fly-android",
    "s3-fly-ios",
    "s3-fly-desktop",
]

errors = []
versions = set()
pub_set = set(publishable)

for name in publishable:
    pkg = pkgs.get(name)
    if not pkg:
        errors.append(f"Missing publishable crate in workspace: {name}")
        continue
    versions.add(pkg["version"])
    if pkg.get("publish") == []:
        errors.append(f"{name}: unexpectedly marked publish = false")
    for field in ("description", "license", "repository", "homepage", "readme"):
        val = pkg.get(field)
        if not val or not str(val).strip():
            errors.append(f"{name}: missing required crates.io field '{field}'")
    readme = pkg.get("readme")
    if readme:
        manifest_dir = Path(pkg["manifest_path"]).parent
        readme_path = (manifest_dir / readme).resolve()
        if not readme_path.is_file():
            errors.append(f"{name}: readme path does not exist: {readme_path}")
    keywords = pkg.get("keywords") or []
    if not (1 <= len(keywords) <= 5):
        errors.append(f"{name}: expected 1..=5 keywords, found {len(keywords)}")
    for kw in keywords:
        if len(kw) > 20 or not re.match(r"^[A-Za-z][A-Za-z0-9_-]*$", kw):
            errors.append(f"{name}: invalid crates.io keyword '{kw}'")
    categories = pkg.get("categories") or []
    if not categories:
        errors.append(f"{name}: missing crates.io categories")
    for dep in pkg.get("dependencies", []):
        if dep.get("path") and dep["name"] in pub_set:
            req = (dep.get("req") or "").strip()
            if not req or req == "*":
                errors.append(
                    f"{name}: internal path dependency '{dep['name']}' missing explicit version req"
                )

for name in non_publishable:
    pkg = pkgs.get(name)
    if not pkg:
        errors.append(f"Missing platform crate in workspace: {name}")
        continue
    versions.add(pkg["version"])
    if pkg.get("publish") != []:
        errors.append(f"{name}: platform crate must set publish = false")

if len(versions) != 1:
    errors.append(f"Workspace crate versions diverge: {sorted(versions)}")

if errors:
    for err in errors:
        print(f"ERROR: {err}", file=sys.stderr)
    sys.exit(1)

version = next(iter(versions))
print(version)
PY
)"
echo "    Workspace version: ${WORKSPACE_VERSION} (all 8 publishable + 3 publish=false manifests valid)"

echo "==> [2/4] Packaging all 8 publishable crates offline (manifest & archive check)"
PKG_FLAGS=(--locked --offline --no-verify)
VERIFY_FLAGS=(--locked --offline)
if [[ "${ALLOW_DIRTY}" -eq 1 ]]; then
  PKG_FLAGS+=(--allow-dirty)
  VERIFY_FLAGS+=(--allow-dirty)
fi

CRATE_ARGS=()
for crate in "${PUBLISHABLE_CRATES[@]}"; do
  CRATE_ARGS+=(-p "${crate}")
done

PKG_LOG="$(mktemp)"
trap 'rm -f "${PKG_LOG}"' EXIT
cargo package "${PKG_FLAGS[@]}" "${CRATE_ARGS[@]}" 2>&1 | tee "${PKG_LOG}"
if grep -q "warning: manifest has no" "${PKG_LOG}"; then
  echo "ERROR: cargo package emitted manifest metadata warnings" >&2
  exit 1
fi

if [[ "${SKIP_COMPILE_VERIFY}" -eq 0 ]]; then
  echo "    Compile-verifying standalone leaf archive s3-fly-core..."
  cargo package "${VERIFY_FLAGS[@]}" -p s3-fly-core
fi

echo "==> [3/4] Validating Homebrew formula & render script"
bash -n scripts/render_homebrew_formula.sh
FORMULA_PATH="packaging/homebrew/s3-hive.rb"
if [[ ! -f "${FORMULA_PATH}" ]]; then
  echo "ERROR: Missing ${FORMULA_PATH}" >&2
  exit 1
fi
if grep -q "REPLACE_WITH_" "${FORMULA_PATH}"; then
  echo "ERROR: ${FORMULA_PATH} still contains placeholder text" >&2
  exit 1
fi
if command -v ruby >/dev/null 2>&1; then
  ruby -c "${FORMULA_PATH}"
fi
python3 - "${FORMULA_PATH}" "${WORKSPACE_VERSION}" <<'PY'
import re
import sys
from pathlib import Path

text = Path(sys.argv[1]).read_text(encoding="utf-8")
workspace_version = sys.argv[2]

url_match = re.search(
    r'url\s+"https://github\.com/samarthmahendraneu/s3-hive/archive/refs/tags/(v[^"]+)\.tar\.gz"',
    text,
)
if not url_match:
    print("ERROR: Homebrew formula missing expected GitHub tag tarball URL", file=sys.stderr)
    sys.exit(1)

sha_match = re.search(r'sha256\s+"([0-9a-f]{64})"', text)
if not sha_match:
    print("ERROR: Homebrew formula missing valid 64-char lowercase hex sha256", file=sys.stderr)
    sys.exit(1)

formula_tag = url_match.group(1)
print(f"    Formula OK: tag={formula_tag}, sha256={sha_match.group(1)[:12]}... (workspace={workspace_version})")
PY

echo "==> [4/4] Validating desktop installer scripts"
bash -n desktop/linux/build_linux_packages.sh
bash -n desktop/macos/build_macos_app.sh
EXTRACTED_VER="$(awk -F'"' '/^\[workspace\.package\]/{in_sec=1; next} /^\[/{in_sec=0} in_sec && /^version *=/{print $2; exit}' Cargo.toml)"
if [[ "${EXTRACTED_VER}" != "${WORKSPACE_VERSION}" ]]; then
  echo "ERROR: Installer version extractor got '${EXTRACTED_VER}', expected '${WORKSPACE_VERSION}'" >&2
  exit 1
fi
echo "    Desktop scripts syntax OK and version extractor resolves ${EXTRACTED_VER}"

if [[ -n "${SMOKE_BIN_DIR}" ]]; then
  echo "==> Running binary CLI smoke tests in ${SMOKE_BIN_DIR}"
  "${SMOKE_BIN_DIR}/s3-hive" --help | grep -q "s3-hive"
  "${SMOKE_BIN_DIR}/s3-fly-node" --help | grep -q "s3-fly-node"
  echo "    Binary smoke tests passed (s3-hive, s3-fly-node)"
fi

echo ""
echo "Packaging verification PASSED."
echo "Topological crates.io publish order for v${WORKSPACE_VERSION}:"
for crate in "${PUBLISHABLE_CRATES[@]}"; do
  echo "  cargo publish --locked -p ${crate}"
done
