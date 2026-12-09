#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "$0")/.." && pwd)"
cd "${ROOT_DIR}"

BENCH_PORT="${BENCH_PORT:-19090}"
BENCH_SMALL_COUNT="${BENCH_SMALL_COUNT:-20}"
BENCH_LARGE_COUNT="${BENCH_LARGE_COUNT:-5}"
ACCESS_KEY="${S3_HIVE_ACCESS_KEY:-bench-access-key}"
SECRET_KEY="${S3_HIVE_SECRET_KEY:-bench-secret-key}"
CLUSTER_SECRET="${S3_HIVE_CLUSTER_SECRET:-bench-cluster-secret-01}"
WEB_PASSCODE="${S3_HIVE_WEB_PASSCODE:-bench-passcode-01}"

BIN_PATH="${ROOT_DIR}/target/release/s3-hive"
if [[ ! -x "${BIN_PATH}" ]]; then
  echo "Building release binary s3-hive..."
  cargo build --release --locked -p s3-hive --bin s3-hive
fi

TMP_DIR="$(mktemp -d)"
SERVER_LOG="${TMP_DIR}/s3-hive-bench.log"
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
  --node-id bench-queen-01 \
  --bind "127.0.0.1:${BENCH_PORT}" \
  --zone az-bench \
  --data-dir "${TMP_DIR}/data" \
  --virtual-peers 9 \
  --disable-iroh \
  >"${SERVER_LOG}" 2>&1 &
SERVER_PID=$!

for _ in $(seq 1 60); do
  if curl -fsS "http://127.0.0.1:${BENCH_PORT}/_fly/status" >/dev/null 2>&1; then
    break
  fi
  if ! kill -0 "${SERVER_PID}" 2>/dev/null; then
    echo "s3-hive exited unexpectedly:" >&2
    cat "${SERVER_LOG}" >&2
    exit 1
  fi
  sleep 0.25
done

if ! curl -fsS "http://127.0.0.1:${BENCH_PORT}/_fly/status" >/dev/null 2>&1; then
  echo "Timed out waiting for s3-hive on 127.0.0.1:${BENCH_PORT}" >&2
  cat "${SERVER_LOG}" >&2
  exit 1
fi

export BENCH_ENDPOINT="http://127.0.0.1:${BENCH_PORT}"
export BENCH_DATA_DIR="${TMP_DIR}/data"
export BENCH_SERVER_PID="${SERVER_PID}"
export BENCH_ACCESS_KEY="${ACCESS_KEY}"
export BENCH_SECRET_KEY="${SECRET_KEY}"
export BENCH_WEB_PASSCODE="${WEB_PASSCODE}"
export BENCH_SMALL_COUNT
export BENCH_LARGE_COUNT

python3 - <<'PY'
import datetime
import glob
import hashlib
import hmac
import json
import math
import os
import platform
import subprocess
import time
import urllib.error
import urllib.request

ENDPOINT = os.environ["BENCH_ENDPOINT"]
HOST = ENDPOINT.replace("http://", "")
DATA_DIR = os.environ["BENCH_DATA_DIR"]
SERVER_PID = int(os.environ["BENCH_SERVER_PID"])
ACCESS_KEY = os.environ["BENCH_ACCESS_KEY"]
SECRET_KEY = os.environ["BENCH_SECRET_KEY"]
WEB_PASSCODE = os.environ["BENCH_WEB_PASSCODE"]
SMALL_COUNT = int(os.environ["BENCH_SMALL_COUNT"])
LARGE_COUNT = int(os.environ["BENCH_LARGE_COUNT"])


def sign_aws_sigv4(method, canonical_uri, body=b"", query=""):
    now = datetime.datetime.now(datetime.timezone.utc)
    amz_date = now.strftime("%Y%m%dT%H%M%SZ")
    date_stamp = now.strftime("%Y%m%d")
    payload_hash = hashlib.sha256(body).hexdigest()
    canonical_headers = f"host:{HOST}\nx-amz-content-sha256:{payload_hash}\nx-amz-date:{amz_date}\n"
    signed_headers = "host;x-amz-content-sha256;x-amz-date"
    canonical_request = f"{method}\n{canonical_uri}\n{query}\n{canonical_headers}\n{signed_headers}\n{payload_hash}"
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


def req(method, path, body=None, headers=None, sign_s3=True, token=None):
    hdrs = dict(headers or {})
    if isinstance(body, (dict, list)):
        body = json.dumps(body).encode("utf-8")
        hdrs.setdefault("Content-Type", "application/json")
    raw_body = body or b""
    if sign_s3:
        hdrs.update(sign_aws_sigv4(method, path, raw_body))
    if token:
        hdrs["X-S3Fly-Token"] = token
    r = urllib.request.Request(f"{ENDPOINT}{path}", data=body, headers=hdrs, method=method)
    try:
        with urllib.request.urlopen(r, timeout=30) as resp:
            return resp.status, resp.read()
    except urllib.error.HTTPError as e:
        return e.code, e.read()


def pct(samples_ms, q):
    if not samples_ms:
        return 0.0
    s = sorted(samples_ms)
    idx = min(len(s) - 1, max(0, math.ceil((q / 100.0) * len(s)) - 1))
    return s[idx]


def rss_mib(pid):
    out = subprocess.check_output(["ps", "-o", "rss=", "-p", str(pid)], text=True).strip()
    kb = int(out)
    return kb / 1024.0


# 1. Create bucket
st, raw = req("PUT", "/bench-chaos")
assert st == 200, f"Create bucket failed: {st} {raw}"

# 2. Benchmark PUT (20 x 256 KiB + 5 x 4 MiB)
objects = []
put_lat_ms = []
total_bytes = 0
t_put_start = time.perf_counter()

for i in range(SMALL_COUNT):
    payload = os.urandom(256 * 1024)
    key = f"/bench-chaos/small-{i:03d}.bin"
    t0 = time.perf_counter()
    st, raw = req("PUT", key, body=payload)
    dt = (time.perf_counter() - t0) * 1000.0
    assert st == 200, f"PUT {key} failed: {st} {raw}"
    put_lat_ms.append(dt)
    total_bytes += len(payload)
    objects.append((key, hashlib.sha256(payload).hexdigest(), len(payload)))

for i in range(LARGE_COUNT):
    payload = os.urandom(4 * 1024 * 1024)
    key = f"/bench-chaos/large-{i:03d}.bin"
    t0 = time.perf_counter()
    st, raw = req("PUT", key, body=payload)
    dt = (time.perf_counter() - t0) * 1000.0
    assert st == 200, f"PUT {key} failed: {st} {raw}"
    put_lat_ms.append(dt)
    total_bytes += len(payload)
    objects.append((key, hashlib.sha256(payload).hexdigest(), len(payload)))

put_wall_s = time.perf_counter() - t_put_start
put_mb_s = (total_bytes / (1024 * 1024)) / put_wall_s

# 3. Clear cache and benchmark cold-cache GETs
st, _ = req("POST", "/_fly/cache/clear", body={}, sign_s3=False)
assert st == 200, f"Clear cache failed: {st}"

get_lat_ms = []
t_get_start = time.perf_counter()
for key, expected_sha, expected_len in objects:
    t0 = time.perf_counter()
    st, body = req("GET", key)
    dt = (time.perf_counter() - t0) * 1000.0
    assert st == 200, f"GET {key} failed: {st}"
    assert len(body) == expected_len, f"Length mismatch on {key}"
    assert hashlib.sha256(body).hexdigest() == expected_sha, f"SHA-256 mismatch on {key}"
    get_lat_ms.append(dt)

get_wall_s = time.perf_counter() - t_get_start
get_mb_s = (total_bytes / (1024 * 1024)) / get_wall_s
mem_mib = rss_mib(SERVER_PID)

# 4. Chaos Phase 1: Kill 4 of 10 nodes on RS(6,4), clear cache, verify 0 bytes lost
st, login_raw = req(
    "POST",
    "/_fly/ui/auth/login",
    body={"passcode": WEB_PASSCODE},
    sign_s3=False,
)
assert st == 200, f"Owner login failed: {st} {login_raw}"
token = json.loads(login_raw)["token"]

existing_shards = {
    p for p in glob.glob(f"{DATA_DIR}/nodes/*/shards/**", recursive=True)
    if os.path.isfile(p)
}
probe_payload = os.urandom(2 * 1024 * 1024)
probe_sha = hashlib.sha256(probe_payload).hexdigest()
probe_key = "/bench-chaos/chaos-probe-2m.bin"
st, raw = req("PUT", probe_key, body=probe_payload)
assert st == 200, f"Probe PUT failed: {st} {raw}"
current_shards = {
    p for p in glob.glob(f"{DATA_DIR}/nodes/*/shards/**", recursive=True)
    if os.path.isfile(p)
}
new_shards = sorted(current_shards - existing_shards)
assert len(new_shards) >= 2, f"Expected shards on at least 2 peer directories, found {new_shards}"

st, nodes_raw = req("GET", "/_fly/nodes", sign_s3=False)
assert st == 200
nodes = json.loads(nodes_raw)
virtual_ids = [n["id"] for n in nodes if n.get("is_virtual")]
killed_ids = virtual_ids[:4]
assert len(killed_ids) == 4, f"Expected at least 4 virtual peers, got {virtual_ids}"

for nid in killed_ids:
    st, kill_raw = req("POST", f"/_fly/nodes/{nid}/kill", body={}, sign_s3=False, token=token)
    assert st == 200, f"Kill {nid} failed: {st} {kill_raw}"

req("POST", "/_fly/cache/clear", body={}, sign_s3=False)
st, recovered_1 = req("GET", probe_key)
assert st == 200, f"GET after killing 4/10 peers failed: {st}"
assert hashlib.sha256(recovered_1).hexdigest() == probe_sha, "Checksum mismatch after 4/10 node kill"

# 5. Chaos Phase 2: Revive peers, upload clean probe, corrupt 2 distinct shards on disk, verify 0 bytes lost + heal
for nid in killed_ids:
    st, rev_raw = req("POST", f"/_fly/nodes/{nid}/revive", body={}, sign_s3=False, token=token)
    assert st == 200, f"Revive {nid} failed: {st} {rev_raw}"

st, heal_raw = req("POST", "/_fly/heal", body={}, sign_s3=False)
assert st == 200, f"Post-revive heal failed: {st} {heal_raw}"

pre_bitrot_shards = {
    p for p in glob.glob(f"{DATA_DIR}/nodes/*/shards/**", recursive=True)
    if os.path.isfile(p)
}
bitrot_payload = os.urandom(2 * 1024 * 1024)
bitrot_sha = hashlib.sha256(bitrot_payload).hexdigest()
bitrot_key = "/bench-chaos/chaos-bitrot-2m.bin"
st, raw = req("PUT", bitrot_key, body=bitrot_payload)
assert st == 200, f"Bitrot probe PUT failed: {st} {raw}"
post_bitrot_shards = {
    p for p in glob.glob(f"{DATA_DIR}/nodes/*/shards/**", recursive=True)
    if os.path.isfile(p)
}
bitrot_shards = sorted(post_bitrot_shards - pre_bitrot_shards)

# Pick 2 shards from 2 distinct peer directories
seen_peers = set()
corrupted_paths = []
for p in bitrot_shards:
    rel = os.path.relpath(p, os.path.join(DATA_DIR, "nodes"))
    peer_dir = rel.split(os.sep)[0]
    if peer_dir not in seen_peers:
        seen_peers.add(peer_dir)
        corrupted_paths.append(p)
    if len(corrupted_paths) == 2:
        break
assert len(corrupted_paths) == 2, f"Expected shards on >=2 peer dirs, got {bitrot_shards}"

original_shard_hashes = {}
for p in corrupted_paths:
    with open(p, "rb") as f:
        data = bytearray(f.read())
    original_shard_hashes[p] = hashlib.sha256(data).hexdigest()
    data[0] ^= 0xFF
    data[len(data) // 2] ^= 0xA5
    with open(p, "wb") as f:
        f.write(data)

req("POST", "/_fly/cache/clear", body={}, sign_s3=False)
st, recovered_2 = req("GET", bitrot_key)
assert st == 200, f"GET after 2-shard disk corruption failed: {st}"
assert hashlib.sha256(recovered_2).hexdigest() == bitrot_sha, "Checksum mismatch after 2-shard corruption"

st, heal_raw = req("POST", "/_fly/heal", body={}, sign_s3=False)
assert st == 200, f"Heal after corruption failed: {st} {heal_raw}"
repaired_count = 0
for p, orig_hash in original_shard_hashes.items():
    basename = os.path.basename(p)
    candidates = [p] + [
        c for c in glob.glob(f"{DATA_DIR}/**/shards/**/{basename}", recursive=True)
        if os.path.isfile(c)
    ]
    healed = False
    for c in candidates:
        with open(c, "rb") as f:
            if hashlib.sha256(f.read()).hexdigest() == orig_hash:
                healed = True
                break
    if healed:
        repaired_count += 1
assert repaired_count == 2, f"Expected both corrupted shards healed (heal={heal_raw.decode()}), repaired {repaired_count}/2"

total_mib = total_bytes / (1024 * 1024)
print("")
print("=== S3-Hive Reproducible Benchmark & Fault-Injection Report ===")
print(f"Host: {platform.system()} {platform.machine()} | Topology: 10-host RS(6,4) swarm (9 virtual peers)")
print(f"Dataset: {SMALL_COUNT} x 256 KiB + {LARGE_COUNT} x 4 MiB ({total_mib:.1f} MiB encrypted AES-256-GCM + RS(6,4))")
print("")
print("| Metric | Result |")
print("|---|---|")
print(f"| PUT Throughput (RS(6,4) + AES-256-GCM) | {put_mb_s:.1f} MiB/s ({put_wall_s:.2f} s) |")
print(f"| PUT Latency (p50 / p95 / p99) | {pct(put_lat_ms, 50):.1f} ms / {pct(put_lat_ms, 95):.1f} ms / {pct(put_lat_ms, 99):.1f} ms |")
print(f"| Cold-Cache GET Throughput | {get_mb_s:.1f} MiB/s ({get_wall_s:.2f} s) |")
print(f"| Cold-Cache GET Latency (p50 / p95 / p99) | {pct(get_lat_ms, 50):.1f} ms / {pct(get_lat_ms, 95):.1f} ms / {pct(get_lat_ms, 99):.1f} ms |")
print(f"| Node Resident Memory (10-host swarm) | {mem_mib:.1f} MiB RSS |")
print("| Chaos: Kill 4 of 10 nodes (max RS(6,4) parity) | PASS: 0 bytes lost (SHA-256 verified) |")
print("| Chaos: Corrupt 2 shards on disk + BLAKE3 heal | PASS: 0 bytes lost, 2/2 shards healed |")
PY
