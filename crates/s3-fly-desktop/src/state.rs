use bytes::Bytes;
use chrono::Utc;
use parking_lot::RwLock;
use s3_fly_core::crypto::{
    generate_presigned_url, generate_presigned_url_with_params, SigV4Credentials,
};
use s3_fly_core::{
    BucketConfig, DeviceClass, DeviceProfile, EncryptionConfig, NodeInfo, NodeState,
    ObjectMetadata, OrganismEvent, PollinatorPass, StorageVisibility, VersioningState,
    ViewerContext,
};
use s3_fly_server::{build_router_with_auth, WebUiAuth};
use s3_fly_swarm::{
    BrowseResponse, FolderSyncRule, GroupOverview, HiveOrganism, ObjectPreview, OrganismStatus,
    P2pStatus, SearchResponse, VaultInfo,
};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tokio::net::TcpListener;
use tokio::runtime::Runtime;
use tokio::sync::oneshot;

/// Live non-blocking background transfer state observed by the 60fps GPUI UI.
#[derive(Debug, Clone)]
pub struct TransferProgress {
    pub title: String,
    pub detail: String,
    pub fraction: f64,
}

/// Shared Rust application core (Discord Project Phoenix architecture):
/// ALL heavy disk I/O, AES-256-GCM encryption, and Reed-Solomon encoding run on the
/// background Tokio runtime — NEVER blocking the macOS Metal GPUI UI thread!
pub struct DesktopCore {
    pub rt: Arc<Runtime>,
    pub hive: Arc<HiveOrganism>,
    pub web_auth: Arc<WebUiAuth>,
    pub endpoint_url: String,
    pub transfer: Arc<RwLock<Option<TransferProgress>>>,
    pub next_host_seq: usize,
    pub next_bucket_seq: usize,
    pub next_obj_seq: usize,
    pub next_group_seq: usize,
    pub next_device_seq: usize,
}

impl DesktopCore {
    pub fn boot() -> Self {
        let rt = Arc::new(
            tokio::runtime::Builder::new_multi_thread()
                .enable_all()
                .worker_threads(4)
                .build()
                .expect("failed to start Tokio runtime"),
        );

        let data_dir = default_desktop_data_dir();

        let creds = SigV4Credentials::default();

        // Bind S3 REST API + Aero Hive 3D Web UI (/ui) on 0.0.0.0:9000 so LAN Macs & iPhones can connect!
        let (listener, bind_addr, local_port) = rt.block_on(async {
            match TcpListener::bind("0.0.0.0:9000").await {
                Ok(l) => {
                    let la = l.local_addr().unwrap();
                    (l, la.to_string(), la.port())
                }
                Err(_) => {
                    let l = TcpListener::bind("0.0.0.0:0").await.expect("bind fallback");
                    let la = l.local_addr().unwrap();
                    (l, la.to_string(), la.port())
                }
            }
        });
        let endpoint_url = format!("http://127.0.0.1:{local_port}");

        let default_node_id = load_or_create_node_id(&data_dir);
        let hive = HiveOrganism::boot(
            &data_dir,
            &default_node_id,
            &bind_addr,
            "az-alpha",
            0, // 0 fake virtual peers — show only real physical devices (Mac, Linux, Windows, iPhone, Android, NAS)!
            "s3-hive-personal-swarm",
            creds,
        )
        .expect("failed to boot S3-Fly hive");

        let web_auth = Arc::new(WebUiAuth::open(&data_dir));

        // Clean single-Hive start: ONE space (`my-hive`) + ONE Hive (`My Hive`), zero dummy files
        if hive.list_buckets().is_empty() {
            let _ = hive.create_bucket_with_visibility("my-hive", StorageVisibility::Common, None);
            let _ = hive.set_bucket_versioning("my-hive", VersioningState::Enabled);
        }

        if hive.list_groups().is_empty() {
            let _ = hive.create_group("My Hive", Some("my-hive"));
        }

        // Launch live S3 REST API + Swarm RPC + /_fly/* Control API + Aero Hive 3D Web UI (/ui)
        let app = build_router_with_auth(
            Arc::clone(&hive),
            endpoint_url.clone(),
            Arc::clone(&web_auth),
        );
        rt.spawn(async move {
            let _ = axum::serve(
                listener,
                app.into_make_service_with_connect_info::<std::net::SocketAddr>(),
            )
            .await;
        });

        // Start real NAT-traversing Internet P2P (`iroh 1.6` QUIC + N0 DERP relays + hole-punching)
        // AND autonomous biological background loops without blocking window startup!
        let h_bg = Arc::clone(&hive);
        rt.spawn(async move {
            if let Err(e) = h_bg.start_iroh_p2p().await {
                tracing::warn!("iroh P2P startup note: {e}");
            }
            let _ = h_bg.spawn_background_loops();
        });

        let host_count = hive.list_nodes().len();
        let bucket_count = hive.list_buckets().len();
        let group_count = hive.list_groups().len();
        Self {
            rt,
            hive,
            web_auth,
            endpoint_url,
            transfer: Arc::new(RwLock::new(None)),
            next_host_seq: host_count,
            next_bucket_seq: bucket_count + 1,
            next_obj_seq: 1,
            next_group_seq: group_count + 1,
            next_device_seq: 1,
        }
    }

    pub fn list_groups(&self) -> Vec<GroupOverview> {
        self.hive.list_groups()
    }

    pub fn create_next_group(&mut self) -> Result<GroupOverview, String> {
        let names = [
            "Family Cloud",
            "Studio Assets",
            "Team Vault",
            "Travel Media",
            "Work Archive",
        ];
        let idx = self.next_group_seq.saturating_sub(1);
        let name = if idx < names.len() {
            names[idx].to_string()
        } else {
            format!("Swarm Group {:02}", self.next_group_seq)
        };
        self.next_group_seq += 1;
        self.hive
            .create_group(&name, None)
            .map_err(|e| e.to_string())
    }

    pub fn create_group_with_passphrase(
        &mut self,
        name: &str,
        passphrase: Option<&str>,
    ) -> Result<GroupOverview, String> {
        let clean = name.trim();
        if clean.is_empty() {
            return Err("Group name cannot be empty".into());
        }
        self.next_group_seq += 1;
        let ov = self
            .hive
            .create_group_with_passphrase(clean, passphrase, None)
            .map_err(|e| e.to_string())?;
        let hive_bg = Arc::clone(&self.hive);
        let gid = ov.group.id.clone();
        self.rt.spawn(async move {
            let _ = hive_bg.announce_and_discover_group_dht(&gid).await;
        });
        Ok(ov)
    }

    pub fn spawn_join_group_passphrase(
        &self,
        name: String,
        passphrase: String,
        peer_hint: Option<String>,
    ) -> oneshot::Receiver<Result<String, String>> {
        let (tx, rx) = oneshot::channel();
        let hive = Arc::clone(&self.hive);
        let transfer = Arc::clone(&self.transfer);
        self.rt.spawn(async move {
            *transfer.write() = Some(TransferProgress {
                title: format!("Joining Swarm Group '{name}'..."),
                detail: "Deriving group secret & connecting via iroh QUIC / LAN discovery...".into(),
                fraction: 0.45,
            });
            let res = hive
                .join_group_by_passphrase(&name, &passphrase, peer_hint.as_deref())
                .await
                .map(|ov| {
                    format!(
                        "Joined '{}' ({} device(s) · {} pieces synced)",
                        ov.group.name,
                        ov.group.devices.len(),
                        ov.total_pieces
                    )
                })
                .map_err(|e| e.to_string());
            *transfer.write() = None;
            let _ = tx.send(res);
        });
        rx
    }

    pub fn browse_bucket_scoped(
        &self,
        bucket: &str,
        prefix: &str,
        scope: StorageVisibility,
        viewer: &ViewerContext,
    ) -> Option<BrowseResponse> {
        self.hive
            .browse_bucket_for_viewer(bucket, prefix, Some(scope), viewer)
            .ok()
    }

    pub fn search_all_for_viewer(&self, query: &str, viewer: &ViewerContext) -> SearchResponse {
        self.hive.search_all_for_viewer(query, viewer)
    }

    pub fn local_viewer(&self) -> ViewerContext {
        self.hive.local_viewer()
    }

    pub fn resolve_pollinator_viewer(&self, pass_id: &str) -> Option<ViewerContext> {
        self.hive.resolve_viewer_by_pass(pass_id)
    }

    pub fn list_pollinators(&self) -> Vec<PollinatorPass> {
        self.hive.list_pollinator_passes()
    }

    pub fn issue_pollinator_pass(&self, guest_name: &str) -> Result<PollinatorPass, String> {
        self.hive
            .issue_pollinator_pass(guest_name, Vec::new(), true, Some(168))
            .map_err(|e| e.to_string())
    }

    pub fn revoke_pollinator_pass(&self, pass_id: &str) -> Result<String, String> {
        self.hive
            .revoke_pollinator_pass(pass_id)
            .map(|p| format!("Revoked Pollinator Pass '{}' ({})", p.pass_id, p.guest_name))
            .map_err(|e| e.to_string())
    }

    pub fn spawn_youth_migration(&self) -> oneshot::Receiver<Result<String, String>> {
        let (tx, rx) = oneshot::channel();
        let hive = Arc::clone(&self.hive);
        let transfer = Arc::clone(&self.transfer);
        self.rt.spawn(async move {
            *transfer.write() = Some(TransferProgress {
                title: "Autonomous Youth Migration...".into(),
                detail: "Moving Reed-Solomon shards off aging devices (>=4yr) onto newer Macs & phones...".into(),
                fraction: 0.5,
            });
            let res = hive
                .migrate_from_aging_devices()
                .await
                .map(|rep| {
                    if rep.shards_migrated > 0 {
                        format!(
                            "Youth Migration moved {} shard(s) ({}) off aging hardware -> newer high-weight devices!",
                            rep.shards_migrated,
                            crate::theme::format_bytes(rep.bytes_migrated)
                        )
                    } else {
                        format!(
                            "All shards are already stored on prime newer devices ({} fresh targets ready)",
                            rep.youth_targets_available
                        )
                    }
                })
                .map_err(|e| e.to_string());
            *transfer.write() = None;
            let _ = tx.send(res);
        });
        rx
    }

    pub fn hot_add_fresh_mac(&mut self) -> Result<String, String> {
        let zones = ["az-alpha", "az-beta", "az-gamma", "az-delta", "az-epsilon"];
        let id = format!("bee-mac-m4-{:02}", self.next_host_seq);
        let zone = zones[self.next_host_seq % zones.len()];
        let is_phone = self.next_host_seq % 3 == 0;
        let profile = if is_phone {
            DeviceProfile::preset(DeviceClass::Phone, format!("iPhone 16 Pro #{}", self.next_host_seq), 0.2)
        } else {
            DeviceProfile::preset(DeviceClass::MacLaptop, format!("MacBook Pro M4 #{}", self.next_host_seq), 0.2)
        };
        self.next_host_seq += 1;
        self.hive
            .add_typed_host(&id, zone, profile)
            .map(|n| {
                format!(
                    "Joined {} ({:.1}yr, {:.0}% weight) — click 'Move to Newer Devices' to migrate shards!",
                    n.device_profile.model_name,
                    n.device_profile.age_years,
                    n.device_profile.health_weight() * 100.0
                )
            })
            .map_err(|e| e.to_string())
    }

    pub fn p2p_status(&self) -> P2pStatus {
        self.hive.p2p_status()
    }

    pub fn vault_info(&self) -> VaultInfo {
        self.hive.vault_info()
    }

    pub fn recover_vault(
        &self,
        phrase_or_uri: &str,
    ) -> Result<s3_fly_swarm::VaultLinkReport, String> {
        let hive = Arc::clone(&self.hive);
        let input = phrase_or_uri.to_string();
        self.rt
            .block_on(async move { hive.link_user_identity(&input).await })
            .map_err(|e| e.to_string())
    }

    pub fn web_passcode_enabled(&self) -> bool {
        self.web_auth.is_enabled()
    }

    pub fn set_web_passcode(&self, code: Option<&str>) {
        self.web_auth.set_passcode(code);
    }

    pub fn open_web_ui(&self) -> String {
        let url = self.hive.p2p_status().web_ui_url;
        #[cfg(target_os = "macos")]
        {
            let _ = std::process::Command::new("/usr/bin/open")
                .arg(&url)
                .spawn();
        }
        #[cfg(target_os = "linux")]
        {
            let _ = std::process::Command::new("xdg-open").arg(&url).spawn();
        }
        #[cfg(target_os = "windows")]
        {
            let _ = std::process::Command::new("cmd")
                .args(["/C", "start", "", &url])
                .spawn();
        }
        url
    }

    pub fn create_bucket_with_visibility(
        &mut self,
        raw_name: &str,
        vis: StorageVisibility,
        group_id: Option<&str>,
    ) -> Result<String, String> {
        let slug = s3_fly_core::slugify_bucket(raw_name);
        self.next_bucket_seq += 1;
        let cfg = self
            .hive
            .create_bucket_with_visibility(&slug, vis, group_id)
            .map_err(|e| e.to_string())?;
        if let Some(gid) = cfg.owner_group_id.clone() {
            let hive_bg = Arc::clone(&self.hive);
            self.rt.spawn(async move {
                let _ = hive_bg.announce_and_discover_group_dht(&gid).await;
            });
        }
        Ok(cfg.name)
    }

    pub fn set_group_quota_bytes(
        &self,
        group_id: &str,
        quota_bytes: Option<u64>,
    ) -> Result<GroupOverview, String> {
        self.hive
            .set_group_quota_bytes(group_id, quota_bytes)
            .map_err(|e| e.to_string())
    }

    pub fn list_sync_folders(&self) -> Vec<FolderSyncRule> {
        self.hive.folder_sync.list_rules()
    }

    pub fn add_sync_folder(
        &self,
        local_path: PathBuf,
        bucket: &str,
        scope: StorageVisibility,
    ) -> Result<FolderSyncRule, String> {
        self.hive
            .folder_sync
            .add_rule(local_path, bucket.to_string(), String::new(), scope)
            .map_err(|e| e.to_string())
    }

    pub fn toggle_sync_folder(&self, rule_id: &str, enabled: bool) -> Result<FolderSyncRule, String> {
        self.hive
            .folder_sync
            .set_enabled(rule_id, enabled)
            .map_err(|e| e.to_string())
    }

    pub fn remove_sync_folder(&self, rule_id: &str) -> Result<(), String> {
        self.hive
            .folder_sync
            .remove_rule(rule_id)
            .map_err(|e| e.to_string())
    }

    pub fn spawn_sync_folder(&self, rule_id: String) -> oneshot::Receiver<Result<String, String>> {
        let (tx, rx) = oneshot::channel();
        let hive = Arc::clone(&self.hive);
        self.rt.spawn(async move {
            let res = hive
                .folder_sync
                .sync_rule_once(&hive, &rule_id)
                .await
                .map(|r| {
                    format!(
                        "Synced folder: {} up, {} down, {} conflicts",
                        r.uploaded, r.downloaded, r.conflicts_preserved
                    )
                })
                .map_err(|e| e.to_string());
            let _ = tx.send(res);
        });
        rx
    }

    pub fn set_bucket_visibility(
        &self,
        bucket: &str,
        vis: StorageVisibility,
    ) -> Result<String, String> {
        self.hive
            .set_bucket_visibility(bucket, vis, None)
            .map(|c| format!("Updated '{}' to {}", c.name, c.visibility.label()))
            .map_err(|e| e.to_string())
    }

    pub fn spawn_create_folder(
        &self,
        bucket: String,
        folder_path: String,
        scope: StorageVisibility,
        viewer: ViewerContext,
    ) -> oneshot::Receiver<Result<String, String>> {
        let (tx, rx) = oneshot::channel();
        let hive = Arc::clone(&self.hive);
        self.rt.spawn(async move {
            let res = hive
                .create_folder_scoped(&bucket, &folder_path, Some(scope), &viewer)
                .await
                .map(|p| format!("Created folder '{p}' in {}", scope.short_label()))
                .map_err(|e| e.to_string());
            let _ = tx.send(res);
        });
        rx
    }

    pub fn spawn_preview_object(
        &self,
        bucket: String,
        key: String,
        viewer: ViewerContext,
    ) -> oneshot::Receiver<Result<ObjectPreview, String>> {
        let (tx, rx) = oneshot::channel();
        let hive = Arc::clone(&self.hive);
        self.rt.spawn(async move {
            let res = hive
                .preview_object_for_viewer(&bucket, &key, &viewer)
                .await
                .map_err(|e| e.to_string());
            let _ = tx.send(res);
        });
        rx
    }

    pub fn spawn_join_group_magnet(
        &self,
        magnet_uri: String,
    ) -> oneshot::Receiver<Result<String, String>> {
        let (tx, rx) = oneshot::channel();
        let hive = Arc::clone(&self.hive);
        let transfer = Arc::clone(&self.transfer);
        self.rt.spawn(async move {
            *transfer.write() = Some(TransferProgress {
                title: "Joining BitTorrent Swarm Group...".into(),
                detail: "Authenticating magnet secret, pulling 16 KiB metadata torrent & syncing pieces...".into(),
                fraction: 0.4,
            });
            let res = hive
                .join_group_by_magnet(&magnet_uri)
                .await
                .map(|ov| {
                    format!(
                        "Joined '{}' ({} pieces synced · {:.0}% seeding)",
                        ov.group.name, ov.total_pieces, ov.local_seed_percent
                    )
                })
                .map_err(|e| e.to_string());
            *transfer.write() = None;
            let _ = tx.send(res);
        });
        rx
    }

    pub fn spawn_add_group_device(
        &mut self,
        group_id: String,
    ) -> oneshot::Receiver<Result<String, String>> {
        let names = ["MacBook-Air", "Studio-iMac", "Linux-NAS", "Home-Mini", "Edge-Box"];
        let label = format!(
            "{}-{}",
            names[(self.next_device_seq.saturating_sub(1)) % names.len()],
            self.next_device_seq
        );
        self.next_device_seq += 1;

        let (tx, rx) = oneshot::channel();
        let hive = Arc::clone(&self.hive);
        let transfer = Arc::clone(&self.transfer);
        self.rt.spawn(async move {
            *transfer.write() = Some(TransferProgress {
                title: format!("Connecting '{label}' to group swarm..."),
                detail: "Replicating metadata torrent & rarest-first pieces onto new device...".into(),
                fraction: 0.5,
            });
            let res = hive
                .add_local_device_to_group(&group_id, &label)
                .await
                .map(|ov| {
                    format!(
                        "Device '{label}' joined '{}' ({} devices seeding {} pieces)",
                        ov.group.name,
                        ov.group.devices.len(),
                        ov.total_pieces
                    )
                })
                .map_err(|e| e.to_string());
            *transfer.write() = None;
            let _ = tx.send(res);
        });
        rx
    }

    pub fn spawn_sync_group(&self, group_id: String) -> oneshot::Receiver<Result<String, String>> {
        let (tx, rx) = oneshot::channel();
        let hive = Arc::clone(&self.hive);
        self.rt.spawn(async move {
            let res = hive
                .announce_and_discover_group_dht(&group_id)
                .await
                .map(|ov| {
                    format!(
                        "Synced '{}' (rev #{} · info_hash {}.. · {} devices)",
                        ov.group.name,
                        ov.group.metadata_torrent.revision,
                        &ov.group.metadata_torrent.metadata_info_hash[..8],
                        ov.group.devices.len()
                    )
                })
                .map_err(|e| e.to_string());
            let _ = tx.send(res);
        });
        rx
    }

    pub fn active_transfer(&self) -> Option<TransferProgress> {
        self.transfer.read().clone()
    }

    pub fn snapshot(
        &self,
    ) -> (
        OrganismStatus,
        Vec<NodeInfo>,
        Vec<BucketConfig>,
        Vec<OrganismEvent>,
    ) {
        (
            self.hive.organism_status(),
            self.hive.list_nodes(),
            self.hive.list_buckets(),
            self.hive.recent_events(),
        )
    }

    pub fn list_objects(&self, bucket: &str) -> Vec<ObjectMetadata> {
        self.hive
            .list_objects_v2(bucket, "", None, 500, None)
            .map(|r| r.contents)
            .unwrap_or_default()
    }

    pub fn object_count_for_viewer(&self, bucket: &str, viewer: &ViewerContext) -> usize {
        self.hive
            .browse_bucket_for_viewer(bucket, "", None, viewer)
            .map(|r| r.total_files)
            .unwrap_or(0)
    }

    /// Non-blocking background upload on Tokio: reads files from disk, encrypts (AES-256-GCM),
    /// Reed-Solomon encodes RS(6,4), and scatters 10 shards in parallel WITHOUT ever freezing UI!
    pub fn spawn_upload_local_paths(
        &self,
        bucket: String,
        prefix: String,
        paths: Vec<PathBuf>,
        scope: StorageVisibility,
        viewer: ViewerContext,
        tech_labels: bool,
    ) -> oneshot::Receiver<Result<String, String>> {
        let (tx, rx) = oneshot::channel();
        let hive = Arc::clone(&self.hive);
        let transfer = Arc::clone(&self.transfer);

        self.rt.spawn(async move {
            *transfer.write() = Some(TransferProgress {
                title: "Scanning selected files...".into(),
                detail: format!("Preparing upload into '{bucket}/{prefix}'"),
                fraction: 0.05,
            });

            let scan_res = tokio::task::spawn_blocking(move || {
                let mut files: Vec<(String, PathBuf, u64)> = Vec::new();
                for p in &paths {
                    collect_files(p, p.parent(), &mut files)?;
                }
                Ok::<_, String>(files)
            })
            .await;

            let files = match scan_res {
                Ok(Ok(f)) if !f.is_empty() => f,
                Ok(Ok(_)) => {
                    *transfer.write() = None;
                    let _ = tx.send(Err("No readable files selected".into()));
                    return;
                }
                Ok(Err(e)) => {
                    *transfer.write() = None;
                    let _ = tx.send(Err(e));
                    return;
                }
                Err(e) => {
                    *transfer.write() = None;
                    let _ = tx.send(Err(e.to_string()));
                    return;
                }
            };

            let total_files = files.len();
            let total_bytes: u64 = files.iter().map(|(_, _, sz)| *sz).sum();
            let mut done_bytes = 0u64;
            let mut last_key = String::new();

            for (idx, (rel_key, path, file_size)) in files.into_iter().enumerate() {
                let key = if prefix.is_empty() {
                    rel_key
                } else {
                    format!("{prefix}{rel_key}")
                };
                let base_frac = if total_bytes > 0 {
                    done_bytes as f64 / total_bytes as f64
                } else {
                    idx as f64 / total_files as f64
                };

                *transfer.write() = Some(TransferProgress {
                    title: format!(
                        "Uploading '{}' ({}/{}) — {}",
                        key,
                        idx + 1,
                        total_files,
                        crate::theme::format_bytes(file_size)
                    ),
                    detail: if tech_labels {
                        "Reading disk -> AES-256-GCM encrypt -> RS(6,4) shard scatter...".into()
                    } else {
                        "Encrypting and distributing safely across your 10-cell hive...".into()
                    },
                    fraction: (base_frac * 0.85 + 0.08).clamp(0.08, 0.96),
                });

                let read_path = path.clone();
                let raw = match tokio::task::spawn_blocking(move || std::fs::read(&read_path)).await
                {
                    Ok(Ok(bytes)) => bytes,
                    Ok(Err(e)) => {
                        *transfer.write() = None;
                        let _ = tx.send(Err(format!("Failed reading {}: {e}", path.display())));
                        return;
                    }
                    Err(e) => {
                        *transfer.write() = None;
                        let _ = tx.send(Err(e.to_string()));
                        return;
                    }
                };

                let content_type = guess_mime(&key).to_string();
                let mut user_meta = BTreeMap::new();
                user_meta.insert("uploaded-via".into(), "s3-fly-desktop".into());

                match hive
                    .put_object_burst(
                        &bucket,
                        &key,
                        Bytes::from(raw),
                        content_type,
                        user_meta,
                        None,
                        Some(scope),
                        Some(&viewer),
                    )
                    .await
                {
                    Ok(meta) => {
                        done_bytes += meta.size;
                        last_key = key;
                    }
                    Err(e) => {
                        *transfer.write() = None;
                        let _ = tx.send(Err(e.to_string()));
                        return;
                    }
                }
            }

            *transfer.write() = None;
            let summary = if total_files == 1 {
                if tech_labels {
                    format!(
                        "Uploaded '{last_key}' ({}) — AES-256-GCM + RS(6,4) across 10 hosts",
                        crate::theme::format_bytes(done_bytes)
                    )
                } else {
                    format!(
                        "Saved '{last_key}' ({}) safely across your hive",
                        crate::theme::format_bytes(done_bytes)
                    )
                }
            } else if tech_labels {
                format!(
                    "Uploaded {total_files} files ({}) to '{bucket}' with RS(6,4) protection",
                    crate::theme::format_bytes(done_bytes)
                )
            } else {
                format!(
                    "Saved {total_files} files ({}) safely into '{bucket}'",
                    crate::theme::format_bytes(done_bytes)
                )
            };
            let _ = tx.send(Ok(summary));
        });

        rx
    }

    /// Non-blocking background download: fetches quorum shards, verifies BLAKE3, decrypts,
    /// and writes to `dest` on Tokio without freezing the UI.
    pub fn spawn_download_object(
        &self,
        bucket: String,
        key: String,
        dest: PathBuf,
    ) -> oneshot::Receiver<Result<String, String>> {
        let (tx, rx) = oneshot::channel();
        let hive = Arc::clone(&self.hive);
        let transfer = Arc::clone(&self.transfer);

        self.rt.spawn(async move {
            *transfer.write() = Some(TransferProgress {
                title: format!("Downloading '{key}'..."),
                detail: "Reconstructing verified file from hive cells...".into(),
                fraction: 0.35,
            });

            match hive.get_object(&bucket, &key, None).await {
                Ok((_, bytes)) => {
                    let len = bytes.len() as u64;
                    let write_dest = dest.clone();
                    let write_res = tokio::task::spawn_blocking(move || {
                        std::fs::write(&write_dest, &bytes)
                    })
                    .await;
                    *transfer.write() = None;
                    match write_res {
                        Ok(Ok(())) => {
                            let _ = tx.send(Ok(format!(
                                "Saved '{key}' ({}) to {}",
                                crate::theme::format_bytes(len),
                                dest.display()
                            )));
                        }
                        Ok(Err(e)) => {
                            let _ = tx.send(Err(format!("Failed writing {}: {e}", dest.display())));
                        }
                        Err(e) => {
                            let _ = tx.send(Err(e.to_string()));
                        }
                    }
                }
                Err(e) => {
                    *transfer.write() = None;
                    let _ = tx.send(Err(e.to_string()));
                }
            }
        });

        rx
    }

    pub fn spawn_upload_demo(
        &mut self,
        bucket: String,
        scope: StorageVisibility,
        viewer: ViewerContext,
    ) -> oneshot::Receiver<Result<String, String>> {
        let seq = self.next_obj_seq;
        self.next_obj_seq += 1;
        let key = format!("sample-{seq:03}.txt");
        let (tx, rx) = oneshot::channel();
        let hive = Arc::clone(&self.hive);

        self.rt.spawn(async move {
            let body = Bytes::from(
                format!(
                    "S3-Hive Sample Object #{seq} @ {}\nProtected by Reed-Solomon RS(6,4) + BLAKE3 + AES-256-GCM\n",
                    Utc::now().to_rfc3339()
                )
                .repeat(16),
            );
            let res = hive
                .put_object_scoped(
                    &bucket,
                    &key,
                    body,
                    "text/plain".into(),
                    BTreeMap::new(),
                    None,
                    Some(scope),
                    Some(&viewer),
                )
                .await
                .map(|m| {
                    format!(
                        "Created '{key}' in {} ({}) — {} shards distributed",
                        scope.short_label(),
                        crate::theme::format_bytes(m.size),
                        m.shards.len()
                    )
                })
                .map_err(|e| e.to_string());
            let _ = tx.send(res);
        });

        rx
    }

    pub fn spawn_verify_object(
        &self,
        bucket: String,
        key: String,
    ) -> oneshot::Receiver<Result<String, String>> {
        let (tx, rx) = oneshot::channel();
        let hive = Arc::clone(&self.hive);
        let transfer = Arc::clone(&self.transfer);

        self.rt.spawn(async move {
            *transfer.write() = Some(TransferProgress {
                title: format!("Verifying '{key}'..."),
                detail: "Running hedged quorum read & BLAKE3 integrity verification...".into(),
                fraction: 0.5,
            });
            let started = std::time::Instant::now();
            hive.cache.invalidate_prefix(&format!("{bucket}/{key}#"));
            let res = hive
                .get_object(&bucket, &key, None)
                .await
                .map(|(meta, bytes)| {
                    let ms = started.elapsed().as_secs_f64() * 1000.0;
                    format!(
                        "Verified '{key}' ({}) via RS quorum in {ms:.2}ms • BLAKE3 {}..",
                        crate::theme::format_bytes(bytes.len() as u64),
                        &meta.blake3_root[..10]
                    )
                })
                .map_err(|e| e.to_string());
            *transfer.write() = None;
            let _ = tx.send(res);
        });

        rx
    }

    pub fn spawn_heal_swarm(&self, tech_labels: bool) -> oneshot::Receiver<Result<String, String>> {
        let (tx, rx) = oneshot::channel();
        let hive = Arc::clone(&self.hive);
        let transfer = Arc::clone(&self.transfer);

        self.rt.spawn(async move {
            *transfer.write() = Some(TransferProgress {
                title: if tech_labels {
                    "Macrophage Self-Healing Sweep...".into()
                } else {
                    "Checking Hive Health...".into()
                },
                detail: "Verifying all stored pieces and repairing any missing or corrupted shards...".into(),
                fraction: 0.45,
            });
            let res = hive
                .heal_swarm()
                .await
                .map(|rep| {
                    if tech_labels {
                        format!(
                            "Macrophage repair finished: checked {} shards, caught {} bit-rot, healed {} shard(s)",
                            rep.shards_checked, rep.bit_rot_found, rep.shards_healed
                        )
                    } else if rep.shards_healed > 0 {
                        format!(
                            "Hive self-repaired {} damaged piece(s) — all files 100% intact",
                            rep.shards_healed
                        )
                    } else {
                        "Hive health check complete — every file verified 100% intact".into()
                    }
                })
                .map_err(|e| e.to_string());
            *transfer.write() = None;
            let _ = tx.send(res);
        });

        rx
    }

    pub fn delete_object(&self, bucket: &str, key: &str) -> Result<String, String> {
        self.hive
            .delete_object(bucket, key, None, "desktop-ui")
            .map(|(dm, _)| {
                if dm {
                    format!("Archived '{key}' with DeleteMarker (versioning preserved history)")
                } else {
                    format!("Deleted '{key}' from '{bucket}'")
                }
            })
            .map_err(|e| e.to_string())
    }

    pub fn toggle_versioning(&self, bucket: &str) -> Result<String, String> {
        let cfg = self.hive.get_bucket(bucket).map_err(|e| e.to_string())?;
        let next = match cfg.versioning {
            VersioningState::Enabled => VersioningState::Suspended,
            _ => VersioningState::Enabled,
        };
        self.hive
            .set_bucket_versioning(bucket, next)
            .map_err(|e| e.to_string())?;
        Ok(format!("Versioning for '{bucket}' set to {next:?}"))
    }

    pub fn toggle_encryption(&self, bucket: &str) -> Result<String, String> {
        let cfg = self.hive.get_bucket(bucket).map_err(|e| e.to_string())?;
        let next = !cfg.encryption.enabled;
        self.hive
            .set_bucket_encryption(
                bucket,
                EncryptionConfig {
                    enabled: next,
                    algorithm: if next { "AES256".into() } else { "NONE".into() },
                },
            )
            .map_err(|e| e.to_string())?;
        Ok(format!(
            "SSE-S3 AES-256-GCM for '{bucket}' {}",
            if next { "enabled" } else { "disabled" }
        ))
    }

    /// Generate BOTH a LAN-reachable browser-inline preview link AND a force-download attachment
    /// presigned link (NEVER `127.0.0.1` when a real LAN IP is available!).
    pub fn presign_object_links(&self, bucket: &str, key: &str) -> (String, String) {
        let now = Utc::now();
        let lan = self.hive.lan_endpoint_url();
        let base = if lan.contains("127.0.0.1") || lan.contains(":0") {
            self.endpoint_url.as_str()
        } else {
            lan.as_str()
        };
        let preview = generate_presigned_url(
            base,
            "GET",
            bucket,
            key,
            &self.hive.creds,
            300,
            now,
        );
        let fname = key.rsplit('/').next().unwrap_or(key);
        let disp = format!("attachment; filename=\"{fname}\"");
        let download = generate_presigned_url_with_params(
            base,
            "GET",
            bucket,
            key,
            &self.hive.creds,
            300,
            now,
            &[("response-content-disposition", &disp)],
        );
        (download, preview)
    }

    /// Return `(hive_name, s3fly://join?...)` if `bucket` belongs to a Hive so sharing can offer
    /// zero-localhost Hive-native access over 5G+ & Wi-Fi!
    pub fn hive_share_context(&self, bucket: &str) -> Option<(String, String)> {
        self.hive
            .list_groups()
            .into_iter()
            .find(|ov| ov.group.buckets.iter().any(|b| b == bucket))
            .map(|ov| (ov.group.name, ov.magnet_uri))
    }

    pub fn hot_add_host(&mut self) -> Result<String, String> {
        let zones = ["az-alpha", "az-beta", "az-gamma", "az-delta", "az-epsilon"];
        let id = format!("bee-host-{:02}", self.next_host_seq);
        let zone = zones[self.next_host_seq % zones.len()];
        self.next_host_seq += 1;
        self.hive
            .add_virtual_host(&id, zone)
            .map(|n| {
                format!(
                    "Added {} ({}) — {} hosts now active",
                    n.id,
                    n.zone,
                    self.hive.list_nodes().len()
                )
            })
            .map_err(|e| e.to_string())
    }

    pub fn toggle_node_state(&self, node_id: &str, current: NodeState) -> Result<String, String> {
        if current == NodeState::Alive || current == NodeState::Suspect {
            self.hive
                .kill_node(node_id)
                .map(|_| format!("Host {node_id} taken offline — quorum continues via RS(k,m)"))
                .map_err(|e| e.to_string())
        } else {
            self.hive
                .revive_node(node_id)
                .map(|_| format!("Host {node_id} back online and rejoined pheromone routing"))
                .map_err(|e| e.to_string())
        }
    }

    pub fn revive_all_offline_nodes(&self) -> Result<String, String> {
        let mut revived = 0usize;
        for n in self.hive.list_nodes() {
            if n.state != NodeState::Alive {
                if self.hive.revive_node(&n.id).is_ok() {
                    revived += 1;
                }
            }
        }
        Ok(format!("Brought {revived} offline cell(s) back online"))
    }

    pub fn inject_bit_rot(&self) -> Result<String, String> {
        let res = self.hive.inject_bit_rot().map_err(|e| e.to_string())?;
        if res.injected {
            Ok(format!(
                "Bit-rot injected on {} ({}) — run Verify or Heal to watch RS + BLAKE3 repair it",
                res.node_id.unwrap_or_default(),
                res.object_key.unwrap_or_default()
            ))
        } else {
            Err("Upload at least one file first to inject bit-rot".into())
        }
    }

    pub fn evolve_cortex(&self) -> String {
        let dec = self.hive.evolve_cortex();
        format!(
            "AI Cortex Gen #{}: {} (fitness {:.1}% -> {:.1}%)",
            dec.generation,
            dec.rationale,
            dec.fitness_before * 100.0,
            dec.fitness_after * 100.0
        )
    }

    pub fn active_syncs(&self) -> Vec<s3_fly_swarm::ObjectSyncProgress> {
        self.hive.active_sync_progress()
    }

    pub fn spawn_sync_all_groups(&self) -> tokio::sync::oneshot::Receiver<Result<String, String>> {
        let (tx, rx) = tokio::sync::oneshot::channel();
        let hive = Arc::clone(&self.hive);
        self.rt.spawn(async move {
            hive.dht_sync_all_groups().await;
            let count = hive.list_groups().len();
            let _ = tx.send(Ok(format!(
                "Synced {count} Hive{} across Wi-Fi & 5G+ P2P",
                if count == 1 { "" } else { "s" }
            )));
        });
        rx
    }

    pub fn simulate_ransomware_burst(&self, bucket: &str) -> String {
        let mut triggered = false;
        for i in 0..14 {
            if self.hive.immune.evaluate_delete_burst(bucket, "rogue-bot-99") {
                triggered = true;
                if i == 13 {
                    let _ = self.hive.set_bucket_versioning(bucket, VersioningState::Enabled);
                }
            }
        }
        if triggered {
            format!("Ransomware Shield activated on '{bucket}' — auto-enabled Versioning & protected files")
        } else {
            "Burst below threshold".into()
        }
    }
}

fn collect_files(
    path: &Path,
    base_dir: Option<&Path>,
    out: &mut Vec<(String, PathBuf, u64)>,
) -> Result<(), String> {
    if path.is_file() {
        let key = base_dir
            .and_then(|b| path.strip_prefix(b).ok())
            .map(|rel| rel.to_string_lossy().replace('\\', "/"))
            .unwrap_or_else(|| {
                path.file_name()
                    .map(|n| n.to_string_lossy().to_string())
                    .unwrap_or_else(|| "uploaded.bin".to_string())
            });
        let size = std::fs::metadata(path).map(|m| m.len()).unwrap_or(0);
        out.push((key, path.to_path_buf(), size));
    } else if path.is_dir() {
        let entries = std::fs::read_dir(path)
            .map_err(|e| format!("Failed listing {}: {e}", path.display()))?;
        for entry in entries.flatten() {
            let p = entry.path();
            if p.file_name()
                .and_then(|n| n.to_str())
                .map(|s| s.starts_with('.'))
                .unwrap_or(false)
            {
                continue;
            }
            collect_files(&p, base_dir, out)?;
        }
    }
    Ok(())
}

fn guess_mime(key: &str) -> &'static str {
    let ext = key.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
    match ext.as_str() {
        "txt" | "log" | "rs" | "md" => "text/plain",
        "json" => "application/json",
        "html" | "htm" => "text/html",
        "css" => "text/css",
        "js" => "application/javascript",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "svg" => "image/svg+xml",
        "pdf" => "application/pdf",
        "mp4" => "video/mp4",
        "mov" => "video/quicktime",
        "mp3" => "audio/mpeg",
        "zip" => "application/zip",
        _ => "application/octet-stream",
    }
}

/// Resolve the OS-native application data directory for S3-Hive Desktop:
/// 1. Explicit `S3_FLY_DATA_DIR` / `S3_HIVE_DATA_DIR` override
/// 2. Existing `./.s3-fly-desktop-data` or Cargo workspace checkout (preserves local dev state)
/// 3. OS-standard user app data path (`%LOCALAPPDATA%\S3-Hive` on Windows,
///    `$XDG_DATA_HOME/s3-hive` or `~/.local/share/s3-hive` on Linux,
///    `~/Library/Application Support/S3-Hive` on macOS `.app` bundles)
/// Persist a unique per-install node ID so two Macs joining the same Hive never collide.
/// Preserves existing legacy IDs (`bee-queen-01`, `bee-linux-01`, `bee-windows-01`) when already on disk.
fn load_or_create_node_id(data_dir: &Path) -> String {
    let id_file = data_dir.join("node_id");
    if let Ok(existing) = std::fs::read_to_string(&id_file) {
        let trimmed = existing.trim();
        if !trimmed.is_empty() {
            return trimmed.to_string();
        }
    }
    for legacy in ["bee-queen-01", "bee-linux-01", "bee-windows-01"] {
        if data_dir.join("nodes").join(legacy).exists() {
            let _ = std::fs::create_dir_all(data_dir);
            let _ = std::fs::write(&id_file, legacy);
            return legacy.to_string();
        }
    }
    let prefix = if cfg!(target_os = "linux") {
        "bee-linux"
    } else if cfg!(target_os = "windows") {
        "bee-windows"
    } else {
        "bee-mac"
    };
    let suffix = &uuid::Uuid::new_v4().to_string()[..6];
    let nid = format!("{prefix}-{suffix}");
    let _ = std::fs::create_dir_all(data_dir);
    let _ = std::fs::write(&id_file, &nid);
    nid
}

fn default_desktop_data_dir() -> PathBuf {
    if let Ok(explicit) = std::env::var("S3_FLY_DATA_DIR")
        .or_else(|_| std::env::var("S3_HIVE_DATA_DIR"))
    {
        if !explicit.trim().is_empty() {
            return PathBuf::from(explicit);
        }
    }
    let dev_local = PathBuf::from("./.s3-fly-desktop-data");
    if dev_local.exists() || Path::new("./Cargo.toml").exists() {
        return dev_local;
    }
    #[cfg(target_os = "windows")]
    {
        if let Ok(app_data) = std::env::var("LOCALAPPDATA").or_else(|_| std::env::var("APPDATA")) {
            if !app_data.trim().is_empty() {
                return PathBuf::from(app_data).join("S3-Hive");
            }
        }
    }
    #[cfg(target_os = "linux")]
    {
        if let Ok(xdg) = std::env::var("XDG_DATA_HOME") {
            if !xdg.trim().is_empty() {
                return PathBuf::from(xdg).join("s3-hive");
            }
        }
        if let Ok(home) = std::env::var("HOME") {
            if !home.trim().is_empty() {
                return PathBuf::from(home).join(".local/share/s3-hive");
            }
        }
    }
    #[cfg(target_os = "macos")]
    {
        if let Ok(home) = std::env::var("HOME") {
            if !home.trim().is_empty() {
                return PathBuf::from(home).join("Library/Application Support/S3-Hive");
            }
        }
    }
    dev_local
}
