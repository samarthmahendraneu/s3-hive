use parking_lot::RwLock;
use s3_fly_core::{
    assemble_metadata_torrent, build_metadata_torrent, rarest_first_pieces, slugify_bucket,
    BucketConfig, GroupDevice, GroupId, GroupMagnet, MetadataTorrent, Result, S3FlyError, SwarmGroup,
};
use s3_fly_storage::CatalogSnapshot;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use uuid::Uuid;

/// Serialized metadata torrent paired with its `(piece_hash, bytes)` chunks.
pub type GroupTorrentBundle = (MetadataTorrent, Vec<(String, Vec<u8>)>);

/// Wire request sent by a device joining a Swarm Group via a `s3fly://join?...` magnet link.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TorrentHandshakeReq {
    pub group_id: GroupId,
    pub device_id: String,
    pub device_name: String,
    pub addr: String,
    /// Persistent NAT-traversing `iroh` P2P EndpointId of the joining device.
    #[serde(default)]
    pub iroh_node_id: Option<String>,
    /// Keyed BLAKE3 proof derived from the group's 256-bit secret key.
    pub join_proof: String,
}

/// Wire response returned by a group seeder/tracker upon authenticated handshake.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TorrentHandshakeResp {
    pub group: SwarmGroup,
}

/// BitTorrent-style PEX + Bitfield + Metadata Torrent Sync payload exchanged between group devices.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TorrentSyncMsg {
    pub group_id: GroupId,
    pub device: GroupDevice,
    pub metadata_torrent: MetadataTorrent,
    /// PEX: known member devices in this group.
    pub peers: Vec<GroupDevice>,
    pub join_proof: String,
}

/// Per-Hive local storage accounting on THIS device: cleanly separates your own files from
/// encrypted shards hosted for other people/devices, plus parity/metadata overhead and quota cap!
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct GroupStorageBreakdown {
    /// Physical shard bytes stored on THIS device for objects uploaded/owned by YOU.
    pub my_data_bytes: u64,
    /// Physical shard bytes stored on THIS device hosted for OTHER people / devices in this Hive.
    pub others_data_bytes: u64,
    /// Reed-Solomon/LRC parity + metadata torrent bytes stored on THIS device for this Hive.
    pub parity_and_meta_bytes: u64,
    /// Total local disk bytes consumed by this Hive (`my + others + parity_and_meta`).
    pub total_local_bytes: u64,
    /// Logical file size of your objects in this Hive.
    pub my_logical_bytes: u64,
    /// Logical file size of other people's objects in this Hive.
    pub others_logical_bytes: u64,
    pub my_file_count: usize,
    pub others_file_count: usize,
    /// Configured storage cap this device allocates to this Hive (`None` = unlimited).
    pub quota_bytes: Option<u64>,
    /// Percentage of `quota_bytes` currently used (`0.0` when unlimited).
    pub quota_used_percent: f64,
}

/// Summary view of a group returned by `/_fly/groups` and consumed by the Desktop App.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GroupOverview {
    pub group: SwarmGroup,
    pub magnet_uri: String,
    #[serde(default)]
    pub qr_uri: String,
    #[serde(default)]
    pub invite_qr_svg: String,
    pub total_pieces: usize,
    pub metadata_pieces: usize,
    pub object_pieces: usize,
    pub local_seed_percent: f64,
    pub rarest_piece_replicas: usize,
    #[serde(default)]
    pub storage: GroupStorageBreakdown,
}

/// Detailed BitTorrent inspection view of a group's metadata torrent & piece availability.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GroupTorrentInspection {
    pub group_id: GroupId,
    pub group_name: String,
    pub magnet_uri: String,
    pub metadata_torrent: MetadataTorrent,
    pub total_object_pieces: usize,
    pub device_bitfields: Vec<DeviceBitfieldView>,
    pub rarest_pieces: Vec<(String, usize)>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DeviceBitfieldView {
    pub device_id: String,
    pub device_name: String,
    pub addr: String,
    pub online: bool,
    pub have_count: usize,
    pub total_count: usize,
    pub seed_percent: f64,
}

/// Crash-safe persistent registry of Swarm Groups on this device.
pub struct GroupRegistry {
    root: PathBuf,
    path: PathBuf,
    groups: RwLock<BTreeMap<GroupId, SwarmGroup>>,
}

impl GroupRegistry {
    pub fn open(root: impl AsRef<Path>) -> Result<Self> {
        let root = root.as_ref().to_path_buf();
        fs::create_dir_all(&root)?;
        let path = root.join("groups.json");
        let groups = if path.exists() {
            let raw = fs::read_to_string(&path)?;
            serde_json::from_str(&raw).map_err(|e| S3FlyError::Serialization(e.to_string()))?
        } else {
            BTreeMap::new()
        };
        Ok(Self {
            root,
            path,
            groups: RwLock::new(groups),
        })
    }

    fn persist_locked(&self, map: &BTreeMap<GroupId, SwarmGroup>) -> Result<()> {
        let json =
            serde_json::to_vec_pretty(map).map_err(|e| S3FlyError::Serialization(e.to_string()))?;
        let tmp = self.root.join(format!("groups.{}.tmp", Uuid::new_v4()));
        {
            let mut f = File::create(&tmp)?;
            f.write_all(&json)?;
            f.sync_all()?;
        }
        fs::rename(&tmp, &self.path)?;
        Ok(())
    }

    pub fn list(&self) -> Vec<SwarmGroup> {
        self.groups.read().values().cloned().collect()
    }

    pub fn get(&self, group_id: &str) -> Result<SwarmGroup> {
        self.groups
            .read()
            .get(group_id)
            .cloned()
            .ok_or_else(|| S3FlyError::NoSuchKey(format!("group '{group_id}' not found")))
    }

    pub fn upsert(&self, group: SwarmGroup) -> Result<()> {
        let mut guard = self.groups.write();
        guard.insert(group.id.clone(), group);
        self.persist_locked(&guard)
    }

    pub fn update<F, R>(&self, group_id: &str, f: F) -> Result<R>
    where
        F: FnOnce(&mut SwarmGroup) -> R,
    {
        let mut guard = self.groups.write();
        let g = guard
            .get_mut(group_id)
            .ok_or_else(|| S3FlyError::NoSuchKey(format!("group '{group_id}' not found")))?;
        let res = f(g);
        self.persist_locked(&guard)?;
        Ok(res)
    }

    /// Find all groups that own a given S3 bucket.
    pub fn groups_for_bucket(&self, bucket: &str) -> Vec<GroupId> {
        self.groups
            .read()
            .values()
            .filter(|g| g.buckets.iter().any(|b| b == bucket))
            .map(|g| g.id.clone())
            .collect()
    }

    pub(crate) fn group_bucket_is_authorized(group: &SwarmGroup, bucket: &BucketConfig) -> bool {
        bucket.visibility.replicates_to_group()
            && bucket
                .owner_group_id
                .as_ref()
                .is_none_or(|owner| owner == &group.id)
            && group.buckets.contains(&bucket.name)
    }

    /// Filter a full `CatalogSnapshot` down to only the group-replicated buckets & objects belonging to `group`.
    /// - `LocalOnly` buckets or objects are NEVER included in group torrents.
    /// - `Common` objects sync full metadata + shards to all group members.
    /// - `PrivateVault` objects scrub plaintext keys to opaque `vault/<24hex>.enc` aliases while
    ///   retaining `encrypted_key_b64`, `vault_owner_id`, and `shards` so peers replicate encrypted
    ///   shards for multi-device durability with zero knowledge of filenames or file contents!
    pub fn slice_catalog_for_group(group: &SwarmGroup, full: &CatalogSnapshot) -> CatalogSnapshot {
        let mut out = CatalogSnapshot::default();
        for bname in &group.buckets {
            let Some(bcfg) = full.buckets.get(bname) else {
                continue;
            };
            if &bcfg.name != bname || !Self::group_bucket_is_authorized(group, bcfg) {
                continue;
            }
            let mut group_bucket = bcfg.clone();
            group_bucket.owner_group_id = Some(group.id.clone());
            out.buckets.insert(bname.clone(), group_bucket);
            if let Some(objs) = full.objects.get(bname) {
                let mut filtered = BTreeMap::new();
                for (orig_key, versions) in objs {
                    let mut out_versions = Vec::new();
                    let mut map_key = orig_key.clone();
                    for v in versions {
                        // Never sync LocalOnly objects into the group metadata torrent!
                        if !v.storage_scope.replicates_to_group() {
                            continue;
                        }
                        let is_private = bcfg.visibility.is_private_vault()
                            || v.storage_scope.is_private_vault()
                            || v.vault_owner_id.is_some();
                        if is_private {
                            let mut cloned = v.clone();
                            if !cloned.key.starts_with("vault/") {
                                let owner = cloned
                                    .vault_owner_id
                                    .as_deref()
                                    .or(bcfg.vault_owner_id.as_deref())
                                    .unwrap_or("vault");
                                let material = format!(
                                    "s3fly-opaque-alias-v1::{owner}::{bname}::{}",
                                    cloned.key
                                );
                                let digest = s3_fly_core::crypto::blake3_hex(material.as_bytes());
                                let alias = format!("vault/{}.enc", &digest[..24]);
                                map_key = alias.clone();
                                cloned.key = alias;
                            } else {
                                map_key = cloned.key.clone();
                            }
                            cloned.user_metadata.clear();
                            cloned.tags.clear();
                            out_versions.push(cloned);
                        } else {
                            out_versions.push(v.clone());
                        }
                    }
                    if !out_versions.is_empty() {
                        filtered.insert(map_key, out_versions);
                    }
                }
                out.objects.insert(bname.clone(), filtered);
            }
        }
        out
    }

    /// Collect all content-addressed piece hashes belonging to a group (metadata + object shards).
    pub fn collect_group_pieces(
        group: &SwarmGroup,
        full_catalog: &CatalogSnapshot,
    ) -> (Vec<String>, Vec<String>) {
        let meta_pieces = group.metadata_torrent.piece_hashes.clone();
        let mut obj_pieces = BTreeSet::new();
        for bname in &group.buckets {
            let Some(bcfg) = full_catalog.buckets.get(bname) else {
                continue;
            };
            if &bcfg.name != bname || !Self::group_bucket_is_authorized(group, bcfg) {
                continue;
            }
            if let Some(objs) = full_catalog.objects.get(bname) {
                for versions in objs.values() {
                    for v in versions {
                        if !v.is_delete_marker && v.storage_scope.replicates_to_group() {
                            for h in v.all_shard_hashes() {
                                obj_pieces.insert(h);
                            }
                        }
                    }
                }
            }
        }
        (meta_pieces, obj_pieces.into_iter().collect())
    }

    /// Compute exact per-Hive local disk accounting: your data vs. other people's data vs. parity.
    ///
    /// Ownership rules (zero-knowledge safe):
    /// 1. Private Vault files whose `vault_owner_id` does NOT match this device's vault key CANNOT
    ///    be decrypted or viewed here, so they ALWAYS count under `others_data_bytes`.
    /// 2. Legacy objects stamped with the pre-fix `"bee-vault-"` prefix collision fall back to
    ///    comparing `uploaded_by_name` against this device's `local_display_name`.
    /// 3. Standard objects match `uploaded_by_id` against this device's unique `local_bee_id` or
    ///    `local_device_id`.
    pub fn compute_storage_breakdown(
        group: &SwarmGroup,
        full_catalog: &CatalogSnapshot,
        local_device_id: &str,
        local_bee_id: Option<&str>,
        local_vault_owner_id: Option<&str>,
        local_display_name: Option<&str>,
    ) -> GroupStorageBreakdown {
        let mut out = GroupStorageBreakdown {
            quota_bytes: group.local_quota_bytes,
            ..Default::default()
        };
        let local_have = group
            .devices
            .get(local_device_id)
            .map(|d| &d.have_pieces);

        for bname in &group.buckets {
            let Some(bcfg) = full_catalog.buckets.get(bname) else {
                continue;
            };
            if &bcfg.name != bname || !Self::group_bucket_is_authorized(group, bcfg) {
                continue;
            }
            let Some(objs) = full_catalog.objects.get(bname) else {
                continue;
            };
            for versions in objs.values() {
                for v in versions {
                    if !v.is_latest || v.is_delete_marker || !v.storage_scope.replicates_to_group() {
                        continue;
                    }
                    let foreign_vault = match (&v.vault_owner_id, local_vault_owner_id) {
                        (Some(owner), Some(my_vid)) => owner != my_vid,
                        (Some(_), None) => true,
                        _ => false,
                    };
                    let is_mine = if foreign_vault {
                        false
                    } else if v.uploaded_by_id == "bee-vault-" {
                        // Legacy objects written before stripping the "vault-" prefix in local_viewer():
                        // disambiguate via display name so remote devices (e.g. "Mobile") count as Others.
                        match local_display_name {
                            Some(my_name) if !v.uploaded_by_name.is_empty() => {
                                v.uploaded_by_name.eq_ignore_ascii_case(my_name)
                            }
                            _ => false,
                        }
                    } else if v.uploaded_by_id.is_empty() {
                        true
                    } else if let Some(bid) = local_bee_id {
                        v.uploaded_by_id == bid || v.uploaded_by_id == local_device_id
                    } else {
                        v.uploaded_by_id == local_device_id
                    };

                    if is_mine {
                        out.my_file_count += 1;
                        out.my_logical_bytes = out.my_logical_bytes.saturating_add(v.size);
                    } else {
                        out.others_file_count += 1;
                        out.others_logical_bytes = out.others_logical_bytes.saturating_add(v.size);
                    }

                    // Count actual physical shard bytes held on THIS device
                    let all_shards: Vec<&s3_fly_core::ShardDescriptor> = if !v.stripes.is_empty() {
                        v.stripes.iter().flat_map(|s| s.shards.iter()).collect()
                    } else {
                        v.shards.iter().collect()
                    };

                    for sh in all_shards {
                        let held_locally = sh.assigned_nodes.iter().any(|n| n == local_device_id)
                            || local_have.is_some_and(|h| h.contains(&sh.blake3_hash));
                        if !held_locally {
                            continue;
                        }
                        let sz = sh.size as u64;
                        if sh.is_parity {
                            out.parity_and_meta_bytes = out.parity_and_meta_bytes.saturating_add(sz);
                        } else if is_mine {
                            out.my_data_bytes = out.my_data_bytes.saturating_add(sz);
                        } else {
                            out.others_data_bytes = out.others_data_bytes.saturating_add(sz);
                        }
                    }
                }
            }
        }

        // Include metadata torrent overhead held locally
        out.parity_and_meta_bytes = out
            .parity_and_meta_bytes
            .saturating_add(group.metadata_torrent.total_bytes as u64);
        out.total_local_bytes = out
            .my_data_bytes
            .saturating_add(out.others_data_bytes)
            .saturating_add(out.parity_and_meta_bytes);

        if let Some(q) = out.quota_bytes.filter(|&q| q > 0) {
            out.quota_used_percent = ((out.total_local_bytes as f64 / q as f64) * 100.0).min(100.0);
        }
        out
    }

    pub fn build_overview(
        group: &SwarmGroup,
        full_catalog: &CatalogSnapshot,
        local_device_id: &str,
        tracker_url: &str,
        local_iroh_id: Option<&str>,
    ) -> GroupOverview {
        Self::build_overview_with_owner(
            group,
            full_catalog,
            local_device_id,
            None,
            None,
            None,
            tracker_url,
            local_iroh_id,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn build_overview_with_owner(
        group: &SwarmGroup,
        full_catalog: &CatalogSnapshot,
        local_device_id: &str,
        local_bee_id: Option<&str>,
        local_vault_owner_id: Option<&str>,
        local_display_name: Option<&str>,
        tracker_url: &str,
        local_iroh_id: Option<&str>,
    ) -> GroupOverview {
        let (meta_pieces, obj_pieces) = Self::collect_group_pieces(group, full_catalog);
        let mut all_pieces = Vec::with_capacity(meta_pieces.len() + obj_pieces.len());
        all_pieces.extend(meta_pieces.iter().cloned());
        all_pieces.extend(obj_pieces.iter().cloned());

        let total_pieces = all_pieces.len();
        let local_seed_percent = group
            .devices
            .get(local_device_id)
            .map(|d| d.seed_ratio(total_pieces) * 100.0)
            .unwrap_or(0.0);
        let rarest = rarest_first_pieces(&all_pieces, &group.devices);
        let rarest_piece_replicas = rarest.first().map(|(_, c)| *c).unwrap_or(0);
        let storage = Self::compute_storage_breakdown(
            group,
            full_catalog,
            local_device_id,
            local_bee_id,
            local_vault_owner_id,
            local_display_name,
        );
        let mut visible_group = group.clone();
        visible_group.buckets.retain(|name| {
            full_catalog.buckets.get(name).is_some_and(|bucket| {
                name == &bucket.name && Self::group_bucket_is_authorized(group, bucket)
            })
        });

        let magnet = group.magnet_with_iroh(tracker_url, local_iroh_id);
        let magnet_uri = magnet.to_uri();
        let qr_uri = magnet.to_qr_uri();
        let invite_qr_svg = s3_fly_core::QrMatrix::encode_bytes(qr_uri.as_bytes())
            .map(|m| m.to_svg(192))
            .unwrap_or_default();

        GroupOverview {
            magnet_uri,
            qr_uri,
            invite_qr_svg,
            group: visible_group,
            total_pieces,
            metadata_pieces: meta_pieces.len(),
            object_pieces: obj_pieces.len(),
            local_seed_percent,
            rarest_piece_replicas,
            storage,
        }
    }

    pub fn build_inspection(
        group: &SwarmGroup,
        full_catalog: &CatalogSnapshot,
        tracker_url: &str,
        local_iroh_id: Option<&str>,
    ) -> GroupTorrentInspection {
        let (meta_pieces, obj_pieces) = Self::collect_group_pieces(group, full_catalog);
        let mut all_pieces = Vec::with_capacity(meta_pieces.len() + obj_pieces.len());
        all_pieces.extend(meta_pieces.iter().cloned());
        all_pieces.extend(obj_pieces.iter().cloned());
        let total = all_pieces.len();

        let device_bitfields = group
            .devices
            .values()
            .map(|d| {
                let have_count = all_pieces
                    .iter()
                    .filter(|h| d.have_pieces.contains(*h))
                    .count();
                DeviceBitfieldView {
                    device_id: d.device_id.clone(),
                    device_name: d.device_name.clone(),
                    addr: d.addr.clone(),
                    online: d.online,
                    have_count,
                    total_count: total,
                    seed_percent: if total == 0 {
                        100.0
                    } else {
                        (have_count as f64 / total as f64) * 100.0
                    },
                }
            })
            .collect();

        let rarest_pieces = rarest_first_pieces(&all_pieces, &group.devices)
            .into_iter()
            .take(12)
            .collect();

        GroupTorrentInspection {
            group_id: group.id.clone(),
            group_name: group.name.clone(),
            magnet_uri: group.magnet_with_iroh(tracker_url, local_iroh_id).to_uri(),
            metadata_torrent: group.metadata_torrent.clone(),
            total_object_pieces: obj_pieces.len(),
            device_bitfields,
            rarest_pieces,
        }
    }

    pub fn make_group_bucket_name(&self, group_name: &str) -> String {
        slugify_bucket(group_name)
    }

    pub fn serialize_group_torrent(
        group: &SwarmGroup,
        full_catalog: &CatalogSnapshot,
        next_revision: u64,
    ) -> Result<GroupTorrentBundle> {
        let sliced = Self::slice_catalog_for_group(group, full_catalog);
        let bytes =
            serde_json::to_vec(&sliced).map_err(|e| S3FlyError::Serialization(e.to_string()))?;
        Ok(build_metadata_torrent(&group.id, next_revision, &bytes))
    }

    pub fn deserialize_group_torrent(
        torrent: &MetadataTorrent,
        pieces: &BTreeMap<String, Vec<u8>>,
    ) -> Result<CatalogSnapshot> {
        let raw = assemble_metadata_torrent(torrent, pieces)?;
        serde_json::from_slice(&raw).map_err(|e| S3FlyError::Serialization(e.to_string()))
    }

    pub fn merge_pex_devices(group: &mut SwarmGroup, incoming: &[GroupDevice]) {
        for dev in incoming {
            if group.is_device_revoked(&dev.device_id) {
                continue;
            }
            match group.devices.get_mut(&dev.device_id) {
                Some(existing) => {
                    if dev.last_seen >= existing.last_seen {
                        existing.online = dev.online;
                        existing.last_seen = dev.last_seen;
                        if !dev.addr.is_empty() {
                            existing.addr = dev.addr.clone();
                        }
                        if dev.iroh_node_id.is_some() {
                            existing.iroh_node_id = dev.iroh_node_id.clone();
                        }
                        if !dev.transport.is_empty() {
                            existing.transport = dev.transport.clone();
                        }
                        if dev.owner_vault_id.is_some() {
                            existing.owner_vault_id = dev.owner_vault_id.clone();
                        }
                        if dev.owner_name.is_some() {
                            existing.owner_name = dev.owner_name.clone();
                        }
                    }
                    for h in &dev.have_pieces {
                        existing.have_pieces.insert(h.clone());
                    }
                }
                None => {
                    let mut d = dev.clone();
                    d.is_local = false;
                    group.devices.insert(d.device_id.clone(), d);
                }
            }
        }
    }

    pub fn verify_magnet_proof(magnet: &GroupMagnet, device_id: &str) -> Result<String> {
        magnet.compute_join_proof(device_id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Utc;
    use s3_fly_core::{ErasureProfile, HlcTimestamp, ObjectMetadata, ShardDescriptor, StorageVisibility};

    #[test]
    fn group_catalog_excludes_a_same_named_bucket_owned_by_another_group() {
        let bucket_name = "shared-files";
        let owner = SwarmGroup::create_with_passphrase(
            "Family",
            Some("family-pass"),
            "host",
            "",
            None,
            bucket_name,
        );
        let other = SwarmGroup::create_with_passphrase(
            "Android",
            Some("android-pass"),
            "host",
            "",
            None,
            bucket_name,
        );
        let mut catalog = CatalogSnapshot::default();
        let mut bucket = BucketConfig::new(bucket_name, ErasureProfile::default());
        bucket.owner_group_id = Some(owner.id.clone());
        catalog.buckets.insert(bucket_name.into(), bucket);

        assert!(GroupRegistry::slice_catalog_for_group(&other, &catalog)
            .buckets
            .is_empty());
        assert!(GroupRegistry::build_overview(&other, &catalog, "host", "", None)
            .group
            .buckets
            .is_empty());
        let shared = GroupRegistry::slice_catalog_for_group(&owner, &catalog);
        assert_eq!(
            shared.buckets[bucket_name].owner_group_id.as_deref(),
            Some(owner.id.as_str()),
        );
    }

    #[test]
    fn foreign_private_vault_and_legacy_mobile_uploads_count_as_others() {
        let group = SwarmGroup::create_with_passphrase(
            "My Hive",
            Some("test-pass"),
            "bee-queen-01",
            "http://10.0.0.130:9000",
            None,
            "my-hive",
        );

        let mut catalog = CatalogSnapshot::default();
        catalog.buckets.insert(
            "my-hive".into(),
            BucketConfig::new("my-hive", ErasureProfile::default()),
        );

        let make_obj = |key: &str,
                        scope: StorageVisibility,
                        by_id: &str,
                        by_name: &str,
                        vault_owner: Option<&str>,
                        shard_hash: &str| {
            ObjectMetadata {
                bucket: "my-hive".into(),
                key: key.into(),
                version_id: "v1".into(),
                revision_id: format!("rev-{shard_hash}"),
                encryption_version_id: Some("v1".into()),
                is_delete_marker: false,
                is_latest: true,
                size: 1000,
                etag: "etag".into(),
                content_type: "application/octet-stream".into(),
                blake3_root: shard_hash.into(),
                user_metadata: BTreeMap::new(),
                tags: BTreeMap::new(),
                storage_class: "STANDARD".into(),
                encrypted: true,
                sse_nonce: None,
                created_at: Utc::now(),
                erasure_profile: ErasureProfile::default(),
                encoded_payload_len: 1000,
                shards: vec![ShardDescriptor {
                    index: 0,
                    is_parity: false,
                    blake3_hash: shard_hash.into(),
                    size: 1000,
                    assigned_nodes: vec!["bee-queen-01".into()],
                }],
                stripes: Vec::new(),
                hlc: HlcTimestamp {
                    physical_ms: 1,
                    logical: 0,
                    node_id: "iphone".into(),
                },
                key_epoch: 1,
                access_count: 0,
                last_accessed: Utc::now(),
                storage_scope: scope,
                uploaded_by_id: by_id.into(),
                uploaded_by_name: by_name.into(),
                uploaded_from_device: String::new(),
                vault_owner_id: vault_owner.map(str::to_string),
                encrypted_key_b64: None,
                encrypted_key_nonce: None,
                redundancy_strategy: None,
                object_class: None,
                compression: Default::default(),
                original_uncompressed_size: 1000,
                dedup_chunks: Vec::new(),
                manifest_signature_hex: None,
                manifest_signer_pubkey_hex: None,
                write_count: 1,
            }
        };

        let mut objs = BTreeMap::new();
        // 1. iPhone foreign private vault file (Mac CANNOT view!)
        objs.insert(
            "vault/abc.enc".into(),
            vec![make_obj(
                "vault/abc.enc",
                StorageVisibility::PrivateVault,
                "bee-vault-",
                "Mobile",
                Some("vault-iphone999"),
                "h1",
            )],
        );
        // 2. iPhone legacy shared file with pre-fix "bee-vault-" collision
        objs.insert(
            "photo.png".into(),
            vec![make_obj(
                "photo.png",
                StorageVisibility::Common,
                "bee-vault-",
                "Mobile",
                None,
                "h2",
            )],
        );
        // 3. Mac's own file with unique post-fix bee_id
        objs.insert(
            "notes.txt".into(),
            vec![make_obj(
                "notes.txt",
                StorageVisibility::Common,
                "bee-mac12345",
                "Samarthmahendra",
                None,
                "h3",
            )],
        );
        catalog.objects.insert("my-hive".into(), objs);

        let br = GroupRegistry::compute_storage_breakdown(
            &group,
            &catalog,
            "bee-queen-01",
            Some("bee-mac12345"),
            Some("vault-mac1234567890"),
            Some("Samarthmahendra"),
        );

        assert_eq!(br.my_file_count, 1);
        assert_eq!(br.my_data_bytes, 1000);
        assert_eq!(br.others_file_count, 2);
        assert_eq!(br.others_data_bytes, 2000);
    }
}
