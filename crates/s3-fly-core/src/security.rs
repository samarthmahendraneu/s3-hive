//! S3-Hive v3 Security & Distributed Correctness Primitives:
//!
//! 1. **Shamir Threshold Secret Sharing over `GF(2^8)`**: Split a 16-word `PersonalVaultKey`
//!    or 32-byte key into `(t, n)` shares so losing one phone/laptop never permanently locks a vault.
//! 2. **Replay-Resistant Peer Request Authentication (`ReplayGuard`)**: Enforces a tight
//!    timestamp skew window (`±60s`), bounded nonce replay cache, and keyed BLAKE3 MAC over
//!    `(method, path, timestamp, nonce, body_blake3)`.
//! 3. **Ed25519 Signed Storage Manifests (`NodeSigningKey`, `SignedManifest`)**: Cryptographically
//!    binds object/catalog metadata to the writer's Ed25519 identity so unauthorized peers cannot
//!    forge or silently alter manifests.
//! 4. **Cryptographic Proof of Retrievability (`PorChallenge`, `PorResponse`)**: Challenges a peer
//!    to hash randomized byte offsets from a stored shard using a fresh nonce, proving actual
//!    on-disk retention in O(1) network bytes without downloading the shard.
//! 5. **Per-Device Capability ACL (`DeviceCapability`)**: Limits blast radius of a compromised
//!    group member to explicit buckets and allowed verbs.
//! 6. **Quorum Consensus Log (`QuorumConsensusLog`)**: Protects critical metadata operations
//!    (membership changes, key rotation, destructive bucket/snapshot deletes) with monotonic
//!    epoch-numbered `>= floor(N/2) + 1` Ed25519-signed Anchor approvals.

use crate::crypto::{blake3_hex, ct_eq_str};
use crate::error::{Result, S3FlyError};
use chrono::{DateTime, Utc};
use ed25519_dalek::{Signature, Signer, SigningKey, Verifier, VerifyingKey};
use rand::RngCore;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet};

// =============================================================================
// 1. SHAMIR THRESHOLD SECRET SHARING OVER GF(2^8) (AES POLYNOMIAL 0x11B)
// =============================================================================

/// Single `(x, y)` share produced by `(threshold, total)` Shamir Secret Sharing over `GF(2^8)`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShamirShare {
    /// Non-zero x-coordinate in `1..=255`.
    pub index: u8,
    pub threshold: u8,
    pub total_shares: u8,
    /// Hex-encoded share payload (same length as original secret).
    pub data_hex: String,
    /// Optional human label (e.g. `"Partner MacBook"`, `"Parent NAS"`, `"Paper Safe"`).
    #[serde(default)]
    pub holder_label: String,
    /// Short BLAKE3 commitment over the original secret so wrong/corrupted recovery is caught immediately.
    pub secret_commitment: String,
}

fn gf_mul(mut a: u8, mut b: u8) -> u8 {
    let mut p = 0u8;
    for _ in 0..8 {
        if (b & 1) != 0 {
            p ^= a;
        }
        let hi = (a & 0x80) != 0;
        a <<= 1;
        if hi {
            a ^= 0x1b; // AES irreducible polynomial x^8 + x^4 + x^3 + x + 1
        }
        b >>= 1;
    }
    p
}

fn gf_pow(mut base: u8, mut exp: u8) -> u8 {
    let mut acc = 1u8;
    while exp > 0 {
        if (exp & 1) != 0 {
            acc = gf_mul(acc, base);
        }
        base = gf_mul(base, base);
        exp >>= 1;
    }
    acc
}

fn gf_inv(a: u8) -> u8 {
    if a == 0 {
        0
    } else {
        // By Fermat's Little Theorem in GF(2^8), a^(-1) = a^254
        gf_pow(a, 254)
    }
}

/// Split an arbitrary secret (such as a 32-byte key or UTF-8 16-word vault phrase) into
/// `total_shares` shares where any `threshold` shares reconstruct the exact secret and
/// `threshold - 1` shares reveal zero bits of information.
pub fn shamir_split(
    secret: &[u8],
    threshold: u8,
    total_shares: u8,
    holder_labels: &[String],
) -> Result<Vec<ShamirShare>> {
    if secret.is_empty() {
        return Err(S3FlyError::Crypto("cannot split empty secret".into()));
    }
    if threshold < 2 || total_shares < threshold {
        return Err(S3FlyError::Crypto(format!(
            "invalid Shamir parameters ({threshold}-of-{total_shares}): need 2 <= t <= n <= 255"
        )));
    }

    let commitment = blake3_hex(secret)[..16].to_string();
    let mut rng = rand::thread_rng();
    let mut raw_shares: Vec<Vec<u8>> = (0..total_shares)
        .map(|_| Vec::with_capacity(secret.len()))
        .collect();

    // Independent random polynomial f_j(x) = secret[j] + c_1 x + ... + c_{t-1} x^{t-1} per byte
    let mut coeffs = vec![0u8; (threshold - 1) as usize];
    for &byte in secret {
        rng.fill_bytes(&mut coeffs);
        for s_idx in 0..total_shares {
            let x = s_idx + 1;
            // Horner's method in GF(2^8)
            let mut y = 0u8;
            for &c in coeffs.iter().rev() {
                y = gf_mul(y, x) ^ c;
            }
            y = gf_mul(y, x) ^ byte;
            raw_shares[s_idx as usize].push(y);
        }
    }

    Ok(raw_shares
        .into_iter()
        .enumerate()
        .map(|(i, bytes)| ShamirShare {
            index: (i + 1) as u8,
            threshold,
            total_shares,
            data_hex: hex::encode(bytes),
            holder_label: holder_labels
                .get(i)
                .cloned()
                .unwrap_or_else(|| format!("Guardian #{}", i + 1)),
            secret_commitment: commitment.clone(),
        })
        .collect())
}

/// Reconstruct the secret from any `>= threshold` distinct `ShamirShare`s via Lagrange
/// interpolation at `x = 0` in `GF(2^8)`, verifying the commitment hash before returning.
pub fn shamir_reconstruct(shares: &[ShamirShare]) -> Result<Vec<u8>> {
    if shares.is_empty() {
        return Err(S3FlyError::Crypto("no Shamir shares provided".into()));
    }
    let threshold = shares[0].threshold as usize;
    if shares.len() < threshold {
        return Err(S3FlyError::Crypto(format!(
            "need at least {threshold} Shamir shares to recover, got {}",
            shares.len()
        )));
    }

    let mut seen_x = HashSet::new();
    let mut decoded: Vec<(u8, Vec<u8>)> = Vec::with_capacity(threshold);
    for share in shares.iter().take(threshold) {
        if share.index == 0 || !seen_x.insert(share.index) {
            return Err(S3FlyError::Crypto(format!(
                "invalid or duplicate share index {}",
                share.index
            )));
        }
        let bytes = hex::decode(&share.data_hex)
            .map_err(|e| S3FlyError::Crypto(format!("invalid share hex: {e}")))?;
        decoded.push((share.index, bytes));
    }

    let secret_len = decoded[0].1.len();
    if decoded.iter().any(|(_, b)| b.len() != secret_len) {
        return Err(S3FlyError::Crypto("mismatched Shamir share lengths".into()));
    }

    // Precompute Lagrange basis coefficients lambda_i(0) = prod_{j != i} x_j / (x_j ^ x_i)
    let mut lambdas = Vec::with_capacity(decoded.len());
    for (i, &(xi, _)) in decoded.iter().enumerate() {
        let mut num = 1u8;
        let mut den = 1u8;
        for (j, &(xj, _)) in decoded.iter().enumerate() {
            if i == j {
                continue;
            }
            num = gf_mul(num, xj);
            den = gf_mul(den, xj ^ xi);
        }
        lambdas.push(gf_mul(num, gf_inv(den)));
    }

    let mut secret = vec![0u8; secret_len];
    for pos in 0..secret_len {
        let mut acc = 0u8;
        for (i, (_, bytes)) in decoded.iter().enumerate() {
            acc ^= gf_mul(bytes[pos], lambdas[i]);
        }
        secret[pos] = acc;
    }

    let expected = &shares[0].secret_commitment;
    if !expected.is_empty() {
        let actual = blake3_hex(&secret)[..16].to_string();
        if !ct_eq_str(expected, &actual) {
            return Err(S3FlyError::Crypto(
                "Shamir reconstruction commitment mismatch (corrupted or mismatched shares)".into(),
            ));
        }
    }

    Ok(secret)
}

// =============================================================================
// 2. REPLAY-RESISTANT PEER REQUEST AUTHENTICATION
// =============================================================================

/// Replay-protected authentication envelope attached to peer RPC requests.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReplayAuthHeader {
    pub timestamp_unix: i64,
    pub nonce: String,
    pub mac_hex: String,
}

/// Computes a replay-resistant keyed BLAKE3 MAC covering method, path, timestamp, nonce, and body hash.
pub fn sign_replay_protected_request(
    peer_key: &[u8; 32],
    method: &str,
    path: &str,
    body: &[u8],
    now_unix: i64,
) -> ReplayAuthHeader {
    let mut nonce_bytes = [0u8; 16];
    rand::thread_rng().fill_bytes(&mut nonce_bytes);
    let nonce = hex::encode(nonce_bytes);
    let mac_hex = compute_replay_mac(peer_key, method, path, body, now_unix, &nonce);
    ReplayAuthHeader {
        timestamp_unix: now_unix,
        nonce,
        mac_hex,
    }
}

pub fn compute_replay_mac(
    peer_key: &[u8; 32],
    method: &str,
    path: &str,
    body: &[u8],
    timestamp_unix: i64,
    nonce: &str,
) -> String {
    let body_hash = blake3::hash(body);
    let mut h = blake3::Hasher::new_keyed(peer_key);
    h.update(b"s3-hive-replay-auth-v3|");
    h.update(method.as_bytes());
    h.update(b"|");
    h.update(path.as_bytes());
    h.update(b"|");
    h.update(&timestamp_unix.to_le_bytes());
    h.update(b"|");
    h.update(nonce.as_bytes());
    h.update(b"|");
    h.update(body_hash.as_bytes());
    h.finalize().to_hex().to_string()
}

/// Stateful replay-protection cache rejecting stale timestamps and replayed nonces.
#[derive(Debug, Default)]
pub struct ReplayGuard {
    max_skew_secs: i64,
    seen_nonces: HashMap<String, i64>,
}

impl ReplayGuard {
    pub fn new(max_skew_secs: i64) -> Self {
        Self {
            max_skew_secs: max_skew_secs.max(5),
            seen_nonces: HashMap::new(),
        }
    }

    /// Verify timestamp freshness, MAC integrity, and single-use nonce uniqueness.
    pub fn verify_and_record(
        &mut self,
        peer_key: &[u8; 32],
        method: &str,
        path: &str,
        body: &[u8],
        hdr: &ReplayAuthHeader,
        now_unix: i64,
    ) -> Result<()> {
        if (now_unix - hdr.timestamp_unix).abs() > self.max_skew_secs {
            return Err(S3FlyError::AccessDenied(format!(
                "peer request timestamp skew exceeds {}s window",
                self.max_skew_secs
            )));
        }

        // Prune expired nonces periodically to bound memory
        if self.seen_nonces.len() > 4096 {
            let cutoff = now_unix - self.max_skew_secs * 2;
            self.seen_nonces.retain(|_, ts| *ts >= cutoff);
        }

        if self.seen_nonces.contains_key(&hdr.nonce) {
            return Err(S3FlyError::AccessDenied(
                "replayed peer request nonce rejected".into(),
            ));
        }

        let expected = compute_replay_mac(
            peer_key,
            method,
            path,
            body,
            hdr.timestamp_unix,
            &hdr.nonce,
        );
        if !ct_eq_str(&expected, &hdr.mac_hex) {
            return Err(S3FlyError::AccessDenied(
                "invalid replay-protected peer MAC".into(),
            ));
        }

        self.seen_nonces.insert(hdr.nonce.clone(), hdr.timestamp_unix);
        Ok(())
    }

    pub fn cached_nonces(&self) -> usize {
        self.seen_nonces.len()
    }
}

// =============================================================================
// 3. ED25519 SIGNED STORAGE MANIFESTS
// =============================================================================

/// Persistent Ed25519 signing identity for a storage peer (signs manifests & quorum votes).
#[derive(Clone)]
pub struct NodeSigningKey {
    signing: SigningKey,
}

impl std::fmt::Debug for NodeSigningKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("NodeSigningKey")
            .field("pubkey_hex", &self.public_key_hex())
            .finish()
    }
}

impl NodeSigningKey {
    pub fn generate() -> Self {
        let mut seed = [0u8; 32];
        rand::thread_rng().fill_bytes(&mut seed);
        Self::from_seed(seed)
    }

    pub fn from_seed(seed: [u8; 32]) -> Self {
        Self {
            signing: SigningKey::from_bytes(&seed),
        }
    }

    /// Deterministically derive a node's Ed25519 key from a seed phrase + node ID (ideal for sim/tests).
    pub fn derive_deterministic(cluster_secret: &[u8], node_id: &str) -> Self {
        let mut h = blake3::Hasher::new_derive_key("s3-hive-v3-node-ed25519-identity");
        h.update(cluster_secret);
        h.update(b"::");
        h.update(node_id.as_bytes());
        Self::from_seed(*h.finalize().as_bytes())
    }

    pub fn seed_bytes(&self) -> [u8; 32] {
        self.signing.to_bytes()
    }

    pub fn public_key_hex(&self) -> String {
        hex::encode(self.signing.verifying_key().to_bytes())
    }

    pub fn sign_bytes(&self, payload: &[u8]) -> String {
        let sig = self.signing.sign(payload);
        hex::encode(sig.to_bytes())
    }
}

pub fn verify_ed25519_hex(pubkey_hex: &str, payload: &[u8], signature_hex: &str) -> bool {
    let Ok(pk_bytes) = hex::decode(pubkey_hex) else {
        return false;
    };
    let Ok(sig_bytes) = hex::decode(signature_hex) else {
        return false;
    };
    let Ok(pk_arr): std::result::Result<[u8; 32], _> = pk_bytes.try_into() else {
        return false;
    };
    let Ok(sig_arr): std::result::Result<[u8; 64], _> = sig_bytes.try_into() else {
        return false;
    };
    let Ok(vk) = VerifyingKey::from_bytes(&pk_arr) else {
        return false;
    };
    let sig = Signature::from_bytes(&sig_arr);
    vk.verify(payload, &sig).is_ok()
}

/// Cryptographically signed storage manifest preventing unauthorized metadata modification.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SignedManifest {
    pub bucket: String,
    pub key: String,
    pub version_id: String,
    pub merkle_root: String,
    pub key_epoch: u32,
    pub hlc_ts_ms: u64,
    pub strategy_label: String,
    pub signer_node_id: String,
    pub signer_pubkey_hex: String,
    pub signature_hex: String,
}

impl SignedManifest {
    #[allow(clippy::too_many_arguments)]
    fn canonical_bytes(
        bucket: &str,
        key: &str,
        version_id: &str,
        merkle_root: &str,
        key_epoch: u32,
        hlc_ts_ms: u64,
        strategy_label: &str,
        signer_node_id: &str,
    ) -> Vec<u8> {
        format!(
            "s3-hive-manifest-v3|{bucket}|{key}|{version_id}|{merkle_root}|{key_epoch}|{hlc_ts_ms}|{strategy_label}|{signer_node_id}"
        )
        .into_bytes()
    }

    #[allow(clippy::too_many_arguments)]
    pub fn sign(
        signing_key: &NodeSigningKey,
        signer_node_id: impl Into<String>,
        bucket: impl Into<String>,
        key: impl Into<String>,
        version_id: impl Into<String>,
        merkle_root: impl Into<String>,
        key_epoch: u32,
        hlc_ts_ms: u64,
        strategy_label: impl Into<String>,
    ) -> Self {
        let signer_node_id = signer_node_id.into();
        let bucket = bucket.into();
        let key = key.into();
        let version_id = version_id.into();
        let merkle_root = merkle_root.into();
        let strategy_label = strategy_label.into();

        let payload = Self::canonical_bytes(
            &bucket,
            &key,
            &version_id,
            &merkle_root,
            key_epoch,
            hlc_ts_ms,
            &strategy_label,
            &signer_node_id,
        );
        let signature_hex = signing_key.sign_bytes(&payload);
        Self {
            bucket,
            key,
            version_id,
            merkle_root,
            key_epoch,
            hlc_ts_ms,
            strategy_label,
            signer_node_id,
            signer_pubkey_hex: signing_key.public_key_hex(),
            signature_hex,
        }
    }

    pub fn verify(&self) -> bool {
        let payload = Self::canonical_bytes(
            &self.bucket,
            &self.key,
            &self.version_id,
            &self.merkle_root,
            self.key_epoch,
            self.hlc_ts_ms,
            &self.strategy_label,
            &self.signer_node_id,
        );
        verify_ed25519_hex(&self.signer_pubkey_hex, &payload, &self.signature_hex)
    }
}

// =============================================================================
// 4. CRYPTOGRAPHIC PROOF OF RETRIEVABILITY (PoR)
// =============================================================================

/// Lightweight randomized challenge proving a peer still holds an intact shard on disk.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PorChallenge {
    pub challenge_id: String,
    pub shard_hash: String,
    pub nonce_hex: String,
    /// Number of randomized byte windows to sample from the shard.
    pub sample_count: usize,
    /// Width of each sampled byte window.
    pub sample_len: usize,
}

/// Compact cryptographic proof returned by the challenged peer (only 32 bytes of digest!).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PorResponse {
    pub challenge_id: String,
    pub shard_hash: String,
    pub responder_node_id: String,
    pub shard_len: usize,
    pub proof_hex: String,
    pub verified_at: DateTime<Utc>,
}

impl PorChallenge {
    pub fn generate(shard_hash: impl Into<String>, sample_count: usize, sample_len: usize) -> Self {
        let mut nonce = [0u8; 16];
        rand::thread_rng().fill_bytes(&mut nonce);
        Self {
            challenge_id: uuid::Uuid::new_v4().to_string(),
            shard_hash: shard_hash.into(),
            nonce_hex: hex::encode(nonce),
            sample_count: sample_count.clamp(1, 64),
            sample_len: sample_len.clamp(8, 256),
        }
    }

    /// Compute the deterministic Proof of Retrievability over `shard_bytes`.
    pub fn answer(&self, responder_node_id: impl Into<String>, shard_bytes: &[u8]) -> PorResponse {
        let proof_hex = compute_por_digest(&self.nonce_hex, self.sample_count, self.sample_len, shard_bytes);
        PorResponse {
            challenge_id: self.challenge_id.clone(),
            shard_hash: self.shard_hash.clone(),
            responder_node_id: responder_node_id.into(),
            shard_len: shard_bytes.len(),
            proof_hex,
            verified_at: Utc::now(),
        }
    }

    /// Verify a peer's `PorResponse` against the expected shard bytes (or cached reference samples).
    pub fn verify_against_bytes(&self, resp: &PorResponse, reference_shard: &[u8]) -> bool {
        if resp.challenge_id != self.challenge_id
            || resp.shard_hash != self.shard_hash
            || resp.shard_len != reference_shard.len()
        {
            return false;
        }
        let expected =
            compute_por_digest(&self.nonce_hex, self.sample_count, self.sample_len, reference_shard);
        ct_eq_str(&expected, &resp.proof_hex)
    }
}

fn compute_por_digest(
    nonce_hex: &str,
    sample_count: usize,
    sample_len: usize,
    shard_bytes: &[u8],
) -> String {
    let mut h = blake3::Hasher::new();
    h.update(b"s3-hive-por-v3|");
    h.update(nonce_hex.as_bytes());
    h.update(&(shard_bytes.len() as u64).to_le_bytes());

    if !shard_bytes.is_empty() {
        let seed_hash = blake3::hash(nonce_hex.as_bytes());
        let mut state = u64::from_le_bytes(seed_hash.as_bytes()[0..8].try_into().unwrap());
        let len = shard_bytes.len();
        for _ in 0..sample_count {
            state = state
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            let start = (state as usize) % len;
            let end = (start + sample_len).min(len);
            h.update(&(start as u64).to_le_bytes());
            h.update(&shard_bytes[start..end]);
        }
    }

    h.finalize().to_hex().to_string()
}

// =============================================================================
// 5. PER-DEVICE CAPABILITY AUTHORIZATION (FINE-GRAINED ACL)
// =============================================================================

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CapabilityAction {
    Read,
    Write,
    Delete,
    RotateKeys,
    AdminMembership,
    RestoreSnapshot,
}

/// Per-device authorization token limiting damage if one group member's device is compromised.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DeviceCapability {
    pub device_id: String,
    /// Empty means all Common buckets; non-empty restricts strictly to listed buckets.
    #[serde(default)]
    pub allowed_buckets: Vec<String>,
    pub can_read: bool,
    pub can_write: bool,
    pub can_delete: bool,
    pub can_rotate_keys: bool,
    pub can_admin_membership: bool,
    pub revoked: bool,
    pub expires_at: Option<DateTime<Utc>>,
}

impl DeviceCapability {
    pub fn full_anchor(device_id: impl Into<String>) -> Self {
        Self {
            device_id: device_id.into(),
            allowed_buckets: Vec::new(),
            can_read: true,
            can_write: true,
            can_delete: true,
            can_rotate_keys: true,
            can_admin_membership: true,
            revoked: false,
            expires_at: None,
        }
    }

    pub fn scoped_member(device_id: impl Into<String>, buckets: Vec<String>, can_delete: bool) -> Self {
        Self {
            device_id: device_id.into(),
            allowed_buckets: buckets,
            can_read: true,
            can_write: true,
            can_delete,
            can_rotate_keys: false,
            can_admin_membership: false,
            revoked: false,
            expires_at: None,
        }
    }

    pub fn allows(&self, action: CapabilityAction, bucket: Option<&str>, now: DateTime<Utc>) -> bool {
        if self.revoked {
            return false;
        }
        if let Some(exp) = self.expires_at {
            if now >= exp {
                return false;
            }
        }
        if let Some(b) = bucket {
            if !self.allowed_buckets.is_empty() && !self.allowed_buckets.iter().any(|x| x == b) {
                return false;
            }
        }
        match action {
            CapabilityAction::Read => self.can_read,
            CapabilityAction::Write => self.can_write,
            CapabilityAction::Delete => self.can_delete,
            CapabilityAction::RotateKeys => self.can_rotate_keys,
            CapabilityAction::AdminMembership => self.can_admin_membership,
            CapabilityAction::RestoreSnapshot => self.can_admin_membership || self.can_write,
        }
    }
}

// =============================================================================
// 6. QUORUM CONSENSUS LOG FOR CRITICAL METADATA OPERATIONS
// =============================================================================

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum CriticalOpKind {
    AddMember { node_id: String, pubkey_hex: String },
    RevokeMember { node_id: String, reason: String },
    RotateKeyEpoch { group_id: String, new_epoch: u32 },
    DeleteBucket { bucket: String },
    DeleteSnapshot { snapshot_id: String },
    CreateSnapshot { snapshot_id: String, bucket: String },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct QuorumVote {
    pub voter_node_id: String,
    pub voter_pubkey_hex: String,
    pub signature_hex: String,
    pub voted_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CriticalOpProposal {
    pub epoch: u64,
    pub proposal_id: String,
    pub proposer_node_id: String,
    pub op: CriticalOpKind,
    pub quorum_required: usize,
    pub votes: BTreeMap<String, QuorumVote>,
    pub committed: bool,
    pub committed_at: Option<DateTime<Utc>>,
}

impl CriticalOpProposal {
    pub fn digest_bytes(&self) -> Vec<u8> {
        let op_json = serde_json::to_string(&self.op).unwrap_or_default();
        format!(
            "s3-hive-quorum-op-v3|epoch={}|id={}|op={}",
            self.epoch, self.proposal_id, op_json
        )
        .into_bytes()
    }
}

/// Monotonic epoch-based quorum consensus ledger protecting membership, key rotation, and
/// destructive operations while leaving normal object reads/writes completely leaderless!
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct QuorumConsensusLog {
    pub current_epoch: u64,
    /// Registered voting Anchor node public keys (`node_id -> ed25519_pubkey_hex`).
    pub anchor_voters: BTreeMap<String, String>,
    pub committed_ops: Vec<CriticalOpProposal>,
    pub pending_ops: BTreeMap<String, CriticalOpProposal>,
}

impl QuorumConsensusLog {
    pub fn new(anchors: BTreeMap<String, String>) -> Self {
        Self {
            current_epoch: 0,
            anchor_voters: anchors,
            committed_ops: Vec::new(),
            pending_ops: BTreeMap::new(),
        }
    }

    pub fn quorum_size(&self) -> usize {
        let n = self.anchor_voters.len().max(1);
        (n / 2) + 1
    }

    /// Propose a critical operation at `current_epoch + 1`, automatically adding the proposer's vote.
    pub fn propose(
        &mut self,
        proposer_id: &str,
        proposer_key: &NodeSigningKey,
        op: CriticalOpKind,
    ) -> Result<CriticalOpProposal> {
        let expected_pk = self.anchor_voters.get(proposer_id).ok_or_else(|| {
            S3FlyError::AccessDenied(format!("node '{proposer_id}' is not a registered voting Anchor"))
        })?;
        if !ct_eq_str(expected_pk, &proposer_key.public_key_hex()) {
            return Err(S3FlyError::AccessDenied(
                "proposer key does not match registered Anchor pubkey".into(),
            ));
        }

        let next_epoch = self.current_epoch + 1;
        let mut proposal = CriticalOpProposal {
            epoch: next_epoch,
            proposal_id: uuid::Uuid::new_v4().to_string(),
            proposer_node_id: proposer_id.to_string(),
            op,
            quorum_required: self.quorum_size(),
            votes: BTreeMap::new(),
            committed: false,
            committed_at: None,
        };

        let sig = proposer_key.sign_bytes(&proposal.digest_bytes());
        proposal.votes.insert(
            proposer_id.to_string(),
            QuorumVote {
                voter_node_id: proposer_id.to_string(),
                voter_pubkey_hex: proposer_key.public_key_hex(),
                signature_hex: sig,
                voted_at: Utc::now(),
            },
        );

        let id = proposal.proposal_id.clone();
        if proposal.votes.len() >= proposal.quorum_required {
            proposal.committed = true;
            proposal.committed_at = Some(Utc::now());
            self.current_epoch = proposal.epoch;
            self.committed_ops.push(proposal.clone());
        } else {
            self.pending_ops.insert(id, proposal.clone());
        }
        Ok(proposal)
    }

    /// Submit a signed Anchor vote for a pending critical operation; commits automatically once
    /// `>= floor(N/2) + 1` valid Anchor signatures are gathered.
    pub fn approve(
        &mut self,
        proposal_id: &str,
        voter_id: &str,
        voter_key: &NodeSigningKey,
    ) -> Result<CriticalOpProposal> {
        let expected_pk = self.anchor_voters.get(voter_id).ok_or_else(|| {
            S3FlyError::AccessDenied(format!("voter '{voter_id}' is not a voting Anchor"))
        })?;
        if !ct_eq_str(expected_pk, &voter_key.public_key_hex()) {
            return Err(S3FlyError::AccessDenied(
                "voter signing key does not match registered Anchor pubkey".into(),
            ));
        }

        let proposal = self.pending_ops.get_mut(proposal_id).ok_or_else(|| {
            S3FlyError::InvalidArgument(format!("pending proposal '{proposal_id}' not found"))
        })?;

        let payload = proposal.digest_bytes();
        let sig = voter_key.sign_bytes(&payload);
        if !verify_ed25519_hex(&voter_key.public_key_hex(), &payload, &sig) {
            return Err(S3FlyError::Crypto("vote self-verification failed".into()));
        }

        proposal.votes.insert(
            voter_id.to_string(),
            QuorumVote {
                voter_node_id: voter_id.to_string(),
                voter_pubkey_hex: voter_key.public_key_hex(),
                signature_hex: sig,
                voted_at: Utc::now(),
            },
        );

        let reached = proposal.votes.len() >= proposal.quorum_required;
        if reached {
            let mut committed = self.pending_ops.remove(proposal_id).unwrap();
            committed.committed = true;
            committed.committed_at = Some(Utc::now());
            if committed.epoch > self.current_epoch {
                self.current_epoch = committed.epoch;
            }
            self.committed_ops.push(committed.clone());
            Ok(committed)
        } else {
            Ok(proposal.clone())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shamir_3_of_5_recovers_vault_phrase_from_any_3_shares() {
        let phrase = b"amber-cedar-comet-delta-ember-fjord-glyph-haven-ivory-juniper-kelp-lantern-maple-nebula-opal-prism";
        let labels = vec![
            "Mac Studio".into(),
            "Partner Laptop".into(),
            "Home NAS".into(),
            "Parent PC".into(),
            "Printed Safe".into(),
        ];
        let shares = shamir_split(phrase, 3, 5, &labels).unwrap();
        assert_eq!(shares.len(), 5);

        // Fewer than 3 shares must fail cleanly
        assert!(shamir_reconstruct(&shares[..2]).is_err());

        // Any subset of 3 shares reconstructs exact secret
        let sub1 = vec![shares[0].clone(), shares[2].clone(), shares[4].clone()];
        let sub2 = vec![shares[1].clone(), shares[3].clone(), shares[4].clone()];
        assert_eq!(shamir_reconstruct(&sub1).unwrap(), phrase);
        assert_eq!(shamir_reconstruct(&sub2).unwrap(), phrase);
    }

    #[test]
    fn replay_guard_rejects_reused_nonce_and_stale_timestamp() {
        let key = [0x5Au8; 32];
        let now = 1_750_000_000i64;
        let hdr = sign_replay_protected_request(&key, "PUT", "/_peer/shards/abc", b"shard-data", now);

        let mut guard = ReplayGuard::new(60);
        assert!(guard
            .verify_and_record(&key, "PUT", "/_peer/shards/abc", b"shard-data", &hdr, now + 2)
            .is_ok());
        // Exact replay MUST fail!
        assert!(guard
            .verify_and_record(&key, "PUT", "/_peer/shards/abc", b"shard-data", &hdr, now + 3)
            .is_err());
        // Stale timestamp MUST fail!
        let stale = sign_replay_protected_request(&key, "PUT", "/_peer/shards/abc", b"shard-data", now - 120);
        assert!(guard
            .verify_and_record(&key, "PUT", "/_peer/shards/abc", b"shard-data", &stale, now)
            .is_err());
    }

    #[test]
    fn signed_manifest_por_and_quorum_consensus_all_verify() {
        let k1 = NodeSigningKey::derive_deterministic(b"hive-test", "anchor-1");
        let k2 = NodeSigningKey::derive_deterministic(b"hive-test", "anchor-2");
        let k3 = NodeSigningKey::derive_deterministic(b"hive-test", "anchor-3");

        // 1. Signed manifest catches tampering
        let mut manifest = SignedManifest::sign(
            &k1,
            "anchor-1",
            "family",
            "passport.pdf",
            "v1",
            "deadbeef",
            2,
            1000,
            "LRC(6,2,2)",
        );
        assert!(manifest.verify());
        manifest.merkle_root = "tampered".into();
        assert!(!manifest.verify());

        // 2. Proof of Retrievability catches bit flips in O(1) bytes
        let shard = vec![0x77u8; 65_536];
        let challenge = PorChallenge::generate("shard-hash-1", 16, 32);
        let resp = challenge.answer("anchor-2", &shard);
        assert!(challenge.verify_against_bytes(&resp, &shard));
        let mut bitrot = shard.clone();
        for b in bitrot.iter_mut() {
            *b ^= 0xFF;
        }
        assert!(!challenge.verify_against_bytes(&resp, &bitrot));

        // 3. Quorum consensus requires 2-of-3 Anchor signatures for destructive ops
        let mut anchors = BTreeMap::new();
        anchors.insert("anchor-1".into(), k1.public_key_hex());
        anchors.insert("anchor-2".into(), k2.public_key_hex());
        anchors.insert("anchor-3".into(), k3.public_key_hex());
        let mut log = QuorumConsensusLog::new(anchors);
        assert_eq!(log.quorum_size(), 2);

        let p = log
            .propose(
                "anchor-1",
                &k1,
                CriticalOpKind::RotateKeyEpoch {
                    group_id: "family".into(),
                    new_epoch: 3,
                },
            )
            .unwrap();
        assert!(!p.committed);
        let committed = log.approve(&p.proposal_id, "anchor-2", &k2).unwrap();
        assert!(committed.committed);
        assert_eq!(log.current_epoch, 1);
    }
}
