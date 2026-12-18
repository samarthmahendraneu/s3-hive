use crate::device::DeviceProfile;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Identity role inside an S3-Hive peer-to-peer colony (no central hive owner).
/// - `QueenOwner`: local member device sitting at this machine (full access to Common, own Private Vault, and Local files).
/// - `ColonyBee`: trusted peer member device in the same Swarm Group (sees Common + own Private).
/// - `Pollinator`: invited guest visitor holding a revocable Pollinator Pass (Common spaces ONLY;
///   Private Vault and Local files are strictly invisible and inaccessible).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum HiveRole {
    #[default]
    QueenOwner,
    ColonyBee,
    Pollinator,
}

impl HiveRole {
    pub fn label(&self) -> &'static str {
        match self {
            Self::QueenOwner => "Colony Bee (This Device)",
            Self::ColonyBee => "Colony Bee (Peer Member)",
            Self::Pollinator => "Pollinator (Guest)",
        }
    }

    pub fn is_pollinator(&self) -> bool {
        matches!(self, Self::Pollinator)
    }
}

/// Revocable, optionally time-limited Guest Pass ("Pollinator Pass") allowing a visiting
/// friend/family member to browse (and optionally contribute to) Common shared spaces
/// without ever seeing Private Vault or Local files.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PollinatorPass {
    /// Visitor pass token, e.g. `pol-9f3a1c82`.
    pub pass_id: String,
    /// Human guest display name, e.g. `"Alex (Friend)"` or `"Mom's iPhone"`.
    pub guest_name: String,
    /// Bee ID of the owner who minted this Pollinator Pass.
    pub issued_by: String,
    /// Optional bucket whitelist; empty means all Common spaces.
    #[serde(default)]
    pub allowed_buckets: Vec<String>,
    /// Whether this Pollinator may upload new Common files (never Private or Local).
    #[serde(default = "default_true")]
    pub can_upload_common: bool,
    pub created_at: DateTime<Utc>,
    pub expires_at: Option<DateTime<Utc>>,
    #[serde(default)]
    pub revoked: bool,
}

fn default_true() -> bool {
    true
}

impl PollinatorPass {
    pub fn is_active(&self, now: DateTime<Utc>) -> bool {
        if self.revoked {
            return false;
        }
        if let Some(exp) = self.expires_at {
            if now >= exp {
                return false;
            }
        }
        true
    }

    pub fn allows_bucket(&self, bucket: &str) -> bool {
        self.allowed_buckets.is_empty() || self.allowed_buckets.iter().any(|b| b == bucket)
    }
}

/// Resolved identity of whoever is currently viewing/uploading in the S3-Hive UI or API.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ViewerContext {
    pub bee_id: String,
    pub display_name: String,
    pub role: HiveRole,
    /// Present only for the owner/member holding their Personal Vault key; ALWAYS `None` for Pollinators.
    pub vault_owner_id: Option<String>,
    /// If authenticated via a Pollinator Pass, holds that pass ID & permissions.
    #[serde(default)]
    pub pass_id: Option<String>,
    #[serde(default)]
    pub allowed_buckets: Vec<String>,
    /// Explicitly resolved bucket names this local viewer is authorized to see across joined hives.
    #[serde(default)]
    pub authorized_buckets: Option<Vec<String>>,
    #[serde(default = "default_true")]
    pub can_upload_common: bool,
}

impl ViewerContext {
    pub fn can_view_object(&self, obj: &ObjectMetadata) -> bool {
        if let Some(ref authorized) = self.authorized_buckets {
            if !authorized.iter().any(|b| b == &obj.bucket) {
                return false;
            }
        }
        match obj.storage_scope {
            StorageVisibility::Common => {
                if self.role.is_pollinator() {
                    self.allowed_buckets.is_empty()
                        || self.allowed_buckets.iter().any(|b| b == &obj.bucket)
                } else {
                    true
                }
            }
            StorageVisibility::PrivateVault => {
                if self.role.is_pollinator() {
                    return false;
                }
                match (&self.vault_owner_id, &obj.vault_owner_id) {
                    (Some(viewer_vid), Some(obj_vid)) => viewer_vid == obj_vid,
                    // Legacy private objects without vault_owner_id: visible only if uploader matches
                    (_, None) => !obj.uploaded_by_id.is_empty() && obj.uploaded_by_id == self.bee_id,
                    _ => false,
                }
            }
            StorageVisibility::LocalOnly => matches!(self.role, HiveRole::QueenOwner),
        }
    }
}

/// Unique identifier for a host/node in the S3-Fly hive organism.
pub type NodeId = String;

/// Reed-Solomon erasure coding configuration: `k` data shards + `m` parity shards.
/// Default `RS(6, 4)` achieves > 15 nines annual durability (far exceeding 11 nines)
/// and tolerates up to 4 simultaneous node/disk failures.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ErasureProfile {
    pub data_shards: usize,
    pub parity_shards: usize,
}

impl Default for ErasureProfile {
    fn default() -> Self {
        Self::eleven_nines()
    }
}

impl ErasureProfile {
    /// Standard 11+ nines profile: RS(6, 4) across 10 shards.
    pub const fn eleven_nines() -> Self {
        Self {
            data_shards: 6,
            parity_shards: 4,
        }
    }

    /// Ultra-dense 12+ nines profile for larger hives (12+ nodes): RS(8, 4).
    pub const fn high_efficiency() -> Self {
        Self {
            data_shards: 8,
            parity_shards: 4,
        }
    }

    /// Compact profile for small dev hives (6 nodes): RS(4, 2).
    pub const fn compact() -> Self {
        Self {
            data_shards: 4,
            parity_shards: 2,
        }
    }

    pub const fn total_shards(&self) -> usize {
        self.data_shards + self.parity_shards
    }

    pub fn overhead_ratio(&self) -> f64 {
        self.total_shards() as f64 / self.data_shards as f64
    }

    pub fn label(&self) -> String {
        format!("RS({},{})", self.data_shards, self.parity_shards)
    }
}

/// S3 Bucket Versioning state.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum VersioningState {
    #[default]
    Disabled,
    Enabled,
    Suspended,
}

impl VersioningState {
    pub fn as_s3_str(&self) -> &'static str {
        match self {
            Self::Disabled => "",
            Self::Enabled => "Enabled",
            Self::Suspended => "Suspended",
        }
    }
}

/// Server-Side Encryption configuration (SSE-S3 AES-256-GCM).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EncryptionConfig {
    pub enabled: bool,
    pub algorithm: String,
}

impl Default for EncryptionConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            algorithm: "AES256".to_string(),
        }
    }
}

/// S3 Lifecycle rule for automated expiration of current or non-current versions.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LifecycleRule {
    pub id: String,
    pub prefix: String,
    pub enabled: bool,
    pub expiration_days: Option<u32>,
    pub noncurrent_expiration_days: Option<u32>,
}

/// S3 CORS rule.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CorsRule {
    pub allowed_origins: Vec<String>,
    pub allowed_methods: Vec<String>,
    pub allowed_headers: Vec<String>,
    pub expose_headers: Vec<String>,
    pub max_age_seconds: Option<u32>,
}

/// Per-space storage visibility & replication policy within a Swarm Group.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum StorageVisibility {
    /// Shared within the group: encrypted with the Group Key, chunked via Reed-Solomon,
    /// browsable by all group members, and replicated across group devices.
    #[default]
    Common,
    /// Zero-Knowledge Private Vault: encrypted client-side with YOUR personal recovery key
    /// (contents & filenames are opaque to other members), yet erasure-coded shards are
    /// replicated across group peers for multi-device durability.
    PrivateVault,
    /// Strictly local to this Mac/device; never synced or replicated to remote group peers.
    LocalOnly,
}

impl StorageVisibility {
    pub fn label(&self) -> &'static str {
        match self {
            Self::Common => "Common · Group Shared",
            Self::PrivateVault => "Private Vault · Zero-Knowledge",
            Self::LocalOnly => "Local Only · This Device",
        }
    }

    pub fn short_label(&self) -> &'static str {
        match self {
            Self::Common => "Common",
            Self::PrivateVault => "Private Vault",
            Self::LocalOnly => "Local Only",
        }
    }

    pub fn replicates_to_group(&self) -> bool {
        matches!(self, Self::Common | Self::PrivateVault)
    }

    pub fn is_private_vault(&self) -> bool {
        matches!(self, Self::PrivateVault)
    }

    pub fn from_str_loose(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "common" | "shared" | "group" => Some(Self::Common),
            "private_vault" | "private-vault" | "private" | "vault" => Some(Self::PrivateVault),
            "local_only" | "local-only" | "local" => Some(Self::LocalOnly),
            _ => None,
        }
    }
}

/// Full S3 bucket metadata & bio-defense settings.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BucketConfig {
    pub name: String,
    pub created_at: DateTime<Utc>,
    pub region: String,
    pub versioning: VersioningState,
    pub encryption: EncryptionConfig,
    pub lifecycle_rules: Vec<LifecycleRule>,
    pub tags: BTreeMap<String, String>,
    pub policy_json: Option<String>,
    pub cors_rules: Vec<CorsRule>,
    pub erasure_profile: ErasureProfile,
    /// When enabled, sudden mass-delete anomalies automatically flip versioning on
    /// and convert hard deletes into recoverable delete markers.
    pub ransomware_shield: bool,
    /// Per-space replication & zero-knowledge privacy tier.
    #[serde(default)]
    pub visibility: StorageVisibility,
    /// Optional Swarm Group ID owning this space for multi-device replication.
    #[serde(default)]
    pub owner_group_id: Option<String>,
    /// Owner's Personal Vault fingerprint when `visibility == PrivateVault`.
    #[serde(default)]
    pub vault_owner_id: Option<String>,
}

impl BucketConfig {
    pub fn new(name: impl Into<String>, erasure_profile: ErasureProfile) -> Self {
        Self {
            name: name.into(),
            created_at: Utc::now(),
            region: "us-east-1".to_string(),
            versioning: VersioningState::Disabled,
            encryption: EncryptionConfig::default(),
            lifecycle_rules: Vec::new(),
            tags: BTreeMap::new(),
            policy_json: None,
            cors_rules: Vec::new(),
            erasure_profile,
            ransomware_shield: true,
            visibility: StorageVisibility::Common,
            owner_group_id: None,
            vault_owner_id: None,
        }
    }
}

/// Default chunked stripe size for streaming encryption & Reed-Solomon encoding (4 MiB).
/// Eliminates whole-file RAM buffering and enables O(1) stripe-selective HTTP 206 byte-range seeking.
pub const DEFAULT_STRIPE_SIZE: usize = 4 * 1024 * 1024;

/// Hybrid Logical Clock (HLC) timestamp for causal conflict resolution across devices with skewed clocks.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, Default)]
pub struct HlcTimestamp {
    pub physical_ms: u64,
    pub logical: u32,
    pub node_id: String,
}

impl HlcTimestamp {
    /// Advance local HLC on a write/mutation event.
    pub fn tick(prev: Option<&Self>, now_ms: u64, node_id: &str) -> Self {
        match prev {
            Some(p) if now_ms > p.physical_ms => Self {
                physical_ms: now_ms,
                logical: 0,
                node_id: node_id.to_string(),
            },
            Some(p) => Self {
                physical_ms: p.physical_ms,
                logical: p.logical.saturating_add(1),
                node_id: node_id.to_string(),
            },
            None => Self {
                physical_ms: now_ms,
                logical: 0,
                node_id: node_id.to_string(),
            },
        }
    }

    /// Merge a remote peer's HLC into the local clock on gossip/sync receive.
    pub fn observe(local: &Self, remote: &Self, now_ms: u64, node_id: &str) -> Self {
        let max_phys = now_ms.max(local.physical_ms).max(remote.physical_ms);
        let logical = if max_phys == local.physical_ms && max_phys == remote.physical_ms {
            local.logical.max(remote.logical).saturating_add(1)
        } else if max_phys == local.physical_ms {
            local.logical.saturating_add(1)
        } else if max_phys == remote.physical_ms {
            remote.logical.saturating_add(1)
        } else {
            0
        };
        Self {
            physical_ms: max_phys,
            logical,
            node_id: node_id.to_string(),
        }
    }
}

/// Metadata describing one independently encrypted & Reed-Solomon encoded stripe (default 4 MiB).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StripeDescriptor {
    pub index: usize,
    /// Byte offset of this stripe in the original plaintext object.
    pub plaintext_offset: u64,
    /// Byte length of the plaintext slice covered by this stripe.
    pub plaintext_len: usize,
    /// Ciphertext/encoded byte length prior to Reed-Solomon shard padding.
    pub encoded_len: usize,
    /// Per-stripe 96-bit AES-256-GCM nonce (AAD binds bucket/key/version/stripe_index).
    pub sse_nonce: Option<String>,
    /// BLAKE3 Merkle root over this stripe's `k + m` shard hashes.
    pub blake3_root: String,
    pub shards: Vec<ShardDescriptor>,
    /// Optional Azure-style Local Reconstruction Code profile (`LRC(k, l, g)`).
    /// When `Some`, shards are laid out as `[k data | l local XOR | g global RS]`, enabling
    /// single-shard repair from only `k / l` local-group peers. `None` indicates flat `RS(k, m)`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lrc_profile: Option<crate::lrc::LrcProfile>,
}

/// Metadata describing one Reed-Solomon shard stored across the swarm.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ShardDescriptor {
    pub index: usize,
    pub is_parity: bool,
    /// Hex-encoded BLAKE3 digest of the shard bytes (content-addressed key).
    pub blake3_hash: String,
    pub size: usize,
    /// Primary and viral-replica host nodes storing this shard.
    pub assigned_nodes: Vec<NodeId>,
}

/// Complete metadata for a single version of an S3 object.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ObjectMetadata {
    pub bucket: String,
    pub key: String,
    pub version_id: String,
    /// Distinct internal write revision identifier assigned on every write (even when S3
    /// `version_id` is `"null"` in unversioned buckets) so peer CRDT merges and L1 caches
    /// distinguish overwrites cleanly and converge deterministically.
    #[serde(default)]
    pub revision_id: String,
    /// Original version_id authenticated in AES-256-GCM AAD when the ciphertext was produced.
    /// Preserved across snapshot restores or version re-stamping so restored encrypted objects
    /// remain readable without re-encrypting immutable shards.
    #[serde(default)]
    pub encryption_version_id: Option<String>,
    pub is_delete_marker: bool,
    pub is_latest: bool,
    pub size: u64,
    /// Standard S3 ETag (hex MD5 or multipart MD5-parts).
    pub etag: String,
    pub content_type: String,
    /// BLAKE3 Merkle root over all stripe/shard digests.
    pub blake3_root: String,
    pub user_metadata: BTreeMap<String, String>,
    pub tags: BTreeMap<String, String>,
    pub storage_class: String,
    pub encrypted: bool,
    /// Base64-encoded 96-bit AES-GCM nonce when single-stripe encrypted at rest.
    pub sse_nonce: Option<String>,
    pub created_at: DateTime<Utc>,
    pub erasure_profile: ErasureProfile,
    /// Total byte length of encrypted/raw payload prior to RS padding (single-stripe legacy or sum).
    pub encoded_payload_len: usize,
    /// Primary shard descriptors (legacy single-stripe or flattened view of stripe 0 / all stripes).
    pub shards: Vec<ShardDescriptor>,
    /// Chunked 4 MiB streaming stripe descriptors (empty for legacy single-block objects).
    #[serde(default)]
    pub stripes: Vec<StripeDescriptor>,
    /// Hybrid Logical Clock timestamp for clock-skew-safe CRDT conflict resolution.
    #[serde(default)]
    pub hlc: HlcTimestamp,
    /// Group key rotation epoch under which this object was encrypted (`0` = legacy/default).
    #[serde(default)]
    pub key_epoch: u32,
    /// Access counter used by Viral Mitosis to clone hot objects to edge peers.
    pub access_count: u64,
    pub last_accessed: DateTime<Utc>,
    /// Per-object storage visibility lane (`Common`, `PrivateVault`, or `LocalOnly`).
    /// Uploading in one lane keeps files strictly isolated from the other two lanes!
    #[serde(default)]
    pub storage_scope: StorageVisibility,
    /// Bee ID or Pollinator Pass ID of the user who uploaded this file.
    #[serde(default)]
    pub uploaded_by_id: String,
    /// Human-friendly display name of the uploader (e.g. `"Samarth"` or `"Alex (Pollinator)"`).
    #[serde(default)]
    pub uploaded_by_name: String,
    /// Friendly source device label where this file was uploaded (e.g. `"Mac"`, `"iPhone"`, `"iPad"`).
    #[serde(default)]
    pub uploaded_from_device: String,
    /// Owner's Personal Vault fingerprint when stored in a Zero-Knowledge Private Vault.
    #[serde(default)]
    pub vault_owner_id: Option<String>,
    /// AES-256-GCM encrypted original object key (base64) for zero-knowledge peer replication.
    #[serde(default)]
    pub encrypted_key_b64: Option<String>,
    /// Base64 nonce for `encrypted_key_b64`.
    #[serde(default)]
    pub encrypted_key_nonce: Option<String>,
    /// Per-object adaptive redundancy strategy (`Replication`, `StripedRS`, or `LocalReconstruction`).
    #[serde(default)]
    pub redundancy_strategy: Option<crate::redundancy::RedundancyStrategy>,
    /// Classified workload tier (`SmallHot`, `LargeVideo`, `ArchivedMedia`, `CriticalDocument`, etc.).
    #[serde(default)]
    pub object_class: Option<crate::redundancy::ObjectClass>,
    /// Pre-encryption compression codec applied before AES-256-GCM sealing.
    #[serde(default)]
    pub compression: crate::dedup::CompressionCodec,
    /// Original uncompressed byte length before pre-encryption compression (0 if uncompressed).
    #[serde(default)]
    pub original_uncompressed_size: u64,
    /// Optional vault-scoped FastCDC deduplication chunk manifest.
    #[serde(default)]
    pub dedup_chunks: Vec<crate::dedup::CdcChunkRef>,
    /// Ed25519 signature hex over canonical object manifest (`SignedManifest`).
    #[serde(default)]
    pub manifest_signature_hex: Option<String>,
    /// Signer Ed25519 public key hex for verifying `manifest_signature_hex`.
    #[serde(default)]
    pub manifest_signer_pubkey_hex: Option<String>,
    /// Recent overwrite counter (drives `MutableActive` -> `LRC` lifecycle compaction).
    #[serde(default)]
    pub write_count: u32,
}

impl ObjectMetadata {
    pub fn is_striped(&self) -> bool {
        !self.stripes.is_empty()
    }

    /// Return the version ID bound into AES-256-GCM AAD when this object's ciphertext was encrypted.
    /// Preserves original encryption context across snapshot restores while staying backward
    /// compatible with legacy metadata where `encryption_version_id` is `None`.
    pub fn aad_version_id(&self) -> &str {
        self.encryption_version_id
            .as_deref()
            .filter(|s| !s.is_empty())
            .unwrap_or(self.version_id.as_str())
    }

    /// Distinct internal write revision ID, unique per write even in unversioned (`"null"`) buckets.
    /// Falls back deterministically for legacy metadata created before `revision_id` existed.
    pub fn effective_revision_id(&self) -> String {
        if !self.revision_id.is_empty() {
            self.revision_id.clone()
        } else {
            format!(
                "{}:{}:{}:{}:{}",
                self.version_id,
                self.blake3_root,
                self.hlc.physical_ms,
                self.hlc.logical,
                self.hlc.node_id
            )
        }
    }

    /// Return every unique content-addressed BLAKE3 shard hash referenced by this object version.
    pub fn all_shard_hashes(&self) -> Vec<String> {
        if !self.stripes.is_empty() {
            self.stripes
                .iter()
                .flat_map(|st| st.shards.iter().map(|s| s.blake3_hash.clone()))
                .collect()
        } else {
            self.shards.iter().map(|s| s.blake3_hash.clone()).collect()
        }
    }

    /// Return only the stripes overlapping plaintext byte range `[start..=end_inclusive]`.
    pub fn stripes_for_range(&self, start: u64, end_inclusive: u64) -> Vec<&StripeDescriptor> {
        self.stripes
            .iter()
            .filter(|st| {
                let st_start = st.plaintext_offset;
                let st_end = st
                    .plaintext_offset
                    .saturating_add(st.plaintext_len.saturating_sub(1) as u64);
                st.plaintext_len > 0 && st_start <= end_inclusive && st_end >= start
            })
            .collect()
    }
}

/// Multipart upload session state.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MultipartUpload {
    pub upload_id: String,
    pub bucket: String,
    pub key: String,
    pub content_type: String,
    pub user_metadata: BTreeMap<String, String>,
    pub initiated_at: DateTime<Utc>,
    pub parts: BTreeMap<u32, MultipartPart>,
}

/// Single uploaded part in a multipart session.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MultipartPart {
    pub part_number: u32,
    pub etag: String,
    pub size: u64,
    pub blake3_hash: String,
    pub uploaded_at: DateTime<Utc>,
}

/// SWIM-style biological health state of a peer host in the hive.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum NodeState {
    Alive,
    Suspect,
    Dead,
    Quarantined,
}

/// Live node entry in the hive swarm topology.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NodeInfo {
    pub id: NodeId,
    pub addr: String,
    pub zone: String,
    pub state: NodeState,
    /// Incarnation number for SWIM gossip conflict resolution (CRDT).
    pub incarnation: u64,
    /// EWMA round-trip latency in milliseconds (ant-colony pheromone input).
    pub ewma_rtt_ms: f64,
    /// Composite pheromone routing score [0.0, 1.0]. Higher = preferred peer.
    pub pheromone_score: f64,
    /// Adaptive immune trust score [0.0, 1.0]. Drops on Byzantine/corrupt shards.
    pub trust_score: f64,
    pub shard_count: usize,
    pub bytes_stored: u64,
    pub capacity_bytes: u64,
    /// Optional hard storage quota in bytes (`0` = unlimited / bounded by `capacity_bytes`).
    #[serde(default)]
    pub storage_quota_bytes: u64,
    /// Optional globally dialable `iroh` QUIC EndpointId for NAT-traversing direct peer mesh.
    #[serde(default)]
    pub iroh_node_id: Option<String>,
    pub last_heartbeat: DateTime<Utc>,
    pub joined_at: DateTime<Utc>,
    /// True if this node is a local in-process virtual peer (for single-machine hive labs).
    pub is_virtual: bool,
    /// Device-aware hardware class, age & reliability weightage profile.
    #[serde(default)]
    pub device_profile: DeviceProfile,
}

impl NodeInfo {
    pub fn new(id: impl Into<String>, addr: impl Into<String>, zone: impl Into<String>) -> Self {
        let now = Utc::now();
        Self {
            id: id.into(),
            addr: addr.into(),
            zone: zone.into(),
            state: NodeState::Alive,
            incarnation: 1,
            ewma_rtt_ms: 1.2,
            pheromone_score: 0.95,
            trust_score: 1.0,
            shard_count: 0,
            bytes_stored: 0,
            capacity_bytes: 100 * 1024 * 1024 * 1024, // 100 GiB default reported capacity
            storage_quota_bytes: 0,
            iroh_node_id: None,
            last_heartbeat: now,
            joined_at: now,
            is_virtual: false,
            device_profile: DeviceProfile::default(),
        }
    }

    pub fn is_routable(&self) -> bool {
        self.state == NodeState::Alive && self.trust_score >= 0.25
    }

    /// True if this node can store durability-critical Reed-Solomon shards (excludes ClientOnly
    /// mobile devices and nodes that have exhausted their storage quota).
    pub fn is_storage_eligible(&self) -> bool {
        if !self.is_routable() || !self.device_profile.storage_eligible {
            return false;
        }
        if self.storage_quota_bytes > 0 && self.bytes_stored >= self.storage_quota_bytes {
            return false;
        }
        true
    }

    pub fn effective_capacity_bytes(&self) -> u64 {
        if self.storage_quota_bytes > 0 {
            self.storage_quota_bytes
        } else {
            self.capacity_bytes
        }
    }

    pub fn free_ratio(&self) -> f64 {
        let cap = self.effective_capacity_bytes();
        if cap == 0 {
            return 0.0;
        }
        let used = self.bytes_stored.min(cap) as f64;
        1.0 - (used / cap as f64)
    }
}

/// Real-time organism event emitted for observability & Desktop UI live feed.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OrganismEvent {
    pub id: String,
    pub timestamp: DateTime<Utc>,
    pub kind: OrganismEventKind,
    pub source_node: NodeId,
    pub message: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum OrganismEventKind {
    NodeJoined,
    NodeSuspected,
    NodeDead,
    NodeRevived,
    ShardHealed,
    BitRotDetected,
    ByzantineQuarantine,
    ViralMitosis,
    CortexMutation,
    CortexRollback,
    ImmuneThrottle,
    RansomwareShield,
    LifecycleReaped,
    YouthMigration,
    LazyRepairDeferred,
    LrcLocalHeal,
    PorAuditPassed,
    PorAuditFailed,
    SnapshotCreated,
    SnapshotRestored,
    LifecycleReencoded,
    QuorumOpCommitted,
    RoleChanged,
}

/// Validate bucket names per AWS S3 naming rules.
pub fn validate_bucket_name(name: &str) -> crate::Result<()> {
    if name.len() < 3 || name.len() > 63 {
        return Err(crate::S3FlyError::InvalidBucketName(format!(
            "bucket name '{name}' must be between 3 and 63 characters"
        )));
    }
    let bytes = name.as_bytes();
    if !bytes[0].is_ascii_lowercase() && !bytes[0].is_ascii_digit() {
        return Err(crate::S3FlyError::InvalidBucketName(format!(
            "bucket name '{name}' must start with lowercase letter or digit"
        )));
    }
    if !bytes[bytes.len() - 1].is_ascii_lowercase() && !bytes[bytes.len() - 1].is_ascii_digit() {
        return Err(crate::S3FlyError::InvalidBucketName(format!(
            "bucket name '{name}' must end with lowercase letter or digit"
        )));
    }
    if !name
        .chars()
        .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '.')
    {
        return Err(crate::S3FlyError::InvalidBucketName(format!(
            "bucket name '{name}' contains invalid characters"
        )));
    }
    if name.contains("..") {
        return Err(crate::S3FlyError::InvalidBucketName(format!(
            "bucket name '{name}' cannot contain consecutive dots"
        )));
    }
    Ok(())
}
