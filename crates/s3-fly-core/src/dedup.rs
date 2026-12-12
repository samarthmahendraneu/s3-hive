//! Vault-Scoped Content-Defined Deduplication (FastCDC) & Compression-Before-Encryption.
//!
//! Why both matter in personal/family distributed swarms:
//! 1. **Compression before encryption**: Ciphertext from AES-256-GCM has maximal Shannon entropy
//!    and cannot be compressed. Compressing compressible payloads (JSON, logs, source code,
//!    documents, SQLite dumps) *before* encryption saves 40-80% disk and residential upload
//!    bandwidth while automatically skipping already-compressed media (JPEG, HEIC, MP4, ZSTD).
//! 2. **FastCDC content-defined chunking** (Xia et al., USENIX ATC 2016): Fixed 4 MiB stripe
//!    boundaries shift completely when a user inserts 10 bytes at the start of a file. FastCDC
//!    uses a fast Gear rolling hash with normalized chunking masks (`mask_s`, `mask_l`) so
//!    duplicate photos, videos, and slightly edited documents across 3 family devices snap to
//!    identical chunk boundaries.
//! 3. **Strict Vault-Scoped Convergent Hashing**: Chunk IDs are computed as
//!    `BLAKE3_keyed(vault_dedup_key, plaintext_chunk)`. Deduplication occurs ONLY inside the
//!    same authorized vault or Common lane, eliminating cross-tenant confirmation-of-a-file
//!    side-channel leaks!

use crate::error::{Result, S3FlyError};
use flate2::read::ZlibDecoder;
use flate2::write::ZlibEncoder;
use flate2::Compression;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::io::{Read, Write};

/// Configuration for FastCDC content-defined chunking.
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct FastCdcConfig {
    pub min_size: usize,
    pub avg_size: usize,
    pub max_size: usize,
}

impl Default for FastCdcConfig {
    fn default() -> Self {
        Self::production()
    }
}

impl FastCdcConfig {
    /// Production defaults: 64 KiB min / 256 KiB avg / 1 MiB max.
    pub const fn production() -> Self {
        Self {
            min_size: 64 * 1024,
            avg_size: 256 * 1024,
            max_size: 1024 * 1024,
        }
    }

    /// Fine-grained profile (4 KiB min / 16 KiB avg / 64 KiB max) suited for documents & tests.
    pub const fn fine() -> Self {
        Self {
            min_size: 4 * 1024,
            avg_size: 16 * 1024,
            max_size: 64 * 1024,
        }
    }
}

/// A single content-defined chunk produced by FastCDC.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CdcChunkRef {
    /// Vault-scoped keyed BLAKE3 chunk digest (prevents cross-vault dedup leakage).
    pub chunk_id: String,
    pub offset: u64,
    pub length: usize,
    pub was_deduplicated: bool,
}

/// Summary of FastCDC deduplication analysis over an object or batch of objects.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DedupPlan {
    pub chunks: Vec<CdcChunkRef>,
    pub total_bytes: u64,
    pub unique_bytes: u64,
    pub saved_bytes: u64,
    pub dedup_ratio: f64,
}

/// Deterministic 256-entry Gear hash table generated via SplitMix64 (zero external table risk).
const GEAR_TABLE: [u64; 256] = generate_gear_table();

const fn generate_gear_table() -> [u64; 256] {
    let mut table = [0u64; 256];
    let mut state: u64 = 0x5333_4849_5645_4344; // "S3HIVECD"
    let mut i = 0;
    while i < 256 {
        state = state.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = state;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        table[i] = z ^ (z >> 31);
        i += 1;
    }
    table
}

/// Compute normalized FastCDC cut-point masks `(mask_s, mask_l)` for target `avg_size`.
fn fastcdc_masks(avg_size: usize) -> (u64, u64) {
    let bits = (avg_size.max(64) as f64).log2().round() as u32;
    // Normalized chunking uses tighter mask (+1 bit) before avg_size and looser (-1 bit) after,
    // yielding tighter chunk-size variance around `avg_size`.
    let bits_s = (bits + 1).min(48);
    let bits_l = bits.saturating_sub(1).max(4);
    let mask_s = ((1u64 << bits_s) - 1) << (64 - bits_s);
    let mask_l = ((1u64 << bits_l) - 1) << (64 - bits_l);
    (mask_s, mask_l)
}

/// Split `data` into content-defined slices using FastCDC normalized Gear rolling hashing.
pub fn fastcdc_chunk_boundaries(data: &[u8], cfg: FastCdcConfig) -> Vec<(usize, usize)> {
    if data.is_empty() {
        return Vec::new();
    }
    let min_sz = cfg.min_size.max(64);
    let avg_sz = cfg.avg_size.max(min_sz);
    let max_sz = cfg.max_size.max(avg_sz);
    let (mask_s, mask_l) = fastcdc_masks(avg_sz);

    let mut bounds = Vec::new();
    let mut start = 0usize;
    let total = data.len();

    while start < total {
        let remaining = total - start;
        if remaining <= min_sz {
            bounds.push((start, total));
            break;
        }
        let normal_end = start + avg_sz.min(remaining);
        let max_end = start + max_sz.min(remaining);
        let mut fp: u64 = 0;
        let mut pos = start + min_sz;
        let mut cut = max_end;

        // Phase 1: [min_size .. avg_size] with stricter mask_s
        while pos < normal_end {
            fp = (fp << 1).wrapping_add(GEAR_TABLE[data[pos] as usize]);
            if (fp & mask_s) == 0 {
                cut = pos + 1;
                break;
            }
            pos += 1;
        }

        // Phase 2: [avg_size .. max_size] with looser mask_l
        if cut == max_end {
            while pos < max_end {
                fp = (fp << 1).wrapping_add(GEAR_TABLE[data[pos] as usize]);
                if (fp & mask_l) == 0 {
                    cut = pos + 1;
                    break;
                }
                pos += 1;
            }
        }

        bounds.push((start, cut));
        start = cut;
    }

    bounds
}

/// Compute a vault-scoped convergent chunk ID using keyed BLAKE3.
/// Two different vaults encrypting the exact same plaintext produce completely unrelated chunk IDs,
/// eliminating cross-vault existence side channels.
pub fn vault_scoped_chunk_id(vault_dedup_key: &[u8; 32], chunk_plaintext: &[u8]) -> String {
    blake3::keyed_hash(vault_dedup_key, chunk_plaintext)
        .to_hex()
        .to_string()
}

/// Derive a dedicated 32-byte FastCDC deduplication key for a vault or Common lane.
pub fn derive_vault_dedup_key(scope_secret: &[u8], scope_label: &str) -> [u8; 32] {
    let mut h = blake3::Hasher::new_derive_key("s3-hive-v3-vault-scoped-fastcdc-dedup");
    h.update(scope_label.as_bytes());
    h.update(b"::");
    h.update(scope_secret);
    *h.finalize().as_bytes()
}

/// Run FastCDC over `data` against an existing set of chunk IDs already stored inside the same
/// authorized vault, returning the deduplication plan and exact storage savings.
pub fn plan_vault_dedup(
    data: &[u8],
    vault_dedup_key: &[u8; 32],
    existing_vault_chunks: &HashSet<String>,
    cfg: FastCdcConfig,
) -> DedupPlan {
    let bounds = fastcdc_chunk_boundaries(data, cfg);
    let mut seen_in_object = HashSet::new();
    let mut chunks = Vec::with_capacity(bounds.len());
    let mut unique_bytes = 0u64;
    let mut saved_bytes = 0u64;

    for (start, end) in bounds {
        let slice = &data[start..end];
        let id = vault_scoped_chunk_id(vault_dedup_key, slice);
        let already_exists = existing_vault_chunks.contains(&id) || !seen_in_object.insert(id.clone());
        if already_exists {
            saved_bytes += slice.len() as u64;
        } else {
            unique_bytes += slice.len() as u64;
        }
        chunks.push(CdcChunkRef {
            chunk_id: id,
            offset: start as u64,
            length: slice.len(),
            was_deduplicated: already_exists,
        });
    }

    let total_bytes = data.len() as u64;
    let dedup_ratio = if total_bytes == 0 {
        1.0
    } else {
        unique_bytes as f64 / total_bytes as f64
    };

    DedupPlan {
        chunks,
        total_bytes,
        unique_bytes,
        saved_bytes,
        dedup_ratio,
    }
}

/// Compression codec applied strictly *before* AEAD encryption.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum CompressionCodec {
    #[default]
    None,
    ZlibFast,
}

/// Result of adaptive pre-encryption compression.
#[derive(Debug, Clone)]
pub struct PreEncryptPayload {
    pub data: Vec<u8>,
    pub codec: CompressionCodec,
    pub original_size: usize,
    pub stored_size: usize,
}

impl PreEncryptPayload {
    pub fn saved_bytes(&self) -> usize {
        self.original_size.saturating_sub(self.stored_size)
    }

    pub fn compression_ratio(&self) -> f64 {
        if self.original_size == 0 {
            1.0
        } else {
            self.stored_size as f64 / self.original_size as f64
        }
    }
}

/// Returns `false` for already-compressed media/archives where compressing burns CPU for ~0% gain.
pub fn is_likely_compressible(content_type: &str, key: &str) -> bool {
    let ct = content_type.to_ascii_lowercase();
    let lower_key = key.to_ascii_lowercase();

    let incompressible_ct = [
        "image/jpeg",
        "image/png",
        "image/webp",
        "image/heic",
        "image/heif",
        "image/avif",
        "video/",
        "audio/",
        "application/zip",
        "application/gzip",
        "application/zstd",
        "application/x-7z",
        "application/x-rar",
    ];
    if incompressible_ct.iter().any(|p| ct.starts_with(p)) {
        return false;
    }

    let incompressible_ext = [
        ".jpg", ".jpeg", ".png", ".webp", ".heic", ".avif", ".mp4", ".mov", ".mkv", ".webm",
        ".mp3", ".aac", ".flac", ".zip", ".gz", ".zst", ".bz2", ".xz", ".7z", ".rar",
    ];
    if incompressible_ext.iter().any(|e| lower_key.ends_with(e)) {
        return false;
    }

    true
}

/// Compress `plaintext` before encryption only when it genuinely shrinks size by >= 4%
/// and is larger than 256 bytes.
pub fn compress_before_encrypt(
    plaintext: &[u8],
    content_type: &str,
    key: &str,
) -> PreEncryptPayload {
    let orig = plaintext.len();
    if orig < 256 || !is_likely_compressible(content_type, key) {
        return PreEncryptPayload {
            data: plaintext.to_vec(),
            codec: CompressionCodec::None,
            original_size: orig,
            stored_size: orig,
        };
    }

    let mut enc = ZlibEncoder::new(Vec::with_capacity(orig / 2), Compression::fast());
    if enc.write_all(plaintext).is_err() {
        return PreEncryptPayload {
            data: plaintext.to_vec(),
            codec: CompressionCodec::None,
            original_size: orig,
            stored_size: orig,
        };
    }
    match enc.finish() {
        Ok(compressed) if (compressed.len() as f64) < (orig as f64 * 0.96) => {
            let sz = compressed.len();
            PreEncryptPayload {
                data: compressed,
                codec: CompressionCodec::ZlibFast,
                original_size: orig,
                stored_size: sz,
            }
        }
        _ => PreEncryptPayload {
            data: plaintext.to_vec(),
            codec: CompressionCodec::None,
            original_size: orig,
            stored_size: orig,
        },
    }
}

/// Decompress payload after AEAD decryption if `codec != CompressionCodec::None`.
pub fn decompress_after_decrypt(data: &[u8], codec: CompressionCodec) -> Result<Vec<u8>> {
    match codec {
        CompressionCodec::None => Ok(data.to_vec()),
        CompressionCodec::ZlibFast => {
            let mut dec = ZlibDecoder::new(data);
            let mut out = Vec::new();
            dec.read_to_end(&mut out)
                .map_err(|e| S3FlyError::Internal(format!("zlib decompress failed: {e}")))?;
            Ok(out)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn generated_fixture(len: usize) -> Vec<u8> {
        let mut data = vec![0u8; len];
        let mut s: u64 = 42;
        for b in &mut data {
            s = s
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            *b = (s >> 33) as u8;
        }
        data
    }

    /// Assert that `bounds` are half-open ranges covering every byte of `data`
    /// exactly once: first starts at 0, last ends at `data.len()`, adjacent
    /// ranges meet, and rejoining the slices reproduces `data`.
    ///
    /// For a valid configuration (as used by these tests, where the configured
    /// sizes need no clamping in `fastcdc_chunk_boundaries`), every chunk
    /// except a possibly short final one must lie within
    /// `min_size..=max_size`; the final chunk may be shorter than `min_size`
    /// but must never exceed `max_size`.
    fn assert_boundaries_cover_exactly_once(
        data: &[u8],
        cfg: FastCdcConfig,
    ) -> Vec<(usize, usize)> {
        let bounds = fastcdc_chunk_boundaries(data, cfg);
        if data.is_empty() {
            assert!(bounds.is_empty(), "empty input must yield no chunks");
            return bounds;
        }

        assert_eq!(
            bounds.first().map(|(start, _)| *start),
            Some(0),
            "first chunk must start at 0"
        );
        assert_eq!(
            bounds.last().map(|(_, end)| *end),
            Some(data.len()),
            "last chunk must end at the input length"
        );

        for window in bounds.windows(2) {
            assert_eq!(
                window[0].1, window[1].0,
                "adjacent chunks must meet without gaps or overlaps: \
                 ({}, {}) then ({}, {})",
                window[0].0, window[0].1, window[1].0, window[1].1
            );
        }

        let mut covered = 0usize;
        for &(start, end) in &bounds {
            assert!(start < end, "chunk ({start}, {end}) must be nonempty");
            assert!(end <= data.len(), "chunk ({start}, {end}) exceeds input");
            covered += end - start;
        }
        assert_eq!(
            covered,
            data.len(),
            "chunks must cover every input byte exactly once"
        );

        let min_sz = cfg.min_size.max(64);
        let max_sz = cfg.max_size.max(cfg.avg_size.max(min_sz));
        let (last, non_final) = bounds
            .split_last()
            .expect("nonempty input must yield at least one chunk");
        for &(start, end) in non_final {
            let len = end - start;
            assert!(
                (min_sz..=max_sz).contains(&len),
                "non-final chunk length {len} must be within {min_sz}..={max_sz}"
            );
        }
        let final_len = last.1 - last.0;
        assert!(
            final_len <= max_sz,
            "final chunk length {final_len} must not exceed {max_sz}"
        );

        let rejoined: Vec<u8> = bounds
            .iter()
            .flat_map(|&(start, end)| data[start..end].iter().copied())
            .collect();
        assert_eq!(rejoined, data, "slicing and rejoining must reproduce input");

        bounds
    }

    #[test]
    fn fastcdc_chunk_boundaries_cover_empty_and_short_inputs() {
        let cfg = FastCdcConfig::fine();

        let bounds = assert_boundaries_cover_exactly_once(&[], cfg);
        assert!(bounds.is_empty());

        // Shorter than the configured minimum, and exactly at it, yield a
        // single chunk spanning the whole input.
        for len in [1, cfg.min_size - 1, cfg.min_size] {
            let data = generated_fixture(len);
            let bounds = assert_boundaries_cover_exactly_once(&data, cfg);
            assert_eq!(
                bounds,
                vec![(0, len)],
                "input of {len} bytes (<= min_size {}) must be one chunk",
                cfg.min_size
            );
        }
    }

    #[test]
    fn fastcdc_chunk_boundaries_cover_generated_multi_chunk_input() {
        let cfg = FastCdcConfig::fine();
        // 256 KiB against a 16 KiB average size yields several chunks; the
        // helper additionally checks coverage, bounds, and rejoining.
        let data = generated_fixture(256 * 1024);
        let bounds = assert_boundaries_cover_exactly_once(&data, cfg);
        assert!(
            bounds.len() >= 4,
            "expected several chunks for a 256 KiB fixture, got {}",
            bounds.len()
        );
    }

    #[test]
    fn fastcdc_survives_prefix_insertion_and_deduplicates_identical_libraries() {
        // Synthesize a 256 KiB realistic photo/data blob
        let mut base = vec![0u8; 256 * 1024];
        let mut s: u64 = 42;
        for b in &mut base {
            s = s.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            *b = (s >> 33) as u8;
        }
        let cfg = FastCdcConfig::fine();
        let vault_a = derive_vault_dedup_key(b"family-vault-secret-a", "vault-a");
        let vault_b = derive_vault_dedup_key(b"other-vault-secret-b", "vault-b");

        let empty = HashSet::new();
        let plan1 = plan_vault_dedup(&base, &vault_a, &empty, cfg);
        assert!(plan1.chunks.len() >= 4);
        assert_eq!(plan1.saved_bytes, 0);

        let existing_a: HashSet<String> = plan1.chunks.iter().map(|c| c.chunk_id.clone()).collect();

        // Insert 137 bytes at the front of the file: fixed-size chunking would lose 100% dedup,
        // while FastCDC re-synchronizes after the first boundary and saves > 70% of bytes!
        let mut shifted = vec![0xAAu8; 137];
        shifted.extend_from_slice(&base);
        let plan_shifted = plan_vault_dedup(&shifted, &vault_a, &existing_a, cfg);
        assert!(
            plan_shifted.saved_bytes > (base.len() as u64 * 60) / 100,
            "FastCDC should survive prefix shift: saved {} of {}",
            plan_shifted.saved_bytes,
            shifted.len()
        );

        // Vault B checking the exact same plaintext MUST get 0 dedup matches against Vault A!
        let plan_cross_vault = plan_vault_dedup(&base, &vault_b, &existing_a, cfg);
        assert_eq!(
            plan_cross_vault.saved_bytes, 0,
            "cross-vault dedup must never leak existence"
        );
    }

    #[test]
    fn compress_before_encrypt_shrinks_json_and_skips_mp4() {
        let json_blob = r#"{"event":"shard_healed","node":"mac-studio","zone":"home","ok":true}"#
            .repeat(200)
            .into_bytes();
        let res = compress_before_encrypt(&json_blob, "application/json", "logs/hive.json");
        assert_eq!(res.codec, CompressionCodec::ZlibFast);
        assert!(res.stored_size < json_blob.len() / 5);
        let restored = decompress_after_decrypt(&res.data, res.codec).unwrap();
        assert_eq!(restored, json_blob);

        let fake_mp4 = vec![0x42u8; 8192];
        let mp4_res = compress_before_encrypt(&fake_mp4, "video/mp4", "trip/kyoto.mp4");
        assert_eq!(mp4_res.codec, CompressionCodec::None);
        assert_eq!(mp4_res.stored_size, fake_mp4.len());
    }
}
