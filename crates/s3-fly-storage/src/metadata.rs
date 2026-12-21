use chrono::{DateTime, Duration, Utc};
use parking_lot::RwLock;
use redb::{Database, ReadableTable, TableDefinition};
use s3_fly_core::crypto::blake3_hex;
use s3_fly_core::{
    validate_bucket_name, BucketConfig, CorsRule, EncryptionConfig, ErasureProfile, HlcTimestamp,
    LifecycleRule, MultipartPart, MultipartUpload, ObjectMetadata, Result, S3FlyError,
    StorageVisibility, VersioningState,
};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use uuid::Uuid;

const BUCKETS_TABLE: TableDefinition<&str, &[u8]> = TableDefinition::new("buckets");
const OBJECTS_TABLE: TableDefinition<&str, &[u8]> = TableDefinition::new("objects");
const MULTIPART_TABLE: TableDefinition<&str, &[u8]> = TableDefinition::new("multipart");
const UNVERSIONED_DELETE_PREFIX: &str = "unversioned-delete:";
const VERSION_PURGE_PREFIX: &str = "version-purge:";

// The revision ID also carries the internal marker type through older gossip peers.
fn is_unversioned_tombstone(meta: &ObjectMetadata) -> bool {
    meta.is_delete_marker
        && meta.version_id == "null"
        && meta.revision_id.starts_with(UNVERSIONED_DELETE_PREFIX)
}

fn is_version_purge_tombstone(meta: &ObjectMetadata) -> bool {
    meta.is_delete_marker && meta.revision_id.starts_with(VERSION_PURGE_PREFIX)
}

fn is_internal_tombstone(meta: &ObjectMetadata) -> bool {
    is_unversioned_tombstone(meta) || is_version_purge_tombstone(meta)
}

fn refresh_is_latest(versions: &mut [ObjectMetadata]) {
    for v in versions.iter_mut() {
        v.is_latest = false;
    }
    if let Some(last_visible) = versions
        .iter_mut()
        .rev()
        .find(|v| !is_version_purge_tombstone(v))
    {
        last_visible.is_latest = true;
    }
}

fn obj_row_key(bucket: &str, key: &str) -> String {
    format!("{bucket}\0{key}")
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct CatalogSnapshot {
    pub buckets: BTreeMap<String, BucketConfig>,
    /// bucket -> key -> versions (HLC-ordered; last entry is latest)
    pub objects: BTreeMap<String, BTreeMap<String, Vec<ObjectMetadata>>>,
    pub multipart_uploads: BTreeMap<String, MultipartUpload>,
}

/// Deterministic Merkle-style catalog digest for O(1) zero-waste gossip delta synchronization.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct CatalogDigest {
    pub root_hash: String,
    pub bucket_digests: BTreeMap<String, String>,
}

/// Paginated result of S3 `ListObjectsV2`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ListObjectsResult {
    pub bucket: String,
    pub prefix: String,
    pub delimiter: Option<String>,
    pub max_keys: usize,
    pub is_truncated: bool,
    pub next_continuation_token: Option<String>,
    pub contents: Vec<ObjectMetadata>,
    pub common_prefixes: Vec<String>,
}

/// Crash-safe embedded ACID `redb` S3 catalog supporting buckets, versioning, delete markers,
/// 4 MiB striped objects, Hybrid Logical Clocks (HLC), Merkle delta gossip, streaming multipart,
/// lifecycle rules, and reference-counted shard GC.
pub struct MetadataStore {
    root: PathBuf,
    db: Database,
    state: RwLock<CatalogSnapshot>,
    hlc: RwLock<HlcTimestamp>,
}

fn db_err(e: impl std::fmt::Display) -> S3FlyError {
    S3FlyError::Internal(format!("redb catalog error: {e}"))
}

impl MetadataStore {
    pub fn open(root: impl AsRef<Path>) -> Result<Self> {
        let root = root.as_ref().to_path_buf();
        fs::create_dir_all(&root)?;
        fs::create_dir_all(root.join("multipart"))?;

        let db_path = root.join("catalog.redb");
        let legacy_json_path = root.join("catalog.json");
        let db = Database::create(&db_path).map_err(db_err)?;

        // Ensure all tables exist on initial boot
        {
            let wtx = db.begin_write().map_err(db_err)?;
            {
                let _ = wtx.open_table(BUCKETS_TABLE).map_err(db_err)?;
                let _ = wtx.open_table(OBJECTS_TABLE).map_err(db_err)?;
                let _ = wtx.open_table(MULTIPART_TABLE).map_err(db_err)?;
            }
            wtx.commit().map_err(db_err)?;
        }

        let mut snap = Self::load_from_db(&db)?;

        // Transparently migrate legacy `catalog.json` into `catalog.redb` on first boot!
        if snap.buckets.is_empty() && legacy_json_path.exists() {
            if let Ok(raw) = fs::read_to_string(&legacy_json_path) {
                if let Ok(legacy) = serde_json::from_str::<CatalogSnapshot>(&raw) {
                    snap = legacy;
                    Self::write_full_snapshot(&db, &snap)?;
                    let _ = fs::rename(&legacy_json_path, root.join("catalog.json.migrated"));
                }
            }
        }

        // Seed HLC from latest object timestamp on disk
        let mut init_hlc = HlcTimestamp::default();
        for objs in snap.objects.values() {
            for vs in objs.values() {
                for v in vs {
                    if v.hlc > init_hlc {
                        init_hlc = v.hlc.clone();
                    }
                }
            }
        }

        Ok(Self {
            root,
            db,
            state: RwLock::new(snap),
            hlc: RwLock::new(init_hlc),
        })
    }

    fn load_from_db(db: &Database) -> Result<CatalogSnapshot> {
        let mut snap = CatalogSnapshot::default();
        let rtx = db.begin_read().map_err(db_err)?;

        let btbl = rtx.open_table(BUCKETS_TABLE).map_err(db_err)?;
        for entry in btbl.iter().map_err(db_err)? {
            let (k, v) = entry.map_err(db_err)?;
            let cfg: BucketConfig = serde_json::from_slice(v.value())
                .map_err(|e| S3FlyError::Serialization(e.to_string()))?;
            snap.buckets.insert(k.value().to_string(), cfg);
            snap.objects.entry(k.value().to_string()).or_default();
        }

        let otbl = rtx.open_table(OBJECTS_TABLE).map_err(db_err)?;
        for entry in otbl.iter().map_err(db_err)? {
            let (k, v) = entry.map_err(db_err)?;
            let composite = k.value();
            if let Some((bucket, obj_key)) = composite.split_once('\0') {
                let versions: Vec<ObjectMetadata> = serde_json::from_slice(v.value())
                    .map_err(|e| S3FlyError::Serialization(e.to_string()))?;
                snap.objects
                    .entry(bucket.to_string())
                    .or_default()
                    .insert(obj_key.to_string(), versions);
            }
        }

        let mtbl = rtx.open_table(MULTIPART_TABLE).map_err(db_err)?;
        for entry in mtbl.iter().map_err(db_err)? {
            let (k, v) = entry.map_err(db_err)?;
            let up: MultipartUpload = serde_json::from_slice(v.value())
                .map_err(|e| S3FlyError::Serialization(e.to_string()))?;
            snap.multipart_uploads.insert(k.value().to_string(), up);
        }

        Ok(snap)
    }

    fn write_full_snapshot(db: &Database, snap: &CatalogSnapshot) -> Result<()> {
        let wtx = db.begin_write().map_err(db_err)?;
        {
            let mut btbl = wtx.open_table(BUCKETS_TABLE).map_err(db_err)?;
            for (name, cfg) in &snap.buckets {
                let bytes =
                    serde_json::to_vec(cfg).map_err(|e| S3FlyError::Serialization(e.to_string()))?;
                btbl.insert(name.as_str(), bytes.as_slice()).map_err(db_err)?;
            }
            let mut otbl = wtx.open_table(OBJECTS_TABLE).map_err(db_err)?;
            for (bucket, objs) in &snap.objects {
                for (key, versions) in objs {
                    let rk = obj_row_key(bucket, key);
                    let bytes = serde_json::to_vec(versions)
                        .map_err(|e| S3FlyError::Serialization(e.to_string()))?;
                    otbl.insert(rk.as_str(), bytes.as_slice()).map_err(db_err)?;
                }
            }
            let mut mtbl = wtx.open_table(MULTIPART_TABLE).map_err(db_err)?;
            for (uid, up) in &snap.multipart_uploads {
                let bytes =
                    serde_json::to_vec(up).map_err(|e| S3FlyError::Serialization(e.to_string()))?;
                mtbl.insert(uid.as_str(), bytes.as_slice()).map_err(db_err)?;
            }
        }
        wtx.commit().map_err(db_err)?;
        Ok(())
    }

    fn persist_bucket(&self, cfg: &BucketConfig) -> Result<()> {
        let bytes = serde_json::to_vec(cfg).map_err(|e| S3FlyError::Serialization(e.to_string()))?;
        let wtx = self.db.begin_write().map_err(db_err)?;
        {
            let mut btbl = wtx.open_table(BUCKETS_TABLE).map_err(db_err)?;
            btbl.insert(cfg.name.as_str(), bytes.as_slice())
                .map_err(db_err)?;
        }
        wtx.commit().map_err(db_err)?;
        Ok(())
    }

    fn persist_object_versions(
        &self,
        bucket: &str,
        key: &str,
        versions: &[ObjectMetadata],
    ) -> Result<()> {
        let rk = obj_row_key(bucket, key);
        let wtx = self.db.begin_write().map_err(db_err)?;
        {
            let mut otbl = wtx.open_table(OBJECTS_TABLE).map_err(db_err)?;
            if versions.is_empty() {
                otbl.remove(rk.as_str()).map_err(db_err)?;
            } else {
                let bytes = serde_json::to_vec(versions)
                    .map_err(|e| S3FlyError::Serialization(e.to_string()))?;
                otbl.insert(rk.as_str(), bytes.as_slice()).map_err(db_err)?;
            }
        }
        wtx.commit().map_err(db_err)?;
        Ok(())
    }

    fn persist_multipart(&self, upload: &MultipartUpload) -> Result<()> {
        let bytes =
            serde_json::to_vec(upload).map_err(|e| S3FlyError::Serialization(e.to_string()))?;
        let wtx = self.db.begin_write().map_err(db_err)?;
        {
            let mut mtbl = wtx.open_table(MULTIPART_TABLE).map_err(db_err)?;
            mtbl.insert(upload.upload_id.as_str(), bytes.as_slice())
                .map_err(db_err)?;
        }
        wtx.commit().map_err(db_err)?;
        Ok(())
    }

    fn delete_multipart_row(&self, upload_id: &str) -> Result<()> {
        let wtx = self.db.begin_write().map_err(db_err)?;
        {
            let mut mtbl = wtx.open_table(MULTIPART_TABLE).map_err(db_err)?;
            mtbl.remove(upload_id).map_err(db_err)?;
        }
        wtx.commit().map_err(db_err)?;
        Ok(())
    }

    /// Advance the local Hybrid Logical Clock (HLC) for a write event.
    pub fn tick_hlc(&self, node_id: &str) -> HlcTimestamp {
        let now_ms = Utc::now().timestamp_millis().max(0) as u64;
        let mut hlc = self.hlc.write();
        let next = HlcTimestamp::tick(Some(&*hlc), now_ms, node_id);
        *hlc = next.clone();
        next
    }

    /// Merge a remote peer's HLC timestamp into our local clock.
    pub fn observe_hlc(&self, remote: &HlcTimestamp, node_id: &str) -> HlcTimestamp {
        let now_ms = Utc::now().timestamp_millis().max(0) as u64;
        let mut hlc = self.hlc.write();
        let next = HlcTimestamp::observe(&hlc, remote, now_ms, node_id);
        *hlc = next.clone();
        next
    }

    /// Return the current local Hybrid Logical Clock snapshot without advancing it.
    pub fn current_hlc(&self) -> HlcTimestamp {
        self.hlc.read().clone()
    }

    // -------------------------------------------------------------------------
    // Bucket Operations
    // -------------------------------------------------------------------------

    pub fn create_bucket(&self, name: &str, erasure_profile: ErasureProfile) -> Result<BucketConfig> {
        self.create_bucket_with_visibility(name, erasure_profile, StorageVisibility::Common, None, None)
    }

    pub fn create_bucket_with_visibility(
        &self,
        name: &str,
        erasure_profile: ErasureProfile,
        visibility: StorageVisibility,
        owner_group_id: Option<String>,
        vault_owner_id: Option<String>,
    ) -> Result<BucketConfig> {
        validate_bucket_name(name)?;
        let mut guard = self.state.write();
        if guard.buckets.contains_key(name) {
            return Err(S3FlyError::BucketAlreadyOwnedByYou(name.to_string()));
        }
        let mut cfg = BucketConfig::new(name, erasure_profile);
        cfg.visibility = visibility;
        cfg.owner_group_id = owner_group_id;
        cfg.vault_owner_id = vault_owner_id;
        guard.buckets.insert(name.to_string(), cfg.clone());
        guard.objects.entry(name.to_string()).or_default();
        self.persist_bucket(&cfg)?;
        Ok(cfg)
    }

    pub fn set_bucket_visibility(
        &self,
        name: &str,
        visibility: StorageVisibility,
        owner_group_id: Option<String>,
        vault_owner_id: Option<String>,
    ) -> Result<BucketConfig> {
        let mut guard = self.state.write();
        let b = guard
            .buckets
            .get_mut(name)
            .ok_or_else(|| S3FlyError::NoSuchBucket(name.to_string()))?;
        b.visibility = visibility;
        if owner_group_id.is_some() {
            b.owner_group_id = owner_group_id;
        }
        if visibility.is_private_vault() {
            b.vault_owner_id = vault_owner_id;
        } else {
            b.vault_owner_id = None;
        }
        let out = b.clone();
        self.persist_bucket(&out)?;
        Ok(out)
    }

    pub fn delete_bucket(&self, name: &str) -> Result<()> {
        let mut guard = self.state.write();
        if !guard.buckets.contains_key(name) {
            return Err(S3FlyError::NoSuchBucket(name.to_string()));
        }
        let objects = guard.objects.get(name);
        if objects.is_some_and(|objects| {
            objects
                .values()
                .flatten()
                .any(|version| !is_internal_tombstone(version))
        }) {
            return Err(S3FlyError::BucketNotEmpty(name.to_string()));
        }

        let wtx = self.db.begin_write().map_err(db_err)?;
        {
            let mut buckets = wtx.open_table(BUCKETS_TABLE).map_err(db_err)?;
            let mut rows = wtx.open_table(OBJECTS_TABLE).map_err(db_err)?;
            buckets.remove(name).map_err(db_err)?;
            for key in objects.into_iter().flat_map(|objects| objects.keys()) {
                let row = obj_row_key(name, key);
                rows.remove(row.as_str()).map_err(db_err)?;
            }
        }
        wtx.commit().map_err(db_err)?;
        guard.buckets.remove(name);
        guard.objects.remove(name);
        Ok(())
    }

    /// Safely purge cached buckets (along with their persisted objects and in-flight multipart
    /// rows) that fail the caller's membership predicate, preserving authorized & standalone buckets.
    pub fn purge_buckets_where(&self, mut should_purge: impl FnMut(&BucketConfig) -> bool) -> Result<Vec<String>> {
        let mut guard = self.state.write();
        let doomed: Vec<String> = guard
            .buckets
            .values()
            .filter(|cfg| should_purge(cfg))
            .map(|cfg| cfg.name.clone())
            .collect();
        if doomed.is_empty() {
            return Ok(Vec::new());
        }

        let doomed_set: HashSet<&str> = doomed.iter().map(String::as_str).collect();
        let multipart_ids: Vec<String> = guard
            .multipart_uploads
            .iter()
            .filter(|(_, up)| doomed_set.contains(up.bucket.as_str()))
            .map(|(uid, _)| uid.clone())
            .collect();

        let wtx = self.db.begin_write().map_err(db_err)?;
        {
            let mut buckets = wtx.open_table(BUCKETS_TABLE).map_err(db_err)?;
            let mut rows = wtx.open_table(OBJECTS_TABLE).map_err(db_err)?;
            let mut multiparts = wtx.open_table(MULTIPART_TABLE).map_err(db_err)?;
            for bname in &doomed {
                buckets.remove(bname.as_str()).map_err(db_err)?;
                if let Some(objs) = guard.objects.get(bname) {
                    for key in objs.keys() {
                        let rk = obj_row_key(bname, key);
                        rows.remove(rk.as_str()).map_err(db_err)?;
                    }
                }
            }
            for uid in &multipart_ids {
                multiparts.remove(uid.as_str()).map_err(db_err)?;
            }
        }
        wtx.commit().map_err(db_err)?;

        for bname in &doomed {
            guard.buckets.remove(bname);
            guard.objects.remove(bname);
        }
        for uid in &multipart_ids {
            guard.multipart_uploads.remove(uid);
        }
        Ok(doomed)
    }

    pub fn get_bucket(&self, name: &str) -> Result<BucketConfig> {
        let guard = self.state.read();
        guard
            .buckets
            .get(name)
            .cloned()
            .ok_or_else(|| S3FlyError::NoSuchBucket(name.to_string()))
    }

    pub fn list_buckets(&self) -> Vec<BucketConfig> {
        self.state.read().buckets.values().cloned().collect()
    }

    pub fn set_bucket_versioning(&self, name: &str, versioning: VersioningState) -> Result<()> {
        let mut guard = self.state.write();
        let b = guard
            .buckets
            .get_mut(name)
            .ok_or_else(|| S3FlyError::NoSuchBucket(name.to_string()))?;
        b.versioning = versioning;
        let cloned = b.clone();
        self.persist_bucket(&cloned)
    }

    pub fn set_bucket_encryption(&self, name: &str, encryption: EncryptionConfig) -> Result<()> {
        let mut guard = self.state.write();
        let b = guard
            .buckets
            .get_mut(name)
            .ok_or_else(|| S3FlyError::NoSuchBucket(name.to_string()))?;
        b.encryption = encryption;
        let cloned = b.clone();
        self.persist_bucket(&cloned)
    }

    pub fn set_bucket_lifecycle(&self, name: &str, rules: Vec<LifecycleRule>) -> Result<()> {
        let mut guard = self.state.write();
        let b = guard
            .buckets
            .get_mut(name)
            .ok_or_else(|| S3FlyError::NoSuchBucket(name.to_string()))?;
        b.lifecycle_rules = rules;
        let cloned = b.clone();
        self.persist_bucket(&cloned)
    }

    pub fn set_bucket_tags(&self, name: &str, tags: BTreeMap<String, String>) -> Result<()> {
        let mut guard = self.state.write();
        let b = guard
            .buckets
            .get_mut(name)
            .ok_or_else(|| S3FlyError::NoSuchBucket(name.to_string()))?;
        b.tags = tags;
        let cloned = b.clone();
        self.persist_bucket(&cloned)
    }

    pub fn set_bucket_policy(&self, name: &str, policy: Option<String>) -> Result<()> {
        let mut guard = self.state.write();
        let b = guard
            .buckets
            .get_mut(name)
            .ok_or_else(|| S3FlyError::NoSuchBucket(name.to_string()))?;
        b.policy_json = policy;
        let cloned = b.clone();
        self.persist_bucket(&cloned)
    }

    pub fn set_bucket_cors(&self, name: &str, rules: Vec<CorsRule>) -> Result<()> {
        let mut guard = self.state.write();
        let b = guard
            .buckets
            .get_mut(name)
            .ok_or_else(|| S3FlyError::NoSuchBucket(name.to_string()))?;
        b.cors_rules = rules;
        let cloned = b.clone();
        self.persist_bucket(&cloned)
    }

    // -------------------------------------------------------------------------
    // Object Metadata & Versioning Operations
    // -------------------------------------------------------------------------

    pub fn put_object_meta(&self, mut meta: ObjectMetadata) -> Result<ObjectMetadata> {
        let mut guard = self.state.write();
        if meta.hlc.physical_ms == 0 {
            meta.hlc = self.tick_hlc("local");
        }
        if meta.revision_id.is_empty() {
            meta.revision_id = Uuid::new_v4().to_string();
        }
        let versioning = guard
            .buckets
            .get(&meta.bucket)
            .ok_or_else(|| S3FlyError::NoSuchBucket(meta.bucket.clone()))?
            .versioning;

        let bucket_name = meta.bucket.clone();
        let obj_key = meta.key.clone();
        let versions = guard
            .objects
            .entry(bucket_name.clone())
            .or_default()
            .entry(obj_key.clone())
            .or_default();

        match versioning {
            VersioningState::Enabled => {
                for existing in versions.iter_mut() {
                    existing.is_latest = false;
                }
                meta.is_latest = true;
                versions.push(meta.clone());
            }
            VersioningState::Suspended => {
                for existing in versions.iter_mut() {
                    existing.is_latest = false;
                }
                versions.retain(|v| v.version_id != "null");
                meta.version_id = "null".to_string();
                meta.is_latest = true;
                versions.push(meta.clone());
            }
            VersioningState::Disabled => {
                if versions
                    .iter()
                    .any(|version| is_unversioned_tombstone(version) && meta.hlc <= version.hlc)
                {
                    return Err(S3FlyError::PreconditionFailed(
                        "Object was deleted while this upload was committing".into(),
                    ));
                }
                meta.version_id = "null".to_string();
                meta.is_latest = true;
                self.persist_object_versions(&bucket_name, &obj_key, std::slice::from_ref(&meta))?;
                versions.clear();
                versions.push(meta.clone());
                return Ok(meta);
            }
        }

        let versions_cloned = versions.clone();
        self.persist_object_versions(&bucket_name, &obj_key, &versions_cloned)?;
        Ok(meta)
    }

    pub fn get_object_meta(
        &self,
        bucket: &str,
        key: &str,
        version_id: Option<&str>,
    ) -> Result<ObjectMetadata> {
        let guard = self.state.read();
        if !guard.buckets.contains_key(bucket) {
            return Err(S3FlyError::NoSuchBucket(bucket.to_string()));
        }
        let versions = guard
            .objects
            .get(bucket)
            .and_then(|m| m.get(key))
            .ok_or_else(|| S3FlyError::NoSuchKey(key.to_string()))?;

        let meta = match version_id {
            Some(vid) => versions
                .iter()
                .find(|v| v.version_id == vid)
                .ok_or_else(|| S3FlyError::NoSuchVersion(vid.to_string()))?,
            None => versions
                .iter()
                .rev()
                .find(|v| v.is_latest)
                .or_else(|| versions.last())
                .ok_or_else(|| S3FlyError::NoSuchKey(key.to_string()))?,
        };

        if is_internal_tombstone(meta) {
            if let Some(vid) = version_id {
                if is_version_purge_tombstone(meta) {
                    return Err(S3FlyError::NoSuchVersion(vid.to_string()));
                }
            }
            return Err(S3FlyError::NoSuchKey(key.to_string()));
        }
        if meta.is_delete_marker {
            return Err(S3FlyError::NoSuchKey(format!("{key} (delete marker)")));
        }
        Ok(meta.clone())
    }

    pub fn record_object_access(&self, bucket: &str, key: &str, version_id: &str) -> u64 {
        let mut guard = self.state.write();
        if let Some(versions) = guard.objects.get_mut(bucket).and_then(|m| m.get_mut(key)) {
            if let Some(v) = versions.iter_mut().find(|v| v.version_id == version_id) {
                v.access_count += 1;
                v.last_accessed = Utc::now();
                return v.access_count;
            }
        }
        0
    }

    pub fn update_object_shards(
        &self,
        bucket: &str,
        key: &str,
        version_id: &str,
        shard_index: usize,
        assigned_nodes: Vec<String>,
    ) -> Result<()> {
        let mut guard = self.state.write();
        if let Some(versions) = guard.objects.get_mut(bucket).and_then(|m| m.get_mut(key)) {
            let mut changed = false;
            if let Some(v) = versions.iter_mut().find(|v| v.version_id == version_id) {
                if let Some(s) = v.shards.get_mut(shard_index) {
                    s.assigned_nodes = assigned_nodes.clone();
                    changed = true;
                }
                // Keep stripe 0 in sync for single-stripe objects
                if v.stripes.len() == 1 {
                    if let Some(s) = v.stripes[0].shards.get_mut(shard_index) {
                        s.assigned_nodes = assigned_nodes;
                        changed = true;
                    }
                }
            }
            if changed {
                let cloned = versions.clone();
                self.persist_object_versions(bucket, key, &cloned)?;
            }
        }
        Ok(())
    }

    /// Update shard host assignments for a specific stripe of a chunked streaming object.
    pub fn update_stripe_shards(
        &self,
        bucket: &str,
        key: &str,
        version_id: &str,
        stripe_index: usize,
        shard_index: usize,
        assigned_nodes: Vec<String>,
    ) -> Result<()> {
        let mut guard = self.state.write();
        if let Some(versions) = guard.objects.get_mut(bucket).and_then(|m| m.get_mut(key)) {
            let mut changed = false;
            if let Some(v) = versions.iter_mut().find(|v| v.version_id == version_id) {
                if let Some(st) = v.stripes.get_mut(stripe_index) {
                    if let Some(s) = st.shards.get_mut(shard_index) {
                        s.assigned_nodes = assigned_nodes.clone();
                        changed = true;
                    }
                }
                if stripe_index == 0 {
                    if let Some(s) = v.shards.get_mut(shard_index) {
                        s.assigned_nodes = assigned_nodes;
                        changed = true;
                    }
                }
            }
            if changed {
                let cloned = versions.clone();
                self.persist_object_versions(bucket, key, &cloned)?;
            }
        }
        Ok(())
    }

    pub fn set_object_tags(
        &self,
        bucket: &str,
        key: &str,
        version_id: Option<&str>,
        tags: BTreeMap<String, String>,
    ) -> Result<()> {
        let mut guard = self.state.write();
        if !guard.buckets.contains_key(bucket) {
            return Err(S3FlyError::NoSuchBucket(bucket.to_string()));
        }
        let versions = guard
            .objects
            .get_mut(bucket)
            .and_then(|m| m.get_mut(key))
            .ok_or_else(|| S3FlyError::NoSuchKey(key.to_string()))?;

        let target = match version_id {
            Some(vid) => versions
                .iter_mut()
                .find(|v| v.version_id == vid)
                .ok_or_else(|| S3FlyError::NoSuchVersion(vid.to_string()))?,
            None => versions
                .iter_mut()
                .rev()
                .find(|v| v.is_latest)
                .ok_or_else(|| S3FlyError::NoSuchKey(key.to_string()))?,
        };
        if is_internal_tombstone(target) {
            return Err(S3FlyError::NoSuchKey(key.to_string()));
        }
        target.tags = tags;
        let cloned = versions.clone();
        self.persist_object_versions(bucket, key, &cloned)
    }

    /// Delete an object or a specific version.
    /// If `force_ransomware_protection` is true, automatically enables versioning & inserts a
    /// recoverable DeleteMarker instead of destroying data!
    pub fn delete_object(
        &self,
        bucket: &str,
        key: &str,
        version_id: Option<&str>,
        force_ransomware_protection: bool,
    ) -> Result<(bool, Option<String>)> {
        self.delete_object_for_node(bucket, key, version_id, force_ransomware_protection, "local")
    }

    /// Delete an object or a specific version, stamping HLC events with `node_id`.
    pub fn delete_object_for_node(
        &self,
        bucket: &str,
        key: &str,
        version_id: Option<&str>,
        force_ransomware_protection: bool,
        node_id: &str,
    ) -> Result<(bool, Option<String>)> {
        let mut guard = self.state.write();
        let bucket_cfg = guard
            .buckets
            .get_mut(bucket)
            .ok_or_else(|| S3FlyError::NoSuchBucket(bucket.to_string()))?;

        if force_ransomware_protection && bucket_cfg.ransomware_shield {
            let mut protected = bucket_cfg.clone();
            protected.versioning = VersioningState::Enabled;
            self.persist_bucket(&protected)?;
            *bucket_cfg = protected;
        }
        let versioning = bucket_cfg.versioning;
        let erasure_profile = bucket_cfg.erasure_profile;
        let bucket_visibility = bucket_cfg.visibility;
        let bucket_vault_owner_id = bucket_cfg.vault_owner_id.clone();
        let unversioned = versioning == VersioningState::Disabled;
        let bucket_map = guard.objects.entry(bucket.to_string()).or_default();

        if let Some(vid) = version_id {
            if !unversioned || vid != "null" {
                if let Some(versions) = bucket_map.get_mut(key) {
                    if let Some(idx) = versions
                        .iter()
                        .position(|v| v.version_id == vid && !is_internal_tombstone(v))
                    {
                        let target = versions[idx].clone();
                        self.observe_hlc(&target.hlc, node_id);
                        let now = Utc::now();
                        let purge_tombstone = ObjectMetadata {
                            bucket: bucket.to_string(),
                            key: key.to_string(),
                            version_id: vid.to_string(),
                            revision_id: format!("{VERSION_PURGE_PREFIX}{}", Uuid::new_v4()),
                            encryption_version_id: None,
                            is_delete_marker: true,
                            is_latest: false,
                            size: 0,
                            etag: String::new(),
                            content_type: String::new(),
                            blake3_root: String::new(),
                            user_metadata: BTreeMap::new(),
                            tags: BTreeMap::new(),
                            storage_class: "STANDARD".to_string(),
                            encrypted: false,
                            sse_nonce: None,
                            created_at: now,
                            erasure_profile,
                            encoded_payload_len: 0,
                            shards: Vec::new(),
                            stripes: Vec::new(),
                            hlc: self.tick_hlc(node_id),
                            key_epoch: 0,
                            access_count: 0,
                            last_accessed: now,
                            storage_scope: target.storage_scope,
                            uploaded_by_id: String::new(),
                            uploaded_by_name: String::new(),
                            uploaded_from_device: String::new(),
                            vault_owner_id: target.vault_owner_id.clone(),
                            encrypted_key_b64: None,
                            encrypted_key_nonce: None,
                            redundancy_strategy: None,
                            object_class: None,
                            compression: s3_fly_core::CompressionCodec::None,
                            original_uncompressed_size: 0,
                            dedup_chunks: Vec::new(),
                            manifest_signature_hex: None,
                            manifest_signer_pubkey_hex: None,
                            write_count: 0,
                        };
                        let mut remaining = versions.clone();
                        remaining[idx] = purge_tombstone;
                        refresh_is_latest(&mut remaining);
                        self.persist_object_versions(bucket, key, &remaining)?;
                        *versions = remaining;
                        return Ok((false, Some(vid.to_string())));
                    }
                }
                return Ok((false, None));
            }
        }

        let current = bucket_map.get(key);
        let latest_non_purge = current.and_then(|versions| {
            versions
                .iter()
                .rev()
                .find(|version| version.is_latest && !is_version_purge_tombstone(version))
                .or_else(|| {
                    versions
                        .iter()
                        .rev()
                        .find(|version| !is_version_purge_tombstone(version))
                })
        });

        let (storage_scope, vault_owner_id) = if unversioned {
            let Some(live) = latest_non_purge.filter(|version| !version.is_delete_marker) else {
                return Ok((false, None));
            };
            (live.storage_scope, live.vault_owner_id.clone())
        } else if let Some(live) = latest_non_purge {
            (live.storage_scope, live.vault_owner_id.clone())
        } else {
            (bucket_visibility, bucket_vault_owner_id)
        };

        if let Some(existing) = current {
            for entry in existing {
                if entry.hlc.physical_ms > 0 {
                    self.observe_hlc(&entry.hlc, node_id);
                }
            }
        }

        let marker_id = if versioning == VersioningState::Enabled {
            Uuid::new_v4().to_string()
        } else {
            "null".to_string()
        };
        let revision_id = if unversioned {
            format!("{UNVERSIONED_DELETE_PREFIX}{}", Uuid::new_v4())
        } else {
            Uuid::new_v4().to_string()
        };
        let now = Utc::now();
        let marker = ObjectMetadata {
            bucket: bucket.to_string(),
            key: key.to_string(),
            version_id: marker_id.clone(),
            revision_id,
            encryption_version_id: None,
            is_delete_marker: true,
            is_latest: true,
            size: 0,
            etag: String::new(),
            content_type: String::new(),
            blake3_root: String::new(),
            user_metadata: BTreeMap::new(),
            tags: BTreeMap::new(),
            storage_class: "STANDARD".to_string(),
            encrypted: false,
            sse_nonce: None,
            created_at: now,
            erasure_profile,
            encoded_payload_len: 0,
            shards: Vec::new(),
            stripes: Vec::new(),
            hlc: self.tick_hlc(node_id),
            key_epoch: 0,
            access_count: 0,
            last_accessed: now,
            storage_scope,
            uploaded_by_id: String::new(),
            uploaded_by_name: String::new(),
            uploaded_from_device: String::new(),
            vault_owner_id,
            encrypted_key_b64: None,
            encrypted_key_nonce: None,
            redundancy_strategy: None,
            object_class: None,
            compression: s3_fly_core::CompressionCodec::None,
            original_uncompressed_size: 0,
            dedup_chunks: Vec::new(),
            manifest_signature_hex: None,
            manifest_signer_pubkey_hex: None,
            write_count: 0,
        };
        let mut next = if unversioned {
            Vec::new()
        } else {
            current.cloned().unwrap_or_default()
        };
        if versioning == VersioningState::Suspended {
            next.retain(|version| !is_unversioned_tombstone(version));
        }
        next.push(marker);
        refresh_is_latest(&mut next);
        self.persist_object_versions(bucket, key, &next)?;
        bucket_map.insert(key.to_string(), next);

        if unversioned {
            Ok((false, version_id.map(str::to_owned)))
        } else {
            Ok((true, Some(marker_id)))
        }
    }

    /// Standard S3 `ListObjectsV2` with `prefix`, `delimiter`, `max_keys`, and `continuation_token`.
    pub fn list_objects_v2(
        &self,
        bucket: &str,
        prefix: &str,
        delimiter: Option<&str>,
        max_keys: usize,
        continuation_token: Option<&str>,
    ) -> Result<ListObjectsResult> {
        self.list_objects_v2_where(bucket, prefix, delimiter, max_keys, continuation_token, |_| true)
    }

    pub fn list_objects_v2_where(
        &self,
        bucket: &str,
        prefix: &str,
        delimiter: Option<&str>,
        max_keys: usize,
        continuation_token: Option<&str>,
        visible: impl Fn(&ObjectMetadata) -> bool,
    ) -> Result<ListObjectsResult> {
        let guard = self.state.read();
        if !guard.buckets.contains_key(bucket) {
            return Err(S3FlyError::NoSuchBucket(bucket.to_string()));
        }

        let max_keys = max_keys.clamp(1, 1000);
        let mut contents = Vec::new();
        let mut common_prefixes = BTreeSet::new();
        let mut is_truncated = false;
        let mut next_token = None;

        if let Some(bucket_objs) = guard.objects.get(bucket) {
            for (key, versions) in bucket_objs.iter() {
                if !key.starts_with(prefix) {
                    continue;
                }
                if let Some(token) = continuation_token {
                    if key.as_str() <= token {
                        continue;
                    }
                }
                let Some(latest) = versions.iter().rev().find(|v| v.is_latest) else {
                    continue;
                };
                if latest.is_delete_marker || !visible(latest) {
                    continue;
                }

                if let Some(delim) = delimiter {
                    if !delim.is_empty() {
                        let rest = &key[prefix.len()..];
                        if let Some(pos) = rest.find(delim) {
                            let cp = format!("{prefix}{}", &rest[..pos + delim.len()]);
                            common_prefixes.insert(cp);
                            continue;
                        }
                    }
                }

                if contents.len() >= max_keys {
                    is_truncated = true;
                    next_token = contents.last().map(|o: &ObjectMetadata| o.key.clone());
                    break;
                }
                contents.push(latest.clone());
            }
        }

        Ok(ListObjectsResult {
            bucket: bucket.to_string(),
            prefix: prefix.to_string(),
            delimiter: delimiter.map(String::from),
            max_keys,
            is_truncated,
            next_continuation_token: next_token,
            contents,
            common_prefixes: common_prefixes.into_iter().collect(),
        })
    }

    pub fn list_object_versions(&self, bucket: &str, prefix: &str) -> Result<Vec<ObjectMetadata>> {
        let guard = self.state.read();
        if !guard.buckets.contains_key(bucket) {
            return Err(S3FlyError::NoSuchBucket(bucket.to_string()));
        }
        let mut out = Vec::new();
        if let Some(bucket_objs) = guard.objects.get(bucket) {
            for (key, versions) in bucket_objs {
                if key.starts_with(prefix) {
                    out.extend(
                        versions
                            .iter()
                            .filter(|version| !is_internal_tombstone(version))
                            .cloned(),
                    );
                }
            }
        }
        Ok(out)
    }

    /// Return every non-delete-marker object version across all buckets (used by Macrophage scrubber).
    pub fn all_live_objects(&self) -> Vec<ObjectMetadata> {
        let guard = self.state.read();
        let mut out = Vec::new();
        for objs in guard.objects.values() {
            for versions in objs.values() {
                for v in versions {
                    if !v.is_delete_marker && (!v.shards.is_empty() || !v.stripes.is_empty()) {
                        out.push(v.clone());
                    }
                }
            }
        }
        out
    }

    /// Classify known shards before responding to a cluster-wide raw read.
    pub fn has_scoped_shard(&self, hash: &str) -> bool {
        let state = self.state.read();
        state.objects.iter().any(|(bucket, rows)| {
            let bucket_scoped = state.buckets.get(bucket).is_some_and(|config| {
                config.owner_group_id.is_some() || config.visibility != StorageVisibility::Common
            });
            rows.values().flatten().any(|object| {
                (bucket_scoped || object.storage_scope != StorageVisibility::Common || object.key_epoch > 0)
                    && (object.shards.iter().any(|s| s.blake3_hash == hash)
                        || object.stripes.iter().any(|stripe| stripe.shards.iter().any(|s| s.blake3_hash == hash)))
            })
        })
    }

    /// Return the set of every content-addressed BLAKE3 shard hash currently referenced by any
    /// live or retained version in the catalog (used by safe orphan shard garbage collection).
    pub fn all_referenced_shard_hashes(&self) -> HashSet<String> {
        let guard = self.state.read();
        let mut live = HashSet::new();
        for objs in guard.objects.values() {
            for versions in objs.values() {
                for v in versions {
                    if v.is_delete_marker {
                        continue;
                    }
                    for h in v.all_shard_hashes() {
                        live.insert(h);
                    }
                }
            }
        }
        live
    }

    // -------------------------------------------------------------------------
    // Multipart Upload Operations
    // -------------------------------------------------------------------------

    pub fn create_multipart_upload(
        &self,
        bucket: &str,
        key: &str,
        content_type: String,
        user_metadata: BTreeMap<String, String>,
    ) -> Result<MultipartUpload> {
        let mut guard = self.state.write();
        if !guard.buckets.contains_key(bucket) {
            return Err(S3FlyError::NoSuchBucket(bucket.to_string()));
        }
        let upload_id = Uuid::new_v4().to_string();
        let upload = MultipartUpload {
            upload_id: upload_id.clone(),
            bucket: bucket.to_string(),
            key: key.to_string(),
            content_type,
            user_metadata,
            initiated_at: Utc::now(),
            parts: BTreeMap::new(),
        };
        fs::create_dir_all(self.root.join("multipart").join(&upload_id))?;
        guard.multipart_uploads.insert(upload_id, upload.clone());
        self.persist_multipart(&upload)?;
        Ok(upload)
    }

    pub fn put_multipart_part(
        &self,
        upload_id: &str,
        part_number: u32,
        data: &[u8],
    ) -> Result<MultipartPart> {
        if !(1..=10000).contains(&part_number) {
            return Err(S3FlyError::InvalidPart(
                "partNumber must be between 1 and 10000".into(),
            ));
        }
        let etag = s3_fly_core::crypto::md5_etag(data);
        let blake3_hash = s3_fly_core::crypto::blake3_hex(data);
        let part_dir = self.root.join("multipart").join(upload_id);
        let part_path = part_dir.join(format!("{part_number:05}.part"));

        let mut guard = self.state.write();
        let upload = guard
            .multipart_uploads
            .get_mut(upload_id)
            .ok_or_else(|| S3FlyError::NoSuchUpload(upload_id.to_string()))?;

        fs::create_dir_all(&part_dir)?;
        let tmp = part_dir.join(format!("{part_number:05}.tmp"));
        {
            let mut f = File::create(&tmp)?;
            f.write_all(data)?;
            f.sync_all()?;
        }
        fs::rename(&tmp, &part_path)?;

        let part = MultipartPart {
            part_number,
            etag,
            size: data.len() as u64,
            blake3_hash,
            uploaded_at: Utc::now(),
        };
        upload.parts.insert(part_number, part.clone());
        let upload_cloned = upload.clone();
        self.persist_multipart(&upload_cloned)?;
        Ok(part)
    }

    /// Prepare ordered on-disk part file paths + final multipart ETag for zero-OOM streaming
    /// stripe-by-stripe completion (never concatenates a multi-GB upload into RAM!).
    pub fn prepare_multipart_stream(
        &self,
        upload_id: &str,
        requested_parts: &[(u32, String)],
    ) -> Result<(MultipartUpload, Vec<PathBuf>, String)> {
        let guard = self.state.read();
        let upload = guard
            .multipart_uploads
            .get(upload_id)
            .cloned()
            .ok_or_else(|| S3FlyError::NoSuchUpload(upload_id.to_string()))?;
        drop(guard);

        let part_dir = self.root.join("multipart").join(upload_id);
        let mut paths = Vec::new();
        let mut etags = Vec::new();

        let part_nums: Vec<u32> = if requested_parts.is_empty() {
            upload.parts.keys().copied().collect()
        } else {
            requested_parts.iter().map(|(n, _)| *n).collect()
        };

        for part_num in part_nums {
            let meta = upload.parts.get(&part_num).ok_or_else(|| {
                S3FlyError::InvalidPart(format!("missing part {part_num} in upload {upload_id}"))
            })?;
            let path = part_dir.join(format!("{part_num:05}.part"));
            if !path.exists() {
                return Err(S3FlyError::InvalidPart(format!(
                    "part file {part_num} missing on disk for upload {upload_id}"
                )));
            }
            paths.push(path);
            etags.push(meta.etag.clone());
        }

        let final_etag = s3_fly_core::crypto::multipart_etag(&etags);
        Ok((upload, paths, final_etag))
    }

    pub fn assemble_multipart_upload(
        &self,
        upload_id: &str,
        requested_parts: &[(u32, String)],
    ) -> Result<(MultipartUpload, Vec<u8>, String)> {
        let (upload, paths, final_etag) =
            self.prepare_multipart_stream(upload_id, requested_parts)?;
        let mut combined = Vec::new();
        for path in paths {
            let bytes = fs::read(path)?;
            combined.extend_from_slice(&bytes);
        }
        self.abort_multipart_upload(upload_id)?;
        Ok((upload, combined, final_etag))
    }

    pub fn abort_multipart_upload(&self, upload_id: &str) -> Result<()> {
        let mut guard = self.state.write();
        guard.multipart_uploads.remove(upload_id);
        let part_dir = self.root.join("multipart").join(upload_id);
        if part_dir.exists() {
            let _ = fs::remove_dir_all(part_dir);
        }
        self.delete_multipart_row(upload_id)
    }

    pub fn list_multipart_uploads(&self, bucket: &str) -> Result<Vec<MultipartUpload>> {
        let guard = self.state.read();
        if !guard.buckets.contains_key(bucket) {
            return Err(S3FlyError::NoSuchBucket(bucket.to_string()));
        }
        Ok(guard
            .multipart_uploads
            .values()
            .filter(|u| u.bucket == bucket)
            .cloned()
            .collect())
    }

    pub fn get_multipart_upload(&self, upload_id: &str) -> Result<MultipartUpload> {
        self.state
            .read()
            .multipart_uploads
            .get(upload_id)
            .cloned()
            .ok_or_else(|| S3FlyError::NoSuchUpload(upload_id.to_string()))
    }

    // -------------------------------------------------------------------------
    // Lifecycle Reaper & Gossip CRDT Sync
    // -------------------------------------------------------------------------

    /// Evaluate all enabled lifecycle rules across all buckets and expire aged objects/versions.
    pub fn apply_lifecycle_rules(&self, now: DateTime<Utc>) -> Result<usize> {
        let mut guard = self.state.write();
        let mut expired = 0usize;
        let bucket_configs: Vec<BucketConfig> = guard.buckets.values().cloned().collect();

        let mut dirty_rows: Vec<(String, String, Vec<ObjectMetadata>)> = Vec::new();

        for bcfg in bucket_configs {
            if bcfg.lifecycle_rules.is_empty() {
                continue;
            }
            let Some(objs) = guard.objects.get_mut(&bcfg.name) else {
                continue;
            };
            let mut empty_keys = Vec::new();
            for (key, versions) in objs.iter_mut() {
                let mut key_changed = false;
                for rule in &bcfg.lifecycle_rules {
                    if !rule.enabled || !key.starts_with(&rule.prefix) {
                        continue;
                    }
                    let before = versions.len();
                    versions.retain(|v| {
                        if is_internal_tombstone(v) {
                            return true;
                        }
                        let age = now.signed_duration_since(v.created_at);
                        if v.is_latest {
                            if let Some(days) = rule.expiration_days {
                                if age >= Duration::days(days as i64) {
                                    return false;
                                }
                            }
                        } else if let Some(days) = rule.noncurrent_expiration_days {
                            if age >= Duration::days(days as i64) {
                                return false;
                            }
                        }
                        true
                    });
                    let diff = before.saturating_sub(versions.len());
                    if diff > 0 {
                        expired += diff;
                        key_changed = true;
                    }
                }
                if versions.is_empty() {
                    empty_keys.push(key.clone());
                    dirty_rows.push((bcfg.name.clone(), key.clone(), Vec::new()));
                } else {
                    if !versions.iter().any(|v| v.is_latest) {
                        refresh_is_latest(versions);
                    }
                    if key_changed {
                        dirty_rows.push((bcfg.name.clone(), key.clone(), versions.clone()));
                    }
                }
            }
            for k in empty_keys {
                objs.remove(&k);
            }
        }

        for (bname, key, versions) in dirty_rows {
            self.persist_object_versions(&bname, &key, &versions)?;
        }
        Ok(expired)
    }

    pub fn export_snapshot(&self) -> CatalogSnapshot {
        self.state.read().clone()
    }

    /// Compute a deterministic Merkle-style digest over every bucket and the full catalog so
    /// gossip peers can skip transmitting unchanged catalogs (`0` catalog bytes when in sync!).
    pub fn catalog_digest(&self) -> CatalogDigest {
        Self::digest_snapshot(&self.state.read())
    }

    /// Hash only the catalog that the receiving peer is allowed to synchronize.
    pub fn digest_snapshot(snapshot: &CatalogSnapshot) -> CatalogDigest {
        let mut bucket_digests = BTreeMap::new();
        let mut root_hasher = blake3::Hasher::new();
        for bname in snapshot.buckets.keys() {
            let mut bh = blake3::Hasher::new();
            bh.update(bname.as_bytes());
            if let Some(objs) = snapshot.objects.get(bname) {
                for (key, versions) in objs {
                    bh.update(b"\0k:");
                    bh.update(key.as_bytes());
                    for v in versions {
                        bh.update(b"\0v:");
                        bh.update(v.version_id.as_bytes());
                        bh.update(b":");
                        bh.update(v.effective_revision_id().as_bytes());
                        bh.update(b":");
                        bh.update(v.aad_version_id().as_bytes());
                        bh.update(b":");
                        bh.update(v.blake3_root.as_bytes());
                        bh.update(if v.is_delete_marker { b":dm1" } else { b":dm0" });
                        bh.update(&v.hlc.physical_ms.to_be_bytes());
                        bh.update(&v.hlc.logical.to_be_bytes());
                        bh.update(v.hlc.node_id.as_bytes());
                        for s in &v.shards {
                            for n in &s.assigned_nodes {
                                bh.update(n.as_bytes());
                            }
                        }
                        for st in &v.stripes {
                            for s in &st.shards {
                                for n in &s.assigned_nodes {
                                    bh.update(n.as_bytes());
                                }
                            }
                        }
                    }
                }
            }
            let digest_hex = bh.finalize().to_hex()[..32].to_string();
            root_hasher.update(bname.as_bytes());
            root_hasher.update(digest_hex.as_bytes());
            bucket_digests.insert(bname.clone(), digest_hex);
        }
        let root_hash = if bucket_digests.is_empty() {
            blake3_hex(b"empty-catalog")[..32].to_string()
        } else {
            root_hasher.finalize().to_hex()[..32].to_string()
        };
        CatalogDigest {
            root_hash,
            bucket_digests,
        }
    }

    /// Export ONLY the buckets whose Merkle digest differs from `remote_digests` (delta gossip!).
    pub fn export_delta_for_digests(
        &self,
        remote_digests: &BTreeMap<String, String>,
    ) -> CatalogSnapshot {
        let local_digest = self.catalog_digest();
        let guard = self.state.read();
        let mut delta = CatalogSnapshot::default();
        for (bname, bdigest) in &local_digest.bucket_digests {
            if remote_digests.get(bname) == Some(bdigest) {
                continue;
            }
            if let Some(bcfg) = guard.buckets.get(bname) {
                delta.buckets.insert(bname.clone(), bcfg.clone());
            }
            if let Some(objs) = guard.objects.get(bname) {
                delta.objects.insert(bname.clone(), objs.clone());
            }
        }
        delta
    }

    /// Monotonic HLC-ordered CRDT merge of catalog state gossiped from another host in the hive.
    /// Merges new buckets, new object versions (ordered by HLC, resilient to skewed clocks!),
    /// AND updated shard/stripe placements produced by Macrophage healing or Youth Migration!
    pub fn merge_snapshot(&self, remote: CatalogSnapshot) -> Result<usize> {
        let mut guard = self.state.write();
        let mut merged = 0usize;
        let mut dirty_buckets: Vec<BucketConfig> = Vec::new();
        let mut dirty_objects: Vec<(String, String, Vec<ObjectMetadata>)> = Vec::new();

        let mut out_of_scope = HashSet::new();
        for (bname, bcfg) in remote.buckets {
            if guard.buckets.get(&bname).is_some_and(|local| local.owner_group_id != bcfg.owner_group_id) {
                out_of_scope.insert(bname);
                continue;
            }
            if !guard.buckets.contains_key(&bname) {
                dirty_buckets.push(bcfg.clone());
                guard.buckets.insert(bname.clone(), bcfg);
                guard.objects.entry(bname).or_default();
                merged += 1;
            } else {
                guard.objects.entry(bname).or_default();
            }
        }

        let causal_order_key = |m: &ObjectMetadata| {
            (
                m.hlc.physical_ms,
                m.hlc.logical,
                m.created_at.timestamp_millis(),
                m.hlc.node_id.clone(),
                m.effective_revision_id(),
            )
        };

        for (bname, robjs) in remote.objects {
            if out_of_scope.contains(&bname) || !guard.buckets.contains_key(&bname) {
                continue;
            }
            let local_bucket = guard.objects.entry(bname.clone()).or_default();
            for (key, rversions) in robjs {
                let lversions = local_bucket.entry(key.clone()).or_default();
                let mut key_dirty = false;
                for rv in rversions {
                    if rv.hlc.physical_ms > 0 {
                        self.observe_hlc(&rv.hlc, "local");
                    }
                    let rv_rev = rv.effective_revision_id();
                    if let Some(existing) = lversions
                        .iter_mut()
                        .find(|lv| lv.effective_revision_id() == rv_rev)
                    {
                        // Exact same internal write revision: merge newly healed/migrated shard or stripe host assignments!
                        if existing.shards.len() == rv.shards.len() {
                            for (ls, rs) in existing.shards.iter_mut().zip(rv.shards.iter()) {
                                if ls.blake3_hash == rs.blake3_hash
                                    && ls.assigned_nodes != rs.assigned_nodes
                                    && !rs.assigned_nodes.is_empty()
                                {
                                    // Prefer whichever placement record is newer by HLC/timestamp or has more distinct hosts
                                    if rv.hlc > existing.hlc || ls.assigned_nodes.is_empty() {
                                        ls.assigned_nodes = rs.assigned_nodes.clone();
                                        key_dirty = true;
                                        merged += 1;
                                    }
                                }
                            }
                        }
                        if existing.stripes.len() == rv.stripes.len() && !rv.stripes.is_empty() {
                            for (lst, rst) in existing.stripes.iter_mut().zip(rv.stripes.iter()) {
                                if lst.shards.len() == rst.shards.len() {
                                    for (ls, rs) in lst.shards.iter_mut().zip(rst.shards.iter()) {
                                        if ls.blake3_hash == rs.blake3_hash
                                            && ls.assigned_nodes != rs.assigned_nodes
                                            && !rs.assigned_nodes.is_empty()
                                            && (rv.hlc > existing.hlc || ls.assigned_nodes.is_empty())
                                        {
                                            ls.assigned_nodes = rs.assigned_nodes.clone();
                                            key_dirty = true;
                                            merged += 1;
                                        }
                                    }
                                }
                            }
                        }
                    } else if let Some(existing) =
                        lversions.iter_mut().find(|lv| lv.version_id == rv.version_id)
                    {
                        // Different internal write revision sharing the same S3 version_id (e.g.
                        // overwrites in default unversioned / suspended buckets reusing `"null"`):
                        // replace with the causally newer revision so peers always converge!
                        if causal_order_key(&rv) > causal_order_key(existing) {
                            *existing = rv;
                            key_dirty = true;
                            merged += 1;
                        }
                    } else {
                        lversions.push(rv);
                        key_dirty = true;
                        merged += 1;
                    }
                }
                if key_dirty {
                    // Causal HLC ordering (falls back cleanly to created_at & revision_id)
                    lversions.sort_by_key(causal_order_key);
                    refresh_is_latest(lversions);
                    dirty_objects.push((bname.clone(), key, lversions.clone()));
                }
            }
        }

        // Keep the state lock until the merged rows are durable. Otherwise a concurrent
        // local delete can commit first and be overwritten on disk by this older merge.
        for bcfg in dirty_buckets {
            self.persist_bucket(&bcfg)?;
        }
        for (bname, key, versions) in dirty_objects {
            self.persist_object_versions(&bname, &key, &versions)?;
        }
        Ok(merged)
    }

    pub fn total_objects_and_bytes(&self) -> (usize, usize, u64) {
        let guard = self.state.read();
        let bucket_count = guard.buckets.len();
        let mut object_count = 0usize;
        let mut total_bytes = 0u64;
        for objs in guard.objects.values() {
            for versions in objs.values() {
                if let Some(latest) = versions.iter().rev().find(|v| v.is_latest) {
                    if !latest.is_delete_marker {
                        object_count += 1;
                        total_bytes += latest.size;
                    }
                }
            }
        }
        (bucket_count, object_count, total_bytes)
    }

    /// Capture live latest non-deleted objects for an immutable recovery snapshot.
    pub fn capture_live_objects(
        &self,
        bucket_filter: Option<&str>,
    ) -> BTreeMap<String, BTreeMap<String, ObjectMetadata>> {
        let guard = self.state.read();
        let mut out: BTreeMap<String, BTreeMap<String, ObjectMetadata>> = BTreeMap::new();
        for (bname, objs) in &guard.objects {
            if let Some(bf) = bucket_filter {
                if bname != bf {
                    continue;
                }
            }
            let mut bmap = BTreeMap::new();
            for (key, versions) in objs {
                if let Some(latest) = versions.iter().rev().find(|v| v.is_latest) {
                    if !latest.is_delete_marker {
                        bmap.insert(key.clone(), latest.clone());
                    }
                }
            }
            out.insert(bname.clone(), bmap);
        }
        out
    }

    /// Restore objects from an `ImmutableSnapshot`, issuing fresh bumped HLC timestamps and new
    /// latest versions so recovery propagates cleanly over gossip and overrides ransomware deletes!
    pub fn restore_from_snapshot(
        &self,
        snap: &crate::v3_store::ImmutableSnapshot,
        node_id: &str,
    ) -> Result<usize> {
        let mut restored = 0usize;
        for (bname, objs) in &snap.objects {
            if self.get_bucket(bname).is_err() {
                let _ = self.create_bucket(bname, ErasureProfile::eleven_nines());
            }
            for orig in objs.values() {
                let mut cloned = orig.clone();
                // Preserve the exact version ID bound into the original AES-256-GCM AAD so
                // restored encrypted objects remain authentic and decryptable even after we
                // assign a fresh restore version_id / revision_id!
                if cloned.encryption_version_id.is_none() {
                    cloned.encryption_version_id = Some(orig.version_id.clone());
                }
                cloned.version_id = format!("restore-{}", &Uuid::new_v4().simple().to_string()[..12]);
                cloned.revision_id = Uuid::new_v4().to_string();
                cloned.is_delete_marker = false;
                cloned.is_latest = true;
                cloned.created_at = Utc::now();
                cloned.hlc = self.tick_hlc(node_id);
                self.put_object_meta(cloned)?;
                restored += 1;
            }
        }
        Ok(restored)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use s3_fly_core::ErasureProfile;

    fn temp_dir(label: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("s3-fly-test-{label}-{}", Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn bucket_versioning_multipart_and_lifecycle_work() {
        let dir = temp_dir("storage");
        let meta = MetadataStore::open(&dir).unwrap();
        meta.create_bucket("alpha-hive", ErasureProfile::eleven_nines())
            .unwrap();
        meta.set_bucket_versioning("alpha-hive", VersioningState::Enabled)
            .unwrap();

        let now = Utc::now();
        let make_obj = |vid: &str, created: DateTime<Utc>| ObjectMetadata {
            bucket: "alpha-hive".into(),
            key: "logs/app.log".into(),
            version_id: vid.into(),
            revision_id: Uuid::new_v4().to_string(),
            encryption_version_id: Some(vid.into()),
            is_delete_marker: false,
            is_latest: true,
            size: 42,
            etag: "abc".into(),
            content_type: "text/plain".into(),
            blake3_root: "root".into(),
            user_metadata: BTreeMap::new(),
            tags: BTreeMap::new(),
            storage_class: "STANDARD".into(),
            encrypted: true,
            sse_nonce: None,
            created_at: created,
            erasure_profile: ErasureProfile::eleven_nines(),
            encoded_payload_len: 42,
            shards: Vec::new(),
            stripes: Vec::new(),
            hlc: HlcTimestamp::default(),
            key_epoch: 0,
            access_count: 0,
            last_accessed: created,
            storage_scope: StorageVisibility::Common,
            uploaded_by_id: String::new(),
            uploaded_by_name: String::new(),
            uploaded_from_device: String::new(),
            vault_owner_id: None,
            encrypted_key_b64: None,
            encrypted_key_nonce: None,
            redundancy_strategy: None,
            object_class: None,
            compression: s3_fly_core::CompressionCodec::None,
            original_uncompressed_size: 42,
            dedup_chunks: Vec::new(),
            manifest_signature_hex: None,
            manifest_signer_pubkey_hex: None,
            write_count: 1,
        };

        meta.put_object_meta(make_obj("v1", now - Duration::days(40)))
            .unwrap();
        meta.put_object_meta(make_obj("v2", now)).unwrap();

        assert_eq!(meta.list_object_versions("alpha-hive", "logs/").unwrap().len(), 2);

        // Apply lifecycle rule expiring noncurrent versions older than 30 days
        meta.set_bucket_lifecycle(
            "alpha-hive",
            vec![LifecycleRule {
                id: "expire-old".into(),
                prefix: "logs/".into(),
                enabled: true,
                expiration_days: None,
                noncurrent_expiration_days: Some(30),
            }],
        )
        .unwrap();
        let reaped = meta.apply_lifecycle_rules(now).unwrap();
        assert_eq!(reaped, 1);
        assert_eq!(meta.list_object_versions("alpha-hive", "logs/").unwrap().len(), 1);

        // Multipart upload assembly
        let up = meta
            .create_multipart_upload("alpha-hive", "big.bin", "application/octet-stream".into(), BTreeMap::new())
            .unwrap();
        let p1 = meta.put_multipart_part(&up.upload_id, 1, b"hello ").unwrap();
        let p2 = meta.put_multipart_part(&up.upload_id, 2, b"swarm!").unwrap();
        let (_, bytes, etag) = meta
            .assemble_multipart_upload(&up.upload_id, &[(1, p1.etag), (2, p2.etag)])
            .unwrap();
        assert_eq!(bytes, b"hello swarm!");
        assert!(etag.ends_with("-2"));

        // Verify redb ACID persistence survives close & reopen!
        drop(meta);
        let reopened = MetadataStore::open(&dir).unwrap();
        assert_eq!(reopened.list_buckets().len(), 1);
        assert_eq!(reopened.list_object_versions("alpha-hive", "logs/").unwrap().len(), 1);

        // Verify Merkle digest delta export sends 0 buckets when identical, and only dirty bucket when changed!
        let d_before = reopened.catalog_digest();
        let empty_delta = reopened.export_delta_for_digests(&d_before.bucket_digests);
        assert!(empty_delta.buckets.is_empty());
        assert!(empty_delta.objects.is_empty());

        reopened
            .create_bucket("beta-hive", ErasureProfile::compact())
            .unwrap();
        let partial_delta = reopened.export_delta_for_digests(&d_before.bucket_digests);
        assert_eq!(partial_delta.buckets.len(), 1);
        assert!(partial_delta.buckets.contains_key("beta-hive"));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn unversioned_overwrite_assigns_distinct_revision_and_converges_across_peers() {
        let dir_a = temp_dir("peer-a");
        let dir_b = temp_dir("peer-b");
        let store_a = MetadataStore::open(&dir_a).unwrap();
        let store_b = MetadataStore::open(&dir_b).unwrap();

        // Default buckets have VersioningState::Disabled and reuse version_id = "null"
        store_a
            .create_bucket("docs", ErasureProfile::compact())
            .unwrap();

        let make_unversioned = |root: &str, size: u64, hlc: HlcTimestamp| ObjectMetadata {
            bucket: "docs".into(),
            key: "report.txt".into(),
            version_id: "null".into(),
            revision_id: String::new(), // put_object_meta assigns distinct internal revision_id
            encryption_version_id: Some("null".into()),
            is_delete_marker: false,
            is_latest: true,
            size,
            etag: format!("\"{root}\""),
            content_type: "text/plain".into(),
            blake3_root: root.into(),
            user_metadata: BTreeMap::new(),
            tags: BTreeMap::new(),
            storage_class: "STANDARD".into(),
            encrypted: true,
            sse_nonce: Some("bm9uY2U=".into()),
            created_at: Utc::now(),
            erasure_profile: ErasureProfile::compact(),
            encoded_payload_len: size as usize,
            shards: Vec::new(),
            stripes: Vec::new(),
            hlc,
            key_epoch: 0,
            access_count: 0,
            last_accessed: Utc::now(),
            storage_scope: StorageVisibility::Common,
            uploaded_by_id: "bee-a".into(),
            uploaded_by_name: "Peer A".into(),
            uploaded_from_device: "Mac".into(),
            vault_owner_id: None,
            encrypted_key_b64: None,
            encrypted_key_nonce: None,
            redundancy_strategy: None,
            object_class: None,
            compression: s3_fly_core::CompressionCodec::None,
            original_uncompressed_size: size,
            dedup_chunks: Vec::new(),
            manifest_signature_hex: None,
            manifest_signer_pubkey_hex: None,
            write_count: 1,
        };

        // Revision 1 on Peer A -> merge to Peer B
        let hlc1 = store_a.tick_hlc("peer-a");
        let rev1 = store_a
            .put_object_meta(make_unversioned("root-v1", 100, hlc1))
            .unwrap();
        assert_eq!(rev1.version_id, "null");
        assert!(!rev1.revision_id.is_empty());

        let merged1 = store_b.merge_snapshot(store_a.export_snapshot()).unwrap();
        assert!(merged1 >= 1);
        let b_v1 = store_b.get_object_meta("docs", "report.txt", None).unwrap();
        assert_eq!(b_v1.blake3_root, "root-v1");
        assert_eq!(b_v1.revision_id, rev1.revision_id);
        let digest_after_v1 = store_b.catalog_digest();

        // Revision 2 (OVERWRITE on same key in unversioned bucket) on Peer A
        let hlc2 = store_a.tick_hlc("peer-a");
        let rev2 = store_a
            .put_object_meta(make_unversioned("root-v2", 222, hlc2))
            .unwrap();
        assert_eq!(rev2.version_id, "null");
        assert_ne!(rev2.revision_id, rev1.revision_id);

        // Merkle delta MUST detect the overwrite on `"null"` and deliver it to Peer B!
        let delta = store_a.export_delta_for_digests(&digest_after_v1.bucket_digests);
        assert!(delta.objects.contains_key("docs"));
        let merged2 = store_b.merge_snapshot(delta).unwrap();
        assert!(merged2 >= 1);

        // Peer B MUST converge to Revision 2 (not keep serving stale Revision 1!)
        let b_v2 = store_b.get_object_meta("docs", "report.txt", None).unwrap();
        assert_eq!(b_v2.version_id, "null");
        assert_eq!(b_v2.revision_id, rev2.revision_id);
        assert_eq!(b_v2.blake3_root, "root-v2");
        assert_eq!(b_v2.size, 222);

        // Merging a stale snapshot containing only Revision 1 must NEVER regress Peer B!
        let mut stale = CatalogSnapshot::default();
        stale
            .objects
            .entry("docs".into())
            .or_default()
            .insert("report.txt".into(), vec![rev1]);
        let regressed = store_b.merge_snapshot(stale).unwrap();
        assert_eq!(regressed, 0);
        let still_v2 = store_b.get_object_meta("docs", "report.txt", None).unwrap();
        assert_eq!(still_v2.revision_id, rev2.revision_id);
        assert_eq!(still_v2.blake3_root, "root-v2");

        let _ = fs::remove_dir_all(&dir_a);
        let _ = fs::remove_dir_all(&dir_b);
    }

    fn make_test_object(
        bucket: &str,
        key: &str,
        version_id: &str,
        root: &str,
        hlc: HlcTimestamp,
        scope: StorageVisibility,
        vault_owner_id: Option<&str>,
    ) -> ObjectMetadata {
        ObjectMetadata {
            bucket: bucket.into(),
            key: key.into(),
            version_id: version_id.into(),
            revision_id: Uuid::new_v4().to_string(),
            encryption_version_id: Some(version_id.into()),
            is_delete_marker: false,
            is_latest: true,
            size: 128,
            etag: format!("\"{root}\""),
            content_type: "text/plain".into(),
            blake3_root: root.into(),
            user_metadata: BTreeMap::new(),
            tags: BTreeMap::new(),
            storage_class: "STANDARD".into(),
            encrypted: true,
            sse_nonce: Some("bm9uY2U=".into()),
            created_at: Utc::now(),
            erasure_profile: ErasureProfile::compact(),
            encoded_payload_len: 128,
            shards: Vec::new(),
            stripes: Vec::new(),
            hlc,
            key_epoch: 0,
            access_count: 0,
            last_accessed: Utc::now(),
            storage_scope: scope,
            uploaded_by_id: "bee-a".into(),
            uploaded_by_name: "Peer A".into(),
            uploaded_from_device: "Mac".into(),
            vault_owner_id: vault_owner_id.map(str::to_string),
            encrypted_key_b64: None,
            encrypted_key_nonce: None,
            redundancy_strategy: None,
            object_class: None,
            compression: s3_fly_core::CompressionCodec::None,
            original_uncompressed_size: 128,
            dedup_chunks: Vec::new(),
            manifest_signature_hex: None,
            manifest_signer_pubkey_hex: None,
            write_count: 1,
        }
    }

    #[test]
    fn versioned_hard_delete_replicates_without_resurrection() {
        let dir_a = temp_dir("vhard-a");
        let dir_b = temp_dir("vhard-b");
        let store_a = MetadataStore::open(&dir_a).unwrap();
        let store_b = MetadataStore::open(&dir_b).unwrap();

        store_a
            .create_bucket("archive", ErasureProfile::compact())
            .unwrap();
        store_a
            .set_bucket_versioning("archive", VersioningState::Enabled)
            .unwrap();

        let h1 = store_a.tick_hlc("peer-a");
        let v1 = store_a
            .put_object_meta(make_test_object(
                "archive",
                "notes.txt",
                "ver-1",
                "root-1",
                h1,
                StorageVisibility::Common,
                None,
            ))
            .unwrap();
        let h2 = store_a.tick_hlc("peer-a");
        let v2 = store_a
            .put_object_meta(make_test_object(
                "archive",
                "notes.txt",
                "ver-2",
                "root-2",
                h2,
                StorageVisibility::Common,
                None,
            ))
            .unwrap();

        store_b.merge_snapshot(store_a.export_snapshot()).unwrap();
        assert_eq!(store_b.list_object_versions("archive", "").unwrap().len(), 2);

        // Peer A hard-deletes ver-2 while Peer B keeps stale copy
        let stale_b = store_b.export_snapshot();
        assert_eq!(
            store_a
                .delete_object_for_node("archive", "notes.txt", Some(&v2.version_id), false, "peer-a")
                .unwrap(),
            (false, Some(v2.version_id.clone()))
        );

        // Merging stale Peer B must NOT resurrect ver-2 on Peer A
        store_a.merge_snapshot(stale_b.clone()).unwrap();
        let vers_a = store_a.list_object_versions("archive", "").unwrap();
        assert_eq!(vers_a.len(), 1);
        assert_eq!(vers_a[0].version_id, v1.version_id);
        assert!(vers_a[0].is_latest);

        // Gossip from Peer A to Peer B deletes ver-2 on Peer B and restores ver-1 as latest
        let digest_b = store_b.catalog_digest();
        let delta = store_a.export_delta_for_digests(&digest_b.bucket_digests);
        assert!(delta.objects.contains_key("archive"));
        store_b.merge_snapshot(delta).unwrap();
        store_b.merge_snapshot(stale_b).unwrap();

        let vers_b = store_b.list_object_versions("archive", "").unwrap();
        assert_eq!(vers_b.len(), 1);
        assert_eq!(vers_b[0].version_id, v1.version_id);
        assert!(vers_b[0].is_latest);
        assert!(matches!(
            store_b.get_object_meta("archive", "notes.txt", Some(&v2.version_id)),
            Err(S3FlyError::NoSuchVersion(_))
        ));
        assert_eq!(
            store_b
                .get_object_meta("archive", "notes.txt", None)
                .unwrap()
                .version_id,
            v1.version_id
        );

        // Deleting remaining ver-1 leaves bucket deletable even with purge tombstones on disk
        store_a
            .delete_object_for_node("archive", "notes.txt", Some(&v1.version_id), false, "peer-a")
            .unwrap();
        assert!(matches!(
            store_a.get_object_meta("archive", "notes.txt", None),
            Err(S3FlyError::NoSuchKey(_))
        ));
        store_a.delete_bucket("archive").unwrap();

        let _ = fs::remove_dir_all(&dir_a);
        let _ = fs::remove_dir_all(&dir_b);
    }

    #[test]
    fn deleting_delete_marker_undeletes_across_peers() {
        let dir_a = temp_dir("dm-undelete-a");
        let dir_b = temp_dir("dm-undelete-b");
        let store_a = MetadataStore::open(&dir_a).unwrap();
        let store_b = MetadataStore::open(&dir_b).unwrap();

        store_a
            .create_bucket("photos", ErasureProfile::compact())
            .unwrap();
        store_a
            .set_bucket_versioning("photos", VersioningState::Enabled)
            .unwrap();

        let h1 = store_a.tick_hlc("peer-a");
        let v1 = store_a
            .put_object_meta(make_test_object(
                "photos",
                "sunset.jpg",
                "img-1",
                "root-img-1",
                h1,
                StorageVisibility::Common,
                None,
            ))
            .unwrap();
        let (is_dm, dm_vid) = store_a
            .delete_object_for_node("photos", "sunset.jpg", None, false, "peer-a")
            .unwrap();
        assert!(is_dm);
        let dm_vid = dm_vid.unwrap();

        store_b.merge_snapshot(store_a.export_snapshot()).unwrap();
        assert!(matches!(
            store_b.get_object_meta("photos", "sunset.jpg", None),
            Err(S3FlyError::NoSuchKey(_))
        ));

        // Peer A deletes the DeleteMarker by versionId -> restores img-1 on both peers
        let stale_b = store_b.export_snapshot();
        store_a
            .delete_object_for_node("photos", "sunset.jpg", Some(&dm_vid), false, "peer-a")
            .unwrap();
        let delta = store_a.export_delta_for_digests(&store_b.catalog_digest().bucket_digests);
        store_b.merge_snapshot(delta).unwrap();
        store_b.merge_snapshot(stale_b).unwrap();

        assert_eq!(
            store_a
                .get_object_meta("photos", "sunset.jpg", None)
                .unwrap()
                .version_id,
            v1.version_id
        );
        assert_eq!(
            store_b
                .get_object_meta("photos", "sunset.jpg", None)
                .unwrap()
                .version_id,
            v1.version_id
        );

        let _ = fs::remove_dir_all(&dir_a);
        let _ = fs::remove_dir_all(&dir_b);
    }

    #[test]
    fn versioned_delete_preserves_private_and_local_scope() {
        let dir = temp_dir("scope-dm");
        let store = MetadataStore::open(&dir).unwrap();
        store
            .create_bucket("vaulted", ErasureProfile::compact())
            .unwrap();
        store
            .set_bucket_versioning("vaulted", VersioningState::Enabled)
            .unwrap();

        let h1 = store.tick_hlc("peer-a");
        store
            .put_object_meta(make_test_object(
                "vaulted",
                "secret.txt",
                "priv-1",
                "root-priv",
                h1,
                StorageVisibility::PrivateVault,
                Some("vault-owner-alice"),
            ))
            .unwrap();
        let h2 = store.tick_hlc("peer-a");
        store
            .put_object_meta(make_test_object(
                "vaulted",
                "local.txt",
                "loc-1",
                "root-loc",
                h2,
                StorageVisibility::LocalOnly,
                None,
            ))
            .unwrap();

        store
            .delete_object_for_node("vaulted", "secret.txt", None, false, "peer-a")
            .unwrap();
        store
            .delete_object_for_node("vaulted", "local.txt", None, false, "peer-a")
            .unwrap();

        let versions = store.list_object_versions("vaulted", "").unwrap();
        let priv_dm = versions
            .iter()
            .find(|v| v.key == "secret.txt" && v.is_delete_marker)
            .unwrap();
        assert_eq!(priv_dm.storage_scope, StorageVisibility::PrivateVault);
        assert_eq!(priv_dm.vault_owner_id.as_deref(), Some("vault-owner-alice"));

        let local_dm = versions
            .iter()
            .find(|v| v.key == "local.txt" && v.is_delete_marker)
            .unwrap();
        assert_eq!(local_dm.storage_scope, StorageVisibility::LocalOnly);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn delete_under_backwards_clock_skew_still_wins() {
        let dir_a = temp_dir("skew-a");
        let dir_b = temp_dir("skew-b");
        let store_a = MetadataStore::open(&dir_a).unwrap();
        let store_b = MetadataStore::open(&dir_b).unwrap();

        store_a
            .create_bucket("skewed", ErasureProfile::compact())
            .unwrap();
        let future_hlc = HlcTimestamp {
            physical_ms: Utc::now().timestamp_millis().max(0) as u64 + 300_000,
            logical: 5,
            node_id: "peer-b-skewed".into(),
        };
        let obj = make_test_object(
            "skewed",
            "doc.bin",
            "null",
            "root-skew",
            future_hlc.clone(),
            StorageVisibility::Common,
            None,
        );
        store_b
            .create_bucket("skewed", ErasureProfile::compact())
            .unwrap();
        store_b.put_object_meta(obj).unwrap();
        store_a.merge_snapshot(store_b.export_snapshot()).unwrap();

        // Even though Peer B's clock is +5 min ahead, Peer A's delete must observe & beat future_hlc
        let stale_b = store_b.export_snapshot();
        store_a
            .delete_object_for_node("skewed", "doc.bin", None, false, "peer-a")
            .unwrap();
        assert!(store_a.current_hlc() > future_hlc);

        store_a.merge_snapshot(stale_b).unwrap();
        assert!(matches!(
            store_a.get_object_meta("skewed", "doc.bin", None),
            Err(S3FlyError::NoSuchKey(_))
        ));
        store_b.merge_snapshot(store_a.export_snapshot()).unwrap();
        assert!(matches!(
            store_b.get_object_meta("skewed", "doc.bin", None),
            Err(S3FlyError::NoSuchKey(_))
        ));

        let _ = fs::remove_dir_all(&dir_a);
        let _ = fs::remove_dir_all(&dir_b);
    }
}
