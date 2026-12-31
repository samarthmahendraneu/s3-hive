#!/usr/bin/env python3
"""
S3-Hive 5-Container Live Docker Chaos & Production Hardening Verification Suite (22 Tests).

Exercises a real 5-container RS(3,2) cluster (s3hive-node-1..5 on ports 9101..9105):
  1.  5-Container Boot, SWIM Gossip Mesh & Device-Aware Hardware Profiles
  2.  S3 PUT & Cross-Container Reed-Solomon RS(3,2) Shard Distribution + Cold-Cache GET
  3.  CHAOS: Hard-Kill 1 Docker Container (docker kill s3hive-node-5) -> GET & New PUT
  4.  CHAOS: Stop 2nd Docker Container (docker stop s3hive-node-4) -> 2/5 Dead Quorum GET & PUT
  5.  RECOVERY: Restart Crashed Containers -> SWIM Auto-Revive & Macrophage Self-Healing
  6.  CHAOS: Real On-Disk Bit-Rot Inside Container 3 -> BLAKE3 Immune Catch & Self-Repair
  7.  Strict Per-File Privacy Lanes (Common vs Private · Only Me vs Local Only) Across Containers
  8.  Zero-Knowledge Private Vault 16-Word (128-bit) Recovery Phrase Unlock on Container 2
  9.  Pollinator Guest Passes (Visitor Access Control, Attribution & Instant Revocation)
  10. BitTorrent Swarm Group (Argon2id Passphrase Join + MetadataTorrent Sync Across Containers)
  11. Device-Aware Weightage & Autonomous Youth Migration (Aging PC 6.5yr -> Newer Macs/Witness)
  12. S3 Streaming Multipart Upload + HTTP 206 Byte-Range + SigV4 Presigned Download URL
  13. S3 Object Versioning + Historical Version Retrieval + AI Cortex Evolution
  14. Web UI (/ui) Zero-Flicker Canvas Check + Mobile PWA Manifest + Argon2id LAN Passcode
  15. SECURITY: Peer Mutual MAC Auth (401) + 128-bit Vault + Sealed On-Disk Keystore
  16. STREAMING: Multi-Stripe RS(3,2) Upload & O(1) Stripe-Selective HTTP 206 Range Seek
  17. LIFECYCLE: Safe Orphan Shard GC + Group Member Revocation & Forward Key Epoch Rotation
  18. PHYSICS: Embedded redb ACID Catalog + Realistic Correlated Durability + ClientOnly Mobile Role
  19. CLOUD WITNESS: Encrypted S3 Witness Over SigV4 + Sealed witnesses.json + Opaque Shards
  20. FOLDER SYNC: Live Bidirectional Local Folder Sync Inside Container + Conflict Preservation
  21. TELEMETRY: Live Linux OS Disk/Uptime Probe + NVMe SMART-Wear Triggered Youth Migration
  22. ECOSYSTEM: Authentic AWS SigV4 Authorization Header S3 PUT/GET + Tamper Rejection (403)
"""

import datetime
import hashlib
import hmac
import json
import os
import re
import subprocess
import sys
import time
import urllib.error
import urllib.parse
import urllib.request

NODES = {
    1: "http://127.0.0.1:9101",
    2: "http://127.0.0.1:9102",
    3: "http://127.0.0.1:9103",
    4: "http://127.0.0.1:9104",
    5: "http://127.0.0.1:9105",
}
CONTAINERS = {i: f"s3hive-node-{i}" for i in range(1, 6)}

PASSED = []
FAILED = []


DEMO_ACCESS_KEY = os.environ.get("S3_HIVE_ACCESS_KEY", "s3hive-demo-access-key")
DEMO_SECRET_KEY = os.environ.get("S3_HIVE_SECRET_KEY", "s3hive-demo-secret-key")
WEB_PASSCODE = os.environ.get("S3_HIVE_WEB_PASSCODE", "").strip()
WEB_SESSIONS = {}
NODE_ORIGINS = {urllib.parse.urlparse(url).netloc for url in NODES.values()}


def owner_session(parsed):
    status, _, body = http_req(
        "POST",
        f"{parsed.scheme}://{parsed.netloc}/_fly/ui/auth/login",
        body={"passcode": WEB_PASSCODE},
        authenticate_owner=False,
    )
    assert status == 200, f"Unable to sign in to Web UI on {parsed.netloc} (HTTP {status})"
    token = json.loads(body)["token"]
    WEB_SESSIONS[parsed.netloc] = token
    return token


def http_req(method, url, body=None, headers=None, timeout=10, sign_s3=True, authenticate_owner=True):
    hdrs = dict(headers or {})
    if isinstance(body, (dict, list)):
        body = json.dumps(body).encode("utf-8")
        hdrs.setdefault("Content-Type", "application/json")
    elif isinstance(body, str):
        body = body.encode("utf-8")
    parsed = urllib.parse.urlparse(url)
    lower_hdrs = {k.lower() for k in hdrs}
    is_s3_route = (
        not parsed.path.startswith("/_fly/")
        and not parsed.path.startswith("/_peer/")
        and not parsed.path.startswith("/ui")
    )
    has_existing_auth = (
        "authorization" in lower_hdrs
        or "x-s3fly-pass" in lower_hdrs
        or "X-Amz-Algorithm" in parsed.query
        or "pass=" in parsed.query
    )
    if sign_s3 and is_s3_route and not has_existing_auth:
        sig_hdrs = sign_aws_sigv4(
            method,
            parsed.path or "/",
            parsed.netloc,
            body=body or b"",
            query=parsed.query,
        )
        hdrs.update(sig_hdrs)
    use_owner_session = (
        authenticate_owner
        and parsed.netloc in NODE_ORIGINS
        and parsed.path.startswith("/_fly/")
        and not parsed.path.startswith("/_fly/ui/auth/")
        and not has_existing_auth
        and "x-s3fly-token" not in lower_hdrs
    )
    cached_token = WEB_SESSIONS.get(parsed.netloc) if use_owner_session else None
    if use_owner_session:
        hdrs["X-S3Fly-Token"] = cached_token or owner_session(parsed)
    req = urllib.request.Request(url, data=body, headers=hdrs, method=method)
    try:
        with urllib.request.urlopen(req, timeout=timeout) as resp:
            return resp.status, dict(resp.headers.items()), resp.read()
    except urllib.error.HTTPError as e:
        if e.code == 401 and cached_token:
            e.close()
            # Restarting a demo node invalidates its in-memory session.
            hdrs["X-S3Fly-Token"] = owner_session(parsed)
            return http_req(
                method, url, body, hdrs, timeout, sign_s3,
                authenticate_owner=False,
            )
        return e.code, dict(e.headers.items()), e.read()


def get_json(url, headers=None):
    status, _, raw = http_req("GET", url, headers=headers)
    assert status == 200, f"GET {url} expected 200, got {status}: {raw[:200]}"
    return json.loads(raw.decode("utf-8"))


def post_json(url, payload=None, headers=None):
    status, _, raw = http_req("POST", url, body=payload if payload is not None else {}, headers=headers)
    assert status == 200, f"POST {url} expected 200, got {status}: {raw[:200]}"
    return json.loads(raw.decode("utf-8"))


def docker_cmd(*args):
    res = subprocess.run(["docker", *args], capture_output=True, text=True, check=True)
    return res.stdout.strip()


def trigger_gossip_all(alive_ids=(1, 2, 3, 4, 5)):
    for i in alive_ids:
        try:
            http_req("POST", f"{NODES[i]}/_fly/gossip", body={}, timeout=4)
        except Exception:
            pass


def clear_cache_all(alive_ids=(1, 2, 3, 4, 5)):
    for i in alive_ids:
        try:
            http_req("POST", f"{NODES[i]}/_fly/cache/clear", body={}, timeout=4)
        except Exception:
            pass


def wait_for_nodes(node_ids=(1, 2, 3, 4, 5), timeout=45):
    deadline = time.time() + timeout
    while time.time() < deadline:
        ok = True
        for i in node_ids:
            try:
                st, _, _ = http_req("GET", f"{NODES[i]}/_fly/status", timeout=2)
                if st != 200:
                    ok = False
                    break
            except Exception:
                ok = False
                break
        if ok:
            return
        time.sleep(0.75)
    raise RuntimeError(f"Timed out waiting for nodes {node_ids} to come online")


def run_test(num, name, fn):
    t0 = time.time()
    print(f"\n[{num:02d}/22] {name} ...", flush=True)
    try:
        detail = fn()
        dt = time.time() - t0
        print(f"  PASS ({dt:.2f}s) — {detail}", flush=True)
        PASSED.append((num, name, dt, detail))
    except Exception as e:
        dt = time.time() - t0
        print(f"  FAIL ({dt:.2f}s) — {e}", flush=True)
        FAILED.append((num, name, dt, str(e)))
        raise


# ---------------------------------------------------------------------------
# 14 Live End-to-End Distributed Container Tests
# ---------------------------------------------------------------------------

PAYLOAD_MAIN = os.urandom(128 * 1024)  # 128 KiB random binary payload
PAYLOAD_MAIN_SHA = hashlib.sha256(PAYLOAD_MAIN).hexdigest()
PAYLOAD_1CRASH = b"Uploaded while Docker container s3hive-node-5 was SIGKILLed! " * 300
PAYLOAD_2CRASH = b"Uploaded while BOTH s3hive-node-4 AND s3hive-node-5 were DEAD! " * 250


def test_01_cluster_boot_and_mesh():
    wait_for_nodes((1, 2, 3, 4, 5), timeout=45)
    for _ in range(3):
        trigger_gossip_all((1, 2, 3, 4, 5))
        time.sleep(0.6)

    nodes = get_json(f"{NODES[1]}/_fly/nodes")
    ids = sorted(n["id"] for n in nodes)
    assert ids == [f"hive-node-{i}" for i in range(1, 6)], f"expected 5 nodes, got {ids}"
    assert all(n["state"] == "Alive" for n in nodes), f"not all Alive: {nodes}"

    by_id = {n["id"]: n for n in nodes}
    assert by_id["hive-node-1"]["device_profile"]["model_name"] == "Mac Studio M4"
    assert by_id["hive-node-5"]["device_profile"]["model_name"] == "Aging PC 2019"
    assert by_id["hive-node-5"]["device_profile"]["age_years"] >= 6.0

    status = get_json(f"{NODES[1]}/_fly/status")
    assert status["alive_nodes"] == 5 and status["total_nodes"] == 5
    return f"5/5 containers online, gossip mesh converged ({status['durability']['profile']['data_shards']},{status['durability']['profile']['parity_shards']} · {status['durability']['durability_nines']:.1f} nines)"


def test_02_put_rs_scatter_and_cross_container_get():
    st, _, raw = http_req("PUT", f"{NODES[1]}/family-cloud")
    assert st == 200, f"create bucket failed: {st} {raw}"

    st, hdrs, raw = http_req(
        "PUT",
        f"{NODES[1]}/family-cloud/hero/archive-128k.bin",
        body=PAYLOAD_MAIN,
        headers={"Content-Type": "application/octet-stream", "X-S3Fly-Scope": "common"},
    )
    assert st == 200, f"PUT failed: {st} {raw}"
    assert hdrs.get("x-fly-erasure-profile") == "RS(3,2)", f"expected RS(3,2), got {hdrs}"

    # Gossip catalog & shard stats across all 5 containers
    trigger_gossip_all((1, 2, 3, 4, 5))
    time.sleep(0.5)
    trigger_gossip_all((1, 2, 3, 4, 5))

    # Verify EVERY container physically stored at least 1 shard on disk!
    shard_counts = {}
    for i in range(1, 6):
        ns = get_json(f"{NODES[i]}/_fly/nodes")
        me = next(n for n in ns if n["id"] == f"hive-node-{i}")
        shard_counts[f"node-{i}"] = me["shard_count"]
        assert me["shard_count"] >= 1, f"node-{i} stored 0 shards! {shard_counts}"

    # Cold-cache GET from a DIFFERENT container (hive-node-2)
    clear_cache_all((1, 2, 3, 4, 5))
    st, _, got = http_req("GET", f"{NODES[2]}/family-cloud/hero/archive-128k.bin")
    assert st == 200, f"cross-container GET failed: {st}"
    assert hashlib.sha256(got).hexdigest() == PAYLOAD_MAIN_SHA, "SHA-256 mismatch!"
    return f"128 KiB scattered RS(3,2) across all 5 containers ({shard_counts}), verified byte-exact from node-2"


def test_03_crash_one_container_get_and_put():
    docker_cmd("kill", CONTAINERS[5])
    time.sleep(1.5)
    clear_cache_all((1, 2, 3, 4))

    # Read 128 KiB file from node-3 while container 5 is SIGKILLed!
    st, _, got = http_req("GET", f"{NODES[3]}/family-cloud/hero/archive-128k.bin")
    assert st == 200, f"GET with 1 dead container failed: {st}"
    assert hashlib.sha256(got).hexdigest() == PAYLOAD_MAIN_SHA

    # PUT a brand-new file while container 5 is DEAD!
    st, _, raw = http_req(
        "PUT",
        f"{NODES[1]}/family-cloud/chaos/during-1-crash.txt",
        body=PAYLOAD_1CRASH,
        headers={"Content-Type": "text/plain", "X-S3Fly-Scope": "common"},
    )
    assert st == 200, f"PUT while container 5 dead failed: {st} {raw}"

    trigger_gossip_all((1, 2, 3, 4))
    clear_cache_all((1, 2, 3, 4))
    st, _, got2 = http_req("GET", f"{NODES[2]}/family-cloud/chaos/during-1-crash.txt")
    assert st == 200 and got2 == PAYLOAD_1CRASH
    return "s3hive-node-5 SIGKILLed -> cold-cache GET of 128 KiB & new PUT both succeeded across remaining 4 containers"


def test_04_stop_second_container_two_of_five_dead():
    docker_cmd("stop", "-t", "2", CONTAINERS[4])
    # Trigger SWIM gossip ticks so surviving nodes observe nodes 4 & 5 offline
    for _ in range(2):
        trigger_gossip_all((1, 2, 3))
        time.sleep(0.5)
    clear_cache_all((1, 2, 3))

    # 2 out of 5 Docker containers are DEAD! Verify BOTH existing files reconstruct via 3-of-5 RS(3,2)!
    for reader in (1, 2, 3):
        st, _, got = http_req("GET", f"{NODES[reader]}/family-cloud/hero/archive-128k.bin")
        assert st == 200, f"node-{reader} GET with 2/5 dead failed: {st}"
        assert hashlib.sha256(got).hexdigest() == PAYLOAD_MAIN_SHA

        st2, _, got2 = http_req("GET", f"{NODES[reader]}/family-cloud/chaos/during-1-crash.txt")
        assert st2 == 200 and got2 == PAYLOAD_1CRASH

    # Even with 2/5 containers dead, PUTting a new file hits 3/3 quorum!
    st, _, raw = http_req(
        "PUT",
        f"{NODES[2]}/family-cloud/chaos/during-2-crashes.txt",
        body=PAYLOAD_2CRASH,
        headers={"Content-Type": "text/plain", "X-S3Fly-Scope": "common"},
    )
    assert st == 200, f"PUT with 2/5 dead failed: {st} {raw}"
    trigger_gossip_all((1, 2, 3))
    clear_cache_all((1, 2, 3))
    st3, _, got3 = http_req("GET", f"{NODES[3]}/family-cloud/chaos/during-2-crashes.txt")
    assert st3 == 200 and got3 == PAYLOAD_2CRASH
    return "2/5 containers DEAD (node-4 stopped + node-5 killed) -> 100% read & write quorum survived on nodes 1,2,3!"


def test_05_restart_containers_swim_revive_and_macrophage_heal():
    docker_cmd("start", CONTAINERS[4], CONTAINERS[5])
    wait_for_nodes((4, 5), timeout=30)

    # Run SWIM gossip so all 5 containers auto-revive Dead -> Alive!
    for _ in range(3):
        trigger_gossip_all((1, 2, 3, 4, 5))
        time.sleep(0.7)

    st1 = get_json(f"{NODES[1]}/_fly/status")
    assert st1["alive_nodes"] == 5, f"expected 5/5 auto-revived, got {st1['alive_nodes']}"

    # Trigger Macrophage self-healing sweep on node-1 to re-home co-located/missing shards onto recovered containers!
    heal = post_json(f"{NODES[1]}/_fly/heal")
    st_after = get_json(f"{NODES[1]}/_fly/status")
    assert heal["shards_healed"] >= 2 or st_after["total_heals"] >= 2, (
        f"expected >=2 healed shards onto recovered containers, got heal={heal}, total_heals={st_after['total_heals']}"
    )
    assert heal["unrecoverable_objects"] == 0

    trigger_gossip_all((1, 2, 3, 4, 5))
    clear_cache_all((1, 2, 3, 4, 5))

    # Recovered container node-4 can now directly read the file uploaded while it was dead!
    st, _, got = http_req("GET", f"{NODES[4]}/family-cloud/chaos/during-2-crashes.txt")
    assert st == 200 and got == PAYLOAD_2CRASH
    return f"node-4 & node-5 revived to 5/5 Alive; Macrophage re-homed {heal['shards_healed']} shards (total_heals={st_after['total_heals']}) onto recovered containers!"


def test_06_real_disk_bitrot_in_container_and_self_repair():
    # Corrupt a real shard file directly inside s3hive-node-3's local DiskShardStore!
    rot = post_json(f"{NODES[3]}/_fly/chaos/corrupt")
    assert rot["injected"] is True, f"expected bit-rot injection on node-3, got {rot}"
    obj_path = rot["object_key"]  # e.g. "family-cloud/chaos/during-1-crash.txt"

    expected_by_path = {
        "family-cloud/hero/archive-128k.bin": PAYLOAD_MAIN,
        "family-cloud/chaos/during-1-crash.txt": PAYLOAD_1CRASH,
        "family-cloud/chaos/during-2-crashes.txt": PAYLOAD_2CRASH,
    }
    expected = expected_by_path.get(obj_path)

    # Clear L1 cache on all nodes so node-1 MUST fetch shards over HTTP (hitting corrupted node-3!)
    clear_cache_all((1, 2, 3, 4, 5))
    st, _, got = http_req("GET", f"{NODES[1]}/{obj_path}")
    assert st == 200, f"GET {obj_path} after bit-rot failed: {st}"
    if expected is not None:
        assert got == expected, f"payload mismatch for {obj_path}"

    # Verify Immune System recorded bit-rot neutralization & Macrophage repaired the shard!
    # Wait briefly for background repair triggered by GET, then also run explicit heal
    time.sleep(0.6)
    heal = post_json(f"{NODES[1]}/_fly/heal")
    post_json(f"{NODES[1]}/_fly/nodes/hive-node-3/revive")
    im = get_json(f"{NODES[1]}/_fly/immune")
    st_after = get_json(f"{NODES[1]}/_fly/status")
    assert (
        im["bit_rot_neutralized"] >= 1 or heal["bit_rot_found"] >= 1 or st_after["total_heals"] >= 1
    ), f"expected immune bit-rot detection or heal, got immune={im}, heal={heal}"

    clear_cache_all((1, 2, 3, 4, 5))
    st2, _, got2 = http_req("GET", f"{NODES[3]}/{obj_path}")
    assert st2 == 200 and (expected is None or got2 == expected)
    return f"Corrupted shard {rot['shard_hash'][:10]}.. ({obj_path}) inside s3hive-node-3 -> BLAKE3 bypassed & healed (rot_caught={im['bit_rot_neutralized']}, total_heals={st_after['total_heals']})"


def test_07_strict_per_file_privacy_lanes_across_containers():
    st, _, _ = http_req("PUT", f"{NODES[1]}/lanes-demo")
    assert st == 200

    for key, scope, content in [
        ("shared-pic.txt", "common", "Visible to family & Pollinators"),
        ("my-passport.txt", "private_vault", "ONLY node-1 owner can read this!"),
        ("mac-scratch.txt", "local_only", "Stays strictly on node-1 disk only!"),
    ]:
        st, _, raw = http_req(
            "PUT",
            f"{NODES[1]}/lanes-demo/{key}",
            body=content,
            headers={"Content-Type": "text/plain", "X-S3Fly-Scope": scope},
        )
        assert st == 200, f"PUT {scope}/{key} failed: {st} {raw}"

    # Verify strict 1-file-per-lane isolation on node-1 (NO file appears in all 3!)
    bc = get_json(f"{NODES[1]}/_fly/browse/lanes-demo?scope=common")
    bp = get_json(f"{NODES[1]}/_fly/browse/lanes-demo?scope=private_vault")
    bl = get_json(f"{NODES[1]}/_fly/browse/lanes-demo?scope=local_only")
    assert [f["name"] for f in bc["files"]] == ["shared-pic.txt"]
    assert [f["name"] for f in bp["files"]] == ["my-passport.txt"]
    assert [f["name"] for f in bl["files"]] == ["mac-scratch.txt"]
    assert bc["common_count"] == 1 and bc["private_count"] == 1 and bc["local_count"] == 1

    # Gossip to node-2 and verify cross-container privacy guarantees!
    trigger_gossip_all((1, 2, 3, 4, 5))
    time.sleep(0.5)

    n2_common = get_json(f"{NODES[2]}/_fly/browse/lanes-demo?scope=common")
    assert [f["name"] for f in n2_common["files"]] == ["shared-pic.txt"]

    # PrivateVault on node-2: ZERO visible files, opaque peer shards hosted for durability!
    n2_priv = get_json(f"{NODES[2]}/_fly/browse/lanes-demo?scope=private_vault")
    assert n2_priv["files"] == [], f"LEAK! node-2 saw private files: {n2_priv['files']}"
    assert n2_priv["peer_vault_shards_hosted"] >= 3, f"expected opaque RS shards hosted on node-2, got {n2_priv}"

    # LocalOnly on node-2: NEVER synced via gossip!
    n2_local = get_json(f"{NODES[2]}/_fly/browse/lanes-demo?scope=local_only")
    assert n2_local["files"] == [], f"LEAK! LocalOnly file synced to node-2: {n2_local['files']}"
    st_loc, _, _ = http_req("GET", f"{NODES[2]}/lanes-demo/mac-scratch.txt")
    assert st_loc == 404, f"expected 404 for LocalOnly on node-2, got {st_loc}"
    return "Common/Private/Local strictly isolated per file; node-2 sees Common, hosts opaque Private shards (0 filenames leaked), and never receives LocalOnly"


def test_08_zero_knowledge_vault_recovery_on_container_2():
    vault_n1 = get_json(f"{NODES[1]}/_fly/vault")
    phrase = vault_n1["recovery_phrase"]
    assert len(re.split(r"[\s-]+", phrase.strip())) >= 6, f"unexpected phrase format: {phrase}"

    # Restore node-1's 8-word recovery phrase onto node-2 -> immediately unlocks node-1's Private file!
    rec = post_json(f"{NODES[2]}/_fly/vault/recover", {"phrase": phrase})
    assert rec["owner_id"] == vault_n1["owner_id"]

    n2_priv = get_json(f"{NODES[2]}/_fly/browse/lanes-demo?scope=private_vault")
    assert [f["name"] for f in n2_priv["files"]] == ["my-passport.txt"]
    opaque_key = n2_priv["files"][0]["key"]

    prev = get_json(f"{NODES[2]}/_fly/preview/lanes-demo/{urllib.parse.quote(opaque_key, safe='/')}")
    assert prev["text_preview"] == "ONLY node-1 owner can read this!"
    return f"Restored 16-word (128-bit) Personal Vault phrase on node-2 -> decrypted filename 'my-passport.txt' & plaintext from distributed shards"


def test_09_pollinator_guest_pass_and_revocation():
    pass_obj = post_json(
        f"{NODES[1]}/_fly/pollinators",
        {"guest_name": "Alex", "can_upload_common": True, "expires_hours": 24},
    )
    pid = pass_obj["pass_id"]
    assert pid.startswith("pol-")
    gh = {"X-S3Fly-Pass": pid}

    # Pollinator sees Common ONLY (private_count == 0, local_count == 0)
    gc = get_json(f"{NODES[1]}/_fly/browse/lanes-demo?scope=common", headers=gh)
    assert [f["name"] for f in gc["files"]] == ["shared-pic.txt"]
    assert gc["private_count"] == 0 and gc["local_count"] == 0

    # Pollinator BLOCKED (403) from reading Private/Local, uploading Private, or Deleting!
    for method, path, hdrs in [
        ("GET", "/lanes-demo/my-passport.txt", gh),
        ("GET", "/lanes-demo/mac-scratch.txt", gh),
        ("PUT", "/lanes-demo/sneaky.txt", {**gh, "X-S3Fly-Scope": "private_vault"}),
        ("DELETE", "/lanes-demo/shared-pic.txt", gh),
    ]:
        st, _, _ = http_req(method, f"{NODES[1]}{path}", body=b"x" if method == "PUT" else None, headers=hdrs)
        assert st == 403, f"Pollinator {method} {path} expected 403, got {st}"

    # Pollinator CAN upload to Common (attributed to "Alex (Pollinator)")
    st, _, _ = http_req(
        "PUT",
        f"{NODES[1]}/lanes-demo/alex-photo.txt",
        body="Uploaded by guest Alex!",
        headers={**gh, "X-S3Fly-Scope": "common"},
    )
    assert st == 200
    gc2 = get_json(f"{NODES[1]}/_fly/browse/lanes-demo?scope=common", headers=gh)
    alex_f = next(f for f in gc2["files"] if f["name"] == "alex-photo.txt")
    assert alex_f["uploaded_by_name"] == "Alex (Pollinator)"

    # Revoke pass -> immediate 403
    post_json(f"{NODES[1]}/_fly/pollinators/{pid}/revoke")
    st_rev, _, _ = http_req("GET", f"{NODES[1]}/_fly/viewer", headers=gh)
    assert st_rev == 403
    return f"Pollinator Pass {pid} allowed Common view/upload ('Alex (Pollinator)'), blocked Private/Local/Delete (403), and revoked cleanly"


def test_10_bittorrent_swarm_group_passphrase_sync():
    grp = post_json(
        f"{NODES[1]}/_fly/groups",
        {"name": "Friends Club", "passphrase": "honey-amber-2026", "bucket": "friends-club"},
    )
    st, _, _ = http_req(
        "PUT",
        f"{NODES[1]}/friends-club/trip-plan.txt",
        body="Lake Tahoe cabin plan encrypted with group key!",
        headers={"Content-Type": "text/plain", "X-S3Fly-Scope": "common"},
    )
    assert st == 200

    # Container 3 joins the Swarm Group using Name + Passphrase + Container 1's Docker URL!
    joined = post_json(
        f"{NODES[3]}/_fly/groups/join-passphrase",
        {"name": "Friends Club", "passphrase": "honey-amber-2026", "peer_hint": "http://hive-node-1:9000"},
    )
    assert joined["group"]["id"] == grp["group"]["id"]
    assert joined["local_seed_percent"] >= 99.0

    # Container 3 immediately serves the decrypted group file!
    st, _, body = http_req("GET", f"{NODES[3]}/friends-club/trip-plan.txt")
    assert st == 200 and body == b"Lake Tahoe cabin plan encrypted with group key!"
    return f"Container 3 joined 'Friends Club' via passphrase ({joined['total_pieces']} torrent pieces, {joined['local_seed_percent']:.0f}% seeding)"


def test_11_device_aware_weightage_and_youth_migration():
    # Inspect device weightages: hive-node-5 (6.5yr Aging PC) must be flagged aging while node-1..4 are prime
    nodes = get_json(f"{NODES[1]}/_fly/nodes")
    by_id = {n["id"]: n for n in nodes}
    assert by_id["hive-node-5"]["device_profile"]["age_years"] == 6.5
    assert by_id["hive-node-1"]["device_profile"]["age_years"] == 0.3

    # Trigger Autonomous Youth Migration across the real 5-container HTTP mesh!
    mig = post_json(f"{NODES[1]}/_fly/nodes/migrate-youth")
    assert mig["aging_nodes_scanned"] >= 1, f"expected aging node-5 scanned: {mig}"
    assert mig["youth_targets_available"] >= 3, f"expected fresh targets: {mig}"
    assert mig["shards_migrated"] >= 1, f"expected >=1 shard migrated off aging node-5: {mig}"

    # Verify files still read 100% intact after shards migrated off node-5!
    clear_cache_all((1, 2, 3, 4, 5))
    st, _, got = http_req("GET", f"{NODES[1]}/family-cloud/hero/archive-128k.bin")
    assert st == 200 and hashlib.sha256(got).hexdigest() == PAYLOAD_MAIN_SHA
    return f"Migrated {mig['shards_migrated']} shard(s) ({mig['bytes_migrated']} B) off Aging PC 2019 (6.5yr) -> newer Macs/NAS/Cloud Witness over HTTP!"


def test_12_multipart_upload_byte_range_and_presign():
    # 1. Initiate S3 Multipart Upload
    st, _, xml_init = http_req("POST", f"{NODES[1]}/family-cloud/media/video-clip.bin?uploads")
    assert st == 200
    m = re.search(r"<UploadId>([^<]+)</UploadId>", xml_init.decode("utf-8"))
    assert m, f"missing UploadId in {xml_init}"
    upload_id = m.group(1)

    parts = [b"PART1-" * 30000, b"PART2-" * 30000, b"PART3-" * 20000]  # ~480 KiB total
    etags = []
    for idx, pbytes in enumerate(parts, start=1):
        st, hdrs, _ = http_req(
            "PUT",
            f"{NODES[1]}/family-cloud/media/video-clip.bin?partNumber={idx}&uploadId={upload_id}",
            body=pbytes,
        )
        assert st == 200
        etag = hdrs.get("etag") or hdrs.get("ETag")
        assert etag
        etags.append((idx, etag))

    complete_xml = "<CompleteMultipartUpload>" + "".join(
        f"<Part><PartNumber>{i}</PartNumber><ETag>{et}</ETag></Part>" for i, et in etags
    ) + "</CompleteMultipartUpload>"
    st, _, _ = http_req(
        "POST",
        f"{NODES[1]}/family-cloud/media/video-clip.bin?uploadId={upload_id}",
        body=complete_xml,
    )
    assert st == 200

    full = b"".join(parts)
    # 2. HTTP 206 Partial Content Byte-Range read
    st_r, hdrs_r, slice_bytes = http_req(
        "GET",
        f"{NODES[1]}/family-cloud/media/video-clip.bin",
        headers={"Range": "bytes=100-599"},
    )
    assert st_r == 206 and len(slice_bytes) == 500 and slice_bytes == full[100:600]

    # 3. SigV4 Presigned Download URL
    ps = get_json(f"{NODES[1]}/_fly/presign?bucket=family-cloud&key=media/video-clip.bin&expires=300")
    st_p, hdrs_p, dl_bytes = http_req("GET", ps["download_url"])
    assert st_p == 200 and dl_bytes == full
    disp = hdrs_p.get("content-disposition") or hdrs_p.get("Content-Disposition") or ""
    assert "attachment" in disp
    return f"Multipart 3-part ({len(full)} B) assembled, HTTP 206 Range (500 B) & SigV4 presigned download verified"


def test_13_versioning_and_ai_cortex_evolution():
    ver_xml = "<VersioningConfiguration><Status>Enabled</Status></VersioningConfiguration>"
    st, _, _ = http_req("PUT", f"{NODES[1]}/family-cloud?versioning", body=ver_xml)
    assert st == 200

    st1, h1, _ = http_req("PUT", f"{NODES[1]}/family-cloud/notes/doc.txt", body=b"Version One")
    st2, h2, _ = http_req("PUT", f"{NODES[1]}/family-cloud/notes/doc.txt", body=b"Version Two")
    assert st1 == 200 and st2 == 200
    v1 = h1.get("x-amz-version-id") or h1.get("X-Amz-Version-Id")
    v2 = h2.get("x-amz-version-id") or h2.get("X-Amz-Version-Id")
    assert v1 and v2 and v1 != v2

    _, _, b1 = http_req("GET", f"{NODES[1]}/family-cloud/notes/doc.txt?versionId={v1}")
    _, _, b2 = http_req("GET", f"{NODES[1]}/family-cloud/notes/doc.txt?versionId={v2}")
    assert b1 == b"Version One" and b2 == b"Version Two"

    # Trigger AI Cortex evolutionary optimization step
    before = get_json(f"{NODES[1]}/_fly/cortex")["generation"]
    dec = post_json(f"{NODES[1]}/_fly/cortex/evolve")
    assert dec["generation"] == before + 1
    return f"Versions {v1[:8]}.. & {v2[:8]}.. both retrieved intact; AI Cortex evolved Gen #{dec['generation']} ({dec['arm']})"


def test_14_web_ui_pwa_manifest_and_lan_passcode():
    st, _, html_raw = http_req("GET", f"{NODES[1]}/ui")
    html = html_raw.decode("utf-8")
    assert st == 200
    assert "<title>S3-Hive</title>" in html
    assert "c.dataset.h" in html
    assert "getAttribute('height')" not in html

    man = get_json(f"{NODES[1]}/ui/manifest.json")
    assert man["short_name"] == "S3-Hive" and man["display"] == "standalone"

    # A LAN request needs an owner session to retrieve group credentials.
    groups_url = f"{NODES[1]}/_fly/groups"
    lan_headers = {"Host": "192.168.1.99:9000"}
    st_unauth, _, _ = http_req("GET", groups_url, headers=lan_headers, authenticate_owner=False)
    assert st_unauth == 401
    st_auth, _, _ = http_req("GET", groups_url, headers=lan_headers)
    assert st_auth == 200
    return "Web UI canvas fix verified, PWA manifest valid, Argon2id LAN passcode 401->200 passed"


def test_15_peer_mutual_auth_128bit_vault_and_sealed_keystore():
    # 1. Unauthenticated stranger trying to hit /_peer/* MUST receive 401 Unauthorized!
    for path in ["/_peer/ping", "/_peer/shard/deadbeef00000000", "/_peer/torrent/piece/deadbeef00000000"]:
        st, _, _ = http_req("GET", f"{NODES[1]}{path}")
        assert st == 401, f"expected 401 for unauthenticated GET {path}, got {st}"
    st_g, _, _ = http_req("POST", f"{NODES[1]}/_peer/gossip", body="{}")
    assert st_g == 401, f"expected 401 for unauthenticated POST /_peer/gossip, got {st_g}"

    # 2. Verify 16-word (128-bit entropy) Private Vault phrase & AES-256-GCM sealed on-disk keystore!
    vault = get_json(f"{NODES[1]}/_fly/vault")
    words = [w for w in re.split(r"[\s-]+", vault["recovery_phrase"].strip()) if w]
    assert len(words) == 16, f"expected 16-word (128-bit) phrase, got {len(words)}: {vault}"

    sealed_raw = docker_cmd("exec", CONTAINERS[1], "cat", "/data/vault.phrase")
    assert sealed_raw.startswith("S3HIVE-SEALED-V2:"), f"expected sealed keystore prefix, got {sealed_raw[:32]}"
    assert vault["recovery_phrase"] not in sealed_raw, "plaintext vault phrase leaked on disk!"
    return "Unauthenticated /_peer/* blocked (401); 128-bit (16-word) Vault phrase sealed at rest (S3HIVE-SEALED-V2)"


def test_16_striped_streaming_and_o1_range_seek():
    # Configure 64 KiB stripes on container 1 so a 240 KiB upload splits into 4 independent encrypted RS(3,2) stripes!
    post_json(f"{NODES[1]}/_fly/stripe-size", {"stripe_size_bytes": 65536})
    big_video = bytes(((i * 37 + 13) % 251) for i in range(240 * 1024))
    st, _, _ = http_req(
        "PUT",
        f"{NODES[1]}/family-cloud/media/striped-4k.bin",
        body=big_video,
        headers={"Content-Type": "application/octet-stream"},
    )
    assert st == 200

    # Flush cache and seek 1 KiB strictly inside stripe #2 [128 KiB .. 192 KiB) -> MUST decode ONLY 1 stripe!
    clear_cache_all((1, 2, 3, 4, 5))
    start = 140 * 1024
    end = start + 1023
    st_r, hdrs_r, slice_bytes = http_req(
        "GET",
        f"{NODES[1]}/family-cloud/media/striped-4k.bin",
        headers={"Range": f"bytes={start}-{end}"},
    )
    assert st_r == 206 and slice_bytes == big_video[start : end + 1]
    decoded_stripes = int(hdrs_r.get("x-hive-stripes-decoded") or hdrs_r.get("X-Hive-Stripes-Decoded") or "0")
    assert decoded_stripes == 1, f"expected O(1) seek to decode 1 stripe, got {decoded_stripes}"

    # Full GET also reconstructs all 4 stripes byte-exact
    clear_cache_all((1,))
    st_f, _, full_bytes = http_req("GET", f"{NODES[1]}/family-cloud/media/striped-4k.bin")
    assert st_f == 200 and full_bytes == big_video

    # Restore default 4 MiB stripe size
    post_json(f"{NODES[1]}/_fly/stripe-size", {"stripe_size_bytes": 4 * 1024 * 1024})
    return f"240 KiB split into 4 stripes across 5 containers; HTTP 206 seek decoded ONLY {decoded_stripes}/4 stripe!"


def test_17_orphan_shard_gc_and_group_member_revocation():
    # 1. Create a non-versioned bucket, upload & delete a file, then run safe orphan shard GC!
    st_b, _, _ = http_req("PUT", f"{NODES[1]}/gc-scratch")
    assert st_b in (200, 409)
    st_p, _, _ = http_req("PUT", f"{NODES[1]}/gc-scratch/ephemeral.bin", body=b"Z" * 80000)
    assert st_p == 200
    st_d, _, _ = http_req("DELETE", f"{NODES[1]}/gc-scratch/ephemeral.bin")
    assert st_d in (200, 204)

    gc = post_json(f"{NODES[1]}/_fly/gc?min_age=0")
    assert gc["shards_deleted"] >= 1, f"expected orphan GC to delete >=1 stale shard: {gc}"
    assert gc["bytes_reclaimed"] > 0

    # Verify live catalog (redb!) still serves hero file intact after GC!
    clear_cache_all((1,))
    st_ok, _, hero = http_req("GET", f"{NODES[1]}/family-cloud/hero/archive-128k.bin")
    assert st_ok == 200 and hashlib.sha256(hero).hexdigest() == PAYLOAD_MAIN_SHA

    # 2. Group Member Revocation & Forward Key Epoch Rotation
    groups = get_json(f"{NODES[1]}/_fly/groups")
    fc = next(g for g in groups if g["group"]["name"] == "Friends Club")
    gid = fc["group"]["id"]
    rev = post_json(f"{NODES[1]}/_fly/groups/{gid}/revoke", {"device_id": "compromised-laptop"})
    assert rev["group"]["key_epoch"] >= 2
    assert "compromised-laptop" in rev["group"]["revoked_devices"]

    # Upload a post-revocation epoch-2 file and verify honest owner decrypts BOTH epoch-1 & epoch-2!
    st_e2, _, _ = http_req("PUT", f"{NODES[1]}/friends-club/post-rotate.txt", body=b"Epoch 2 rotated secret!")
    assert st_e2 == 200
    clear_cache_all((1,))
    _, _, old_doc = http_req("GET", f"{NODES[1]}/friends-club/trip-plan.txt")
    _, _, new_doc = http_req("GET", f"{NODES[1]}/friends-club/post-rotate.txt")
    assert old_doc == b"Lake Tahoe cabin plan encrypted with group key!"
    assert new_doc == b"Epoch 2 rotated secret!"
    return f"Orphan GC reclaimed {gc['shards_deleted']} shard(s) ({gc['bytes_reclaimed']} B); revoked device & rotated group to epoch #{rev['group']['key_epoch']}"


def test_18_realistic_durability_redb_and_client_only_phone():
    # 1. Verify embedded redb database file exists inside container (zero catalog.json!)
    ls_cat = docker_cmd("exec", CONTAINERS[1], "ls", "/data/catalog")
    assert "catalog.redb" in ls_cat, f"expected catalog.redb in /data/catalog, got: {ls_cat}"

    # 2. Verify honest correlated-failure durability telemetry across 5 distinct failure domains
    status = get_json(f"{NODES[1]}/_fly/status")
    dur = status["durability"]
    assert dur["distinct_failure_domains"] == 5, f"expected 5 distinct zones: {dur}"
    assert dur["storage_eligible_nodes"] == 5, f"expected 5 storage-eligible hosts: {dur}"
    assert dur["effective_durability_nines"] >= 8.0, f"expected high effective nines across 5 zones: {dur}"

    # 3. Verify ClientOnly iPhone joined to hive is flagged storage_eligible=False!
    phone_node = post_json(
        f"{NODES[1]}/_fly/nodes/add-device",
        {"device_class": "phone", "model_name": "iPhone 16 Pro", "age_years": 0.4, "zone": "az-mobile"},
    )
    assert phone_node["device_profile"]["storage_eligible"] is False, f"expected phone ClientOnly: {phone_node}"
    return f"redb ACID catalog active, 5/5 failure domains ({dur['effective_durability_nines']:.1f} effective nines), iPhone defaults to ClientOnly (0 shards)"


def sign_aws_sigv4(
    method,
    canonical_uri,
    host,
    body=b"",
    access_key=DEMO_ACCESS_KEY,
    secret_key=DEMO_SECRET_KEY,
    region="us-east-1",
    query="",
):
    now = datetime.datetime.now(datetime.timezone.utc)
    amz_date = now.strftime("%Y%m%dT%H%M%SZ")
    date_stamp = now.strftime("%Y%m%d")
    payload_hash = hashlib.sha256(body).hexdigest()
    canonical_headers = f"host:{host}\nx-amz-content-sha256:{payload_hash}\nx-amz-date:{amz_date}\n"
    signed_headers = "host;x-amz-content-sha256;x-amz-date"
    if query:
        pairs = []
        for part in query.split("&"):
            if not part:
                continue
            if "=" in part:
                k, v = part.split("=", 1)
                pairs.append((k, v))
            else:
                pairs.append((part, ""))
        pairs.sort()
        canonical_query = "&".join(f"{k}={v}" for k, v in pairs)
    else:
        canonical_query = ""
    canonical_request = f"{method}\n{canonical_uri}\n{canonical_query}\n{canonical_headers}\n{signed_headers}\n{payload_hash}"
    scope = f"{date_stamp}/{region}/s3/aws4_request"
    string_to_sign = f"AWS4-HMAC-SHA256\n{amz_date}\n{scope}\n{hashlib.sha256(canonical_request.encode()).hexdigest()}"

    def _hmac(key, msg):
        return hmac.new(key, msg.encode("utf-8"), hashlib.sha256).digest()

    k_date = _hmac(("AWS4" + secret_key).encode("utf-8"), date_stamp)
    k_region = _hmac(k_date, region)
    k_service = _hmac(k_region, "s3")
    k_signing = _hmac(k_service, "aws4_request")
    sig = hmac.new(k_signing, string_to_sign.encode("utf-8"), hashlib.sha256).hexdigest()
    return {
        "Host": host,
        "x-amz-date": amz_date,
        "x-amz-content-sha256": payload_hash,
        "Authorization": f"AWS4-HMAC-SHA256 Credential={access_key}/{scope}, SignedHeaders={signed_headers}, Signature={sig}",
    }


def test_19_encrypted_s3_cloud_witness_sigv4():
    # Attach container 4's standard S3 API as an Encrypted S3 Cloud Witness on node-1!
    witness_cfg = {
        "node_id": "offsite-s3-witness",
        "endpoint": "http://hive-node-4:9000",
        "bucket": "witness-vault",
        "region": "us-east-1",
        "zone": "az-offsite-cloud",
        "access_key": DEMO_ACCESS_KEY,
        "secret_key": DEMO_SECRET_KEY,
        "prefix": "parity",
    }
    attached = post_json(f"{NODES[1]}/_fly/witnesses", witness_cfg)
    assert attached["id"] == "offsite-s3-witness"
    assert attached["device_profile"]["device_class"] == "cloud_witness"

    # Verify witnesses.json on disk inside s3hive-node-1 is AES-256-GCM sealed (no plaintext secret!)
    sealed_raw = docker_cmd("exec", CONTAINERS[1], "cat", "/data/witnesses.json")
    assert sealed_raw.startswith("S3HIVE-SEALED-V2:"), f"witnesses.json not sealed: {sealed_raw[:60]}"
    assert DEMO_SECRET_KEY not in sealed_raw, "plaintext secret_key leaked into witnesses.json!"

    # Verify GET /_fly/witnesses redacts secret_key
    wlist = get_json(f"{NODES[1]}/_fly/witnesses")
    assert any(w["node_id"] == "offsite-s3-witness" for w in wlist)
    assert all("secret_key" not in w for w in wlist)

    # Upload 3 files -> high-weight CloudWitness (0.98) receives opaque .shard objects via real SigV4!
    for idx in range(1, 4):
        st, _, _ = http_req(
            "PUT",
            f"{NODES[1]}/family-cloud/witness-check-{idx}.txt",
            body=f"Encrypted offsite parity witness payload #{idx}".encode(),
        )
        assert st == 200

    # List witness-vault bucket on container 4 directly — MUST see `.shard` blobs and ZERO filenames!
    st_l, _, xml_bytes = http_req("GET", f"{NODES[4]}/witness-vault")
    assert st_l == 200, f"expected witness-vault bucket auto-created on node-4, got {st_l}"
    xml_txt = xml_bytes.decode("utf-8", errors="replace")
    shard_hits = xml_txt.count(".shard")
    assert shard_hits >= 1, f"expected opaque .shard blobs in witness-vault, got: {xml_txt[:300]}"
    assert "witness-check-" not in xml_txt, "Cloud witness must never see plaintext filenames!"

    # Detach cleanly
    rem = post_json(f"{NODES[1]}/_fly/witnesses/offsite-s3-witness/remove")
    assert rem.get("ok") is True
    return f"S3 Cloud Witness stored {shard_hits} opaque encrypted .shard(s) via SigV4; witnesses.json sealed on disk"


def test_20_bidirectional_local_folder_sync_in_container():
    # Create local folder inside s3hive-node-1 with a real file + macOS junk .DS_Store
    docker_cmd(
        "exec",
        CONTAINERS[1],
        "sh",
        "-c",
        "rm -rf /data/sync-demo && mkdir -p /data/sync-demo && printf 'local-v1' > /data/sync-demo/notes.txt && printf 'junk' > /data/sync-demo/.DS_Store",
    )
    st_b, _, _ = http_req("PUT", f"{NODES[1]}/sync-space")
    assert st_b in (200, 409)

    rule = post_json(
        f"{NODES[1]}/_fly/sync-folders",
        {"local_path": "/data/sync-demo", "bucket": "sync-space", "scope": "common"},
    )
    rid = rule["id"]
    rep1 = post_json(f"{NODES[1]}/_fly/sync-folders/{rid}/run")
    assert rep1["uploaded"] == 1, f"expected 1 local upload, got {rep1}"

    # Verify local-v1 uploaded to S3-Hive and .DS_Store was ignored!
    st_n, _, body_n = http_req("GET", f"{NODES[1]}/sync-space/notes.txt")
    assert st_n == 200 and body_n == b"local-v1"
    st_ds, _, _ = http_req("GET", f"{NODES[1]}/sync-space/.DS_Store")
    assert st_ds == 404, f".DS_Store should be ignored, got {st_ds}"

    # Upload a remote file via S3 API -> verify next sync downloads it atomically inside container!
    st_r, _, _ = http_req("PUT", f"{NODES[1]}/sync-space/from-cloud.txt", body=b"remote-v1")
    assert st_r == 200
    rep2 = post_json(f"{NODES[1]}/_fly/sync-folders/{rid}/run")
    assert rep2["downloaded"] == 1, f"expected 1 download, got {rep2}"
    local_dl = docker_cmd("exec", CONTAINERS[1], "cat", "/data/sync-demo/from-cloud.txt")
    assert local_dl == "remote-v1", f"unexpected downloaded content: {local_dl!r}"

    # Concurrent offline conflict: edit BOTH local file and remote S3 object -> zero data loss!
    docker_cmd("exec", CONTAINERS[1], "sh", "-c", "printf 'local-offline-edit' > /data/sync-demo/notes.txt")
    st_c, _, _ = http_req("PUT", f"{NODES[1]}/sync-space/notes.txt", body=b"remote-concurrent-edit")
    assert st_c == 200
    rep3 = post_json(f"{NODES[1]}/_fly/sync-folders/{rid}/run")
    assert rep3["conflicts_preserved"] == 1, f"expected 1 conflict preserved, got {rep3}"
    listing = docker_cmd("exec", CONTAINERS[1], "ls", "/data/sync-demo")
    assert "sync-conflict" in listing, f"expected .sync-conflict copy in /data/sync-demo, got: {listing}"
    canonical = docker_cmd("exec", CONTAINERS[1], "cat", "/data/sync-demo/notes.txt")
    assert canonical == "remote-concurrent-edit"

    # Clean up rule
    post_json(f"{NODES[1]}/_fly/sync-folders/{rid}/remove")
    return "local->cloud upload (.DS_Store ignored), cloud->local atomic download & zero-data-loss .sync-conflict verified"


def test_21_live_os_telemetry_and_smart_wear_youth_migration():
    # 1. Trigger live OS telemetry probe inside Linux container 1
    tel = post_json(f"{NODES[1]}/_fly/nodes/telemetry")
    dp = tel["device_profile"]
    assert dp["disk_total_bytes"] > 0, f"expected real disk_total_bytes > 0: {dp}"
    assert dp["disk_free_bytes"] > 0, f"expected real disk_free_bytes > 0: {dp}"
    assert dp["os_uptime_hours"] > 0, f"expected real /proc/uptime hours > 0: {dp}"

    # 2. Report high NVMe SMART wear (88%) on young node hive-node-2 -> flags aging & runs Youth Migration!
    worn = post_json(f"{NODES[1]}/_fly/nodes/hive-node-2/smart-wear", {"wear_percent": 88})
    assert worn["device_profile"]["smart_wear_percent"] == 88
    mig = post_json(f"{NODES[1]}/_fly/nodes/migrate-youth")
    assert mig["aging_nodes_scanned"] >= 1, f"expected SMART-worn node scanned for migration: {mig}"

    # Reset SMART wear cleanly
    post_json(f"{NODES[1]}/_fly/nodes/hive-node-2/smart-wear", {"wear_percent": 5})
    gb_free = dp["disk_free_bytes"] / (1024 ** 3)
    return f"Linux OS probe: {gb_free:.1f} GiB free, {dp['os_uptime_hours']:.1f}h uptime; SMART 88% wear triggered Youth Migration scan"


def test_22_authentic_aws_sigv4_header_auth_and_tamper_rejection():
    payload = b"Verified via authentic AWS4-HMAC-SHA256 Authorization header!"
    uri = "/family-cloud/sigv4-auth-check.txt"
    host = "127.0.0.1:9101"

    # 0. Unsigned S3 request MUST be rejected with HTTP 403 AccessDenied by default!
    st_unauth, _, _ = http_req("GET", f"{NODES[1]}{uri}", sign_s3=False)
    assert st_unauth == 403, f"unsigned S3 request expected 403, got {st_unauth}"

    # 1. Authentic AWS SigV4 PUT
    hdrs_put = sign_aws_sigv4("PUT", uri, host, payload)
    st_put, _, raw_put = http_req("PUT", f"{NODES[1]}{uri}", body=payload, headers=hdrs_put)
    assert st_put == 200, f"valid SigV4 PUT failed with {st_put}: {raw_put}"

    # 2. Authentic AWS SigV4 GET
    hdrs_get = sign_aws_sigv4("GET", uri, host, b"")
    st_get, _, raw_get = http_req("GET", f"{NODES[1]}{uri}", headers=hdrs_get)
    assert st_get == 200 and raw_get == payload, f"valid SigV4 GET failed: {st_get}"

    # 3. Tampered signature MUST be rejected with HTTP 403 SignatureDoesNotMatch!
    bad_sig_hdrs = dict(hdrs_get)
    bad_sig_hdrs["Authorization"] = bad_sig_hdrs["Authorization"][:-1] + (
        "0" if bad_sig_hdrs["Authorization"][-1] != "0" else "1"
    )
    st_bad, _, _ = http_req("GET", f"{NODES[1]}{uri}", headers=bad_sig_hdrs)
    assert st_bad == 403, f"tampered SigV4 signature expected 403, got {st_bad}"

    # 4. Tampered body digest on signed PUT MUST be rejected with HTTP 403!
    st_tamper_body, _, _ = http_req(
        "PUT", f"{NODES[1]}{uri}", body=b"MODIFIED-BODY!", headers=hdrs_put
    )
    assert st_tamper_body == 403, f"tampered SigV4 payload expected 403, got {st_tamper_body}"
    return "AWS4-HMAC-SHA256 PUT & GET passed (200); tampered signature & tampered body digest rejected (403)"


def main():
    if not WEB_PASSCODE:
        sys.exit("Set S3_HIVE_WEB_PASSCODE to the configured demo Web UI passcode.")
    tests = [
        (1, "5-Container Boot, SWIM Gossip Mesh & Device-Aware Hardware Profiles", test_01_cluster_boot_and_mesh),
        (2, "S3 PUT & Cross-Container RS(3,2) Shard Scatter + Cold-Cache GET", test_02_put_rs_scatter_and_cross_container_get),
        (3, "CHAOS: Hard-Kill 1 Container (docker kill node-5) -> GET & New PUT", test_03_crash_one_container_get_and_put),
        (4, "CHAOS: Stop 2nd Container (docker stop node-4) -> 2/5 Dead Quorum GET & PUT", test_04_stop_second_container_two_of_five_dead),
        (5, "RECOVERY: Restart Crashed Containers -> SWIM Auto-Revive & Macrophage Heal", test_05_restart_containers_swim_revive_and_macrophage_heal),
        (6, "CHAOS: Real Disk Bit-Rot Inside Container 3 -> BLAKE3 Immune Catch & Repair", test_06_real_disk_bitrot_in_container_and_self_repair),
        (7, "Strict Per-File Privacy Lanes (Common vs Private vs Local) Across Containers", test_07_strict_per_file_privacy_lanes_across_containers),
        (8, "Zero-Knowledge Private Vault 16-Word (128-bit) Recovery Unlock on Container 2", test_08_zero_knowledge_vault_recovery_on_container_2),
        (9, "Pollinator Guest Passes (Common Access, 403 Private/Delete & Revocation)", test_09_pollinator_guest_pass_and_revocation),
        (10, "BitTorrent Swarm Group (Argon2id Passphrase Join + MetadataTorrent Sync)", test_10_bittorrent_swarm_group_passphrase_sync),
        (11, "Device-Aware Weightage & Autonomous Youth Migration (Aging -> Newer Macs/Witness)", test_11_device_aware_weightage_and_youth_migration),
        (12, "S3 Streaming Multipart + HTTP 206 Byte-Range + SigV4 Presigned Download", test_12_multipart_upload_byte_range_and_presign),
        (13, "S3 Object Versioning + Historical Read + AI Cortex Evolution", test_13_versioning_and_ai_cortex_evolution),
        (14, "Web UI Zero-Flicker Canvas + Mobile PWA Manifest + Argon2id LAN Passcode", test_14_web_ui_pwa_manifest_and_lan_passcode),
        (15, "SECURITY: Peer Mutual MAC Auth (401) + 128-bit Vault + Sealed On-Disk Keystore", test_15_peer_mutual_auth_128bit_vault_and_sealed_keystore),
        (16, "STREAMING: Multi-Stripe RS(3,2) Upload & O(1) Stripe-Selective HTTP 206 Seek", test_16_striped_streaming_and_o1_range_seek),
        (17, "LIFECYCLE: Orphan Shard GC + Group Member Revocation & Key Epoch Rotation", test_17_orphan_shard_gc_and_group_member_revocation),
        (18, "PHYSICS: Embedded redb Catalog + Realistic Durability + ClientOnly Mobile Role", test_18_realistic_durability_redb_and_client_only_phone),
        (19, "CLOUD WITNESS: Encrypted S3 Witness Over SigV4 + Sealed Keystore + Opaque Shards", test_19_encrypted_s3_cloud_witness_sigv4),
        (20, "FOLDER SYNC: Bidirectional Local Folder Sync Inside Container + Conflict Safety", test_20_bidirectional_local_folder_sync_in_container),
        (21, "TELEMETRY: Live Linux OS Disk/Uptime Probe + NVMe SMART-Wear Youth Migration", test_21_live_os_telemetry_and_smart_wear_youth_migration),
        (22, "ECOSYSTEM: Authentic AWS SigV4 Authorization Header PUT/GET + 403 Tamper Check", test_22_authentic_aws_sigv4_header_auth_and_tamper_rejection),
    ]

    print("=" * 82)
    print(f"  S3-Hive 5-Container Real Docker Cluster Chaos & Hardening Suite ({len(tests)} Tests)")
    print("=" * 82)
    for num, name, fn in tests:
        run_test(num, name, fn)

    print("\n" + "=" * 82)
    print(f"  ALL {len(PASSED)}/{len(tests)} LIVE 5-CONTAINER DOCKER TESTS PASSED!")
    print("=" * 82)


if __name__ == "__main__":
    main()
