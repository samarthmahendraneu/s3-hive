use crate::error::{Result, S3FlyError};
use aes_gcm::{
    aead::{Aead, KeyInit, Payload},
    Aes256Gcm, Nonce,
};
use argon2::{Algorithm, Argon2, Params, Version};
use base64::{engine::general_purpose::STANDARD as B64, Engine as _};
use chrono::{DateTime, Duration, Utc};
use hmac::{Hmac, Mac};
use md5::{Digest as Md5Digest, Md5};
use percent_encoding::{utf8_percent_encode, AsciiSet, NON_ALPHANUMERIC};
use rand::rngs::OsRng;
use rand::RngCore;
use sha2::Sha256;
use std::collections::BTreeMap;
use std::path::Path;
use subtle::ConstantTimeEq;
use zeroize::{Zeroize, ZeroizeOnDrop};

type HmacSha256 = Hmac<Sha256>;

/// Constant-time equality for cryptographic MACs, signatures, and secrets.
pub fn ct_eq_str(a: &str, b: &str) -> bool {
    let ab = a.as_bytes();
    let bb = b.as_bytes();
    if ab.len() != bb.len() {
        return false;
    }
    bool::from(ab.ct_eq(bb))
}

/// Memory-hard Argon2id (v19, 16 MiB RAM, 2 iterations, 1 lane) key derivation
/// producing a 256-bit key resistant to offline GPU/ASIC brute-force attacks.
pub fn argon2id_derive_32(secret: &[u8], domain_salt: &[u8]) -> [u8; 32] {
    let salt_full = blake3::derive_key("s3-hive-argon2id-salt-v2", domain_salt);
    let salt = &salt_full[..16];
    let params = Params::new(16 * 1024, 2, 1, Some(32)).expect("valid Argon2id params");
    let argon2 = Argon2::new(Algorithm::Argon2id, Version::V0x13, params);
    let mut out = [0u8; 32];
    argon2
        .hash_password_into(secret, salt, &mut out)
        .expect("Argon2id derivation succeeds");
    out
}

/// Hash a human Web UI / LAN passcode with a random 128-bit salt + Argon2id (`v2:<salt>:<hash>`).
pub fn hash_passcode_argon2(passcode: &str) -> String {
    let mut salt = [0u8; 16];
    OsRng.fill_bytes(&mut salt);
    let params = Params::new(16 * 1024, 2, 1, Some(32)).expect("valid Argon2id params");
    let argon2 = Argon2::new(Algorithm::Argon2id, Version::V0x13, params);
    let mut out = [0u8; 32];
    argon2
        .hash_password_into(passcode.trim().as_bytes(), &salt, &mut out)
        .expect("Argon2id passcode hash succeeds");
    format!("v2:{}:{}", hex::encode(salt), hex::encode(out))
}

/// Verify a Web UI / LAN passcode against an Argon2id (`v2:...`) or legacy BLAKE3 hash in constant time.
pub fn verify_passcode_hash(passcode: &str, stored_hash: &str) -> bool {
    let clean = passcode.trim();
    if let Some(rest) = stored_hash.strip_prefix("v2:") {
        let Some((salt_hex, expected_hex)) = rest.split_once(':') else {
            return false;
        };
        let Ok(salt) = hex::decode(salt_hex) else {
            return false;
        };
        if salt.len() < 8 {
            return false;
        }
        let params = Params::new(16 * 1024, 2, 1, Some(32)).expect("valid Argon2id params");
        let argon2 = Argon2::new(Algorithm::Argon2id, Version::V0x13, params);
        let mut out = [0u8; 32];
        if argon2
            .hash_password_into(clean.as_bytes(), &salt, &mut out)
            .is_err()
        {
            return false;
        }
        return ct_eq_str(&hex::encode(out), expected_hex);
    }
    // Legacy v1 BLAKE3 fallback so existing deployments continue working seamlessly
    let legacy = blake3_hex(format!("s3fly-web-ui-passcode-v1::{clean}").as_bytes());
    ct_eq_str(&legacy, stored_hash)
}

/// RFC 3986 unreserved characters (AWS SigV4 URI encoding set).
const AWS_URI_ENCODE_SET: &AsciiSet = &NON_ALPHANUMERIC
    .remove(b'-')
    .remove(b'_')
    .remove(b'.')
    .remove(b'~');

const AWS_PATH_ENCODE_SET: &AsciiSet = &AWS_URI_ENCODE_SET.remove(b'/');

/// Compute hex-encoded 256-bit BLAKE3 digest.
pub fn blake3_hex(data: &[u8]) -> String {
    blake3::hash(data).to_hex().to_string()
}

/// Compute a deterministic BLAKE3 Merkle root over an ordered slice of shard hashes.
pub fn merkle_root(hashes: &[String]) -> String {
    if hashes.is_empty() {
        return blake3_hex(b"");
    }
    let mut level: Vec<[u8; 32]> = hashes
        .iter()
        .map(|h| *blake3::hash(h.as_bytes()).as_bytes())
        .collect();
    while level.len() > 1 {
        let mut next = Vec::with_capacity(level.len().div_ceil(2));
        for pair in level.chunks(2) {
            let mut hasher = blake3::Hasher::new();
            hasher.update(&pair[0]);
            if pair.len() == 2 {
                hasher.update(&pair[1]);
            } else {
                hasher.update(&pair[0]);
            }
            next.push(*hasher.finalize().as_bytes());
        }
        level = next;
    }
    hex::encode(level[0])
}

/// Standard AWS S3 single-part ETag (MD5 hex without surrounding quotes).
pub fn md5_etag(data: &[u8]) -> String {
    let mut hasher = Md5::new();
    hasher.update(data);
    hex::encode(hasher.finalize())
}

/// Standard AWS S3 multipart ETag: `md5(concat(raw_md5_of_parts))-{part_count}`.
pub fn multipart_etag(part_hex_etags: &[String]) -> String {
    let mut hasher = Md5::new();
    for etag in part_hex_etags {
        let clean = etag.trim_matches('"');
        if let Ok(raw) = hex::decode(clean) {
            hasher.update(raw);
        } else {
            hasher.update(clean.as_bytes());
        }
    }
    format!("{}-{}", hex::encode(hasher.finalize()), part_hex_etags.len())
}

pub fn sha256_hex(data: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(data);
    hex::encode(hasher.finalize())
}

/// Server-Side Encryption (SSE-S3) master key using AES-256-GCM authenticated encryption.
/// Key material is automatically zeroized from RAM on drop.
#[derive(Clone, Zeroize, ZeroizeOnDrop)]
pub struct SseKey {
    key_bytes: [u8; 32],
}

impl SseKey {
    /// Construct directly from a 256-bit derived key buffer.
    pub fn from_raw_bytes(key_bytes: [u8; 32]) -> Self {
        Self { key_bytes }
    }

    /// Derive a 256-bit AES key from an arbitrary passphrase/cluster secret via BLAKE3 KDF.
    pub fn from_secret(secret: &str) -> Self {
        let derived = blake3::derive_key("s3-fly-sse-s3-aes256gcm-v1", secret.as_bytes());
        Self { key_bytes: derived }
    }

    /// Generate a fresh random 256-bit key using the OS CSPRNG.
    pub fn generate() -> Self {
        let mut key_bytes = [0u8; 32];
        OsRng.fill_bytes(&mut key_bytes);
        Self { key_bytes }
    }

    /// Encrypt plaintext with a unique 96-bit OS-random nonce and AAD (e.g., `bucket/key/version`).
    /// Returns `(ciphertext, base64_nonce)`.
    pub fn encrypt(&self, aad: &[u8], plaintext: &[u8]) -> Result<(Vec<u8>, String)> {
        let cipher = Aes256Gcm::new_from_slice(&self.key_bytes)
            .map_err(|e| S3FlyError::Crypto(e.to_string()))?;
        let mut nonce_bytes = [0u8; 12];
        OsRng.fill_bytes(&mut nonce_bytes);
        let nonce = Nonce::from_slice(&nonce_bytes);
        let ciphertext = cipher
            .encrypt(
                nonce,
                Payload {
                    msg: plaintext,
                    aad,
                },
            )
            .map_err(|e| S3FlyError::Crypto(format!("AES-256-GCM encrypt failed: {e}")))?;
        Ok((ciphertext, B64.encode(nonce_bytes)))
    }

    /// Decrypt ciphertext using the stored base64 nonce and matching AAD.
    pub fn decrypt(&self, aad: &[u8], ciphertext: &[u8], nonce_b64: &str) -> Result<Vec<u8>> {
        let cipher = Aes256Gcm::new_from_slice(&self.key_bytes)
            .map_err(|e| S3FlyError::Crypto(e.to_string()))?;
        let nonce_raw = B64
            .decode(nonce_b64)
            .map_err(|e| S3FlyError::Crypto(format!("invalid nonce base64: {e}")))?;
        if nonce_raw.len() != 12 {
            return Err(S3FlyError::Crypto("invalid AES-GCM nonce length".to_string()));
        }
        let nonce = Nonce::from_slice(&nonce_raw);
        cipher
            .decrypt(
                nonce,
                Payload {
                    msg: ciphertext,
                    aad,
                },
            )
            .map_err(|e| S3FlyError::Crypto(format!("AES-256-GCM decrypt/auth failed: {e}")))
    }
}

/// Cryptographic mutual authentication key for inter-node `/_peer/*` HTTP and `iroh` QUIC RPCs.
/// Uses timestamped BLAKE3 keyed-MAC tags with replay-window protection and constant-time validation.
#[derive(Clone, Zeroize, ZeroizeOnDrop)]
pub struct PeerAuthKey {
    key_bytes: [u8; 32],
}

impl PeerAuthKey {
    /// Derive the cluster's peer-mesh authentication key from the shared cluster secret.
    pub fn from_cluster_secret(cluster_secret: &str) -> Self {
        let key_bytes = blake3::derive_key("s3-hive-peer-mesh-auth-v2", cluster_secret.as_bytes());
        Self { key_bytes }
    }

    pub fn key_bytes(&self) -> &[u8; 32] {
        &self.key_bytes
    }

    /// Sign an RPC or HTTP peer request: returns `"<unix_ts>:<64hex_mac>"`.
    pub fn sign(&self, method: &str, path: &str, timestamp_secs: i64, body_hash_hex: &str) -> String {
        let mut h = blake3::Hasher::new_keyed(&self.key_bytes);
        h.update(b"s3hive-peer-auth-v2::");
        h.update(method.as_bytes());
        h.update(b"::");
        h.update(path.as_bytes());
        h.update(b"::");
        h.update(timestamp_secs.to_string().as_bytes());
        h.update(b"::");
        h.update(body_hash_hex.as_bytes());
        format!("{timestamp_secs}:{}", h.finalize().to_hex())
    }

    /// Verify a `"<unix_ts>:<64hex_mac>"` tag in constant time with replay-window protection.
    pub fn verify(
        &self,
        token: &str,
        method: &str,
        path: &str,
        body_hash_hex: &str,
        now_secs: i64,
        max_skew_secs: i64,
    ) -> Result<()> {
        let Some((ts_str, provided_mac)) = token.trim().split_once(':') else {
            return Err(S3FlyError::AccessDenied("malformed peer auth tag".into()));
        };
        let ts: i64 = ts_str
            .parse()
            .map_err(|_| S3FlyError::AccessDenied("invalid peer auth timestamp".into()))?;
        if (now_secs - ts).abs() > max_skew_secs {
            return Err(S3FlyError::AccessDenied(
                "peer auth timestamp outside replay window".into(),
            ));
        }
        let expected_full = self.sign(method, path, ts, body_hash_hex);
        let (_, expected_mac) = expected_full.split_once(':').unwrap();
        if !ct_eq_str(expected_mac, provided_mac) {
            return Err(S3FlyError::AccessDenied("invalid peer auth MAC".into()));
        }
        Ok(())
    }
}

/// Set restrictive `0o600` owner-only permissions on sensitive local key files on Unix.
pub fn enforce_private_file_perms(path: &Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600));
    }
    #[cfg(not(unix))]
    {
        let _ = path;
    }
}

/// Derive a local machine-bound sealing key for encrypting secrets (`vault.phrase`, `iroh.key`) at rest.
fn local_keystore_sealing_key(data_dir: &Path) -> Result<SseKey> {
    let salt_path = data_dir.join(".keystore.salt");
    let salt_bytes: [u8; 32] = if salt_path.exists() {
        let raw = std::fs::read(&salt_path)?;
        if raw.len() == 32 {
            raw.try_into().unwrap()
        } else {
            let mut s = [0u8; 32];
            OsRng.fill_bytes(&mut s);
            std::fs::write(&salt_path, s)?;
            enforce_private_file_perms(&salt_path);
            s
        }
    } else {
        if let Some(p) = salt_path.parent() {
            std::fs::create_dir_all(p)?;
        }
        let mut s = [0u8; 32];
        OsRng.fill_bytes(&mut s);
        std::fs::write(&salt_path, s)?;
        enforce_private_file_perms(&salt_path);
        s
    };

    let mut h = blake3::Hasher::new();
    h.update(b"s3hive-local-keystore-v2::");
    h.update(&salt_bytes);
    if let Ok(user) = std::env::var("USER").or_else(|_| std::env::var("USERNAME")) {
        h.update(user.as_bytes());
    }
    if let Ok(host) = std::env::var("HOSTNAME") {
        h.update(host.as_bytes());
    }
    Ok(SseKey::from_raw_bytes(*h.finalize().as_bytes()))
}

const SEALED_PREFIX: &str = "S3HIVE-SEALED-V2:";

/// Encrypt a local secret string at rest with AES-256-GCM and `0o600` POSIX permissions.
pub fn seal_secret_file(data_dir: &Path, path: &Path, label: &str, plaintext: &str) -> Result<()> {
    let key = local_keystore_sealing_key(data_dir)?;
    let aad = format!("s3hive-keystore:{label}");
    let (ct, nonce) = key.encrypt(aad.as_bytes(), plaintext.as_bytes())?;
    let payload = format!("{SEALED_PREFIX}{nonce}:{}", B64.encode(ct));
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let tmp = path.with_extension("seal.tmp");
    std::fs::write(&tmp, payload.as_bytes())?;
    enforce_private_file_perms(&tmp);
    std::fs::rename(&tmp, path)?;
    enforce_private_file_perms(path);
    Ok(())
}

/// Read and unseal a local secret file; transparently migrates legacy plaintext files to sealed v2!
pub fn unseal_secret_file(data_dir: &Path, path: &Path, label: &str) -> Result<Option<String>> {
    if !path.exists() {
        return Ok(None);
    }
    let raw = std::fs::read_to_string(path)?;
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    if let Some(rest) = trimmed.strip_prefix(SEALED_PREFIX) {
        let Some((nonce, ct_b64)) = rest.split_once(':') else {
            return Err(S3FlyError::Crypto("corrupt sealed keystore entry".into()));
        };
        let ct = B64
            .decode(ct_b64)
            .map_err(|e| S3FlyError::Crypto(format!("invalid keystore b64: {e}")))?;
        let key = local_keystore_sealing_key(data_dir)?;
        let aad = format!("s3hive-keystore:{label}");
        let pt = key.decrypt(aad.as_bytes(), &ct, nonce)?;
        let text = String::from_utf8(pt)
            .map_err(|e| S3FlyError::Crypto(format!("invalid keystore utf8: {e}")))?;
        return Ok(Some(text));
    }
    // Transparent migration from legacy plaintext key file -> AES-256-GCM sealed + 0600 perms
    let legacy = trimmed.to_string();
    let _ = seal_secret_file(data_dir, path, label, &legacy);
    Ok(Some(legacy))
}

/// Curated 256-word phonetic vocabulary (8 bits/word -> 16 words = 128 bits cryptographic entropy)
/// used to generate human-friendly, audit-strength Private Vault recovery phrases.
const VAULT_WORDS: [&str; 256] = [
    "acorn", "agate", "alder", "almond", "amber", "anchor", "anise", "anvil",
    "apex", "apricot", "arbor", "arch", "ash", "aspen", "aster", "atlas",
    "atoll", "aurora", "autumn", "avalanche", "azalea", "azure", "bamboo", "banyan",
    "barley", "basalt", "basin", "bayou", "beacon", "beech", "berry", "beryl",
    "birch", "bison", "blaze", "bloom", "bluff", "boulder", "bramble", "breeze",
    "briar", "bridge", "brine", "brook", "brush", "cairn", "calcite", "canyon",
    "carob", "cascade", "cedar", "celadon", "chalk", "channel", "cherry", "chime",
    "cinder", "cipher", "citrine", "citrus", "cliff", "cloud", "clover", "cobalt",
    "cobble", "comet", "compass", "condor", "conifer", "copper", "coral", "cornet",
    "cosmos", "cotton", "cougar", "cove", "crane", "crater", "creek", "crest",
    "crimson", "crocus", "crown", "crystal", "current", "cypress", "dahlia", "daisy",
    "dawn", "delta", "dew", "diamond", "dolphin", "drift", "drizzle", "dune",
    "dusk", "eagle", "echo", "eclipse", "egret", "elder", "elm", "ember",
    "emerald", "equinox", "ermine", "estuary", "fable", "falcon", "fawn", "feather",
    "fennel", "fern", "field", "fig", "finch", "fjord", "flame", "flax",
    "flint", "flora", "flute", "fog", "forest", "forge", "fossil", "fox",
    "frost", "gale", "garden", "garnet", "gazelle", "gecko", "geyser", "ginger",
    "glacier", "glade", "gleam", "glen", "glow", "granite", "gravel", "griffin",
    "grove", "gull", "harbor", "harvest", "hawk", "hazel", "hearth", "heather",
    "helix", "hemlock", "heron", "hickory", "hill", "hollow", "honey", "horizon",
    "ibis", "icicle", "indigo", "inlet", "iris", "iron", "island", "ivory",
    "jade", "jaguar", "jasmine", "jasper", "jay", "juniper", "kelp", "kestrel",
    "kindle", "kingfisher", "knoll", "lagoon", "larch", "lark", "laurel", "lava",
    "lavender", "leaf", "lichen", "lilac", "lily", "limestone", "linden", "lotus",
    "lunar", "lupine", "lynx", "magpie", "mahogany", "mallow", "mango", "maple",
    "marble", "marigold", "marsh", "marten", "meadow", "mesa", "meteor", "mica",
    "mint", "mirage", "mist", "monarch", "moon", "moraine", "moss", "moth",
    "mulberry", "myrtle", "nebula", "nectar", "nettle", "nimbus", "north", "nutmeg",
    "oak", "oasis", "obsidian", "ochre", "olive", "onyx", "opal", "orbit",
    "orchard", "orchid", "oriole", "orion", "osprey", "otter", "owl", "palm",
    "panther", "papaya", "pebble", "pecan", "pelican", "peony", "pepper", "perlite",
    "petal", "petrel", "pewter", "phoenix", "pine", "plover", "plum", "pollen",
];

/// Personal Zero-Knowledge Vault Key that never leaves the owner's own devices.
/// Uses 128-bit recovery phrases stretched through memory-hard Argon2id (`v19`, 16 MiB RAM)
/// and zeroizes all key material from RAM on drop.
#[derive(Clone, Zeroize, ZeroizeOnDrop)]
pub struct PersonalVaultKey {
    recovery_phrase: String,
    #[zeroize(skip)]
    owner_id: String,
    sse_key: SseKey,
}

impl PersonalVaultKey {
    /// Generate a fresh OS-CSPRNG 16-word recovery phrase (**128 bits of cryptographic entropy**).
    pub fn generate() -> Self {
        let mut raw = [0u8; 16];
        OsRng.fill_bytes(&mut raw);
        let words: Vec<&str> = raw
            .iter()
            .map(|b| VAULT_WORDS[*b as usize])
            .collect();
        Self::from_recovery_phrase(&words.join("-"))
    }

    /// Deterministically reconstruct the Personal Vault Key from a recovery phrase or passphrase
    /// using Argon2id memory-hard key stretching.
    pub fn from_recovery_phrase(phrase: &str) -> Self {
        let normalized = phrase
            .trim()
            .to_ascii_lowercase()
            .split(|c: char| c.is_whitespace() || c == '-')
            .filter(|w| !w.is_empty())
            .collect::<Vec<_>>()
            .join("-");
        let stretched = argon2id_derive_32(
            normalized.as_bytes(),
            b"s3hive-personal-vault-argon2id-v2",
        );
        let sse_key = SseKey::from_raw_bytes(stretched);
        let pub_fp = blake3::derive_key("s3hive-vault-owner-id-v2", &stretched);
        let owner_id = format!("vault-{}", hex::encode(&pub_fp[..8]));
        Self {
            recovery_phrase: normalized,
            owner_id,
            sse_key,
        }
    }

    pub fn recovery_phrase(&self) -> &str {
        &self.recovery_phrase
    }

    /// Public non-secret owner fingerprint (`vault-<16hex>`) safe to store in synced group metadata.
    pub fn owner_id(&self) -> &str {
        &self.owner_id
    }

    pub fn sse_key(&self) -> &SseKey {
        &self.sse_key
    }

    /// Encrypt a plaintext object key so peer devices never learn filenames inside a Private Vault.
    pub fn encrypt_key(&self, bucket: &str, key: &str) -> Result<(String, String)> {
        let aad = format!("vault-key:{}:{bucket}", self.owner_id);
        let (ct, nonce) = self.sse_key.encrypt(aad.as_bytes(), key.as_bytes())?;
        Ok((B64.encode(ct), nonce))
    }

    /// Decrypt an encrypted vault filename back to the readable path.
    pub fn decrypt_key(&self, bucket: &str, cipher_b64: &str, nonce_b64: &str) -> Result<String> {
        let aad = format!("vault-key:{}:{bucket}", self.owner_id);
        let raw = B64
            .decode(cipher_b64)
            .map_err(|e| S3FlyError::Crypto(format!("invalid vault key b64: {e}")))?;
        let pt = self.sse_key.decrypt(aad.as_bytes(), &raw, nonce_b64)?;
        String::from_utf8(pt).map_err(|e| S3FlyError::Crypto(format!("vault key utf8: {e}")))
    }

    /// Compute an opaque storage alias safe to expose to untrusted group peers.
    pub fn opaque_key_alias(&self, bucket: &str, key: &str) -> String {
        let mut h = blake3::Hasher::new();
        h.update(b"s3fly-opaque-alias-v1::");
        h.update(self.owner_id.as_bytes());
        h.update(b"::");
        h.update(bucket.as_bytes());
        h.update(b"::");
        h.update(key.as_bytes());
        format!("vault/{}.enc", &h.finalize().to_hex()[..24])
    }
}

/// Zero-server Cryptographic User Identity pairing link (`s3fly://identity?v=1&n=...&p=...`)
/// used in QR codes and 1-tap clipboard sharing to link your Mac, iPhone, and iPad into the
/// exact same 16-word Personal Vault Identity.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UserIdentityLink {
    pub display_name: Option<String>,
    pub recovery_phrase: String,
}

impl UserIdentityLink {
    /// Encode `(display_name, recovery_phrase)` into a compact `s3fly://identity?...` URI
    /// suitable for QR codes and clipboard pairing.
    pub fn encode(display_name: &str, recovery_phrase: &str) -> String {
        let name_enc = percent_encoding::utf8_percent_encode(
            display_name.trim(),
            percent_encoding::NON_ALPHANUMERIC,
        )
        .to_string();
        let phrase_enc = percent_encoding::utf8_percent_encode(
            recovery_phrase.trim(),
            percent_encoding::NON_ALPHANUMERIC,
        )
        .to_string();
        if name_enc.is_empty() {
            format!("s3fly://identity?v=1&p={phrase_enc}")
        } else {
            format!("s3fly://identity?v=1&n={name_enc}&p={phrase_enc}")
        }
    }

    /// Parse EITHER an `s3fly://identity?...` / `s3hive://identity?...` QR URI OR a plain
    /// 16-word (or 8+ char) recovery phrase into `(optional_display_name, recovery_phrase)`.
    pub fn parse(raw: &str) -> Result<Self> {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return Err(S3FlyError::InvalidArgument(
                "identity link or recovery phrase is empty".into(),
            ));
        }
        if let Some(query) = trimmed
            .strip_prefix("s3fly://identity?")
            .or_else(|| trimmed.strip_prefix("s3hive://identity?"))
        {
            let mut display_name: Option<String> = None;
            let mut phrase: Option<String> = None;
            for pair in query.split('&') {
                let Some((k, v)) = pair.split_once('=') else {
                    continue;
                };
                let val = percent_encoding::percent_decode_str(v)
                    .decode_utf8_lossy()
                    .trim()
                    .to_string();
                match k {
                    "n" | "name" if !val.is_empty() => display_name = Some(val),
                    "p" | "phrase" if !val.is_empty() => phrase = Some(val),
                    _ => {}
                }
            }
            let recovery_phrase = phrase.ok_or_else(|| {
                S3FlyError::InvalidArgument("identity QR link missing recovery phrase".into())
            })?;
            if recovery_phrase.len() < 8 {
                return Err(S3FlyError::InvalidArgument(
                    "recovery phrase in identity link is too short".into(),
                ));
            }
            return Ok(Self {
                display_name,
                recovery_phrase,
            });
        }
        if trimmed.contains("://") || trimmed.starts_with("magnet:?") {
            return Err(S3FlyError::InvalidArgument(
                "not a personal identity link or recovery phrase (expected 's3fly://identity?...' or 16 recovery words)".into(),
            ));
        }
        if trimmed.len() < 8 {
            return Err(S3FlyError::InvalidArgument(
                "recovery phrase must be at least 8 characters".into(),
            ));
        }
        Ok(Self {
            display_name: None,
            recovery_phrase: trimmed.to_string(),
        })
    }
}

/// Format query parameters into a sorted AWS SigV4 canonical query string (`Key=Value&...`).
pub fn canonical_s3_query(params: &BTreeMap<String, String>) -> String {
    params
        .iter()
        .map(|(k, v)| {
            format!(
                "{}={}",
                utf8_percent_encode(k, AWS_URI_ENCODE_SET),
                utf8_percent_encode(v, AWS_URI_ENCODE_SET)
            )
        })
        .collect::<Vec<_>>()
        .join("&")
}

/// AWS SigV4 credentials for S3 authentication and presigned URLs.
#[derive(Debug, Clone)]
pub struct SigV4Credentials {
    pub access_key: String,
    pub secret_key: String,
    pub region: String,
}

impl Default for SigV4Credentials {
    fn default() -> Self {
        Self {
            access_key: "s3flyadmin".to_string(),
            secret_key: "s3flysecretkey".to_string(),
            region: "us-east-1".to_string(),
        }
    }
}

fn hmac_sha256(key: &[u8], data: &[u8]) -> Vec<u8> {
    let mut mac = <HmacSha256 as Mac>::new_from_slice(key).expect("HMAC accepts any key length");
    mac.update(data);
    mac.finalize().into_bytes().to_vec()
}

/// Derive AWS SigV4 signing key: `HMAC(HMAC(HMAC(HMAC("AWS4"+secret, date), region), "s3"), "aws4_request")`.
pub fn derive_sigv4_signing_key(secret_key: &str, date_stamp: &str, region: &str) -> Vec<u8> {
    let k_date = hmac_sha256(format!("AWS4{secret_key}").as_bytes(), date_stamp.as_bytes());
    let k_region = hmac_sha256(&k_date, region.as_bytes());
    let k_service = hmac_sha256(&k_region, b"s3");
    hmac_sha256(&k_service, b"aws4_request")
}

/// Generate a standard AWS S3 SigV4 presigned URL (compatible with `curl`, browsers, and AWS SDKs).
pub fn generate_presigned_url(
    endpoint: &str,
    method: &str,
    bucket: &str,
    key: &str,
    creds: &SigV4Credentials,
    expires_secs: u64,
    now: DateTime<Utc>,
) -> String {
    generate_presigned_url_with_params(endpoint, method, bucket, key, creds, expires_secs, now, &[])
}

/// Generate a presigned URL with optional signed S3 query overrides (e.g. `response-content-disposition`).
#[allow(clippy::too_many_arguments)]
pub fn generate_presigned_url_with_params(
    endpoint: &str,
    method: &str,
    bucket: &str,
    key: &str,
    creds: &SigV4Credentials,
    expires_secs: u64,
    now: DateTime<Utc>,
    extra_params: &[(&str, &str)],
) -> String {
    let amz_date = now.format("%Y%m%dT%H%M%SZ").to_string();
    let date_stamp = now.format("%Y%m%d").to_string();
    let credential_scope = format!("{date_stamp}/{}/s3/aws4_request", creds.region);
    let credential = format!("{}/{credential_scope}", creds.access_key);

    let host = endpoint
        .trim_start_matches("http://")
        .trim_start_matches("https://")
        .trim_end_matches('/');

    let canonical_uri = format!(
        "/{}/{}",
        utf8_percent_encode(bucket, AWS_URI_ENCODE_SET),
        utf8_percent_encode(key.trim_start_matches('/'), AWS_PATH_ENCODE_SET)
    );

    let mut params = BTreeMap::new();
    for (k, v) in extra_params {
        params.insert((*k).to_string(), (*v).to_string());
    }
    params.insert("X-Amz-Algorithm".to_string(), "AWS4-HMAC-SHA256".to_string());
    params.insert("X-Amz-Credential".to_string(), credential);
    params.insert("X-Amz-Date".to_string(), amz_date.clone());
    params.insert("X-Amz-Expires".to_string(), expires_secs.to_string());
    params.insert("X-Amz-SignedHeaders".to_string(), "host".to_string());

    let canonical_query: String = params
        .iter()
        .map(|(k, v)| {
            format!(
                "{}={}",
                utf8_percent_encode(k, AWS_URI_ENCODE_SET),
                utf8_percent_encode(v, AWS_URI_ENCODE_SET)
            )
        })
        .collect::<Vec<_>>()
        .join("&");

    let canonical_headers = format!("host:{host}\n");
    let canonical_request = format!(
        "{method}\n{canonical_uri}\n{canonical_query}\n{canonical_headers}\nhost\nUNSIGNED-PAYLOAD"
    );

    let string_to_sign = format!(
        "AWS4-HMAC-SHA256\n{amz_date}\n{credential_scope}\n{}",
        sha256_hex(canonical_request.as_bytes())
    );

    let signing_key = derive_sigv4_signing_key(&creds.secret_key, &date_stamp, &creds.region);
    let signature = hex::encode(hmac_sha256(&signing_key, string_to_sign.as_bytes()));

    format!(
        "{}{canonical_uri}?{canonical_query}&X-Amz-Signature={signature}",
        endpoint.trim_end_matches('/')
    )
}

/// Verify an incoming AWS SigV4 presigned query string.
pub fn verify_presigned_query(
    method: &str,
    canonical_uri: &str,
    host: &str,
    query_params: &BTreeMap<String, String>,
    creds: &SigV4Credentials,
    now: DateTime<Utc>,
) -> Result<()> {
    let algo = query_params
        .get("X-Amz-Algorithm")
        .ok_or_else(|| S3FlyError::SignatureDoesNotMatch("missing X-Amz-Algorithm".into()))?;
    if algo != "AWS4-HMAC-SHA256" {
        return Err(S3FlyError::SignatureDoesNotMatch("unsupported algorithm".into()));
    }
    let amz_date = query_params
        .get("X-Amz-Date")
        .ok_or_else(|| S3FlyError::SignatureDoesNotMatch("missing X-Amz-Date".into()))?;
    let expires: i64 = query_params
        .get("X-Amz-Expires")
        .and_then(|s| s.parse().ok())
        .ok_or_else(|| S3FlyError::InvalidArgument("invalid X-Amz-Expires".into()))?;
    if !(1..=604_800).contains(&expires) {
        return Err(S3FlyError::InvalidArgument(
            "X-Amz-Expires must be between 1 and 604800 seconds".into(),
        ));
    }
    let provided_sig = query_params
        .get("X-Amz-Signature")
        .ok_or_else(|| S3FlyError::SignatureDoesNotMatch("missing X-Amz-Signature".into()))?;
    let credential = query_params
        .get("X-Amz-Credential")
        .ok_or_else(|| S3FlyError::SignatureDoesNotMatch("missing X-Amz-Credential".into()))?;

    let parts: Vec<&str> = credential.split('/').collect();
    if parts.len() != 5 || parts[0] != creds.access_key {
        return Err(S3FlyError::AccessDenied("invalid access key in presigned URL".into()));
    }
    if parts[3] != "s3" || parts[4] != "aws4_request" {
        return Err(S3FlyError::AccessDenied(
            "invalid credential scope in presigned URL".into(),
        ));
    }
    let date_stamp = parts[1];
    let region = parts[2];

    let signed_time = chrono::NaiveDateTime::parse_from_str(amz_date, "%Y%m%dT%H%M%SZ")
        .map(|dt| dt.and_utc())
        .map_err(|_| S3FlyError::SignatureDoesNotMatch("invalid X-Amz-Date".into()))?;
    if now > signed_time + Duration::seconds(expires) {
        return Err(S3FlyError::AccessDenied("presigned URL has expired".into()));
    }

    let signed_headers = query_params
        .get("X-Amz-SignedHeaders")
        .map(String::as_str)
        .unwrap_or("host");

    let canonical_query: String = query_params
        .iter()
        .filter(|(k, _)| k.as_str() != "X-Amz-Signature")
        .map(|(k, v)| {
            format!(
                "{}={}",
                utf8_percent_encode(k, AWS_URI_ENCODE_SET),
                utf8_percent_encode(v, AWS_URI_ENCODE_SET)
            )
        })
        .collect::<Vec<_>>()
        .join("&");

    let normalized_uri = {
        let decoded = percent_encoding::percent_decode_str(canonical_uri).decode_utf8_lossy();
        utf8_percent_encode(&decoded, AWS_PATH_ENCODE_SET).to_string()
    };

    let canonical_headers = format!("host:{host}\n");
    let canonical_request = format!(
        "{method}\n{normalized_uri}\n{canonical_query}\n{canonical_headers}\n{signed_headers}\nUNSIGNED-PAYLOAD"
    );
    let scope = format!("{date_stamp}/{region}/s3/aws4_request");
    let string_to_sign = format!(
        "AWS4-HMAC-SHA256\n{amz_date}\n{scope}\n{}",
        sha256_hex(canonical_request.as_bytes())
    );
    let signing_key = derive_sigv4_signing_key(&creds.secret_key, date_stamp, region);
    let expected_sig = hex::encode(hmac_sha256(&signing_key, string_to_sign.as_bytes()));

    if !ct_eq_str(&expected_sig, provided_sig) {
        return Err(S3FlyError::SignatureDoesNotMatch(
            "presigned URL signature mismatch".into(),
        ));
    }
    Ok(())
}

/// Signed AWS SigV4 HTTP request headers (`Authorization`, `x-amz-date`, `x-amz-content-sha256`)
/// for talking to any S3-compatible Cloud Witness bucket (AWS S3, Backblaze B2, Cloudflare R2, MinIO, S3-Hive).
pub fn sign_sigv4_headers(
    method: &str,
    canonical_uri: &str,
    canonical_query: &str,
    host: &str,
    payload: &[u8],
    creds: &SigV4Credentials,
    now: DateTime<Utc>,
) -> BTreeMap<String, String> {
    let amz_date = now.format("%Y%m%dT%H%M%SZ").to_string();
    let date_stamp = now.format("%Y%m%d").to_string();
    let payload_hash = sha256_hex(payload);

    let normalized_uri = {
        let decoded = percent_encoding::percent_decode_str(canonical_uri).decode_utf8_lossy();
        utf8_percent_encode(&decoded, AWS_PATH_ENCODE_SET).to_string()
    };

    let signed_headers = "host;x-amz-content-sha256;x-amz-date";
    let canonical_headers = format!(
        "host:{host}\nx-amz-content-sha256:{payload_hash}\nx-amz-date:{amz_date}\n"
    );
    let canonical_request = format!(
        "{method}\n{normalized_uri}\n{canonical_query}\n{canonical_headers}\n{signed_headers}\n{payload_hash}"
    );
    let scope = format!("{date_stamp}/{}/s3/aws4_request", creds.region);
    let string_to_sign = format!(
        "AWS4-HMAC-SHA256\n{amz_date}\n{scope}\n{}",
        sha256_hex(canonical_request.as_bytes())
    );
    let signing_key = derive_sigv4_signing_key(&creds.secret_key, &date_stamp, &creds.region);
    let signature = hex::encode(hmac_sha256(&signing_key, string_to_sign.as_bytes()));

    let authorization = format!(
        "AWS4-HMAC-SHA256 Credential={}/{scope}, SignedHeaders={signed_headers}, Signature={signature}",
        creds.access_key
    );

    let mut out = BTreeMap::new();
    out.insert("host".to_string(), host.to_string());
    out.insert("x-amz-date".to_string(), amz_date);
    out.insert("x-amz-content-sha256".to_string(), payload_hash);
    out.insert("authorization".to_string(), authorization);
    out
}

/// Verify an `Authorization: AWS4-HMAC-SHA256 Credential=..., SignedHeaders=..., Signature=...` header.
pub fn verify_sigv4_header(
    method: &str,
    canonical_uri: &str,
    canonical_query: &str,
    headers: &BTreeMap<String, String>,
    payload_hash: &str,
    auth_header: &str,
    creds: &SigV4Credentials,
) -> Result<()> {
    let rest = auth_header
        .strip_prefix("AWS4-HMAC-SHA256 ")
        .ok_or_else(|| S3FlyError::SignatureDoesNotMatch("unsupported auth scheme".into()))?;

    let mut credential = "";
    let mut signed_headers = "";
    let mut signature = "";
    for part in rest.split(',') {
        let part = part.trim();
        if let Some(v) = part.strip_prefix("Credential=") {
            credential = v;
        } else if let Some(v) = part.strip_prefix("SignedHeaders=") {
            signed_headers = v;
        } else if let Some(v) = part.strip_prefix("Signature=") {
            signature = v;
        }
    }

    let cred_parts: Vec<&str> = credential.split('/').collect();
    if cred_parts.len() != 5 || cred_parts[0] != creds.access_key {
        return Err(S3FlyError::AccessDenied("invalid AWS access key".into()));
    }
    let date_stamp = cred_parts[1];
    let region = cred_parts[2];

    let amz_date = headers
        .get("x-amz-date")
        .ok_or_else(|| S3FlyError::SignatureDoesNotMatch("missing x-amz-date".into()))?;

    let mut canonical_headers = String::new();
    for h_name in signed_headers.split(';') {
        let val = headers.get(h_name).map(String::as_str).unwrap_or("");
        canonical_headers.push_str(h_name);
        canonical_headers.push(':');
        canonical_headers.push_str(val.trim());
        canonical_headers.push('\n');
    }

    let canonical_request = format!(
        "{method}\n{canonical_uri}\n{canonical_query}\n{canonical_headers}\n{signed_headers}\n{payload_hash}"
    );
    let scope = format!("{date_stamp}/{region}/s3/aws4_request");
    let string_to_sign = format!(
        "AWS4-HMAC-SHA256\n{amz_date}\n{scope}\n{}",
        sha256_hex(canonical_request.as_bytes())
    );
    let signing_key = derive_sigv4_signing_key(&creds.secret_key, date_stamp, region);
    let expected = hex::encode(hmac_sha256(&signing_key, string_to_sign.as_bytes()));

    if !ct_eq_str(&expected, signature) {
        return Err(S3FlyError::SignatureDoesNotMatch(
            "SigV4 header signature mismatch".into(),
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sse_aes256_gcm_roundtrip_and_aad_binding() {
        let key = SseKey::from_secret("hive-master-secret");
        let aad = b"my-bucket/secret.txt/v1";
        let plaintext = b"ultra-durable encrypted bytes";
        let (ct, nonce) = key.encrypt(aad, plaintext).unwrap();
        assert_ne!(ct, plaintext);
        let pt = key.decrypt(aad, &ct, &nonce).unwrap();
        assert_eq!(pt, plaintext);
        // Wrong AAD must fail authentication
        assert!(key.decrypt(b"other-bucket/secret.txt/v1", &ct, &nonce).is_err());
    }

    #[test]
    fn presigned_url_generation_and_verification() {
        let creds = SigV4Credentials::default();
        let now = Utc::now();
        let url = generate_presigned_url(
            "http://127.0.0.1:9000",
            "GET",
            "photos",
            "hive/bee.png",
            &creds,
            300,
            now,
        );
        let (_, query) = url.split_once('?').unwrap();
        let mut params = BTreeMap::new();
        for pair in query.split('&') {
            let (k, v) = pair.split_once('=').unwrap();
            params.insert(
                percent_encoding::percent_decode_str(k).decode_utf8().unwrap().to_string(),
                percent_encoding::percent_decode_str(v).decode_utf8().unwrap().to_string(),
            );
        }
        verify_presigned_query("GET", "/photos/hive/bee.png", "127.0.0.1:9000", &params, &creds, now)
            .unwrap();
        // Expired check fails
        assert!(verify_presigned_query(
            "GET",
            "/photos/hive/bee.png",
            "127.0.0.1:9000",
            &params,
            &creds,
            now + Duration::seconds(600),
        )
        .is_err());

        // Download attachment presigned link with spaces & parens in filename verifies cleanly!
        let dl_url = generate_presigned_url_with_params(
            "http://127.0.0.1:9000",
            "GET",
            "photos",
            "Screenshot (1) test.png",
            &creds,
            300,
            now,
            &[(
                "response-content-disposition",
                "attachment; filename=\"Screenshot (1) test.png\"",
            )],
        );
        let (_, q2) = dl_url.split_once('?').unwrap();
        let mut p2 = BTreeMap::new();
        for pair in q2.split('&') {
            let (k, v) = pair.split_once('=').unwrap();
            p2.insert(
                percent_encoding::percent_decode_str(k).decode_utf8().unwrap().to_string(),
                percent_encoding::percent_decode_str(v).decode_utf8().unwrap().to_string(),
            );
        }
        verify_presigned_query(
            "GET",
            "/photos/Screenshot%20(1)%20test.png",
            "127.0.0.1:9000",
            &p2,
            &creds,
            now,
        )
        .unwrap();

        // Out-of-range X-Amz-Expires (0 or > 7 days) is rejected with InvalidArgument
        let mut zero_exp = params.clone();
        zero_exp.insert("X-Amz-Expires".to_string(), "0".to_string());
        assert!(matches!(
            verify_presigned_query(
                "GET",
                "/photos/hive/bee.png",
                "127.0.0.1:9000",
                &zero_exp,
                &creds,
                now
            ),
            Err(S3FlyError::InvalidArgument(_))
        ));

        let mut too_long = params.clone();
        too_long.insert("X-Amz-Expires".to_string(), "604801".to_string());
        assert!(matches!(
            verify_presigned_query(
                "GET",
                "/photos/hive/bee.png",
                "127.0.0.1:9000",
                &too_long,
                &creds,
                now
            ),
            Err(S3FlyError::InvalidArgument(_))
        ));

        // Invalid credential service scope is rejected with AccessDenied
        let mut bad_scope = params.clone();
        bad_scope.insert(
            "X-Amz-Credential".to_string(),
            format!("{}/20261208/us-east-1/ec2/aws4_request", creds.access_key),
        );
        assert!(matches!(
            verify_presigned_query(
                "GET",
                "/photos/hive/bee.png",
                "127.0.0.1:9000",
                &bad_scope,
                &creds,
                now
            ),
            Err(S3FlyError::AccessDenied(_))
        ));
    }

    #[test]
    fn hardened_128bit_vault_argon2id_peer_auth_and_sealed_keystore() {
        // 1. 16-word (128-bit entropy) vault key generation & Argon2id deterministic recovery
        let v1 = PersonalVaultKey::generate();
        let words: Vec<&str> = v1.recovery_phrase().split('-').collect();
        assert_eq!(words.len(), 16, "expected 16-word (128-bit) vault phrase");
        let v2 = PersonalVaultKey::from_recovery_phrase(&words.join(" "));
        assert_eq!(v1.owner_id(), v2.owner_id());
        let (ct, nonce) = v1.encrypt_key("vault", "passport.pdf").unwrap();
        assert_eq!(v2.decrypt_key("vault", &ct, &nonce).unwrap(), "passport.pdf");

        // 2. PeerAuthKey timestamped BLAKE3 MAC + replay window + tamper rejection
        let auth = PeerAuthKey::from_cluster_secret("hive-cluster-secret-2026");
        let body_hash = blake3_hex(b"shard-payload");
        let now = 1_765_000_000i64;
        let tag = auth.sign("PUT", "/_peer/shard/abcd", now, &body_hash);
        auth.verify(&tag, "PUT", "/_peer/shard/abcd", &body_hash, now + 10, 120)
            .unwrap();
        // Replay outside window rejected
        assert!(auth
            .verify(&tag, "PUT", "/_peer/shard/abcd", &body_hash, now + 300, 120)
            .is_err());
        // Tampered path or body rejected
        assert!(auth
            .verify(&tag, "PUT", "/_peer/shard/evil", &body_hash, now, 120)
            .is_err());
        assert!(auth
            .verify(&tag, "PUT", "/_peer/shard/abcd", &blake3_hex(b"tampered"), now, 120)
            .is_err());

        // 3. Argon2id passcode hashing & constant-time verification
        let h = hash_passcode_argon2("my-family-pin-99");
        assert!(h.starts_with("v2:"));
        assert!(verify_passcode_hash("my-family-pin-99", &h));
        assert!(!verify_passcode_hash("wrong-pin", &h));

        // 4. Sealed local keystore encrypts at rest & migrates legacy plaintext
        let dir = std::env::temp_dir().join(format!("s3hive-ks-{}", uuid::Uuid::new_v4()));
        let secret_path = dir.join("vault.phrase");
        seal_secret_file(&dir, &secret_path, "vault", v1.recovery_phrase()).unwrap();
        let raw_disk = std::fs::read_to_string(&secret_path).unwrap();
        assert!(raw_disk.starts_with(SEALED_PREFIX));
        assert!(!raw_disk.contains(v1.recovery_phrase()));
        assert_eq!(
            unseal_secret_file(&dir, &secret_path, "vault").unwrap().as_deref(),
            Some(v1.recovery_phrase())
        );
        // Legacy plaintext migration
        let legacy_path = dir.join("legacy.key");
        std::fs::write(&legacy_path, "deadbeef01020304").unwrap();
        assert_eq!(
            unseal_secret_file(&dir, &legacy_path, "legacy").unwrap().as_deref(),
            Some("deadbeef01020304")
        );
        assert!(std::fs::read_to_string(&legacy_path)
            .unwrap()
            .starts_with(SEALED_PREFIX));
        let _ = std::fs::remove_dir_all(&dir);

        // 5. AWS SigV4 Client Sign <-> Server Verify Roundtrip (used by S3 Cloud Witness & aws/rclone/restic)
        let creds = SigV4Credentials::default();
        let body = b"opaque-erasure-coded-parity-shard";
        let hdrs = sign_sigv4_headers(
            "PUT",
            "/witness-bucket/shards/ab/abcdef.shard",
            "",
            "s3.us-east-1.example.com:9000",
            body,
            &creds,
            Utc::now(),
        );
        verify_sigv4_header(
            "PUT",
            "/witness-bucket/shards/ab/abcdef.shard",
            "",
            &hdrs,
            hdrs.get("x-amz-content-sha256").unwrap(),
            hdrs.get("authorization").unwrap(),
            &creds,
        )
        .unwrap();
        // Tampering payload fails SigV4 check!
        assert!(verify_sigv4_header(
            "PUT",
            "/witness-bucket/shards/ab/abcdef.shard",
            "",
            &hdrs,
            &sha256_hex(b"tampered"),
            hdrs.get("authorization").unwrap(),
            &creds,
        )
        .is_err());
    }

    #[test]
    fn identity_link_rejects_hive_join_links_and_canonicalizes_s3_query() {
        assert!(UserIdentityLink::parse("s3fly://join?xt=urn:s3fly:grp-1&dn=Home&sk=abc123").is_err());
        assert!(UserIdentityLink::parse("magnet:?xt=urn:s3fly:grp-1&sk=abc123").is_err());
        let ok = UserIdentityLink::parse("s3fly://identity?n=Maya&p=honey%20amber%20quartz%20prism").unwrap();
        assert_eq!(ok.display_name.as_deref(), Some("Maya"));

        let mut q = BTreeMap::new();
        q.insert("prefix".to_string(), "photos/2026/".to_string());
        q.insert("list-type".to_string(), "2".to_string());
        q.insert("location".to_string(), String::new());
        assert_eq!(
            canonical_s3_query(&q),
            "list-type=2&location=&prefix=photos%2F2026%2F"
        );
    }
}
