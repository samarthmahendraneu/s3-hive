use crate::crypto::{blake3_hex, merkle_root};
use crate::error::{Result, S3FlyError};
use crate::types::ErasureProfile;
use reed_solomon_erasure::galois_8::ReedSolomon;

/// Result of Reed-Solomon erasure encoding an object payload.
#[derive(Debug, Clone)]
pub struct EncodedShards {
    pub profile: ErasureProfile,
    pub original_len: usize,
    pub shard_size: usize,
    pub shards: Vec<Vec<u8>>,
    pub shard_hashes: Vec<String>,
    pub blake3_root: String,
}

/// Output of Reed-Solomon reconstruction, including any corrupted shard indices detected via BLAKE3.
#[derive(Debug, Clone)]
pub struct DecodeOutcome {
    pub data: Vec<u8>,
    /// Indices of shards whose BLAKE3 digest did not match (bit-rot or Byzantine peer).
    pub corrupted_indices: Vec<usize>,
    /// Indices of shards that were missing and had to be reconstructed.
    pub reconstructed_indices: Vec<usize>,
}

/// Encode `data` into `k + m` Reed-Solomon shards (`k` data + `m` parity),
/// computing per-shard BLAKE3 hashes and an object-level Merkle root.
pub fn encode(profile: ErasureProfile, data: &[u8]) -> Result<EncodedShards> {
    if profile.data_shards == 0 || profile.parity_shards == 0 {
        return Err(S3FlyError::Erasure(
            "data_shards and parity_shards must both be >= 1".to_string(),
        ));
    }

    let rs = ReedSolomon::new(profile.data_shards, profile.parity_shards)
        .map_err(|e| S3FlyError::Erasure(e.to_string()))?;

    let original_len = data.len();
    // Ensure non-zero shard_size even for 0-byte objects so RS(k, m) stays uniform.
    let shard_size = if original_len == 0 {
        1
    } else {
        original_len.div_ceil(profile.data_shards)
    };

    let mut shards: Vec<Vec<u8>> = Vec::with_capacity(profile.total_shards());
    for i in 0..profile.data_shards {
        let start = i * shard_size;
        let end = ((i + 1) * shard_size).min(original_len);
        let mut buf = vec![0u8; shard_size];
        if start < original_len {
            let slice = &data[start..end];
            buf[..slice.len()].copy_from_slice(slice);
        }
        shards.push(buf);
    }
    for _ in 0..profile.parity_shards {
        shards.push(vec![0u8; shard_size]);
    }

    rs.encode(&mut shards)
        .map_err(|e| S3FlyError::Erasure(e.to_string()))?;

    let shard_hashes: Vec<String> = shards.iter().map(|s| blake3_hex(s)).collect();
    let root = merkle_root(&shard_hashes);

    Ok(EncodedShards {
        profile,
        original_len,
        shard_size,
        shards,
        shard_hashes,
        blake3_root: root,
    })
}

/// Verify and decode an object from ANY `k` valid shards out of `k + m`.
/// Corrupted shards failing BLAKE3 verification are automatically rejected and reconstructed
/// transparently from surviving honest shards (Byzantine + bit-rot immunity).
pub fn decode(
    profile: ErasureProfile,
    original_len: usize,
    mut shards: Vec<Option<Vec<u8>>>,
    expected_hashes: Option<&[String]>,
) -> Result<DecodeOutcome> {
    let total = profile.total_shards();
    if shards.len() != total {
        return Err(S3FlyError::Erasure(format!(
            "expected {total} shard slots, got {}",
            shards.len()
        )));
    }

    let mut corrupted_indices = Vec::new();
    let mut reconstructed_indices = Vec::new();

    if let Some(hashes) = expected_hashes {
        if hashes.len() != total {
            return Err(S3FlyError::Erasure(format!(
                "expected {total} shard hashes, got {}",
                hashes.len()
            )));
        }
        for (idx, slot) in shards.iter_mut().enumerate() {
            if let Some(bytes) = slot.as_ref() {
                let actual = blake3_hex(bytes);
                if actual != hashes[idx] {
                    corrupted_indices.push(idx);
                    *slot = None;
                }
            }
        }
    }

    let present_count = shards.iter().filter(|s| s.is_some()).count();
    if present_count < profile.data_shards {
        return Err(S3FlyError::QuorumUnavailable(format!(
            "need at least {} valid shards for {}, only {} available ({} corrupted)",
            profile.data_shards,
            profile.label(),
            present_count,
            corrupted_indices.len()
        )));
    }

    for (idx, slot) in shards.iter().enumerate() {
        if slot.is_none() {
            reconstructed_indices.push(idx);
        }
    }

    let rs = ReedSolomon::new(profile.data_shards, profile.parity_shards)
        .map_err(|e| S3FlyError::Erasure(e.to_string()))?;

    if !reconstructed_indices.is_empty() {
        rs.reconstruct(&mut shards)
            .map_err(|e| S3FlyError::Erasure(e.to_string()))?;
    }

    // Re-verify reconstructed shards against expected hashes if provided
    if let Some(hashes) = expected_hashes {
        for &idx in &reconstructed_indices {
            if let Some(bytes) = shards[idx].as_ref() {
                if blake3_hex(bytes) != hashes[idx] {
                    return Err(S3FlyError::DataCorrupted(format!(
                        "reconstructed shard {idx} failed BLAKE3 verification"
                    )));
                }
            }
        }
    }

    let mut out = Vec::with_capacity(original_len);
    for bytes in shards.iter().take(profile.data_shards).flatten() {
        out.extend_from_slice(bytes);
    }
    out.truncate(original_len);

    Ok(DecodeOutcome {
        data: out,
        corrupted_indices,
        reconstructed_indices,
    })
}

/// Regenerate all missing shards from `>= k` healthy shards (used by Macrophage self-healing).
pub fn heal_shards(
    profile: ErasureProfile,
    mut shards: Vec<Option<Vec<u8>>>,
    expected_hashes: &[String],
) -> Result<(Vec<Vec<u8>>, Vec<usize>)> {
    let total = profile.total_shards();
    if shards.len() != total || expected_hashes.len() != total {
        return Err(S3FlyError::Erasure("shard/hash length mismatch".to_string()));
    }

    let mut healed_indices = Vec::new();
    for (idx, slot) in shards.iter_mut().enumerate() {
        match slot {
            Some(bytes) => {
                if blake3_hex(bytes) != expected_hashes[idx] {
                    *slot = None;
                    healed_indices.push(idx);
                }
            }
            None => healed_indices.push(idx),
        }
    }

    let healthy = shards.iter().filter(|s| s.is_some()).count();
    if healthy < profile.data_shards {
        return Err(S3FlyError::QuorumUnavailable(format!(
            "cannot heal {}: only {healthy}/{} healthy shards",
            profile.label(),
            profile.data_shards
        )));
    }

    if !healed_indices.is_empty() {
        let rs = ReedSolomon::new(profile.data_shards, profile.parity_shards)
            .map_err(|e| S3FlyError::Erasure(e.to_string()))?;
        rs.reconstruct(&mut shards)
            .map_err(|e| S3FlyError::Erasure(e.to_string()))?;
    }

    let mut completed = Vec::with_capacity(total);
    for (idx, slot) in shards.into_iter().enumerate() {
        let bytes = slot.ok_or_else(|| {
            S3FlyError::Internal(format!("shard {idx} still missing after reconstruction"))
        })?;
        if blake3_hex(&bytes) != expected_hashes[idx] {
            return Err(S3FlyError::DataCorrupted(format!(
                "healed shard {idx} failed BLAKE3 integrity check"
            )));
        }
        completed.push(bytes);
    }

    Ok((completed, healed_indices))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rs_6_4_survives_four_missing_and_corrupted_shards() {
        let profile = ErasureProfile::eleven_nines(); // RS(6, 4)
        let payload = b"Nature designs resilient systems via redundancy, diversity, and fast healing! ".repeat(500);
        let encoded = encode(profile, &payload).unwrap();
        assert_eq!(encoded.shards.len(), 10);

        // Simulate 2 dead hosts (missing) + 2 bit-rotted/Byzantine hosts (corrupted) = 4 failures!
        let mut partial: Vec<Option<Vec<u8>>> = encoded.shards.iter().cloned().map(Some).collect();
        partial[0] = None; // dead host
        partial[3] = None; // dead host
        partial[1].as_mut().unwrap()[0] ^= 0xFF; // bit-rot
        partial[7].as_mut().unwrap()[5] ^= 0xAA; // Byzantine parity tamper

        let outcome = decode(profile, payload.len(), partial, Some(&encoded.shard_hashes)).unwrap();
        assert_eq!(outcome.data, payload);
        assert_eq!(outcome.corrupted_indices, vec![1, 7]);
        assert_eq!(outcome.reconstructed_indices, vec![0, 1, 3, 7]);
    }

    #[test]
    fn empty_object_roundtrips_cleanly() {
        let profile = ErasureProfile::eleven_nines();
        let encoded = encode(profile, b"").unwrap();
        let partial: Vec<Option<Vec<u8>>> = encoded.shards.iter().cloned().map(Some).collect();
        let outcome = decode(profile, 0, partial, Some(&encoded.shard_hashes)).unwrap();
        assert!(outcome.data.is_empty());
    }

    #[test]
    fn macrophage_heal_regenerates_corrupted_shards() {
        let profile = ErasureProfile::eleven_nines();
        let payload = b"self-healing organism test data 1234567890".repeat(128);
        let encoded = encode(profile, &payload).unwrap();

        let mut degraded: Vec<Option<Vec<u8>>> = encoded.shards.iter().cloned().map(Some).collect();
        degraded[2] = None;
        degraded[5].as_mut().unwrap()[0] ^= 0x55;
        degraded[9] = None;

        let (healed, indices) = heal_shards(profile, degraded, &encoded.shard_hashes).unwrap();
        assert_eq!(indices, vec![2, 5, 9]);
        assert_eq!(healed, encoded.shards);
    }
}
