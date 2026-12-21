//! Pure-Rust Embedded iOS Core (`s3-fly-ios`) exposing a panic-safe C ABI (`S3HiveCore.xcframework`)
//! for the native SwiftUI iPhone & iPad app (`ios/S3HiveApp`).
//!
//! Architecture (same "shared native Rust core + native Apple UI" philosophy used by modern
//! high-performance mobile apps):
//! - Runs a lightweight embedded multi-thread Tokio runtime + full `HiveOrganism` directly inside
//!   the iOS app sandbox (`Library/Application Support/S3Hive`).
//! - Uses 100% of the exact same Rust encryption (`AES-256-GCM`), 16-word `Argon2id` Zero-Knowledge
//!   Private Vault, `LRC(6,2,2)`, FastCDC vault-scoped deduplication, WORM snapshots, Shamir
//!   threshold recovery, and `iroh` QUIC peer mesh as macOS & Linux nodes.
//! - Honors real iOS power & lifecycle rules: responds to `UIDevice.batteryState` and foreground
//!   notifications via `s3hive_update_mobile_power(...)`, promoting the iPhone to an opportunistic
//!   `StorageRole::Mobile` storage peer while charging or foreground-active and smoothly flipping
//!   to `StorageRole::Dormant` when unplugged/locked without triggering rebuild storms.

use bytes::Bytes;
use s3_fly_core::crypto::SigV4Credentials;
use s3_fly_core::durability::{
    simulate_erasure_availability, ErasureSimulationRequest, SimulatedPeerInput,
};
use s3_fly_core::{DeviceClass, DeviceProfile, StorageRole, StorageVisibility, VersioningState};
use s3_fly_swarm::HiveOrganism;
use serde::Serialize;
use std::collections::BTreeMap;
use std::ffi::{CStr, CString};
use std::os::raw::{c_char, c_int};
use std::path::PathBuf;
use std::ptr;
use std::sync::Arc;
use tokio::runtime::Runtime;

/// Opaque handle owned by Swift (`OpaquePointer`) and freed cleanly via `s3hive_shutdown`.
pub struct S3HiveHandle {
    rt: Runtime,
    hive: Arc<HiveOrganism>,
}

#[derive(Serialize)]
struct FfiEnvelope<T: Serialize> {
    ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    data: Option<T>,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<String>,
}

fn to_c_json<T: Serialize>(res: std::result::Result<T, String>) -> *mut c_char {
    let payload = match res {
        Ok(data) => serde_json::to_string(&FfiEnvelope {
            ok: true,
            data: Some(data),
            error: None,
        }),
        Err(err) => serde_json::to_string(&FfiEnvelope::<serde_json::Value> {
            ok: false,
            data: None,
            error: Some(err),
        }),
    }
    .unwrap_or_else(|_| r#"{"ok":false,"error":"serialization error"}"#.to_string());

    CString::new(payload)
        .unwrap_or_else(|_| CString::new(r#"{"ok":false,"error":"interior nul byte"}"#).unwrap())
        .into_raw()
}

unsafe fn read_c_str(ptr: *const c_char) -> Option<String> {
    if ptr.is_null() {
        return None;
    }
    CStr::from_ptr(ptr).to_str().ok().map(|s| s.to_string())
}

/// Boot the embedded Rust S3-Hive engine inside the iOS sandbox directory (`data_dir`).
///
/// Registers this iPhone as a `DeviceClass::Phone` peer initialized in `StorageRole::Mobile`
/// (opportunistic charging storage) with an initial local starter bucket `"my-hive"`.
/// Returns an opaque handle (or `NULL` on fatal init failure).
///
/// # Safety
/// - `data_dir`, `node_id`, and `cluster_secret` must each be either null or a valid,
///   NUL-terminated C string readable for the duration of this call.
/// - Non-null returned handles must eventually be released via [`s3hive_shutdown`].
#[no_mangle]
pub unsafe extern "C" fn s3hive_boot(
    data_dir: *const c_char,
    node_id: *const c_char,
    cluster_secret: *const c_char,
    storage_quota_mb: u64,
) -> *mut S3HiveHandle {
    let result = std::panic::catch_unwind(|| {
        let dir = read_c_str(data_dir).unwrap_or_else(|| "/tmp/s3hive-ios".into());
        let id = read_c_str(node_id).unwrap_or_else(|| "iphone-peer-01".into());
        let secret = read_c_str(cluster_secret).unwrap_or_else(|| "s3-hive-personal-swarm".into());

        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .ok()?;

        // Boot with 0 virtual peers on real iOS hardware (true single-device mobile peer)
        let hive = HiveOrganism::boot(
            PathBuf::from(dir),
            id.clone(),
            "127.0.0.1:0",
            "ios-mobile",
            0,
            &secret,
            SigV4Credentials::default(),
        )
        .ok()?;

        // Configure authentic Phone hardware profile + opportunistic Mobile role + quota
        let mut phone_prof = DeviceProfile::preset(DeviceClass::Phone, "iPhone (Native Rust)", 0.5);
        phone_prof.set_storage_role(StorageRole::Mobile);
        phone_prof.update_mobile_state(false, true, Some(80));
        let _ = hive.set_node_storage_role(&id, StorageRole::Mobile, Some(false), Some(true), Some(80));
        hive.set_local_quota_bytes(storage_quota_mb.saturating_mul(1024 * 1024));

        // Start global NAT-traversing iroh QUIC P2P (works on 5G+ cellular & Wi-Fi!)
        // Bound startup to 5s so offline/airplane-mode boot never blocks UI launch.
        let hive_p2p = Arc::clone(&hive);
        rt.block_on(async move {
            let _ = tokio::time::timeout(
                std::time::Duration::from_secs(5),
                hive_p2p.start_iroh_p2p(),
            )
            .await;
        });

        // Start background BEP-14 LAN multicast, Mainline DHT rendezvous, & BitTorrent PEX sync!
        let hive_bg = Arc::clone(&hive);
        rt.block_on(async move {
            let _ = hive_bg.spawn_background_loops();
        });

        // Seed ONE clean empty space `my-hive` (0 fake peers, 0 dummy files)
        if hive.list_buckets().is_empty() {
            let _ = hive.create_bucket_with_visibility(
                "my-hive",
                StorageVisibility::Common,
                None,
            );
            let _ = hive.set_bucket_versioning("my-hive", VersioningState::Enabled);
        }

        Some(Box::into_raw(Box::new(S3HiveHandle { rt, hive })))
    });

    match result {
        Ok(Some(ptr)) => ptr,
        _ => ptr::null_mut(),
    }
}

/// Gracefully shut down the embedded Tokio runtime and free the handle.
///
/// # Safety
/// - `handle` must be null or a live pointer previously returned by [`s3hive_boot`] that has not
///   already been freed, and no other thread may access `handle` concurrently or afterward.
#[no_mangle]
pub unsafe extern "C" fn s3hive_shutdown(handle: *mut S3HiveHandle) {
    if !handle.is_null() {
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            drop(Box::from_raw(handle));
        }));
    }
}

/// Free a UTF-8 JSON string returned by any `s3hive_*` FFI call.
///
/// # Safety
/// - `ptr` must be null or a pointer previously returned by an `s3hive_*` function that returns
///   `*mut c_char`, and must not be freed more than once.
#[no_mangle]
pub unsafe extern "C" fn s3hive_free_string(ptr: *mut c_char) {
    if !ptr.is_null() {
        drop(CString::from_raw(ptr));
    }
}

/// Free a raw byte buffer returned by `s3hive_get_object`.
///
/// # Safety
/// - `ptr` and `len` must match the non-null pointer and length produced by [`s3hive_get_object`],
///   or `ptr` must be null / `len == 0`, and the buffer must not be freed more than once.
#[no_mangle]
pub unsafe extern "C" fn s3hive_free_bytes(ptr: *mut u8, len: usize) {
    if !ptr.is_null() && len > 0 {
        let slice = std::ptr::slice_from_raw_parts_mut(ptr, len);
        drop(Box::from_raw(slice));
    }
}

/// Push real iOS `UIDevice.batteryState` & app foreground state straight into S3-Hive v3!
/// Automatically transitions between `StorageRole::Mobile` (charging/active) and `Dormant` (unplugged/locked).
///
/// # Safety
/// - `handle` must be null or a valid live pointer from [`s3hive_boot`].
/// - Caller must free the returned JSON string via [`s3hive_free_string`].
#[no_mangle]
pub unsafe extern "C" fn s3hive_update_mobile_power(
    handle: *mut S3HiveHandle,
    is_charging: c_int,
    app_active: c_int,
    battery_percent: u8,
) -> *mut c_char {
    let Some(h) = handle.as_ref() else {
        return to_c_json::<()>(Err("null handle".into()));
    };
    let chg = is_charging != 0;
    let act = app_active != 0;
    let next_role = if chg || act {
        StorageRole::Mobile
    } else {
        StorageRole::Dormant
    };
    let res = h
        .hive
        .set_node_storage_role(
            &h.hive.local_node_id,
            next_role,
            Some(chg),
            Some(act),
            Some(battery_percent.min(100)),
        )
        .map_err(|e| e.to_string());
    to_c_json(res)
}

/// Manually switch iPhone storage role (`"mobile"`, `"client_only"`, `"dormant"`, `"edge_cache"`).
///
/// # Safety
/// - `handle` must be null or a valid live pointer from [`s3hive_boot`].
/// - `role_str` must be null or a valid NUL-terminated C string.
/// - Caller must free the returned JSON string via [`s3hive_free_string`].
#[no_mangle]
pub unsafe extern "C" fn s3hive_set_storage_role(
    handle: *mut S3HiveHandle,
    role_str: *const c_char,
    quota_mb: u64,
) -> *mut c_char {
    let Some(h) = handle.as_ref() else {
        return to_c_json::<()>(Err("null handle".into()));
    };
    let raw = read_c_str(role_str).unwrap_or_else(|| "mobile".into());
    let Some(role) = StorageRole::from_str_loose(&raw) else {
        return to_c_json::<()>(Err(format!("unknown storage role '{raw}'")));
    };
    if quota_mb > 0 {
        h.hive
            .set_local_quota_bytes(quota_mb.saturating_mul(1024 * 1024));
    }
    let res = h
        .hive
        .set_node_storage_role(&h.hive.local_node_id, role, None, None, None)
        .map_err(|e| e.to_string());
    to_c_json(res)
}

/// Return full live S3-Hive status + v3 optimizer + mobile peer metrics + nodes + buckets as JSON.
///
/// # Safety
/// - `handle` must be null or a valid live pointer from [`s3hive_boot`].
/// - Caller must free the returned JSON string via [`s3hive_free_string`].
#[no_mangle]
pub unsafe extern "C" fn s3hive_get_status_json(handle: *mut S3HiveHandle) -> *mut c_char {
    let Some(h) = handle.as_ref() else {
        return to_c_json::<()>(Err("null handle".into()));
    };
    let status = h.hive.organism_status();
    let v3 = h.hive.v3_status();
    let nodes = h.hive.list_nodes();
    let buckets = h.hive.list_buckets();
    let groups: Vec<serde_json::Value> = h
        .hive
        .list_groups()
        .into_iter()
        .map(|ov| {
            let online_cnt = ov.group.devices.values().filter(|d| d.online).count();
            let total_cnt = ov.group.devices.len();
            let mut devs: Vec<_> = ov.group.devices.values().collect();
            devs.sort_by(|a, b| {
                b.is_local
                    .cmp(&a.is_local)
                    .then_with(|| b.online.cmp(&a.online))
                    .then_with(|| a.device_name.cmp(&b.device_name))
            });
            let devices: Vec<serde_json::Value> = devs
                .into_iter()
                .map(|d| {
                    serde_json::json!({
                        "device_id": d.device_id,
                        "device_name": d.device_name,
                        "is_local": d.is_local,
                        "online": d.online,
                        "last_seen": d.last_seen.to_rfc3339(),
                        "transport": d.transport,
                        "owner_vault_id": d.owner_vault_id,
                        "owner_name": d.owner_name,
                    })
                })
                .collect();
            serde_json::json!({
                "id": ov.group.id,
                "name": ov.group.name,
                "online_devices": online_cnt,
                "total_devices": total_cnt,
                "buckets": ov.group.buckets,
                "magnet_uri": ov.magnet_uri,
                "qr_uri": ov.qr_uri,
                "storage": ov.storage,
                "devices": devices,
            })
        })
        .collect();
    let vault = h.hive.vault_info();
    let local_node = nodes.iter().find(|n| n.id == h.hive.local_node_id).cloned();
    let active_syncs = h.hive.active_sync_progress();

    to_c_json(Ok(serde_json::json!({
        "local_node_id": h.hive.local_node_id,
        "iroh_node_id": h.hive.iroh_node_id(),
        "p2p_online": h.hive.iroh_node_id().is_some(),
        "local_node": local_node,
        "status": status,
        "v3": v3,
        "nodes": nodes,
        "buckets": buckets,
        "groups": groups,
        "vault_owner_id": vault.owner_id,
        "user_display_name": vault.display_name,
        "device_label": vault.device_label,
        "active_syncs": active_syncs,
    })))
}

/// Create a new bucket/space (`visibility`: `"common"`, `"private_vault"`, or `"local_only"`).
///
/// # Safety
/// - `handle` must be null or a valid live pointer from [`s3hive_boot`].
/// - `name` and `visibility` must each be null or a valid NUL-terminated C string.
/// - Caller must free the returned JSON string via [`s3hive_free_string`].
#[no_mangle]
pub unsafe extern "C" fn s3hive_create_bucket(
    handle: *mut S3HiveHandle,
    name: *const c_char,
    visibility: *const c_char,
) -> *mut c_char {
    let Some(h) = handle.as_ref() else {
        return to_c_json::<()>(Err("null handle".into()));
    };
    let Some(bname) = read_c_str(name) else {
        return to_c_json::<()>(Err("bucket name required".into()));
    };
    let vis = read_c_str(visibility)
        .and_then(|s| StorageVisibility::from_str_loose(&s))
        .unwrap_or(StorageVisibility::Common);
    let res = h
        .hive
        .create_bucket_with_visibility(&bname, vis, None)
        .map_err(|e| e.to_string());
    to_c_json(res)
}

/// Create a new bucket/space attached to a specific Hive (`group_id` empty = local/default).
///
/// # Safety
/// - `handle` must be null or a valid live pointer from [`s3hive_boot`].
/// - `name`, `visibility`, and `group_id` must each be null or a valid NUL-terminated C string.
/// - Caller must free the returned JSON string via [`s3hive_free_string`].
#[no_mangle]
pub unsafe extern "C" fn s3hive_create_bucket_in_hive(
    handle: *mut S3HiveHandle,
    name: *const c_char,
    visibility: *const c_char,
    group_id: *const c_char,
) -> *mut c_char {
    let Some(h) = handle.as_ref() else {
        return to_c_json::<()>(Err("null handle".into()));
    };
    let Some(bname) = read_c_str(name).filter(|s| !s.trim().is_empty()) else {
        return to_c_json::<()>(Err("space name required".into()));
    };
    let slug = s3_fly_core::slugify_bucket(&bname);
    let vis = read_c_str(visibility)
        .and_then(|s| StorageVisibility::from_str_loose(&s))
        .unwrap_or(StorageVisibility::Common);
    let gid = read_c_str(group_id).filter(|s| !s.trim().is_empty());
    let res = h
        .hive
        .create_bucket_with_visibility(&slug, vis, gid.as_deref())
        .map_err(|e| e.to_string());
    if let Ok(ref cfg) = res {
        if let Some(ref attached) = cfg.owner_group_id {
            let gid_sync = attached.clone();
            let _ = h
                .rt
                .block_on(async { h.hive.announce_and_discover_group_dht(&gid_sync).await });
        }
    }
    to_c_json(res)
}

/// Set a per-Hive local storage cap in MiB on this iPhone (`0` = unlimited).
///
/// # Safety
/// - `handle` must be null or a valid live pointer from [`s3hive_boot`].
/// - `group_id` must be null or a valid NUL-terminated C string.
/// - Caller must free the returned JSON string via [`s3hive_free_string`].
#[no_mangle]
pub unsafe extern "C" fn s3hive_set_group_quota(
    handle: *mut S3HiveHandle,
    group_id: *const c_char,
    quota_mb: u64,
) -> *mut c_char {
    let Some(h) = handle.as_ref() else {
        return to_c_json::<()>(Err("null handle".into()));
    };
    let Some(gid) = read_c_str(group_id).filter(|s| !s.trim().is_empty()) else {
        return to_c_json::<()>(Err("group_id required".into()));
    };
    let quota_bytes = if quota_mb == 0 {
        None
    } else {
        Some(quota_mb.saturating_mul(1024 * 1024))
    };
    let res = h
        .hive
        .set_group_quota_bytes(&gid, quota_bytes)
        .map_err(|e| e.to_string());
    to_c_json(res)
}

/// Browse folders & files inside `bucket`/`prefix` strictly scoped to `scope` (`"common"`, `"private_vault"`, `"local_only"`).
///
/// # Safety
/// - `handle` must be null or a valid live pointer from [`s3hive_boot`].
/// - `bucket`, `prefix`, and `scope` must each be null or a valid NUL-terminated C string.
/// - Caller must free the returned JSON string via [`s3hive_free_string`].
#[no_mangle]
pub unsafe extern "C" fn s3hive_browse_json(
    handle: *mut S3HiveHandle,
    bucket: *const c_char,
    prefix: *const c_char,
    scope: *const c_char,
) -> *mut c_char {
    let Some(h) = handle.as_ref() else {
        return to_c_json::<()>(Err("null handle".into()));
    };
    let Some(bname) = read_c_str(bucket) else {
        return to_c_json::<()>(Err("bucket required".into()));
    };
    let pfx = read_c_str(prefix).unwrap_or_default();
    let vis = read_c_str(scope).and_then(|s| StorageVisibility::from_str_loose(&s));
    let viewer = h.hive.local_viewer();
    let res = h
        .hive
        .browse_bucket_for_viewer(&bname, &pfx, vis, &viewer)
        .map_err(|e| e.to_string());
    to_c_json(res)
}

/// Encrypt, compress, FastCDC-dedup, shard, and store a file uploaded from iPhone Photos or Files!
///
/// # Safety
/// - `handle` must be null or a valid live pointer from [`s3hive_boot`].
/// - `bucket`, `key`, `content_type`, and `scope` must each be null or a valid NUL-terminated C string.
/// - When `data_ptr` is non-null and `data_len > 0`, `data_ptr` must be valid for reads of `data_len` bytes.
/// - Caller must free the returned JSON string via [`s3hive_free_string`].
#[no_mangle]
pub unsafe extern "C" fn s3hive_put_object(
    handle: *mut S3HiveHandle,
    bucket: *const c_char,
    key: *const c_char,
    data_ptr: *const u8,
    data_len: usize,
    content_type: *const c_char,
    scope: *const c_char,
) -> *mut c_char {
    let Some(h) = handle.as_ref() else {
        return to_c_json::<()>(Err("null handle".into()));
    };
    let Some(bname) = read_c_str(bucket) else {
        return to_c_json::<()>(Err("bucket required".into()));
    };
    let Some(kname) = read_c_str(key) else {
        return to_c_json::<()>(Err("key required".into()));
    };
    let ct = read_c_str(content_type).unwrap_or_else(|| "application/octet-stream".into());
    let vis = read_c_str(scope).and_then(|s| StorageVisibility::from_str_loose(&s));

    let bytes = if data_ptr.is_null() || data_len == 0 {
        Bytes::new()
    } else {
        Bytes::copy_from_slice(std::slice::from_raw_parts(data_ptr, data_len))
    };

    let viewer = h.hive.local_viewer();
    let res = h
        .rt
        .block_on(async {
            h.hive
                .put_object_burst(
                    &bname,
                    &kname,
                    bytes,
                    ct,
                    BTreeMap::new(),
                    None,
                    vis,
                    Some(&viewer),
                )
                .await
        })
        .map_err(|e| e.to_string());
    to_c_json(res)
}

/// Return live per-file background burst-sync progress (`shards_pushed`, `shards_total`, `fraction`, `stage`).
///
/// # Safety
/// - `handle` must be null or a valid live pointer from [`s3hive_boot`].
/// - Caller must free the returned JSON string via [`s3hive_free_string`].
#[no_mangle]
pub unsafe extern "C" fn s3hive_get_sync_progress_json(handle: *mut S3HiveHandle) -> *mut c_char {
    let Some(h) = handle.as_ref() else {
        return to_c_json::<()>(Err("null handle".into()));
    };
    to_c_json(Ok(h.hive.active_sync_progress()))
}

/// Fetch, BLAKE3-verify, decrypt, and decompress an object into a newly allocated buffer.
/// Caller MUST free non-null buffer via `s3hive_free_bytes(ptr, out_len)`.
///
/// # Safety
/// - `handle` must be null or a valid live pointer from [`s3hive_boot`].
/// - `bucket` and `key` must each be null or a valid NUL-terminated C string.
/// - `out_len` must be null or a valid, properly aligned writable pointer to `usize`.
/// - Non-null returned buffers must be released via [`s3hive_free_bytes`].
#[no_mangle]
pub unsafe extern "C" fn s3hive_get_object(
    handle: *mut S3HiveHandle,
    bucket: *const c_char,
    key: *const c_char,
    out_len: *mut usize,
) -> *mut u8 {
    if !out_len.is_null() {
        *out_len = 0;
    }
    let Some(h) = handle.as_ref() else {
        return ptr::null_mut();
    };
    let (Some(bname), Some(kname)) = (read_c_str(bucket), read_c_str(key)) else {
        return ptr::null_mut();
    };
    let viewer = h.hive.local_viewer();
    let res = h
        .rt
        .block_on(async { h.hive.get_object_for_viewer(&bname, &kname, None, &viewer).await });
    match res {
        Ok((_meta, bytes)) => {
            let mut boxed = bytes.to_vec().into_boxed_slice();
            let len = boxed.len();
            let raw = boxed.as_mut_ptr();
            std::mem::forget(boxed);
            if !out_len.is_null() {
                *out_len = len;
            }
            raw
        }
        Err(_) => ptr::null_mut(),
    }
}

/// Delete an object (creates recoverable DeleteMarker if bucket versioning / Ransomware Shield is active).
///
/// # Safety
/// - `handle` must be null or a valid live pointer from [`s3hive_boot`].
/// - `bucket` and `key` must each be null or a valid NUL-terminated C string.
/// - Caller must free the returned JSON string via [`s3hive_free_string`].
#[no_mangle]
pub unsafe extern "C" fn s3hive_delete_object(
    handle: *mut S3HiveHandle,
    bucket: *const c_char,
    key: *const c_char,
) -> *mut c_char {
    let Some(h) = handle.as_ref() else {
        return to_c_json::<()>(Err("null handle".into()));
    };
    let (Some(bname), Some(kname)) = (read_c_str(bucket), read_c_str(key)) else {
        return to_c_json::<()>(Err("bucket and key required".into()));
    };
    let res = h
        .hive
        .delete_object(&bname, &kname, None, &h.hive.local_node_id)
        .map(|(dm, vid)| serde_json::json!({ "delete_marker": dm, "version_id": vid }))
        .map_err(|e| e.to_string());
    to_c_json(res)
}

/// Pair this iPhone with a Mac Studio, MacBook, or Linux NAS over LAN HTTP (`http://192.168.x.x:9000`)
/// or NAT-traversing `iroh` QUIC EndpointId!
///
/// # Safety
/// - `handle` must be null or a valid live pointer from [`s3hive_boot`].
/// - `peer_id`, `endpoint_or_iroh`, and `zone` must each be null or a valid NUL-terminated C string.
/// - Caller must free the returned JSON string via [`s3hive_free_string`].
#[no_mangle]
pub unsafe extern "C" fn s3hive_join_peer(
    handle: *mut S3HiveHandle,
    peer_id: *const c_char,
    endpoint_or_iroh: *const c_char,
    zone: *const c_char,
) -> *mut c_char {
    let Some(h) = handle.as_ref() else {
        return to_c_json::<()>(Err("null handle".into()));
    };
    let pid = read_c_str(peer_id).unwrap_or_else(|| "mac-anchor-01".into());
    let Some(ep) = read_c_str(endpoint_or_iroh) else {
        return to_c_json::<()>(Err("peer endpoint or iroh node id required".into()));
    };
    let z = read_c_str(zone).unwrap_or_else(|| "home-lan".into());
    if ep.starts_with("s3fly://join?") || ep.starts_with("magnet:?") {
        let res = h
            .rt
            .block_on(async { h.hive.join_group_by_magnet(&ep).await })
            .map_err(|e| e.to_string());
        return to_c_json(res);
    }
    if ep.starts_with("http://") || ep.starts_with("https://") || ep.contains(':') {
        let info = h.hive.join_remote_peer(&pid, &ep, &z);
        h.rt.block_on(async {
            h.hive.gossip_tick().await;
        });
        to_c_json(Ok(info))
    } else {
        let res = h
            .hive
            .join_iroh_peer(&pid, &ep, &z)
            .map_err(|e| e.to_string());
        if res.is_ok() {
            h.rt.block_on(async {
                h.hive.gossip_tick().await;
            });
        }
        to_c_json(res)
    }
}

/// Join any Swarm Group directly from a Mac/NAS `s3fly://join?...` invite link (works over 5G+ & Wi-Fi!).
///
/// # Safety
/// - `handle` must be null or a valid live pointer from [`s3hive_boot`].
/// - `invite_uri` must be null or a valid NUL-terminated C string.
/// - Caller must free the returned JSON string via [`s3hive_free_string`].
#[no_mangle]
pub unsafe extern "C" fn s3hive_join_invite_link(
    handle: *mut S3HiveHandle,
    invite_uri: *const c_char,
) -> *mut c_char {
    let Some(h) = handle.as_ref() else {
        return to_c_json::<()>(Err("null handle".into()));
    };
    let Some(uri) = read_c_str(invite_uri).filter(|s| !s.trim().is_empty()) else {
        return to_c_json::<()>(Err("invite link is required".into()));
    };
    let res = h
        .rt
        .block_on(async { h.hive.join_group_by_passphrase("", "", Some(&uri)).await })
        .map_err(|e| e.to_string());
    to_c_json(res)
}

/// Immediately sync all joined Swarm Groups via BitTorrent Mainline DHT + iroh QUIC + BEP-14 multicast!
///
/// # Safety
/// - `handle` must be null or a valid live pointer from [`s3hive_boot`].
/// - Caller must free the returned JSON string via [`s3hive_free_string`].
#[no_mangle]
pub unsafe extern "C" fn s3hive_sync_groups(handle: *mut S3HiveHandle) -> *mut c_char {
    let Some(h) = handle.as_ref() else {
        return to_c_json::<()>(Err("null handle".into()));
    };
    h.rt.block_on(async {
        h.hive.dht_sync_all_groups().await;
        h.hive.gossip_tick().await;
    });
    let groups = h.hive.list_groups();
    to_c_json(Ok(serde_json::json!({
        "synced_groups": groups.len(),
        "iroh_node_id": h.hive.iroh_node_id(),
    })))
}

/// Join a family Swarm Group using just Group Name + Passphrase (+ optional Mac/NAS LAN hint).
///
/// # Safety
/// - `handle` must be null or a valid live pointer from [`s3hive_boot`].
/// - `group_name`, `passphrase`, and `peer_hint` must each be null or a valid NUL-terminated C string.
/// - Caller must free the returned JSON string via [`s3hive_free_string`].
#[no_mangle]
pub unsafe extern "C" fn s3hive_join_group_passphrase(
    handle: *mut S3HiveHandle,
    group_name: *const c_char,
    passphrase: *const c_char,
    peer_hint: *const c_char,
) -> *mut c_char {
    let Some(h) = handle.as_ref() else {
        return to_c_json::<()>(Err("null handle".into()));
    };
    let (Some(gn), Some(pp)) = (read_c_str(group_name), read_c_str(passphrase)) else {
        return to_c_json::<()>(Err("group_name and passphrase required".into()));
    };
    let hint = read_c_str(peer_hint).filter(|s| !s.trim().is_empty());
    let res = h
        .rt
        .block_on(async {
            h.hive
                .join_group_by_passphrase(&gn, &pp, hint.as_deref())
                .await
        })
        .map_err(|e| e.to_string());
    to_c_json(res)
}

/// Return the 16-word Zero-Knowledge Private Vault recovery info (gated behind Face ID in SwiftUI!).
///
/// # Safety
/// - `handle` must be null or a valid live pointer from [`s3hive_boot`].
/// - Caller must free the returned JSON string via [`s3hive_free_string`].
#[no_mangle]
pub unsafe extern "C" fn s3hive_get_vault_json(handle: *mut S3HiveHandle) -> *mut c_char {
    let Some(h) = handle.as_ref() else {
        return to_c_json::<()>(Err("null handle".into()));
    };
    to_c_json(Ok(h.hive.vault_info()))
}

/// Zero-loss Cryptographic User Identity linking from a scanned `s3fly://identity?...` QR code
/// or pasted 16-word recovery phrase! Migrates local Private Lockbox files & syncs all Hives.
///
/// # Safety
/// - `handle` must be null or a valid live pointer from [`s3hive_boot`].
/// - `uri_or_phrase` must be null or a valid NUL-terminated C string.
/// - Caller must free the returned JSON string via [`s3hive_free_string`].
#[no_mangle]
pub unsafe extern "C" fn s3hive_link_user_identity(
    handle: *mut S3HiveHandle,
    uri_or_phrase: *const c_char,
) -> *mut c_char {
    let Some(h) = handle.as_ref() else {
        return to_c_json::<()>(Err("null handle".into()));
    };
    let Some(raw) = read_c_str(uri_or_phrase) else {
        return to_c_json::<()>(Err("identity QR link or 16-word phrase required".into()));
    };
    let res = h
        .rt
        .block_on(async { h.hive.link_user_identity(&raw).await })
        .map_err(|e| e.to_string());
    to_c_json(res)
}

/// Split the 16-word Private Vault phrase into `(threshold, total)` Shamir GF(2^8) guardian shares.
///
/// # Safety
/// - `handle` must be null or a valid live pointer from [`s3hive_boot`].
/// - Caller must free the returned JSON string via [`s3hive_free_string`].
#[no_mangle]
pub unsafe extern "C" fn s3hive_split_shamir_json(
    handle: *mut S3HiveHandle,
    threshold: u8,
    total_shares: u8,
) -> *mut c_char {
    let Some(h) = handle.as_ref() else {
        return to_c_json::<()>(Err("null handle".into()));
    };
    let labels = vec![
        "iPhone Keychain".into(),
        "Mac Studio".into(),
        "Home NAS / Paper Safe".into(),
        "Partner Device".into(),
        "Offsite Guardian".into(),
    ];
    let res = h
        .hive
        .split_vault_threshold_shares(threshold, total_shares, labels)
        .map_err(|e| e.to_string());
    to_c_json(res)
}

/// Lock an immutable WORM recovery snapshot on the iPhone node.
///
/// # Safety
/// - `handle` must be null or a valid live pointer from [`s3hive_boot`].
/// - `label` must be null or a valid NUL-terminated C string.
/// - Caller must free the returned JSON string via [`s3hive_free_string`].
#[no_mangle]
pub unsafe extern "C" fn s3hive_create_snapshot_json(
    handle: *mut S3HiveHandle,
    label: *const c_char,
    retention_days: u32,
) -> *mut c_char {
    let Some(h) = handle.as_ref() else {
        return to_c_json::<()>(Err("null handle".into()));
    };
    let lbl = read_c_str(label).unwrap_or_else(|| "iPhone WORM Backup".into());
    let res = h
        .hive
        .create_immutable_snapshot(lbl, None, retention_days.max(1))
        .map_err(|e| e.to_string());
    to_c_json(res)
}

/// Restore all objects from an immutable WORM snapshot.
///
/// # Safety
/// - `handle` must be null or a valid live pointer from [`s3hive_boot`].
/// - `snapshot_id` must be null or a valid NUL-terminated C string.
/// - Caller must free the returned JSON string via [`s3hive_free_string`].
#[no_mangle]
pub unsafe extern "C" fn s3hive_restore_snapshot_json(
    handle: *mut S3HiveHandle,
    snapshot_id: *const c_char,
) -> *mut c_char {
    let Some(h) = handle.as_ref() else {
        return to_c_json::<()>(Err("null handle".into()));
    };
    let Some(sid) = read_c_str(snapshot_id) else {
        return to_c_json::<()>(Err("snapshot_id required".into()));
    };
    let res = h
        .hive
        .restore_immutable_snapshot(&sid)
        .map(|count| serde_json::json!({ "restored_objects": count }))
        .map_err(|e| e.to_string());
    to_c_json(res)
}

/// Run exact Poisson-Binomial availability + LRC repair simulation (no handle required!).
///
/// # Safety
/// - Takes only scalar FFI values; caller must free the returned JSON string via [`s3hive_free_string`].
#[no_mangle]
pub unsafe extern "C" fn s3hive_simulate_erasure_json(
    total_peers: usize,
    data_shards_k: usize,
    peer_availability_pct: f64,
    use_heterogeneous_home_fleet: c_int,
) -> *mut c_char {
    let req = if use_heterogeneous_home_fleet != 0 {
        ErasureSimulationRequest {
            total_peers: 6,
            data_shards_k: data_shards_k.clamp(1, 5),
            peer_availability: (peer_availability_pct / 100.0).clamp(0.05, 0.9999),
            heterogeneous_peers: vec![
                SimulatedPeerInput { name: "Gaming PC".into(), free_gb: 2000.0, online_probability: 0.95, is_cloud: false, annual_failure_rate: None },
                SimulatedPeerInput { name: "MacBook".into(), free_gb: 500.0, online_probability: 0.65, is_cloud: false, annual_failure_rate: None },
                SimulatedPeerInput { name: "iPhone".into(), free_gb: 100.0, online_probability: 0.40, is_cloud: false, annual_failure_rate: None },
                SimulatedPeerInput { name: "Android".into(), free_gb: 100.0, online_probability: 0.50, is_cloud: false, annual_failure_rate: None },
                SimulatedPeerInput { name: "Home NAS".into(), free_gb: 4000.0, online_probability: 0.99, is_cloud: false, annual_failure_rate: None },
                SimulatedPeerInput { name: "Cloud Witness".into(), free_gb: 200.0, online_probability: 0.999, is_cloud: true, annual_failure_rate: Some(0.005) },
            ],
            local_groups: 0,
            mttr_hours: Some(2.0),
        }
    } else {
        ErasureSimulationRequest {
            total_peers: total_peers.clamp(2, 16),
            data_shards_k: data_shards_k.clamp(1, total_peers.saturating_sub(1).max(1)),
            peer_availability: (peer_availability_pct / 100.0).clamp(0.05, 0.9999),
            heterogeneous_peers: Vec::new(),
            local_groups: 0,
            mttr_hours: Some(2.0),
        }
    };
    to_c_json(Ok(simulate_erasure_availability(&req)))
}

/// Invoked directly by iOS `BGProcessingTask` while the iPhone is plugged into external power
/// overnight: runs Proof of Retrievability (PoR) verification, causally stable orphan GC,
/// and refreshes the constrained Cortex optimizer!
///
/// # Safety
/// - `handle` must be null or a valid live pointer from [`s3hive_boot`].
/// - Caller must free the returned JSON string via [`s3hive_free_string`].
#[no_mangle]
pub unsafe extern "C" fn s3hive_run_background_maintenance(
    handle: *mut S3HiveHandle,
) -> *mut c_char {
    let Some(h) = handle.as_ref() else {
        return to_c_json::<()>(Err("null handle".into()));
    };
    let por = h.rt.block_on(async { h.hive.run_por_audit(24).await });
    let gc = h.hive.gc_orphan_shards(300).ok();
    let v3 = h.hive.v3_status();
    to_c_json(Ok(serde_json::json!({
        "por_audit": por,
        "gc": gc,
        "quorum_epoch": v3.quorum_epoch,
        "optimizer_rationale": v3.optimizer_decision.rationale,
    })))
}

/// Run the FoundationDB-style 224-node deterministic benchmark directly on iPhone!
///
/// # Safety
/// - Takes only a scalar `u64` seed; caller must free the returned JSON string via [`s3hive_free_string`].
#[no_mangle]
pub unsafe extern "C" fn s3hive_run_deterministic_lab_json(seed: u64) -> *mut c_char {
    let cfg = s3_fly_sim::SimulationConfig::interactive_fast(seed);
    let report = s3_fly_sim::run_deterministic_comparison(&cfg);
    to_c_json(Ok(report))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::CString;

    unsafe fn parse_and_free(ptr: *mut c_char) -> serde_json::Value {
        assert!(!ptr.is_null());
        let s = CStr::from_ptr(ptr).to_string_lossy().to_string();
        s3hive_free_string(ptr);
        serde_json::from_str(&s).expect("valid JSON FFI response")
    }

    #[test]
    fn ios_ffi_full_lifecycle_mobile_power_upload_vault_worm_shamir_and_sim() {
        let dir = std::env::temp_dir().join(format!("s3hive-ios-test-{}", chrono::Utc::now().timestamp_nanos_opt().unwrap_or(1)));
        let c_dir = CString::new(dir.to_string_lossy().to_string()).unwrap();
        let c_id = CString::new("iphone-16-pro").unwrap();
        let c_sec = CString::new("test-ios-cluster-secret").unwrap();

        unsafe {
            let handle = s3hive_boot(c_dir.as_ptr(), c_id.as_ptr(), c_sec.as_ptr(), 16_384);
            assert!(!handle.is_null());

            // 1. Plug in charger -> Mobile Peer accepting opportunistic writes!
            let pwr_on = parse_and_free(s3hive_update_mobile_power(handle, 1, 1, 95));
            assert_eq!(pwr_on["ok"], true);
            assert_eq!(pwr_on["data"]["device_profile"]["storage_role"], "mobile");
            assert_eq!(pwr_on["data"]["device_profile"]["storage_eligible"], true);

            // 2. Upload photo/note into PrivateVault lane & read back byte-for-byte
            let b = CString::new("my-hive").unwrap();
            let k = CString::new("notes/passport-pin.txt").unwrap();
            let ct = CString::new("text/plain").unwrap();
            let scope = CString::new("private_vault").unwrap();
            let payload = b"Zero-knowledge note sealed on iPhone hardware!";
            let put_res = parse_and_free(s3hive_put_object(
                handle,
                b.as_ptr(),
                k.as_ptr(),
                payload.as_ptr(),
                payload.len(),
                ct.as_ptr(),
                scope.as_ptr(),
            ));
            assert_eq!(put_res["ok"], true, "put_res={put_res}");

            let mut out_len = 0usize;
            let buf = s3hive_get_object(handle, b.as_ptr(), k.as_ptr(), &mut out_len);
            assert!(!buf.is_null());
            let recovered = std::slice::from_raw_parts(buf, out_len).to_vec();
            s3hive_free_bytes(buf, out_len);
            assert_eq!(recovered, payload);

            // 3. WORM snapshot + Shamir 2-of-3 shares + Background maintenance (PoR + GC)
            let snap_lbl = CString::new("iPhone Pre-Trip").unwrap();
            let snap = parse_and_free(s3hive_create_snapshot_json(handle, snap_lbl.as_ptr(), 30));
            assert_eq!(snap["ok"], true);
            assert_eq!(snap["data"]["is_locked"], true);

            let shamir = parse_and_free(s3hive_split_shamir_json(handle, 2, 3));
            assert_eq!(shamir["ok"], true);
            assert_eq!(shamir["data"].as_array().unwrap().len(), 3);

            let maint = parse_and_free(s3hive_run_background_maintenance(handle));
            assert_eq!(maint["ok"], true);
            assert!(maint["data"]["por_audit"]["proofs_verified"].as_u64().unwrap() >= 1);

            // 4. Unplug & lock phone -> transitions cleanly to Dormant!
            let pwr_off = parse_and_free(s3hive_update_mobile_power(handle, 0, 0, 62));
            assert_eq!(pwr_off["ok"], true);
            assert_eq!(pwr_off["data"]["device_profile"]["storage_role"], "dormant");
            assert_eq!(pwr_off["data"]["device_profile"]["storage_eligible"], false);

            // 5. Stateless interactive erasure simulator (RS(3,3) at 80% = 98.3040%)
            let sim = parse_and_free(s3hive_simulate_erasure_json(6, 3, 80.0, 0));
            assert_eq!(sim["ok"], true);
            assert!((sim["data"]["read_availability_percent"].as_f64().unwrap() - 98.3040).abs() < 0.01);

            s3hive_shutdown(handle);
        }

        let _ = std::fs::remove_dir_all(&dir);
    }
}
