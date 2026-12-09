use crate::crypto::{argon2id_derive_32, blake3_hex, ct_eq_str, merkle_root, SseKey};
use crate::device::DeviceProfile;
use crate::error::{Result, S3FlyError};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD as B64URL, Engine as _};
use chrono::{DateTime, Utc};
use percent_encoding::{percent_decode_str, utf8_percent_encode, NON_ALPHANUMERIC};
use rand::rngs::OsRng;
use rand::RngCore;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

/// Unique content-derived 32-char hex identifier for a Swarm Group (like a BitTorrent `info_hash`).
pub type GroupId = String;

/// Default metadata torrent piece size (16 KiB — identical to BitTorrent BEP 9 `ut_metadata`!).
pub const METADATA_PIECE_SIZE: usize = 16 * 1024;

/// A BitTorrent-style shareable Magnet Invite Link for joining an S3-Fly Group:
/// `s3fly://join?xt=urn:s3fly:<group_id>&dn=<name>&sk=<secret_b64>&ir=<iroh_id>&tr=<tracker_url>`
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GroupMagnet {
    pub group_id: GroupId,
    pub display_name: String,
    /// Base64url-encoded 256-bit group secret key (authenticates join + derives group AES-256-GCM key).
    pub secret_b64: String,
    /// Global NAT-traversing `iroh` P2P EndpointIds for internet hole-punching & DERP relay bootstrap.
    #[serde(default)]
    pub iroh_peers: Vec<String>,
    /// Optional LAN/HTTP seed / tracker peer URLs for direct local-network bootstrap.
    pub trackers: Vec<String>,
}

impl GroupMagnet {
    /// Deterministically derive a Group ID + 256-bit Group Secret from a human-memorable
    /// `(group_name, passphrase)` pair using memory-hard Argon2id so two devices entering the
    /// same name & passphrase join the exact same encrypted swarm while resisting offline cracking!
    pub fn from_name_and_passphrase(
        name: &str,
        passphrase: &str,
        iroh_peers: Vec<String>,
        trackers: Vec<String>,
    ) -> Self {
        let clean_name = name.trim();
        let norm_name = clean_name.to_ascii_lowercase();
        let norm_pass = passphrase.trim();
        let domain = format!("s3hive-group-passphrase-v2::{norm_name}");
        let secret = argon2id_derive_32(norm_pass.as_bytes(), domain.as_bytes());
        let secret_b64 = B64URL.encode(secret);

        let mut id_hasher = blake3::Hasher::new();
        id_hasher.update(b"s3fly-group-id::");
        id_hasher.update(&secret);
        id_hasher.update(norm_name.as_bytes());
        let group_id = id_hasher.finalize().to_hex()[..32].to_string();

        Self {
            group_id,
            display_name: if clean_name.is_empty() {
                "Swarm Group".to_string()
            } else {
                clean_name.to_string()
            },
            secret_b64,
            iroh_peers,
            trackers,
        }
    }

    pub fn to_uri(&self) -> String {
        let dn = utf8_percent_encode(&self.display_name, NON_ALPHANUMERIC).to_string();
        let mut uri = format!(
            "s3fly://join?xt=urn:s3fly:{}&dn={dn}&sk={}",
            self.group_id, self.secret_b64
        );
        for ir in &self.iroh_peers {
            if !ir.trim().is_empty() {
                let enc_ir = utf8_percent_encode(ir.trim(), NON_ALPHANUMERIC);
                uri.push_str(&format!("&ir={enc_ir}"));
            }
        }
        for tr in &self.trackers {
            if !tr.trim().is_empty() {
                let enc_tr = utf8_percent_encode(tr.trim(), NON_ALPHANUMERIC);
                uri.push_str(&format!("&tr={enc_tr}"));
            }
        }
        uri
    }

    /// Compact QR-safe invite URI guaranteed to fit inside `QrMatrix`'s Version 12 (367-byte) ceiling.
    /// Keeps up to 2 iroh peer IDs and 1 preferred non-loopback tracker URL so multi-device swarms
    /// always render a scannable QR code on Desktop, Web UI, and Mobile.
    pub fn to_qr_uri(&self) -> String {
        const QR_BYTE_LIMIT: usize = 367;
        let base_for_name = |name: &str| {
            let dn = utf8_percent_encode(name, NON_ALPHANUMERIC).to_string();
            format!(
                "s3fly://join?xt=urn:s3fly:{}&dn={dn}&sk={}",
                self.group_id, self.secret_b64
            )
        };
        let mut uri = base_for_name(&self.display_name);
        if uri.len() > QR_BYTE_LIMIT {
            let mut short_name = String::new();
            for ch in self.display_name.chars() {
                short_name.push(ch);
                let cand = base_for_name(&short_name);
                if cand.len() > QR_BYTE_LIMIT {
                    short_name.pop();
                    break;
                }
                uri = cand;
            }
        }

        for ir in self
            .iroh_peers
            .iter()
            .map(|s| s.trim())
            .filter(|s| !s.is_empty())
            .take(2)
        {
            let param = format!("&ir={}", utf8_percent_encode(ir, NON_ALPHANUMERIC));
            if uri.len() + param.len() <= QR_BYTE_LIMIT {
                uri.push_str(&param);
            }
        }

        let preferred_tracker = self
            .trackers
            .iter()
            .map(|s| s.trim())
            .find(|s| !s.is_empty() && !s.contains("127.0.0.1") && !s.contains("localhost"))
            .or_else(|| self.trackers.iter().map(|s| s.trim()).find(|s| !s.is_empty()));
        if let Some(tr) = preferred_tracker {
            let param = format!("&tr={}", utf8_percent_encode(tr, NON_ALPHANUMERIC));
            if uri.len() + param.len() <= QR_BYTE_LIMIT {
                uri.push_str(&param);
            }
        }
        uri
    }

    pub fn parse(raw: &str) -> Result<Self> {
        let trimmed = raw.trim();
        let query = trimmed
            .strip_prefix("s3fly://join?")
            .or_else(|| trimmed.strip_prefix("magnet:?"))
            .ok_or_else(|| {
                S3FlyError::InvalidArgument(
                    "invite link must start with 's3fly://join?...'".into(),
                )
            })?;

        let mut group_id = None;
        let mut display_name = String::from("Unnamed Group");
        let mut secret_b64 = None;
        let mut iroh_peers = Vec::new();
        let mut trackers = Vec::new();

        for pair in query.split('&') {
            let Some((k, v)) = pair.split_once('=') else {
                continue;
            };
            let val = percent_decode_str(v).decode_utf8_lossy().to_string();
            match k {
                "xt" => {
                    if let Some(id) = val.strip_prefix("urn:s3fly:") {
                        group_id = Some(id.to_string());
                    }
                }
                "dn" => display_name = val,
                "sk" => secret_b64 = Some(val),
                "ir" => {
                    if !val.is_empty() && !iroh_peers.contains(&val) {
                        iroh_peers.push(val);
                    }
                }
                "tr" => {
                    if !val.is_empty() && !trackers.contains(&val) {
                        trackers.push(val);
                    }
                }
                _ => {}
            }
        }

        let group_id = group_id
            .filter(|s| s.len() >= 16)
            .ok_or_else(|| S3FlyError::InvalidArgument("missing valid xt=urn:s3fly:<id>".into()))?;
        let secret_b64 = secret_b64
            .filter(|s| !s.is_empty())
            .ok_or_else(|| S3FlyError::InvalidArgument("missing group secret (sk)".into()))?;

        Ok(Self {
            group_id,
            display_name,
            secret_b64,
            iroh_peers,
            trackers,
        })
    }

    /// Derive a cryptographic BLAKE3 keyed MAC proof so only authorized devices holding
    /// the group secret can join or exchange metadata torrents.
    pub fn compute_join_proof(&self, device_id: &str) -> Result<String> {
        let secret_bytes = B64URL
            .decode(&self.secret_b64)
            .map_err(|e| S3FlyError::Crypto(format!("invalid group secret encoding: {e}")))?;
        let key: [u8; 32] = if secret_bytes.len() == 32 {
            secret_bytes.try_into().unwrap()
        } else {
            *blake3::hash(&secret_bytes).as_bytes()
        };
        let mut hasher = blake3::Hasher::new_keyed(&key);
        hasher.update(b"s3fly-group-join-v1::");
        hasher.update(self.group_id.as_bytes());
        hasher.update(b"::");
        hasher.update(device_id.as_bytes());
        Ok(hasher.finalize().to_hex().to_string())
    }

    /// Derive the group's dedicated AES-256-GCM encryption key.
    pub fn derive_sse_key(&self) -> SseKey {
        SseKey::from_secret(&format!("group:{}:{}", self.group_id, self.secret_b64))
    }
}

/// A single device (peer) participating in a Swarm Group, carrying a BitTorrent-style piece bitfield.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GroupDevice {
    pub device_id: String,
    pub device_name: String,
    pub addr: String,
    /// Persistent NAT-traversing `iroh` P2P EndpointId for internet QUIC/DERP connectivity.
    #[serde(default)]
    pub iroh_node_id: Option<String>,
    /// Active transport label (`local`, `iroh-quic`, `lan-http`).
    #[serde(default)]
    pub transport: String,
    pub is_local: bool,
    pub online: bool,
    pub joined_at: DateTime<Utc>,
    pub last_seen: DateTime<Utc>,
    /// BitTorrent-style HAVE set: BLAKE3 hashes of object & metadata pieces seeded by this device.
    pub have_pieces: BTreeSet<String>,
    pub uploaded_bytes: u64,
    pub downloaded_bytes: u64,
    /// Hardware class, age & reliability weightage of this group member device.
    #[serde(default)]
    pub device_profile: DeviceProfile,
    /// Cryptographic User Identity (`vault_owner_id`) owning this device (`Some("vault-...")`).
    /// Devices sharing the same `owner_vault_id` belong to the same User (e.g. your Mac + iPhone).
    #[serde(default)]
    pub owner_vault_id: Option<String>,
    /// Human display name of the User owning this device (e.g. `"Samarth"`).
    #[serde(default)]
    pub owner_name: Option<String>,
}

impl GroupDevice {
    pub fn seed_ratio(&self, total_group_pieces: usize) -> f64 {
        if total_group_pieces == 0 {
            return 1.0;
        }
        (self.have_pieces.len() as f64 / total_group_pieces as f64).clamp(0.0, 1.0)
    }
}

/// BitTorrent-style Group Metadata Torrent (`BEP 9` / `ut_metadata` inspired):
/// the group's entire catalog state (buckets + object manifests) is split into 16 KiB
/// content-addressed BLAKE3 pieces with a single verifiable `metadata_info_hash` Merkle root!
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MetadataTorrent {
    pub group_id: GroupId,
    /// Monotonic revision counter bumped whenever group metadata changes.
    pub revision: u64,
    /// BLAKE3 Merkle root over `piece_hashes` (acts as the torrent `info_hash`).
    pub metadata_info_hash: String,
    pub total_bytes: usize,
    pub piece_size: usize,
    /// Ordered BLAKE3 hashes of every 16 KiB metadata piece.
    pub piece_hashes: Vec<String>,
    pub updated_at: DateTime<Utc>,
}

fn default_key_epoch() -> u32 {
    1
}

/// Complete persistent Swarm Group state ("User Group / Private BitTorrent-S3 Colony").
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SwarmGroup {
    pub id: GroupId,
    pub name: String,
    pub secret_b64: String,
    /// Monotonic encryption key epoch (incremented on every key rotation / member revocation).
    #[serde(default = "default_key_epoch")]
    pub key_epoch: u32,
    /// Historical epoch secrets retained for active members to decrypt pre-rotation objects.
    #[serde(default)]
    pub epoch_secrets: BTreeMap<u32, String>,
    /// Revoked device IDs permanently blocked from handshakes, syncs, and future epoch keys.
    #[serde(default)]
    pub revoked_devices: BTreeSet<String>,
    pub created_at: DateTime<Utc>,
    pub owner_device_id: String,
    /// S3 buckets owned & synced by this group across all member devices.
    pub buckets: Vec<String>,
    /// Peer Exchange (PEX) roster of devices joined to this group.
    pub devices: BTreeMap<String, GroupDevice>,
    /// Latest BitTorrent-style Metadata Torrent descriptor for this group.
    pub metadata_torrent: MetadataTorrent,
    /// Optional per-Hive storage cap contributed by THIS device (`None` = unlimited).
    #[serde(default)]
    pub local_quota_bytes: Option<u64>,
}

impl SwarmGroup {
    pub fn create(
        name: impl Into<String>,
        owner_device_id: impl Into<String>,
        owner_addr: impl Into<String>,
        default_bucket: impl Into<String>,
    ) -> Self {
        Self::create_with_passphrase(name, None, owner_device_id, owner_addr, None, default_bucket)
    }

    /// Create a Swarm Group with an optional human passphrase (deterministic group_id + secret)
    /// and optional persistent `iroh` P2P EndpointId for NAT-traversing internet connections!
    pub fn create_with_passphrase(
        name: impl Into<String>,
        passphrase: Option<&str>,
        owner_device_id: impl Into<String>,
        owner_addr: impl Into<String>,
        owner_iroh_id: Option<String>,
        default_bucket: impl Into<String>,
    ) -> Self {
        let name = name.into();
        let owner_device_id = owner_device_id.into();
        let owner_addr = owner_addr.into();
        let default_bucket = default_bucket.into();

        let (id, secret_b64) = match passphrase.map(str::trim).filter(|p| !p.is_empty()) {
            Some(pass) => {
                let m = GroupMagnet::from_name_and_passphrase(&name, pass, Vec::new(), Vec::new());
                (m.group_id, m.secret_b64)
            }
            None => {
                let mut secret = [0u8; 32];
                OsRng.fill_bytes(&mut secret);
                let secret_b64 = B64URL.encode(secret);

                let mut id_hasher = blake3::Hasher::new();
                id_hasher.update(b"s3fly-group-id::");
                id_hasher.update(&secret);
                id_hasher.update(name.as_bytes());
                let id = id_hasher.finalize().to_hex()[..32].to_string();
                (id, secret_b64)
            }
        };

        let now = Utc::now();
        let mut devices = BTreeMap::new();
        devices.insert(
            owner_device_id.clone(),
            GroupDevice {
                device_id: owner_device_id.clone(),
                device_name: owner_device_id.clone(),
                addr: owner_addr,
                iroh_node_id: owner_iroh_id,
                transport: "local".to_string(),
                is_local: true,
                online: true,
                joined_at: now,
                last_seen: now,
                have_pieces: BTreeSet::new(),
                uploaded_bytes: 0,
                downloaded_bytes: 0,
                device_profile: DeviceProfile::detect_local(),
                owner_vault_id: None,
                owner_name: None,
            },
        );

        let empty_torrent = MetadataTorrent {
            group_id: id.clone(),
            revision: 1,
            metadata_info_hash: blake3_hex(b"{}"),
            total_bytes: 2,
            piece_size: METADATA_PIECE_SIZE,
            piece_hashes: vec![blake3_hex(b"{}")],
            updated_at: now,
        };

        let mut epoch_secrets = BTreeMap::new();
        epoch_secrets.insert(1, secret_b64.clone());

        Self {
            id,
            name,
            secret_b64,
            key_epoch: 1,
            epoch_secrets,
            revoked_devices: BTreeSet::new(),
            created_at: now,
            owner_device_id,
            buckets: vec![default_bucket],
            devices,
            metadata_torrent: empty_torrent,
            local_quota_bytes: None,
        }
    }

    /// Rotate the group's 256-bit encryption secret to `key_epoch + 1` (forward-ratcheted epoch)
    /// and optionally revoke a compromised or departed member device so it can never sync or
    /// decrypt objects uploaded after revocation.
    pub fn rotate_key(&mut self, revoke_device_id: Option<&str>) -> u32 {
        if let Some(dev_id) = revoke_device_id.map(str::trim).filter(|s| !s.is_empty()) {
            self.revoked_devices.insert(dev_id.to_string());
            if let Some(dev) = self.devices.get_mut(dev_id) {
                dev.online = false;
            }
        }
        let cur_epoch = self.key_epoch.max(1);
        self.epoch_secrets
            .entry(cur_epoch)
            .or_insert_with(|| self.secret_b64.clone());
        let next_epoch = cur_epoch + 1;
        let mut next_secret = [0u8; 32];
        OsRng.fill_bytes(&mut next_secret);
        let next_b64 = B64URL.encode(next_secret);
        self.key_epoch = next_epoch;
        self.secret_b64 = next_b64.clone();
        self.epoch_secrets.insert(next_epoch, next_b64);
        next_epoch
    }

    pub fn is_device_revoked(&self, device_id: &str) -> bool {
        self.revoked_devices.contains(device_id)
    }

    /// Derive the AES-256-GCM encryption key for a specific group key epoch (or current epoch if 0).
    pub fn sse_key_for_epoch(&self, epoch: u32) -> SseKey {
        let secret = if epoch == 0 || epoch == self.key_epoch {
            self.secret_b64.as_str()
        } else {
            self.epoch_secrets
                .get(&epoch)
                .map(String::as_str)
                .unwrap_or(self.secret_b64.as_str())
        };
        SseKey::from_secret(&format!("group:{}:e{}:{}", self.id, epoch.max(1), secret))
    }

    pub fn magnet(&self, primary_tracker: &str) -> GroupMagnet {
        self.magnet_with_iroh(primary_tracker, None)
    }

    pub fn magnet_with_iroh(
        &self,
        primary_tracker: &str,
        local_iroh_id: Option<&str>,
    ) -> GroupMagnet {
        let mut trackers = Vec::new();
        if !primary_tracker.trim().is_empty() {
            trackers.push(primary_tracker.to_string());
        }
        let mut iroh_peers = Vec::new();
        if let Some(ir) = local_iroh_id {
            if !ir.trim().is_empty() {
                iroh_peers.push(ir.trim().to_string());
            }
        }
        for dev in self.devices.values() {
            if dev.online {
                if (dev.addr.starts_with("http://") || dev.addr.starts_with("https://"))
                    && !trackers.contains(&dev.addr)
                {
                    trackers.push(dev.addr.clone());
                }
                if let Some(ir) = &dev.iroh_node_id {
                    if !ir.trim().is_empty() && !iroh_peers.contains(ir) {
                        iroh_peers.push(ir.clone());
                    }
                }
            }
        }
        GroupMagnet {
            group_id: self.id.clone(),
            display_name: self.name.clone(),
            secret_b64: self.secret_b64.clone(),
            iroh_peers,
            trackers,
        }
    }

    pub fn verify_join_proof(&self, device_id: &str, proof: &str) -> bool {
        if self.is_device_revoked(device_id) {
            return false;
        }
        let magnet = GroupMagnet {
            group_id: self.id.clone(),
            display_name: self.name.clone(),
            secret_b64: self.secret_b64.clone(),
            iroh_peers: Vec::new(),
            trackers: Vec::new(),
        };
        magnet
            .compute_join_proof(device_id)
            .map(|expected| ct_eq_str(&expected, proof))
            .unwrap_or(false)
    }

    pub fn online_device_count(&self) -> usize {
        self.devices.values().filter(|d| d.online).count()
    }
}

/// Split serialized group metadata JSON into BitTorrent-style 16 KiB content-addressed pieces
/// and compute its verifiable `MetadataTorrent` descriptor (`metadata_info_hash`).
pub fn build_metadata_torrent(
    group_id: &str,
    revision: u64,
    payload: &[u8],
) -> (MetadataTorrent, Vec<(String, Vec<u8>)>) {
    let mut pieces = Vec::new();
    let mut piece_hashes = Vec::new();

    if payload.is_empty() {
        let h = blake3_hex(b"{}");
        piece_hashes.push(h.clone());
        pieces.push((h, b"{}".to_vec()));
    } else {
        for chunk in payload.chunks(METADATA_PIECE_SIZE) {
            let h = blake3_hex(chunk);
            piece_hashes.push(h.clone());
            pieces.push((h, chunk.to_vec()));
        }
    }

    let info_hash = merkle_root(&piece_hashes);
    let torrent = MetadataTorrent {
        group_id: group_id.to_string(),
        revision,
        metadata_info_hash: info_hash,
        total_bytes: payload.len(),
        piece_size: METADATA_PIECE_SIZE,
        piece_hashes,
        updated_at: Utc::now(),
    };
    (torrent, pieces)
}

/// Verify and reassemble metadata pieces against a `MetadataTorrent` descriptor.
pub fn assemble_metadata_torrent(
    torrent: &MetadataTorrent,
    pieces_by_hash: &BTreeMap<String, Vec<u8>>,
) -> Result<Vec<u8>> {
    let computed_root = merkle_root(&torrent.piece_hashes);
    if computed_root != torrent.metadata_info_hash {
        return Err(S3FlyError::DataCorrupted(format!(
            "group metadata info_hash mismatch: expected {}, computed {computed_root}",
            torrent.metadata_info_hash
        )));
    }

    let mut out = Vec::with_capacity(torrent.total_bytes);
    for expected_hash in &torrent.piece_hashes {
        let bytes = pieces_by_hash.get(expected_hash).ok_or_else(|| {
            S3FlyError::QuorumUnavailable(format!("missing metadata piece {expected_hash}"))
        })?;
        if blake3_hex(bytes) != *expected_hash {
            return Err(S3FlyError::DataCorrupted(format!(
                "corrupted metadata piece {expected_hash}"
            )));
        }
        out.extend_from_slice(bytes);
    }
    Ok(out)
}

/// BitTorrent Rarest-First Piece Selection: ranks all pieces in `all_pieces` from fewest seeders
/// to most seeders across online `devices`, so new or healing devices replicate the rarest pieces first!
pub fn rarest_first_pieces(
    all_pieces: &[String],
    devices: &BTreeMap<String, GroupDevice>,
) -> Vec<(String, usize)> {
    let mut ranked: Vec<(String, usize)> = all_pieces
        .iter()
        .map(|h| {
            let seeders = devices
                .values()
                .filter(|d| d.online && d.have_pieces.contains(h))
                .count();
            (h.clone(), seeders)
        })
        .collect();
    ranked.sort_by_key(|(_, count)| *count);
    ranked
}

/// Turn a human group name into a valid AWS S3 bucket slug.
pub fn slugify_bucket(name: &str) -> String {
    let mut out = String::new();
    let mut prev_dash = false;
    for ch in name.chars() {
        let lc = ch.to_ascii_lowercase();
        if lc.is_ascii_alphanumeric() {
            out.push(lc);
            prev_dash = false;
        } else if !prev_dash && !out.is_empty() {
            out.push('-');
            prev_dash = true;
        }
    }
    let trimmed = out.trim_matches('-').to_string();
    if trimmed.len() < 3 {
        format!("hive-{trimmed}grp")
    } else if trimmed.len() > 48 {
        trimmed[..48].trim_matches('-').to_string()
    } else {
        trimmed
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn magnet_link_roundtrip_and_hmac_join_proof() {
        let group = SwarmGroup::create(
            "Family Cloud",
            "macbook-pro",
            "http://127.0.0.1:9000",
            "family-cloud",
        );
        let magnet = group.magnet("http://127.0.0.1:9000");
        let uri = magnet.to_uri();
        assert!(uri.starts_with("s3fly://join?xt=urn:s3fly:"));

        let parsed = GroupMagnet::parse(&uri).unwrap();
        assert_eq!(parsed.group_id, group.id);
        assert_eq!(parsed.display_name, "Family Cloud");
        assert_eq!(parsed.secret_b64, group.secret_b64);
        assert_eq!(parsed.trackers, vec!["http://127.0.0.1:9000"]);

        let proof = parsed.compute_join_proof("iphone-16").unwrap();
        assert!(group.verify_join_proof("iphone-16", &proof));
        assert!(!group.verify_join_proof("rogue-device", &proof));
    }

    #[test]
    fn metadata_torrent_piece_chunking_merkle_verification_and_rarest_first() {
        let payload = b"{\"bucket\":\"studio\",\"keys\":[\"a\",\"b\"]}".repeat(1200);
        let (torrent, pieces) = build_metadata_torrent("grp-01", 4, &payload);
        assert!(torrent.piece_hashes.len() >= 3);

        let map: BTreeMap<String, Vec<u8>> = pieces.into_iter().collect();
        let assembled = assemble_metadata_torrent(&torrent, &map).unwrap();
        assert_eq!(assembled, payload);

        // Rarest-first ranking prioritizes pieces with fewer seeders
        let mut devices = BTreeMap::new();
        let now = Utc::now();
        let mut h1 = BTreeSet::new();
        h1.insert(torrent.piece_hashes[0].clone());
        h1.insert(torrent.piece_hashes[1].clone());
        let mut h2 = BTreeSet::new();
        h2.insert(torrent.piece_hashes[0].clone());
        devices.insert(
            "d1".into(),
            GroupDevice {
                device_id: "d1".into(),
                device_name: "d1".into(),
                addr: "http://127.0.0.1:9000".into(),
                iroh_node_id: None,
                transport: "local".into(),
                is_local: true,
                online: true,
                joined_at: now,
                last_seen: now,
                have_pieces: h1,
                uploaded_bytes: 0,
                downloaded_bytes: 0,
                device_profile: DeviceProfile::default(),
                owner_vault_id: None,
                owner_name: None,
            },
        );
        devices.insert(
            "d2".into(),
            GroupDevice {
                device_id: "d2".into(),
                device_name: "d2".into(),
                addr: "http://127.0.0.1:9001".into(),
                iroh_node_id: None,
                transport: "lan-http".into(),
                is_local: false,
                online: true,
                joined_at: now,
                last_seen: now,
                have_pieces: h2,
                uploaded_bytes: 0,
                downloaded_bytes: 0,
                device_profile: DeviceProfile::default(),
                owner_vault_id: None,
                owner_name: None,
            },
        );

        let rarest = rarest_first_pieces(&torrent.piece_hashes, &devices);
        assert_eq!(rarest[0].1, 0); // piece[2] has 0 seeders -> highest priority!
        assert_eq!(rarest.last().unwrap().0, torrent.piece_hashes[0]); // piece[0] has 2 seeders
    }

    #[test]
    fn passphrase_group_derivation_and_iroh_magnet_roundtrip() {
        let g_a = SwarmGroup::create_with_passphrase(
            "Family Cloud",
            Some("golden-honey-2026"),
            "mac-a",
            "http://192.168.1.10:9000",
            Some("iroh-peer-aaa111".into()),
            "family-cloud",
        );
        let g_b = SwarmGroup::create_with_passphrase(
            "  family cloud ",
            Some("golden-honey-2026"),
            "mac-b",
            "http://10.0.0.5:9000",
            Some("iroh-peer-bbb222".into()),
            "family-cloud",
        );
        // Same group name + passphrase => exact same group_id & secret!
        assert_eq!(g_a.id, g_b.id);
        assert_eq!(g_a.secret_b64, g_b.secret_b64);

        let uri = g_a
            .magnet_with_iroh("http://192.168.1.10:9000", Some("iroh-peer-aaa111"))
            .to_uri();
        assert!(uri.contains("&ir=iroh%2Dpeer%2Daaa111"));
        let parsed = GroupMagnet::parse(&uri).unwrap();
        assert_eq!(parsed.iroh_peers, vec!["iroh-peer-aaa111"]);
        assert_eq!(parsed.group_id, g_a.id);

        // Zero-knowledge Personal Vault key roundtrip
        let vault = crate::PersonalVaultKey::from_recovery_phrase("honey amber quartz prism cedar velvet falcon solar");
        let (ct_key, nonce) = vault.encrypt_key("my-vault", "taxes/2026-return.pdf").unwrap();
        let pt_key = vault.decrypt_key("my-vault", &ct_key, &nonce).unwrap();
        assert_eq!(pt_key, "taxes/2026-return.pdf");

        // Another user's vault key CANNOT decrypt the filename!
        let other = crate::PersonalVaultKey::generate();
        assert!(other.decrypt_key("my-vault", &ct_key, &nonce).is_err());

        // Group Key Epoch Rotation & Member Revocation
        let mut grp = g_a.clone();
        let old_secret = grp.secret_b64.clone();
        let old_proof = grp.magnet("http://127.0.0.1:9000").compute_join_proof("stolen-laptop").unwrap();
        assert!(grp.verify_join_proof("stolen-laptop", &old_proof));
        let k_epoch1 = grp.sse_key_for_epoch(1);
        let (ct_e1, n_e1) = k_epoch1.encrypt(b"aad", b"before revocation").unwrap();

        let new_epoch = grp.rotate_key(Some("stolen-laptop"));
        assert_eq!(new_epoch, 2);
        assert_ne!(grp.secret_b64, old_secret);
        assert!(grp.is_device_revoked("stolen-laptop"));
        // Revoked device is rejected even with the new secret!
        let new_proof_revoked = grp.magnet("http://127.0.0.1:9000").compute_join_proof("stolen-laptop").unwrap();
        assert!(!grp.verify_join_proof("stolen-laptop", &new_proof_revoked));
        // Honest member can still decrypt epoch-1 data AND gets a brand new epoch-2 key
        assert_eq!(grp.sse_key_for_epoch(1).decrypt(b"aad", &ct_e1, &n_e1).unwrap(), b"before revocation");
        let (ct_e2, n_e2) = grp.sse_key_for_epoch(2).encrypt(b"aad2", b"after revocation").unwrap();
        assert!(k_epoch1.decrypt(b"aad2", &ct_e2, &n_e2).is_err());

        // Large multi-peer magnets still produce compact, valid QR URIs <= 367 bytes
        let big_magnet = GroupMagnet {
            group_id: g_a.id.clone(),
            display_name: "Mahendra Extended Family Swarm With Many Nodes".to_string(),
            secret_b64: g_a.secret_b64.clone(),
            iroh_peers: vec![
                "6f1a9c2b3d4e5f60718293a4b5c6d7e8f90123456789abcdef0123456789abcd".into(),
                "1a2b3c4d5e6f708192a3b4c5d6e7f8091a2b3c4d5e6f708192a3b4c5d6e7f809".into(),
                "99887766554433221100ffeeddccbbaa99887766554433221100ffeeddccbbaa".into(),
            ],
            trackers: vec![
                "http://127.0.0.1:9000".into(),
                "http://192.168.1.42:9000".into(),
                "http://100.64.0.12:9000".into(),
            ],
        };
        let qr_uri = big_magnet.to_qr_uri();
        assert!(qr_uri.len() <= 367, "qr_uri len {} > 367", qr_uri.len());
        assert!(crate::QrMatrix::encode_bytes(qr_uri.as_bytes()).is_ok());
        let reparsed = GroupMagnet::parse(&qr_uri).unwrap();
        assert_eq!(reparsed.group_id, big_magnet.group_id);
        assert_eq!(reparsed.secret_b64, big_magnet.secret_b64);
    }
}
