//! Pure-Rust Embedded Android Core (`s3-fly-android`) exposing panic-safe JNI bindings
//! (`libs3_fly_android.so`) for the native Android Kotlin + Jetpack Compose app (`android/`).
//!
//! Runs the exact same Rust engine as macOS, Linux, Windows, and iOS:
//! - AES-256-GCM encryption + 16-word Argon2id Zero-Knowledge Private Lockbox
//! - Option A zero-server Cryptographic User Identity QR linking + zero-loss vault migration
//! - Reed-Solomon / LRC erasure coding, FastCDC deduplication, WORM snapshots, Shamir recovery
//! - NAT-traversing `iroh` QUIC 5G+/Wi-Fi P2P + BEP-14 LAN auto-discovery + Mainline DHT
//! - Real Android `BatteryManager` + `WorkManager` power-aware `Mobile` / `Dormant` role switching

use bytes::Bytes;
use jni::objects::{JByteArray, JClass, JString};
use jni::sys::{jboolean, jbyteArray, jint, jlong, jstring};
use jni::JNIEnv;
use s3_fly_core::crypto::SigV4Credentials;
use s3_fly_core::durability::{
    simulate_erasure_availability, ErasureSimulationRequest, SimulatedPeerInput,
};
use s3_fly_core::{DeviceClass, DeviceProfile, StorageRole, StorageVisibility, VersioningState};
use s3_fly_swarm::HiveOrganism;
use serde::Serialize;
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;
use tokio::runtime::Runtime;

/// Opaque Rust engine handle owned by Android Kotlin (`Long` pointer) and released via `nativeShutdown`.
pub struct AndroidHiveHandle {
    rt: Runtime,
    hive: Arc<HiveOrganism>,
}

#[derive(Serialize)]
struct JsonEnvelope<T: Serialize> {
    ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    data: Option<T>,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<String>,
}

fn encode_envelope<T: Serialize>(res: std::result::Result<T, String>) -> String {
    match res {
        Ok(data) => serde_json::to_string(&JsonEnvelope {
            ok: true,
            data: Some(data),
            error: None,
        }),
        Err(err) => serde_json::to_string(&JsonEnvelope::<serde_json::Value> {
            ok: false,
            data: None,
            error: Some(err),
        }),
    }
    .unwrap_or_else(|_| r#"{"ok":false,"error":"serialization error"}"#.to_string())
}

impl AndroidHiveHandle {
    pub fn boot(
        data_dir: String,
        node_id: String,
        cluster_secret: String,
        storage_quota_mb: u64,
    ) -> std::result::Result<Self, String> {
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .map_err(|e| format!("failed starting Tokio runtime: {e}"))?;

        let dir = if data_dir.trim().is_empty() {
            "/tmp/s3hive-android".to_string()
        } else {
            data_dir
        };
        let id = if node_id.trim().is_empty() {
            "android-phone-01".to_string()
        } else {
            node_id
        };
        let secret = if cluster_secret.trim().is_empty() {
            "s3-hive-personal-swarm".to_string()
        } else {
            cluster_secret
        };

        let hive = HiveOrganism::boot(
            PathBuf::from(dir),
            id.clone(),
            "127.0.0.1:0",
            "android-mobile",
            0, // Zero fake virtual peers on real Android hardware
            &secret,
            SigV4Credentials::default(),
        )
        .map_err(|e| e.to_string())?;

        // Authentic Android Phone profile + opportunistic Mobile role + quota
        let mut phone_prof =
            DeviceProfile::preset(DeviceClass::Phone, "Android Phone (Native Rust)", 0.5);
        phone_prof.set_storage_role(StorageRole::Mobile);
        phone_prof.update_mobile_state(false, true, Some(80));
        hive.set_local_device_profile(phone_prof);
        let _ = hive.set_node_storage_role(
            &id,
            StorageRole::Mobile,
            Some(false),
            Some(true),
            Some(80),
        );
        hive.set_local_quota_bytes(storage_quota_mb.saturating_mul(1024 * 1024));

        // Start NAT-traversing iroh QUIC P2P (bounded to 5s so offline boot never stalls UI)
        let hive_p2p = Arc::clone(&hive);
        let _ = rt.block_on(async move {
            let _ = tokio::time::timeout(
                std::time::Duration::from_secs(5),
                hive_p2p.start_iroh_p2p(),
            )
            .await;
        });

        let hive_bg = Arc::clone(&hive);
        rt.block_on(async move {
            let _ = hive_bg.spawn_background_loops();
        });

        // Clean single-space initial setup (0 dummy files, 0 fake peers)
        if hive.list_buckets().is_empty() {
            let _ =
                hive.create_bucket_with_visibility("my-hive", StorageVisibility::Common, None);
            let _ = hive.set_bucket_versioning("my-hive", VersioningState::Enabled);
        }

        Ok(Self { rt, hive })
    }

    pub fn status_json(&self) -> String {
        let status = self.hive.organism_status();
        let v3 = self.hive.v3_status();
        let nodes = self.hive.list_nodes();
        let buckets = self.hive.list_buckets();
        let groups: Vec<serde_json::Value> = self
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
        let vault = self.hive.vault_info();
        let local_node = nodes
            .iter()
            .find(|n| n.id == self.hive.local_node_id)
            .cloned();
        let active_syncs = self.hive.active_sync_progress();

        encode_envelope(Ok(serde_json::json!({
            "local_node_id": self.hive.local_node_id,
            "iroh_node_id": self.hive.iroh_node_id(),
            "p2p_online": self.hive.iroh_node_id().is_some(),
            "local_node": local_node,
            "status": status,
            "v3": v3,
            "nodes": nodes,
            "buckets": buckets,
            "groups": groups,
            "vault_owner_id": vault.owner_id,
            "user_display_name": vault.display_name,
            "device_label": vault.device_label,
            "identity_uri": vault.identity_uri,
            "active_syncs": active_syncs,
        })))
    }

    pub fn update_mobile_power(
        &self,
        is_charging: bool,
        app_active: bool,
        battery_percent: u8,
    ) -> String {
        let next_role = if is_charging || app_active {
            StorageRole::Mobile
        } else {
            StorageRole::Dormant
        };
        let res = self
            .hive
            .set_node_storage_role(
                &self.hive.local_node_id,
                next_role,
                Some(is_charging),
                Some(app_active),
                Some(battery_percent.min(100)),
            )
            .map_err(|e| e.to_string());
        encode_envelope(res)
    }

    pub fn set_storage_role(&self, role_raw: &str, quota_mb: u64) -> String {
        let Some(role) = StorageRole::from_str_loose(role_raw) else {
            return encode_envelope::<()>(Err(format!("unknown storage role '{role_raw}'")));
        };
        if quota_mb > 0 {
            self.hive
                .set_local_quota_bytes(quota_mb.saturating_mul(1024 * 1024));
        }
        let res = self
            .hive
            .set_node_storage_role(&self.hive.local_node_id, role, None, None, None)
            .map_err(|e| e.to_string());
        encode_envelope(res)
    }

    pub fn browse_json(&self, bucket: &str, prefix: &str, scope_raw: &str) -> String {
        let scope = StorageVisibility::from_str_loose(scope_raw);
        let viewer = self.hive.local_viewer();
        let res = self
            .hive
            .browse_bucket_for_viewer(bucket, prefix, scope, &viewer)
            .map_err(|e| e.to_string());
        encode_envelope(res)
    }

    pub fn put_object_json(
        &self,
        bucket: &str,
        key: &str,
        content_type: &str,
        scope_raw: &str,
        data: Vec<u8>,
    ) -> String {
        let scope = StorageVisibility::from_str_loose(scope_raw).unwrap_or(StorageVisibility::Common);
        let ct = if content_type.trim().is_empty() {
            "application/octet-stream".to_string()
        } else {
            content_type.to_string()
        };
        let viewer = self.hive.local_viewer();
        let res = self
            .rt
            .block_on(async {
                self.hive
                    .put_object_burst(
                        bucket,
                        key,
                        Bytes::from(data),
                        ct,
                        BTreeMap::new(),
                        None,
                        Some(scope),
                        Some(&viewer),
                    )
                    .await
            })
            .map_err(|e| e.to_string());
        encode_envelope(res)
    }

    pub fn get_object_bytes(&self, bucket: &str, key: &str) -> std::result::Result<Vec<u8>, String> {
        let viewer = self.hive.local_viewer();
        let (_, bytes) = self
            .rt
            .block_on(async {
                self.hive
                    .get_object_for_viewer(bucket, key, None, &viewer)
                    .await
            })
            .map_err(|e| e.to_string())?;
        Ok(bytes.to_vec())
    }

    pub fn delete_object_json(&self, bucket: &str, key: &str) -> String {
        let res = self
            .hive
            .delete_object(bucket, key, None, "android-app")
            .map(|(dm, vid)| serde_json::json!({ "delete_marker": dm, "version_id": vid }))
            .map_err(|e| e.to_string());
        encode_envelope(res)
    }

    pub fn create_bucket_in_hive(&self, name: &str, visibility: &str, group_id: &str) -> String {
        if name.trim().is_empty() {
            return encode_envelope::<()>(Err("space name required".into()));
        }
        let slug = s3_fly_core::slugify_bucket(name);
        let vis = StorageVisibility::from_str_loose(visibility).unwrap_or(StorageVisibility::Common);
        let gid = if group_id.trim().is_empty() {
            None
        } else {
            Some(group_id.trim())
        };
        let res = self
            .hive
            .create_bucket_with_visibility(&slug, vis, gid)
            .map_err(|e| e.to_string());
        if let Ok(ref cfg) = res {
            if let Some(ref attached) = cfg.owner_group_id {
                let gid_sync = attached.clone();
                let _ = self
                    .rt
                    .block_on(async { self.hive.announce_and_discover_group_dht(&gid_sync).await });
            }
        }
        encode_envelope(res)
    }

    pub fn create_folder_json(&self, bucket: &str, path: &str, scope_raw: &str) -> String {
        let scope = StorageVisibility::from_str_loose(scope_raw);
        let viewer = self.hive.local_viewer();
        let res = self
            .rt
            .block_on(async {
                self.hive
                    .create_folder_scoped(bucket, path, scope, &viewer)
                    .await
            })
            .map(|prefix| serde_json::json!({ "prefix": prefix }))
            .map_err(|e| e.to_string());
        encode_envelope(res)
    }

    pub fn create_group_json(&self, name: &str, passphrase: &str, bucket: &str) -> String {
        if name.trim().is_empty() {
            return encode_envelope::<()>(Err("Hive name required".into()));
        }
        let pass_opt = if passphrase.trim().is_empty() {
            None
        } else {
            Some(passphrase.trim())
        };
        let bucket_opt = if bucket.trim().is_empty() {
            None
        } else {
            Some(bucket.trim())
        };
        let res = self
            .hive
            .create_group_with_passphrase(name.trim(), pass_opt, bucket_opt)
            .map_err(|e| e.to_string());
        if let Ok(ref ov) = res {
            let gid = ov.group.id.clone();
            let _ = self
                .rt
                .block_on(async { self.hive.announce_and_discover_group_dht(&gid).await });
        }
        encode_envelope(res)
    }

    pub fn join_group_passphrase(
        &self,
        group_name: &str,
        passphrase: &str,
        peer_hint: &str,
    ) -> String {
        let hint = if peer_hint.trim().is_empty() {
            None
        } else {
            Some(peer_hint.trim())
        };
        let res = self
            .rt
            .block_on(async {
                self.hive
                    .join_group_by_passphrase(group_name.trim(), passphrase.trim(), hint)
                    .await
            })
            .map_err(|e| e.to_string());
        encode_envelope(res)
    }

    pub fn join_group_magnet(&self, magnet_uri: &str) -> String {
        let res = self
            .rt
            .block_on(async { self.hive.join_group_by_magnet(magnet_uri.trim()).await })
            .map_err(|e| e.to_string());
        encode_envelope(res)
    }

    pub fn sync_all_groups(&self) -> String {
        let groups = self.hive.list_groups();
        self.rt.block_on(async {
            self.hive.sync_all_groups().await;
            for ov in &groups {
                let _ = self.hive.announce_and_discover_group_dht(&ov.group.id).await;
            }
            self.hive.gossip_tick().await;
        });
        encode_envelope(Ok(serde_json::json!({
            "synced_groups": groups.len(),
            "iroh_node_id": self.hive.iroh_node_id(),
        })))
    }

    pub fn set_group_quota_mb(&self, group_id: &str, quota_mb: u64) -> String {
        let quota_bytes = if quota_mb == 0 {
            None
        } else {
            Some(quota_mb.saturating_mul(1024 * 1024))
        };
        let res = self
            .hive
            .set_group_quota_bytes(group_id, quota_bytes)
            .map_err(|e| e.to_string());
        encode_envelope(res)
    }

    pub fn vault_json(&self) -> String {
        encode_envelope(Ok(self.hive.vault_info()))
    }

    pub fn link_user_identity(&self, uri_or_phrase: &str) -> String {
        let res = self
            .rt
            .block_on(async { self.hive.link_user_identity(uri_or_phrase.trim()).await })
            .map_err(|e| e.to_string());
        encode_envelope(res)
    }

    pub fn create_snapshot_json(&self, label: &str, retention_days: u32) -> String {
        let lbl = if label.trim().is_empty() {
            "Android WORM Backup"
        } else {
            label.trim()
        };
        let res = self
            .hive
            .create_immutable_snapshot(lbl, None, retention_days.max(1))
            .map_err(|e| e.to_string());
        encode_envelope(res)
    }

    pub fn restore_snapshot_json(&self, snapshot_id: &str) -> String {
        let res = self
            .hive
            .restore_immutable_snapshot(snapshot_id.trim())
            .map(|count| serde_json::json!({ "restored_objects": count }))
            .map_err(|e| e.to_string());
        encode_envelope(res)
    }

    pub fn run_background_maintenance(&self) -> String {
        let por = self.rt.block_on(async { self.hive.run_por_audit(24).await });
        let gc = self.hive.gc_orphan_shards(300).ok();
        let v3 = self.hive.v3_status();
        encode_envelope(Ok(serde_json::json!({
            "por_audit": por,
            "gc": gc,
            "quorum_epoch": v3.quorum_epoch,
            "optimizer_rationale": v3.optimizer_decision.rationale,
        })))
    }
}

pub fn simulate_erasure_json(
    total_peers: usize,
    data_shards_k: usize,
    peer_availability_pct: f64,
    heterogeneous: bool,
) -> String {
    let req = if heterogeneous {
        ErasureSimulationRequest {
            total_peers: 6,
            data_shards_k: data_shards_k.clamp(1, 5),
            peer_availability: (peer_availability_pct / 100.0).clamp(0.05, 0.9999),
            heterogeneous_peers: vec![
                SimulatedPeerInput {
                    name: "Gaming PC".into(),
                    free_gb: 2000.0,
                    online_probability: 0.95,
                    is_cloud: false,
                    annual_failure_rate: None,
                },
                SimulatedPeerInput {
                    name: "MacBook".into(),
                    free_gb: 500.0,
                    online_probability: 0.65,
                    is_cloud: false,
                    annual_failure_rate: None,
                },
                SimulatedPeerInput {
                    name: "Android".into(),
                    free_gb: 128.0,
                    online_probability: 0.50,
                    is_cloud: false,
                    annual_failure_rate: None,
                },
                SimulatedPeerInput {
                    name: "iPhone".into(),
                    free_gb: 128.0,
                    online_probability: 0.45,
                    is_cloud: false,
                    annual_failure_rate: None,
                },
                SimulatedPeerInput {
                    name: "Home NAS".into(),
                    free_gb: 4000.0,
                    online_probability: 0.99,
                    is_cloud: false,
                    annual_failure_rate: None,
                },
                SimulatedPeerInput {
                    name: "Cloud Witness".into(),
                    free_gb: 200.0,
                    online_probability: 0.999,
                    is_cloud: true,
                    annual_failure_rate: Some(0.005),
                },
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
    encode_envelope(Ok(simulate_erasure_availability(&req)))
}

// =============================================================================
// JNI Helpers & Exports (package com.s3hive.app.core, object S3HiveNative)
// =============================================================================

fn read_jstring(env: &mut JNIEnv, s: JString) -> String {
    if s.is_null() {
        return String::new();
    }
    env.get_string(&s)
        .map(|js| js.into())
        .unwrap_or_default()
}

fn return_jstring(env: JNIEnv, s: String) -> jstring {
    env.new_string(s)
        .map(|js| js.into_raw())
        .unwrap_or(std::ptr::null_mut())
}

unsafe fn handle_ref<'a>(handle: jlong) -> Option<&'a AndroidHiveHandle> {
    if handle == 0 {
        None
    } else {
        (handle as *const AndroidHiveHandle).as_ref()
    }
}

#[no_mangle]
pub extern "system" fn Java_com_s3hive_app_core_S3HiveNative_nativeBoot(
    mut env: JNIEnv,
    _class: JClass,
    data_dir: JString,
    node_id: JString,
    cluster_secret: JString,
    storage_quota_mb: jlong,
) -> jlong {
    let dir = read_jstring(&mut env, data_dir);
    let id = read_jstring(&mut env, node_id);
    let secret = read_jstring(&mut env, cluster_secret);
    let quota = storage_quota_mb.max(0) as u64;

    match std::panic::catch_unwind(|| AndroidHiveHandle::boot(dir, id, secret, quota)) {
        Ok(Ok(handle)) => Box::into_raw(Box::new(handle)) as jlong,
        _ => 0,
    }
}

#[no_mangle]
pub extern "system" fn Java_com_s3hive_app_core_S3HiveNative_nativeShutdown(
    _env: JNIEnv,
    _class: JClass,
    handle: jlong,
) {
    if handle != 0 {
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| unsafe {
            drop(Box::from_raw(handle as *mut AndroidHiveHandle));
        }));
    }
}

#[no_mangle]
pub extern "system" fn Java_com_s3hive_app_core_S3HiveNative_nativeGetStatusJson(
    env: JNIEnv,
    _class: JClass,
    handle: jlong,
) -> jstring {
    let out = unsafe { handle_ref(handle) }
        .map(|h| h.status_json())
        .unwrap_or_else(|| encode_envelope::<()>(Err("null handle".into())));
    return_jstring(env, out)
}

#[no_mangle]
pub extern "system" fn Java_com_s3hive_app_core_S3HiveNative_nativeUpdateMobilePower(
    env: JNIEnv,
    _class: JClass,
    handle: jlong,
    is_charging: jboolean,
    app_active: jboolean,
    battery_percent: jint,
) -> jstring {
    let out = unsafe { handle_ref(handle) }
        .map(|h| {
            h.update_mobile_power(
                is_charging != 0,
                app_active != 0,
                battery_percent.clamp(0, 100) as u8,
            )
        })
        .unwrap_or_else(|| encode_envelope::<()>(Err("null handle".into())));
    return_jstring(env, out)
}

#[no_mangle]
pub extern "system" fn Java_com_s3hive_app_core_S3HiveNative_nativeSetStorageRole(
    mut env: JNIEnv,
    _class: JClass,
    handle: jlong,
    role: JString,
    quota_mb: jlong,
) -> jstring {
    let role_s = read_jstring(&mut env, role);
    let out = unsafe { handle_ref(handle) }
        .map(|h| h.set_storage_role(&role_s, quota_mb.max(0) as u64))
        .unwrap_or_else(|| encode_envelope::<()>(Err("null handle".into())));
    return_jstring(env, out)
}

#[no_mangle]
pub extern "system" fn Java_com_s3hive_app_core_S3HiveNative_nativeBrowseJson(
    mut env: JNIEnv,
    _class: JClass,
    handle: jlong,
    bucket: JString,
    prefix: JString,
    scope: JString,
) -> jstring {
    let b = read_jstring(&mut env, bucket);
    let p = read_jstring(&mut env, prefix);
    let sc = read_jstring(&mut env, scope);
    let out = unsafe { handle_ref(handle) }
        .map(|h| h.browse_json(&b, &p, &sc))
        .unwrap_or_else(|| encode_envelope::<()>(Err("null handle".into())));
    return_jstring(env, out)
}

#[no_mangle]
pub extern "system" fn Java_com_s3hive_app_core_S3HiveNative_nativePutObjectJson(
    mut env: JNIEnv,
    _class: JClass,
    handle: jlong,
    bucket: JString,
    key: JString,
    content_type: JString,
    scope: JString,
    data: JByteArray,
) -> jstring {
    let b = read_jstring(&mut env, bucket);
    let k = read_jstring(&mut env, key);
    let ct = read_jstring(&mut env, content_type);
    let sc = read_jstring(&mut env, scope);
    let bytes = env.convert_byte_array(&data).unwrap_or_default();
    let out = unsafe { handle_ref(handle) }
        .map(|h| h.put_object_json(&b, &k, &ct, &sc, bytes))
        .unwrap_or_else(|| encode_envelope::<()>(Err("null handle".into())));
    return_jstring(env, out)
}

#[no_mangle]
pub extern "system" fn Java_com_s3hive_app_core_S3HiveNative_nativeGetObjectBytes(
    mut env: JNIEnv,
    _class: JClass,
    handle: jlong,
    bucket: JString,
    key: JString,
) -> jbyteArray {
    let b = read_jstring(&mut env, bucket);
    let k = read_jstring(&mut env, key);
    let Some(h) = (unsafe { handle_ref(handle) }) else {
        return std::ptr::null_mut();
    };
    match h.get_object_bytes(&b, &k) {
        Ok(bytes) => env
            .byte_array_from_slice(&bytes)
            .map(|a| a.into_raw())
            .unwrap_or(std::ptr::null_mut()),
        Err(_) => std::ptr::null_mut(),
    }
}

#[no_mangle]
pub extern "system" fn Java_com_s3hive_app_core_S3HiveNative_nativeDeleteObjectJson(
    mut env: JNIEnv,
    _class: JClass,
    handle: jlong,
    bucket: JString,
    key: JString,
) -> jstring {
    let b = read_jstring(&mut env, bucket);
    let k = read_jstring(&mut env, key);
    let out = unsafe { handle_ref(handle) }
        .map(|h| h.delete_object_json(&b, &k))
        .unwrap_or_else(|| encode_envelope::<()>(Err("null handle".into())));
    return_jstring(env, out)
}

#[no_mangle]
pub extern "system" fn Java_com_s3hive_app_core_S3HiveNative_nativeCreateBucketJson(
    mut env: JNIEnv,
    _class: JClass,
    handle: jlong,
    name: JString,
    visibility: JString,
    group_id: JString,
) -> jstring {
    let n = read_jstring(&mut env, name);
    let vis = read_jstring(&mut env, visibility);
    let gid = read_jstring(&mut env, group_id);
    let out = unsafe { handle_ref(handle) }
        .map(|h| h.create_bucket_in_hive(&n, &vis, &gid))
        .unwrap_or_else(|| encode_envelope::<()>(Err("null handle".into())));
    return_jstring(env, out)
}

#[no_mangle]
pub extern "system" fn Java_com_s3hive_app_core_S3HiveNative_nativeCreateFolderJson(
    mut env: JNIEnv,
    _class: JClass,
    handle: jlong,
    bucket: JString,
    path: JString,
    scope: JString,
) -> jstring {
    let b = read_jstring(&mut env, bucket);
    let p = read_jstring(&mut env, path);
    let sc = read_jstring(&mut env, scope);
    let out = unsafe { handle_ref(handle) }
        .map(|h| h.create_folder_json(&b, &p, &sc))
        .unwrap_or_else(|| encode_envelope::<()>(Err("null handle".into())));
    return_jstring(env, out)
}

#[no_mangle]
pub extern "system" fn Java_com_s3hive_app_core_S3HiveNative_nativeCreateGroupJson(
    mut env: JNIEnv,
    _class: JClass,
    handle: jlong,
    name: JString,
    passphrase: JString,
    bucket: JString,
) -> jstring {
    let n = read_jstring(&mut env, name);
    let p = read_jstring(&mut env, passphrase);
    let b = read_jstring(&mut env, bucket);
    let out = unsafe { handle_ref(handle) }
        .map(|h| h.create_group_json(&n, &p, &b))
        .unwrap_or_else(|| encode_envelope::<()>(Err("null handle".into())));
    return_jstring(env, out)
}

#[no_mangle]
pub extern "system" fn Java_com_s3hive_app_core_S3HiveNative_nativeJoinGroupJson(
    mut env: JNIEnv,
    _class: JClass,
    handle: jlong,
    name: JString,
    passphrase: JString,
    peer_hint: JString,
) -> jstring {
    let n = read_jstring(&mut env, name);
    let p = read_jstring(&mut env, passphrase);
    let hint = read_jstring(&mut env, peer_hint);
    let out = unsafe { handle_ref(handle) }
        .map(|h| h.join_group_passphrase(&n, &p, &hint))
        .unwrap_or_else(|| encode_envelope::<()>(Err("null handle".into())));
    return_jstring(env, out)
}

#[no_mangle]
pub extern "system" fn Java_com_s3hive_app_core_S3HiveNative_nativeJoinGroupMagnetJson(
    mut env: JNIEnv,
    _class: JClass,
    handle: jlong,
    magnet_uri: JString,
) -> jstring {
    let m = read_jstring(&mut env, magnet_uri);
    let out = unsafe { handle_ref(handle) }
        .map(|h| h.join_group_magnet(&m))
        .unwrap_or_else(|| encode_envelope::<()>(Err("null handle".into())));
    return_jstring(env, out)
}

#[no_mangle]
pub extern "system" fn Java_com_s3hive_app_core_S3HiveNative_nativeSyncAllGroupsJson(
    env: JNIEnv,
    _class: JClass,
    handle: jlong,
) -> jstring {
    let out = unsafe { handle_ref(handle) }
        .map(|h| h.sync_all_groups())
        .unwrap_or_else(|| encode_envelope::<()>(Err("null handle".into())));
    return_jstring(env, out)
}

#[no_mangle]
pub extern "system" fn Java_com_s3hive_app_core_S3HiveNative_nativeSetGroupQuotaJson(
    mut env: JNIEnv,
    _class: JClass,
    handle: jlong,
    group_id: JString,
    quota_mb: jlong,
) -> jstring {
    let gid = read_jstring(&mut env, group_id);
    let out = unsafe { handle_ref(handle) }
        .map(|h| h.set_group_quota_mb(&gid, quota_mb.max(0) as u64))
        .unwrap_or_else(|| encode_envelope::<()>(Err("null handle".into())));
    return_jstring(env, out)
}

#[no_mangle]
pub extern "system" fn Java_com_s3hive_app_core_S3HiveNative_nativeGetVaultJson(
    env: JNIEnv,
    _class: JClass,
    handle: jlong,
) -> jstring {
    let out = unsafe { handle_ref(handle) }
        .map(|h| h.vault_json())
        .unwrap_or_else(|| encode_envelope::<()>(Err("null handle".into())));
    return_jstring(env, out)
}

#[no_mangle]
pub extern "system" fn Java_com_s3hive_app_core_S3HiveNative_nativeLinkUserIdentityJson(
    mut env: JNIEnv,
    _class: JClass,
    handle: jlong,
    uri_or_phrase: JString,
) -> jstring {
    let raw = read_jstring(&mut env, uri_or_phrase);
    let out = unsafe { handle_ref(handle) }
        .map(|h| h.link_user_identity(&raw))
        .unwrap_or_else(|| encode_envelope::<()>(Err("null handle".into())));
    return_jstring(env, out)
}

#[no_mangle]
pub extern "system" fn Java_com_s3hive_app_core_S3HiveNative_nativeCreateSnapshotJson(
    mut env: JNIEnv,
    _class: JClass,
    handle: jlong,
    label: JString,
    retention_days: jint,
) -> jstring {
    let lbl = read_jstring(&mut env, label);
    let out = unsafe { handle_ref(handle) }
        .map(|h| h.create_snapshot_json(&lbl, retention_days.max(1) as u32))
        .unwrap_or_else(|| encode_envelope::<()>(Err("null handle".into())));
    return_jstring(env, out)
}

#[no_mangle]
pub extern "system" fn Java_com_s3hive_app_core_S3HiveNative_nativeRestoreSnapshotJson(
    mut env: JNIEnv,
    _class: JClass,
    handle: jlong,
    snapshot_id: JString,
) -> jstring {
    let sid = read_jstring(&mut env, snapshot_id);
    let out = unsafe { handle_ref(handle) }
        .map(|h| h.restore_snapshot_json(&sid))
        .unwrap_or_else(|| encode_envelope::<()>(Err("null handle".into())));
    return_jstring(env, out)
}

#[no_mangle]
pub extern "system" fn Java_com_s3hive_app_core_S3HiveNative_nativeRunMaintenanceJson(
    env: JNIEnv,
    _class: JClass,
    handle: jlong,
) -> jstring {
    let out = unsafe { handle_ref(handle) }
        .map(|h| h.run_background_maintenance())
        .unwrap_or_else(|| encode_envelope::<()>(Err("null handle".into())));
    return_jstring(env, out)
}

#[no_mangle]
pub extern "system" fn Java_com_s3hive_app_core_S3HiveNative_nativeSimulateErasureJson(
    env: JNIEnv,
    _class: JClass,
    total_peers: jint,
    data_shards_k: jint,
    peer_availability_pct: jint,
    heterogeneous: jboolean,
) -> jstring {
    let out = simulate_erasure_json(
        total_peers.max(2) as usize,
        data_shards_k.max(1) as usize,
        peer_availability_pct.clamp(5, 100) as f64,
        heterogeneous != 0,
    );
    return_jstring(env, out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(s: String) -> serde_json::Value {
        serde_json::from_str(&s).expect("valid JSON envelope")
    }

    #[test]
    fn android_core_full_lifecycle_upload_vault_qr_identity_linking_snapshots_and_sim() {
        let dir = std::env::temp_dir().join(format!(
            "s3hive-android-test-{}",
            chrono::Utc::now().timestamp_nanos_opt().unwrap_or(1)
        ));
        let h = AndroidHiveHandle::boot(
            dir.to_string_lossy().to_string(),
            "android-pixel-9".into(),
            "android-test-secret".into(),
            16_384,
        )
        .expect("boot Android core");

        // 1. Power & role telemetry
        let pwr = parse(h.update_mobile_power(true, true, 92));
        assert_eq!(pwr["ok"], true);
        assert_eq!(pwr["data"]["device_profile"]["storage_role"], "mobile");

        let st = parse(h.status_json());
        assert_eq!(st["ok"], true);
        assert_eq!(st["data"]["device_label"], "Android");

        // 2. Upload Private Lockbox note & verify device badge + byte-exact readback
        let put = parse(h.put_object_json(
            "my-hive",
            "docs/secret.txt",
            "text/plain",
            "private_vault",
            b"Encrypted directly on Android!".to_vec(),
        ));
        assert_eq!(put["ok"], true);
        assert_eq!(put["data"]["uploaded_from_device"], "Android");
        let got = h.get_object_bytes("my-hive", "docs/secret.txt").unwrap();
        assert_eq!(got, b"Encrypted directly on Android!");

        // 3. Option A zero-loss User Identity linking via s3fly://identity QR URI
        let target_vault = s3_fly_core::PersonalVaultKey::generate();
        let uri =
            s3_fly_core::UserIdentityLink::encode("Samarth", target_vault.recovery_phrase());
        let linked = parse(h.link_user_identity(&uri));
        assert_eq!(linked["ok"], true);
        assert_eq!(linked["data"]["vault"]["owner_id"], target_vault.owner_id());
        assert_eq!(linked["data"]["migrated_private_files"], 1);

        // Pre-existing Private Lockbox file remains 100% readable after linking!
        let got_after = h.get_object_bytes("my-hive", "docs/secret.txt").unwrap();
        assert_eq!(got_after, b"Encrypted directly on Android!");

        // 4. WORM snapshot create + delete + restore + decrypt verification!
        let snap = parse(h.create_snapshot_json("Pixel Backup", 30));
        assert_eq!(snap["ok"], true);
        let snap_id = snap["data"]["snapshot_id"].as_str().unwrap().to_string();
        let _ = parse(h.delete_object_json("my-hive", "docs/secret.txt"));
        assert!(h.get_object_bytes("my-hive", "docs/secret.txt").is_err());
        let restored = parse(h.restore_snapshot_json(&snap_id));
        assert_eq!(restored["ok"], true);
        let got_restored = h.get_object_bytes("my-hive", "docs/secret.txt").unwrap();
        assert_eq!(got_restored, b"Encrypted directly on Android!");

        // 5. Availability simulation
        let sim = parse(simulate_erasure_json(6, 3, 85.0, true));
        assert_eq!(sim["ok"], true);
        assert!(sim["data"]["read_availability_percent"].as_f64().unwrap() > 99.0);

        drop(h);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
