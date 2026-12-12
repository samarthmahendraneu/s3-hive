use crate::organism::HiveOrganism;
use bytes::Bytes;
use chrono::{DateTime, Utc};
use parking_lot::RwLock;
use s3_fly_core::crypto::blake3_hex;
use s3_fly_core::{Result, S3FlyError, StorageVisibility};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use uuid::Uuid;

static CONFLICT_SEQ: AtomicU64 = AtomicU64::new(1);

fn expand_user_path(path: PathBuf) -> PathBuf {
    let raw = path.to_string_lossy();
    let home = std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from);
    if let Some(h) = home {
        if raw == "~" {
            return h;
        }
        if let Some(rest) = raw.strip_prefix("~/").or_else(|| raw.strip_prefix("~\\")) {
            return h.join(rest);
        }
    }
    path
}

fn default_true() -> bool {
    true
}

/// Persistent mapping between a local Finder/OS folder and an S3-Hive space + privacy lane.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FolderSyncRule {
    pub id: String,
    pub local_path: PathBuf,
    pub bucket: String,
    #[serde(default)]
    pub prefix: String,
    #[serde(default)]
    pub scope: StorageVisibility,
    #[serde(default = "default_true")]
    pub enabled: bool,
    pub created_at: DateTime<Utc>,
    pub last_synced_at: Option<DateTime<Utc>>,
    #[serde(default)]
    pub last_uploaded: usize,
    #[serde(default)]
    pub last_downloaded: usize,
    #[serde(default)]
    pub last_deleted: usize,
    #[serde(default)]
    pub last_conflicts: usize,
}

/// Last known synchronized state of one relative file path for 3-way conflict-safe merge.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct SyncedFileRecord {
    local_blake3: String,
    remote_blake3_root: String,
    remote_version_id: String,
    #[serde(default)]
    remote_revision_id: String,
    size: u64,
    synced_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct SyncPersistedState {
    rules: BTreeMap<String, FolderSyncRule>,
    /// rule_id -> rel_path -> last known synced record
    ledger: BTreeMap<String, BTreeMap<String, SyncedFileRecord>>,
}

/// Summary report returned after executing a bidirectional folder sync pass.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FolderSyncReport {
    pub rule_id: String,
    pub local_path: String,
    pub bucket: String,
    pub scope: StorageVisibility,
    pub uploaded: usize,
    pub downloaded: usize,
    pub deleted_remote: usize,
    pub deleted_local: usize,
    pub conflicts_preserved: usize,
    pub unchanged: usize,
}

/// Crash-safe bidirectional local folder sync engine (Dropbox/Syncthing-style 3-way reconciliation)
/// keeping local OS folders synchronized with S3-Hive erasure-coded spaces automatically.
pub struct FolderSyncManager {
    root: PathBuf,
    state_path: PathBuf,
    state: RwLock<SyncPersistedState>,
}

impl FolderSyncManager {
    pub fn open(root: impl AsRef<Path>) -> Result<Self> {
        let root = root.as_ref().to_path_buf();
        fs::create_dir_all(&root)?;
        let state_path = root.join("folder_sync.json");
        let state = if state_path.exists() {
            let raw = fs::read_to_string(&state_path)?;
            serde_json::from_str(&raw).unwrap_or_default()
        } else {
            SyncPersistedState::default()
        };
        Ok(Self {
            root,
            state_path,
            state: RwLock::new(state),
        })
    }

    fn persist_locked(&self, st: &SyncPersistedState) -> Result<()> {
        let json =
            serde_json::to_vec_pretty(st).map_err(|e| S3FlyError::Serialization(e.to_string()))?;
        let tmp = self
            .root
            .join(format!("folder_sync.{}.tmp", Uuid::new_v4()));
        {
            let mut f = File::create(&tmp)?;
            f.write_all(&json)?;
            f.sync_all()?;
        }
        fs::rename(&tmp, &self.state_path)?;
        Ok(())
    }

    pub fn list_rules(&self) -> Vec<FolderSyncRule> {
        self.state.read().rules.values().cloned().collect()
    }

    pub fn add_rule(
        &self,
        local_path: PathBuf,
        bucket: String,
        prefix: String,
        scope: StorageVisibility,
    ) -> Result<FolderSyncRule> {
        let local_path = expand_user_path(local_path);
        fs::create_dir_all(&local_path)?;
        let clean_prefix = prefix.trim().trim_matches('/').to_string();
        let id = format!("sync-{}", &Uuid::new_v4().to_string()[..8]);
        let rule = FolderSyncRule {
            id: id.clone(),
            local_path,
            bucket,
            prefix: clean_prefix,
            scope,
            enabled: true,
            created_at: Utc::now(),
            last_synced_at: None,
            last_uploaded: 0,
            last_downloaded: 0,
            last_deleted: 0,
            last_conflicts: 0,
        };
        let mut guard = self.state.write();
        guard.rules.insert(id.clone(), rule.clone());
        guard.ledger.entry(id).or_default();
        self.persist_locked(&guard)?;
        Ok(rule)
    }

    pub fn set_enabled(&self, rule_id: &str, enabled: bool) -> Result<FolderSyncRule> {
        let mut guard = self.state.write();
        let rule = guard
            .rules
            .get_mut(rule_id)
            .ok_or_else(|| S3FlyError::NoSuchKey(format!("sync rule '{rule_id}' not found")))?;
        rule.enabled = enabled;
        let out = rule.clone();
        self.persist_locked(&guard)?;
        Ok(out)
    }

    pub fn remove_rule(&self, rule_id: &str) -> Result<()> {
        let mut guard = self.state.write();
        guard
            .rules
            .remove(rule_id)
            .ok_or_else(|| S3FlyError::NoSuchKey(format!("sync rule '{rule_id}' not found")))?;
        guard.ledger.remove(rule_id);
        self.persist_locked(&guard)
    }

    /// Execute one full 3-way bidirectional sync pass for `rule_id`:
    /// - Uploads new/modified local files to S3-Hive (encrypted & RS erasure-coded!)
    /// - Pulls new/modified remote files from S3-Hive atomically into the local OS folder
    /// - Propagates clean deletions when only one side deleted since last sync
    /// - Preserves BOTH versions on true offline conflicts (`<name>.sync-conflict-<node>.<ext>`)
    pub async fn sync_rule_once(
        &self,
        hive: &Arc<HiveOrganism>,
        rule_id: &str,
    ) -> Result<FolderSyncReport> {
        let (rule, prev_ledger) = {
            let guard = self.state.read();
            let rule = guard
                .rules
                .get(rule_id)
                .cloned()
                .ok_or_else(|| S3FlyError::NoSuchKey(format!("sync rule '{rule_id}' not found")))?;
            let ledger = guard.ledger.get(rule_id).cloned().unwrap_or_default();
            (rule, ledger)
        };

        fs::create_dir_all(&rule.local_path)?;
        // Ensure target bucket exists
        if hive.get_bucket(&rule.bucket).is_err() {
            let _ = hive.create_bucket_with_visibility(&rule.bucket, rule.scope, None);
        }

        // 1. Scan local filesystem (content-hashed via BLAKE3)
        let local_root = rule.local_path.clone();
        let local_files: BTreeMap<String, (String, u64)> =
            tokio::task::spawn_blocking(move || scan_local_dir(&local_root))
                .await
                .map_err(|e| S3FlyError::Internal(format!("local folder scan failed: {e}")))??;

        // 2. Snapshot ALL remote objects visible to local owner in this bucket + scope + prefix.
        // Paginate completely across all ListObjectsV2 pages and require a complete listing before
        // applying any local deletions so buckets with > 1,000 entries can never lose local files.
        let viewer = hive.local_viewer();
        let prefix_slash = if rule.prefix.is_empty() {
            String::new()
        } else {
            format!("{}/", rule.prefix)
        };
        let mut remote_files: BTreeMap<String, (String, String, String, String, u64)> =
            BTreeMap::new();
        // rel_path -> (storage_key, blake3_root, version_id, revision_id, size)
        let mut continuation_token: Option<String> = None;
        let remote_listing_complete: bool;
        loop {
            let list = hive.list_objects_v2(
                &rule.bucket,
                "",
                None,
                1000,
                continuation_token.as_deref(),
            )?;
            for obj in list.contents {
                if obj.is_delete_marker || obj.key.ends_with(".s3fly_folder") {
                    continue;
                }
                if obj.storage_scope != rule.scope || !viewer.can_view_object(&obj) {
                    continue;
                }
                let readable = hive.resolve_readable_key(&rule.bucket, &obj);
                if !prefix_slash.is_empty() && !readable.starts_with(&prefix_slash) {
                    continue;
                }
                let rel = readable
                    .strip_prefix(&prefix_slash)
                    .unwrap_or(&readable)
                    .trim_start_matches('/')
                    .to_string();
                if rel.is_empty() || should_ignore_rel_path(&rel) {
                    continue;
                }
                remote_files.insert(
                    rel,
                    (
                        obj.key.clone(),
                        obj.blake3_root.clone(),
                        obj.version_id.clone(),
                        obj.effective_revision_id(),
                        obj.size,
                    ),
                );
            }
            if !list.is_truncated {
                remote_listing_complete = true;
                break;
            }
            let Some(next) = list.next_continuation_token else {
                return Err(S3FlyError::Internal(format!(
                    "remote bucket '{}' listing truncated without continuation token; aborting sync",
                    rule.bucket
                )));
            };
            if continuation_token.as_deref() == Some(next.as_str()) {
                return Err(S3FlyError::Internal(format!(
                    "remote bucket '{}' listing continuation token did not advance; aborting sync",
                    rule.bucket
                )));
            }
            continuation_token = Some(next);
        }

        // 3. Union of all relative paths across local, remote, and previous ledger
        let mut all_paths: BTreeSet<String> = BTreeSet::new();
        all_paths.extend(local_files.keys().cloned());
        all_paths.extend(remote_files.keys().cloned());
        all_paths.extend(prev_ledger.keys().cloned());

        let mut next_ledger = prev_ledger.clone();
        let mut report = FolderSyncReport {
            rule_id: rule.id.clone(),
            local_path: rule.local_path.to_string_lossy().to_string(),
            bucket: rule.bucket.clone(),
            scope: rule.scope,
            uploaded: 0,
            downloaded: 0,
            deleted_remote: 0,
            deleted_local: 0,
            conflicts_preserved: 0,
            unchanged: 0,
        };

        for rel in all_paths {
            let local_opt = local_files.get(&rel);
            let remote_opt = remote_files.get(&rel);
            let prev_opt = prev_ledger.get(&rel);
            let full_remote_key = if prefix_slash.is_empty() {
                rel.clone()
            } else {
                format!("{prefix_slash}{rel}")
            };
            let abs_local = rule.local_path.join(&rel);

            match (local_opt, remote_opt, prev_opt) {
                // Case A: Local exists, remote missing, not previously synced -> NEW LOCAL FILE -> Upload!
                (Some((l_hash, l_size)), None, None) => {
                    if let Ok(bytes) = fs::read(&abs_local) {
                        let ct = guess_content_type(&rel);
                        if let Ok(saved) = hive
                            .put_object_scoped(
                                &rule.bucket,
                                &full_remote_key,
                                Bytes::from(bytes),
                                ct,
                                BTreeMap::new(),
                                None,
                                Some(rule.scope),
                                Some(&viewer),
                            )
                            .await
                        {
                            let saved_rev = saved.effective_revision_id();
                            next_ledger.insert(
                                rel,
                                SyncedFileRecord {
                                    local_blake3: l_hash.clone(),
                                    remote_blake3_root: saved.blake3_root,
                                    remote_version_id: saved.version_id,
                                    remote_revision_id: saved_rev,
                                    size: *l_size,
                                    synced_at: Utc::now(),
                                },
                            );
                            report.uploaded += 1;
                        }
                    }
                }

                // Case B: Remote exists, local missing, not previously synced -> NEW REMOTE FILE -> Download!
                (None, Some((r_key, r_root, r_ver, r_rev, _)), None) => {
                    if let Ok((_, data)) = hive
                        .get_object_for_viewer(&rule.bucket, r_key, None, &viewer)
                        .await
                    {
                        if write_file_atomic(&abs_local, &data).is_ok() {
                            next_ledger.insert(
                                rel,
                                SyncedFileRecord {
                                    local_blake3: blake3_hex(&data),
                                    remote_blake3_root: r_root.clone(),
                                    remote_version_id: r_ver.clone(),
                                    remote_revision_id: r_rev.clone(),
                                    size: data.len() as u64,
                                    synced_at: Utc::now(),
                                },
                            );
                            report.downloaded += 1;
                        }
                    }
                }

                // Case C: Local deleted (was in ledger), remote still exists
                (None, Some((r_key, r_root, r_ver, r_rev, _)), Some(prev)) => {
                    let remote_changed = r_root != &prev.remote_blake3_root
                        || r_ver != &prev.remote_version_id
                        || (!prev.remote_revision_id.is_empty() && r_rev != &prev.remote_revision_id);
                    if remote_changed {
                        // Remote was modified after our last sync — pull remote instead of deleting new data!
                        if let Ok((_, data)) = hive
                            .get_object_for_viewer(&rule.bucket, r_key, None, &viewer)
                            .await
                        {
                            if write_file_atomic(&abs_local, &data).is_ok() {
                                next_ledger.insert(
                                    rel,
                                    SyncedFileRecord {
                                        local_blake3: blake3_hex(&data),
                                        remote_blake3_root: r_root.clone(),
                                        remote_version_id: r_ver.clone(),
                                        remote_revision_id: r_rev.clone(),
                                        size: data.len() as u64,
                                        synced_at: Utc::now(),
                                    },
                                );
                                report.downloaded += 1;
                            }
                        }
                    } else {
                        // Clean local delete -> propagate to Hive (only drop from ledger once delete succeeds)
                        if hive
                            .delete_object(&rule.bucket, r_key, None, "folder-sync")
                            .is_ok()
                        {
                            next_ledger.remove(&rel);
                            report.deleted_remote += 1;
                        }
                    }
                }

                // Case D: Remote deleted (was in ledger), local still exists
                (Some((l_hash, l_size)), None, Some(prev)) => {
                    if !remote_listing_complete {
                        // Never treat an incomplete remote listing as deletions.
                        continue;
                    }
                    if l_hash != &prev.local_blake3 {
                        // Local was edited after remote delete -> preserve local by re-uploading!
                        if let Ok(bytes) = fs::read(&abs_local) {
                            let ct = guess_content_type(&rel);
                            if let Ok(saved) = hive
                                .put_object_scoped(
                                    &rule.bucket,
                                    &full_remote_key,
                                    Bytes::from(bytes),
                                    ct,
                                    BTreeMap::new(),
                                    None,
                                    Some(rule.scope),
                                    Some(&viewer),
                                )
                                .await
                            {
                                let saved_rev = saved.effective_revision_id();
                                next_ledger.insert(
                                    rel,
                                    SyncedFileRecord {
                                        local_blake3: l_hash.clone(),
                                        remote_blake3_root: saved.blake3_root,
                                        remote_version_id: saved.version_id,
                                        remote_revision_id: saved_rev,
                                        size: *l_size,
                                        synced_at: Utc::now(),
                                    },
                                );
                                report.uploaded += 1;
                            }
                        }
                    } else if fs::remove_file(&abs_local).is_ok() {
                        // Clean remote delete -> delete local copy
                        next_ledger.remove(&rel);
                        report.deleted_local += 1;
                    }
                }

                // Case E: Both exist on disk and in Hive
                (Some((l_hash, l_size)), Some((r_key, r_root, r_ver, r_rev, _)), prev_opt) => {
                    match prev_opt {
                        Some(prev) => {
                            let local_changed = l_hash != &prev.local_blake3;
                            let remote_changed = r_root != &prev.remote_blake3_root
                                || r_ver != &prev.remote_version_id
                                || (!prev.remote_revision_id.is_empty()
                                    && r_rev != &prev.remote_revision_id);
                            match (local_changed, remote_changed) {
                                (false, false) => {
                                    report.unchanged += 1;
                                }
                                (true, false) => {
                                    // Local edited -> push to Hive
                                    if let Ok(bytes) = fs::read(&abs_local) {
                                        let ct = guess_content_type(&rel);
                                        if let Ok(saved) = hive
                                            .put_object_scoped(
                                                &rule.bucket,
                                                &full_remote_key,
                                                Bytes::from(bytes),
                                                ct,
                                                BTreeMap::new(),
                                                None,
                                                Some(rule.scope),
                                                Some(&viewer),
                                            )
                                            .await
                                        {
                                            let saved_rev = saved.effective_revision_id();
                                            next_ledger.insert(
                                                rel,
                                                SyncedFileRecord {
                                                    local_blake3: l_hash.clone(),
                                                    remote_blake3_root: saved.blake3_root,
                                                    remote_version_id: saved.version_id,
                                                    remote_revision_id: saved_rev,
                                                    size: *l_size,
                                                    synced_at: Utc::now(),
                                                },
                                            );
                                            report.uploaded += 1;
                                        }
                                    }
                                }
                                (false, true) => {
                                    // Remote updated -> pull to disk
                                    if let Ok((_, data)) = hive
                                        .get_object_for_viewer(&rule.bucket, r_key, None, &viewer)
                                        .await
                                    {
                                        if write_file_atomic(&abs_local, &data).is_ok() {
                                            next_ledger.insert(
                                                rel,
                                                SyncedFileRecord {
                                                    local_blake3: blake3_hex(&data),
                                                    remote_blake3_root: r_root.clone(),
                                                    remote_version_id: r_ver.clone(),
                                                    remote_revision_id: r_rev.clone(),
                                                    size: data.len() as u64,
                                                    synced_at: Utc::now(),
                                                },
                                            );
                                            report.downloaded += 1;
                                        }
                                    }
                                }
                                (true, true) => {
                                    // TRUE CONFLICT: BOTH sides edited offline!
                                    // Check if contents actually ended up identical first
                                    if let Ok((_, remote_bytes)) = hive
                                        .get_object_for_viewer(&rule.bucket, r_key, None, &viewer)
                                        .await
                                    {
                                        let remote_plain_hash = blake3_hex(&remote_bytes);
                                        if &remote_plain_hash == l_hash {
                                            next_ledger.insert(
                                                rel,
                                                SyncedFileRecord {
                                                    local_blake3: l_hash.clone(),
                                                    remote_blake3_root: r_root.clone(),
                                                    remote_version_id: r_ver.clone(),
                                                    remote_revision_id: r_rev.clone(),
                                                    size: *l_size,
                                                    synced_at: Utc::now(),
                                                },
                                            );
                                            report.unchanged += 1;
                                        } else {
                                            // Preserve local edit in `<stem>.sync-conflict-<node>.<ext>`
                                            // FIRST; if saving the conflict copy fails, preserve the original
                                            // local file untouched instead of overwriting it!
                                            let conflict_path = make_conflict_path(
                                                &abs_local,
                                                &hive.local_node_id,
                                            );
                                            if preserve_conflict_copy(&abs_local, &conflict_path)
                                                .is_ok()
                                                && write_file_atomic(&abs_local, &remote_bytes)
                                                    .is_ok()
                                            {
                                                next_ledger.insert(
                                                    rel,
                                                    SyncedFileRecord {
                                                        local_blake3: remote_plain_hash,
                                                        remote_blake3_root: r_root.clone(),
                                                        remote_version_id: r_ver.clone(),
                                                        remote_revision_id: r_rev.clone(),
                                                        size: remote_bytes.len() as u64,
                                                        synced_at: Utc::now(),
                                                    },
                                                );
                                                report.conflicts_preserved += 1;
                                            }
                                        }
                                    }
                                }
                            }
                        }
                        None => {
                            // First-time join where both sides already have a file at this path
                            if let Ok((_, remote_bytes)) = hive
                                .get_object_for_viewer(&rule.bucket, r_key, None, &viewer)
                                .await
                            {
                                let remote_plain_hash = blake3_hex(&remote_bytes);
                                if &remote_plain_hash == l_hash {
                                    next_ledger.insert(
                                        rel,
                                        SyncedFileRecord {
                                            local_blake3: l_hash.clone(),
                                            remote_blake3_root: r_root.clone(),
                                            remote_version_id: r_ver.clone(),
                                            remote_revision_id: r_rev.clone(),
                                            size: *l_size,
                                            synced_at: Utc::now(),
                                        },
                                    );
                                    report.unchanged += 1;
                                } else {
                                    let conflict_path =
                                        make_conflict_path(&abs_local, &hive.local_node_id);
                                    if preserve_conflict_copy(&abs_local, &conflict_path).is_ok()
                                        && write_file_atomic(&abs_local, &remote_bytes).is_ok()
                                    {
                                        next_ledger.insert(
                                            rel,
                                            SyncedFileRecord {
                                                local_blake3: remote_plain_hash,
                                                remote_blake3_root: r_root.clone(),
                                                remote_version_id: r_ver.clone(),
                                                remote_revision_id: r_rev.clone(),
                                                size: remote_bytes.len() as u64,
                                                synced_at: Utc::now(),
                                            },
                                        );
                                        report.conflicts_preserved += 1;
                                    }
                                }
                            }
                        }
                    }
                }

                // Case F: Missing on both sides -> clean stale ledger entry
                (None, None, Some(_)) => {
                    next_ledger.remove(&rel);
                }
                (None, None, None) => {}
            }
        }

        // Persist updated ledger & rule stats
        {
            let mut guard = self.state.write();
            guard.ledger.insert(rule_id.to_string(), next_ledger);
            if let Some(r) = guard.rules.get_mut(rule_id) {
                r.last_synced_at = Some(Utc::now());
                r.last_uploaded = report.uploaded;
                r.last_downloaded = report.downloaded;
                r.last_deleted = report.deleted_local + report.deleted_remote;
                r.last_conflicts = report.conflicts_preserved;
            }
            self.persist_locked(&guard)?;
        }

        Ok(report)
    }

    pub async fn sync_all_enabled(&self, hive: &Arc<HiveOrganism>) -> Vec<FolderSyncReport> {
        let enabled_ids: Vec<String> = self
            .state
            .read()
            .rules
            .values()
            .filter(|r| r.enabled)
            .map(|r| r.id.clone())
            .collect();
        let mut out = Vec::new();
        for id in enabled_ids {
            if let Ok(rep) = self.sync_rule_once(hive, &id).await {
                out.push(rep);
            }
        }
        out
    }
}

fn should_ignore_rel_path(rel: &str) -> bool {
    for seg in rel.split('/') {
        if seg.is_empty()
            || seg == ".DS_Store"
            || seg == ".git"
            || seg == "Thumbs.db"
            || seg.starts_with("._")
            || seg.ends_with(".tmp")
            || seg.ends_with(".part")
            || seg.contains(".s3hive-tmp")
        {
            return true;
        }
    }
    false
}

fn scan_local_dir(root: &Path) -> Result<BTreeMap<String, (String, u64)>> {
    let mut out = BTreeMap::new();
    scan_recursive(root, root, &mut out)?;
    Ok(out)
}

fn scan_recursive(
    root: &Path,
    dir: &Path,
    out: &mut BTreeMap<String, (String, u64)>,
) -> Result<()> {
    if !dir.exists() {
        return Ok(());
    }
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        let ft = entry.file_type()?;
        if ft.is_symlink() {
            continue;
        }
        let Ok(rel_path) = path.strip_prefix(root) else {
            continue;
        };
        let rel_str = rel_path.to_string_lossy().replace('\\', "/");
        if should_ignore_rel_path(&rel_str) {
            continue;
        }
        if ft.is_dir() {
            scan_recursive(root, &path, out)?;
        } else if ft.is_file() {
            if let Ok(bytes) = fs::read(&path) {
                let sz = bytes.len() as u64;
                let hash = blake3_hex(&bytes);
                out.insert(rel_str, (hash, sz));
            }
        }
    }
    Ok(())
}

fn write_file_atomic(target: &Path, data: &[u8]) -> Result<()> {
    if let Some(parent) = target.parent() {
        fs::create_dir_all(parent)?;
    }
    let tmp = target.with_extension(format!("s3hive-tmp-{}", &Uuid::new_v4().to_string()[..6]));
    let write_res = (|| -> std::io::Result<()> {
        let mut f = File::create(&tmp)?;
        f.write_all(data)?;
        f.sync_all()?;
        Ok(())
    })();
    if let Err(e) = write_res {
        let _ = fs::remove_file(&tmp);
        return Err(e.into());
    }
    if let Err(e) = fs::rename(&tmp, target) {
        let _ = fs::remove_file(&tmp);
        return Err(e.into());
    }
    Ok(())
}

/// Atomically save the local file's bytes to `conflict_path` before overwriting `orig`.
/// Refuses to clobber a directory or read-only conflict destination and propagates any error
/// so the caller preserves `orig` untouched whenever saving the conflict copy fails.
fn preserve_conflict_copy(orig: &Path, conflict_path: &Path) -> Result<()> {
    if let Ok(meta) = fs::metadata(conflict_path) {
        if meta.is_dir() || meta.permissions().readonly() {
            return Err(S3FlyError::Io(std::io::Error::new(
                std::io::ErrorKind::PermissionDenied,
                format!(
                    "cannot preserve conflict copy at '{}': target is a directory or read-only",
                    conflict_path.display()
                ),
            )));
        }
    }
    let orig_bytes = fs::read(orig)?;
    write_file_atomic(conflict_path, &orig_bytes)
}

pub(crate) fn make_conflict_path(orig: &Path, node_id: &str) -> PathBuf {
    let tag = s3_fly_core::slugify_bucket(node_id);
    let stem = orig
        .file_stem()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| "file".to_string());
    let ext = orig.extension().map(|e| e.to_string_lossy().to_string());
    let format_name = |suffix: &str| match ext.as_deref() {
        Some(e) if !e.is_empty() => format!("{stem}.sync-conflict-{tag}{suffix}.{e}"),
        _ => format!("{stem}.sync-conflict-{tag}{suffix}"),
    };
    let base = orig.with_file_name(format_name(""));
    match fs::metadata(&base) {
        Err(_) => return base,
        Ok(meta) if meta.is_dir() || meta.permissions().readonly() => return base,
        Ok(_) => {}
    }
    let ts = Utc::now().format("%Y%m%dT%H%M%SZ");
    loop {
        let seq = CONFLICT_SEQ.fetch_add(1, Ordering::Relaxed);
        let cand = orig.with_file_name(format_name(&format!("-{ts}-{seq}")));
        if !cand.exists() {
            return cand;
        }
    }
}

fn guess_content_type(path: &str) -> String {
    let lower = path.to_ascii_lowercase();
    if lower.ends_with(".png") {
        "image/png"
    } else if lower.ends_with(".jpg") || lower.ends_with(".jpeg") {
        "image/jpeg"
    } else if lower.ends_with(".webp") {
        "image/webp"
    } else if lower.ends_with(".mp4") || lower.ends_with(".mov") {
        "video/mp4"
    } else if lower.ends_with(".pdf") {
        "application/pdf"
    } else if lower.ends_with(".json") {
        "application/json"
    } else if lower.ends_with(".md") || lower.ends_with(".txt") || lower.ends_with(".rs") {
        "text/plain"
    } else {
        "application/octet-stream"
    }
    .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn only_rule(manager: &FolderSyncManager) -> FolderSyncRule {
        let rules = manager.list_rules();
        assert_eq!(rules.len(), 1, "expected exactly one sync rule");
        rules.into_iter().next().unwrap()
    }

    #[test]
    fn expands_tilde_paths_and_creates_unique_conflict_names() {
        let home = std::env::var("HOME")
            .or_else(|_| std::env::var("USERPROFILE"))
            .unwrap();
        assert_eq!(
            expand_user_path(PathBuf::from("~/Documents/Hive")),
            PathBuf::from(&home).join("Documents/Hive")
        );
        assert_eq!(
            expand_user_path(PathBuf::from("~")),
            PathBuf::from(&home)
        );

        let dir = std::env::temp_dir().join(format!("s3hive-conflict-{}", Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();
        let orig = dir.join("notes.md");
        let c1 = make_conflict_path(&orig, "mac-01");
        assert_eq!(c1, dir.join("notes.sync-conflict-mac-01.md"));
        fs::write(&c1, b"first conflict").unwrap();
        let c2 = make_conflict_path(&orig, "mac-01");
        assert_ne!(c1, c2);
        assert!(c2.to_string_lossy().contains("notes.sync-conflict-mac-01-"));
        assert!(c2.to_string_lossy().ends_with(".md"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn paused_rule_stays_paused_after_reopen_and_reenable_persists() {
        let base =
            std::env::temp_dir().join(format!("s3-fly-folder-sync-paused-{}", Uuid::new_v4()));
        let state_root = base.join("state");
        let local_folder = base.join("local-folder");
        fs::create_dir_all(&local_folder).unwrap();
        fs::write(local_folder.join("notes.txt"), b"paused rule fixture").unwrap();

        let manager = FolderSyncManager::open(&state_root).unwrap();
        let rule = manager
            .add_rule(
                local_folder.clone(),
                "family-drive".to_string(),
                "docs".to_string(),
                StorageVisibility::Common,
            )
            .unwrap();
        assert!(rule.enabled, "new rules start enabled");

        let paused = manager.set_enabled(&rule.id, false).unwrap();
        assert!(!paused.enabled);
        drop(manager);

        // Reopen (restart): the paused rule is loaded back with its
        // configured identity and remains disabled.
        let reopened = FolderSyncManager::open(&state_root).unwrap();
        let rule = only_rule(&reopened);
        assert_eq!(rule.id, paused.id);
        assert_eq!(rule.local_path, local_folder);
        assert_eq!(rule.bucket, "family-drive");
        assert_eq!(rule.prefix, "docs");
        assert!(!rule.enabled, "paused rule must stay paused after reopen");

        // Re-enabling persists as well.
        let enabled = reopened.set_enabled(&rule.id, true).unwrap();
        assert!(enabled.enabled);
        drop(reopened);

        let reopened = FolderSyncManager::open(&state_root).unwrap();
        let rule = only_rule(&reopened);
        assert_eq!(rule.local_path, local_folder);
        assert_eq!(rule.bucket, "family-drive");
        assert_eq!(rule.prefix, "docs");
        assert!(
            rule.enabled,
            "re-enabled rule must stay enabled after reopen"
        );

        let _ = fs::remove_dir_all(&base);
    }
}
