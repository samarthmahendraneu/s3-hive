#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "$0")/.." && pwd)"
cd "${ROOT_DIR}"

REQUIRE_ALL=false
for arg in "$@"; do
  case "${arg}" in
    --require-all) REQUIRE_ALL=true ;;
    *)
      echo "Usage: $0 [--require-all]" >&2
      exit 1
      ;;
  esac
done

COMPAT_PORT="${COMPAT_PORT:-19091}"
ACCESS_KEY="${S3_HIVE_ACCESS_KEY:-compat-access-key}"
SECRET_KEY="${S3_HIVE_SECRET_KEY:-compat-secret-key}"
CLUSTER_SECRET="${S3_HIVE_CLUSTER_SECRET:-compat-cluster-secret-01}"
WEB_PASSCODE="${S3_HIVE_WEB_PASSCODE:-compat-passcode-01}"

BIN_PATH="${ROOT_DIR}/target/release/s3-hive"
if [[ ! -x "${BIN_PATH}" ]]; then
  echo "Building release binary s3-hive..."
  cargo build --release --locked -p s3-hive --bin s3-hive
fi

TMP_DIR="$(mktemp -d)"
SERVER_LOG="${TMP_DIR}/s3-hive-compat.log"
SERVER_PID=""

cleanup() {
  if [[ -n "${SERVER_PID}" ]] && kill -0 "${SERVER_PID}" 2>/dev/null; then
    kill "${SERVER_PID}" 2>/dev/null || true
    wait "${SERVER_PID}" 2>/dev/null || true
  fi
  rm -rf "${TMP_DIR}"
}
trap cleanup EXIT

S3_HIVE_ACCESS_KEY="${ACCESS_KEY}" \
S3_HIVE_SECRET_KEY="${SECRET_KEY}" \
S3_HIVE_CLUSTER_SECRET="${CLUSTER_SECRET}" \
S3_HIVE_WEB_PASSCODE="${WEB_PASSCODE}" \
RUST_LOG=warn \
  "${BIN_PATH}" \
  --node-id compat-queen-01 \
  --bind "127.0.0.1:${COMPAT_PORT}" \
  --zone az-compat \
  --data-dir "${TMP_DIR}/data" \
  --virtual-peers 9 \
  --disable-iroh \
  >"${SERVER_LOG}" 2>&1 &
SERVER_PID=$!

for _ in $(seq 1 60); do
  if curl -fsS "http://127.0.0.1:${COMPAT_PORT}/_fly/status" >/dev/null 2>&1; then
    break
  fi
  if ! kill -0 "${SERVER_PID}" 2>/dev/null; then
    echo "s3-hive exited unexpectedly:" >&2
    cat "${SERVER_LOG}" >&2
    exit 1
  fi
  sleep 0.25
done

if ! curl -fsS "http://127.0.0.1:${COMPAT_PORT}/_fly/status" >/dev/null 2>&1; then
  echo "Timed out waiting for s3-hive on 127.0.0.1:${COMPAT_PORT}" >&2
  cat "${SERVER_LOG}" >&2
  exit 1
fi

export AWS_ACCESS_KEY_ID="${ACCESS_KEY}"
export AWS_SECRET_ACCESS_KEY="${SECRET_KEY}"
export AWS_DEFAULT_REGION="us-east-1"
export AWS_REQUEST_CHECKSUM_CALCULATION="when_required"

ENDPOINT="http://127.0.0.1:${COMPAT_PORT}"
RESULTS_FILE="${TMP_DIR}/results.txt"
: > "${RESULTS_FILE}"

record_result() {
  printf '%s|%s|%s\n' "$1" "$2" "$3" >> "${RESULTS_FILE}"
}

sha256_file() {
  if command -v sha256sum >/dev/null 2>&1; then
    sha256sum "$1" | awk '{print $1}'
  else
    shasum -a 256 "$1" | awk '{print $1}'
  fi
}

# 1. AWS CLI v2 compatibility
if command -v aws >/dev/null 2>&1; then
  echo "[1/4] Testing AWS CLI..."
  AWS_WORK="${TMP_DIR}/aws-work"
  mkdir -p "${AWS_WORK}"
  printf 'S3-Hive AWS CLI small object check\n' > "${AWS_WORK}/small.txt"
  dd if=/dev/urandom of="${AWS_WORK}/multi.bin" bs=1048576 count=6 status=none
  SMALL_SHA="$(sha256_file "${AWS_WORK}/small.txt")"
  MULTI_SHA="$(sha256_file "${AWS_WORK}/multi.bin")"

  aws --endpoint-url "${ENDPOINT}" s3 mb s3://compat-aws
  aws --endpoint-url "${ENDPOINT}" s3 ls | grep -q compat-aws
  aws --endpoint-url "${ENDPOINT}" s3 cp "${AWS_WORK}/small.txt" s3://compat-aws/small.txt
  aws --endpoint-url "${ENDPOINT}" s3 cp "${AWS_WORK}/multi.bin" s3://compat-aws/multi.bin
  aws --endpoint-url "${ENDPOINT}" s3api head-object --bucket compat-aws --key multi.bin >/dev/null
  aws --endpoint-url "${ENDPOINT}" s3api get-object --bucket compat-aws --key multi.bin --range bytes=0-1023 "${AWS_WORK}/part.bin" >/dev/null
  [[ "$(wc -c < "${AWS_WORK}/part.bin" | tr -d ' ')" == "1024" ]]
  aws --endpoint-url "${ENDPOINT}" s3 cp s3://compat-aws/small.txt s3://compat-aws/small-copy.txt
  aws --endpoint-url "${ENDPOINT}" s3 cp s3://compat-aws/small-copy.txt "${AWS_WORK}/small-dl.txt"
  aws --endpoint-url "${ENDPOINT}" s3 cp s3://compat-aws/multi.bin "${AWS_WORK}/multi-dl.bin"
  [[ "$(sha256_file "${AWS_WORK}/small-dl.txt")" == "${SMALL_SHA}" ]]
  [[ "$(sha256_file "${AWS_WORK}/multi-dl.bin")" == "${MULTI_SHA}" ]]
  aws --endpoint-url "${ENDPOINT}" s3 rm s3://compat-aws/small.txt
  aws --endpoint-url "${ENDPOINT}" s3 rm s3://compat-aws/small-copy.txt
  aws --endpoint-url "${ENDPOINT}" s3 rm s3://compat-aws/multi.bin
  aws --endpoint-url "${ENDPOINT}" s3 rb s3://compat-aws
  record_result "AWS CLI (aws s3 + s3api)" "PASS" "mb, ls, put, 6 MiB multipart, head, range 206, copy, rm, rb"
else
  if [[ "${REQUIRE_ALL}" == "true" ]]; then
    echo "aws CLI not found and --require-all was specified." >&2
    exit 1
  fi
  record_result "AWS CLI (aws s3 + s3api)" "SKIP" "aws CLI not installed locally (enforced in CI)"
fi

# 2. Rclone compatibility
if command -v rclone >/dev/null 2>&1; then
  echo "[2/4] Testing Rclone..."
  RCLONE_SRC="${TMP_DIR}/rclone-src"
  RCLONE_DST="${TMP_DIR}/rclone-dst"
  mkdir -p "${RCLONE_SRC}/nested" "${RCLONE_DST}"
  dd if=/dev/urandom of="${RCLONE_SRC}/alpha.bin" bs=1024 count=256 status=none
  printf 'nested hive file\n' > "${RCLONE_SRC}/nested/beta.txt"

  export RCLONE_CONFIG_S3HIVE_TYPE=s3
  export RCLONE_CONFIG_S3HIVE_PROVIDER=Other
  export RCLONE_CONFIG_S3HIVE_ENDPOINT="${ENDPOINT}"
  export RCLONE_CONFIG_S3HIVE_ACCESS_KEY_ID="${ACCESS_KEY}"
  export RCLONE_CONFIG_S3HIVE_SECRET_ACCESS_KEY="${SECRET_KEY}"
  export RCLONE_CONFIG_S3HIVE_REGION=us-east-1
  export RCLONE_CONFIG_S3HIVE_FORCE_PATH_STYLE=true

  rclone mkdir s3hive:compat-rclone
  rclone copy "${RCLONE_SRC}" s3hive:compat-rclone
  rclone lsf -R s3hive:compat-rclone | grep -q "nested/beta.txt"
  rclone copy s3hive:compat-rclone "${RCLONE_DST}"
  diff -rq "${RCLONE_SRC}" "${RCLONE_DST}"
  rclone purge s3hive:compat-rclone
  record_result "Rclone S3" "PASS" "mkdir, recursive copy up/down, lsf, diff verification, purge"
else
  if [[ "${REQUIRE_ALL}" == "true" ]]; then
    echo "rclone not found and --require-all was specified." >&2
    exit 1
  fi
  record_result "Rclone S3" "SKIP" "rclone not installed locally (enforced in CI)"
fi

# 3. Restic compatibility
if command -v restic >/dev/null 2>&1; then
  echo "[3/4] Testing Restic..."
  RESTIC_SRC="${TMP_DIR}/restic-src"
  RESTIC_DST="${TMP_DIR}/restic-dst"
  mkdir -p "${RESTIC_SRC}" "${RESTIC_DST}"
  dd if=/dev/urandom of="${RESTIC_SRC}/snapshot.bin" bs=1024 count=512 status=none
  printf 'restic backup verification\n' > "${RESTIC_SRC}/notes.txt"

  if command -v aws >/dev/null 2>&1; then
    aws --endpoint-url "${ENDPOINT}" s3 mb s3://compat-restic
  else
    COMPAT_ENDPOINT="${ENDPOINT}" COMPAT_ACCESS_KEY="${ACCESS_KEY}" COMPAT_SECRET_KEY="${SECRET_KEY}" python3 - <<'PY'
import datetime, hashlib, hmac, os, urllib.request
endpoint = os.environ["COMPAT_ENDPOINT"]
host = endpoint.replace("http://", "")
ak, sk = os.environ["COMPAT_ACCESS_KEY"], os.environ["COMPAT_SECRET_KEY"]
now = datetime.datetime.now(datetime.timezone.utc)
amz, ds = now.strftime("%Y%m%dT%H%M%SZ"), now.strftime("%Y%m%d")
ph = hashlib.sha256(b"").hexdigest()
ch = f"host:{host}\nx-amz-content-sha256:{ph}\nx-amz-date:{amz}\n"
sh = "host;x-amz-content-sha256;x-amz-date"
cr = f"PUT\n/compat-restic\n\n{ch}\n{sh}\n{ph}"
sc = f"{ds}/us-east-1/s3/aws4_request"
sts = f"AWS4-HMAC-SHA256\n{amz}\n{sc}\n{hashlib.sha256(cr.encode()).hexdigest()}"
def hm(k, m): return hmac.new(k, m.encode(), hashlib.sha256).digest()
sig = hmac.new(hm(hm(hm(hm(("AWS4" + sk).encode(), ds), "us-east-1"), "s3"), "aws4_request"), sts.encode(), hashlib.sha256).hexdigest()
req = urllib.request.Request(f"{endpoint}/compat-restic", method="PUT", headers={"Host": host, "x-amz-date": amz, "x-amz-content-sha256": ph, "Authorization": f"AWS4-HMAC-SHA256 Credential={ak}/{sc}, SignedHeaders={sh}, Signature={sig}"})
urllib.request.urlopen(req, timeout=10).read()
PY
  fi

  export RESTIC_REPOSITORY="s3:${ENDPOINT}/compat-restic"
  export RESTIC_PASSWORD="restic-compat-password-01"
  restic init
  restic backup "${RESTIC_SRC}"
  restic snapshots
  restic check --read-data
  restic restore latest --target "${RESTIC_DST}"
  diff -rq "${RESTIC_SRC}" "${RESTIC_DST}${RESTIC_SRC}"
  record_result "Restic S3" "PASS" "init, backup, snapshots, check --read-data, restore byte match"
else
  if [[ "${REQUIRE_ALL}" == "true" ]]; then
    echo "restic not found and --require-all was specified." >&2
    exit 1
  fi
  record_result "Restic S3" "SKIP" "restic not installed locally (enforced in CI)"
fi

# 4. RS(6,4) degraded quorum read check (kill 4 of 10 nodes)
echo "[4/4] Verifying degraded RS(6,4) read after killing 4/10 nodes..."
export COMPAT_ENDPOINT="${ENDPOINT}"
export COMPAT_ACCESS_KEY="${ACCESS_KEY}"
export COMPAT_SECRET_KEY="${SECRET_KEY}"
export COMPAT_WEB_PASSCODE="${WEB_PASSCODE}"
python3 - <<'PY'
import datetime
import hashlib
import hmac
import json
import os
import urllib.request

ENDPOINT = os.environ["COMPAT_ENDPOINT"]
HOST = ENDPOINT.replace("http://", "")
ACCESS_KEY = os.environ["COMPAT_ACCESS_KEY"]
SECRET_KEY = os.environ["COMPAT_SECRET_KEY"]
WEB_PASSCODE = os.environ["COMPAT_WEB_PASSCODE"]


def sign_aws_sigv4(method, canonical_uri, body=b""):
    now = datetime.datetime.now(datetime.timezone.utc)
    amz_date = now.strftime("%Y%m%dT%H%M%SZ")
    date_stamp = now.strftime("%Y%m%d")
    payload_hash = hashlib.sha256(body).hexdigest()
    canonical_headers = f"host:{HOST}\nx-amz-content-sha256:{payload_hash}\nx-amz-date:{amz_date}\n"
    signed_headers = "host;x-amz-content-sha256;x-amz-date"
    canonical_request = f"{method}\n{canonical_uri}\n\n{canonical_headers}\n{signed_headers}\n{payload_hash}"
    scope = f"{date_stamp}/us-east-1/s3/aws4_request"
    string_to_sign = f"AWS4-HMAC-SHA256\n{amz_date}\n{scope}\n{hashlib.sha256(canonical_request.encode()).hexdigest()}"

    def _hmac(key, msg):
        return hmac.new(key, msg.encode("utf-8"), hashlib.sha256).digest()

    k_date = _hmac(("AWS4" + SECRET_KEY).encode("utf-8"), date_stamp)
    k_region = _hmac(k_date, "us-east-1")
    k_service = _hmac(k_region, "s3")
    k_signing = _hmac(k_service, "aws4_request")
    sig = hmac.new(k_signing, string_to_sign.encode("utf-8"), hashlib.sha256).hexdigest()
    return {
        "Host": HOST,
        "x-amz-date": amz_date,
        "x-amz-content-sha256": payload_hash,
        "Authorization": f"AWS4-HMAC-SHA256 Credential={ACCESS_KEY}/{scope}, SignedHeaders={signed_headers}, Signature={sig}",
    }


def req(method, path, body=None, sign_s3=True, token=None):
    hdrs = {}
    if isinstance(body, (dict, list)):
        body = json.dumps(body).encode("utf-8")
        hdrs["Content-Type"] = "application/json"
    if sign_s3:
        hdrs.update(sign_aws_sigv4(method, path, body or b""))
    if token:
        hdrs["X-S3Fly-Token"] = token
    r = urllib.request.Request(f"{ENDPOINT}{path}", data=body, headers=hdrs, method=method)
    with urllib.request.urlopen(r, timeout=20) as resp:
        return resp.status, resp.read()


st, _ = req("PUT", "/compat-chaos")
assert st == 200
payload = os.urandom(1024 * 1024)
expected = hashlib.sha256(payload).hexdigest()
st, _ = req("PUT", "/compat-chaos/probe.bin", body=payload)
assert st == 200

st, login = req("POST", "/_fly/ui/auth/login", body={"passcode": WEB_PASSCODE}, sign_s3=False)
assert st == 200
token = json.loads(login)["token"]
st, nodes_raw = req("GET", "/_fly/nodes", sign_s3=False)
assert st == 200
v_ids = [n["id"] for n in json.loads(nodes_raw) if n.get("is_virtual")][:4]
assert len(v_ids) == 4
for nid in v_ids:
    req("POST", f"/_fly/nodes/{nid}/kill", body={}, sign_s3=False, token=token)
req("POST", "/_fly/cache/clear", body={}, sign_s3=False)
st, got = req("GET", "/compat-chaos/probe.bin")
assert st == 200 and hashlib.sha256(got).hexdigest() == expected
PY
record_result "RS(6,4) Degraded Read (4/10 killed)" "PASS" "Cold-cache S3 GET returned exact SHA-256"

SUMMARY_MD="$(
  cat <<'HEADER'
### S3 Compatibility Matrix

| Client / Check | Status | Coverage |
|---|---|---|
HEADER
  while IFS='|' read -r client status details; do
    printf '| %s | %s | %s |\n' "${client}" "${status}" "${details}"
  done < "${RESULTS_FILE}"
)"

printf '\n%s\n' "${SUMMARY_MD}"
if [[ -n "${GITHUB_STEP_SUMMARY:-}" ]]; then
  printf '%s\n' "${SUMMARY_MD}" >> "${GITHUB_STEP_SUMMARY}"
fi
