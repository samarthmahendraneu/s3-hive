use s3_fly_core::crypto::blake3_hex;
use s3_fly_core::{Result, S3FlyError};
use std::collections::HashSet;
use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, SystemTime};
use uuid::Uuid;

/// Content-addressed, crash-safe atomic shard store for a single node/disk with
/// hard per-node storage quota enforcement and reference-counted orphan shard garbage collection.
/// Writes always go through `temp -> fsync -> atomic rename` so torn writes cannot corrupt shards.
#[derive(Debug, Clone)]
pub struct DiskShardStore {
    root: PathBuf,
    quota_bytes: Arc<AtomicU64>,
    cached_bytes: Arc<AtomicU64>,
    cached_shards: Arc<AtomicUsize>,
}

#[derive(Debug, Clone, Default)]
pub struct ShardStoreStats {
    pub shard_count: usize,
    pub total_bytes: u64,
}

impl DiskShardStore {
    pub fn open(root: impl AsRef<Path>) -> Result<Self> {
        let root = root.as_ref().to_path_buf();
        fs::create_dir_all(root.join("shards"))?;
        fs::create_dir_all(root.join("tmp"))?;
        let store = Self {
            root,
            quota_bytes: Arc::new(AtomicU64::new(0)),
            cached_bytes: Arc::new(AtomicU64::new(0)),
            cached_shards: Arc::new(AtomicUsize::new(0)),
        };
        if let Ok(stats) = store.scan_disk_stats() {
            store.cached_bytes.store(stats.total_bytes, Ordering::Relaxed);
            store.cached_shards.store(stats.shard_count, Ordering::Relaxed);
        }
        Ok(store)
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Set hard disk quota in bytes (`0` = unlimited). Writes exceeding this quota return HTTP 507.
    pub fn set_quota_bytes(&self, quota_bytes: u64) {
        self.quota_bytes.store(quota_bytes, Ordering::Relaxed);
    }

    pub fn quota_bytes(&self) -> u64 {
        self.quota_bytes.load(Ordering::Relaxed)
    }

    fn shard_path(&self, hash: &str) -> Result<PathBuf> {
        if hash.len() < 8 || !hash.chars().all(|c| c.is_ascii_hexdigit()) {
            return Err(S3FlyError::InvalidArgument(format!(
                "invalid shard hash '{hash}'"
            )));
        }
        Ok(self
            .root
            .join("shards")
            .join(&hash[0..2])
            .join(&hash[2..4])
            .join(format!("{hash}.shard")))
    }

    /// Atomically persist a shard, enforce disk quota, and verify its BLAKE3 hash matches `expected_hash`.
    pub fn put_shard(&self, expected_hash: &str, data: &[u8]) -> Result<()> {
        let actual = blake3_hex(data);
        if actual != expected_hash {
            return Err(S3FlyError::DataCorrupted(format!(
                "shard hash mismatch on write: expected {expected_hash}, got {actual}"
            )));
        }

        let target = self.shard_path(expected_hash)?;
        if target.exists() {
            return Ok(());
        }

        let quota = self.quota_bytes.load(Ordering::Relaxed);
        let cur_bytes = self.cached_bytes.load(Ordering::Relaxed);
        if quota > 0 && cur_bytes.saturating_add(data.len() as u64) > quota {
            return Err(S3FlyError::InsufficientStorage(format!(
                "disk quota exceeded ({} + {} > {} bytes)",
                cur_bytes,
                data.len(),
                quota
            )));
        }

        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent)?;
        }

        let tmp_path = self.root.join("tmp").join(format!("{}.tmp", Uuid::new_v4()));
        {
            let mut file = File::create(&tmp_path)?;
            file.write_all(data)?;
            file.sync_all()?;
        }
        fs::rename(&tmp_path, &target)?;
        self.cached_bytes
            .fetch_add(data.len() as u64, Ordering::Relaxed);
        self.cached_shards.fetch_add(1, Ordering::Relaxed);
        Ok(())
    }

    /// Read raw shard bytes (caller/erasure decoder verifies BLAKE3 to detect silent disk bit-rot).
    pub fn get_shard_raw(&self, hash: &str) -> Result<Option<Vec<u8>>> {
        let path = self.shard_path(hash)?;
        if !path.exists() {
            return Ok(None);
        }
        Ok(Some(fs::read(path)?))
    }

    /// Read and cryptographically verify a shard via BLAKE3.
    pub fn get_shard_verified(&self, hash: &str) -> Result<Option<Vec<u8>>> {
        let Some(bytes) = self.get_shard_raw(hash)? else {
            return Ok(None);
        };
        if blake3_hex(&bytes) != hash {
            return Err(S3FlyError::DataCorrupted(format!(
                "silent bit-rot detected in shard {hash}"
            )));
        }
        Ok(Some(bytes))
    }

    pub fn has_shard(&self, hash: &str) -> bool {
        self.shard_path(hash).map(|p| p.exists()).unwrap_or(false)
    }

    pub fn delete_shard(&self, hash: &str) -> Result<()> {
        let path = self.shard_path(hash)?;
        if path.exists() {
            let sz = fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
            fs::remove_file(path)?;
            self.cached_bytes.fetch_sub(
                sz.min(self.cached_bytes.load(Ordering::Relaxed)),
                Ordering::Relaxed,
            );
            let cur = self.cached_shards.load(Ordering::Relaxed);
            if cur > 0 {
                self.cached_shards.fetch_sub(1, Ordering::Relaxed);
            }
        }
        Ok(())
    }

    /// Safe reference-counted orphan shard garbage collector: removes `.shard` files not present
    /// in `live_hashes` whose mtime is older than `min_age_secs` (protecting in-flight writes).
    /// Returns `(shards_scanned, shards_deleted, bytes_reclaimed)`.
    pub fn gc_orphans(
        &self,
        live_hashes: &HashSet<String>,
        min_age_secs: u64,
    ) -> Result<(usize, usize, u64)> {
        let shards_dir = self.root.join("shards");
        if !shards_dir.exists() {
            return Ok((0, 0, 0));
        }
        let now = SystemTime::now();
        let grace = Duration::from_secs(min_age_secs);
        let mut scanned = 0usize;
        let mut deleted = 0usize;
        let mut reclaimed = 0u64;

        for l1 in fs::read_dir(&shards_dir)? {
            let l1 = l1?;
            if !l1.file_type()?.is_dir() {
                continue;
            }
            for l2 in fs::read_dir(l1.path())? {
                let l2 = l2?;
                if !l2.file_type()?.is_dir() {
                    continue;
                }
                for entry in fs::read_dir(l2.path())? {
                    let entry = entry?;
                    let name = entry.file_name().to_string_lossy().to_string();
                    let Some(hash) = name.strip_suffix(".shard") else {
                        continue;
                    };
                    scanned += 1;
                    if live_hashes.contains(hash) {
                        continue;
                    }
                    let meta = match entry.metadata() {
                        Ok(m) => m,
                        Err(_) => continue,
                    };
                    if min_age_secs > 0 {
                        if let Ok(modified) = meta.modified() {
                            if now.duration_since(modified).unwrap_or_default() < grace {
                                continue;
                            }
                        }
                    }
                    let sz = meta.len();
                    if fs::remove_file(entry.path()).is_ok() {
                        deleted += 1;
                        reclaimed = reclaimed.saturating_add(sz);
                    }
                }
            }
        }
        if deleted > 0 {
            if let Ok(stats) = self.scan_disk_stats() {
                self.cached_bytes.store(stats.total_bytes, Ordering::Relaxed);
                self.cached_shards.store(stats.shard_count, Ordering::Relaxed);
            }
        }
        Ok((scanned, deleted, reclaimed))
    }

    /// Overwrite a shard cleanly (used by Macrophage self-healing after bit-rot detection).
    pub fn overwrite_healed_shard(&self, expected_hash: &str, data: &[u8]) -> Result<()> {
        let actual = blake3_hex(data);
        if actual != expected_hash {
            return Err(S3FlyError::DataCorrupted(
                "refusing to heal with invalid shard bytes".to_string(),
            ));
        }
        let target = self.shard_path(expected_hash)?;
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent)?;
        }
        let tmp_path = self.root.join("tmp").join(format!("{}.heal", Uuid::new_v4()));
        {
            let mut file = File::create(&tmp_path)?;
            file.write_all(data)?;
            file.sync_all()?;
        }
        fs::rename(&tmp_path, &target)?;
        Ok(())
    }

    /// Deliberately flip bits in an on-disk shard (Chaos Engineering tool to demonstrate
    /// real-time BLAKE3 bit-rot detection & Reed-Solomon tissue regeneration!).
    pub fn inject_bit_rot(&self, hash: &str) -> Result<bool> {
        let path = self.shard_path(hash)?;
        if !path.exists() {
            return Ok(false);
        }
        let mut bytes = fs::read(&path)?;
        if bytes.is_empty() {
            bytes.push(0xFF);
        } else {
            bytes[0] ^= 0xFF;
            let mid = bytes.len() / 2;
            bytes[mid] ^= 0xA5;
        }
        fs::write(&path, bytes)?;
        Ok(true)
    }

    /// Enumerate all shard hashes currently on disk.
    pub fn list_shard_hashes(&self) -> Result<Vec<String>> {
        let mut hashes = Vec::new();
        let shards_dir = self.root.join("shards");
        if !shards_dir.exists() {
            return Ok(hashes);
        }
        for l1 in fs::read_dir(shards_dir)? {
            let l1 = l1?;
            if !l1.file_type()?.is_dir() {
                continue;
            }
            for l2 in fs::read_dir(l1.path())? {
                let l2 = l2?;
                if !l2.file_type()?.is_dir() {
                    continue;
                }
                for entry in fs::read_dir(l2.path())? {
                    let entry = entry?;
                    let name = entry.file_name().to_string_lossy().to_string();
                    if let Some(hash) = name.strip_suffix(".shard") {
                        hashes.push(hash.to_string());
                    }
                }
            }
        }
        Ok(hashes)
    }

    fn scan_disk_stats(&self) -> Result<ShardStoreStats> {
        let mut stats = ShardStoreStats::default();
        let shards_dir = self.root.join("shards");
        if !shards_dir.exists() {
            return Ok(stats);
        }
        for l1 in fs::read_dir(shards_dir)? {
            let l1 = l1?;
            if !l1.file_type()?.is_dir() {
                continue;
            }
            for l2 in fs::read_dir(l1.path())? {
                let l2 = l2?;
                if !l2.file_type()?.is_dir() {
                    continue;
                }
                for entry in fs::read_dir(l2.path())? {
                    let entry = entry?;
                    if entry.file_type()?.is_file() {
                        stats.shard_count += 1;
                        stats.total_bytes += entry.metadata()?.len();
                    }
                }
            }
        }
        Ok(stats)
    }

    pub fn stats(&self) -> Result<ShardStoreStats> {
        Ok(ShardStoreStats {
            shard_count: self.cached_shards.load(Ordering::Relaxed),
            total_bytes: self.cached_bytes.load(Ordering::Relaxed),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn atomic_shard_write_bitrot_detection_and_heal() {
        let dir = std::env::temp_dir().join(format!("s3-fly-shard-{}", Uuid::new_v4()));
        let store = DiskShardStore::open(&dir).unwrap();
        let data = b"erasure coded shard payload bytes 99.999999999%";
        let hash = blake3_hex(data);

        store.put_shard(&hash, data).unwrap();
        assert_eq!(store.get_shard_verified(&hash).unwrap().unwrap(), data);

        // Inject silent disk bit-rot
        assert!(store.inject_bit_rot(&hash).unwrap());
        assert!(store.get_shard_verified(&hash).is_err());

        // Macrophage overwrites with reconstructed healthy shard
        store.overwrite_healed_shard(&hash, data).unwrap();
        assert_eq!(store.get_shard_verified(&hash).unwrap().unwrap(), data);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn reopened_store_recovers_shard_count_and_bytes_from_disk() {
        let dir = std::env::temp_dir().join(format!("s3-fly-shard-reopen-{}", Uuid::new_v4()));
        let first = vec![0xA1u8; 1024];
        let second = b"second shard payload: reopen me".to_vec();
        let first_hash = blake3_hex(&first);
        let second_hash = blake3_hex(&second);
        assert_ne!(first_hash, second_hash);
        let expected_bytes = (first.len() + second.len()) as u64;

        {
            let store = DiskShardStore::open(&dir).unwrap();
            store.put_shard(&first_hash, &first).unwrap();
            store.put_shard(&second_hash, &second).unwrap();
            let stats = store.stats().unwrap();
            assert_eq!(stats.shard_count, 2);
            assert_eq!(stats.total_bytes, expected_bytes);
        }

        // Reopening rescans the persisted files to seed the cached totals.
        let reopened = DiskShardStore::open(&dir).unwrap();
        let stats = reopened.stats().unwrap();
        assert_eq!(stats.shard_count, 2, "reopen must count shards on disk");
        assert_eq!(
            stats.total_bytes, expected_bytes,
            "reopen byte total must match the files on disk"
        );
        assert_eq!(
            reopened.get_shard_verified(&first_hash).unwrap().unwrap(),
            first
        );
        assert_eq!(
            reopened.get_shard_verified(&second_hash).unwrap().unwrap(),
            second
        );

        // Writing the same shard again is a no-op: neither total increases.
        reopened.put_shard(&first_hash, &first).unwrap();
        let stats = reopened.stats().unwrap();
        assert_eq!(stats.shard_count, 2);
        assert_eq!(stats.total_bytes, expected_bytes);
        assert_eq!(
            reopened.get_shard_verified(&first_hash).unwrap().unwrap(),
            first
        );

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn quota_enforcement_and_orphan_shard_gc() {
        let dir = std::env::temp_dir().join(format!("s3-fly-quota-gc-{}", Uuid::new_v4()));
        let store = DiskShardStore::open(&dir).unwrap();
        store.set_quota_bytes(100);

        let d1 = vec![0x11u8; 60];
        let h1 = blake3_hex(&d1);
        store.put_shard(&h1, &d1).unwrap();

        // Exceeding 100-byte quota must fail with InsufficientStorage (HTTP 507)!
        let d2 = vec![0x22u8; 60];
        let h2 = blake3_hex(&d2);
        let err = store.put_shard(&h2, &d2).unwrap_err();
        assert_eq!(err.status_code(), 507);

        // Raise quota, write orphan shard, then GC keeping only h1
        store.set_quota_bytes(500);
        store.put_shard(&h2, &d2).unwrap();
        assert_eq!(store.stats().unwrap().shard_count, 2);

        let mut live = HashSet::new();
        live.insert(h1.clone());
        let (scanned, deleted, reclaimed) = store.gc_orphans(&live, 0).unwrap();
        assert_eq!(scanned, 2);
        assert_eq!(deleted, 1);
        assert_eq!(reclaimed, 60);
        assert!(store.has_shard(&h1));
        assert!(!store.has_shard(&h2));
        assert_eq!(store.stats().unwrap().shard_count, 1);

        let _ = fs::remove_dir_all(&dir);
    }

    fn set_shard_mtime(store: &DiskShardStore, hash: &str, modified: SystemTime) {
        let path = store.shard_path(hash).unwrap();
        let file = fs::OpenOptions::new().write(true).open(&path).unwrap();
        let times = fs::FileTimes::new()
            .set_accessed(modified)
            .set_modified(modified);
        file.set_times(times).unwrap();
    }

    #[test]
    fn orphan_gc_honors_grace_period_for_recent_shards() {
        let dir = std::env::temp_dir().join(format!("s3-fly-shard-grace-{}", Uuid::new_v4()));
        let store = DiskShardStore::open(&dir).unwrap();

        let recent_unreferenced = vec![0x11u8; 40];
        let older_unreferenced = vec![0x22u8; 60];
        let older_referenced = vec![0x33u8; 50];
        let recent_hash = blake3_hex(&recent_unreferenced);
        let stale_hash = blake3_hex(&older_unreferenced);
        let live_hash = blake3_hex(&older_referenced);
        for (hash, payload) in [
            (&recent_hash, &recent_unreferenced),
            (&stale_hash, &older_unreferenced),
            (&live_hash, &older_referenced),
        ] {
            store.put_shard(hash, payload).unwrap();
        }

        // `recent_*` keeps its write time (now); the other two are aged by
        // two hours, comfortably beyond the one-hour grace period and any
        // filesystem timestamp precision.
        let long_ago = SystemTime::now()
            .checked_sub(Duration::from_secs(2 * 60 * 60))
            .unwrap();
        set_shard_mtime(&store, &stale_hash, long_ago);
        set_shard_mtime(&store, &live_hash, long_ago);

        let mut live = HashSet::new();
        live.insert(live_hash.clone());
        let (scanned, deleted, reclaimed) = store.gc_orphans(&live, 60 * 60).unwrap();
        assert_eq!(scanned, 3);
        assert_eq!(deleted, 1, "only the older unreferenced shard is reclaimed");
        assert_eq!(reclaimed, older_unreferenced.len() as u64);

        assert!(!store.has_shard(&stale_hash));
        assert_eq!(store.get_shard_verified(&stale_hash).unwrap(), None);

        let stats = store.stats().unwrap();
        assert_eq!(stats.shard_count, 2);
        assert_eq!(
            stats.total_bytes,
            (recent_unreferenced.len() + older_referenced.len()) as u64
        );

        // The recent unreferenced shard survived the grace period, and the
        // older referenced shard was never a candidate.
        assert_eq!(
            store.get_shard_verified(&recent_hash).unwrap().unwrap(),
            recent_unreferenced
        );
        assert_eq!(
            store.get_shard_verified(&live_hash).unwrap().unwrap(),
            older_referenced
        );

        let _ = fs::remove_dir_all(&dir);
    }
}
