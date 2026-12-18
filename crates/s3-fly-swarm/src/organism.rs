use crate::folder_sync::FolderSyncManager;
use crate::groups::{
    GroupOverview, GroupRegistry, GroupTorrentInspection, TorrentHandshakeReq,
    TorrentHandshakeResp, TorrentSyncMsg,
};
use crate::latency::{LatencyStats, LatencyTracker};
use crate::lpd::{self, LpdBeacon};
use crate::p2p::{detect_lan_ip, IrohP2pNode, P2pRequest, P2pResponse};
use crate::peer::{PeerBackend, PeerHandle, S3WitnessConfig, S3WitnessView, PEER_AUTH_HEADER};
use bytes::Bytes;
use chrono::Utc;
use dashmap::DashMap;
use futures::stream::{FuturesUnordered, StreamExt};
use parking_lot::RwLock;
use rand::{rngs::OsRng, RngCore};
use reqwest::Client;
use s3_fly_core::crypto::{
    blake3_hex, md5_etag, merkle_root, seal_secret_file, unseal_secret_file, PeerAuthKey,
    PersonalVaultKey, SigV4Credentials, SseKey,
};
use s3_fly_core::dedup::{
    compress_before_encrypt, decompress_after_decrypt, derive_vault_dedup_key, plan_vault_dedup,
    CompressionCodec, FastCdcConfig,
};
use s3_fly_core::durability::{compute_realistic_durability_report, DurabilityReport};
use s3_fly_core::erasure;
use s3_fly_core::lrc::{self, LrcProfile};
use s3_fly_core::placement::{
    rank_peers_for_read, select_availability_aware_nodes, select_placement_nodes,
};
use s3_fly_core::redundancy::select_hybrid_strategy;
use s3_fly_core::{
    rarest_first_pieces, BucketConfig, CorsRule, DeviceCapability, DeviceClass, DeviceProfile,
    EncryptionConfig, ErasureProfile, GroupDevice, GroupMagnet, HiveRole, LifecycleRule,
    MultipartPart, MultipartUpload, NodeId, NodeInfo, NodeSigningKey, NodeState, ObjectMetadata,
    OrganismEvent, OrganismEventKind, PollinatorPass, QuorumConsensusLog, RedundancyStrategy,
    ReplayGuard, Result, S3FlyError, ShardDescriptor, SignedManifest, StorageRole,
    StorageVisibility, StripeDescriptor, SwarmGroup, VersioningState, ViewerContext,
    DEFAULT_STRIPE_SIZE,
};
use s3_fly_cortex::{AiCortex, CortexDecision, CortexStatus, OrganismMetrics};
use s3_fly_immune::{ImmuneStatus, ImmuneSystem};
use s3_fly_storage::{
    CacheStats, CatalogDigest, CatalogSnapshot, CausalGcTracker, DiskShardStore, HotCache,
    ListObjectsResult, MetadataStore, SnapshotStore, VaultDedupIndex,
};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashSet, VecDeque};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::task::{JoinHandle, JoinSet};
use uuid::Uuid;

struct InFlightGuard(Arc<AtomicUsize>);

impl InFlightGuard {
    fn enter(counter: Arc<AtomicUsize>) -> Self {
        counter.fetch_add(1, Ordering::AcqRel);
        Self(counter)
    }
}

impl Drop for InFlightGuard {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::AcqRel);
    }
}

struct ShardFetchOutcome {
    collected: Vec<Option<Vec<u8>>>,
    detected_corruption: bool,
    shards_fetched: usize,
}

/// Payload exchanged between nodes during Merkle-delta SWIM gossip ticks.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GossipMessage {
    pub sender: NodeInfo,
    pub peers: Vec<NodeInfo>,
    /// Deterministic per-bucket Merkle catalog digest (`0` catalog bytes sent when already in sync!).
    #[serde(default)]
    pub catalog_digest: CatalogDigest,
    /// Delta catalog containing ONLY buckets whose digest differed from the peer.
    #[serde(default)]
    pub catalog: CatalogSnapshot,
}

const GROUP_DEVICE_STALE_SECS: i64 = 90;

/// Summary report of reference-counted orphan shard garbage collection.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GcReport {
    pub shards_scanned: usize,
    pub shards_deleted: usize,
    pub bytes_reclaimed: u64,
}

/// Complete live telemetry snapshot of the S3-Fly organism (for `/_fly/status` & Desktop App).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OrganismStatus {
    pub local_node_id: NodeId,
    pub bind_addr: String,
    pub alive_nodes: usize,
    pub suspect_nodes: usize,
    pub dead_nodes: usize,
    pub quarantined_nodes: usize,
    pub total_nodes: usize,
    pub bucket_count: usize,
    pub object_count: usize,
    pub total_logical_bytes: u64,
    pub total_shards_stored: usize,
    pub degraded_shards: usize,
    pub total_heals: u64,
    pub viral_mitosis_clones: u64,
    pub total_youth_migrations: u64,
    #[serde(default)]
    pub total_gc_reclaimed_bytes: u64,
    pub aging_nodes: usize,
    pub durability: DurabilityReport,
    pub latency: LatencyStats,
    pub cache: CacheStats,
    pub immune: ImmuneStatus,
    pub cortex: CortexStatus,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct YouthMigrationReport {
    pub aging_nodes_scanned: usize,
    pub youth_targets_available: usize,
    pub shards_migrated: usize,
    pub bytes_migrated: u64,
    pub migrations: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HealReport {
    pub objects_scanned: usize,
    pub shards_checked: usize,
    pub bit_rot_found: usize,
    pub shards_healed: usize,
    pub unrecoverable_objects: usize,
    #[serde(default)]
    pub lrc_local_heals: usize,
    #[serde(default)]
    pub repair_shard_reads: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BitRotInjectionResult {
    pub injected: bool,
    pub node_id: Option<NodeId>,
    pub shard_hash: Option<String>,
    pub object_key: Option<String>,
}

/// Zero-Knowledge Personal Vault & Cryptographic User Identity (stored locally on this device).
/// Linking your Mac, iPhone, and iPad to the same 16-word Vault Identity unifies Private Lockbox
/// access and "My data" accounting across all of your own devices with zero central servers.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VaultInfo {
    pub owner_id: String,
    pub recovery_phrase: String,
    #[serde(default)]
    pub display_name: String,
    #[serde(default)]
    pub device_label: String,
    #[serde(default)]
    pub identity_uri: String,
}

/// Summary returned after linking this device to an existing 16-word Cryptographic User Identity.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VaultLinkReport {
    pub vault: VaultInfo,
    pub migrated_private_files: usize,
    pub migrated_common_files: usize,
    pub linked_groups_synced: usize,
}

/// Live NAT-traversing Internet P2P (`iroh`) + LAN Web UI connectivity info.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct P2pStatus {
    pub iroh_online: bool,
    pub iroh_node_id: Option<String>,
    pub transport_mode: String,
    pub local_endpoint_url: String,
    pub lan_endpoint_url: String,
    pub web_ui_url: String,
    pub lan_web_ui_url: String,
    pub vault_owner_id: String,
}

/// Live background burst-replication & durability-rebalancing telemetry per uploaded object.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ObjectSyncProgress {
    pub bucket: String,
    pub key: String,
    pub total_bytes: u64,
    pub shards_pushed: usize,
    pub shards_total: usize,
    pub peers_reached: usize,
    pub fraction: f32,
    /// `"local_saved"`, `"burst_syncing"`, `"rebalancing"`, or `"synced"`
    pub stage: String,
    pub updated_at_ms: i64,
}

/// The central living S3-Fly Organism managing:
/// - Erasure-coded Reed-Solomon shard distribution across a dynamic peer mesh
/// - NAT-traversing Internet P2P QUIC + N0 DERP relay + UDP hole-punching (`iroh`)
/// - Per-space `Common`, `PrivateVault` (Zero-Knowledge), and `LocalOnly` storage durability tiers
/// - Hedged speculative quorum reads + L1 hot cache for ultra-low tail latency
/// - Macrophage self-healing & continuous BLAKE3 bit-rot scrubbing
/// - Viral Mitosis (hot-key cloning onto extra edge peers)
/// - Adaptive Immune System (Byzantine quarantine, T-cell throttling, ransomware shield)
/// - Neuro-Endocrine AI Cortex (online UCB1 + evolutionary homeostasis loop)
pub struct HiveOrganism {
    pub local_node_id: NodeId,
    pub bind_addr: String,
    pub data_dir: PathBuf,
    pub metadata: Arc<MetadataStore>,
    pub snapshots: Arc<SnapshotStore>,
    pub causal_gc: Arc<CausalGcTracker>,
    pub dedup_index: Arc<VaultDedupIndex>,
    pub groups: Arc<GroupRegistry>,
    pub folder_sync: Arc<FolderSyncManager>,
    pub cache: Arc<HotCache>,
    pub immune: Arc<ImmuneSystem>,
    pub cortex: Arc<AiCortex>,
    pub sse_key: SseKey,
    pub peer_auth: PeerAuthKey,
    pub signing_key: NodeSigningKey,
    pub creds: SigV4Credentials,
    pub http_client: Client,

    pub(crate) personal_vault: RwLock<PersonalVaultKey>,
    bee_display_name: RwLock<String>,
    pollinator_passes: RwLock<BTreeMap<String, PollinatorPass>>,
    s3_witnesses: RwLock<BTreeMap<String, S3WitnessConfig>>,
    iroh_p2p: RwLock<Option<Arc<IrohP2pNode>>>,
    lan_endpoint: RwLock<String>,
    pub(crate) peers: DashMap<NodeId, PeerHandle>,
    published_group_metadata: DashMap<String, Vec<String>>,
    peer_digests: DashMap<NodeId, BTreeMap<String, String>>,
    pub(crate) replay_guard: RwLock<ReplayGuard>,
    pub(crate) device_capabilities: RwLock<BTreeMap<String, DeviceCapability>>,
    pub(crate) quorum_log: RwLock<QuorumConsensusLog>,
    events: RwLock<VecDeque<OrganismEvent>>,
    pub(crate) latency: LatencyTracker,
    stripe_size: AtomicUsize,
    repair_budget_bytes_per_sec: AtomicU64,
    heal_lock: tokio::sync::Mutex<()>,
    total_heals: AtomicU64,
    viral_mitosis_clones: AtomicU64,
    total_youth_migrations: AtomicU64,
    total_gc_reclaimed_bytes: AtomicU64,
    pub(crate) lazy_repairs_deferred: AtomicU64,
    pub(crate) lrc_local_heals: AtomicU64,
    pub(crate) hedged_reads_cancelled: AtomicU64,
    pub(crate) por_audits_passed: AtomicU64,
    pub(crate) por_audits_failed: AtomicU64,
    pub(crate) total_compression_saved_bytes: AtomicU64,
    gossip_tick_count: AtomicU64,
    active_syncs: DashMap<String, ObjectSyncProgress>,
    peer_read_delays_ms: DashMap<NodeId, u64>,
    in_flight_shard_reads: Arc<AtomicUsize>,
}

impl HiveOrganism {
    /// Boot an S3-Fly node. Set `virtual_peers = 9` to spin up a full 10-host on-disk
    /// 11-nines `RS(6, 4)` hive immediately on one machine (or `0` for pure multi-host clusters).
    pub fn boot(
        data_dir: impl AsRef<Path>,
        node_id: impl Into<String>,
        bind_addr: impl Into<String>,
        zone: impl Into<String>,
        virtual_peers: usize,
        cluster_secret: &str,
        creds: SigV4Credentials,
    ) -> Result<Arc<Self>> {
        let data_dir = data_dir.as_ref().to_path_buf();
        let node_id = node_id.into();
        let bind_addr = bind_addr.into();
        let zone = zone.into();

        std::fs::create_dir_all(&data_dir)?;
        let metadata = Arc::new(MetadataStore::open(data_dir.join("catalog"))?);
        let snapshots = Arc::new(SnapshotStore::open(&data_dir)?);
        let causal_gc = Arc::new(CausalGcTracker::default());
        let dedup_index = Arc::new(VaultDedupIndex::new());
        let groups = Arc::new(GroupRegistry::open(data_dir.join("groups"))?);
        let folder_sync = Arc::new(FolderSyncManager::open(data_dir.join("sync"))?);
        let local_store = DiskShardStore::open(data_dir.join("nodes").join(&node_id))?;
        let personal_vault =
            load_or_create_personal_vault(&data_dir, &data_dir.join("vault.phrase"));
        let bee_display_name = load_or_create_bee_name(&data_dir.join("bee_identity.txt"));
        let pollinator_passes = load_pollinator_passes(&data_dir.join("pollinators.json"));
        let saved_witnesses = load_s3_witnesses(&data_dir, &data_dir.join("witnesses.json"));

        let lan_endpoint = compute_lan_endpoint(&bind_addr);

        let cache = Arc::new(HotCache::new(64 * 1024 * 1024));
        let immune = Arc::new(ImmuneSystem::default());
        let cortex = Arc::new(AiCortex::default());
        let sse_key = SseKey::from_secret(cluster_secret);
        // The original default remains the standalone data key for existing files.
        // It must not authenticate mesh requests across installations.
        let local_peer_secret = if cluster_secret == "s3-hive-personal-swarm" {
            Some(load_or_create_local_peer_secret(&data_dir)?)
        } else {
            None
        };
        let peer_secret = local_peer_secret.as_deref().unwrap_or(cluster_secret);
        let peer_auth = PeerAuthKey::from_cluster_secret(peer_secret);
        let signing_key = NodeSigningKey::derive_deterministic(peer_secret.as_bytes(), &node_id);
        let mut init_anchors = BTreeMap::new();
        init_anchors.insert(node_id.clone(), signing_key.public_key_hex());
        let quorum_log = QuorumConsensusLog::new(init_anchors);
        let mut device_caps = BTreeMap::new();
        device_caps.insert(node_id.clone(), DeviceCapability::full_anchor(&node_id));
        let http_client = Client::builder()
            .pool_max_idle_per_host(16)
            .connect_timeout(Duration::from_millis(1200))
            .timeout(Duration::from_secs(5))
            .build()
            .map_err(|e| S3FlyError::Internal(format!("http client init failed: {e}")))?;

        let peers = DashMap::new();
        let mut local_info = NodeInfo::new(node_id.clone(), bind_addr.clone(), zone);
        local_info.device_profile = DeviceProfile::detect_local();
        local_info.device_profile.refresh_live_telemetry(&data_dir);
        if local_info.device_profile.disk_total_bytes > 0 {
            local_info.capacity_bytes = local_info.device_profile.disk_total_bytes;
        }
        if let Ok(stats) = local_store.stats() {
            local_info.shard_count = stats.shard_count;
            local_info.bytes_stored = stats.total_bytes;
        }
        peers.insert(
            node_id.clone(),
            PeerHandle {
                info: local_info,
                backend: PeerBackend::Local(local_store),
            },
        );

        let org = Arc::new(Self {
            local_node_id: node_id.clone(),
            bind_addr,
            data_dir: data_dir.clone(),
            metadata,
            snapshots,
            causal_gc,
            dedup_index,
            groups,
            folder_sync,
            cache,
            immune,
            cortex,
            sse_key,
            peer_auth,
            signing_key,
            creds,
            http_client,
            personal_vault: RwLock::new(personal_vault),
            bee_display_name: RwLock::new(bee_display_name),
            pollinator_passes: RwLock::new(pollinator_passes),
            s3_witnesses: RwLock::new(BTreeMap::new()),
            iroh_p2p: RwLock::new(None),
            lan_endpoint: RwLock::new(lan_endpoint),
            peers,
            published_group_metadata: DashMap::new(),
            peer_digests: DashMap::new(),
            replay_guard: RwLock::new(ReplayGuard::new(60)),
            device_capabilities: RwLock::new(device_caps),
            quorum_log: RwLock::new(quorum_log),
            events: RwLock::new(VecDeque::with_capacity(128)),
            latency: LatencyTracker::default(),
            stripe_size: AtomicUsize::new(DEFAULT_STRIPE_SIZE),
            repair_budget_bytes_per_sec: AtomicU64::new(16 * 1024 * 1024),
            heal_lock: tokio::sync::Mutex::new(()),
            total_heals: AtomicU64::new(0),
            gossip_tick_count: AtomicU64::new(0),
            viral_mitosis_clones: AtomicU64::new(0),
            total_youth_migrations: AtomicU64::new(0),
            total_gc_reclaimed_bytes: AtomicU64::new(0),
            lazy_repairs_deferred: AtomicU64::new(0),
            lrc_local_heals: AtomicU64::new(0),
            hedged_reads_cancelled: AtomicU64::new(0),
            por_audits_passed: AtomicU64::new(0),
            por_audits_failed: AtomicU64::new(0),
            total_compression_saved_bytes: AtomicU64::new(0),
            active_syncs: DashMap::new(),
            peer_read_delays_ms: DashMap::new(),
            in_flight_shard_reads: Arc::new(AtomicUsize::new(0)),
        });

        org.emit_event(
            OrganismEventKind::NodeJoined,
            &node_id,
            format!("Primary host {node_id} hatched into S3-Hive"),
        );

        // Optionally spawn isolated virtual peer hosts with realistic family/friend device
        // classes & ages (all storage-eligible: Macs, NAS, Cloud Witness & aging PCs — phones
        // default to ClientOnly and never hold durability-critical RS shards!).
        let zones = ["az-alpha", "az-beta", "az-gamma", "az-delta", "az-epsilon"];
        let fleet_profiles = [
            (DeviceClass::MacDesktop, "Mac Studio M4", 0.4),
            (DeviceClass::LinuxServerNas, "Home NAS NVMe", 1.4),
            (DeviceClass::CloudWitness, "Cloud Witness EU", 0.3),
            (DeviceClass::MacDesktop, "iMac M4", 0.8),
            (DeviceClass::CloudWitness, "Cloud Witness US", 0.4),
            (DeviceClass::MacDesktop, "Mac mini M4", 0.7),
            (DeviceClass::MacLaptop, "MacBook Pro M4", 0.9),
            (DeviceClass::WindowsDesktop, "Family PC 2020", 5.8),
            (DeviceClass::MacLaptop, "MacBook Pro 2019", 6.5),
        ];
        for i in 1..=virtual_peers {
            let vid = format!("bee-host-{i:02}");
            let vzone = zones[i % zones.len()];
            let (cls, model, age) = fleet_profiles[(i - 1) % fleet_profiles.len()];
            let profile = DeviceProfile::preset(cls, model, age);
            org.add_typed_host(&vid, vzone, profile)?;
        }

        // Re-attach any persisted S3 Cloud Witness buckets automatically on boot!
        for (_, wcfg) in saved_witnesses {
            let _ = org.register_s3_witness_in_memory(wcfg);
        }

        // Scrub any cached unauthorized hive buckets/objects left over from older versions.
        let _ = org.purge_unauthorized_hive_metadata();

        Ok(org)
    }

    /// Start the real NAT-traversing internet P2P QUIC endpoint (`iroh 1.6` + N0 DERP relays +
    /// Pkarr/DNS global discovery + UDP hole-punching) and spawn its accept loop.
    pub async fn start_iroh_p2p(self: &Arc<Self>) -> Result<String> {
        if let Some(existing) = self.iroh_p2p.read().clone() {
            return Ok(existing.node_id().to_string());
        }
        let node = IrohP2pNode::bind(&self.data_dir).await?;
        let id_str = node.node_id().to_string();
        *self.iroh_p2p.write() = Some(Arc::clone(&node));
        if let Some(mut local) = self.peers.get_mut(&self.local_node_id) {
            local.info.iroh_node_id = Some(id_str.clone());
        }
        let _ = node.spawn_accept_loop(Arc::clone(self));

        // Stamp our persistent iroh EndpointId onto all local group device records
        let local_id = self.local_node_id.clone();
        for g in self.groups.list() {
            let id_clone = id_str.clone();
            let lid = local_id.clone();
            let _ = self.groups.update(&g.id, move |grp| {
                if let Some(dev) = grp.devices.get_mut(&lid) {
                    dev.iroh_node_id = Some(id_clone);
                    dev.transport = "iroh-quic".to_string();
                }
            });
        }

        self.emit_event(
            OrganismEventKind::NodeJoined,
            &self.local_node_id,
            format!(
                "Internet P2P QUIC online (iroh {}..) — NAT hole-punching & DERP relay active",
                &id_str[..12.min(id_str.len())]
            ),
        );
        Ok(id_str)
    }

    pub fn iroh_node_id(&self) -> Option<String> {
        self.iroh_p2p.read().as_ref().map(|n| n.node_id().to_string())
    }

    pub fn vault_owner_id(&self) -> String {
        self.personal_vault.read().owner_id().to_string()
    }

    /// Clean human-readable label for THIS hardware device (`"iPhone"`, `"Android"`, `"Mac"`, `"Linux"`, `"Windows"`, etc.).
    pub fn local_device_label(&self) -> String {
        let id_lc = self.local_node_id.to_ascii_lowercase();
        if id_lc.contains("android") || id_lc.contains("pixel") || id_lc.contains("galaxy") {
            return "Android".to_string();
        }
        if id_lc.contains("iphone") {
            return "iPhone".to_string();
        }
        if id_lc.contains("ipad") {
            return "iPad".to_string();
        }
        if let Some(entry) = self.peers.get(&self.local_node_id) {
            let model_lc = entry.info.device_profile.model_name.to_ascii_lowercase();
            if model_lc.contains("android") {
                return "Android".to_string();
            }
            match entry.info.device_profile.device_class {
                DeviceClass::Phone => {
                    if cfg!(target_os = "android") {
                        return "Android".to_string();
                    }
                    return "iPhone".to_string();
                }
                DeviceClass::MacLaptop | DeviceClass::MacDesktop => return "Mac".to_string(),
                DeviceClass::LinuxServerNas => {
                    if model_lc.contains("nas") {
                        return "Home NAS".to_string();
                    }
                    return "Linux".to_string();
                }
                DeviceClass::WindowsDesktop => return "Windows".to_string(),
                DeviceClass::CloudWitness => return "Cloud".to_string(),
                DeviceClass::EdgeVirtual => return "Node".to_string(),
            }
        }
        if cfg!(target_os = "linux") {
            "Linux".to_string()
        } else if cfg!(target_os = "windows") {
            "Windows".to_string()
        } else if cfg!(target_os = "android") {
            "Android".to_string()
        } else {
            "Mac".to_string()
        }
    }

    pub fn vault_info(&self) -> VaultInfo {
        let v = self.personal_vault.read();
        let display_name = self.bee_display_name.read().clone();
        let identity_uri =
            s3_fly_core::UserIdentityLink::encode(&display_name, v.recovery_phrase());
        VaultInfo {
            owner_id: v.owner_id().to_string(),
            recovery_phrase: v.recovery_phrase().to_string(),
            display_name,
            device_label: self.local_device_label(),
            identity_uri,
        }
    }

    /// Restore a Personal Vault synchronously (accepts either a 16-word recovery phrase OR an
    /// `s3fly://identity?v=1&n=...&p=...` QR pairing link).
    /// Immediately unlocks any zero-knowledge Private Vault spaces synced from your Swarm Group.
    pub fn recover_vault(&self, phrase_or_uri: &str) -> Result<VaultInfo> {
        let parsed = s3_fly_core::UserIdentityLink::parse(phrase_or_uri)?;
        if let Some(name) = parsed.display_name {
            let _ = self.set_local_bee_name(&name);
        }
        let next = PersonalVaultKey::from_recovery_phrase(&parsed.recovery_phrase);
        let phrase_path = self.data_dir.join("vault.phrase");
        let _ = seal_secret_file(
            &self.data_dir,
            &phrase_path,
            "personal-vault",
            next.recovery_phrase(),
        );
        *self.personal_vault.write() = next;
        self.cache.invalidate_prefix("");
        let info = self.vault_info();
        // Refresh local device owner_vault_id across all Hives immediately
        for g in self.groups.list() {
            let _ = self.publish_group_metadata(&g.id);
        }
        self.emit_event(
            OrganismEventKind::NodeRevived,
            &self.local_node_id,
            format!(
                "Cryptographic User Identity linked ({} · {})",
                info.display_name, info.owner_id
            ),
        );
        Ok(info)
    }

    /// Zero-loss Cryptographic User Identity linking (Option A):
    /// Links this device to another of your devices via an `s3fly://identity?...` QR link or
    /// 16-word recovery phrase:
    /// 1. Automatically decrypts & re-encrypts any local Private Lockbox files owned by this
    ///    device's previous standalone vault into the unified User Vault (zero data loss!).
    /// 2. Re-stamps this device's local Common uploads with the unified User `bee_id` & name.
    /// 3. Publishes updated `owner_vault_id` across all Hives and triggers immediate peer sync so
    ///    all your linked devices show `"Your device"` and count together as `"My data"`.
    pub async fn link_user_identity(
        self: &Arc<Self>,
        phrase_or_uri: &str,
    ) -> Result<VaultLinkReport> {
        let parsed = s3_fly_core::UserIdentityLink::parse(phrase_or_uri)?;
        let old_vault = self.personal_vault.read().clone();
        let old_viewer = self.local_viewer();
        let new_vault = PersonalVaultKey::from_recovery_phrase(&parsed.recovery_phrase);

        // 1. Collect local Private Lockbox files owned by `old_vault` BEFORE swapping the key!
        struct PendingPrivateMigration {
            bucket: String,
            old_key: String,
            readable_key: String,
            plaintext: Bytes,
            content_type: String,
            user_metadata: BTreeMap<String, String>,
            from_device: String,
        }
        let mut private_to_migrate: Vec<PendingPrivateMigration> = Vec::new();
        let mut common_to_restamp: Vec<ObjectMetadata> = Vec::new();

        if old_vault.owner_id() != new_vault.owner_id() {
            let snap = self.metadata.export_snapshot();
            for (bname, objs) in &snap.objects {
                for versions in objs.values() {
                    for v in versions {
                        if !v.is_latest || v.is_delete_marker {
                            continue;
                        }
                        let is_old_priv = v.storage_scope.is_private_vault()
                            && v.vault_owner_id.as_deref() == Some(old_vault.owner_id());
                        if is_old_priv {
                            let readable = self.resolve_readable_key(bname, v);
                            if let Ok((_, pt)) = self
                                .get_object_for_viewer(bname, &v.key, None, &old_viewer)
                                .await
                            {
                                private_to_migrate.push(PendingPrivateMigration {
                                    bucket: bname.clone(),
                                    old_key: v.key.clone(),
                                    readable_key: readable,
                                    plaintext: pt,
                                    content_type: v.content_type.clone(),
                                    user_metadata: v.user_metadata.clone(),
                                    from_device: if v.uploaded_from_device.is_empty() {
                                        self.local_device_label()
                                    } else {
                                        v.uploaded_from_device.clone()
                                    },
                                });
                            }
                        } else if v.storage_scope == StorageVisibility::Common {
                            let owned_by_old = v.uploaded_by_id == old_viewer.bee_id
                                || (v.uploaded_by_id == "bee-vault-"
                                    && v.uploaded_by_name
                                        .eq_ignore_ascii_case(&old_viewer.display_name));
                            if owned_by_old {
                                common_to_restamp.push(v.clone());
                            }
                        }
                    }
                }
            }
        }

        // 2. Activate unified 16-word User Identity & display name
        if let Some(name) = parsed.display_name {
            let _ = self.set_local_bee_name(&name);
        }
        let phrase_path = self.data_dir.join("vault.phrase");
        let _ = seal_secret_file(
            &self.data_dir,
            &phrase_path,
            "personal-vault",
            new_vault.recovery_phrase(),
        );
        *self.personal_vault.write() = new_vault;
        self.cache.invalidate_prefix("");

        let new_viewer = self.local_viewer();
        let mut migrated_private = 0usize;
        let mut migrated_common = 0usize;

        // 3. Re-encrypt migrated local Private Lockbox files under the unified User Vault
        for item in private_to_migrate {
            if let Ok(mut saved) = self
                .put_object_scoped_inner(
                    &item.bucket,
                    &item.readable_key,
                    item.plaintext,
                    item.content_type,
                    item.user_metadata,
                    None,
                    Some(StorageVisibility::PrivateVault),
                    Some(&new_viewer),
                    false,
                )
                .await
            {
                if saved.uploaded_from_device != item.from_device {
                    saved.uploaded_from_device = item.from_device;
                    let _ = self.metadata.put_object_meta(saved);
                }
                // Remove obsolete old-key opaque alias if distinct
                if item.old_key != item.readable_key {
                    let _ = self.metadata.delete_object_for_node(
                        &item.bucket,
                        &item.old_key,
                        None,
                        false,
                        &self.local_node_id,
                    );
                }
                migrated_private += 1;
            }
        }

        // 4. Re-stamp this device's existing Common uploads to the unified User Identity
        for mut meta in common_to_restamp {
            if meta.encryption_version_id.is_none() {
                meta.encryption_version_id = Some(meta.version_id.clone());
            }
            meta.uploaded_by_id = new_viewer.bee_id.clone();
            meta.uploaded_by_name = new_viewer.display_name.clone();
            if meta.uploaded_from_device.is_empty() {
                meta.uploaded_from_device = self.local_device_label();
            }
            meta.revision_id = Uuid::new_v4().to_string();
            meta.hlc = self.metadata.tick_hlc(&self.local_node_id);
            if self.metadata.put_object_meta(meta).is_ok() {
                migrated_common += 1;
            }
        }

        // 5. Re-publish updated `owner_vault_id` & migrated objects across all Hives + background sync!
        let group_ids: Vec<String> = self.groups.list().into_iter().map(|g| g.id).collect();
        let synced_count = group_ids.len();
        for gid in &group_ids {
            let _ = self.publish_group_metadata(gid);
        }
        let hive_bg = Arc::clone(self);
        tokio::spawn(async move {
            hive_bg.sync_all_groups().await;
        });

        let vault = self.vault_info();
        self.emit_event(
            OrganismEventKind::NodeRevived,
            &self.local_node_id,
            format!(
                "Linked device to User '{}' ({}) · migrated {} private & {} shared files",
                vault.display_name, vault.owner_id, migrated_private, migrated_common
            ),
        );

        Ok(VaultLinkReport {
            vault,
            migrated_private_files: migrated_private,
            migrated_common_files: migrated_common,
            linked_groups_synced: synced_count,
        })
    }

    pub fn p2p_status(&self) -> P2pStatus {
        let iroh_id = self.iroh_node_id();
        let local_ep = self.endpoint_url();
        let lan_ep = self.lan_endpoint.read().clone();
        P2pStatus {
            iroh_online: iroh_id.is_some(),
            transport_mode: if iroh_id.is_some() {
                "iroh QUIC + N0 Relay + LAN Discovery".to_string()
            } else {
                "LAN HTTP + UDP Multicast".to_string()
            },
            iroh_node_id: iroh_id,
            web_ui_url: format!("{}/ui", local_ep.trim_end_matches('/')),
            lan_web_ui_url: format!("{}/ui", lan_ep.trim_end_matches('/')),
            local_endpoint_url: local_ep,
            lan_endpoint_url: lan_ep,
            vault_owner_id: self.vault_owner_id(),
        }
    }

    /// Resolve an object's human-readable key: for your own Private Vault objects synced from
    /// another Mac (where `meta.key` is opaque `vault/<hex>.enc`), transparently decrypts
    /// `encrypted_key_b64` using your local `PersonalVaultKey`!
    pub fn resolve_readable_key(&self, bucket: &str, meta: &ObjectMetadata) -> String {
        if let (Some(ct_b64), Some(nonce)) = (&meta.encrypted_key_b64, &meta.encrypted_key_nonce) {
            let vault = self.personal_vault.read();
            if meta.vault_owner_id.as_deref() == Some(vault.owner_id()) {
                if let Ok(plain) = vault.decrypt_key(bucket, ct_b64, nonce) {
                    return plain;
                }
            }
        }
        meta.key.clone()
    }

    pub fn emit_event(&self, kind: OrganismEventKind, source: &str, message: impl Into<String>) {
        let mut guard = self.events.write();
        if guard.len() >= 120 {
            guard.pop_front();
        }
        guard.push_back(OrganismEvent {
            id: Uuid::new_v4().to_string(),
            timestamp: Utc::now(),
            kind,
            source_node: source.to_string(),
            message: message.into(),
        });
    }

    pub fn recent_events(&self) -> Vec<OrganismEvent> {
        self.events.read().iter().rev().cloned().collect()
    }

    /// Hot-add an isolated local/virtual host disk into the hive ("just add hosts").
    pub fn add_virtual_host(&self, node_id: &str, zone: &str) -> Result<NodeInfo> {
        self.add_typed_host(
            node_id,
            zone,
            DeviceProfile::preset(DeviceClass::MacLaptop, "MacBook Pro (New)", 0.3),
        )
    }

    /// Hot-add a device with explicit hardware class, model & age for Device-Aware Weighted Replication.
    pub fn add_typed_host(
        &self,
        node_id: &str,
        zone: &str,
        profile: DeviceProfile,
    ) -> Result<NodeInfo> {
        let store = DiskShardStore::open(self.data_dir.join("nodes").join(node_id))?;
        let mut info = NodeInfo::new(node_id, format!("local://{node_id}"), zone);
        info.is_virtual = true;
        info.ewma_rtt_ms = 0.4 + (self.peers.len() as f64 * 0.15);
        info.device_profile = profile;
        if let Ok(stats) = store.stats() {
            info.shard_count = stats.shard_count;
            info.bytes_stored = stats.total_bytes;
        }
        self.peers.insert(
            node_id.to_string(),
            PeerHandle {
                info: info.clone(),
                backend: PeerBackend::Local(store),
            },
        );
        self.emit_event(
            OrganismEventKind::NodeJoined,
            node_id,
            format!(
                "{} '{}' ({}, {:.1}yr, weight {:.0}%) joined hive ({zone})",
                info.device_profile.device_class.icon(),
                info.device_profile.model_name,
                info.device_profile.device_class.label(),
                info.device_profile.age_years,
                info.device_profile.health_weight() * 100.0
            ),
        );
        Ok(info)
    }

    /// Update a host's hardware class or age (e.g. simulate aging hardware to test Youth Migration).
    pub fn update_host_profile(&self, node_id: &str, profile: DeviceProfile) -> Result<NodeInfo> {
        let mut entry = self
            .peers
            .get_mut(node_id)
            .ok_or_else(|| S3FlyError::InvalidArgument(format!("unknown host '{node_id}'")))?;
        entry.info.device_profile = profile;
        Ok(entry.info.clone())
    }

    // -------------------------------------------------------------------------
    // Colony Bee Identity & Pollinator Guest Passes
    // -------------------------------------------------------------------------

    /// Local Queen Bee (owner) identity holding the local Personal Vault key.
    /// Strips the `"vault-"` prefix before slicing so every unique vault gets a collision-free `bee_id`.
    pub fn local_viewer(&self) -> ViewerContext {
        let vid = self.vault_owner_id();
        let hex_part = vid.strip_prefix("vault-").unwrap_or(&vid);
        let short = &hex_part[..8.min(hex_part.len())];
        let authorized = self.list_buckets().into_iter().map(|b| b.name).collect();
        ViewerContext {
            bee_id: format!("bee-{short}"),
            display_name: self.bee_display_name.read().clone(),
            role: HiveRole::QueenOwner,
            vault_owner_id: Some(vid),
            pass_id: None,
            allowed_buckets: Vec::new(),
            authorized_buckets: Some(authorized),
            can_upload_common: true,
        }
    }

    /// Return all active (and recently completed within 8s) background burst-sync object entries.
    pub fn active_sync_progress(&self) -> Vec<ObjectSyncProgress> {
        let now_ms = Utc::now().timestamp_millis();
        self.active_syncs.retain(|_, v| {
            v.stage != "synced" || now_ms.saturating_sub(v.updated_at_ms) < 8_000
        });
        let mut out: Vec<ObjectSyncProgress> = self
            .active_syncs
            .iter()
            .map(|e| e.value().clone())
            .collect();
        out.sort_by(|a, b| b.updated_at_ms.cmp(&a.updated_at_ms));
        out
    }

    /// Build an ownership-accurate `GroupOverview` passing local `bee_id`, `vault_owner_id`,
    /// and `display_name` so foreign private vaults & remote devices are always counted as "For others".
    fn build_group_overview(&self, group: &SwarmGroup, catalog: &CatalogSnapshot) -> GroupOverview {
        let mut live_group = group.clone();
        let now = Utc::now();
        for dev in live_group.devices.values_mut() {
            if dev.device_id == self.local_node_id {
                dev.is_local = true;
                dev.online = true;
                continue;
            }
            if let Some(peer) = self.peers.get(&dev.device_id) {
                if peer.info.is_virtual {
                    dev.online = peer.info.state == NodeState::Alive;
                    continue;
                }
                if peer.info.state == NodeState::Dead {
                    dev.online = false;
                    continue;
                }
            }
            if dev.online && (now - dev.last_seen).num_seconds() > GROUP_DEVICE_STALE_SECS {
                dev.online = false;
            }
        }
        let viewer = self.local_viewer();
        let ep = self.lan_endpoint_url();
        let iroh_id = self.iroh_node_id();
        GroupRegistry::build_overview_with_owner(
            &live_group,
            catalog,
            &self.local_node_id,
            Some(&viewer.bee_id),
            viewer.vault_owner_id.as_deref(),
            Some(&viewer.display_name),
            &ep,
            iroh_id.as_deref(),
        )
    }

    /// Update the local Bee owner's display name (shown on uploaded files).
    pub fn set_local_bee_name(&self, name: &str) -> Result<ViewerContext> {
        let clean = name.trim();
        if clean.is_empty() {
            return Err(S3FlyError::InvalidArgument(
                "display name cannot be empty".into(),
            ));
        }
        *self.bee_display_name.write() = clean.to_string();
        let _ = std::fs::write(self.data_dir.join("bee_identity.txt"), clean);
        Ok(self.local_viewer())
    }

    /// Resolve a visitor's **Pollinator Pass** (`pol-...`) into a strictly scoped `ViewerContext`.
    /// Returns `None` if unknown, revoked, or expired.
    pub fn resolve_viewer_by_pass(&self, pass_id: &str) -> Option<ViewerContext> {
        let clean = pass_id.trim();
        if clean.is_empty() {
            return None;
        }
        let guard = self.pollinator_passes.read();
        let pass = guard.get(clean)?;
        if !pass.is_active(Utc::now()) {
            return None;
        }
        Some(ViewerContext {
            bee_id: pass.pass_id.clone(),
            display_name: format!("{} (Pollinator)", pass.guest_name),
            role: HiveRole::Pollinator,
            vault_owner_id: None, // NEVER holds owner's vault key!
            pass_id: Some(pass.pass_id.clone()),
            allowed_buckets: pass.allowed_buckets.clone(),
            authorized_buckets: None,
            can_upload_common: pass.can_upload_common,
        })
    }

    /// Mint a revocable **Pollinator Pass** for a visiting friend/family member so they can
    /// browse/share Common spaces without ever seeing Private Vault or Local files.
    pub fn issue_pollinator_pass(
        &self,
        guest_name: &str,
        allowed_buckets: Vec<String>,
        can_upload_common: bool,
        expires_hours: Option<u64>,
    ) -> Result<PollinatorPass> {
        let clean = guest_name.trim();
        if clean.is_empty() {
            return Err(S3FlyError::InvalidArgument(
                "guest name cannot be empty".into(),
            ));
        }
        let now = Utc::now();
        let token = Uuid::new_v4().to_string().replace('-', "");
        let pass_id = format!("pol-{}", &token[..10]);
        let expires_at = expires_hours
            .filter(|&h| h > 0)
            .map(|h| now + chrono::Duration::hours(h as i64));
        let owner = self.local_viewer();
        let pass = PollinatorPass {
            pass_id: pass_id.clone(),
            guest_name: clean.to_string(),
            issued_by: owner.bee_id,
            allowed_buckets,
            can_upload_common,
            created_at: now,
            expires_at,
            revoked: false,
        };
        {
            let mut guard = self.pollinator_passes.write();
            guard.insert(pass_id.clone(), pass.clone());
            save_pollinator_passes(&self.data_dir.join("pollinators.json"), &guard)?;
        }
        self.emit_event(
            OrganismEventKind::NodeJoined,
            &pass_id,
            format!("Issued Pollinator Pass '{pass_id}' for guest '{clean}' (Common spaces only)"),
        );
        Ok(pass)
    }

    pub fn list_pollinator_passes(&self) -> Vec<PollinatorPass> {
        let mut passes: Vec<PollinatorPass> =
            self.pollinator_passes.read().values().cloned().collect();
        passes.sort_by(|a, b| b.created_at.cmp(&a.created_at));
        passes
    }

    pub fn revoke_pollinator_pass(&self, pass_id: &str) -> Result<PollinatorPass> {
        let mut guard = self.pollinator_passes.write();
        let pass = guard
            .get_mut(pass_id)
            .ok_or_else(|| S3FlyError::NoSuchKey(format!("pollinator pass '{pass_id}' not found")))?;
        pass.revoked = true;
        let out = pass.clone();
        save_pollinator_passes(&self.data_dir.join("pollinators.json"), &guard)?;
        self.emit_event(
            OrganismEventKind::ImmuneThrottle,
            pass_id,
            format!("Revoked Pollinator Pass '{pass_id}' ({})", out.guest_name),
        );
        Ok(out)
    }

    /// Override the advertised URL for this container/host (e.g. `http://hive-node-1:9000` in Docker).
    pub fn set_advertise_addr(&self, advertise_url: &str) {
        let clean = if advertise_url.starts_with("http://") || advertise_url.starts_with("https://") {
            advertise_url.trim_end_matches('/').to_string()
        } else {
            format!("http://{}", advertise_url.trim_end_matches('/'))
        };
        *self.lan_endpoint.write() = clean.clone();
        if let Some(mut entry) = self.peers.get_mut(&self.local_node_id) {
            entry.info.addr = clean;
        }
    }

    /// Configure the local node's DeviceProfile explicitly (e.g. from CLI flags in Docker clusters).
    pub fn set_local_device_profile(&self, profile: DeviceProfile) {
        if let Some(mut entry) = self.peers.get_mut(&self.local_node_id) {
            entry.info.device_profile = profile;
        }
    }

    /// Enforce a hard per-node disk storage quota in bytes (`0` = unlimited).
    pub fn set_local_quota_bytes(&self, quota_bytes: u64) {
        if let Some(mut entry) = self.peers.get_mut(&self.local_node_id) {
            entry.info.storage_quota_bytes = quota_bytes;
            if let PeerBackend::Local(store) = &entry.backend {
                store.set_quota_bytes(quota_bytes);
            }
        }
    }

    /// Configure chunked streaming stripe size (default 4 MiB; lower values useful for tests).
    pub fn set_stripe_size(&self, bytes: usize) {
        self.stripe_size
            .store(bytes.clamp(16 * 1024, 32 * 1024 * 1024), Ordering::Relaxed);
    }

    pub fn stripe_size(&self) -> usize {
        self.stripe_size.load(Ordering::Relaxed)
    }

    /// Configure LEDBAT-style background repair bandwidth budget (bytes/sec; `0` = unthrottled).
    pub fn set_repair_budget_bps(&self, bytes_per_sec: u64) {
        self.repair_budget_bytes_per_sec
            .store(bytes_per_sec, Ordering::Relaxed);
    }

    async fn pace_repair_bytes(&self, bytes_len: usize) {
        let budget = self.repair_budget_bytes_per_sec.load(Ordering::Relaxed);
        if budget > 0 && bytes_len > 0 {
            let secs = bytes_len as f64 / budget as f64;
            if secs >= 0.001 {
                tokio::time::sleep(Duration::from_secs_f64(secs.min(0.25))).await;
            }
        }
    }

    /// Hot-add a real remote host over authenticated HTTP (`http://host:port`) into the live hive mesh.
    pub fn join_remote_peer(&self, node_id: &str, addr: &str, zone: &str) -> NodeInfo {
        let base_url = if addr.starts_with("http://") || addr.starts_with("https://") {
            addr.to_string()
        } else {
            format!("http://{addr}")
        };
        let info = NodeInfo::new(node_id, base_url.clone(), zone);
        self.peers.insert(
            node_id.to_string(),
            PeerHandle {
                info: info.clone(),
                backend: PeerBackend::Remote {
                    base_url,
                    client: self.http_client.clone(),
                    auth_key: self.peer_auth.clone(),
                },
            },
        );
        self.emit_event(
            OrganismEventKind::NodeJoined,
            node_id,
            format!("Remote host {node_id} ({addr}) assimilated into hive ({zone})"),
        );
        info
    }

    /// Hot-add a NAT-traversing remote host over encrypted binary `iroh` QUIC (`EndpointId`).
    pub fn join_iroh_peer(&self, node_id: &str, endpoint_id: &str, zone: &str) -> Result<NodeInfo> {
        let p2p = self
            .iroh_p2p
            .read()
            .clone()
            .ok_or_else(|| S3FlyError::Internal("iroh P2P not initialized on local node".into()))?;
        let mut info = NodeInfo::new(node_id, format!("iroh://{endpoint_id}"), zone);
        info.iroh_node_id = Some(endpoint_id.to_string());
        self.peers.insert(
            node_id.to_string(),
            PeerHandle {
                info: info.clone(),
                backend: PeerBackend::IrohQuic {
                    endpoint_id: endpoint_id.to_string(),
                    node: p2p,
                    auth_key: self.peer_auth.clone(),
                },
            },
        );
        self.emit_event(
            OrganismEventKind::NodeJoined,
            node_id,
            format!(
                "NAT-traversing iroh QUIC host {node_id} ({}..) joined hive ({zone})",
                &endpoint_id[..12.min(endpoint_id.len())]
            ),
        );
        Ok(info)
    }

    fn register_s3_witness_in_memory(&self, cfg: S3WitnessConfig) -> Result<NodeInfo> {
        let node_id = cfg.node_id.trim().to_string();
        if node_id.is_empty() || cfg.endpoint.trim().is_empty() || cfg.bucket.trim().is_empty() {
            return Err(S3FlyError::InvalidArgument(
                "witness requires non-empty node_id, endpoint, and bucket".into(),
            ));
        }
        let mut info = NodeInfo::new(
            &node_id,
            format!("s3://{}/{}", cfg.host_header(), cfg.bucket),
            &cfg.zone,
        );
        info.device_profile = DeviceProfile::preset(
            DeviceClass::CloudWitness,
            format!("S3 Witness ({})", cfg.bucket),
            0.2,
        );
        self.peers.insert(
            node_id.clone(),
            PeerHandle {
                info: info.clone(),
                backend: PeerBackend::S3Witness {
                    config: cfg.clone(),
                    client: self.http_client.clone(),
                },
            },
        );
        self.s3_witnesses.write().insert(node_id, cfg);
        Ok(info)
    }

    /// Attach a "Dumb Encrypted Cloud Witness" (any S3-compatible bucket: AWS S3, Backblaze B2,
    /// Cloudflare R2, Hetzner, MinIO, or another S3-Hive node) that stores ONLY opaque encrypted
    /// Reed-Solomon shards via AWS SigV4 — providing 24/7 read quorum & offsite disaster recovery.
    pub fn attach_s3_witness(&self, cfg: S3WitnessConfig) -> Result<NodeInfo> {
        let node_id = cfg.node_id.clone();
        let bucket = cfg.bucket.clone();
        let zone = cfg.zone.clone();
        let info = self.register_s3_witness_in_memory(cfg)?;
        {
            let guard = self.s3_witnesses.read();
            let _ = save_s3_witnesses(&self.data_dir, &self.data_dir.join("witnesses.json"), &guard);
        }
        self.emit_event(
            OrganismEventKind::NodeJoined,
            &node_id,
            format!("Encrypted S3 Cloud Witness '{node_id}' (bucket '{bucket}', zone {zone}) attached"),
        );
        Ok(info)
    }

    pub fn list_s3_witnesses(&self) -> Vec<S3WitnessView> {
        self.s3_witnesses
            .read()
            .values()
            .map(S3WitnessView::from)
            .collect()
    }

    pub fn remove_s3_witness(&self, node_id: &str) -> Result<()> {
        let mut guard = self.s3_witnesses.write();
        guard
            .remove(node_id)
            .ok_or_else(|| S3FlyError::NoSuchKey(format!("S3 witness '{node_id}' not found")))?;
        self.peers.remove(node_id);
        let _ = save_s3_witnesses(&self.data_dir, &self.data_dir.join("witnesses.json"), &guard);
        Ok(())
    }

    /// Refresh live OS hardware telemetry (disk capacity/free %, AC power/battery, OS uptime)
    /// onto this node's `DeviceProfile` so placement & Youth Migration react to real hardware health!
    pub fn refresh_local_telemetry(&self) -> Option<NodeInfo> {
        if let Some(mut entry) = self.peers.get_mut(&self.local_node_id) {
            entry.info.device_profile.refresh_live_telemetry(&self.data_dir);
            if entry.info.device_profile.disk_total_bytes > 0 {
                entry.info.capacity_bytes = entry.info.device_profile.disk_total_bytes;
            }
            return Some(entry.info.clone());
        }
        None
    }

    /// Report live NVMe/SMART SSD wear percentage (`0..=100`) on a node (e.g. from OS SMART monitor);
    /// wear >= 75% automatically marks the drive for proactive Youth Migration before failure!
    pub fn report_node_smart_wear(&self, node_id: &str, wear_percent: u8) -> Result<NodeInfo> {
        let mut entry = self
            .peers
            .get_mut(node_id)
            .ok_or_else(|| S3FlyError::InvalidArgument(format!("unknown host '{node_id}'")))?;
        entry.info.device_profile.smart_wear_percent = Some(wear_percent.min(100));
        Ok(entry.info.clone())
    }

    pub fn local_shard_store(&self) -> Option<DiskShardStore> {
        self.peers.get(&self.local_node_id).and_then(|p| match &p.backend {
            PeerBackend::Local(s) => Some(s.clone()),
            _ => None,
        })
    }

    pub fn list_nodes(&self) -> Vec<NodeInfo> {
        let mut list: Vec<NodeInfo> = self
            .peers
            .iter()
            .map(|entry| {
                let mut info = entry.value().info.clone();
                if let Some((count, bytes)) = entry.value().local_stats() {
                    info.shard_count = count;
                    info.bytes_stored = bytes;
                }
                info.trust_score = self.immune.trust_of(&info.id);
                if self.immune.is_quarantined(&info.id) && info.state != NodeState::Dead {
                    info.state = NodeState::Quarantined;
                }
                info
            })
            .collect();
        list.sort_by(|a, b| a.id.cmp(&b.id));
        list
    }

    /// Chaos control: kill a host in the hive to test availability & autonomous Macrophage healing.
    pub fn kill_node(&self, node_id: &str) -> Result<NodeInfo> {
        let mut entry = self
            .peers
            .get_mut(node_id)
            .ok_or_else(|| S3FlyError::InvalidArgument(format!("unknown host '{node_id}'")))?;
        entry.info.state = NodeState::Dead;
        entry.info.incarnation += 1;
        let info = entry.info.clone();
        drop(entry);
        self.emit_event(
            OrganismEventKind::NodeDead,
            node_id,
            format!("Host {node_id} went offline — Macrophages queued for shard regeneration"),
        );
        Ok(info)
    }

    /// Revive a dead or quarantined host back into the live hive.
    pub fn revive_node(&self, node_id: &str) -> Result<NodeInfo> {
        let mut entry = self
            .peers
            .get_mut(node_id)
            .ok_or_else(|| S3FlyError::InvalidArgument(format!("unknown host '{node_id}'")))?;
        entry.info.state = NodeState::Alive;
        entry.info.last_heartbeat = Utc::now();
        entry.info.incarnation += 1;
        entry.info.trust_score = 1.0;
        let info = entry.info.clone();
        drop(entry);
        self.immune.rehabilitate_node(node_id);
        self.emit_event(
            OrganismEventKind::NodeRevived,
            node_id,
            format!("Host {node_id} revived and rejoined active swarm routing"),
        );
        Ok(info)
    }

    /// Chaos/profiling control: inject an artificial read delay (ms) before fetching shards
    /// from `node_id` so hedged-read straggler cancellation can be tested and benchmarked.
    /// Pass `0` to clear the delay for `node_id`.
    pub fn set_peer_read_delay_ms(&self, node_id: &str, delay_ms: u64) {
        if delay_ms == 0 {
            self.peer_read_delays_ms.remove(node_id);
        } else {
            self.peer_read_delays_ms
                .insert(node_id.to_string(), delay_ms);
        }
    }

    /// Clear all injected per-peer read delays.
    pub fn clear_peer_read_delays(&self) {
        self.peer_read_delays_ms.clear();
    }

    /// Total speculative hedged shard-read tasks aborted immediately once quorum arrived.
    pub fn hedged_reads_cancelled(&self) -> u64 {
        self.hedged_reads_cancelled.load(Ordering::Relaxed)
    }

    /// Current number of live shard-read tasks executing inside `fetch_quorum_shards`.
    pub fn in_flight_shard_reads(&self) -> usize {
        self.in_flight_shard_reads.load(Ordering::Acquire)
    }

    /// Total single-shard local XOR repairs completed via LRC without global RS decoding.
    pub fn lrc_local_heals(&self) -> u64 {
        self.lrc_local_heals.load(Ordering::Relaxed)
    }

    /// Chaos control: corrupt a real on-disk shard in an alive host to prove BLAKE3 bit-rot
    /// immunity + Reed-Solomon reconstruction + Macrophage self-repair!
    pub fn inject_bit_rot(&self) -> Result<BitRotInjectionResult> {
        let live_objects = self.metadata.all_live_objects();
        for obj in live_objects {
            for shard in &obj.shards {
                for node_id in &shard.assigned_nodes {
                    if let Some(peer) = self.peers.get(node_id) {
                        if peer.info.state == NodeState::Alive
                            && peer.inject_bit_rot(&shard.blake3_hash).unwrap_or(false)
                        {
                            self.emit_event(
                                OrganismEventKind::BitRotDetected,
                                node_id,
                                format!(
                                    "Chaos bit-rot injected on {node_id} shard {}.. ({}/{})",
                                    &shard.blake3_hash[..8],
                                    obj.bucket,
                                    obj.key
                                ),
                            );
                            return Ok(BitRotInjectionResult {
                                injected: true,
                                node_id: Some(node_id.clone()),
                                shard_hash: Some(shard.blake3_hash.clone()),
                                object_key: Some(format!("{}/{}", obj.bucket, obj.key)),
                            });
                        }
                    }
                }
            }
        }
        Ok(BitRotInjectionResult {
            injected: false,
            node_id: None,
            shard_hash: None,
            object_key: None,
        })
    }

    // -------------------------------------------------------------------------
    // Bucket APIs (Per-Space Storage Visibility: Common / Private Vault / Local Only)
    // -------------------------------------------------------------------------

    pub fn create_bucket(&self, name: &str) -> Result<BucketConfig> {
        self.create_bucket_with_visibility(name, StorageVisibility::Common, None)
    }

    pub fn create_bucket_with_visibility(
        &self,
        name: &str,
        visibility: StorageVisibility,
        group_id: Option<&str>,
    ) -> Result<BucketConfig> {
        let profile = self.cortex.genome().recommended_profile;
        let vault_owner = if visibility.is_private_vault() {
            Some(self.vault_owner_id())
        } else {
            None
        };
        let resolved_group = if visibility.replicates_to_group() {
            group_id
                .map(String::from)
                .or_else(|| self.groups.list().first().map(|g| g.id.clone()))
        } else {
            None
        };
        if let Some(id) = &resolved_group {
            let group = self.groups.get(id)?;
            if !self.is_local_group_member(&group) {
                return Err(S3FlyError::AccessDenied("this device is not a hive member".into()));
            }
        }
        let cfg = self.metadata.create_bucket_with_visibility(
            name,
            profile,
            visibility,
            resolved_group.clone(),
            vault_owner,
        )?;
        if let Some(gid) = resolved_group {
            let _ = self.groups.update(&gid, |g| {
                if !g.buckets.iter().any(|b| b == name) {
                    g.buckets.push(name.to_string());
                }
            });
            let _ = self.publish_group_metadata(&gid);
        }
        Ok(cfg)
    }

    pub fn set_bucket_visibility(
        &self,
        name: &str,
        visibility: StorageVisibility,
        group_id: Option<&str>,
    ) -> Result<BucketConfig> {
        let current = self.require_local_bucket_access(name)?;
        let existing_group = self.bucket_group(&current);
        if let (Some(existing), Some(requested)) = (&existing_group, group_id) {
            if existing.id != requested {
                return Err(S3FlyError::AccessDenied("a bucket cannot be assigned to another hive".into()));
            }
        }
        let vault_owner = if visibility.is_private_vault() {
            Some(self.vault_owner_id())
        } else {
            None
        };
        let resolved_group = if visibility.replicates_to_group() {
            group_id
                .map(String::from)
                .or_else(|| existing_group.as_ref().map(|group| group.id.clone()))
                .or_else(|| self.groups.list().first().map(|g| g.id.clone()))
        } else {
            None
        };
        if let Some(id) = &resolved_group {
            self.check_bucket_claim(name, id)?;
            let group = self.groups.get(id)?;
            if !self.is_local_group_member(&group) {
                return Err(S3FlyError::AccessDenied("this device is not a hive member".into()));
            }
        }
        let cfg = self.metadata.set_bucket_visibility(
            name,
            visibility,
            resolved_group.clone(),
            vault_owner,
        )?;
        if let Some(gid) = resolved_group {
            let _ = self.groups.update(&gid, |g| {
                if !g.buckets.iter().any(|b| b == name) {
                    g.buckets.push(name.to_string());
                }
            });
            let _ = self.publish_group_metadata(&gid);
        } else {
            // Re-publish any group that used to include this bucket so LocalOnly removes it from torrent
            for gid in self.groups.groups_for_bucket(name) {
                let _ = self.publish_group_metadata(&gid);
            }
        }
        Ok(cfg)
    }

    pub(crate) fn is_local_group_member(&self, group: &SwarmGroup) -> bool {
        group.devices.contains_key(&self.local_node_id)
            && !group.is_device_revoked(&self.local_node_id)
    }

    fn bucket_group(&self, cfg: &BucketConfig) -> Option<SwarmGroup> {
        let group = if let Some(id) = &cfg.owner_group_id {
            self.groups.get(id).ok()?
        } else {
            // Owner-less buckets from earlier versions may belong to exactly one
            // locally joined hive. Ambiguous old ownership never supplies a key.
            let ids = self.groups.groups_for_bucket(&cfg.name);
            let [id] = ids.as_slice() else {
                return None;
            };
            self.groups.get(id).ok()?
        };
        (self.is_local_group_member(&group) && group.buckets.contains(&cfg.name)).then_some(group)
    }

    fn can_access_hive_bucket(&self, cfg: &BucketConfig) -> bool {
        if cfg.owner_group_id.is_none() && self.groups.groups_for_bucket(&cfg.name).is_empty() {
            return true;
        }
        self.bucket_group(cfg).is_some()
    }

    fn restrict_storage_placement(&self, bucket: &BucketConfig, scope: StorageVisibility) -> bool {
        scope != StorageVisibility::Common
            || bucket.owner_group_id.is_some()
            || !self.groups.groups_for_bucket(&bucket.name).is_empty()
    }

    fn storage_nodes_for_write(&self, bucket: &BucketConfig, scope: StorageVisibility) -> Vec<NodeInfo> {
        let mut nodes = self.list_nodes();
        if self.restrict_storage_placement(bucket, scope) {
            nodes.retain(|node| node.id == self.local_node_id || node.is_virtual);
        }
        nodes
    }

    pub fn require_local_bucket_access(&self, bucket: &str) -> Result<BucketConfig> {
        let cfg = self.metadata.get_bucket(bucket)?;
        if !self.can_access_hive_bucket(&cfg) {
            return Err(S3FlyError::AccessDenied("bucket is outside the joined hives".into()));
        }
        Ok(cfg)
    }

    /// Purge any cached bucket metadata & hot-cache entries belonging to hives this device is no
    /// longer an authorized member of (while leaving standalone buckets and joined hives intact).
    pub fn purge_unauthorized_hive_metadata(&self) -> Result<Vec<String>> {
        let purged = self
            .metadata
            .purge_buckets_where(|cfg| !self.can_access_hive_bucket(cfg))?;
        for bname in &purged {
            self.cache.invalidate_prefix(&format!("{bname}/"));
        }
        Ok(purged)
    }

    pub fn can_access_hive_object(&self, object: &ObjectMetadata) -> bool {
        self.require_local_bucket_access(&object.bucket).is_ok_and(|cfg| {
            object.storage_scope != StorageVisibility::Common
                || object.key_epoch == 0
                || self.bucket_group(&cfg).is_some()
        })
    }

    fn require_local_object_access(&self, object: &ObjectMetadata) -> Result<()> {
        if self.can_access_hive_object(object) {
            Ok(())
        } else {
            Err(S3FlyError::AccessDenied("object is outside the joined hives".into()))
        }
    }

    pub fn delete_bucket(&self, name: &str) -> Result<()> {
        self.require_local_bucket_access(name)?;
        self.metadata.delete_bucket(name)
    }

    pub fn get_bucket(&self, name: &str) -> Result<BucketConfig> {
        self.require_local_bucket_access(name)
    }

    pub fn list_buckets(&self) -> Vec<BucketConfig> {
        self.metadata.list_buckets().into_iter()
            .filter(|cfg| self.can_access_hive_bucket(cfg))
            .collect()
    }

    pub fn set_bucket_versioning(&self, name: &str, v: VersioningState) -> Result<()> {
        self.require_local_bucket_access(name)?;
        self.metadata.set_bucket_versioning(name, v)
    }

    pub fn set_bucket_encryption(&self, name: &str, e: EncryptionConfig) -> Result<()> {
        let cfg = self.require_local_bucket_access(name)?;
        if self.bucket_group(&cfg).is_some() && !e.enabled {
            return Err(S3FlyError::InvalidArgument("hive buckets require encryption".into()));
        }
        self.metadata.set_bucket_encryption(name, e)
    }

    pub fn set_bucket_lifecycle(&self, name: &str, rules: Vec<LifecycleRule>) -> Result<()> {
        self.require_local_bucket_access(name)?;
        self.metadata.set_bucket_lifecycle(name, rules)
    }

    pub fn set_bucket_tags(&self, name: &str, tags: BTreeMap<String, String>) -> Result<()> {
        self.require_local_bucket_access(name)?;
        self.metadata.set_bucket_tags(name, tags)
    }

    pub fn set_bucket_policy(&self, name: &str, policy: Option<String>) -> Result<()> {
        self.require_local_bucket_access(name)?;
        self.metadata.set_bucket_policy(name, policy)
    }

    pub fn set_bucket_cors(&self, name: &str, rules: Vec<CorsRule>) -> Result<()> {
        self.require_local_bucket_access(name)?;
        self.metadata.set_bucket_cors(name, rules)
    }

    // -------------------------------------------------------------------------
    // Core Data Plane: PUT (SSE-S3 + RS(k,m) + Parallel Swarm Scatter)
    // -------------------------------------------------------------------------

    pub async fn put_object(
        &self,
        bucket: &str,
        key: &str,
        data: Bytes,
        content_type: String,
        user_metadata: BTreeMap<String, String>,
        override_etag: Option<String>,
    ) -> Result<ObjectMetadata> {
        self.put_object_scoped(
            bucket,
            key,
            data,
            content_type,
            user_metadata,
            override_etag,
            None,
            None,
        )
        .await
    }

    /// Store an object in a specific storage lane (`Common`, `PrivateVault`, or `LocalOnly`)
    /// stamped with the uploader's Bee ID or Pollinator Pass ID.
    ///
    /// - `Common`: encrypted with Group Key, visible to all Colony Bees & Pollinators, synced to group.
    /// - `PrivateVault`: encrypted with uploader's Zero-Knowledge Personal Vault key, visible ONLY to
    ///   the uploader (never to Pollinators or other Bees!), yet RS shards replicate across group devices!
    /// - `LocalOnly`: encrypted locally, visible ONLY on this device, NEVER synced to remote peers!
    /// Instant local-first upload for interactive UIs (iPhone, Mac Desktop, Web UI):
    /// 1. Encrypts, erasure-encodes, commits locally to disk, and publishes local group metadata in < 30 ms.
    /// 2. Immediately returns `Ok(ObjectMetadata)` so the file appears instantly in the UI.
    /// 3. Spawns a maximum-bandwidth parallel burst replication task (LAN HTTP first, pooled
    ///    multiplexed `iroh` QUIC fallback) pushing all shards concurrently with live `ObjectSyncProgress`,
    ///    followed by background durability/placement rebalancing!
    #[allow(clippy::too_many_arguments)]
    pub async fn put_object_burst(
        self: &Arc<Self>,
        bucket: &str,
        key: &str,
        data: Bytes,
        content_type: String,
        user_metadata: BTreeMap<String, String>,
        override_etag: Option<String>,
        scope_override: Option<StorageVisibility>,
        viewer_opt: Option<&ViewerContext>,
    ) -> Result<ObjectMetadata> {
        let saved = self
            .put_object_scoped_inner(
                bucket,
                key,
                data,
                content_type,
                user_metadata,
                override_etag,
                scope_override,
                viewer_opt,
                false,
            )
            .await?;

        let bucket_cfg = self.require_local_bucket_access(bucket)?;
        if saved.storage_scope.replicates_to_group() && bucket_cfg.visibility.replicates_to_group() {
            let group_ids = self.groups.groups_for_bucket(bucket);
            if !group_ids.is_empty() {
                let shard_hashes = saved.all_shard_hashes();
                let sync_id = format!("{bucket}/{key}");
                let total_shards = shard_hashes.len().max(1);
                let total_bytes = saved.size;
                self.active_syncs.insert(
                    sync_id.clone(),
                    ObjectSyncProgress {
                        bucket: bucket.to_string(),
                        key: key.to_string(),
                        total_bytes,
                        shards_pushed: 0,
                        shards_total: total_shards,
                        peers_reached: 0,
                        fraction: 0.18,
                        stage: "burst_syncing".to_string(),
                        updated_at_ms: Utc::now().timestamp_millis(),
                    },
                );

                // Publish updated local metadata immediately so Bitfield is fresh
                let mut published_groups = Vec::new();
                for gid in group_ids {
                    if let Ok(published) = self.publish_group_metadata(&gid) {
                        published_groups.push(published);
                    }
                }

                // Maximum-bandwidth parallel burst replication + post-burst durability rebalance in background
                let hive_bg = Arc::clone(self);
                let b_owned = bucket.to_string();
                let k_owned = key.to_string();
                tokio::spawn(async move {
                    for published in &published_groups {
                        hive_bg
                            .push_shards_and_sync_group_tracked(
                                published,
                                &shard_hashes,
                                Some(&sync_id),
                            )
                            .await;
                    }
                    // Mark rebalancing phase, then let Cortex/Macrophage settle durability placement
                    if let Some(mut entry) = hive_bg.active_syncs.get_mut(&sync_id) {
                        entry.stage = "rebalancing".to_string();
                        entry.fraction = 0.94;
                        entry.updated_at_ms = Utc::now().timestamp_millis();
                    }
                    // Lightweight non-blocking durability rebalance check if multiple local/remote hosts exist
                    if hive_bg.list_nodes().len() > 2 {
                        let _ = hive_bg.migrate_from_aging_devices().await;
                    }
                    if let Some(mut entry) = hive_bg.active_syncs.get_mut(&sync_id) {
                        entry.stage = "synced".to_string();
                        entry.shards_pushed = entry.shards_total;
                        entry.fraction = 1.0;
                        entry.updated_at_ms = Utc::now().timestamp_millis();
                    }
                    tracing::debug!("burst sync + rebalance complete for {b_owned}/{k_owned}");
                });
            }
        }

        Ok(saved)
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn put_object_scoped(
        &self,
        bucket: &str,
        key: &str,
        data: Bytes,
        content_type: String,
        user_metadata: BTreeMap<String, String>,
        override_etag: Option<String>,
        scope_override: Option<StorageVisibility>,
        viewer_opt: Option<&ViewerContext>,
    ) -> Result<ObjectMetadata> {
        self.put_object_scoped_inner(
            bucket,
            key,
            data,
            content_type,
            user_metadata,
            override_etag,
            scope_override,
            viewer_opt,
            true,
        )
        .await
    }

    #[allow(clippy::too_many_arguments)]
    async fn put_object_scoped_inner(
        &self,
        bucket: &str,
        key: &str,
        data: Bytes,
        content_type: String,
        user_metadata: BTreeMap<String, String>,
        override_etag: Option<String>,
        scope_override: Option<StorageVisibility>,
        viewer_opt: Option<&ViewerContext>,
        await_peer_sync: bool,
    ) -> Result<ObjectMetadata> {
        let started = Instant::now();
        let bucket_cfg = self.require_local_bucket_access(bucket)?;
        let default_viewer = self.local_viewer();
        let viewer = viewer_opt.unwrap_or(&default_viewer);

        let effective_scope = scope_override.unwrap_or(bucket_cfg.visibility);

        // Enforce strict Pollinator permissions: guests may ONLY upload into allowed Common spaces!
        if viewer.role.is_pollinator() {
            if !viewer.can_upload_common {
                return Err(S3FlyError::AccessDenied(
                    "this Pollinator Pass has read-only access".into(),
                ));
            }
            if effective_scope != StorageVisibility::Common {
                return Err(S3FlyError::AccessDenied(
                    "Pollinator visitors can only upload into Common shared spaces".into(),
                ));
            }
            if !viewer.allowed_buckets.is_empty()
                && !viewer.allowed_buckets.iter().any(|b| b == bucket)
            {
                return Err(S3FlyError::AccessDenied(format!(
                    "this Pollinator Pass does not grant access to space '{bucket}'"
                )));
            }
        }

        let version_id = match bucket_cfg.versioning {
            VersioningState::Enabled => Uuid::new_v4().to_string(),
            _ => "null".to_string(),
        };

        let original_size = data.len() as u64;
        let profile = bucket_cfg.erasure_profile;
        let is_vault = effective_scope.is_private_vault();
        let enc_enabled = bucket_cfg.encryption.enabled
            || is_vault || self.bucket_group(&bucket_cfg).is_some();
        let (vault_owner_id, encrypted_key_b64, encrypted_key_nonce) = if is_vault {
            let v = self.personal_vault.read();
            let (ek, en) = v.encrypt_key(bucket, key)?;
            (Some(v.owner_id().to_string()), Some(ek), Some(en))
        } else {
            (None, None, None)
        };
        let key_epoch = self.active_group_epoch(&bucket_cfg, effective_scope);
        let sse_key = self.sse_key_for_scope_and_epoch(bucket, effective_scope, key_epoch)?;
        let etag = match override_etag {
            Some(e) => e,
            None => {
                let d_md5 = data.clone();
                tokio::task::spawn_blocking(move || md5_etag(&d_md5))
                    .await
                    .map_err(|e| S3FlyError::Internal(format!("etag task failed: {e}")))?
            }
        };

        let all_nodes = self.storage_nodes_for_write(&bucket_cfg, effective_scope);
        let eligible_count = all_nodes.iter().filter(|n| n.is_storage_eligible()).count();
        let prev_writes = self
            .metadata
            .get_object_meta(bucket, key, None)
            .map(|m| m.write_count)
            .unwrap_or(0)
            .saturating_add(1);
        let hybrid = select_hybrid_strategy(
            key,
            &content_type,
            original_size,
            effective_scope,
            eligible_count,
            0,
            prev_writes,
            0.0,
        );

        // Vault-scoped FastCDC deduplication analysis (strictly isolated per vault/lane!)
        // Skip slow CPU-heavy fine-grain dedup & deflate on already-compressed media (JPEG/HEIC/PNG/MP4/MOV)
        // so photo/video uploads on iPhone & Mac commit in < 30 ms!
        let already_compressed_media = is_already_compressed_media(key, &content_type);
        let dedup_scope = if is_vault {
            vault_owner_id.clone().unwrap_or_else(|| "vault".into())
        } else {
            format!("lane:{}", effective_scope.label())
        };
        let dedup_chunks =
            if hybrid.enable_dedup && !already_compressed_media && data.len() >= 16 * 1024 {
                let dedup_secret = if is_vault {
                    self.personal_vault.read().recovery_phrase().as_bytes().to_vec()
                } else {
                    self.peer_auth.key_bytes().to_vec()
                };
                let dedup_key = derive_vault_dedup_key(&dedup_secret, &dedup_scope);
                let known = self.dedup_index.known_chunks(&dedup_scope);
                let plan = plan_vault_dedup(&data, &dedup_key, &known, FastCdcConfig::fine());
                plan.chunks
            } else {
                Vec::new()
            };

        let stripe_len = self.stripe_size();
        // Compression-before-encryption for single-stripe compressible payloads
        let (stored_bytes, compression_codec, comp_saved) = if hybrid.enable_compression
            && !already_compressed_media
            && data.len() <= stripe_len
        {
            let comp = compress_before_encrypt(&data, &content_type, key);
            let saved = comp.saved_bytes() as u64;
            if saved > 0 {
                self.total_compression_saved_bytes
                    .fetch_add(saved, Ordering::Relaxed);
            }
            (Bytes::from(comp.data), comp.codec, saved)
        } else {
            (data.clone(), CompressionCodec::None, 0u64)
        };

        if !dedup_chunks.is_empty() || comp_saved > 0 {
            self.dedup_index
                .record_object_dedup(&dedup_scope, &dedup_chunks, original_size, comp_saved);
        }

        let stripe_lrc_profile = if self.cortex.targets().prefer_lrc {
            hybrid.strategy.to_lrc_profile().filter(|lrc| {
                lrc.data_shards == profile.data_shards
                    && lrc.total_shards() == profile.total_shards()
                    && lrc.validate().is_ok()
            })
        } else {
            None
        };

        let mut stripes = Vec::new();
        let mut stripe_roots = Vec::new();
        let mut total_encoded_len = 0usize;

        if stored_bytes.is_empty() {
            let st = self
                .encode_and_scatter_stripe(
                    bucket,
                    key,
                    &version_id,
                    0,
                    0,
                    Vec::new(),
                    profile,
                    stripe_lrc_profile,
                    enc_enabled,
                    sse_key.clone(),
                    &all_nodes,
                )
                .await?;
            total_encoded_len += st.encoded_len;
            stripe_roots.push(st.blake3_root.clone());
            stripes.push(st);
        } else {
            let mut offset = 0usize;
            let mut stripe_idx = 0usize;
            while offset < stored_bytes.len() {
                let end = (offset + stripe_len).min(stored_bytes.len());
                let slice = stored_bytes.slice(offset..end).to_vec();
                let st = self
                    .encode_and_scatter_stripe(
                        bucket,
                        key,
                        &version_id,
                        stripe_idx,
                        offset as u64,
                        slice,
                        profile,
                        stripe_lrc_profile,
                        enc_enabled,
                        sse_key.clone(),
                        &all_nodes,
                    )
                    .await?;
                total_encoded_len += st.encoded_len;
                stripe_roots.push(st.blake3_root.clone());
                stripes.push(st);
                offset = end;
                stripe_idx += 1;
            }
        }

        let primary_shards = stripes
            .first()
            .map(|s| s.shards.clone())
            .unwrap_or_default();
        let primary_nonce = stripes.first().and_then(|s| s.sse_nonce.clone());
        let obj_root = if stripe_roots.len() == 1 {
            stripe_roots[0].clone()
        } else {
            merkle_root(&stripe_roots)
        };
        let now = Utc::now();
        let hlc = self.metadata.tick_hlc(&self.local_node_id);
        let signed = SignedManifest::sign(
            &self.signing_key,
            &self.local_node_id,
            bucket,
            key,
            &version_id,
            &obj_root,
            key_epoch,
            hlc.physical_ms,
            hybrid.strategy.label(),
        );

        let meta = ObjectMetadata {
            bucket: bucket.to_string(),
            key: key.to_string(),
            version_id: version_id.clone(),
            revision_id: Uuid::new_v4().to_string(),
            encryption_version_id: Some(version_id.clone()),
            is_delete_marker: false,
            is_latest: true,
            size: original_size,
            etag,
            content_type,
            blake3_root: obj_root,
            user_metadata,
            tags: BTreeMap::new(),
            storage_class: "STANDARD".to_string(),
            encrypted: enc_enabled,
            sse_nonce: primary_nonce,
            created_at: now,
            erasure_profile: profile,
            encoded_payload_len: total_encoded_len,
            shards: primary_shards,
            stripes,
            hlc,
            key_epoch,
            access_count: 0,
            last_accessed: now,
            storage_scope: effective_scope,
            uploaded_by_id: viewer.bee_id.clone(),
            uploaded_by_name: viewer.display_name.clone(),
            uploaded_from_device: self.local_device_label(),
            vault_owner_id,
            encrypted_key_b64,
            encrypted_key_nonce,
            redundancy_strategy: Some(hybrid.strategy),
            object_class: Some(hybrid.object_class),
            compression: compression_codec,
            original_uncompressed_size: original_size,
            dedup_chunks,
            manifest_signature_hex: Some(signed.signature_hex),
            manifest_signer_pubkey_hex: Some(signed.signer_pubkey_hex),
            write_count: prev_writes,
        };

        let saved = self.metadata.put_object_meta(meta)?;
        // Warm L1 cache for objects <= 16 MiB so large uploads never thrash memory
        if data.len() <= 16 * 1024 * 1024 {
            let ckey = HotCache::make_key(bucket, key, &saved.effective_revision_id());
            self.cache.insert(ckey, data);
        }
        // Automatically update BitTorrent MetadataTorrent & push RS shards to connected group peers
        // ONLY for Common & PrivateVault objects (NEVER for LocalOnly!)
        if await_peer_sync
            && effective_scope.replicates_to_group()
            && bucket_cfg.visibility.replicates_to_group()
        {
            let shard_hashes = saved.all_shard_hashes();
            for gid in self.groups.groups_for_bucket(bucket) {
                if let Ok(published) = self.publish_group_metadata(&gid) {
                    self.push_shards_and_sync_group(&published, &shard_hashes)
                        .await;
                }
            }
        }
        self.latency
            .record_write(started.elapsed().as_secs_f64() * 1000.0);
        Ok(saved)
    }

    /// Encode (AES-256-GCM + `LRC(k,l,g)` or `RS(k,m)`) and parallel-scatter a single bounded
    /// stripe (default 4 MiB).
    #[allow(clippy::too_many_arguments)]
    async fn encode_and_scatter_stripe(
        &self,
        bucket: &str,
        key: &str,
        version_id: &str,
        stripe_index: usize,
        plaintext_offset: u64,
        plaintext_chunk: Vec<u8>,
        profile: ErasureProfile,
        lrc_profile: Option<LrcProfile>,
        enc_enabled: bool,
        sse_key: SseKey,
        all_nodes: &[NodeInfo],
    ) -> Result<StripeDescriptor> {
        let plaintext_len = plaintext_chunk.len();
        let aad = format!("{bucket}/{key}/{version_id}#s={stripe_index}");

        let (sse_nonce, shards_vec, shard_hashes, stripe_root, encoded_len) =
            tokio::task::spawn_blocking(move || {
                let (payload_to_encode, sse_nonce) = if enc_enabled {
                    let (ct, nonce) = sse_key.encrypt(aad.as_bytes(), &plaintext_chunk)?;
                    (ct, Some(nonce))
                } else {
                    (plaintext_chunk, None)
                };
                if let Some(lrc) = lrc_profile {
                    let encoded = lrc::encode_lrc(lrc, &payload_to_encode)?;
                    Ok::<_, S3FlyError>((
                        sse_nonce,
                        encoded.shards,
                        encoded.shard_hashes,
                        encoded.merkle_root,
                        encoded.original_size,
                    ))
                } else {
                    let encoded = erasure::encode(profile, &payload_to_encode)?;
                    Ok::<_, S3FlyError>((
                        sse_nonce,
                        encoded.shards,
                        encoded.shard_hashes,
                        encoded.blake3_root,
                        encoded.original_len,
                    ))
                }
            })
            .await
            .map_err(|e| S3FlyError::Internal(format!("stripe encoding task failed: {e}")))??;

        let placement_key = format!("{bucket}/{key}#{version_id}#s={stripe_index}");
        let target_avail = self.cortex.targets().min_read_availability;
        let selected = select_availability_aware_nodes(
            &placement_key,
            all_nodes,
            profile.data_shards,
            profile.total_shards(),
            target_avail,
            false,
        );
        let selected = if selected.is_empty() {
            select_placement_nodes(&placement_key, all_nodes, profile.total_shards())
        } else {
            selected
        };
        if selected.is_empty() {
            return Err(S3FlyError::QuorumUnavailable(
                "no storage-eligible alive hosts available in hive".into(),
            ));
        }

        let mut futs = FuturesUnordered::new();
        let mut shard_descriptors = vec![None; profile.total_shards()];

        for (idx, shard_bytes) in shards_vec.into_iter().enumerate() {
            let target_node = &selected[idx % selected.len()];
            let node_id = target_node.id.clone();
            let hash = shard_hashes[idx].clone();
            let shard_len = shard_bytes.len();
            let peer = self
                .peers
                .get(&node_id)
                .map(|p| p.value().clone())
                .ok_or_else(|| S3FlyError::Internal(format!("missing peer handle {node_id}")))?;

            futs.push(tokio::spawn(async move {
                let res = peer.put_shard(&hash, &shard_bytes).await;
                (idx, node_id, hash, shard_len, res)
            }));
        }

        let mut successes = 0usize;
        while let Some(joined) = futs.next().await {
            let (idx, node_id, hash, shard_len, res) =
                joined.map_err(|e| S3FlyError::Internal(e.to_string()))?;
            match res {
                Ok(rtt_ms) => {
                    successes += 1;
                    self.update_peer_rtt(&node_id, rtt_ms, true);
                    shard_descriptors[idx] = Some(ShardDescriptor {
                        index: idx,
                        is_parity: idx >= profile.data_shards,
                        blake3_hash: hash,
                        size: shard_len,
                        assigned_nodes: vec![node_id],
                    });
                }
                Err(e) => {
                    tracing::warn!("stripe {stripe_index} shard {idx} write to {node_id} failed: {e}");
                    self.update_peer_rtt(&node_id, 500.0, false);
                    shard_descriptors[idx] = Some(ShardDescriptor {
                        index: idx,
                        is_parity: idx >= profile.data_shards,
                        blake3_hash: hash,
                        size: shard_len,
                        assigned_nodes: Vec::new(),
                    });
                }
            }
        }

        if successes < profile.data_shards {
            return Err(S3FlyError::QuorumUnavailable(format!(
                "write quorum failed on stripe {stripe_index}: only {successes}/{} shards persisted",
                profile.data_shards
            )));
        }

        Ok(StripeDescriptor {
            index: stripe_index,
            plaintext_offset,
            plaintext_len,
            encoded_len,
            sse_nonce,
            blake3_root: stripe_root,
            shards: shard_descriptors.into_iter().flatten().collect(),
            lrc_profile,
        })
    }

    // -------------------------------------------------------------------------
    // Core Data Plane: GET & O(1) Stripe-Selective Range Reads
    // -------------------------------------------------------------------------

    pub async fn get_object(
        self: &Arc<Self>,
        bucket: &str,
        key: &str,
        version_id: Option<&str>,
    ) -> Result<(ObjectMetadata, Bytes)> {
        let viewer = self.local_viewer();
        self.get_object_for_viewer(bucket, key, version_id, &viewer)
            .await
    }

    /// O(1) Stripe-Selective Byte-Range Read (`[start..=end_inclusive]`):
    /// for multi-stripe objects (4 MiB stripes), fetches & decrypts ONLY the stripe(s) overlapping
    /// the requested byte range instead of reconstructing the entire file!
    /// Returns `(metadata, slice_bytes, stripes_decoded)`.
    pub async fn get_object_range_for_viewer(
        self: &Arc<Self>,
        bucket: &str,
        key: &str,
        version_id: Option<&str>,
        start: u64,
        end_inclusive: u64,
        viewer: &ViewerContext,
    ) -> Result<(ObjectMetadata, Bytes, usize)> {
        let started = Instant::now();
        let meta = self.metadata.get_object_meta(bucket, key, version_id)?;
        self.enforce_viewer_read_boundary(&meta, viewer)?;

        if meta.size == 0 || start >= meta.size || start > end_inclusive {
            return Err(S3FlyError::InvalidRange(format!(
                "bytes={start}-{end_inclusive} out of range for size {}",
                meta.size
            )));
        }
        let clamped_end = end_inclusive.min(meta.size - 1);

        // Fast path: L1 Hot Cache hit
        let cache_key = HotCache::make_key(bucket, key, &meta.effective_revision_id());
        if let Some(cached) = self.cache.get(&cache_key) {
            self.latency
                .record_read(started.elapsed().as_secs_f64() * 1000.0);
            let slice = cached.slice(start as usize..=clamped_end as usize);
            return Ok((meta, slice, 0));
        }

        if !meta.is_striped() || meta.compression != CompressionCodec::None {
            let (m, full) = self
                .get_object_for_viewer(bucket, key, version_id, viewer)
                .await?;
            let slice = full.slice(start as usize..=clamped_end as usize);
            return Ok((m, slice, 1));
        }

        let target_stripes = meta.stripes_for_range(start, clamped_end);
        let stripes_decoded = target_stripes.len();
        let resolved_key = self.resolve_readable_key(&meta.bucket, &meta);
        let sse_key = self.sse_key_for_object(&meta)?;
        let mut out = Vec::with_capacity((clamped_end - start + 1) as usize);
        let mut any_corrupt = false;

        for stripe in target_stripes {
            let (plain, corrupt) = self
                .decode_single_stripe(&meta, stripe, &resolved_key, &sse_key)
                .await?;
            if corrupt {
                any_corrupt = true;
            }
            let st_start = stripe.plaintext_offset;
            let st_end = st_start + (plain.len().saturating_sub(1) as u64);
            let local_from = start.saturating_sub(st_start) as usize;
            let local_to = (clamped_end.min(st_end) - st_start) as usize;
            if local_from <= local_to && local_to < plain.len() {
                out.extend_from_slice(&plain[local_from..=local_to]);
            }
        }

        self.latency
            .record_read(started.elapsed().as_secs_f64() * 1000.0);
        if any_corrupt {
            let org = Arc::clone(self);
            tokio::spawn(async move {
                let _ = org.heal_swarm().await;
            });
        }
        Ok((meta, Bytes::from(out), stripes_decoded))
    }

    fn enforce_viewer_read_boundary(
        &self,
        meta: &ObjectMetadata,
        viewer: &ViewerContext,
    ) -> Result<()> {
        self.require_local_object_access(meta)?;
        if !viewer.can_view_object(meta) {
            return Err(S3FlyError::AccessDenied(match meta.storage_scope {
                StorageVisibility::PrivateVault => {
                    "zero-knowledge private file — only visible & decryptable by its uploader"
                        .into()
                }
                StorageVisibility::LocalOnly => {
                    "local-only file — restricted to the host device owner".into()
                }
                StorageVisibility::Common => {
                    "this Pollinator Pass does not grant access to this space".into()
                }
            }));
        }
        if let Some(owner) = &meta.vault_owner_id {
            if owner != &self.vault_owner_id() {
                return Err(S3FlyError::AccessDenied(
                    "zero-knowledge private vault object — owned by another member's personal key"
                        .into(),
                ));
            }
        }
        Ok(())
    }

    /// Fetch the minimum decodable quorum of BLAKE3-verified shards using speculative hedged
    /// fanout (`k + hedged_fanout`), backed by `tokio::task::JoinSet` so slow straggler tasks
    /// are **aborted immediately** the instant quorum arrives (never detached/leaked).
    async fn fetch_quorum_shards(
        &self,
        shards: &[ShardDescriptor],
        profile: ErasureProfile,
        lrc_profile: Option<LrcProfile>,
        stripe_index_for_log: Option<usize>,
        hedged_fanout: usize,
    ) -> ShardFetchOutcome {
        let total_shards = shards.len();

        let mut shard_candidates: Vec<(usize, String, PeerHandle, f64)> = Vec::new();
        for shard in shards {
            let mut best_peer: Option<(PeerHandle, f64)> = None;
            for nid in &shard.assigned_nodes {
                if let Some(p) = self.peers.get(nid) {
                    let info = &p.info;
                    let trust = self.immune.trust_of(&info.id);
                    if info.state == NodeState::Alive && !self.immune.is_quarantined(&info.id) {
                        // For LRC stripes, gently prefer systematic data shards (zero-math read)
                        // and local XOR parities over global RS parities when peers have comparable
                        // health/RTT; slow (>20 ms) or degraded peers are still demoted by RTT/trust.
                        let tier_weight = if let Some(lrc) = lrc_profile {
                            if shard.index < lrc.data_shards {
                                1.40
                            } else if shard.index < lrc.global_parity_start() {
                                1.20
                            } else {
                                1.00
                            }
                        } else {
                            1.00
                        };
                        let score = trust / (1.0 + info.ewma_rtt_ms / 10.0)
                            * (0.4 + 0.6 * info.pheromone_score)
                            * tier_weight;
                        if best_peer.as_ref().map(|(_, s)| score > *s).unwrap_or(true) {
                            best_peer = Some((p.value().clone(), score));
                        }
                    }
                }
            }
            if let Some((peer, score)) = best_peer {
                shard_candidates.push((shard.index, shard.blake3_hash.clone(), peer, score));
            }
        }
        shard_candidates.sort_by(|a, b| {
            b.3.total_cmp(&a.3).then_with(|| {
                let a_is_data = a.0 < profile.data_shards;
                let b_is_data = b.0 < profile.data_shards;
                b_is_data.cmp(&a_is_data).then_with(|| a.0.cmp(&b.0))
            })
        });

        let mut collected: Vec<Option<Vec<u8>>> = vec![None; total_shards];
        let mut present = vec![false; total_shards];
        let mut valid_count = 0usize;
        let mut shards_fetched = 0usize;
        let mut remaining_candidates = shard_candidates;
        let mut in_flight = JoinSet::new();
        let has_injected_delays = !self.peer_read_delays_ms.is_empty();

        let pick_next_candidate =
            |candidates: &mut Vec<(usize, String, PeerHandle, f64)>, present: &[bool]| {
                if candidates.is_empty() {
                    return None;
                }
                if let Some(lrc) = lrc_profile {
                    // 1. If a local group has at least one missing data shard, prioritize its
                    //    local parity (when we are already fetching beyond the initial data set
                    //    or filling a replacement slot) and never waste I/O on a redundant local
                    //    parity whose group data shards are already complete.
                    if let Some(pos) = candidates.iter().position(|(idx, _, _, _)| {
                        *idx >= lrc.data_shards
                            && *idx < lrc.global_parity_start()
                            && lrc
                                .local_group_members(*idx - lrc.data_shards)
                                .iter()
                                .any(|&m| !present[m])
                            && present[..lrc.data_shards].iter().any(|&p| p)
                    }) {
                        return Some(candidates.remove(pos));
                    }
                    // 2. Skip any local parity whose entire local group is already present.
                    if let Some(pos) = candidates.iter().position(|(idx, _, _, _)| {
                        if *idx >= lrc.data_shards && *idx < lrc.global_parity_start() {
                            lrc.local_group_members(*idx - lrc.data_shards)
                                .iter()
                                .any(|&m| !present[m])
                        } else {
                            true
                        }
                    }) {
                        return Some(candidates.remove(pos));
                    }
                }
                Some(candidates.remove(0))
            };

        let spawn_next = |set: &mut JoinSet<_>,
                          candidates: &mut Vec<(usize, String, PeerHandle, f64)>,
                          present: &[bool]|
         -> bool {
            let Some((idx, hash, peer, _)) = pick_next_candidate(candidates, present) else {
                return false;
            };
            let delay_ms = if has_injected_delays {
                self.peer_read_delays_ms
                    .get(&peer.info.id)
                    .map(|d| *d)
                    .unwrap_or(0)
            } else {
                0
            };
            // Enter the RAII guard BEFORE spawning so even if `abort_all()` cancels the task
            // before Tokio's first poll, dropping the future always decrements the counter.
            let guard = InFlightGuard::enter(Arc::clone(&self.in_flight_shard_reads));
            set.spawn(async move {
                let _guard = guard;
                if delay_ms > 0 {
                    tokio::time::sleep(Duration::from_millis(delay_ms)).await;
                }
                let res = peer.get_shard_raw(&hash).await;
                (idx, hash, peer.info.id.clone(), res)
            });
            true
        };

        let target_in_flight = |valid_count: usize, decodable: bool| -> usize {
            if decodable {
                0
            } else {
                // Only keep `(remaining_needed + hedged_fanout)` fetches in flight at once.
                // When `hedged_fanout == 0`, healthy reads never launch speculative extra shards;
                // if an LRC stripe has `>= k` shards that are linearly dependent (e.g., all of
                // group 0 + L0), `.max(1)` still requests additional independent shards.
                let remaining_needed = profile.data_shards.saturating_sub(valid_count).max(1);
                (remaining_needed + hedged_fanout).min(total_shards)
            }
        };

        while in_flight.len() < target_in_flight(valid_count, false)
            && spawn_next(&mut in_flight, &mut remaining_candidates, &present)
        {}

        let is_decodable = |present: &[bool], valid_count: usize| -> bool {
            if let Some(lrc) = lrc_profile {
                lrc::can_decode_lrc(lrc, present)
            } else {
                valid_count >= profile.data_shards
            }
        };

        let mut detected_corruption = false;
        while let Some(joined) = in_flight.join_next().await {
            if let Ok((idx, expected_hash, node_id, res)) = joined {
                shards_fetched += 1;
                if let Ok((Some(bytes), rtt_ms)) = res {
                    if blake3_hex(&bytes) == expected_hash {
                        self.immune.record_valid_shard(&node_id);
                        self.update_peer_rtt(&node_id, rtt_ms, true);
                        if collected[idx].is_none() {
                            collected[idx] = Some(bytes);
                            present[idx] = true;
                            valid_count += 1;
                        }
                        if is_decodable(&present, valid_count) {
                            let cancelled = in_flight.len() as u64;
                            in_flight.abort_all();
                            if cancelled > 0 {
                                self.hedged_reads_cancelled
                                    .fetch_add(cancelled, Ordering::Relaxed);
                            }
                            break;
                        }
                    } else {
                        detected_corruption = true;
                        let (new_trust, quarantined) =
                            self.immune.record_corrupted_shard(&node_id, &expected_hash);
                        self.update_peer_trust(&node_id, new_trust, quarantined);
                        if let Some(st_idx) = stripe_index_for_log {
                            self.emit_event(
                                if quarantined {
                                    OrganismEventKind::ByzantineQuarantine
                                } else {
                                    OrganismEventKind::BitRotDetected
                                },
                                &node_id,
                                format!(
                                    "Shard {}.. (stripe {st_idx}) failed BLAKE3 on {node_id} (trust={new_trust:.2}); bypassing via erasure quorum",
                                    &expected_hash[..8],
                                ),
                            );
                        }
                    }
                } else {
                    self.update_peer_rtt(&node_id, 250.0, false);
                }
            }

            let decodable = is_decodable(&present, valid_count);
            while !decodable
                && in_flight.len() < target_in_flight(valid_count, false)
                && spawn_next(&mut in_flight, &mut remaining_candidates, &present)
            {}
        }

        ShardFetchOutcome {
            collected,
            detected_corruption,
            shards_fetched,
        }
    }

    async fn decode_single_stripe(
        &self,
        meta: &ObjectMetadata,
        stripe: &StripeDescriptor,
        resolved_key: &str,
        sse_key: &SseKey,
    ) -> Result<(Vec<u8>, bool)> {
        let profile = meta.erasure_profile;
        let genome = self.cortex.genome();
        let fetch = self
            .fetch_quorum_shards(
                &stripe.shards,
                profile,
                stripe.lrc_profile,
                Some(stripe.index),
                genome.hedged_read_fanout,
            )
            .await;

        let expected_hashes: Vec<String> = stripe
            .shards
            .iter()
            .map(|s| s.blake3_hash.clone())
            .collect();
        let encoded_len = stripe.encoded_len;
        let is_encrypted = meta.encrypted;
        let sse_nonce = stripe.sse_nonce.clone();
        let lrc_profile = stripe.lrc_profile;
        let aad = format!(
            "{}/{}/{}#s={}",
            meta.bucket,
            resolved_key,
            meta.aad_version_id(),
            stripe.index
        );
        let key_c = sse_key.clone();
        let collected = fetch.collected;

        let plaintext = tokio::task::spawn_blocking(move || {
            let raw_bytes = if let Some(lrc) = lrc_profile {
                lrc::decode_lrc(lrc, collected, encoded_len)?.data
            } else {
                erasure::decode(profile, encoded_len, collected, Some(&expected_hashes))?.data
            };
            if is_encrypted {
                let nonce = sse_nonce
                    .as_deref()
                    .ok_or_else(|| S3FlyError::Crypto("missing stripe SSE nonce".into()))?;
                key_c.decrypt(aad.as_bytes(), &raw_bytes, nonce)
            } else {
                Ok(raw_bytes)
            }
        })
        .await
        .map_err(|e| S3FlyError::Internal(format!("stripe decode task failed: {e}")))??;

        Ok((plaintext, fetch.detected_corruption))
    }

    pub async fn get_object_for_viewer(
        self: &Arc<Self>,
        bucket: &str,
        key: &str,
        version_id: Option<&str>,
        viewer: &ViewerContext,
    ) -> Result<(ObjectMetadata, Bytes)> {
        let started = Instant::now();
        let meta = self.metadata.get_object_meta(bucket, key, version_id)?;
        self.enforce_viewer_read_boundary(&meta, viewer)?;

        let cache_key = HotCache::make_key(bucket, key, &meta.effective_revision_id());
        let hits = self
            .metadata
            .record_object_access(bucket, key, &meta.version_id);

        // Fast Path 1: L1 Hot Cache (microsecond latency!)
        if let Some(cached) = self.cache.get(&cache_key) {
            self.latency.record_read(started.elapsed().as_secs_f64() * 1000.0);
            self.maybe_trigger_viral_mitosis(&meta, hits).await;
            return Ok((meta, cached));
        }

        // Fast Path 2 (Modern 4 MiB Striped Objects): reconstruct & decrypt stripe-by-stripe
        if meta.is_striped() {
            let resolved_key = self.resolve_readable_key(&meta.bucket, &meta);
            let sse_key = self.sse_key_for_object(&meta)?;
            let mut combined = Vec::with_capacity(meta.size as usize);
            let mut detected_corruption = false;
            for stripe in &meta.stripes {
                let (plain, corrupt) = self
                    .decode_single_stripe(&meta, stripe, &resolved_key, &sse_key)
                    .await?;
                if corrupt {
                    detected_corruption = true;
                }
                combined.extend_from_slice(&plain);
            }
            let restored = if meta.compression != CompressionCodec::None {
                decompress_after_decrypt(&combined, meta.compression)?
            } else {
                combined
            };
            let bytes = Bytes::from(restored);
            if bytes.len() <= 16 * 1024 * 1024 {
                self.cache.insert(cache_key, bytes.clone());
            }
            self.latency.record_read(started.elapsed().as_secs_f64() * 1000.0);
            if detected_corruption {
                let org = Arc::clone(self);
                tokio::spawn(async move {
                    let _ = org.heal_swarm().await;
                });
            }
            self.maybe_trigger_viral_mitosis(&meta, hits).await;
            return Ok((meta, bytes));
        }

        // Legacy single-block fallback for pre-striped objects migrated from catalog.json
        let legacy_stripe = StripeDescriptor {
            index: 0,
            plaintext_offset: 0,
            plaintext_len: meta.size as usize,
            encoded_len: meta.encoded_payload_len,
            sse_nonce: meta.sse_nonce.clone(),
            blake3_root: meta.blake3_root.clone(),
            shards: meta.shards.clone(),
            lrc_profile: None,
        };
        let profile = meta.erasure_profile;
        let genome = self.cortex.genome();
        let fetch = self
            .fetch_quorum_shards(
                &legacy_stripe.shards,
                profile,
                None,
                None,
                genome.hedged_read_fanout,
            )
            .await;
        let collected = fetch.collected;
        let detected_corruption = fetch.detected_corruption;

        let expected_hashes: Vec<String> = meta.shards.iter().map(|s| s.blake3_hash.clone()).collect();
        let encoded_len = meta.encoded_payload_len;
        let is_encrypted = meta.encrypted;
        let sse_nonce = meta.sse_nonce.clone();
        let resolved_key = self.resolve_readable_key(&meta.bucket, &meta);
        let aad = format!("{}/{}/{}", meta.bucket, resolved_key, meta.aad_version_id());
        let sse_key = self.sse_key_for_object(&meta)?;

        let plaintext = tokio::task::spawn_blocking(move || {
            let outcome = erasure::decode(
                profile,
                encoded_len,
                collected,
                Some(&expected_hashes),
            )?;
            if is_encrypted {
                let nonce = sse_nonce
                    .as_deref()
                    .ok_or_else(|| S3FlyError::Crypto("missing SSE nonce".into()))?;
                sse_key.decrypt(aad.as_bytes(), &outcome.data, nonce)
            } else {
                Ok(outcome.data)
            }
        })
        .await
        .map_err(|e| S3FlyError::Internal(format!("decode task failed: {e}")))??;

        let bytes = Bytes::from(plaintext);
        if bytes.len() <= 16 * 1024 * 1024 {
            self.cache.insert(cache_key, bytes.clone());
        }
        self.latency.record_read(started.elapsed().as_secs_f64() * 1000.0);

        if detected_corruption {
            let org = Arc::clone(self);
            tokio::spawn(async move {
                let _ = org.heal_swarm().await;
            });
        }

        self.maybe_trigger_viral_mitosis(&meta, hits).await;
        Ok((meta, bytes))
    }

    pub async fn copy_object(
        self: &Arc<Self>,
        src_bucket: &str,
        src_key: &str,
        dst_bucket: &str,
        dst_key: &str,
    ) -> Result<ObjectMetadata> {
        let (src_meta, bytes) = self.get_object(src_bucket, src_key, None).await?;
        self.put_object(
            dst_bucket,
            dst_key,
            bytes,
            src_meta.content_type,
            src_meta.user_metadata,
            None,
        )
        .await
    }

    pub fn head_object(
        &self,
        bucket: &str,
        key: &str,
        version_id: Option<&str>,
    ) -> Result<ObjectMetadata> {
        self.require_local_bucket_access(bucket)?;
        let object = self.metadata.get_object_meta(bucket, key, version_id)?;
        self.require_local_object_access(&object)?;
        Ok(object)
    }

    pub fn delete_object(
        &self,
        bucket: &str,
        key: &str,
        version_id: Option<&str>,
        client_id: &str,
    ) -> Result<(bool, Option<String>)> {
        self.require_local_bucket_access(bucket)?;
        if let Ok(object) = self.metadata.get_object_meta(bucket, key, version_id) {
            self.require_local_object_access(&object)?;
        }
        let shield_triggered = self.immune.evaluate_delete_burst(bucket, client_id);
        if shield_triggered {
            self.emit_event(
                OrganismEventKind::RansomwareShield,
                &self.local_node_id,
                format!(
                    "Ransomware mass-delete shield activated on bucket '{bucket}' for client {client_id} — preserving data via soft DeleteMarker"
                ),
            );
        }
        self.cache.invalidate_prefix(&format!("{bucket}/{key}#"));
        let res = self.metadata.delete_object_for_node(
            bucket,
            key,
            version_id,
            shield_triggered,
            &self.local_node_id,
        )?;
        for gid in self.groups.groups_for_bucket(bucket) {
            let _ = self.publish_group_metadata(&gid);
        }
        Ok(res)
    }

    pub fn list_objects_v2(
        &self,
        bucket: &str,
        prefix: &str,
        delimiter: Option<&str>,
        max_keys: usize,
        continuation_token: Option<&str>,
    ) -> Result<ListObjectsResult> {
        let cfg = self.require_local_bucket_access(bucket)?;
        let has_group = self.bucket_group(&cfg).is_some();
        self.metadata.list_objects_v2_where(
            bucket, prefix, delimiter, max_keys, continuation_token,
            |object| has_group || object.storage_scope != StorageVisibility::Common || object.key_epoch == 0,
        )
    }

    pub fn list_object_versions(&self, bucket: &str, prefix: &str) -> Result<Vec<ObjectMetadata>> {
        self.require_local_bucket_access(bucket)?;
        Ok(self.metadata.list_object_versions(bucket, prefix)?
            .into_iter().filter(|object| self.can_access_hive_object(object)).collect())
    }

    pub fn set_object_tags(
        &self,
        bucket: &str,
        key: &str,
        version_id: Option<&str>,
        tags: BTreeMap<String, String>,
    ) -> Result<()> {
        self.head_object(bucket, key, version_id)?;
        self.metadata.set_object_tags(bucket, key, version_id, tags)
    }

    // -------------------------------------------------------------------------
    // Multipart Upload APIs
    // -------------------------------------------------------------------------

    pub fn create_multipart_upload(
        &self,
        bucket: &str,
        key: &str,
        content_type: String,
        user_metadata: BTreeMap<String, String>,
    ) -> Result<MultipartUpload> {
        self.require_local_bucket_access(bucket)?;
        self.metadata.create_multipart_upload(bucket, key, content_type, user_metadata)
    }

    pub fn upload_part(
        &self,
        upload_id: &str,
        part_number: u32,
        data: &[u8],
    ) -> Result<MultipartPart> {
        self.get_multipart_upload(upload_id)?;
        self.metadata.put_multipart_part(upload_id, part_number, data)
    }

    /// Zero-OOM Streaming Multipart Complete: reads part files directly from disk into a bounded
    /// `stripe_size` (4 MiB) buffer and encrypts + RS-scatters one stripe at a time without ever
    /// concatenating a multi-gigabyte upload into RAM!
    pub async fn complete_multipart_upload(
        &self,
        upload_id: &str,
        parts: &[(u32, String)],
    ) -> Result<ObjectMetadata> {
        let started = Instant::now();
        let (upload, part_paths, final_etag) =
            self.metadata.prepare_multipart_stream(upload_id, parts)?;
        let bucket_cfg = self.require_local_bucket_access(&upload.bucket)?;
        let viewer = self.local_viewer();
        let effective_scope = bucket_cfg.visibility;
        let version_id = match bucket_cfg.versioning {
            VersioningState::Enabled => Uuid::new_v4().to_string(),
            _ => "null".to_string(),
        };
        let profile = bucket_cfg.erasure_profile;
        let is_vault = effective_scope.is_private_vault();
        let enc_enabled = bucket_cfg.encryption.enabled
            || is_vault || self.bucket_group(&bucket_cfg).is_some();
        let (vault_owner_id, encrypted_key_b64, encrypted_key_nonce) = if is_vault {
            let v = self.personal_vault.read();
            let (ek, en) = v.encrypt_key(&upload.bucket, &upload.key)?;
            (Some(v.owner_id().to_string()), Some(ek), Some(en))
        } else {
            (None, None, None)
        };
        let key_epoch = self.active_group_epoch(&bucket_cfg, effective_scope);
        let sse_key = self.sse_key_for_scope_and_epoch(&upload.bucket, effective_scope, key_epoch)?;
        let all_nodes = self.storage_nodes_for_write(&bucket_cfg, effective_scope);
        let stripe_len = self.stripe_size();

        let mut stripes = Vec::new();
        let mut stripe_roots = Vec::new();
        let mut total_encoded_len = 0usize;
        let mut total_size = 0u64;
        let mut stripe_idx = 0usize;
        let mut buf: Vec<u8> = Vec::with_capacity(stripe_len);
        let mut read_scratch = vec![0u8; 256 * 1024];

        for path in &part_paths {
            let mut f = std::fs::File::open(path)?;
            loop {
                let n = f.read(&mut read_scratch)?;
                if n == 0 {
                    break;
                }
                let mut slice = &read_scratch[..n];
                while !slice.is_empty() {
                    let room = stripe_len.saturating_sub(buf.len());
                    let take = room.min(slice.len());
                    buf.extend_from_slice(&slice[..take]);
                    slice = &slice[take..];

                    if buf.len() == stripe_len {
                        let chunk = std::mem::replace(&mut buf, Vec::with_capacity(stripe_len));
                        let offset = total_size;
                        total_size += chunk.len() as u64;
                        let st = self
                            .encode_and_scatter_stripe(
                                &upload.bucket,
                                &upload.key,
                                &version_id,
                                stripe_idx,
                                offset,
                                chunk,
                                profile,
                                None,
                                enc_enabled,
                                sse_key.clone(),
                                &all_nodes,
                            )
                            .await?;
                        total_encoded_len += st.encoded_len;
                        stripe_roots.push(st.blake3_root.clone());
                        stripes.push(st);
                        stripe_idx += 1;
                    }
                }
            }
        }

        // Flush final trailing stripe (or 0-byte stripe if empty upload)
        if !buf.is_empty() || stripes.is_empty() {
            let offset = total_size;
            total_size += buf.len() as u64;
            let st = self
                .encode_and_scatter_stripe(
                    &upload.bucket,
                    &upload.key,
                    &version_id,
                    stripe_idx,
                    offset,
                    buf,
                    profile,
                    None,
                    enc_enabled,
                    sse_key,
                    &all_nodes,
                )
                .await?;
            total_encoded_len += st.encoded_len;
            stripe_roots.push(st.blake3_root.clone());
            stripes.push(st);
        }

        let primary_shards = stripes
            .first()
            .map(|s| s.shards.clone())
            .unwrap_or_default();
        let primary_nonce = stripes.first().and_then(|s| s.sse_nonce.clone());
        let obj_root = if stripe_roots.len() == 1 {
            stripe_roots[0].clone()
        } else {
            merkle_root(&stripe_roots)
        };
        let now = Utc::now();
        let hlc = self.metadata.tick_hlc(&self.local_node_id);
        let mp_sig = SignedManifest::sign(
            &self.signing_key,
            &self.local_node_id,
            &upload.bucket,
            &upload.key,
            &version_id,
            &obj_root,
            key_epoch,
            hlc.physical_ms,
            profile.label(),
        )
        .signature_hex;

        let meta = ObjectMetadata {
            bucket: upload.bucket.clone(),
            key: upload.key.clone(),
            encryption_version_id: Some(version_id.clone()),
            version_id,
            revision_id: Uuid::new_v4().to_string(),
            is_delete_marker: false,
            is_latest: true,
            size: total_size,
            etag: final_etag,
            content_type: upload.content_type,
            blake3_root: obj_root,
            user_metadata: upload.user_metadata,
            tags: BTreeMap::new(),
            storage_class: "STANDARD".to_string(),
            encrypted: enc_enabled,
            sse_nonce: primary_nonce,
            created_at: now,
            erasure_profile: profile,
            encoded_payload_len: total_encoded_len,
            shards: primary_shards,
            stripes,
            hlc,
            key_epoch,
            access_count: 0,
            last_accessed: now,
            storage_scope: effective_scope,
            uploaded_by_id: viewer.bee_id,
            uploaded_by_name: viewer.display_name,
            uploaded_from_device: self.local_device_label(),
            vault_owner_id,
            encrypted_key_b64,
            encrypted_key_nonce,
            redundancy_strategy: Some(RedundancyStrategy::StripedRS {
                k: profile.data_shards,
                m: profile.parity_shards,
            }),
            object_class: Some(s3_fly_core::ObjectClass::LargeVideo),
            compression: CompressionCodec::None,
            original_uncompressed_size: total_size,
            dedup_chunks: Vec::new(),
            manifest_signature_hex: Some(mp_sig),
            manifest_signer_pubkey_hex: Some(self.signing_key.public_key_hex()),
            write_count: 1,
        };

        let saved = self.metadata.put_object_meta(meta)?;
        let _ = self.metadata.abort_multipart_upload(upload_id);

        if effective_scope.replicates_to_group() && bucket_cfg.visibility.replicates_to_group() {
            let shard_hashes = saved.all_shard_hashes();
            for gid in self.groups.groups_for_bucket(&upload.bucket) {
                if let Ok(published) = self.publish_group_metadata(&gid) {
                    self.push_shards_and_sync_group(&published, &shard_hashes)
                        .await;
                }
            }
        }
        self.latency
            .record_write(started.elapsed().as_secs_f64() * 1000.0);
        Ok(saved)
    }

    pub fn abort_multipart_upload(&self, upload_id: &str) -> Result<()> {
        self.get_multipart_upload(upload_id)?;
        self.metadata.abort_multipart_upload(upload_id)
    }

    pub fn list_multipart_uploads(&self, bucket: &str) -> Result<Vec<MultipartUpload>> {
        self.require_local_bucket_access(bucket)?;
        self.metadata.list_multipart_uploads(bucket)
    }

    pub fn get_multipart_upload(&self, upload_id: &str) -> Result<MultipartUpload> {
        let upload = self.metadata.get_multipart_upload(upload_id)?;
        self.require_local_bucket_access(&upload.bucket)?;
        Ok(upload)
    }

    // -------------------------------------------------------------------------
    // Viral Mitosis: Hot-Key Edge Cloning
    // -------------------------------------------------------------------------

    async fn maybe_trigger_viral_mitosis(&self, meta: &ObjectMetadata, hits: u64) {
        let Ok(bucket) = self.require_local_bucket_access(&meta.bucket) else {
            return;
        };
        if self.restrict_storage_placement(&bucket, meta.storage_scope) {
            return;
        }

        let threshold = self.cortex.genome().mitosis_access_threshold;
        if hits == 0 || hits % threshold != 0 {
            return;
        }
        // Check if first data shard can be cloned to an additional fastest peer not yet holding it
        let Some(shard) = meta.shards.first() else {
            return;
        };
        if shard.assigned_nodes.len() >= 3 {
            return;
        }

        let nodes = self.list_nodes();
        let node_refs: Vec<&NodeInfo> = nodes
            .iter()
            .filter(|n| !shard.assigned_nodes.contains(&n.id))
            .collect();
        let ranked = rank_peers_for_read(&node_refs);
        let Some(target) = ranked.first() else {
            return;
        };

        // Read shard from an existing healthy holder and clone it onto `target`
        let mut shard_bytes = None;
        for holder in &shard.assigned_nodes {
            let Some(p) = self.peers.get(holder).map(|e| e.value().clone()) else {
                continue;
            };
            if let Ok((Some(bytes), _)) = p.get_shard_raw(&shard.blake3_hash).await {
                if blake3_hex(&bytes) == shard.blake3_hash {
                    shard_bytes = Some(bytes);
                    break;
                }
            }
        }
        if let Some(bytes) = shard_bytes {
            let target_peer = self.peers.get(&target.id).map(|e| e.value().clone());
            if let Some(target_peer) = target_peer {
                if target_peer.put_shard(&shard.blake3_hash, &bytes).await.is_ok() {
                    let mut new_holders = shard.assigned_nodes.clone();
                    new_holders.push(target.id.clone());
                    let _ = self.metadata.update_object_shards(
                        &meta.bucket,
                        &meta.key,
                        &meta.version_id,
                        shard.index,
                        new_holders,
                    );
                    self.viral_mitosis_clones.fetch_add(1, Ordering::Relaxed);
                    self.emit_event(
                        OrganismEventKind::ViralMitosis,
                        &target.id,
                        format!(
                            "Hot object {}/{} ({hits} reads) underwent mitosis -> cloned shard #0 to edge host {}",
                            meta.bucket, meta.key, target.id
                        ),
                    );
                }
            }
        }
    }

    // -------------------------------------------------------------------------
    // Macrophage Self-Healing & Continuous Bit-Rot Scrubber
    // -------------------------------------------------------------------------

    #[allow(clippy::too_many_arguments)]
    async fn persist_healed_shard(
        &self,
        obj: &ObjectMetadata,
        stripe_idx_opt: Option<usize>,
        idx: usize,
        shard_hash: &str,
        bytes: &[u8],
        corrupt_host: Option<NodeId>,
        alive_nodes: &[NodeInfo],
        used_in_stripe: &mut HashSet<String>,
        used_local_lrc: bool,
        report: &mut HealReport,
    ) -> bool {
        if blake3_hex(bytes) != shard_hash {
            return false;
        }
        let target_id = if let Some(cid) = corrupt_host {
            if !self.immune.is_quarantined(&cid)
                && self
                    .peers
                    .get(&cid)
                    .map(|p| {
                        p.info.is_storage_eligible() && alive_nodes.iter().any(|node| node.id == cid)
                    })
                    .unwrap_or(false)
            {
                Some(cid)
            } else {
                None
            }
        } else {
            None
        }
        .or_else(|| {
            alive_nodes
                .iter()
                .find(|n| !used_in_stripe.contains(&n.id))
                .or_else(|| alive_nodes.get(idx % alive_nodes.len().max(1)))
                .map(|n| n.id.clone())
        });

        let Some(tid) = target_id else {
            return false;
        };
        let Some(peer) = self.peers.get(&tid).map(|p| p.value().clone()) else {
            return false;
        };
        if peer.overwrite_healed_shard(shard_hash, bytes).await.is_err() {
            return false;
        }

        if let Some(st_idx) = stripe_idx_opt {
            let _ = self.metadata.update_stripe_shards(
                &obj.bucket,
                &obj.key,
                &obj.version_id,
                st_idx,
                idx,
                vec![tid.clone()],
            );
        } else {
            let _ = self.metadata.update_object_shards(
                &obj.bucket,
                &obj.key,
                &obj.version_id,
                idx,
                vec![tid.clone()],
            );
        }
        used_in_stripe.insert(tid.clone());
        report.shards_healed += 1;
        self.total_heals.fetch_add(1, Ordering::Relaxed);
        if used_local_lrc {
            report.lrc_local_heals += 1;
            self.lrc_local_heals.fetch_add(1, Ordering::Relaxed);
        }
        self.pace_repair_bytes(bytes.len()).await;
        self.emit_event(
            OrganismEventKind::ShardHealed,
            &tid,
            format!(
                "Macrophage regenerated shard #{idx} ({}..) of {}/{} onto healthy host {tid}{}",
                &shard_hash[..8],
                obj.bucket,
                obj.key,
                if used_local_lrc { " [LRC local XOR]" } else { "" }
            ),
        );
        true
    }

    fn shard_is_dormant_within_grace(&self, shard: &ShardDescriptor) -> (bool, i64) {
        let grace_secs = self
            .cortex
            .last_constrained_decision()
            .map(|d| d.lazy_repair_grace_secs)
            .unwrap_or(1800) as i64;
        let dormant = shard.assigned_nodes.iter().any(|nid| {
            self.peers
                .get(nid)
                .map(|p| {
                    p.info.device_profile.storage_role == StorageRole::Dormant
                        && p.info
                            .device_profile
                            .dormant_since
                            .map(|t| (Utc::now() - t).num_seconds() < grace_secs)
                            .unwrap_or(true)
                })
                .unwrap_or(false)
        });
        (dormant, grace_secs)
    }

    /// Scan all live objects (every stripe & legacy shard), verify BLAKE3 digest & host liveness,
    /// reconstruct missing/corrupt/co-located shards via LRC local XOR or Reed-Solomon, and pace
    /// background repair I/O!
    pub async fn heal_swarm(&self) -> Result<HealReport> {
        // Let the active sweep publish healed shards before another sweep reads them.
        let _heal_guard = self.heal_lock.lock().await;
        let objects = self.metadata.all_live_objects();
        let all_nodes = self.list_nodes();
        let alive_nodes: Vec<NodeInfo> = all_nodes
            .into_iter()
            .filter(|n| n.is_storage_eligible())
            .collect();

        let mut report = HealReport {
            objects_scanned: objects.len(),
            shards_checked: 0,
            bit_rot_found: 0,
            shards_healed: 0,
            unrecoverable_objects: 0,
            lrc_local_heals: 0,
            repair_shard_reads: 0,
        };

        for obj in objects {
            let Ok(bucket) = self.require_local_bucket_access(&obj.bucket) else {
                continue;
            };
            if !self.can_access_hive_object(&obj) {
                continue;
            }
            let scoped_nodes;
            let alive_nodes = if self.restrict_storage_placement(&bucket, obj.storage_scope) {
                scoped_nodes = alive_nodes
                    .iter()
                    .filter(|node| node.id == self.local_node_id || node.is_virtual)
                    .cloned()
                    .collect::<Vec<_>>();
                scoped_nodes.as_slice()
            } else {
                alive_nodes.as_slice()
            };
            // Collect (stripe_index_opt, shard_slice, lrc_profile, encoded_len)
            let stripe_sets = if !obj.stripes.is_empty() {
                obj.stripes
                    .iter()
                    .map(|st| (Some(st.index), st.shards.clone(), st.lrc_profile, st.encoded_len))
                    .collect::<Vec<_>>()
            } else {
                vec![(None, obj.shards.clone(), None, obj.encoded_payload_len)]
            };

            let mut object_unrecoverable = false;
            for (stripe_idx_opt, shard_list, lrc_profile_opt, encoded_len) in stripe_sets {
                let total = shard_list.len();
                if total == 0 {
                    continue;
                }
                let mut slots: Vec<Option<Vec<u8>>> = vec![None; total];
                let mut needs_heal: Vec<(usize, Option<NodeId>)> = Vec::new();
                let mut claimed_hosts: HashSet<String> = HashSet::new();
                let expected_hashes: Vec<String> =
                    shard_list.iter().map(|s| s.blake3_hash.clone()).collect();

                for shard in &shard_list {
                    report.shards_checked += 1;
                    let mut found_valid = false;
                    let mut valid_host: Option<NodeId> = None;
                    let mut bit_rot_host: Option<NodeId> = None;

                    for nid in &shard.assigned_nodes {
                        let Some(peer) = self.peers.get(nid).map(|p| p.value().clone()) else {
                            continue;
                        };
                        if peer.info.state != NodeState::Alive || self.immune.is_quarantined(nid) {
                            continue;
                        }
                        report.repair_shard_reads += 1;
                        if let Ok((Some(bytes), rtt)) = peer.get_shard_raw(&shard.blake3_hash).await
                        {
                            if blake3_hex(&bytes) == shard.blake3_hash {
                                self.update_peer_rtt(nid, rtt, true);
                                slots[shard.index] = Some(bytes);
                                found_valid = true;
                                valid_host = Some(nid.clone());
                                break;
                            } else {
                                report.bit_rot_found += 1;
                                bit_rot_host = Some(nid.clone());
                                let (new_trust, quarantined) =
                                    self.immune.record_corrupted_shard(nid, &shard.blake3_hash);
                                self.update_peer_trust(nid, new_trust, quarantined);
                            }
                        }
                    }

                    if !found_valid {
                        let (dormant, grace_secs) = self.shard_is_dormant_within_grace(shard);
                        let dormant_within_grace = bit_rot_host.is_none() && dormant;
                        let surviving_so_far = slots.iter().filter(|s| s.is_some()).count();
                        if dormant_within_grace && surviving_so_far > obj.erasure_profile.data_shards {
                            self.lazy_repairs_deferred.fetch_add(1, Ordering::Relaxed);
                            self.emit_event(
                                OrganismEventKind::LazyRepairDeferred,
                                &self.local_node_id,
                                format!(
                                    "Lazy repair deferred shard #{} of {}/{} (peer dormant within {}m grace window)",
                                    shard.index,
                                    obj.bucket,
                                    obj.key,
                                    grace_secs / 60
                                ),
                            );
                        } else {
                            needs_heal.push((shard.index, bit_rot_host));
                        }
                    } else if let Some(host_id) = valid_host {
                        if !claimed_hosts.insert(host_id) && alive_nodes.len() > claimed_hosts.len()
                        {
                            needs_heal.push((shard.index, None));
                        }
                    }
                }

                if needs_heal.is_empty() {
                    continue;
                }

                let mut used_in_stripe: HashSet<String> = shard_list
                    .iter()
                    .flat_map(|s| s.assigned_nodes.iter().cloned())
                    .collect();

                if let Some(lrc) = lrc_profile_opt {
                    let missing_slots: Vec<usize> = slots
                        .iter()
                        .enumerate()
                        .filter_map(|(i, s)| s.is_none().then_some(i))
                        .collect();

                    if missing_slots.is_empty() {
                        // Only co-located shards need relocation; bytes are already verified in `slots`.
                        for (idx, corrupt_host) in needs_heal {
                            if let Some(bytes) = slots[idx].as_deref() {
                                self.persist_healed_shard(
                                    &obj,
                                    stripe_idx_opt,
                                    idx,
                                    &expected_hashes[idx],
                                    bytes,
                                    corrupt_host,
                                    alive_nodes,
                                    &mut used_in_stripe,
                                    false,
                                    &mut report,
                                )
                                .await;
                            }
                        }
                        continue;
                    }

                    if missing_slots.len() == 1 && missing_slots[0] < lrc.global_parity_start() {
                        let m_idx = missing_slots[0];
                        if let Ok((repaired, _)) = lrc::repair_single_shard_local(lrc, m_idx, &slots)
                        {
                            slots[m_idx] = Some(repaired);
                            for (idx, corrupt_host) in needs_heal {
                                if let Some(bytes) = slots[idx].as_deref() {
                                    let is_local = idx == m_idx;
                                    self.persist_healed_shard(
                                        &obj,
                                        stripe_idx_opt,
                                        idx,
                                        &expected_hashes[idx],
                                        bytes,
                                        corrupt_host,
                                        alive_nodes,
                                        &mut used_in_stripe,
                                        is_local,
                                        &mut report,
                                    )
                                    .await;
                                }
                            }
                            continue;
                        }
                    }

                    match lrc::heal_lrc_shards(lrc, slots, encoded_len) {
                        Ok((reconstructed, _, was_local_only)) => {
                            for (idx, corrupt_host) in needs_heal {
                                let is_local = was_local_only && missing_slots.contains(&idx);
                                self.persist_healed_shard(
                                    &obj,
                                    stripe_idx_opt,
                                    idx,
                                    &expected_hashes[idx],
                                    &reconstructed[idx],
                                    corrupt_host,
                                    alive_nodes,
                                    &mut used_in_stripe,
                                    is_local,
                                    &mut report,
                                )
                                .await;
                            }
                        }
                        Err(_) => {
                            object_unrecoverable = true;
                        }
                    }
                } else {
                    match erasure::heal_shards(obj.erasure_profile, slots, &expected_hashes) {
                        Ok((reconstructed, _)) => {
                            for (idx, corrupt_host) in needs_heal {
                                self.persist_healed_shard(
                                    &obj,
                                    stripe_idx_opt,
                                    idx,
                                    &expected_hashes[idx],
                                    &reconstructed[idx],
                                    corrupt_host,
                                    alive_nodes,
                                    &mut used_in_stripe,
                                    false,
                                    &mut report,
                                )
                                .await;
                            }
                        }
                        Err(_) => {
                            object_unrecoverable = true;
                        }
                    }
                }
            }
            if object_unrecoverable {
                report.unrecoverable_objects += 1;
            }
        }

        Ok(report)
    }

    /// Targeted churn repair: repairs only shards assigned to offline/quarantined peers without
    /// scrubbing healthy stripes.
    ///
    /// - For `LRC(k, l, g)` stripes with a single unavailable data or local-parity shard, fetches
    ///   **only** the `k / l` local-group sibling shards (e.g. **3 shards** for `LRC(6, 2, 2)` vs
    ///   **6 shards** for `RS(6, 4)` — a 50% reduction in network repair traffic!).
    /// - For flat `RS(k, m)` stripes or multi-shard churn, fetches only the minimum decodable
    ///   quorum using `fetch_quorum_shards`.
    pub async fn repair_unavailable_shards(&self) -> Result<HealReport> {
        let _heal_guard = self.heal_lock.lock().await;
        let objects = self.metadata.all_live_objects();
        let all_nodes = self.list_nodes();
        let alive_nodes: Vec<NodeInfo> = all_nodes
            .into_iter()
            .filter(|n| n.is_storage_eligible())
            .collect();

        let mut report = HealReport {
            objects_scanned: objects.len(),
            shards_checked: 0,
            bit_rot_found: 0,
            shards_healed: 0,
            unrecoverable_objects: 0,
            lrc_local_heals: 0,
            repair_shard_reads: 0,
        };

        for obj in objects {
            let Ok(bucket) = self.require_local_bucket_access(&obj.bucket) else {
                continue;
            };
            if !self.can_access_hive_object(&obj) {
                continue;
            }
            let scoped_nodes;
            let alive_nodes = if self.restrict_storage_placement(&bucket, obj.storage_scope) {
                scoped_nodes = alive_nodes
                    .iter()
                    .filter(|node| node.id == self.local_node_id || node.is_virtual)
                    .cloned()
                    .collect::<Vec<_>>();
                scoped_nodes.as_slice()
            } else {
                alive_nodes.as_slice()
            };

            let stripe_sets = if !obj.stripes.is_empty() {
                obj.stripes
                    .iter()
                    .map(|st| (Some(st.index), st.shards.clone(), st.lrc_profile, st.encoded_len))
                    .collect::<Vec<_>>()
            } else {
                vec![(None, obj.shards.clone(), None, obj.encoded_payload_len)]
            };

            let mut object_unrecoverable = false;
            for (stripe_idx_opt, shard_list, lrc_profile_opt, encoded_len) in stripe_sets {
                let total = shard_list.len();
                if total == 0 {
                    continue;
                }

                let mut unavailable_indices: Vec<usize> = Vec::new();
                let mut available_count = 0usize;
                for shard in &shard_list {
                    let has_live_holder = shard.assigned_nodes.iter().any(|nid| {
                        self.peers
                            .get(nid)
                            .map(|p| {
                                p.info.state == NodeState::Alive && !self.immune.is_quarantined(nid)
                            })
                            .unwrap_or(false)
                    });
                    if has_live_holder {
                        available_count += 1;
                    } else {
                        unavailable_indices.push(shard.index);
                    }
                }

                if unavailable_indices.is_empty() {
                    continue;
                }
                let unavailable_set: HashSet<usize> = unavailable_indices.iter().copied().collect();

                // Honor dormant lazy-repair grace window when sufficient shards survive
                let mut to_repair: Vec<usize> = Vec::new();
                for idx in unavailable_indices {
                    let shard = &shard_list[idx];
                    let (dormant, grace_secs) = self.shard_is_dormant_within_grace(shard);
                    if dormant && available_count > obj.erasure_profile.data_shards {
                        self.lazy_repairs_deferred.fetch_add(1, Ordering::Relaxed);
                        self.emit_event(
                            OrganismEventKind::LazyRepairDeferred,
                            &self.local_node_id,
                            format!(
                                "Lazy repair deferred shard #{} of {}/{} (peer dormant within {}m grace window)",
                                shard.index,
                                obj.bucket,
                                obj.key,
                                grace_secs / 60
                            ),
                        );
                    } else {
                        to_repair.push(idx);
                    }
                }
                if to_repair.is_empty() {
                    continue;
                }

                let expected_hashes: Vec<String> =
                    shard_list.iter().map(|s| s.blake3_hash.clone()).collect();
                let mut used_in_stripe: HashSet<String> = shard_list
                    .iter()
                    .flat_map(|s| s.assigned_nodes.iter().cloned())
                    .collect();

                // Fast path: LRC independent local-group XOR repair!
                // Handles both 1-shard loss (3 reads for LRC(6,2,2), 50% savings vs RS(6,4)) AND
                // simultaneous single-shard losses in disjoint local groups (3 reads per group,
                // zero global RS math).
                if let Some(lrc) = lrc_profile_opt {
                    let all_locally_repairable = to_repair.iter().all(|&m_idx| {
                        lrc::local_repair_group_peers(lrc, m_idx)
                            .map(|peers| peers.iter().all(|p| !unavailable_set.contains(p)))
                            .unwrap_or(false)
                    });

                    if all_locally_repairable {
                        let mut slots: Vec<Option<Vec<u8>>> = vec![None; total];
                        let mut local_healed = 0usize;
                        for &m_idx in &to_repair {
                            let Some(group_peers) = lrc::local_repair_group_peers(lrc, m_idx) else {
                                break;
                            };
                            let mut group_ok = true;
                            for peer_shard_idx in group_peers {
                                if slots[peer_shard_idx].is_some() {
                                    continue;
                                }
                                let shard = &shard_list[peer_shard_idx];
                                report.shards_checked += 1;
                                let mut fetched = false;
                                for nid in &shard.assigned_nodes {
                                    let Some(peer) =
                                        self.peers.get(nid).map(|p| p.value().clone())
                                    else {
                                        continue;
                                    };
                                    if peer.info.state != NodeState::Alive
                                        || self.immune.is_quarantined(nid)
                                    {
                                        continue;
                                    }
                                    report.repair_shard_reads += 1;
                                    if let Ok((Some(bytes), rtt)) =
                                        peer.get_shard_raw(&shard.blake3_hash).await
                                    {
                                        if blake3_hex(&bytes) == shard.blake3_hash {
                                            self.update_peer_rtt(nid, rtt, true);
                                            slots[peer_shard_idx] = Some(bytes);
                                            fetched = true;
                                            break;
                                        } else {
                                            report.bit_rot_found += 1;
                                            let (new_trust, quarantined) = self
                                                .immune
                                                .record_corrupted_shard(nid, &shard.blake3_hash);
                                            self.update_peer_trust(nid, new_trust, quarantined);
                                        }
                                    }
                                }
                                if !fetched {
                                    group_ok = false;
                                    break;
                                }
                            }

                            if !group_ok {
                                break;
                            }
                            let slots_snapshot = slots.clone();
                            let repaired_res = tokio::task::spawn_blocking(move || {
                                lrc::repair_single_shard_local(lrc, m_idx, &slots_snapshot)
                            })
                            .await
                            .map_err(|e| {
                                S3FlyError::Internal(format!("LRC local repair task failed: {e}"))
                            })?;

                            if let Ok((repaired, _)) = repaired_res {
                                if self
                                    .persist_healed_shard(
                                        &obj,
                                        stripe_idx_opt,
                                        m_idx,
                                        &expected_hashes[m_idx],
                                        &repaired,
                                        None,
                                        alive_nodes,
                                        &mut used_in_stripe,
                                        true,
                                        &mut report,
                                    )
                                    .await
                                {
                                    slots[m_idx] = Some(repaired);
                                    local_healed += 1;
                                }
                            }
                        }

                        if local_healed == to_repair.len() {
                            continue;
                        }
                    }
                }

                // General quorum repair path: fetch minimum decodable quorum (zero speculative
                // extra reads so background repair minimizes residential upload traffic).
                let fetch = self
                    .fetch_quorum_shards(
                        &shard_list,
                        obj.erasure_profile,
                        lrc_profile_opt,
                        stripe_idx_opt,
                        0,
                    )
                    .await;
                report.shards_checked += fetch.shards_fetched;
                report.repair_shard_reads += fetch.shards_fetched;
                if fetch.detected_corruption {
                    report.bit_rot_found += 1;
                }

                let slots = fetch.collected;
                if let Some(lrc) = lrc_profile_opt {
                    let healed_res = tokio::task::spawn_blocking(move || {
                        lrc::heal_lrc_shards(lrc, slots, encoded_len)
                    })
                    .await
                    .map_err(|e| S3FlyError::Internal(format!("LRC heal task failed: {e}")))?;

                    match healed_res {
                        Ok((reconstructed, _, was_local_only)) => {
                            for idx in to_repair {
                                self.persist_healed_shard(
                                    &obj,
                                    stripe_idx_opt,
                                    idx,
                                    &expected_hashes[idx],
                                    &reconstructed[idx],
                                    None,
                                    alive_nodes,
                                    &mut used_in_stripe,
                                    was_local_only,
                                    &mut report,
                                )
                                .await;
                            }
                        }
                        Err(_) => {
                            object_unrecoverable = true;
                        }
                    }
                } else {
                    let profile = obj.erasure_profile;
                    let hashes_clone = expected_hashes.clone();
                    let healed_res = tokio::task::spawn_blocking(move || {
                        erasure::heal_shards(profile, slots, &hashes_clone)
                    })
                    .await
                    .map_err(|e| S3FlyError::Internal(format!("RS heal task failed: {e}")))?;

                    match healed_res {
                        Ok((reconstructed, _)) => {
                            for idx in to_repair {
                                self.persist_healed_shard(
                                    &obj,
                                    stripe_idx_opt,
                                    idx,
                                    &expected_hashes[idx],
                                    &reconstructed[idx],
                                    None,
                                    alive_nodes,
                                    &mut used_in_stripe,
                                    false,
                                    &mut report,
                                )
                                .await;
                            }
                        }
                        Err(_) => {
                            object_unrecoverable = true;
                        }
                    }
                }
            }
            if object_unrecoverable {
                report.unrecoverable_objects += 1;
            }
        }

        Ok(report)
    }

    // -------------------------------------------------------------------------
    // Safe Reference-Counted Orphan Shard Garbage Collector
    // -------------------------------------------------------------------------

    /// Sweep unreferenced `.shard` files on local stores (preserving all catalog versions +
    /// group metadata torrent pieces + in-flight writes younger than `min_age_secs`).
    pub fn gc_orphan_shards(&self, min_age_secs: u64) -> Result<GcReport> {
        let mut live = self.metadata.all_referenced_shard_hashes();
        // Pin every shard referenced by active WORM-locked immutable recovery snapshots!
        for h in self.snapshots.all_pinned_shard_hashes() {
            live.insert(h);
        }
        for g in self.groups.list() {
            for h in &g.metadata_torrent.piece_hashes {
                live.insert(h.clone());
            }
        }
        let current_hlc = self.metadata.current_hlc();
        let now = Utc::now();
        let mut report = GcReport {
            shards_scanned: 0,
            shards_deleted: 0,
            bytes_reclaimed: 0,
        };
        for entry in self.peers.iter() {
            if let PeerBackend::Local(store) = &entry.value().backend {
                let disk_hashes = store.list_shard_hashes().unwrap_or_default();
                let (causally_protected, _deferred) = self.causal_gc.filter_causally_safe_orphans(
                    &disk_hashes,
                    &live,
                    &current_hlc,
                    now,
                );
                if let Ok((scanned, deleted, reclaimed)) =
                    store.gc_orphans(&causally_protected, min_age_secs)
                {
                    report.shards_scanned += scanned;
                    report.shards_deleted += deleted;
                    report.bytes_reclaimed += reclaimed;
                }
            }
        }
        if report.bytes_reclaimed > 0 {
            self.total_gc_reclaimed_bytes
                .fetch_add(report.bytes_reclaimed, Ordering::Relaxed);
            self.emit_event(
                OrganismEventKind::LifecycleReaped,
                &self.local_node_id,
                format!(
                    "Orphan GC reclaimed {} stale shard(s) ({} B)",
                    report.shards_deleted, report.bytes_reclaimed
                ),
            );
        }
        Ok(report)
    }

    // -------------------------------------------------------------------------
    // Autonomous Youth Migration: Move Shards from Aging Hardware -> Newer Devices
    // -------------------------------------------------------------------------

    /// Proactively migrate Reed-Solomon shards off aging devices (`age_years >= 4.0` or
    /// low `health_weight`) onto newer, higher-weight devices (`MacDesktop`, `MacLaptop`,
    /// `Phone`, `LinuxServerNas` with `age_years <= 2.5`) before aging drives fail!
    pub async fn migrate_from_aging_devices(&self) -> Result<YouthMigrationReport> {
        let nodes = self.list_nodes();
        let aging_ids: HashSet<String> = nodes
            .iter()
            .filter(|n| n.is_routable() && n.device_profile.is_aging())
            .map(|n| n.id.clone())
            .collect();

        let mut youth_targets: Vec<NodeInfo> = nodes
            .iter()
            .filter(|n| n.is_storage_eligible() && n.device_profile.is_youth_target())
            .cloned()
            .collect();
        youth_targets.sort_by(|a, b| {
            b.device_profile
                .health_weight()
                .total_cmp(&a.device_profile.health_weight())
        });

        let mut report = YouthMigrationReport {
            aging_nodes_scanned: aging_ids.len(),
            youth_targets_available: youth_targets.len(),
            shards_migrated: 0,
            bytes_migrated: 0,
            migrations: Vec::new(),
        };

        if aging_ids.is_empty() || youth_targets.is_empty() {
            return Ok(report);
        }

        let objects = self.metadata.all_live_objects();
        let mut target_rr = 0usize;

        for obj in objects {
            let Ok(bucket) = self.require_local_bucket_access(&obj.bucket) else {
                continue;
            };
            if !self.can_access_hive_object(&obj)
                || self.restrict_storage_placement(&bucket, obj.storage_scope)
            {
                continue;
            }
            let stripe_sets: Vec<(Option<usize>, Vec<ShardDescriptor>)> = if !obj.stripes.is_empty() {
                obj.stripes
                    .iter()
                    .map(|st| (Some(st.index), st.shards.clone()))
                    .collect()
            } else {
                vec![(None, obj.shards.clone())]
            };

            for (stripe_idx_opt, shard_list) in stripe_sets {
                let mut used_in_stripe: HashSet<String> = shard_list
                    .iter()
                    .flat_map(|s| s.assigned_nodes.iter().cloned())
                    .collect();

                for shard in &shard_list {
                    let aging_holder = shard
                        .assigned_nodes
                        .iter()
                        .find(|nid| aging_ids.contains(*nid))
                        .cloned();
                    let Some(old_id) = aging_holder else {
                        continue;
                    };

                    let candidate = youth_targets
                        .iter()
                        .find(|n| !used_in_stripe.contains(&n.id))
                        .or_else(|| {
                            let len = youth_targets.len();
                            (0..len).find_map(|off| {
                                let n = &youth_targets[(target_rr + off) % len];
                                if !shard.assigned_nodes.contains(&n.id) {
                                    target_rr = (target_rr + off + 1) % len;
                                    Some(n)
                                } else {
                                    None
                                }
                            })
                        });
                    let Some(dest_node) = candidate else {
                        continue;
                    };

                    let mut shard_bytes = None;
                    for holder in &shard.assigned_nodes {
                        if let Some(p) = self.peers.get(holder).map(|e| e.value().clone()) {
                            if let Ok((Some(bytes), _)) = p.get_shard_raw(&shard.blake3_hash).await
                            {
                                if blake3_hex(&bytes) == shard.blake3_hash {
                                    shard_bytes = Some(bytes);
                                    break;
                                }
                            }
                        }
                    }

                    let Some(bytes) = shard_bytes else {
                        continue;
                    };

                    let Some(dest_peer) =
                        self.peers.get(&dest_node.id).map(|e| e.value().clone())
                    else {
                        continue;
                    };
                    if dest_peer
                        .put_shard(&shard.blake3_hash, &bytes)
                        .await
                        .is_ok()
                    {
                        let mut next_holders: Vec<String> = shard
                            .assigned_nodes
                            .iter()
                            .filter(|id| *id != &old_id)
                            .cloned()
                            .collect();
                        if !next_holders.contains(&dest_node.id) {
                            next_holders.push(dest_node.id.clone());
                        }
                        if let Some(st_idx) = stripe_idx_opt {
                            let _ = self.metadata.update_stripe_shards(
                                &obj.bucket,
                                &obj.key,
                                &obj.version_id,
                                st_idx,
                                shard.index,
                                next_holders,
                            );
                        } else {
                            let _ = self.metadata.update_object_shards(
                                &obj.bucket,
                                &obj.key,
                                &obj.version_id,
                                shard.index,
                                next_holders,
                            );
                        }
                        used_in_stripe.insert(dest_node.id.clone());
                        report.shards_migrated += 1;
                        report.bytes_migrated += bytes.len() as u64;
                        self.total_youth_migrations.fetch_add(1, Ordering::Relaxed);
                        self.pace_repair_bytes(bytes.len()).await;

                        let old_label = nodes
                            .iter()
                            .find(|n| n.id == old_id)
                            .map(|n| {
                                format!(
                                    "{} ({:.1}yr)",
                                    n.device_profile.model_name, n.device_profile.age_years
                                )
                            })
                            .unwrap_or_else(|| old_id.clone());
                        let msg = format!(
                            "Migrated shard #{} ({}..) of {}/{} from aging {} -> newer {} ({:.1}yr, {:.0}% wt)",
                            shard.index,
                            &shard.blake3_hash[..8],
                            obj.bucket,
                            obj.key,
                            old_label,
                            dest_node.device_profile.model_name,
                            dest_node.device_profile.age_years,
                            dest_node.device_profile.health_weight() * 100.0
                        );
                        self.emit_event(
                            OrganismEventKind::YouthMigration,
                            &dest_node.id,
                            msg.clone(),
                        );
                        report.migrations.push(msg);
                    }
                }
            }
        }

        Ok(report)
    }

    // -------------------------------------------------------------------------
    // Merkle-Delta SWIM Gossip Heartbeats & Unified Peer Sync
    // -------------------------------------------------------------------------

    pub async fn gossip_tick(&self) {
        let tick = self.gossip_tick_count.fetch_add(1, Ordering::Relaxed);
        let remotes: Vec<(NodeId, PeerHandle)> = self
            .peers
            .iter()
            .filter(|e| e.value().is_remote())
            .filter(|e| !e.value().is_s3_witness() || tick % 30 == 0)
            .map(|e| (e.key().clone(), e.value().clone()))
            .collect();

        for (nid, peer) in remotes {
            match peer.ping_rtt_ms().await {
                Ok(rtt) => {
                    self.update_peer_rtt(&nid, rtt, true);
                    if peer.is_gossip_peer() {
                        let known_digests = self.peer_digests.get(&nid).map(|d| d.value().clone());
                        let msg = self.build_gossip_message_for_digests(known_digests.as_ref());
                        if let Ok(reply) = peer.gossip_exchange(&msg).await {
                            self.peer_digests
                                .insert(nid.clone(), reply.catalog_digest.bucket_digests.clone());
                            let _ = self.merge_gossip(reply);
                        }
                    }
                }
                Err(_) => {
                    if let Some(mut entry) = self.peers.get_mut(&nid) {
                        entry.info.device_profile.record_heartbeat(false);
                        match entry.info.state {
                            NodeState::Alive => {
                                entry.info.state = NodeState::Suspect;
                                self.emit_event(
                                    OrganismEventKind::NodeSuspected,
                                    &nid,
                                    format!("SWIM probe missed on {nid} -> marked Suspect"),
                                );
                            }
                            NodeState::Suspect => {
                                entry.info.state = NodeState::Dead;
                                self.emit_event(
                                    OrganismEventKind::NodeDead,
                                    &nid,
                                    format!("SWIM confirmed {nid} Dead -> healing queued"),
                                );
                            }
                            _ => {}
                        }
                    }
                }
            }
        }
    }

    pub fn build_gossip_message(&self) -> GossipMessage {
        self.build_gossip_message_for_digests(None)
    }

    /// Build a Merkle-delta SWIM gossip message: when `remote_digests` matches local bucket digests,
    /// sends `0` catalog buckets (heartbeat-only) instead of re-broadcasting the full catalog!
    pub fn build_gossip_message_for_digests(
        &self,
        remote_digests: Option<&BTreeMap<String, String>>,
    ) -> GossipMessage {
        let sender = self
            .peers
            .get(&self.local_node_id)
            .map(|p| {
                let mut info = p.info.clone();
                if let Some((count, bytes)) = p.local_stats() {
                    info.shard_count = count;
                    info.bytes_stored = bytes;
                }
                info.iroh_node_id = self.iroh_node_id();
                info
            })
            .unwrap_or_else(|| NodeInfo::new(&self.local_node_id, &self.bind_addr, "az-alpha"));
        let mut catalog = self.export_gossip_catalog_filtered();
        let catalog_digest = MetadataStore::digest_snapshot(&catalog);
        if let Some(remote_digests) = remote_digests {
            catalog.buckets.retain(|name, _| {
                remote_digests.get(name) != catalog_digest.bucket_digests.get(name)
            });
            catalog.objects.retain(|name, _| catalog.buckets.contains_key(name));
        }
        GossipMessage {
            sender,
            peers: self.list_nodes(),
            catalog_digest,
            catalog,
        }
    }

    /// Cluster gossip synchronizes standalone buckets. Group catalogs use their
    /// authenticated torrent transport and must never enter the cluster digest.
    fn export_gossip_catalog_filtered(&self) -> CatalogSnapshot {
        let full = self.metadata.export_snapshot();
        let mut out = CatalogSnapshot::default();
        for (bname, bcfg) in &full.buckets {
            if !bcfg.visibility.replicates_to_group()
                || bcfg.owner_group_id.is_some()
                || !self.groups.groups_for_bucket(bname).is_empty()
            {
                continue;
            }
            out.buckets.insert(bname.clone(), bcfg.clone());
            if let Some(objs) = full.objects.get(bname) {
                let mut filtered = BTreeMap::new();
                for (orig_key, versions) in objs {
                    let mut out_versions = Vec::new();
                    let mut map_key = orig_key.clone();
                    for v in versions {
                        if !v.storage_scope.replicates_to_group()
                            || (v.storage_scope == StorageVisibility::Common && v.key_epoch > 0)
                        {
                            continue;
                        }
                        if bcfg.visibility.is_private_vault()
                            || v.storage_scope.is_private_vault()
                            || v.vault_owner_id.is_some()
                        {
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
                                let digest = blake3_hex(material.as_bytes());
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

    pub fn merge_gossip(&self, msg: GossipMessage) -> Result<usize> {
        let sender_id = msg.sender.id.clone();
        let sender_is_dormant = msg.sender.device_profile.storage_role == StorageRole::Dormant;
        let remote_bucket_digests = msg.catalog_digest.bucket_digests.clone();
        if !remote_bucket_digests.is_empty() && sender_id != self.local_node_id {
            self.peer_digests
                .insert(sender_id.clone(), remote_bucket_digests.clone());
        }
        let incoming_peers = std::iter::once(msg.sender).chain(msg.peers.into_iter());
        for peer in incoming_peers {
            if peer.id == self.local_node_id || peer.is_virtual {
                continue;
            }
            let has_http = peer.addr.starts_with("http://") || peer.addr.starts_with("https://");
            let has_iroh = peer
                .iroh_node_id
                .as_deref()
                .map(|s| !s.is_empty())
                .unwrap_or(false);
            if !has_http && !has_iroh {
                continue;
            }
            if !self.peers.contains_key(&peer.id) {
                if has_http {
                    self.join_remote_peer(&peer.id, &peer.addr, &peer.zone);
                } else if let Some(ref ir) = peer.iroh_node_id {
                    let _ = self.join_iroh_peer(&peer.id, ir, &peer.zone);
                }
                if let Some(mut added) = self.peers.get_mut(&peer.id) {
                    added.info.device_profile = peer.device_profile;
                    added.info.shard_count = peer.shard_count;
                    added.info.bytes_stored = peer.bytes_stored;
                    added.info.storage_quota_bytes = peer.storage_quota_bytes;
                    added.info.iroh_node_id = peer.iroh_node_id;
                }
            } else if let Some(mut existing) = self.peers.get_mut(&peer.id) {
                existing.info.device_profile = peer.device_profile;
                existing.info.storage_quota_bytes = peer.storage_quota_bytes;
                if peer.iroh_node_id.is_some() {
                    existing.info.iroh_node_id = peer.iroh_node_id;
                }
                if peer.shard_count > 0 || existing.info.shard_count == 0 {
                    existing.info.shard_count = peer.shard_count;
                    existing.info.bytes_stored = peer.bytes_stored;
                }
                if !peer.zone.is_empty() {
                    existing.info.zone = peer.zone;
                }
                if peer.incarnation > existing.info.incarnation {
                    existing.info.state = peer.state;
                    existing.info.incarnation = peer.incarnation;
                }
            }
        }
        let mut catalog = msg.catalog;
        catalog.buckets.retain(|name, bucket| {
            bucket.name == *name
                && bucket.visibility.replicates_to_group()
                && bucket.owner_group_id.is_none()
                && self.groups.groups_for_bucket(name).is_empty()
                && self.metadata.get_bucket(name).map_or(true, |local| {
                    local.owner_group_id.is_none() && local.visibility.replicates_to_group()
                })
        });
        catalog.objects.retain(|name, objects| {
            if !catalog.buckets.contains_key(name) {
                return false;
            }
            objects.retain(|key, versions| {
                versions.retain(|object| {
                    object.bucket == *name
                        && object.key == *key
                        && object.storage_scope.replicates_to_group()
                        && (object.storage_scope != StorageVisibility::Common || object.key_epoch == 0)
                });
                !versions.is_empty()
            });
            true
        });
        let max_remote_hlc = catalog
            .objects
            .values()
            .flat_map(|bucket_objs| bucket_objs.values())
            .flat_map(|versions| versions.iter())
            .filter(|v| v.hlc.physical_ms > 0)
            .map(|v| v.hlc.clone())
            .max();
        let merged = self.metadata.merge_snapshot(catalog)?;
        if sender_id != self.local_node_id {
            let local_digests = MetadataStore::digest_snapshot(&self.export_gossip_catalog_filtered())
                .bucket_digests;
            let converged = !remote_bucket_digests.is_empty()
                && local_digests
                    .iter()
                    .all(|(bucket, digest)| remote_bucket_digests.get(bucket) == Some(digest));
            let watermark_hlc = if converged {
                Some(
                    self.metadata
                        .current_hlc()
                        .max(max_remote_hlc.unwrap_or_default()),
                )
            } else {
                max_remote_hlc
            };
            if let Some(hlc) = watermark_hlc {
                self.causal_gc
                    .record_peer_watermark(&sender_id, hlc, sender_is_dormant);
            }
        }
        Ok(merged)
    }

    // -------------------------------------------------------------------------
    // AI Cortex Evolutionary Loop
    // -------------------------------------------------------------------------

    pub fn evolve_cortex(&self) -> CortexDecision {
        let status = self.organism_status();
        let metrics = OrganismMetrics {
            p50_latency_ms: status.latency.p50_ms,
            p99_latency_ms: status.latency.p99_ms,
            cache_hit_rate: status.cache.hit_rate,
            durability_nines: status.durability.durability_nines,
            availability_nines: status.durability.availability_nines,
            alive_nodes: status.alive_nodes,
            total_nodes: status.total_nodes,
            degraded_shards: status.degraded_shards,
            bit_rot_events: status.immune.bit_rot_neutralized,
            total_requests: status.latency.total_reads + status.latency.total_writes,
        };

        let decision = self.cortex.evolve_step(&metrics);

        // Apply newly evolved DNA directly to live subsystems!
        self.cache
            .set_max_bytes(decision.genome.hot_cache_mb * 1024 * 1024);
        self.immune
            .set_rate_limit_rps(decision.genome.rate_limit_rps);

        self.emit_event(
            if decision.rolled_back {
                OrganismEventKind::CortexRollback
            } else {
                OrganismEventKind::CortexMutation
            },
            &self.local_node_id,
            format!(
                "AI Cortex Gen #{}: {} (fitness {:.3} -> {:.3})",
                decision.generation,
                decision.rationale,
                decision.fitness_before,
                decision.fitness_after
            ),
        );

        decision
    }

    /// Spawn autonomous background biological loops (SWIM Gossip, Macrophage Healing,
    /// AI Cortex Evolution, and S3 Lifecycle Reaper).
    pub fn spawn_background_loops(self: &Arc<Self>) -> Vec<JoinHandle<()>> {
        let mut handles = Vec::new();

        // 1. SWIM Gossip, Heartbeats & BitTorrent Group PEX / LPD Sync loop (2s fast failover!)
        let org1 = Arc::clone(self);
        handles.push(tokio::spawn(async move {
            let mut interval = tokio::time::interval(Duration::from_secs(2));
            loop {
                interval.tick().await;
                org1.gossip_tick().await;
                org1.sync_all_groups().await;
            }
        }));

        // 2. Macrophage Self-Healing & Bit-Rot Scrubber loop (cadence tuned by AI Cortex!)
        let org2 = Arc::clone(self);
        handles.push(tokio::spawn(async move {
            loop {
                let secs = org2.cortex.genome().scrub_interval_secs.clamp(5, 60);
                tokio::time::sleep(Duration::from_secs(secs)).await;
                let _ = org2.heal_swarm().await;
            }
        }));

        // 3. AI Cortex Evolutionary Optimization loop
        let org3 = Arc::clone(self);
        handles.push(tokio::spawn(async move {
            let mut interval = tokio::time::interval(Duration::from_secs(12));
            interval.tick().await; // skip immediate tick at t=0
            loop {
                interval.tick().await;
                org3.evolve_cortex();
            }
        }));

        // 4. S3 Bucket Lifecycle Reaper
        let org4 = Arc::clone(self);
        handles.push(tokio::spawn(async move {
            let mut interval = tokio::time::interval(Duration::from_secs(30));
            loop {
                interval.tick().await;
                if let Ok(reaped) = org4.metadata.apply_lifecycle_rules(Utc::now()) {
                    if reaped > 0 {
                        org4.emit_event(
                            OrganismEventKind::LifecycleReaped,
                            &org4.local_node_id,
                            format!("Lifecycle reaper expired {reaped} aged object version(s)"),
                        );
                    }
                }
            }
        }));

        // 5. BEP-14 LAN UDP Multicast Auto-Discovery Listener (same Wi-Fi / LAN auto-join!)
        let org5 = Arc::clone(self);
        handles.push(tokio::spawn(async move {
            let Some(sock) = lpd::bind_lpd_listener().await else {
                return;
            };
            let mut buf = [0u8; 4096];
            while let Ok((len, _addr)) = sock.recv_from(&mut buf).await {
                if let Ok(beacon) = serde_json::from_slice::<LpdBeacon>(&buf[..len]) {
                    if beacon.device_id == org5.local_node_id {
                        continue;
                    }
                    if let Ok(group) = org5.groups.get(&beacon.group_id) {
                        if !org5.is_local_group_member(&group) || !beacon.verify(&group) {
                            continue;
                        }
                        let known = group.devices.contains_key(&beacon.device_id);
                        let now = Utc::now();
                        let _ = org5.groups.update(&beacon.group_id, |g| {
                            let entry = g
                                .devices
                                .entry(beacon.device_id.clone())
                                .or_insert_with(|| GroupDevice {
                                    device_id: beacon.device_id.clone(),
                                    device_name: beacon.device_id.clone(),
                                    addr: beacon.http_url.clone(),
                                    iroh_node_id: beacon.iroh_node_id.clone(),
                                    transport: if beacon.iroh_node_id.is_some() {
                                        "iroh-quic".into()
                                    } else {
                                        "lan-http".into()
                                    },
                                    is_local: false,
                                    online: true,
                                    joined_at: now,
                                    last_seen: now,
                                    have_pieces: std::collections::BTreeSet::new(),
                                    uploaded_bytes: 0,
                                    downloaded_bytes: 0,
                                    device_profile: DeviceProfile::default(),
                                    owner_vault_id: None,
                                    owner_name: None,
                                });
                            if !beacon.http_url.is_empty() {
                                entry.addr = beacon.http_url.clone();
                            }
                            if beacon.iroh_node_id.is_some() {
                                entry.iroh_node_id = beacon.iroh_node_id.clone();
                            }
                            entry.online = true;
                            entry.last_seen = now;
                        });
                        if !known {
                            org5.emit_event(
                                OrganismEventKind::NodeJoined,
                                &beacon.device_id,
                                format!(
                                    "Auto-discovered LAN peer '{}' for group '{}' via BEP-14 multicast",
                                    beacon.device_id, group.name
                                ),
                            );
                            let _ = org5.sync_group(&beacon.group_id).await;
                        }
                    }
                }
            }
        }));

        // 6. Autonomous Youth Migration + Safe Orphan Shard Garbage Collection loop
        let org6 = Arc::clone(self);
        handles.push(tokio::spawn(async move {
            let mut interval = tokio::time::interval(Duration::from_secs(28));
            interval.tick().await; // skip immediate tick at boot
            let mut tick = 0u64;
            loop {
                interval.tick().await;
                let _ = org6.migrate_from_aging_devices().await;
                tick += 1;
                if tick % 2 == 0 {
                    // Safe 120s grace window protects in-flight uploads from GC
                    let _ = org6.gc_orphan_shards(120);
                }
            }
        }));

        // 7. Bidirectional Local OS Folder Sync + Live Hardware Telemetry Refresh loop
        let org7 = Arc::clone(self);
        handles.push(tokio::spawn(async move {
            let mut interval = tokio::time::interval(Duration::from_secs(5));
            let mut tick = 0u64;
            loop {
                interval.tick().await;
                let _ = org7.folder_sync.sync_all_enabled(&org7).await;
                tick += 1;
                if tick % 6 == 0 {
                    org7.refresh_local_telemetry();
                }
            }
        }));

        // 8. Zero-Config BitTorrent Mainline DHT (BEP-44 / Pkarr) Group Rendezvous loop
        // Publishes encrypted iroh EndpointIds + auto-discovers newly joined 5G/internet peers.
        let org8 = Arc::clone(self);
        handles.push(tokio::spawn(async move {
            tokio::time::sleep(Duration::from_secs(2)).await;
            let mut interval = tokio::time::interval(Duration::from_secs(45));
            loop {
                interval.tick().await;
                org8.dht_sync_all_groups().await;
            }
        }));

        handles
    }

    // -------------------------------------------------------------------------
    // Live Telemetry & SLA Computation
    // -------------------------------------------------------------------------

    pub fn organism_status(&self) -> OrganismStatus {
        let nodes = self.list_nodes();
        let total_nodes = nodes.len();
        let alive_nodes = nodes.iter().filter(|n| n.state == NodeState::Alive).count();
        let suspect_nodes = nodes.iter().filter(|n| n.state == NodeState::Suspect).count();
        let dead_nodes = nodes.iter().filter(|n| n.state == NodeState::Dead).count();
        let quarantined_nodes = nodes
            .iter()
            .filter(|n| n.state == NodeState::Quarantined)
            .count();

        let (bucket_count, object_count, total_logical_bytes) =
            self.metadata.total_objects_and_bytes();
        let total_shards_stored: usize = nodes.iter().map(|n| n.shard_count).sum();

        // Count shards currently hosted on Dead or Quarantined nodes
        let dead_ids: std::collections::HashSet<&str> = nodes
            .iter()
            .filter(|n| !n.is_routable())
            .map(|n| n.id.as_str())
            .collect();
        let mut degraded_shards = 0usize;
        for obj in self.metadata.all_live_objects() {
            for s in &obj.shards {
                if s.assigned_nodes.is_empty()
                    || s.assigned_nodes
                        .iter()
                        .all(|id| dead_ids.contains(id.as_str()))
                {
                    degraded_shards += 1;
                }
            }
        }

        let genome = self.cortex.genome();
        let effective_profile = if alive_nodes >= genome.recommended_profile.total_shards() {
            genome.recommended_profile
        } else if alive_nodes <= 1 {
            ErasureProfile {
                data_shards: 1,
                parity_shards: 0,
            }
        } else if alive_nodes == 2 {
            ErasureProfile {
                data_shards: 1,
                parity_shards: 1,
            }
        } else if alive_nodes == 3 {
            ErasureProfile {
                data_shards: 2,
                parity_shards: 1,
            }
        } else if alive_nodes == 4 {
            ErasureProfile {
                data_shards: 2,
                parity_shards: 2,
            }
        } else {
            let k = (alive_nodes * 2 / 3).max(2);
            let m = alive_nodes.saturating_sub(k).max(1);
            ErasureProfile {
                data_shards: k,
                parity_shards: m,
            }
        };

        let mttr_hours = (genome.scrub_interval_secs as f64 / 15.0).clamp(0.25, 2.0);
        let aging_nodes = nodes
            .iter()
            .filter(|n| n.is_routable() && n.device_profile.is_aging())
            .count();
        let durability = compute_realistic_durability_report(effective_profile, &nodes, mttr_hours);

        OrganismStatus {
            local_node_id: self.local_node_id.clone(),
            bind_addr: self.bind_addr.clone(),
            alive_nodes,
            suspect_nodes,
            dead_nodes,
            quarantined_nodes,
            total_nodes,
            bucket_count,
            object_count,
            total_logical_bytes,
            total_shards_stored,
            degraded_shards,
            total_heals: self.total_heals.load(Ordering::Relaxed),
            viral_mitosis_clones: self.viral_mitosis_clones.load(Ordering::Relaxed),
            total_youth_migrations: self.total_youth_migrations.load(Ordering::Relaxed),
            total_gc_reclaimed_bytes: self.total_gc_reclaimed_bytes.load(Ordering::Relaxed),
            aging_nodes,
            durability,
            latency: self.latency.snapshot(),
            cache: self.cache.stats(),
            immune: self.immune.status(),
            cortex: self.cortex.status(),
        }
    }

    fn update_peer_rtt(&self, node_id: &str, rtt_ms: f64, success: bool) {
        if let Some(mut entry) = self.peers.get_mut(node_id) {
            entry.info.ewma_rtt_ms = entry.info.ewma_rtt_ms * 0.7 + rtt_ms * 0.3;
            entry.info.last_heartbeat = Utc::now();
            entry.info.device_profile.record_heartbeat(success);
            if success {
                entry.info.pheromone_score = (entry.info.pheromone_score * 0.85 + 0.15).min(1.0);
                if matches!(entry.info.state, NodeState::Suspect | NodeState::Dead) {
                    entry.info.state = NodeState::Alive;
                    entry.info.incarnation += 1;
                }
            } else {
                entry.info.pheromone_score = (entry.info.pheromone_score * 0.75).max(0.05);
            }
        }
    }

    pub(crate) fn update_peer_trust(&self, node_id: &str, new_trust: f64, quarantined: bool) {
        if let Some(mut entry) = self.peers.get_mut(node_id) {
            entry.info.trust_score = new_trust;
            if quarantined {
                entry.info.state = NodeState::Quarantined;
            }
        }
    }

    // =========================================================================
    // BitTorrent-Style Swarm Groups + NAT-Traversing `iroh` Internet P2P & Vault Replication
    // =========================================================================

    pub fn endpoint_url(&self) -> String {
        if self.bind_addr.starts_with("http://") || self.bind_addr.starts_with("https://") {
            self.bind_addr.clone()
        } else if let Some(rest) = self.bind_addr.strip_prefix("0.0.0.0:") {
            format!("http://127.0.0.1:{rest}")
        } else {
            format!("http://{}", self.bind_addr)
        }
    }

    pub fn lan_endpoint_url(&self) -> String {
        self.lan_endpoint.read().clone()
    }

    fn active_group_epoch(&self, bucket: &BucketConfig, scope: StorageVisibility) -> u32 {
        if scope == StorageVisibility::Common {
            if let Some(group) = self.bucket_group(bucket) {
                return group.key_epoch.max(1);
            }
        }
        0
    }

    pub fn sse_key_for_scope(&self, bucket: &str, scope: StorageVisibility) -> Result<SseKey> {
        let config = self.require_local_bucket_access(bucket)?;
        let epoch = self.active_group_epoch(&config, scope);
        self.sse_key_for_scope_and_epoch(bucket, scope, epoch)
    }

    pub fn sse_key_for_scope_and_epoch(
        &self,
        bucket: &str,
        scope: StorageVisibility,
        key_epoch: u32,
    ) -> Result<SseKey> {
        let config = self.require_local_bucket_access(bucket)?;
        match scope {
            StorageVisibility::PrivateVault => Ok(self.personal_vault.read().sse_key().clone()),
            StorageVisibility::LocalOnly => Ok(self.sse_key.clone()),
            StorageVisibility::Common => {
                if let Some(group) = self.bucket_group(&config) {
                    if key_epoch > 0 {
                        if key_epoch != group.key_epoch && !group.epoch_secrets.contains_key(&key_epoch) {
                            return Err(S3FlyError::AccessDenied("hive key for this version is unavailable".into()));
                        }
                        return Ok(group.sse_key_for_epoch(key_epoch));
                    }
                    return Ok(group.magnet_with_iroh("", None).derive_sse_key());
                }
                if key_epoch > 0 {
                    return Err(S3FlyError::AccessDenied("this device does not have a hive key".into()));
                }
                Ok(self.sse_key.clone())
            }
        }
    }

    pub fn sse_key_for_object(&self, meta: &ObjectMetadata) -> Result<SseKey> {
        self.require_local_object_access(meta)?;
        if meta.storage_scope.is_private_vault() || meta.vault_owner_id.is_some() {
            return Ok(self.personal_vault.read().sse_key().clone());
        }
        self.sse_key_for_scope_and_epoch(&meta.bucket, meta.storage_scope, meta.key_epoch)
    }

    /// Revoke a member/device from a Swarm Group AND immediately rotate the group's 256-bit
    /// encryption secret to `key_epoch + 1` so the revoked device can never sync or read future files!
    pub fn revoke_group_device(&self, group_id: &str, device_id: &str) -> Result<GroupOverview> {
        let group = self.groups.get(group_id)?;
        if !self.is_local_group_member(&group) || group.owner_device_id != self.local_node_id {
            return Err(S3FlyError::AccessDenied("only the hive owner can revoke devices".into()));
        }
        let new_epoch = self.groups.update(group_id, |g| g.rotate_key(Some(device_id)))?;
        let published = self.publish_group_metadata(group_id)?;
        self.emit_event(
            OrganismEventKind::ImmuneThrottle,
            device_id,
            format!(
                "Revoked device '{device_id}' from group '{}' & rotated group key to epoch #{new_epoch}",
                published.name
            ),
        );
        let catalog = self.metadata.export_snapshot();
        Ok(self.build_group_overview(&published, &catalog))
    }

    /// Derive the default encryption key for `bucket` based on bucket visibility.
    pub fn sse_key_for_bucket(&self, bucket: &str) -> Result<SseKey> {
        let scope = self
            .metadata
            .get_bucket(bucket)
            .map(|b| b.visibility)
            .unwrap_or(StorageVisibility::Common);
        self.sse_key_for_scope(bucket, scope)
    }

    /// Create a brand-new user Swarm Group with optional passphrase and default `Common` S3 bucket.
    pub fn create_group(
        &self,
        name: &str,
        bucket_override: Option<&str>,
    ) -> Result<GroupOverview> {
        self.create_group_with_passphrase(name, None, bucket_override)
    }

    /// Create a Swarm Group with an optional human passphrase (deterministic group_id + secret)
    /// so Person A and Person B entering the same Group Name + Passphrase derive identical keys!
    pub fn create_group_with_passphrase(
        &self,
        name: &str,
        passphrase: Option<&str>,
        bucket_override: Option<&str>,
    ) -> Result<GroupOverview> {
        let bucket_name = bucket_override
            .map(|b| b.to_string())
            .unwrap_or_else(|| self.groups.make_group_bucket_name(name));

        let iroh_id = self.iroh_node_id();
        let group = SwarmGroup::create_with_passphrase(
            name,
            passphrase,
            &self.local_node_id,
            self.lan_endpoint_url(),
            iroh_id.clone(),
            &bucket_name,
        );
        let gid = group.id.clone();
        if let Ok(existing) = self.groups.get(&gid) {
            if !self.is_local_group_member(&existing) {
                return Err(S3FlyError::AccessDenied("this device is not a hive member".into()));
            }
            return Ok(self.build_group_overview(&existing, &self.metadata.export_snapshot()));
        }
        self.check_bucket_claim(&bucket_name, &gid)?;
        self.groups.upsert(group)?;
        self.attach_bucket_to_group(&gid, &bucket_name)?;

        let published = self.publish_group_metadata(&gid)?;
        self.emit_event(
            OrganismEventKind::NodeJoined,
            &self.local_node_id,
            format!(
                "Created Swarm Group '{}' (info_hash {}..) with bucket '{}'",
                published.name,
                &published.metadata_torrent.metadata_info_hash[..10],
                bucket_name
            ),
        );

        let catalog = self.metadata.export_snapshot();
        Ok(self.build_group_overview(&published, &catalog))
    }

    /// Join a Swarm Group using **only** `(Group Name, Passphrase)` (+ optional invite link / peer hint):
    /// - If `peer_hint` is an `s3fly://join?...` link -> joins via `iroh` QUIC / HTTP directly.
    /// - If `peer_hint` is empty (Zero-Config BitTorrent Mode) -> queries **BitTorrent Mainline DHT
    ///   (BEP-44 / Pkarr)** using the deterministic keypair derived from `(Group Name, Passphrase)`!
    ///   Any peer anywhere on 5G/internet is discovered and dialed over `iroh` QUIC automatically.
    /// - If no peer has published yet, creates the deterministic group locally, publishes this
    ///   device's encrypted `iroh` EndpointId to Mainline DHT, and broadcasts BEP-14 LAN multicast!
    pub async fn join_group_by_passphrase(
        &self,
        name: &str,
        passphrase: &str,
        peer_hint: Option<&str>,
    ) -> Result<GroupOverview> {
        let hint_trimmed = peer_hint.map(str::trim).filter(|s| !s.is_empty());

        // Direct invite link works even if name/passphrase fields were left blank!
        if let Some(hint) = hint_trimmed {
            if hint.starts_with("s3fly://join?") || hint.starts_with("magnet:?") {
                let ov = self.join_group_by_magnet(hint).await?;
                let _ = self.announce_group_dht_only(&ov.group.id).await;
                return Ok(ov);
            }
        }

        let clean_name = name.trim();
        let clean_pass = passphrase.trim();
        if clean_name.is_empty() || clean_pass.is_empty() {
            return Err(S3FlyError::InvalidArgument(
                "both Group Name and Passphrase are required".into(),
            ));
        }

        let mut iroh_peers = Vec::new();
        let mut trackers = Vec::new();
        if let Some(hint) = hint_trimmed {
            if hint.starts_with("http://") || hint.starts_with("https://") {
                trackers.push(hint.to_string());
            } else {
                iroh_peers.push(hint.to_string());
            }
        }

        let magnet = GroupMagnet::from_name_and_passphrase(
            clean_name,
            clean_pass,
            iroh_peers.clone(),
            trackers.clone(),
        );

        // If an explicit peer hint was provided, dial immediately over iroh QUIC / HTTP!
        if !iroh_peers.is_empty() || !trackers.is_empty() {
            let ov = self.join_group_by_magnet(&magnet.to_uri()).await?;
            let _ = self.announce_group_dht_only(&ov.group.id).await;
            return Ok(ov);
        }

        // Zero-Config Global Discovery: look up existing peers in BitTorrent Mainline DHT (Pkarr BEP-44)!
        let my_iroh = self.iroh_node_id();
        let my_lan = self.lan_endpoint_url();
        if let Some((_ts, dht_peers)) = crate::dht::lookup_group_in_dht(&self.http_client, &magnet).await {
            let remote_ir: Vec<String> = dht_peers
                .ir
                .into_iter()
                .filter(|id| Some(id.as_str()) != my_iroh.as_deref())
                .collect();
            let remote_tr: Vec<String> = dht_peers
                .tr
                .into_iter()
                .filter(|u| u != &my_lan && !u.contains("127.0.0.1") && !u.contains(":0"))
                .collect();

            if !remote_ir.is_empty() || !remote_tr.is_empty() {
                let mut discovered = magnet.clone();
                discovered.iroh_peers = remote_ir;
                discovered.trackers = remote_tr;
                if let Ok(ov) = self.join_group_by_magnet(&discovered.to_uri()).await {
                    let _ = self.announce_group_dht_only(&ov.group.id).await;
                    return Ok(ov);
                }
            }
        }

        // No reachable peer found in DHT yet -> create/join deterministically, publish our encrypted
        // iroh EndpointId to Mainline DHT, and broadcast BEP-14 LAN multicast!
        let ov = self.create_group_with_passphrase(clean_name, Some(clean_pass), None)?;
        let _ = self.announce_and_discover_group_dht(&ov.group.id).await;
        let latest = self.groups.get(&ov.group.id)?;
        let catalog = self.metadata.export_snapshot();
        Ok(self.build_group_overview(&latest, &catalog))
    }

    /// Publish this device's encrypted `iroh` EndpointId + LAN URL to BitTorrent Mainline DHT
    /// (BEP-44 / Pkarr) for `group_id`.
    async fn announce_group_dht_only(&self, group_id: &str) -> usize {
        let Ok(group) = self.groups.get(group_id) else {
            return 0;
        };
        let iroh_id = self.iroh_node_id();
        let lan = self.lan_endpoint_url();
        let magnet = group.magnet_with_iroh(&lan, iroh_id.as_deref());
        let lan_opt = if lan.contains("127.0.0.1") || lan.contains(":0") {
            None
        } else {
            Some(lan.as_str())
        };
        crate::dht::announce_group_to_dht(&self.http_client, &magnet, iroh_id.as_deref(), lan_opt)
            .await
    }

    /// Announce our device to BitTorrent Mainline DHT + discover & dial any newly published peers
    /// for `group_id`, then run full piece/metadata sync.
    pub async fn announce_and_discover_group_dht(&self, group_id: &str) -> Result<GroupOverview> {
        let group = self.groups.get(group_id)?;
        let my_iroh = self.iroh_node_id();
        let my_lan = self.lan_endpoint_url();
        let magnet = group.magnet_with_iroh(&my_lan, my_iroh.as_deref());

        // 1. Discover any new remote peers published in Mainline DHT
        if let Some((_ts, dht_peers)) = crate::dht::lookup_group_in_dht(&self.http_client, &magnet).await {
            let mut new_ir = Vec::new();
            let mut new_tr = Vec::new();
            for ir in dht_peers.ir {
                if Some(ir.as_str()) == my_iroh.as_deref() {
                    continue;
                }
                let already = group
                    .devices
                    .values()
                    .any(|d| d.iroh_node_id.as_deref() == Some(ir.as_str()));
                if !already {
                    new_ir.push(ir);
                }
            }
            for tr in dht_peers.tr {
                if tr == my_lan || tr.contains("127.0.0.1") || tr.contains(":0") {
                    continue;
                }
                let already = group.devices.values().any(|d| d.addr == tr);
                if !already {
                    new_tr.push(tr);
                }
            }
            if !new_ir.is_empty() || !new_tr.is_empty() {
                let mut discovered = magnet.clone();
                discovered.iroh_peers = new_ir;
                discovered.trackers = new_tr;
                let _ = self.join_group_by_magnet(&discovered.to_uri()).await;
            }
        }

        // 2. Publish our own encrypted iroh EndpointId + LAN URL to Mainline DHT
        let _ = self.announce_group_dht_only(group_id).await;

        // 3. Push/pull metadata & broadcast BEP-14 LAN multicast
        self.sync_group(group_id).await
    }

    /// Periodic background Mainline DHT rendezvous across all active groups.
    pub async fn dht_sync_all_groups(&self) {
        let ids: Vec<String> = self.groups.list().into_iter().map(|g| g.id).collect();
        for id in ids {
            let _ = self.announce_and_discover_group_dht(&id).await;
        }
    }

    fn check_bucket_claim(&self, bucket: &str, group_id: &str) -> Result<()> {
        if let Ok(config) = self.metadata.get_bucket(bucket) {
            if config.owner_group_id.as_deref().is_some_and(|owner| owner != group_id)
                || self.groups.groups_for_bucket(bucket).iter().any(|owner| owner != group_id)
            {
                return Err(S3FlyError::BucketAlreadyOwnedByYou(bucket.to_string()));
            }
            if !config.visibility.replicates_to_group() {
                return Err(S3FlyError::AccessDenied("a local-only bucket cannot be shared".into()));
            }
            if config.owner_group_id.is_none()
                && self.groups.groups_for_bucket(bucket).is_empty()
                && !self.metadata.list_object_versions(bucket, "")?.is_empty()
            {
                return Err(S3FlyError::InvalidArgument(
                    "move existing files to a new hive bucket to encrypt them with its key".into(),
                ));
            }
        }
        Ok(())
    }

    pub fn attach_bucket_to_group(&self, group_id: &str, bucket: &str) -> Result<GroupOverview> {
        let group = self.groups.get(group_id)?;
        if !self.is_local_group_member(&group) {
            return Err(S3FlyError::AccessDenied("this device is not a hive member".into()));
        }
        self.check_bucket_claim(bucket, group_id)?;
        if let Ok(config) = self.metadata.get_bucket(bucket) {
            self.metadata.set_bucket_visibility(
                bucket, config.visibility, Some(group_id.to_owned()), config.vault_owner_id
            )?;
        } else {
            self.create_bucket_with_visibility(bucket, StorageVisibility::Common, Some(group_id))?;
        }
        self.groups.update(group_id, |group| {
            if !group.buckets.iter().any(|name| name == bucket) {
                group.buckets.push(bucket.to_owned());
            }
        })?;
        let published = self.publish_group_metadata(group_id)?;
        let catalog = self.metadata.export_snapshot();
        Ok(self.build_group_overview(&published, &catalog))
    }

    /// Configure the maximum local storage (in bytes) THIS device contributes to a specific Hive
    /// (`None` = unlimited). Enforced on incoming peer shard pushes so one Hive never fills your disk.
    pub fn set_group_quota_bytes(
        &self,
        group_id: &str,
        quota_bytes: Option<u64>,
    ) -> Result<GroupOverview> {
        let updated = self.groups.update(group_id, |g| {
            g.local_quota_bytes = quota_bytes.filter(|&b| b > 0);
            g.clone()
        })?;
        let catalog = self.metadata.export_snapshot();
        Ok(self.build_group_overview(&updated, &catalog))
    }

    pub fn list_groups(&self) -> Vec<GroupOverview> {
        let catalog = self.metadata.export_snapshot();
        self.groups
            .list()
            .into_iter()
            .filter(|group| self.is_local_group_member(group))
            .map(|g| self.build_group_overview(&g, &catalog))
            .collect()
    }

    pub fn inspect_group_torrent(&self, group_id: &str) -> Result<GroupTorrentInspection> {
        let group = self.groups.get(group_id)?;
        if !self.is_local_group_member(&group) {
            return Err(S3FlyError::AccessDenied("this device is not a hive member".into()));
        }
        let catalog = self.metadata.export_snapshot();
        let iroh_id = self.iroh_node_id();
        Ok(GroupRegistry::build_inspection(
            &group,
            &catalog,
            &self.lan_endpoint_url(),
            iroh_id.as_deref(),
        ))
    }

    /// Rebuild a group's BitTorrent-style `MetadataTorrent` (16 KiB BLAKE3 pieces + Merkle
    /// `metadata_info_hash`), persist all metadata pieces into local `DiskShardStore`, and
    /// refresh our local device's piece bitfield.
    pub fn publish_group_metadata(&self, group_id: &str) -> Result<SwarmGroup> {
        let group = self.groups.get(group_id)?;
        if !self.is_local_group_member(&group) {
            return Err(S3FlyError::AccessDenied("this device is not a hive member".into()));
        }
        let catalog = self.group_catalog_for_export(&group);
        let next_rev = group.metadata_torrent.revision + 1;
        let (torrent, pieces) = GroupRegistry::serialize_group_torrent(&group, &catalog, next_rev)?;

        let metadata_hashes = torrent.piece_hashes.clone();
        if let Some(store) = self.local_shard_store() {
            for (hash, bytes) in &pieces {
                let _ = store.put_shard(hash, bytes);
            }
        }

        let (meta_hashes, obj_hashes) = GroupRegistry::collect_group_pieces(&group, &catalog);
        let mut local_have = std::collections::BTreeSet::new();
        for h in &torrent.piece_hashes {
            local_have.insert(h.clone());
        }
        for h in &meta_hashes {
            if self.has_piece_locally(h) {
                local_have.insert(h.clone());
            }
        }
        for h in &obj_hashes {
            if self.has_piece_locally(h) {
                local_have.insert(h.clone());
            }
        }

        let local_id = self.local_node_id.clone();
        let ep = self.lan_endpoint_url();
        let iroh_id = self.iroh_node_id();
        let owner_vid = Some(self.vault_owner_id());
        let owner_nm = Some(self.local_viewer().display_name);
        let updated = self.groups.update(group_id, move |g| {
            g.metadata_torrent = torrent;
            let now = Utc::now();
            let entry = g.devices.entry(local_id.clone()).or_insert_with(|| GroupDevice {
                device_id: local_id.clone(),
                device_name: local_id,
                addr: ep.clone(),
                iroh_node_id: iroh_id.clone(),
                transport: if iroh_id.is_some() {
                    "iroh-quic".into()
                } else {
                    "local".into()
                },
                is_local: true,
                online: true,
                joined_at: now,
                last_seen: now,
                have_pieces: std::collections::BTreeSet::new(),
                uploaded_bytes: 0,
                downloaded_bytes: 0,
                device_profile: DeviceProfile::detect_local(),
                owner_vault_id: owner_vid.clone(),
                owner_name: owner_nm.clone(),
            });
            entry.addr = ep;
            entry.owner_vault_id = owner_vid;
            entry.owner_name = owner_nm;
            if iroh_id.is_some() {
                entry.iroh_node_id = iroh_id;
                entry.transport = "iroh-quic".into();
            }
            entry.online = true;
            entry.last_seen = now;
            for h in local_have {
                entry.have_pieces.insert(h);
            }
            g.clone()
        })?;
        self.published_group_metadata.insert(group_id.to_owned(), metadata_hashes);
        Ok(updated)
    }

    fn group_catalog_for_export(&self, group: &SwarmGroup) -> CatalogSnapshot {
        let mut snapshot = self.metadata.export_snapshot();
        snapshot.buckets.retain(|_, cfg| {
            self.bucket_group(cfg).is_some_and(|owner| owner.id == group.id)
                && cfg.visibility.replicates_to_group()
        });
        snapshot.objects.retain(|bucket, _| snapshot.buckets.contains_key(bucket));
        snapshot
    }

    pub fn authorize_group_member(&self, group_id: &str, device_id: &str, proof: &str) -> Result<()> {
        let group = self.groups.get(group_id)?;
        if !self.is_local_group_member(&group)
            || !group.devices.contains_key(device_id)
            || !group.verify_join_proof(device_id, proof)
        {
            return Err(S3FlyError::AccessDenied("active hive membership is required".into()));
        }
        Ok(())
    }

    pub fn authorize_group_piece_read(
        &self, group_id: &str, device_id: &str, proof: &str, hash: &str,
    ) -> Result<()> {
        self.authorize_group_member(group_id, device_id, proof)?;
        if self.published_group_metadata.get(group_id).is_some_and(|hashes| {
            hashes.iter().any(|piece| piece == hash)
        }) {
            return Ok(());
        }
        let group = self.groups.get(group_id)?;
        let (_, pieces) = GroupRegistry::collect_group_pieces(&group, &self.group_catalog_for_export(&group));
        if pieces.iter().any(|piece| piece == hash) {
            Ok(())
        } else {
            Err(S3FlyError::AccessDenied("piece is outside the requested hive".into()))
        }
    }

    pub fn authorize_cluster_shard_read(&self, hash: &str) -> Result<()> {
        if self.published_group_metadata.iter().any(|entry| {
            entry.value().iter().any(|piece| piece == hash)
        }) || self.metadata.has_scoped_shard(hash) {
            return Err(S3FlyError::AccessDenied("shard requires hive-scoped authorization".into()));
        }
        Ok(())
    }

    /// Store an incoming RS shard pushed over `iroh` QUIC or HTTP by another member of a group
    /// (gives real multi-Mac durability for both `Common` and Zero-Knowledge `PrivateVault` files!).
    pub fn store_incoming_group_piece(
        &self,
        group_id: &str,
        hash: &str,
        bytes: &[u8],
    ) -> Result<()> {
        if let Ok(group) = self.groups.get(group_id) {
            if let Some(cap) = group.local_quota_bytes.filter(|&c| c > 0) {
                let catalog = self.metadata.export_snapshot();
                let viewer = self.local_viewer();
                let breakdown = GroupRegistry::compute_storage_breakdown(
                    &group,
                    &catalog,
                    &self.local_node_id,
                    Some(&viewer.bee_id),
                    viewer.vault_owner_id.as_deref(),
                    Some(&viewer.display_name),
                );
                if breakdown.total_local_bytes.saturating_add(bytes.len() as u64) > cap {
                    return Err(S3FlyError::AccessDenied(format!(
                        "Hive '{}' reached its local storage cap ({} MB)",
                        group.name,
                        cap / (1024 * 1024)
                    )));
                }
            }
        }
        let store = self
            .local_shard_store()
            .ok_or_else(|| S3FlyError::Internal("missing local shard store".into()))?;
        store.put_shard(hash, bytes)?;
        let local_id = self.local_node_id.clone();
        let hash_owned = hash.to_string();
        let len = bytes.len() as u64;
        let _ = self.groups.update(group_id, move |g| {
            if let Some(dev) = g.devices.get_mut(&local_id) {
                dev.have_pieces.insert(hash_owned);
                dev.downloaded_bytes += len;
                dev.last_seen = Utc::now();
            }
        });
        Ok(())
    }

    fn has_piece_locally(&self, hash: &str) -> bool {
        for entry in self.peers.iter() {
            if let PeerBackend::Local(store) = &entry.value().backend {
                if store.has_shard(hash) {
                    return true;
                }
            }
        }
        false
    }

    /// Retrieve any BLAKE3-addressed piece (object shard OR 16 KiB metadata piece) held locally.
    pub fn get_piece_raw(&self, hash: &str) -> Result<Option<Vec<u8>>> {
        if let Some(store) = self.local_shard_store() {
            if let Some(bytes) = store.get_shard_raw(hash)? {
                return Ok(Some(bytes));
            }
        }
        for entry in self.peers.iter() {
            if let PeerBackend::Local(store) = &entry.value().backend {
                if let Ok(Some(bytes)) = store.get_shard_raw(hash) {
                    return Ok(Some(bytes));
                }
            }
        }
        Ok(None)
    }

    /// Retrieve a BLAKE3-verified piece from local disk OR relay-fetch it from any alive remote
    /// cluster peer (enables 100% BitTorrent Swarm Group seeding across real multi-container clusters!).
    pub async fn get_piece_from_cluster(&self, hash: &str) -> Result<Option<Vec<u8>>> {
        if let Some(local) = self.get_piece_raw(hash)? {
            if blake3_hex(&local) == hash {
                return Ok(Some(local));
            }
        }
        let remotes: Vec<PeerHandle> = self
            .peers
            .iter()
            .filter(|e| e.value().is_remote() && e.value().info.is_routable())
            .map(|e| e.value().clone())
            .collect();
        for peer in remotes {
            if let Ok((Some(bytes), _)) = peer.get_shard_raw(hash).await {
                if blake3_hex(&bytes) == hash {
                    return Ok(Some(bytes));
                }
            }
        }
        Ok(None)
    }

    /// Server-side handler for `Handshake` (over `iroh` QUIC or HTTP): authenticates a joining
    /// Mac's keyed-BLAKE3 proof, adds it to PEX roster, and returns live torrent metadata.
    pub fn handle_torrent_handshake(&self, req: TorrentHandshakeReq) -> Result<TorrentHandshakeResp> {
        let group = self.groups.get(&req.group_id)?;
        if !self.is_local_group_member(&group) || !group.verify_join_proof(&req.device_id, &req.join_proof) {
            return Err(S3FlyError::AccessDenied(
                "invalid group magnet secret proof".into(),
            ));
        }

        let published = self.publish_group_metadata(&req.group_id)?;
        let now = Utc::now();
        let updated = self.groups.update(&published.id, |g| {
            let entry = g
                .devices
                .entry(req.device_id.clone())
                .or_insert_with(|| GroupDevice {
                    device_id: req.device_id.clone(),
                    device_name: req.device_name.clone(),
                    addr: req.addr.clone(),
                    iroh_node_id: req.iroh_node_id.clone(),
                    transport: if req.iroh_node_id.is_some() {
                        "iroh-quic".into()
                    } else {
                        "lan-http".into()
                    },
                    is_local: false,
                    online: true,
                    joined_at: now,
                    last_seen: now,
                    have_pieces: std::collections::BTreeSet::new(),
                    uploaded_bytes: 0,
                    downloaded_bytes: 0,
                    device_profile: DeviceProfile::default(),
                    owner_vault_id: None,
                    owner_name: None,
                });
            entry.addr = req.addr.clone();
            if req.iroh_node_id.is_some() {
                entry.iroh_node_id = req.iroh_node_id.clone();
                entry.transport = "iroh-quic".into();
            }
            entry.online = true;
            entry.last_seen = now;
            g.clone()
        })?;

        self.emit_event(
            OrganismEventKind::NodeJoined,
            &req.device_id,
            format!(
                "Device '{}' authenticated & joined group '{}' ({})",
                req.device_name,
                updated.name,
                if req.iroh_node_id.is_some() {
                    "iroh QUIC NAT-P2P"
                } else {
                    "HTTP/LAN"
                }
            ),
        );

        Ok(TorrentHandshakeResp { group: updated })
    }

    /// Client-side BitTorrent + `iroh` Internet P2P join:
    /// 1. Tries NAT-traversing `iroh` QUIC (`magnet.iroh_peers`) FIRST across the internet!
    /// 2. Falls back seamlessly to HTTP (`magnet.trackers`) for LAN/local seeders!
    /// 3. Pulls & Merkle-verifies 16 KiB `MetadataTorrent` + rarest-first RS shards!
    pub async fn join_group_by_magnet(&self, magnet_uri: &str) -> Result<GroupOverview> {
        let magnet = GroupMagnet::parse(magnet_uri)?;
        let proof = magnet.compute_join_proof(&self.local_node_id)?;

        if magnet.iroh_peers.is_empty() && magnet.trackers.is_empty() {
            return Err(S3FlyError::InvalidArgument(
                "invite link contains no reachable iroh Peer ID or tracker URL".into(),
            ));
        }

        let req = TorrentHandshakeReq {
            group_id: magnet.group_id.clone(),
            device_id: self.local_node_id.clone(),
            device_name: self.local_node_id.clone(),
            addr: self.lan_endpoint_url(),
            iroh_node_id: self.iroh_node_id(),
            join_proof: proof.clone(),
        };

        let mut handshake_resp = None;
        let mut last_err = String::from("no peer responded");

        // Transport 1: Global NAT-traversing `iroh` QUIC (hole-punching + N0 DERP relay!)
        let p2p_opt = self.iroh_p2p.read().clone();
        if let Some(p2p) = p2p_opt {
            for peer_id in &magnet.iroh_peers {
                if Some(peer_id.as_str()) == self.iroh_node_id().as_deref() {
                    continue;
                }
                match p2p
                    .request(peer_id, &P2pRequest::Handshake(req.clone()))
                    .await
                {
                    Ok(P2pResponse::Handshake(parsed)) => {
                        handshake_resp = Some(parsed);
                        break;
                    }
                    Ok(P2pResponse::Error { message }) => {
                        last_err = format!("iroh peer rejected handshake: {message}");
                    }
                    Ok(_) => {
                        last_err = "unexpected iroh handshake reply".into();
                    }
                    Err(e) => {
                        last_err = format!("iroh dial {peer_id} failed: {e}");
                    }
                }
            }
        }

        // Transport 2: Direct LAN / HTTP fallback
        if handshake_resp.is_none() {
            for tracker in &magnet.trackers {
                let url = format!("{}/_peer/torrent/handshake", tracker.trim_end_matches('/'));
                match self
                    .http_client
                    .post(&url)
                    .timeout(Duration::from_secs(6))
                    .json(&req)
                    .send()
                    .await
                {
                    Ok(resp) if resp.status().is_success() => {
                        if let Ok(parsed) = resp.json::<TorrentHandshakeResp>().await {
                            handshake_resp = Some(parsed);
                            break;
                        }
                    }
                    Ok(resp) => {
                        last_err = format!("tracker {tracker} returned HTTP {}", resp.status());
                    }
                    Err(e) => {
                        last_err = format!("tracker {tracker} unreachable: {e}");
                    }
                }
            }
        }

        let resp = handshake_resp.ok_or_else(|| S3FlyError::QuorumUnavailable(last_err))?;
        let mut group = resp.group;
        if group.id != magnet.group_id
            || !group.verify_join_proof(&self.local_node_id, &proof)
            || !self.is_local_group_member(&group)
        {
            return Err(S3FlyError::AccessDenied("invite response did not grant membership in the requested hive".into()));
        }
        group.secret_b64 = magnet.secret_b64.clone();

        // Collect all reachable iroh EndpointIds & HTTP URLs from PEX roster
        let mut iroh_seeders: Vec<String> = magnet.iroh_peers.clone();
        let mut http_seeders: Vec<String> = magnet.trackers.clone();
        for dev in group.devices.values() {
            if dev.device_id != self.local_node_id {
                if let Some(ir) = &dev.iroh_node_id {
                    if !ir.is_empty() && Some(ir.as_str()) != self.iroh_node_id().as_deref() {
                        if !iroh_seeders.contains(ir) {
                            iroh_seeders.push(ir.clone());
                        }
                    }
                }
                if (dev.addr.starts_with("http://") || dev.addr.starts_with("https://"))
                    && !dev.addr.contains("127.0.0.1")
                    && !dev.addr.contains(":0")
                {
                    if !http_seeders.contains(&dev.addr) {
                        http_seeders.push(dev.addr.clone());
                    }
                }
            }
        }

        // Validate and import the scoped catalog before recording the membership.
        self.pull_group_metadata_and_pieces(&group, &iroh_seeders, &http_seeders)
            .await?;
        self.groups.upsert(group.clone())?;

        // Publish our local bitfield & announce to group seeders
        let refreshed = self.publish_group_metadata(&group.id)?;
        self.push_torrent_sync_to_peers(&refreshed, &proof).await;

        let catalog = self.metadata.export_snapshot();
        Ok(self.build_group_overview(&refreshed, &catalog))
    }

    fn scope_incoming_group_catalog(
        &self,
        group: &SwarmGroup,
        mut catalog: CatalogSnapshot,
    ) -> Result<CatalogSnapshot> {
        if !self.is_local_group_member(group) {
            return Err(S3FlyError::AccessDenied("this device is not a hive member".into()));
        }
        catalog.buckets.retain(|name, cfg| {
            *name == cfg.name && GroupRegistry::group_bucket_is_authorized(group, cfg)
        });
        // The S3 gateway addresses buckets by name. Reject a collision instead
        // of merging two hives into one bucket under that name.
        let mut legacy_buckets = Vec::new();
        for (name, cfg) in &mut catalog.buckets {
            if let Ok(local) = self.metadata.get_bucket(name) {
                if local.owner_group_id.as_deref() != Some(&group.id) {
                    let ids = self.groups.groups_for_bucket(name);
                    if local.owner_group_id.is_none() && ids.as_slice() == [group.id.as_str()]
                        && local.visibility.replicates_to_group()
                    {
                        legacy_buckets.push((name.clone(), local.visibility, local.vault_owner_id));
                    } else {
                        return Err(S3FlyError::BucketAlreadyOwnedByYou(name.clone()));
                    }
                }
            }
            cfg.owner_group_id = Some(group.id.clone());
        }
        catalog.objects.retain(|name, objects| {
            if !catalog.buckets.contains_key(name) {
                return false;
            }
            objects.retain(|key, versions| {
                versions.retain(|object| {
                    object.bucket == *name && object.key == *key && object.storage_scope.replicates_to_group()
                });
                !versions.is_empty()
            });
            true
        });
        catalog.multipart_uploads.clear();
        for (name, visibility, vault_owner) in legacy_buckets {
            self.metadata.set_bucket_visibility(&name, visibility, Some(group.id.clone()), vault_owner)?;
        }
        Ok(catalog)
    }

    async fn pull_group_metadata_and_pieces(
        &self,
        group: &SwarmGroup,
        iroh_seeders: &[String],
        http_seeders: &[String],
    ) -> Result<()> {
        let local_store = self
            .local_shard_store()
            .ok_or_else(|| S3FlyError::Internal("missing local shard store".into()))?;
        let magnet =
            group.magnet_with_iroh(&self.lan_endpoint_url(), self.iroh_node_id().as_deref());
        let join_proof = magnet.compute_join_proof(&self.local_node_id)?;

        // 1. Download all 16 KiB metadata pieces & verify BLAKE3 digest per piece
        let mut pieces_map: BTreeMap<String, Vec<u8>> = BTreeMap::new();
        for piece_hash in &group.metadata_torrent.piece_hashes {
            if let Ok(Some(local_bytes)) = local_store.get_shard_verified(piece_hash) {
                pieces_map.insert(piece_hash.clone(), local_bytes);
                continue;
            }
            if let Some(bytes) = self
                .fetch_piece_from_seeders(
                    &group.id,
                    &join_proof,
                    piece_hash,
                    iroh_seeders,
                    http_seeders,
                )
                .await
            {
                local_store.put_shard(piece_hash, &bytes)?;
                pieces_map.insert(piece_hash.clone(), bytes);
            }
        }

        // 2. Verify Merkle `metadata_info_hash` and merge group buckets & objects into local catalog!
        let remote_catalog =
            GroupRegistry::deserialize_group_torrent(&group.metadata_torrent, &pieces_map)?;
        let remote_catalog = self.scope_incoming_group_catalog(group, remote_catalog)?;
        self.metadata.merge_snapshot(remote_catalog.clone())?;

        // 3. BitTorrent Rarest-First Leeching of object pieces into our local DiskShardStore!
        let (_, obj_pieces) = GroupRegistry::collect_group_pieces(group, &remote_catalog);
        let rarest = rarest_first_pieces(&obj_pieces, &group.devices);
        let mut downloaded_bytes = 0u64;

        for (piece_hash, _) in rarest {
            if local_store.has_shard(&piece_hash) {
                continue;
            }
            if let Some(bytes) = self
                .fetch_piece_from_seeders(
                    &group.id,
                    &join_proof,
                    &piece_hash,
                    iroh_seeders,
                    http_seeders,
                )
                .await
            {
                downloaded_bytes += bytes.len() as u64;
                local_store.put_shard(&piece_hash, &bytes)?;
            }
        }

        // Register our local device as a holder on all synced group object shards/stripes so local S3 GET works immediately!
        for objs in remote_catalog.objects.values() {
            for versions in objs.values() {
                for v in versions {
                    if v.is_delete_marker {
                        continue;
                    }
                    if !v.stripes.is_empty() {
                        for st in &v.stripes {
                            for s in &st.shards {
                                if local_store.has_shard(&s.blake3_hash) {
                                    let mut holders = s.assigned_nodes.clone();
                                    if !holders.contains(&self.local_node_id) {
                                        holders.push(self.local_node_id.clone());
                                        let _ = self.metadata.update_stripe_shards(
                                            &v.bucket,
                                            &v.key,
                                            &v.version_id,
                                            st.index,
                                            s.index,
                                            holders,
                                        );
                                    }
                                }
                            }
                        }
                    } else {
                        for s in &v.shards {
                            if local_store.has_shard(&s.blake3_hash) {
                                let mut holders = s.assigned_nodes.clone();
                                if !holders.contains(&self.local_node_id) {
                                    holders.push(self.local_node_id.clone());
                                    let _ = self.metadata.update_object_shards(
                                        &v.bucket,
                                        &v.key,
                                        &v.version_id,
                                        s.index,
                                        holders,
                                    );
                                }
                            }
                        }
                    }
                }
            }
        }

        if downloaded_bytes > 0 {
            let local_id = self.local_node_id.clone();
            let _ = self.groups.update(&group.id, |g| {
                if let Some(dev) = g.devices.get_mut(&local_id) {
                    dev.downloaded_bytes += downloaded_bytes;
                }
            });
        }

        Ok(())
    }

    async fn fetch_piece_from_seeders(
        &self,
        group_id: &str,
        join_proof: &str,
        piece_hash: &str,
        iroh_seeders: &[String],
        http_seeders: &[String],
    ) -> Option<Vec<u8>> {
        // 1. Try NAT-traversing binary `iroh` QUIC seeders first (authenticated with group join_proof!)
        let p2p_opt = self.iroh_p2p.read().clone();
        if let Some(p2p) = p2p_opt {
            let my_id = self.iroh_node_id();
            for peer_id in iroh_seeders {
                if my_id.as_deref() == Some(peer_id.as_str()) {
                    continue;
                }
                if let Ok(P2pResponse::Piece {
                    bytes: Some(bytes), ..
                }) = p2p
                    .request(
                        peer_id,
                        &P2pRequest::GetPiece {
                            group_id: group_id.to_string(),
                            device_id: self.local_node_id.clone(),
                            join_proof: join_proof.to_string(),
                            hash: piece_hash.to_string(),
                        },
                    )
                    .await
                {
                    if blake3_hex(&bytes) == piece_hash {
                        return Some(bytes);
                    }
                }
            }
        }

        // 2. Authenticated HTTP / LAN fallback
        let path = format!("/_peer/torrent/piece/{piece_hash}");
        let auth_tag = self
            .peer_auth
            .sign("GET", &path, Utc::now().timestamp(), &blake3_hex(b""));
        for base in http_seeders {
            let url = format!("{}{path}", base.trim_end_matches('/'));
            if let Ok(resp) = self
                .http_client
                .get(&url)
                .header(PEER_AUTH_HEADER, &auth_tag)
                .header("x-group-id", group_id)
                .header("x-device-id", &self.local_node_id)
                .header("x-group-proof", join_proof)
                .timeout(Duration::from_secs(6))
                .send()
                .await
            {
                if resp.status().is_success() {
                    if let Ok(bytes) = resp.bytes().await {
                        if blake3_hex(&bytes) == piece_hash {
                            return Some(bytes.to_vec());
                        }
                    }
                }
            }
        }
        None
    }

    /// Actively burst-push freshly uploaded RS shards & updated MetadataTorrent to ALL connected
    /// remote group peers in parallel (max link bandwidth!):
    /// 1. Prefers direct LAN HTTP (`PUT /_peer/torrent/piece/{hash}`) when on the same Wi-Fi,
    ///    with automatic instant fallback to pooled multiplexed `iroh` QUIC streams!
    /// 2. Fans out up to 8 concurrent shard streams per peer via `FuturesUnordered` instead of
    ///    sequential cold QUIC handshakes (10x–30x faster on iPhone & Mac!).
    async fn push_shards_and_sync_group(&self, group: &SwarmGroup, shard_hashes: &[String]) {
        self.push_shards_and_sync_group_tracked(group, shard_hashes, None)
            .await;
    }

    async fn push_shards_and_sync_group_tracked(
        &self,
        group: &SwarmGroup,
        shard_hashes: &[String],
        sync_id: Option<&str>,
    ) {
        let magnet =
            group.magnet_with_iroh(&self.lan_endpoint_url(), self.iroh_node_id().as_deref());
        let Ok(proof) = magnet.compute_join_proof(&self.local_node_id) else {
            return;
        };

        let p2p_opt = self.iroh_p2p.read().clone();
        let my_iroh = self.iroh_node_id();

        // Collect all reachable remote peers in this Hive
        let remote_peers: Vec<(Option<String>, Option<String>)> = group
            .devices
            .values()
            .filter(|dev| dev.device_id != self.local_node_id && dev.online)
            .filter_map(|dev| {
                let lan_http = if (dev.addr.starts_with("http://")
                    || dev.addr.starts_with("https://"))
                    && !dev.addr.contains("127.0.0.1")
                    && !dev.addr.contains("localhost")
                    && !dev.addr.contains(":0")
                {
                    Some(dev.addr.trim_end_matches('/').to_string())
                } else {
                    None
                };
                let remote_ir = dev
                    .iroh_node_id
                    .clone()
                    .filter(|ir| my_iroh.as_deref() != Some(ir.as_str()));
                if lan_http.is_some() || remote_ir.is_some() {
                    Some((lan_http, remote_ir))
                } else {
                    None
                }
            })
            .collect();

        // Preload shard payloads once from local disk
        let shards_data: Vec<(String, Vec<u8>)> = shard_hashes
            .iter()
            .filter_map(|h| {
                self.get_piece_raw(h)
                    .ok()
                    .flatten()
                    .map(|b| (h.clone(), b))
            })
            .collect();

        let total_tasks = (shards_data.len() * remote_peers.len().max(1)).max(1);
        let mut completed = 0usize;
        let mut peers_hit = 0usize;

        if !remote_peers.is_empty() && !shards_data.is_empty() {
            use futures::stream::{FuturesUnordered, StreamExt};
            let mut in_flight = FuturesUnordered::new();
            const MAX_CONCURRENCY: usize = 8;

            let mut queue: Vec<(Option<String>, Option<String>, String, Vec<u8>)> =
                Vec::with_capacity(shards_data.len() * remote_peers.len());
            for (lan_http, remote_ir) in &remote_peers {
                for (hash, bytes) in &shards_data {
                    queue.push((
                        lan_http.clone(),
                        remote_ir.clone(),
                        hash.clone(),
                        bytes.clone(),
                    ));
                }
            }

            let mut q_iter = queue.into_iter();
            let spawn_one = |lan_http: Option<String>,
                             remote_ir: Option<String>,
                             hash: String,
                             bytes: Vec<u8>| {
                let http_client = self.http_client.clone();
                let p2p_c = p2p_opt.clone();
                let gid = group.id.clone();
                let local_id = self.local_node_id.clone();
                let proof_c = proof.clone();
                async move {
                    // 1. Gigabit LAN HTTP fast path when on the same Wi-Fi
                    if let Some(base) = lan_http {
                        let url = format!("{base}/_peer/torrent/piece/{hash}");
                        if let Ok(resp) = http_client
                            .put(&url)
                            .header("x-group-id", &gid)
                            .header("x-device-id", &local_id)
                            .header("x-group-proof", &proof_c)
                            .body(bytes.clone())
                            .timeout(Duration::from_secs(4))
                            .send()
                            .await
                        {
                            if resp.status().is_success() {
                                return true;
                            }
                        }
                    }
                    // 2. Pooled multiplexed iroh QUIC (works on 5G+ cellular & Wi-Fi, 0 ms reconnect!)
                    if let (Some(p2p), Some(ir)) = (p2p_c, remote_ir) {
                        if let Ok(P2pResponse::Ack { ok: true }) = p2p
                            .request(
                                &ir,
                                &P2pRequest::PutPiece {
                                    group_id: gid,
                                    device_id: local_id,
                                    join_proof: proof_c,
                                    hash,
                                    bytes,
                                },
                            )
                            .await
                        {
                            return true;
                        }
                    }
                    false
                }
            };

            while in_flight.len() < MAX_CONCURRENCY {
                let Some((lan, ir, h, b)) = q_iter.next() else {
                    break;
                };
                in_flight.push(spawn_one(lan, ir, h, b));
            }

            while let Some(ok) = in_flight.next().await {
                completed += 1;
                if ok {
                    peers_hit = peers_hit.max(remote_peers.len());
                }
                if let Some(sid) = sync_id {
                    if let Some(mut entry) = self.active_syncs.get_mut(sid) {
                        let frac = 0.20 + 0.68 * (completed as f32 / total_tasks as f32);
                        entry.shards_pushed =
                            ((completed * entry.shards_total) / total_tasks).min(entry.shards_total);
                        entry.peers_reached = peers_hit;
                        entry.fraction = frac.min(0.88);
                        entry.updated_at_ms = Utc::now().timestamp_millis();
                    }
                }
                if let Some((lan, ir, h, b)) = q_iter.next() {
                    in_flight.push(spawn_one(lan, ir, h, b));
                }
            }
        }

        // Notify peers of updated MetadataTorrent immediately so the file appears on Mac/iPhone!
        self.push_torrent_sync_to_peers(group, &proof).await;
    }

    /// Server-side handler for `Sync` (over `iroh` QUIC or HTTP: BitTorrent PEX + Bitfield + Torrent Revision).
    pub fn handle_torrent_sync(&self, incoming: TorrentSyncMsg) -> Result<TorrentSyncMsg> {
        self.authorize_group_member(&incoming.group_id, &incoming.device.device_id, &incoming.join_proof)?;

        let updated = self.groups.update(&incoming.group_id, |g| {
            let mut incoming_all = incoming.peers.clone();
            incoming_all.push(incoming.device.clone());
            GroupRegistry::merge_pex_devices(g, &incoming_all);
            g.clone()
        })?;

        let iroh_id = self.iroh_node_id();
        let local_dev = updated
            .devices
            .get(&self.local_node_id)
            .cloned()
            .unwrap_or_else(|| GroupDevice {
                device_id: self.local_node_id.clone(),
                device_name: self.local_node_id.clone(),
                addr: self.lan_endpoint_url(),
                iroh_node_id: iroh_id.clone(),
                transport: if iroh_id.is_some() {
                    "iroh-quic".into()
                } else {
                    "local".into()
                },
                is_local: true,
                online: true,
                joined_at: Utc::now(),
                last_seen: Utc::now(),
                have_pieces: std::collections::BTreeSet::new(),
                uploaded_bytes: 0,
                downloaded_bytes: 0,
                device_profile: DeviceProfile::detect_local(),
                owner_vault_id: Some(self.vault_owner_id()),
                owner_name: Some(self.local_viewer().display_name),
            });

        let magnet = updated.magnet_with_iroh(&self.lan_endpoint_url(), iroh_id.as_deref());
        let proof = magnet.compute_join_proof(&self.local_node_id)?;
        Ok(TorrentSyncMsg {
            group_id: updated.id,
            device: local_dev,
            metadata_torrent: updated.metadata_torrent,
            peers: updated.devices.values().cloned().collect(),
            join_proof: proof,
        })
    }

    async fn push_torrent_sync_to_peers(&self, group: &SwarmGroup, proof: &str) {
        let Some(local_dev) = group.devices.get(&self.local_node_id).cloned() else {
            return;
        };
        let msg = TorrentSyncMsg {
            group_id: group.id.clone(),
            device: local_dev,
            metadata_torrent: group.metadata_torrent.clone(),
            peers: group.devices.values().cloned().collect(),
            join_proof: proof.to_string(),
        };

        let p2p_opt = self.iroh_p2p.read().clone();
        let my_iroh = self.iroh_node_id();

        for dev in group.devices.values() {
            if dev.device_id == self.local_node_id {
                continue;
            }

            let mut attempted_transport = false;
            let mut reply_opt: Option<TorrentSyncMsg> = None;

            // Try `iroh` QUIC first if remote has an `iroh_node_id`
            if let (Some(p2p), Some(remote_ir)) = (&p2p_opt, &dev.iroh_node_id) {
                if my_iroh.as_deref() != Some(remote_ir.as_str()) {
                    attempted_transport = true;
                    if let Ok(P2pResponse::Sync(reply)) =
                        p2p.request(remote_ir, &P2pRequest::Sync(msg.clone())).await
                    {
                        reply_opt = Some(reply);
                    }
                }
            }

            // Fallback to direct HTTP/LAN
            if reply_opt.is_none()
                && (dev.addr.starts_with("http://") || dev.addr.starts_with("https://"))
            {
                attempted_transport = true;
                let url = format!("{}/_peer/torrent/sync", dev.addr.trim_end_matches('/'));
                if let Ok(resp) = self
                    .http_client
                    .post(&url)
                    .timeout(Duration::from_secs(4))
                    .json(&msg)
                    .send()
                    .await
                {
                    if let Ok(reply) = resp.json::<TorrentSyncMsg>().await {
                        reply_opt = Some(reply);
                    }
                }
            }

            if let Some(reply) = reply_opt.filter(|reply| {
                reply.group_id == group.id
                    && reply.device.device_id == dev.device_id
                    && group.verify_join_proof(&reply.device.device_id, &reply.join_proof)
            }) {
                let remote_newer =
                    reply.metadata_torrent.revision > group.metadata_torrent.revision
                        || reply.metadata_torrent.metadata_info_hash
                            != group.metadata_torrent.metadata_info_hash;

                let updated_g = self.groups.update(&group.id, |g| {
                    let mut all = reply.peers.clone();
                    all.push(reply.device.clone());
                    GroupRegistry::merge_pex_devices(g, &all);
                    if let Some(d) = g.devices.get_mut(&dev.device_id) {
                        d.online = true;
                        d.last_seen = Utc::now();
                    }
                    if reply.metadata_torrent.revision > g.metadata_torrent.revision {
                        g.metadata_torrent = reply.metadata_torrent.clone();
                        for r in &reply.peers {
                            if g.is_device_revoked(&r.device_id) {
                                g.revoked_devices.insert(r.device_id.clone());
                            }
                        }
                    }
                    g.clone()
                });

                if let Ok(ref ug) = updated_g {
                    if !self.is_local_group_member(ug) {
                        let _ = self.purge_unauthorized_hive_metadata();
                        continue;
                    }
                }

                if remote_newer {
                    if let Ok(latest_g) = self.groups.get(&group.id) {
                        let iroh_seeders: Vec<String> = dev.iroh_node_id.clone().into_iter().collect();
                        let http_seeders = if dev.addr.starts_with("http://")
                            || dev.addr.starts_with("https://")
                        {
                            vec![dev.addr.clone()]
                        } else {
                            Vec::new()
                        };
                        let _ = self
                            .pull_group_metadata_and_pieces(&latest_g, &iroh_seeders, &http_seeders)
                            .await;
                        let _ = self.publish_group_metadata(&group.id);
                    }
                }
            } else if attempted_transport {
                let _ = self.groups.update(&group.id, |g| {
                    if let Some(d) = g.devices.get_mut(&dev.device_id) {
                        d.online = false;
                    }
                    g.clone()
                });
            }
        }
    }

    pub async fn sync_group(&self, group_id: &str) -> Result<GroupOverview> {
        let group = self.publish_group_metadata(group_id)?;
        let iroh_id = self.iroh_node_id();
        let magnet = group.magnet_with_iroh(&self.lan_endpoint_url(), iroh_id.as_deref());
        if let Ok(proof) = magnet.compute_join_proof(&self.local_node_id) {
            self.push_torrent_sync_to_peers(&group, &proof).await;
        }
        // Broadcast BEP-14 UDP LAN peer discovery beacon (carrying both HTTP URL & iroh EndpointId!)
        let mut beacon = LpdBeacon {
            group_id: group.id.clone(),
            device_id: self.local_node_id.clone(),
            http_url: self.lan_endpoint_url(),
            iroh_node_id: iroh_id.clone(),
            metadata_info_hash: group.metadata_torrent.metadata_info_hash.clone(),
            revision: group.metadata_torrent.revision,
            auth_tag: String::new(),
        };
        beacon.sign(&group)?;
        lpd::broadcast_beacon(&beacon).await;

        let latest = self.groups.get(group_id)?;
        let catalog = self.metadata.export_snapshot();
        Ok(self.build_group_overview(&latest, &catalog))
    }

    pub async fn sync_all_groups(&self) {
        let ids: Vec<String> = self.groups.list().into_iter().map(|g| g.id).collect();
        for id in ids {
            let _ = self.sync_group(&id).await;
        }
    }

    /// Add a local/simulated peer device into a Swarm Group and immediately sync metadata
    /// pieces + rarest-first object shards to its isolated on-disk store!
    pub async fn add_local_device_to_group(
        &self,
        group_id: &str,
        device_name: &str,
    ) -> Result<GroupOverview> {
        let dev_id = format!(
            "dev-{}-{}",
            s3_fly_core::slugify_bucket(device_name),
            &Uuid::new_v4().to_string()[..4]
        );
        let _ = self.add_virtual_host(&dev_id, "group-lan")?;
        let group = self.publish_group_metadata(group_id)?;
        let catalog = self.metadata.export_snapshot();
        let (meta_pieces, obj_pieces) = GroupRegistry::collect_group_pieces(&group, &catalog);

        let mut synced_hashes = std::collections::BTreeSet::new();
        let mut bytes_synced = 0u64;

        let target_peer = self.peers.get(&dev_id).map(|p| p.value().clone());
        if let Some(peer) = target_peer {
            for h in meta_pieces.iter().chain(obj_pieces.iter()) {
                if let Ok(Some(bytes)) = self.get_piece_raw(h) {
                    if peer.put_shard(h, &bytes).await.is_ok() {
                        bytes_synced += bytes.len() as u64;
                        synced_hashes.insert(h.clone());
                    }
                }
            }
        }

        let now = Utc::now();
        let updated = self.groups.update(group_id, |g| {
            g.devices.insert(
                dev_id.clone(),
                GroupDevice {
                    device_id: dev_id.clone(),
                    device_name: device_name.to_string(),
                    addr: format!("lan://{dev_id}"),
                    iroh_node_id: None,
                    transport: "local".into(),
                    is_local: true,
                    online: true,
                    joined_at: now,
                    last_seen: now,
                    have_pieces: synced_hashes,
                    uploaded_bytes: 0,
                    downloaded_bytes: bytes_synced,
                    device_profile: DeviceProfile::preset(DeviceClass::MacLaptop, device_name, 0.5),
                    owner_vault_id: Some(self.vault_owner_id()),
                    owner_name: Some(self.local_viewer().display_name),
                },
            );
            g.clone()
        })?;

        self.emit_event(
            OrganismEventKind::ViralMitosis,
            &dev_id,
            format!(
                "Device '{}' joined group '{}' and synced {} pieces ({} B) as a live Seeder",
                device_name,
                updated.name,
                updated.devices.get(&dev_id).map(|d| d.have_pieces.len()).unwrap_or(0),
                bytes_synced
            ),
        );

        Ok(self.build_group_overview(&updated, &catalog))
    }
}

/// Fast-path check for media/archive formats that are already entropy-coded so uploads
/// skip pointless CPU compression and fine-grain dedup scanning (10x faster mobile commits!).
fn is_already_compressed_media(key: &str, content_type: &str) -> bool {
    let ct = content_type.to_ascii_lowercase();
    if ct.starts_with("image/jpeg")
        || ct.starts_with("image/png")
        || ct.starts_with("image/heic")
        || ct.starts_with("image/heif")
        || ct.starts_with("image/webp")
        || ct.starts_with("video/")
        || ct.starts_with("audio/")
    {
        return true;
    }
    let ext = key.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
    matches!(
        ext.as_str(),
        "jpg"
            | "jpeg"
            | "png"
            | "heic"
            | "heif"
            | "webp"
            | "gif"
            | "mp4"
            | "mov"
            | "m4v"
            | "mkv"
            | "webm"
            | "mp3"
            | "m4a"
            | "aac"
            | "flac"
            | "zip"
            | "gz"
            | "bz2"
            | "xz"
            | "zst"
            | "7z"
            | "pdf"
    )
}

fn load_or_create_bee_name(path: &Path) -> String {
    if path.exists() {
        if let Ok(raw) = std::fs::read_to_string(path) {
            let trimmed = raw.trim();
            if !trimmed.is_empty() && trimmed != "Queen Bee" {
                return trimmed.to_string();
            }
        }
    }
    let user = std::env::var("USER")
        .or_else(|_| std::env::var("USERNAME"))
        .unwrap_or_else(|_| "Colony Bee".to_string());
    let pretty = if user.is_empty() {
        "Colony Bee".to_string()
    } else {
        let mut chars = user.chars();
        match chars.next() {
            Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
            None => "Colony Bee".to_string(),
        }
    };
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let _ = std::fs::write(path, &pretty);
    pretty
}

fn load_pollinator_passes(path: &Path) -> BTreeMap<String, PollinatorPass> {
    if path.exists() {
        if let Ok(raw) = std::fs::read_to_string(path) {
            if let Ok(parsed) = serde_json::from_str(&raw) {
                return parsed;
            }
        }
    }
    BTreeMap::new()
}

fn save_pollinator_passes(path: &Path, map: &BTreeMap<String, PollinatorPass>) -> Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let json =
        serde_json::to_vec_pretty(map).map_err(|e| S3FlyError::Serialization(e.to_string()))?;
    std::fs::write(path, json)?;
    Ok(())
}

fn load_s3_witnesses(data_dir: &Path, path: &Path) -> BTreeMap<String, S3WitnessConfig> {
    if let Ok(Some(raw)) = unseal_secret_file(data_dir, path, "s3-witnesses") {
        if let Ok(parsed) = serde_json::from_str(&raw) {
            return parsed;
        }
    }
    BTreeMap::new()
}

fn save_s3_witnesses(
    data_dir: &Path,
    path: &Path,
    map: &BTreeMap<String, S3WitnessConfig>,
) -> Result<()> {
    let json = serde_json::to_string(map).map_err(|e| S3FlyError::Serialization(e.to_string()))?;
    seal_secret_file(data_dir, path, "s3-witnesses", &json)
}

fn load_or_create_local_peer_secret(data_dir: &Path) -> Result<String> {
    let path = data_dir.join("peer-auth.key");
    let label = "peer-mesh-auth";
    if let Some(secret) = unseal_secret_file(data_dir, &path, label)? {
        return Ok(secret);
    }
    let mut bytes = [0_u8; 32];
    OsRng.fill_bytes(&mut bytes);
    let secret = hex::encode(bytes);
    seal_secret_file(data_dir, &path, label, &secret)?;
    Ok(secret)
}

fn load_or_create_personal_vault(data_dir: &Path, path: &Path) -> PersonalVaultKey {
    if let Ok(Some(phrase)) = unseal_secret_file(data_dir, path, "personal-vault") {
        let trimmed = phrase.trim();
        if trimmed.len() >= 8 {
            return PersonalVaultKey::from_recovery_phrase(trimmed);
        }
    }
    let key = PersonalVaultKey::generate();
    let _ = seal_secret_file(data_dir, path, "personal-vault", key.recovery_phrase());
    key
}

fn compute_lan_endpoint(bind_addr: &str) -> String {
    let clean = bind_addr
        .trim_start_matches("http://")
        .trim_start_matches("https://");
    let port = clean.rsplit(':').next().unwrap_or("9000");
    if clean.starts_with("0.0.0.0:") {
        if let Some(lan_ip) = detect_lan_ip() {
            return format!("http://{lan_ip}:{port}");
        }
        return format!("http://127.0.0.1:{port}");
    }
    if clean.starts_with("127.0.0.1:") {
        return format!("http://{clean}");
    }
    format!("http://{clean}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn ten_host_hive_survives_three_dead_nodes_and_bit_rot_then_self_heals() {
        let dir = std::env::temp_dir().join(format!("s3-fly-hive-{}", Uuid::new_v4()));
        let hive = HiveOrganism::boot(
            &dir,
            "bee-queen",
            "127.0.0.1:9000",
            "az-alpha",
            9, // 10 total independent on-disk hosts -> RS(6, 4) > 11 nines!
            "test-cluster-secret",
            SigV4Credentials::default(),
        )
        .unwrap();
        hive.set_local_device_profile(DeviceProfile::preset(
            DeviceClass::LinuxServerNas,
            "Primary test host",
            1.0,
        ));

        hive.create_bucket("bio-vault").unwrap();
        let payload = Bytes::from("Eleven nines bio-distributed S3-Fly payload! ".repeat(200));
        let meta = hive
            .put_object(
                "bio-vault",
                "dna/genome.bin",
                payload.clone(),
                "application/octet-stream".into(),
                BTreeMap::new(),
                None,
            )
            .await
            .unwrap();
        assert_eq!(meta.shards.len(), 10);

        // Flush L1 cache so GET must traverse the erasure-coded swarm
        hive.cache.invalidate_prefix("bio-vault/");

        // Kill 3 hosts + inject silent disk bit-rot on a 4th host = 4 simultaneous faults!
        hive.kill_node("bee-host-01").unwrap();
        hive.kill_node("bee-host-04").unwrap();
        hive.kill_node("bee-host-07").unwrap();
        let rot = hive.inject_bit_rot().unwrap();
        assert!(rot.injected);

        // Read MUST STILL SUCCEED via hedged quorum + BLAKE3 immune filter + RS(6,4) reconstruction!
        let (_, recovered) = hive
            .get_object("bio-vault", "dna/genome.bin", None)
            .await
            .unwrap();
        assert_eq!(recovered, payload);

        // Revive hosts & trigger Macrophage healing sweep
        hive.revive_node("bee-host-01").unwrap();
        hive.revive_node("bee-host-04").unwrap();
        hive.revive_node("bee-host-07").unwrap();
        hive.heal_swarm().await.unwrap();

        // Trigger AI Cortex evolutionary optimization step
        let decision = hive.evolve_cortex();
        assert_eq!(decision.generation, 1);

        let status = hive.organism_status();
        assert!(status.total_heals >= 1);
        assert_eq!(status.alive_nodes, 10);
        assert!(status.durability.meets_eleven_nines);
        assert!(status.durability.meets_four_nines_availability);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn default_bucket_delete_converges_after_stale_peer_replays() {
        let dir = std::env::temp_dir().join(format!("s3-fly-delete-{}", Uuid::new_v4()));
        let boot = |id: &str, addr: &str| {
            HiveOrganism::boot(
                dir.join(id),
                id,
                addr,
                "az-alpha",
                9,
                "test-cluster-secret",
                SigV4Credentials::default(),
            )
            .unwrap()
        };
        let peer_a = boot("peer-a", "127.0.0.1:9210");
        let peer_b = boot("peer-b", "127.0.0.1:9211");
        let bucket = "shared-files";
        let key = "report.txt";

        peer_a.create_bucket(bucket).unwrap();
        let first = peer_a
            .put_object(
                bucket,
                key,
                Bytes::from_static(b"old contents"),
                "text/plain".into(),
                BTreeMap::new(),
                None,
            )
            .await
            .unwrap();
        peer_b.merge_gossip(peer_a.build_gossip_message()).unwrap();
        assert_eq!(
            peer_b.head_object(bucket, key, None).unwrap().revision_id,
            first.revision_id
        );

        assert_eq!(
            peer_a.delete_object(bucket, key, None, "test-client").unwrap(),
            (false, None)
        );
        let stale = peer_b.build_gossip_message();
        peer_a.merge_gossip(stale.clone()).unwrap();
        assert!(matches!(
            peer_a.get_object(bucket, key, None).await,
            Err(S3FlyError::NoSuchKey(_))
        ));

        let peer_b_digests = peer_b.metadata.catalog_digest().bucket_digests;
        let deleted = peer_a.build_gossip_message_for_digests(Some(&peer_b_digests));
        let wire = serde_json::to_vec(&deleted).unwrap();
        peer_b
            .merge_gossip(serde_json::from_slice(&wire).unwrap())
            .unwrap();
        peer_b.merge_gossip(stale).unwrap();
        assert!(matches!(
            peer_b.head_object(bucket, key, None),
            Err(S3FlyError::NoSuchKey(_))
        ));
        assert!(peer_b
            .list_objects_v2(bucket, "", None, 100, None)
            .unwrap()
            .contents
            .is_empty());
        assert!(peer_b.list_object_versions(bucket, "").unwrap().is_empty());
        assert!(peer_b.metadata.all_referenced_shard_hashes().is_empty());

        drop(peer_b);
        let peer_b = boot("peer-b", "127.0.0.1:9211");
        assert!(matches!(
            peer_b.head_object(bucket, key, None),
            Err(S3FlyError::NoSuchKey(_))
        ));

        let replacement = peer_a
            .put_object(
                bucket,
                key,
                Bytes::from_static(b"recreated contents"),
                "text/plain".into(),
                BTreeMap::new(),
                None,
            )
            .await
            .unwrap();
        peer_b.merge_gossip(peer_a.build_gossip_message()).unwrap();
        peer_b.merge_gossip(deleted).unwrap();
        assert_eq!(
            peer_b.head_object(bucket, key, None).unwrap().revision_id,
            replacement.revision_id
        );

        assert_eq!(
            peer_b
                .delete_object(bucket, key, Some("null"), "test-client")
                .unwrap(),
            (false, Some("null".into()))
        );
        peer_b.metadata.delete_bucket(bucket).unwrap();
        drop(peer_a);
        drop(peer_b);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn storage_visibility_zero_knowledge_vault_and_folder_browser_search() {
        let dir = std::env::temp_dir().join(format!("s3-fly-vault-{}", Uuid::new_v4()));
        let hive = HiveOrganism::boot(
            &dir,
            "mac-alice",
            "127.0.0.1:9110",
            "az-alpha",
            9,
            "cluster-secret",
            SigV4Credentials::default(),
        )
        .unwrap();

        let grp = hive
            .create_group_with_passphrase("Family Hive", Some("sunflower-99"), Some("family-shared"))
            .unwrap();

        // 1. Common bucket (shared with group)
        hive.create_folder("family-shared", "photos/2026").await.unwrap();
        hive.put_object(
            "family-shared",
            "photos/2026/beach-notes.txt",
            Bytes::from("Hello from Maui!"),
            "text/plain".into(),
            BTreeMap::new(),
            None,
        )
        .await
        .unwrap();

        // 2. Private Vault bucket (zero-knowledge encrypted, yet RS shards replicated across group)
        hive.create_bucket_with_visibility(
            "alice-private",
            StorageVisibility::PrivateVault,
            Some(&grp.group.id),
        )
        .unwrap();
        hive.put_object(
            "alice-private",
            "taxes/2026-return.txt",
            Bytes::from("TOP SECRET TAX RETURN"),
            "text/plain".into(),
            BTreeMap::new(),
            None,
        )
        .await
        .unwrap();

        // 3. Local-Only bucket (never included in group torrent!)
        hive.create_bucket_with_visibility("mac-scratch", StorageVisibility::LocalOnly, None)
            .unwrap();
        hive.put_object(
            "mac-scratch",
            "temp.txt",
            Bytes::from("local scratch"),
            "text/plain".into(),
            BTreeMap::new(),
            None,
        )
        .await
        .unwrap();

        // Verify group catalog slicing:
        // - family-shared keeps plaintext key
        // - alice-private scrubs plaintext key to opaque vault/<hex>.enc while preserving shards!
        // - mac-scratch is excluded completely
        let latest_grp = hive.groups.get(&grp.group.id).unwrap();
        let snap = hive.metadata.export_snapshot();
        let sliced = GroupRegistry::slice_catalog_for_group(&latest_grp, &snap);
        assert!(sliced.buckets.contains_key("family-shared"));
        assert!(sliced.buckets.contains_key("alice-private"));
        assert!(!sliced.buckets.contains_key("mac-scratch"));

        let vault_objs = sliced.objects.get("alice-private").unwrap();
        assert!(!vault_objs.contains_key("taxes/2026-return.txt"));
        assert!(vault_objs.keys().next().unwrap().starts_with("vault/"));

        // Verify folder browsing & breadcrumbs
        let root_view = hive.browse_bucket("family-shared", "").unwrap();
        assert_eq!(root_view.folders.len(), 1);
        assert_eq!(root_view.folders[0].name, "photos");

        let sub_view = hive.browse_bucket("family-shared", "photos/2026").unwrap();
        assert_eq!(sub_view.files.len(), 1);
        assert_eq!(sub_view.files[0].name, "beach-notes.txt");
        assert!(sub_view.files[0].previewable);

        // Verify preview & global fuzzy search
        let prev = hive
            .preview_object("family-shared", "photos/2026/beach-notes.txt")
            .await
            .unwrap();
        assert_eq!(prev.kind, "text");
        assert_eq!(prev.text_preview.as_deref(), Some("Hello from Maui!"));

        let hits = hive.search_all("beach").files;
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].name, "beach-notes.txt");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn per_file_scope_isolation_pollinator_passes_and_youth_migration() {
        let dir = std::env::temp_dir().join(format!("s3-hive-lanes-{}", Uuid::new_v4()));
        let hive = HiveOrganism::boot(
            &dir,
            "bee-queen-01",
            "127.0.0.1:9122",
            "az-alpha",
            9, // includes 2 aging devices (bee-host-08 5.8yr, bee-host-09 6.5yr) & 7 fresh Macs/iPhones!
            "cluster-secret",
            SigV4Credentials::default(),
        )
        .unwrap();

        hive.create_bucket("family-hive").unwrap();
        let owner = hive.local_viewer();

        // Upload 3 distinct files into the SAME bucket under 3 different lanes: Common, Private, Local!
        hive.put_object_scoped(
            "family-hive",
            "vacation.txt",
            Bytes::from("Shared family photo list"),
            "text/plain".into(),
            BTreeMap::new(),
            None,
            Some(StorageVisibility::Common),
            Some(&owner),
        )
        .await
        .unwrap();

        hive.put_object_scoped(
            "family-hive",
            "passport.txt",
            Bytes::from("My private passport scan"),
            "text/plain".into(),
            BTreeMap::new(),
            None,
            Some(StorageVisibility::PrivateVault),
            Some(&owner),
        )
        .await
        .unwrap();

        hive.put_object_scoped(
            "family-hive",
            "mac-draft.txt",
            Bytes::from("Local Mac scratchpad"),
            "text/plain".into(),
            BTreeMap::new(),
            None,
            Some(StorageVisibility::LocalOnly),
            Some(&owner),
        )
        .await
        .unwrap();

        // 1. Owner sees strict per-lane separation: NO file appears in the wrong tab!
        let common_view = hive
            .browse_bucket_for_viewer("family-hive", "", Some(StorageVisibility::Common), &owner)
            .unwrap();
        assert_eq!(common_view.files.len(), 1);
        assert_eq!(common_view.files[0].name, "vacation.txt");
        assert_eq!(common_view.common_count, 1);
        assert_eq!(common_view.private_count, 1);
        assert_eq!(common_view.local_count, 1);

        let private_view = hive
            .browse_bucket_for_viewer(
                "family-hive",
                "",
                Some(StorageVisibility::PrivateVault),
                &owner,
            )
            .unwrap();
        assert_eq!(private_view.files.len(), 1);
        assert_eq!(private_view.files[0].name, "passport.txt");

        let local_view = hive
            .browse_bucket_for_viewer("family-hive", "", Some(StorageVisibility::LocalOnly), &owner)
            .unwrap();
        assert_eq!(local_view.files.len(), 1);
        assert_eq!(local_view.files[0].name, "mac-draft.txt");

        // 2. Issue a Pollinator Guest Pass for a visiting friend ("Alex")
        let pass = hive
            .issue_pollinator_pass("Alex", Vec::new(), true, Some(24))
            .unwrap();
        assert!(pass.pass_id.starts_with("pol-"));
        let pollinator = hive.resolve_viewer_by_pass(&pass.pass_id).unwrap();

        // Pollinator sees Common file ONLY (private_count == 0, local_count == 0!)
        let guest_common = hive
            .browse_bucket_for_viewer(
                "family-hive",
                "",
                Some(StorageVisibility::Common),
                &pollinator,
            )
            .unwrap();
        assert_eq!(guest_common.files.len(), 1);
        assert_eq!(guest_common.files[0].name, "vacation.txt");
        assert_eq!(guest_common.private_count, 0);
        assert_eq!(guest_common.local_count, 0);

        // Pollinator CANNOT view Private or Local files, CANNOT download them, and CANNOT search them!
        let guest_priv = hive
            .browse_bucket_for_viewer(
                "family-hive",
                "",
                Some(StorageVisibility::PrivateVault),
                &pollinator,
            )
            .unwrap();
        assert!(guest_priv.vault_locked);
        assert!(guest_priv.files.is_empty());

        assert!(hive
            .get_object_for_viewer("family-hive", "passport.txt", None, &pollinator)
            .await
            .is_err());
        assert!(hive
            .get_object_for_viewer("family-hive", "mac-draft.txt", None, &pollinator)
            .await
            .is_err());
        assert!(hive
            .search_all_for_viewer("passport", &pollinator)
            .files
            .is_empty());

        // Pollinator CAN upload to Common (tagged as "Alex (Pollinator)"), CANNOT upload to Private!
        let guest_up = hive
            .put_object_scoped(
                "family-hive",
                "alex-hello.txt",
                Bytes::from("Hey from Alex!"),
                "text/plain".into(),
                BTreeMap::new(),
                None,
                Some(StorageVisibility::Common),
                Some(&pollinator),
            )
            .await
            .unwrap();
        assert_eq!(guest_up.uploaded_by_name, "Alex (Pollinator)");
        assert!(hive
            .put_object_scoped(
                "family-hive",
                "sneaky.txt",
                Bytes::from("nope"),
                "text/plain".into(),
                BTreeMap::new(),
                None,
                Some(StorageVisibility::PrivateVault),
                Some(&pollinator),
            )
            .await
            .is_err());

        // Revoking the Pollinator Pass invalidates it immediately
        hive.revoke_pollinator_pass(&pass.pass_id).unwrap();
        assert!(hive.resolve_viewer_by_pass(&pass.pass_id).is_none());

        // 3. Autonomous Youth Migration shifts shards off aging 5.8yr / 6.5yr devices -> newer Macs/iPhones!
        let mig = hive.migrate_from_aging_devices().await.unwrap();
        assert!(mig.aging_nodes_scanned >= 2);
        assert!(mig.youth_targets_available >= 5);
        assert!(
            mig.shards_migrated >= 1,
            "expected at least 1 shard migrated off aging drives, got 0"
        );
        // Verify objects still decrypt 100% cleanly after Youth Migration!
        hive.cache.invalidate_prefix("family-hive/");
        let (_, plain) = hive
            .get_object_for_viewer("family-hive", "passport.txt", None, &owner)
            .await
            .unwrap();
        assert_eq!(plain, Bytes::from("My private passport scan"));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn chunked_striping_range_seek_streaming_multipart_gc_and_group_revocation() {
        let dir = std::env::temp_dir().join(format!("s3-hive-part1-{}", Uuid::new_v4()));
        let hive = HiveOrganism::boot(
            &dir,
            "mac-master",
            "127.0.0.1:9133",
            "az-alpha",
            9,
            "part1-hardening-secret",
            SigV4Credentials::default(),
        )
        .unwrap();

        // Use 64 KiB stripes so a 220 KiB payload exercises 4 independent encrypted RS(6,4) stripes!
        hive.set_stripe_size(64 * 1024);
        hive.create_bucket("videos").unwrap();
        let owner = hive.local_viewer();

        // 1. Multi-stripe PUT & O(1) Stripe-Selective Range Read
        let big: Vec<u8> = (0..(220 * 1024)).map(|i| ((i * 31 + 7) % 251) as u8).collect();
        let meta = hive
            .put_object(
                "videos",
                "trip-4k.mp4",
                Bytes::from(big.clone()),
                "video/mp4".into(),
                BTreeMap::new(),
                None,
            )
            .await
            .unwrap();
        assert_eq!(meta.stripes.len(), 4, "220 KiB / 64 KiB should create 4 stripes");

        // Flush L1 cache so range seek MUST traverse the erasure-coded stripes!
        hive.cache.invalidate_prefix("videos/");
        let start = 140 * 1024u64; // strictly inside stripe #2 [128 KiB .. 192 KiB)
        let end = start + 1023;
        let (_, slice, stripes_decoded) = hive
            .get_object_range_for_viewer("videos", "trip-4k.mp4", None, start, end, &owner)
            .await
            .unwrap();
        assert_eq!(stripes_decoded, 1, "O(1) seek must decode ONLY 1 stripe out of 4!");
        assert_eq!(slice.as_ref(), &big[start as usize..=end as usize]);

        // Full read also reassembles all 4 stripes byte-exact
        let (_, full) = hive.get_object("videos", "trip-4k.mp4", None).await.unwrap();
        assert_eq!(full.as_ref(), big.as_slice());

        // 2. Zero-OOM Streaming Multipart Complete directly from disk part files -> 3 stripes
        let up = hive
            .create_multipart_upload("videos", "streamed.bin", "application/octet-stream".into(), BTreeMap::new())
            .unwrap();
        let p1 = vec![0x41u8; 70 * 1024];
        let p2 = vec![0x42u8; 80 * 1024];
        let r1 = hive.upload_part(&up.upload_id, 1, &p1).unwrap();
        let r2 = hive.upload_part(&up.upload_id, 2, &p2).unwrap();
        let mp_meta = hive
            .complete_multipart_upload(&up.upload_id, &[(1, r1.etag), (2, r2.etag)])
            .await
            .unwrap();
        assert_eq!(mp_meta.stripes.len(), 3);
        let (_, mp_bytes) = hive.get_object("videos", "streamed.bin", None).await.unwrap();
        let mut expected_mp = p1;
        expected_mp.extend_from_slice(&p2);
        assert_eq!(mp_bytes.as_ref(), expected_mp.as_slice());

        // 3. Safe Reference-Counted Orphan Shard GC reclaims deleted object's shards!
        hive.delete_object("videos", "streamed.bin", None, "test-client")
            .unwrap();
        let gc = hive.gc_orphan_shards(0).unwrap();
        assert!(gc.shards_deleted >= 30, "expected >=30 deleted shards (3 stripes * 10), got {}", gc.shards_deleted);
        assert!(gc.bytes_reclaimed > 0);
        // Live object `trip-4k.mp4` MUST remain 100% intact after GC!
        hive.cache.invalidate_prefix("videos/");
        let (_, still_live) = hive.get_object("videos", "trip-4k.mp4", None).await.unwrap();
        assert_eq!(still_live.as_ref(), big.as_slice());

        // 4. Group Member Revocation & Forward Key Epoch Rotation
        let grp = hive
            .create_group_with_passphrase("Crew", Some("autumn-breeze-2026"), Some("crew-shared"))
            .unwrap();
        let before_rev = hive
            .put_object(
                "crew-shared",
                "epoch1.txt",
                Bytes::from("pre-revocation doc"),
                "text/plain".into(),
                BTreeMap::new(),
                None,
            )
            .await
            .unwrap();
        assert_eq!(before_rev.key_epoch, 1);

        let rev_ov = hive.revoke_group_device(&grp.group.id, "lost-macbook").unwrap();
        assert_eq!(rev_ov.group.key_epoch, 2);
        assert!(rev_ov.group.is_device_revoked("lost-macbook"));

        let after_rev = hive
            .put_object(
                "crew-shared",
                "epoch2.txt",
                Bytes::from("post-revocation secret"),
                "text/plain".into(),
                BTreeMap::new(),
                None,
            )
            .await
            .unwrap();
        assert_eq!(after_rev.key_epoch, 2);

        // Active owner can still decrypt BOTH epoch-1 and epoch-2 files cleanly!
        hive.cache.invalidate_prefix("crew-shared/");
        assert_eq!(
            hive.get_object("crew-shared", "epoch1.txt", None).await.unwrap().1,
            Bytes::from("pre-revocation doc")
        );
        assert_eq!(
            hive.get_object("crew-shared", "epoch2.txt", None).await.unwrap().1,
            Bytes::from("post-revocation secret")
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn bidirectional_folder_sync_conflict_preservation_and_smart_wear_youth_migration() {
        let dir = std::env::temp_dir().join(format!("s3-hive-part2-{}", Uuid::new_v4()));
        let sync_dir = dir.join("FamilyFinder");
        let hive = HiveOrganism::boot(
            &dir,
            "mac-studio",
            "127.0.0.1:9144",
            "az-alpha",
            9,
            "part2-sync-secret",
            SigV4Credentials::default(),
        )
        .unwrap();

        hive.create_bucket("family-drive").unwrap();

        // 1. Seed a remote file in Hive BEFORE attaching local folder
        hive.put_object(
            "family-drive",
            "docs/welcome.txt",
            Bytes::from("Hello from remote Hive!"),
            "text/plain".into(),
            BTreeMap::new(),
            None,
        )
        .await
        .unwrap();

        // Seed a local file + an ignored .DS_Store inside the local folder
        std::fs::create_dir_all(sync_dir.join("photos")).unwrap();
        std::fs::write(sync_dir.join("photos/beach.txt"), b"Local beach photo notes").unwrap();
        std::fs::write(sync_dir.join(".DS_Store"), b"mac-junk").unwrap();

        let rule = hive
            .folder_sync
            .add_rule(
                sync_dir.clone(),
                "family-drive".into(),
                String::new(),
                StorageVisibility::Common,
            )
            .unwrap();

        // First bidirectional pass: uploads beach.txt, downloads docs/welcome.txt, ignores .DS_Store!
        let r1 = hive.folder_sync.sync_rule_once(&hive, &rule.id).await.unwrap();
        assert_eq!(r1.uploaded, 1);
        assert_eq!(r1.downloaded, 1);
        assert_eq!(r1.conflicts_preserved, 0);
        assert_eq!(
            std::fs::read(sync_dir.join("docs/welcome.txt")).unwrap(),
            b"Hello from remote Hive!"
        );
        assert_eq!(
            hive.get_object("family-drive", "photos/beach.txt", None)
                .await
                .unwrap()
                .1,
            Bytes::from("Local beach photo notes")
        );
        assert!(hive.get_object("family-drive", ".DS_Store", None).await.is_err());

        // 2. Simulate true offline conflict: BOTH local disk AND remote Hive modify docs/welcome.txt!
        std::fs::write(sync_dir.join("docs/welcome.txt"), b"Offline local edit on Mac").unwrap();
        hive.put_object(
            "family-drive",
            "docs/welcome.txt",
            Bytes::from("Remote edit from friend"),
            "text/plain".into(),
            BTreeMap::new(),
            None,
        )
        .await
        .unwrap();

        let r2 = hive.folder_sync.sync_rule_once(&hive, &rule.id).await.unwrap();
        assert_eq!(r2.conflicts_preserved, 1);
        assert_eq!(
            std::fs::read(sync_dir.join("docs/welcome.txt")).unwrap(),
            b"Remote edit from friend"
        );
        let conflict_file = sync_dir.join("docs/welcome.sync-conflict-mac-studio.txt");
        assert!(conflict_file.exists(), "conflict copy must be preserved with zero data loss!");
        assert_eq!(
            std::fs::read(&conflict_file).unwrap(),
            b"Offline local edit on Mac"
        );

        // 3. Clean local delete propagates to Hive
        std::fs::remove_file(sync_dir.join("photos/beach.txt")).unwrap();
        let r3 = hive.folder_sync.sync_rule_once(&hive, &rule.id).await.unwrap();
        assert_eq!(r3.deleted_remote, 1);
        assert!(hive.get_object("family-drive", "photos/beach.txt", None).await.is_err());

        // 4. Hardware SMART wear (>=75%) on a young host triggers proactive Youth Migration!
        hive.report_node_smart_wear("bee-host-01", 86).unwrap();
        let mig = hive.migrate_from_aging_devices().await.unwrap();
        assert!(mig.aging_nodes_scanned >= 3); // 2 old + 1 SMART-worn NVMe!

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn option_a_cryptographic_user_identity_linking_migrates_private_vault_and_unifies_devices() {
        let dir_mac = std::env::temp_dir().join(format!("s3-hive-mac-{}", Uuid::new_v4()));
        let dir_phone = std::env::temp_dir().join(format!("s3-hive-iphone-{}", Uuid::new_v4()));

        let mac = HiveOrganism::boot(
            &dir_mac,
            "mac-studio",
            "127.0.0.1:9181",
            "az-alpha",
            0,
            "option-a-secret",
            SigV4Credentials::default(),
        )
        .unwrap();
        mac.set_local_bee_name("Samarth").unwrap();

        let iphone = HiveOrganism::boot(
            &dir_phone,
            "iphone-16",
            "127.0.0.1:0",
            "ios-mobile",
            0,
            "option-a-secret",
            SigV4Credentials::default(),
        )
        .unwrap();
        iphone.set_local_bee_name("Mobile").unwrap();
        iphone.create_bucket("my-hive").unwrap();

        // iPhone uploads a Private Lockbox file BEFORE linking to Mac's 16-word User Identity!
        let old_iphone_vid = iphone.vault_owner_id();
        assert_ne!(mac.vault_owner_id(), old_iphone_vid);
        let priv_meta = iphone
            .put_object_scoped(
                "my-hive",
                "passport-scan.txt",
                Bytes::from("Secret iPhone Passport"),
                "text/plain".into(),
                BTreeMap::new(),
                None,
                Some(StorageVisibility::PrivateVault),
                None,
            )
            .await
            .unwrap();
        assert_eq!(priv_meta.uploaded_from_device, "iPhone");

        // Now iPhone scans Mac's QR pairing URI (`s3fly://identity?v=1&n=Samarth&p=...`)!
        let mac_vault = mac.vault_info();
        assert!(mac_vault.identity_uri.starts_with("s3fly://identity?v=1&"));
        let report = iphone
            .link_user_identity(&mac_vault.identity_uri)
            .await
            .unwrap();

        // Both devices now share the EXACT same Cryptographic User Identity!
        assert_eq!(report.vault.owner_id, mac_vault.owner_id);
        assert_eq!(iphone.vault_owner_id(), mac.vault_owner_id());
        assert_eq!(iphone.local_viewer().bee_id, mac.local_viewer().bee_id);
        assert_eq!(iphone.local_viewer().display_name, "Samarth");
        assert_eq!(report.migrated_private_files, 1);

        // Zero data loss: the pre-existing Private Lockbox file is STILL 100% decryptable under the linked User Identity!
        let new_viewer = iphone.local_viewer();
        let (re_meta, plain) = iphone
            .get_object_for_viewer("my-hive", "passport-scan.txt", None, &new_viewer)
            .await
            .unwrap();
        assert_eq!(plain, Bytes::from("Secret iPhone Passport"));
        assert_eq!(re_meta.vault_owner_id.as_deref(), Some(mac_vault.owner_id.as_str()));
        assert_eq!(re_meta.uploaded_from_device, "iPhone");

        let _ = std::fs::remove_dir_all(&dir_mac);
        let _ = std::fs::remove_dir_all(&dir_phone);
    }

    #[tokio::test]
    async fn folder_sync_paginates_past_1000_entries_and_preserves_original_on_conflict_copy_failure() {
        let dir = std::env::temp_dir().join(format!("s3-fly-sync-page-{}", Uuid::new_v4()));
        let sync_dir = dir.join("local-sync");
        std::fs::create_dir_all(&sync_dir).unwrap();

        let hive = HiveOrganism::boot(
            &dir,
            "bee-sync-page",
            "127.0.0.1:0",
            "az-alpha",
            0,
            "sync-page-secret",
            SigV4Credentials::default(),
        )
        .unwrap();
        hive.create_bucket("big-bucket").unwrap();

        // Populate 1,020 remote metadata entries alphabetically BEFORE `"zzz-local-file.txt"`
        // so `"zzz-local-file.txt"` sits on ListObjectsV2 page 2 (past the 1,000-entry page limit!).
        let viewer = hive.local_viewer();
        for i in 0..1020usize {
            let key = format!("other/item-{i:04}.txt");
            let meta = ObjectMetadata {
                bucket: "big-bucket".into(),
                key,
                version_id: "null".into(),
                revision_id: Uuid::new_v4().to_string(),
                encryption_version_id: Some("null".into()),
                is_delete_marker: false,
                is_latest: true,
                size: 4,
                etag: "\"abcd\"".into(),
                content_type: "text/plain".into(),
                blake3_root: format!("root-{i:04}"),
                user_metadata: BTreeMap::new(),
                tags: BTreeMap::new(),
                storage_class: "STANDARD".into(),
                encrypted: false,
                sse_nonce: None,
                created_at: Utc::now(),
                erasure_profile: ErasureProfile::compact(),
                encoded_payload_len: 4,
                shards: Vec::new(),
                stripes: Vec::new(),
                hlc: hive.metadata.tick_hlc("bee-sync-page"),
                key_epoch: 0,
                access_count: 0,
                last_accessed: Utc::now(),
                storage_scope: StorageVisibility::Common,
                uploaded_by_id: viewer.bee_id.clone(),
                uploaded_by_name: viewer.display_name.clone(),
                uploaded_from_device: "Mac".into(),
                vault_owner_id: None,
                encrypted_key_b64: None,
                encrypted_key_nonce: None,
                redundancy_strategy: None,
                object_class: None,
                compression: CompressionCodec::None,
                original_uncompressed_size: 4,
                dedup_chunks: Vec::new(),
                manifest_signature_hex: None,
                manifest_signer_pubkey_hex: None,
                write_count: 1,
            };
            hive.metadata.put_object_meta(meta).unwrap();
        }

        // Sync only prefix `"synced"` while bucket itself has > 1,020 entries before `"synced/..."`
        let rule = hive
            .folder_sync
            .add_rule(
                sync_dir.clone(),
                "big-bucket".into(),
                "synced".into(),
                StorageVisibility::Common,
            )
            .unwrap();

        let local_file = sync_dir.join("zzz-keep-me.txt");
        std::fs::write(&local_file, b"precious-local-bytes").unwrap();

        // Pass 1: Uploads `synced/zzz-keep-me.txt` (entry #1,021 in bucket -> on page 2!)
        let rep1 = hive.folder_sync.sync_rule_once(&hive, &rule.id).await.unwrap();
        assert_eq!(rep1.uploaded, 1);
        assert_eq!(rep1.deleted_local, 0);
        assert!(local_file.exists());

        // Pass 2: Must paginate across page 1 (1,000 entries) AND page 2 to see `synced/zzz-keep-me.txt`
        // and MUST NOT delete the local file!
        let rep2 = hive.folder_sync.sync_rule_once(&hive, &rule.id).await.unwrap();
        assert_eq!(rep2.deleted_local, 0, "must never delete local file that exists on page 2!");
        assert_eq!(rep2.unchanged, 1);
        assert_eq!(
            std::fs::read(&local_file).unwrap(),
            b"precious-local-bytes"
        );

        // Now force a conflict on `zzz-keep-me.txt` AND block conflict-copy creation by placing
        // a directory at the conflict path: original local file MUST be preserved untouched!
        std::fs::write(&local_file, b"unsaved-local-edit-must-survive").unwrap();
        hive.put_object_scoped(
            "big-bucket",
            "synced/zzz-keep-me.txt",
            Bytes::from_static(b"remote-concurrent-edit"),
            "text/plain".into(),
            BTreeMap::new(),
            None,
            Some(StorageVisibility::Common),
            Some(&viewer),
        )
        .await
        .unwrap();

        let blocked_conflict =
            crate::folder_sync::make_conflict_path(&local_file, &hive.local_node_id);
        std::fs::create_dir_all(&blocked_conflict).unwrap();

        let rep3 = hive.folder_sync.sync_rule_once(&hive, &rule.id).await.unwrap();
        assert_eq!(
            rep3.conflicts_preserved, 0,
            "conflict must not report preserved when saving conflict copy failed"
        );
        assert_eq!(
            std::fs::read(&local_file).unwrap(),
            b"unsaved-local-edit-must-survive",
            "original local file must remain untouched when saving conflict copy fails!"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn encrypted_snapshot_restore_preserves_aad_context_and_decrypts_in_versioned_bucket() {
        let dir = std::env::temp_dir().join(format!("s3-fly-snap-aad-{}", Uuid::new_v4()));
        let hive = HiveOrganism::boot(
            &dir,
            "bee-snap-aad",
            "127.0.0.1:0",
            "az-alpha",
            2,
            "snapshot-aad-secret",
            SigV4Credentials::default(),
        )
        .unwrap();

        // Versioned + encrypted bucket (AES-256-GCM enabled by default)
        hive.create_bucket("vault-docs").unwrap();
        hive.set_bucket_versioning("vault-docs", VersioningState::Enabled)
            .unwrap();

        let common_payload = Bytes::from_static(
            b"Quarterly audited financials encrypted with AES-256-GCM in a versioned bucket!",
        );
        let private_payload = Bytes::from_static(
            b"Zero-knowledge personal vault key material encrypted before sharding!",
        );

        let viewer = hive.local_viewer();
        let orig_common = hive
            .put_object_scoped(
                "vault-docs",
                "reports/q4.txt",
                common_payload.clone(),
                "text/plain".into(),
                BTreeMap::new(),
                None,
                Some(StorageVisibility::Common),
                Some(&viewer),
            )
            .await
            .unwrap();
        assert!(orig_common.encrypted);
        assert_ne!(orig_common.version_id, "null");

        let orig_private = hive
            .put_object_scoped(
                "vault-docs",
                "private/keys.txt",
                private_payload.clone(),
                "text/plain".into(),
                BTreeMap::new(),
                None,
                Some(StorageVisibility::PrivateVault),
                Some(&viewer),
            )
            .await
            .unwrap();
        assert!(orig_private.encrypted);
        assert_ne!(orig_private.version_id, "null");

        // Take WORM-locked immutable recovery snapshot
        let snap = hive
            .create_immutable_snapshot("Before Ransomware", Some("vault-docs".into()), 30)
            .unwrap();
        assert_eq!(snap.object_count, 2);

        // Simulate ransomware wipe / overwrite
        hive.delete_object("vault-docs", "reports/q4.txt", None, "attacker")
            .unwrap();
        hive.delete_object("vault-docs", "private/keys.txt", None, "attacker")
            .unwrap();
        assert!(hive.get_object("vault-docs", "reports/q4.txt", None).await.is_err());

        // Restore snapshot (assigns brand-new `restore-...` version_id!)
        let restored_count = hive.restore_immutable_snapshot(&snap.snapshot_id).unwrap();
        assert_eq!(restored_count, 2);

        // Clear L1 cache completely so GET MUST reconstruct RS shards & run AES-256-GCM AAD auth!
        hive.cache.invalidate_prefix("");

        let (restored_common_meta, restored_common_bytes) = hive
            .get_object_for_viewer("vault-docs", "reports/q4.txt", None, &viewer)
            .await
            .expect("restored encrypted Common object must authenticate and decrypt!");
        assert!(restored_common_meta.version_id.starts_with("restore-"));
        assert_ne!(restored_common_meta.version_id, orig_common.version_id);
        assert_eq!(
            restored_common_meta.aad_version_id(),
            orig_common.version_id.as_str()
        );
        assert_eq!(restored_common_bytes, common_payload);

        // Byte-range read on cold cache must ALSO authenticate & decrypt cleanly!
        hive.cache.invalidate_prefix("");
        let (_, range_bytes, stripes_decoded) = hive
            .get_object_range_for_viewer("vault-docs", "reports/q4.txt", None, 0, 16, &viewer)
            .await
            .expect("range read on restored encrypted object must authenticate!");
        assert!(stripes_decoded >= 1);
        assert_eq!(&range_bytes[..], &common_payload[..=16]);

        let (restored_priv_meta, restored_priv_bytes) = hive
            .get_object_for_viewer("vault-docs", "private/keys.txt", None, &viewer)
            .await
            .expect("restored encrypted PrivateVault object must authenticate and decrypt!");
        assert!(restored_priv_meta.version_id.starts_with("restore-"));
        assert_eq!(
            restored_priv_meta.aad_version_id(),
            orig_private.version_id.as_str()
        );
        assert_eq!(restored_priv_bytes, private_payload);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn causal_gc_protects_shards_until_offline_peer_gossips_back() {
        let dir = std::env::temp_dir().join(format!("s3-fly-causal-gc-{}", Uuid::new_v4()));
        let boot = |id: &str, addr: &str| {
            HiveOrganism::boot(
                dir.join(id),
                id,
                addr,
                "az-alpha",
                9,
                "test-cluster-secret",
                SigV4Credentials::default(),
            )
            .unwrap()
        };
        let peer_a = boot("peer-a", "127.0.0.1:9220");
        let peer_b = boot("peer-b", "127.0.0.1:9221");
        let bucket = "gc-sync-bucket";
        let key = "large.bin";

        peer_a.create_bucket(bucket).unwrap();
        peer_a
            .put_object(
                bucket,
                key,
                Bytes::from(vec![0x5Au8; 4096]),
                "application/octet-stream".into(),
                BTreeMap::new(),
                None,
            )
            .await
            .unwrap();

        // Both peers converge before peer_b goes offline -> peer_a learns peer_b's watermark
        peer_b.merge_gossip(peer_a.build_gossip_message()).unwrap();
        peer_a.merge_gossip(peer_b.build_gossip_message()).unwrap();

        // peer_b goes offline while peer_a deletes the object
        peer_a.delete_object(bucket, key, None, "test-client").unwrap();
        let gc_before_resync = peer_a.gc_orphan_shards(0).unwrap();
        assert_eq!(
            gc_before_resync.shards_deleted, 0,
            "orphan shards must stay protected while peer-b is behind the delete HLC"
        );

        // peer_b comes back online and converges with peer_a via delta gossip
        let b_digests = peer_b.metadata.catalog_digest().bucket_digests;
        let delta_to_b = peer_a.build_gossip_message_for_digests(Some(&b_digests));
        peer_b.merge_gossip(delta_to_b).unwrap();

        // peer_b reports its updated converged digests back to peer_a
        let a_digests = peer_a.metadata.catalog_digest().bucket_digests;
        let ack_from_b = peer_b.build_gossip_message_for_digests(Some(&a_digests));
        peer_a.merge_gossip(ack_from_b).unwrap();

        let gc_after_resync = peer_a.gc_orphan_shards(0).unwrap();
        assert!(
            gc_after_resync.shards_deleted > 0,
            "orphan shards should be reclaimed once all peers observe the delete"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn group_overview_marks_stale_and_dead_devices_offline() {
        let dir = std::env::temp_dir().join(format!("s3-fly-group-liveness-{}", Uuid::new_v4()));
        let hive = HiveOrganism::boot(
            &dir,
            "local-mac",
            "127.0.0.1:9230",
            "az-alpha",
            3,
            "test-cluster-secret",
            SigV4Credentials::default(),
        )
        .unwrap();

        let created = hive
            .create_group("Family Hive", Some("family-hive".into()))
            .unwrap();
        let group_id = created.group.id;

        let now = Utc::now();
        let stale_ts = now - chrono::Duration::seconds(GROUP_DEVICE_STALE_SECS + 30);

        hive.join_remote_peer("fresh-phone", "http://10.0.0.20:9000", "mobile");
        hive.groups
            .update(&group_id, |g| {
                let make_dev = |id: &str, seen: chrono::DateTime<Utc>| GroupDevice {
                    device_id: id.into(),
                    device_name: id.into(),
                    addr: "http://10.0.0.21:9000".into(),
                    iroh_node_id: None,
                    transport: "iroh-quic".into(),
                    is_local: false,
                    online: true,
                    joined_at: seen,
                    last_seen: seen,
                    have_pieces: std::collections::BTreeSet::new(),
                    uploaded_bytes: 0,
                    downloaded_bytes: 0,
                    device_profile: DeviceProfile::detect_local(),
                    owner_vault_id: None,
                    owner_name: None,
                };
                g.devices.insert("stale-laptop".into(), make_dev("stale-laptop", stale_ts));
                g.devices.insert("fresh-phone".into(), make_dev("fresh-phone", now));
                if let Some(local) = g.devices.get_mut("local-mac") {
                    local.online = false; // build_group_overview must always treat local device as online
                }
                g.clone()
            })
            .unwrap();

        let overviews = hive.list_groups();
        let ov = overviews.iter().find(|o| o.group.id == group_id).unwrap();
        assert!(ov.group.devices["local-mac"].online);
        assert!(!ov.group.devices["stale-laptop"].online);
        assert!(ov.group.devices["fresh-phone"].online);
        assert_eq!(ov.group.devices.values().filter(|d| d.online).count(), 2);
        assert_eq!(ov.group.devices.len(), 3);

        // If SWIM marks fresh-phone Dead, overview reflects offline immediately
        if let Some(mut p) = hive.peers.get_mut("fresh-phone") {
            p.info.state = NodeState::Dead;
        }
        let overviews_after = hive.list_groups();
        let ov_after = overviews_after.iter().find(|o| o.group.id == group_id).unwrap();
        assert!(!ov_after.group.devices["fresh-phone"].online);
        assert_eq!(ov_after.group.devices.values().filter(|d| d.online).count(), 1);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn hedged_read_cancels_slow_straggler_tasks_upon_quorum() {
        let dir = std::env::temp_dir().join(format!("s3-fly-hedge-cancel-{}", Uuid::new_v4()));
        let hive = HiveOrganism::boot(
            &dir,
            "bee-queen",
            "127.0.0.1:9300",
            "az-alpha",
            9,
            "hedge-test-secret",
            SigV4Credentials::default(),
        )
        .unwrap();
        hive.set_local_device_profile(DeviceProfile::preset(
            DeviceClass::LinuxServerNas,
            "Primary bench host",
            1.0,
        ));
        hive.cortex.set_hedged_read_fanout(2);
        hive.create_bucket("hedge-lab").unwrap();

        // 320 KiB video payload -> encoded with LRC(6, 2, 2) on 10-node fleet
        let lrc_payload = Bytes::from(
            (0..320 * 1024usize)
                .map(|i| ((i.wrapping_mul(31) ^ (i >> 3)) & 0xFF) as u8)
                .collect::<Vec<u8>>(),
        );
        let lrc_meta = hive
            .put_object(
                "hedge-lab",
                "clips/sample.mp4",
                lrc_payload.clone(),
                "video/mp4".into(),
                BTreeMap::new(),
                None,
            )
            .await
            .unwrap();
        assert_eq!(lrc_meta.stripes[0].lrc_profile, Some(LrcProfile::balanced()));

        // Inject 2-second straggler latency on 2 hosts holding data shards 0 and 3 (one per group)
        let slow_node_a = lrc_meta.stripes[0].shards[0].assigned_nodes[0].clone();
        let slow_node_b = lrc_meta.stripes[0].shards[3].assigned_nodes[0].clone();
        hive.set_peer_read_delay_ms(&slow_node_a, 2_000);
        hive.set_peer_read_delay_ms(&slow_node_b, 2_000);

        hive.cache.invalidate_prefix("hedge-lab/");
        let started = Instant::now();
        let (_, recovered) = hive
            .get_object("hedge-lab", "clips/sample.mp4", None)
            .await
            .unwrap();
        let elapsed = started.elapsed();

        assert_eq!(recovered, lrc_payload);
        assert!(
            elapsed < Duration::from_millis(500),
            "hedged read should bypass 2000ms stragglers via LRC parities, took {elapsed:?}"
        );
        assert!(
            hive.hedged_reads_cancelled() >= 2,
            "expected >= 2 cancelled straggler tasks, got {}",
            hive.hedged_reads_cancelled()
        );
        // Yield briefly so Tokio finishes dropping aborted JoinSet tasks
        tokio::time::sleep(Duration::from_millis(30)).await;
        assert_eq!(
            hive.in_flight_shard_reads(),
            0,
            "all aborted hedged straggler tasks must terminate immediately with zero leaks"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn lrc_hedged_read_survives_linearly_dependent_local_parity_ordering() {
        let dir = std::env::temp_dir().join(format!("s3-fly-lrc-rank-{}", Uuid::new_v4()));
        let hive = HiveOrganism::boot(
            &dir,
            "bee-queen",
            "127.0.0.1:9301",
            "az-alpha",
            9,
            "lrc-rank-secret",
            SigV4Credentials::default(),
        )
        .unwrap();
        hive.set_local_device_profile(DeviceProfile::preset(
            DeviceClass::LinuxServerNas,
            "Primary rank host",
            1.0,
        ));
        hive.cortex.set_hedged_read_fanout(2);
        hive.create_bucket("rank-lab").unwrap();

        let payload = Bytes::from(
            (0..300 * 1024usize)
                .map(|i| ((i.wrapping_mul(17) + 11) & 0xFF) as u8)
                .collect::<Vec<u8>>(),
        );
        let meta = hive
            .put_object(
                "rank-lab",
                "movies/rank-test.mp4",
                payload.clone(),
                "video/mp4".into(),
                BTreeMap::new(),
                None,
            )
            .await
            .unwrap();
        assert_eq!(meta.stripes[0].lrc_profile, Some(LrcProfile::balanced()));

        // Force [D0, D1, D2, D3, D4, L0(idx 6)] = 6 shards to arrive immediately,
        // L1(idx 7) at 25ms, and D5(idx 5) + global parities at 2000ms.
        // Without `can_decode_lrc`, arriving at valid_count == 6 with redundant L0 would
        // prematurely abort L1 and fail decoding!
        let shards = &meta.stripes[0].shards;
        hive.set_peer_read_delay_ms(&shards[5].assigned_nodes[0], 2_000);
        hive.set_peer_read_delay_ms(&shards[7].assigned_nodes[0], 25);
        hive.set_peer_read_delay_ms(&shards[8].assigned_nodes[0], 2_000);
        hive.set_peer_read_delay_ms(&shards[9].assigned_nodes[0], 2_000);

        hive.cache.invalidate_prefix("rank-lab/");
        let started = Instant::now();
        let (_, recovered) = hive
            .get_object("rank-lab", "movies/rank-test.mp4", None)
            .await
            .unwrap();
        let elapsed = started.elapsed();

        assert_eq!(recovered, payload);
        assert!(
            elapsed < Duration::from_millis(500),
            "should wait for L1 (25ms) and cancel 2000ms D5, took {elapsed:?}"
        );
        assert!(hive.hedged_reads_cancelled() >= 1);
        tokio::time::sleep(Duration::from_millis(30)).await;
        assert_eq!(hive.in_flight_shard_reads(), 0);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn lrc_single_shard_churn_repair_halves_network_reads_vs_rs() {
        let dir = std::env::temp_dir().join(format!("s3-fly-lrc-repair-{}", Uuid::new_v4()));
        let hive = HiveOrganism::boot(
            &dir,
            "bee-queen",
            "127.0.0.1:9302",
            "az-alpha",
            9,
            "lrc-repair-secret",
            SigV4Credentials::default(),
        )
        .unwrap();
        hive.set_local_device_profile(DeviceProfile::preset(
            DeviceClass::LinuxServerNas,
            "Primary repair host",
            1.0,
        ));
        hive.set_repair_budget_bps(0); // unthrottled for deterministic test speed
        hive.create_bucket("repair-lab").unwrap();

        let payload = Bytes::from(
            (0..320 * 1024usize)
                .map(|i| ((i.wrapping_mul(53) ^ (i >> 5)) & 0xFF) as u8)
                .collect::<Vec<u8>>(),
        );

        // 1. Write an LRC(6, 2, 2) object (video/mp4 with prefer_lrc = true)
        let lrc_meta = hive
            .put_object(
                "repair-lab",
                "media/drone.mp4",
                payload.clone(),
                "video/mp4".into(),
                BTreeMap::new(),
                None,
            )
            .await
            .unwrap();
        assert_eq!(lrc_meta.stripes[0].lrc_profile, Some(LrcProfile::balanced()));

        // Kill the single peer holding LRC data shard #1 -> targeted repair must read ONLY 3 shards!
        let lrc_dead_host = lrc_meta.stripes[0].shards[1].assigned_nodes[0].clone();
        hive.kill_node(&lrc_dead_host).unwrap();
        let lrc_report = hive.repair_unavailable_shards().await.unwrap();
        assert_eq!(lrc_report.shards_healed, 1);
        assert_eq!(lrc_report.lrc_local_heals, 1);
        assert_eq!(
            lrc_report.repair_shard_reads, 3,
            "LRC(6,2,2) single-shard repair must read exactly 3 local-group peers"
        );
        assert_eq!(hive.lrc_local_heals(), 1);
        hive.revive_node(&lrc_dead_host).unwrap();

        // Verify byte-exact recovery after repair
        hive.cache.invalidate_prefix("repair-lab/");
        let (_, lrc_out) = hive
            .get_object("repair-lab", "media/drone.mp4", None)
            .await
            .unwrap();
        assert_eq!(lrc_out, payload);

        // 2. Delete LRC object and write an identical-size RS(6, 4) object (prefer_lrc = false)
        hive.delete_object("repair-lab", "media/drone.mp4", None, "test")
            .unwrap();
        let mut targets = hive.cortex.targets();
        targets.prefer_lrc = false;
        hive.set_optimization_targets(targets);

        let rs_meta = hive
            .put_object(
                "repair-lab",
                "media/drone-rs.mp4",
                payload.clone(),
                "video/mp4".into(),
                BTreeMap::new(),
                None,
            )
            .await
            .unwrap();
        assert_eq!(rs_meta.stripes[0].lrc_profile, None);

        // Kill the single peer holding RS data shard #1 -> targeted repair must read 6 shards!
        let rs_dead_host = rs_meta.stripes[0].shards[1].assigned_nodes[0].clone();
        hive.kill_node(&rs_dead_host).unwrap();
        let rs_report = hive.repair_unavailable_shards().await.unwrap();
        assert_eq!(rs_report.shards_healed, 1);
        assert_eq!(rs_report.lrc_local_heals, 0);
        assert_eq!(
            rs_report.repair_shard_reads, 6,
            "RS(6,4) single-shard repair must read k=6 surviving shards (2x LRC)"
        );
        hive.revive_node(&rs_dead_host).unwrap();

        // Verify full bit-rot scrub (`heal_swarm`) also handles LRC stripes cleanly
        let mut targets2 = hive.cortex.targets();
        targets2.prefer_lrc = true;
        hive.set_optimization_targets(targets2);
        let lrc2 = hive
            .put_object(
                "repair-lab",
                "media/scrub-lrc.mp4",
                payload.clone(),
                "video/mp4".into(),
                BTreeMap::new(),
                None,
            )
            .await
            .unwrap();
        assert_eq!(lrc2.stripes[0].lrc_profile, Some(LrcProfile::balanced()));
        let scrub_dead_a = lrc2.stripes[0].shards[0].assigned_nodes[0].clone();
        let scrub_dead_b = lrc2.stripes[0].shards[4].assigned_nodes[0].clone();
        hive.kill_node(&scrub_dead_a).unwrap();
        hive.kill_node(&scrub_dead_b).unwrap();
        let scrub_report = hive.heal_swarm().await.unwrap();
        assert!(scrub_report.shards_healed >= 2);
        assert_eq!(scrub_report.unrecoverable_objects, 0);

        hive.cache.invalidate_prefix("repair-lab/");
        let (_, lrc2_out) = hive
            .get_object("repair-lab", "media/scrub-lrc.mp4", None)
            .await
            .unwrap();
        assert_eq!(lrc2_out, payload);

        let _ = std::fs::remove_dir_all(&dir);
    }
}
