//! Local Reconstruction Codes (`LRC(k, l, g)`) over `GF(2^8)`.
//!
//! Inspired by Microsoft Azure Storage's Local Reconstruction Codes (Huang et al., USENIX ATC 2012),
//! `LRC(k, l, g)` partitions `k` data shards into `l` disjoint local groups, computes 1 local XOR
//! parity shard per local group, and adds `g` global Reed-Solomon parity shards over `GF(2^8)`.
//!
//! Why this matters on residential home connections:
//! - Standard `RS(6, 4)` requires downloading **6 surviving shards** to repair 1 missing data shard.
//! - `LRC(6, 2, 2)` splits the 6 data shards into 2 local groups of 3 (`[D0, D1, D2 -> L0]` and
//!   `[D3, D4, D5 -> L1]`) plus 2 global RS parities (`G0, G1`) for the same 10 total shards
//!   (`1.67x` overhead), yet repairs any single missing data shard by reading only **3 shards**
//!   (a 50% reduction in residential upload/download repair traffic!).
//! - Any 2 simultaneous failures (and most 3-4 shard failure patterns across groups) are still
//!   recovered cleanly by combining local XOR reconstruction with global `GF(2^8)` Reed-Solomon.

use crate::crypto::{blake3_hex, merkle_root};
use crate::error::{Result, S3FlyError};
use reed_solomon_erasure::galois_8::ReedSolomon;
use serde::{Deserialize, Serialize};

/// Configuration for Azure-style Local Reconstruction Codes `LRC(k, l, g)`.
///
/// Shard layout in the returned vector of length `k + l + g`:
/// - `[0 .. k]`            : `k` systematic data shards
/// - `[k .. k + l]`        : `l` local XOR parity shards (one per local group)
/// - `[k + l .. k + l + g]`: `g` global Reed-Solomon parity shards over the `k` data shards
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct LrcProfile {
    pub data_shards: usize,
    pub local_groups: usize,
    pub global_parity: usize,
}

impl Default for LrcProfile {
    fn default() -> Self {
        Self::balanced()
    }
}

impl LrcProfile {
    /// Default `LRC(6, 2, 2)`: 6 data, 2 local parity (group size 3), 2 global RS parity.
    /// Total = 10 shards (`1.67x` overhead), single-shard repair reads only 3 shards (vs 6 in RS(6,4)).
    pub const fn balanced() -> Self {
        Self {
            data_shards: 6,
            local_groups: 2,
            global_parity: 2,
        }
    }

    /// Compact `LRC(4, 2, 2)`: 4 data, 2 local parity (group size 2), 2 global RS parity.
    /// Single-shard repair reads only 2 shards!
    pub const fn compact() -> Self {
        Self {
            data_shards: 4,
            local_groups: 2,
            global_parity: 2,
        }
    }

    /// High-efficiency archival `LRC(12, 2, 2)` (Azure's production shape: `1.33x` overhead,
    /// single-shard repair reads 6 instead of 12).
    pub const fn archival() -> Self {
        Self {
            data_shards: 12,
            local_groups: 2,
            global_parity: 2,
        }
    }

    pub const fn total_shards(&self) -> usize {
        self.data_shards + self.local_groups + self.global_parity
    }

    pub const fn total_parity(&self) -> usize {
        self.local_groups + self.global_parity
    }

    pub fn overhead_ratio(&self) -> f64 {
        self.total_shards() as f64 / self.data_shards.max(1) as f64
    }

    pub fn label(&self) -> String {
        format!(
            "LRC({},{},{})",
            self.data_shards, self.local_groups, self.global_parity
        )
    }

    /// Return the data shard indices belonging to local group `g_idx`.
    pub fn local_group_members(&self, group_idx: usize) -> Vec<usize> {
        if self.local_groups == 0 || group_idx >= self.local_groups {
            return Vec::new();
        }
        let base = self.data_shards / self.local_groups;
        let rem = self.data_shards % self.local_groups;
        let start = group_idx * base + group_idx.min(rem);
        let len = base + usize::from(group_idx < rem);
        (start..start + len).collect()
    }

    /// Return which local group a data shard `data_idx` belongs to.
    pub fn group_for_data_shard(&self, data_idx: usize) -> Option<usize> {
        if data_idx >= self.data_shards || self.local_groups == 0 {
            return None;
        }
        for g in 0..self.local_groups {
            let members = self.local_group_members(g);
            if members.contains(&data_idx) {
                return Some(g);
            }
        }
        None
    }

    /// Index of local parity shard for `group_idx`.
    pub const fn local_parity_index(&self, group_idx: usize) -> usize {
        self.data_shards + group_idx
    }

    /// Index of first global RS parity shard.
    pub const fn global_parity_start(&self) -> usize {
        self.data_shards + self.local_groups
    }

    /// Average number of shards read to repair a single missing data shard locally.
    pub fn avg_local_repair_reads(&self) -> f64 {
        if self.local_groups == 0 {
            return self.data_shards as f64;
        }
        self.data_shards as f64 / self.local_groups as f64
    }

    /// Repair bandwidth reduction percentage relative to standard RS with same `k`.
    pub fn repair_savings_percent(&self) -> f64 {
        if self.data_shards == 0 || self.local_groups <= 1 {
            return 0.0;
        }
        (1.0 - self.avg_local_repair_reads() / self.data_shards as f64) * 100.0
    }

    pub fn validate(&self) -> Result<()> {
        if self.data_shards < 2 || self.local_groups < 1 || self.global_parity < 1 {
            return Err(S3FlyError::Erasure(format!(
                "invalid LRC profile {}: need k>=2, l>=1, g>=1",
                self.label()
            )));
        }
        if self.local_groups > self.data_shards {
            return Err(S3FlyError::Erasure(format!(
                "invalid LRC profile {}: local_groups ({}) > data_shards ({})",
                self.label(),
                self.local_groups,
                self.data_shards
            )));
        }
        if self.data_shards + self.global_parity > 255 {
            return Err(S3FlyError::Erasure(
                "LRC k + g must fit in GF(2^8) (<= 255)".into(),
            ));
        }
        Ok(())
    }
}

/// Output of `encode_lrc`.
#[derive(Debug, Clone)]
pub struct LrcEncoded {
    pub profile: LrcProfile,
    pub shards: Vec<Vec<u8>>,
    pub shard_hashes: Vec<String>,
    pub merkle_root: String,
    pub shard_size: usize,
    pub original_size: usize,
}

/// Result of `decode_lrc` or `heal_lrc_shards`.
#[derive(Debug, Clone)]
pub struct LrcDecodeOutcome {
    pub data: Vec<u8>,
    pub used_local_repair: bool,
    pub used_global_repair: bool,
    pub source_shards_read: usize,
    pub repaired_indices: Vec<usize>,
}

/// Encode `data` using Local Reconstruction Code `LRC(k, l, g)`.
pub fn encode_lrc(profile: LrcProfile, data: &[u8]) -> Result<LrcEncoded> {
    profile.validate()?;

    let k = profile.data_shards;
    let l = profile.local_groups;
    let g = profile.global_parity;
    let shard_size = data.len().div_ceil(k).max(1);

    // 1. Build systematic data shards + global RS parity shards over GF(2^8)
    let rs = ReedSolomon::new(k, g)
        .map_err(|e| S3FlyError::Erasure(format!("LRC RS init failed: {e}")))?;

    let mut rs_shards: Vec<Vec<u8>> = Vec::with_capacity(k + g);
    for i in 0..k {
        let mut buf = vec![0u8; shard_size];
        let start = i * shard_size;
        if start < data.len() {
            let end = (start + shard_size).min(data.len());
            buf[..(end - start)].copy_from_slice(&data[start..end]);
        }
        rs_shards.push(buf);
    }
    for _ in 0..g {
        rs_shards.push(vec![0u8; shard_size]);
    }

    rs.encode(&mut rs_shards)
        .map_err(|e| S3FlyError::Erasure(format!("LRC global RS encode failed: {e}")))?;

    // 2. Compute `l` local XOR parity shards (one per disjoint local group)
    let mut local_parities = Vec::with_capacity(l);
    for group_idx in 0..l {
        let mut lp = vec![0u8; shard_size];
        for d_idx in profile.local_group_members(group_idx) {
            xor_into(&mut lp, &rs_shards[d_idx]);
        }
        local_parities.push(lp);
    }

    // 3. Assemble final shard list: [k data | l local parity | g global parity]
    let mut shards = Vec::with_capacity(k + l + g);
    shards.extend_from_slice(&rs_shards[..k]);
    shards.extend(local_parities);
    shards.extend_from_slice(&rs_shards[k..]);

    let shard_hashes: Vec<String> = shards.iter().map(|s| blake3_hex(s)).collect();
    let root = merkle_root(&shard_hashes);

    Ok(LrcEncoded {
        profile,
        shards,
        shard_hashes,
        merkle_root: root,
        shard_size,
        original_size: data.len(),
    })
}

/// Return the exact sibling shard indices required to repair `missing_idx` using ONLY
/// local XOR parity (zero global parity reads and zero cross-group traffic).
///
/// Returns `None` for global RS parity shards (`missing_idx >= k + l`) or invalid profiles.
pub fn local_repair_group_peers(profile: LrcProfile, missing_idx: usize) -> Option<Vec<usize>> {
    profile.validate().ok()?;
    if missing_idx < profile.data_shards {
        let group_idx = profile.group_for_data_shard(missing_idx)?;
        let mut peers: Vec<usize> = profile
            .local_group_members(group_idx)
            .into_iter()
            .filter(|&i| i != missing_idx)
            .collect();
        peers.push(profile.local_parity_index(group_idx));
        Some(peers)
    } else if missing_idx < profile.global_parity_start() {
        let group_idx = missing_idx - profile.data_shards;
        Some(profile.local_group_members(group_idx))
    } else {
        None
    }
}

/// Exact rank/decodability check for `LRC(k, l, g)`.
///
/// Unlike flat MDS `RS(k, m)` where any `k` shards suffice, a local parity shard `L_i` is
/// linearly dependent on its own local group's data shards. Hedged reads must check
/// `can_decode_lrc` before cancelling remaining in-flight shard fetches so a redundant
/// local parity does not trigger premature cancellation.
pub fn can_decode_lrc(profile: LrcProfile, present: &[bool]) -> bool {
    if profile.validate().is_err() || present.len() != profile.total_shards() {
        return false;
    }
    let k = profile.data_shards;
    let l = profile.local_groups;
    let g = profile.global_parity;

    if present[..k].iter().all(|&p| p) {
        return true;
    }

    let mut data_present = present[..k].to_vec();
    for group_idx in 0..l {
        let members = profile.local_group_members(group_idx);
        let lp_idx = profile.local_parity_index(group_idx);
        if !present[lp_idx] {
            continue;
        }
        let mut missing_idx = None;
        let mut missing_count = 0usize;
        for &m in &members {
            if !data_present[m] {
                missing_idx = Some(m);
                missing_count += 1;
            }
        }
        if missing_count == 1 {
            if let Some(idx) = missing_idx {
                data_present[idx] = true;
            }
        }
    }

    let remaining_missing_data = data_present.iter().filter(|&&p| !p).count();
    let available_global = present[k + l..k + l + g].iter().filter(|&&p| p).count();
    remaining_missing_data <= available_global
}

/// Fast local repair of a single missing shard (`missing_idx` in `0 .. k + l`) reading ONLY the
/// surviving peers in its local group (`group_size` shards instead of `k` shards!).
///
/// Returns `(repaired_shard_bytes, shards_read)`.
pub fn repair_single_shard_local(
    profile: LrcProfile,
    missing_idx: usize,
    shards: &[Option<Vec<u8>>],
) -> Result<(Vec<u8>, usize)> {
    profile.validate()?;
    if shards.len() != profile.total_shards() {
        return Err(S3FlyError::Erasure(format!(
            "LRC local repair expects {} shard slots, got {}",
            profile.total_shards(),
            shards.len()
        )));
    }

    // Determine which local group covers `missing_idx`
    let group_idx = if missing_idx < profile.data_shards {
        profile.group_for_data_shard(missing_idx).ok_or_else(|| {
            S3FlyError::Erasure(format!("data shard {missing_idx} has no local group"))
        })?
    } else if missing_idx < profile.global_parity_start() {
        missing_idx - profile.data_shards
    } else {
        return Err(S3FlyError::Erasure(
            "global RS parity shards require global reconstruction".into(),
        ));
    };

    let mut group_slots = profile.local_group_members(group_idx);
    group_slots.push(profile.local_parity_index(group_idx));

    // All other shards in this local group must be present!
    let mut shard_size = None;
    for &idx in &group_slots {
        if idx == missing_idx {
            continue;
        }
        match &shards[idx] {
            Some(buf) => {
                shard_size = Some(buf.len());
            }
            None => {
                return Err(S3FlyError::Erasure(format!(
                    "local group {group_idx} missing additional shard {idx}; fall back to global LRC recovery"
                )));
            }
        }
    }

    let size = shard_size.ok_or_else(|| S3FlyError::Erasure("empty local group".into()))?;
    let mut recovered = vec![0u8; size];
    let mut reads = 0usize;
    for &idx in &group_slots {
        if idx == missing_idx {
            continue;
        }
        if let Some(buf) = &shards[idx] {
            xor_into(&mut recovered, buf);
            reads += 1;
        }
    }

    Ok((recovered, reads))
}

/// Decode and/or heal an `LRC(k, l, g)` shard set, preferring cheap local XOR reconstruction
/// before falling back to global `GF(2^8)` Reed-Solomon recovery.
pub fn decode_lrc(
    profile: LrcProfile,
    mut shards: Vec<Option<Vec<u8>>>,
    original_size: usize,
) -> Result<LrcDecodeOutcome> {
    profile.validate()?;
    let k = profile.data_shards;
    let l = profile.local_groups;
    let g = profile.global_parity;
    let total = profile.total_shards();

    if shards.len() != total {
        return Err(S3FlyError::Erasure(format!(
            "expected {total} LRC shards, got {}",
            shards.len()
        )));
    }

    let mut used_local = false;
    let mut repaired_indices = Vec::new();
    let mut source_reads = 0usize;

    // Fast path: all `k` systematic data shards already present
    if shards[..k].iter().all(|s| s.is_some()) {
        let data = assemble_data(&shards[..k], original_size);
        return Ok(LrcDecodeOutcome {
            data,
            used_local_repair: false,
            used_global_repair: false,
            source_shards_read: k,
            repaired_indices,
        });
    }

    // Pass 1: Local XOR repair for every local group with exactly 1 missing data shard
    // and an intact local parity shard!
    for group_idx in 0..l {
        let members = profile.local_group_members(group_idx);
        let lp_idx = profile.local_parity_index(group_idx);
        let missing_in_group: Vec<usize> = members
            .iter()
            .copied()
            .filter(|&i| shards[i].is_none())
            .collect();
        if missing_in_group.len() == 1 && shards[lp_idx].is_some() {
            let m_idx = missing_in_group[0];
            let (recovered, reads) = repair_single_shard_local(profile, m_idx, &shards)?;
            shards[m_idx] = Some(recovered);
            repaired_indices.push(m_idx);
            used_local = true;
            source_reads += reads;
        }
    }

    // If Pass 1 restored all data shards, we're done without touching global RS parities!
    if shards[..k].iter().all(|s| s.is_some()) {
        // Count surviving original data shards we also read to assemble output
        let surviving_orig = k.saturating_sub(repaired_indices.len());
        let total_reads = source_reads.max(surviving_orig);
        let data = assemble_data(&shards[..k], original_size);
        return Ok(LrcDecodeOutcome {
            data,
            used_local_repair: used_local,
            used_global_repair: false,
            source_shards_read: total_reads,
            repaired_indices,
        });
    }

    // Pass 2: Global GF(2^8) Reed-Solomon recovery across [0..k] + [k+l .. k+l+g]
    let rs = ReedSolomon::new(k, g)
        .map_err(|e| S3FlyError::Erasure(format!("LRC global RS init failed: {e}")))?;

    let mut rs_slots: Vec<Option<Vec<u8>>> = Vec::with_capacity(k + g);
    for slot in shards.iter().take(k) {
        rs_slots.push(slot.clone());
    }
    for slot in shards.iter().skip(k + l).take(g) {
        rs_slots.push(slot.clone());
    }

    let available_for_rs = rs_slots.iter().filter(|s| s.is_some()).count();
    if available_for_rs < k {
        return Err(S3FlyError::QuorumUnavailable(format!(
            "LRC needs {k} surviving shards for global recovery, only {available_for_rs} available"
        )));
    }

    let missing_data_before_rs: Vec<usize> = (0..k).filter(|&i| rs_slots[i].is_none()).collect();
    rs.reconstruct(&mut rs_slots)
        .map_err(|e| S3FlyError::Erasure(format!("LRC global RS reconstruct failed: {e}")))?;

    for idx in missing_data_before_rs {
        shards[idx] = rs_slots[idx].clone();
        repaired_indices.push(idx);
    }
    source_reads += k;

    let data = assemble_data(&shards[..k], original_size);
    Ok(LrcDecodeOutcome {
        data,
        used_local_repair: used_local,
        used_global_repair: true,
        source_shards_read: source_reads,
        repaired_indices,
    })
}

/// Heal ALL missing shards (data, local parity, and global parity) for an `LRC(k, l, g)` stripe,
/// returning the complete vector of `k + l + g` shards plus the exact number of source shards read.
pub fn heal_lrc_shards(
    profile: LrcProfile,
    shards: Vec<Option<Vec<u8>>>,
    original_size: usize,
) -> Result<(Vec<Vec<u8>>, usize, bool)> {
    profile.validate()?;
    let missing: Vec<usize> = shards
        .iter()
        .enumerate()
        .filter_map(|(i, s)| if s.is_none() { Some(i) } else { None })
        .collect();

    // Super-fast path: single missing data or local parity shard -> pure local XOR repair!
    if missing.len() == 1 && missing[0] < profile.global_parity_start() {
        let m_idx = missing[0];
        if let Ok((repaired, reads)) = repair_single_shard_local(profile, m_idx, &shards) {
            let mut full = Vec::with_capacity(profile.total_shards());
            for (i, slot) in shards.into_iter().enumerate() {
                if i == m_idx {
                    full.push(repaired.clone());
                } else {
                    full.push(slot.unwrap());
                }
            }
            return Ok((full, reads, true));
        }
    }

    // General path: decode data (using local + global as needed), then re-encode cleanly
    let outcome = decode_lrc(profile, shards, original_size)?;
    let reencoded = encode_lrc(profile, &outcome.data)?;
    Ok((
        reencoded.shards,
        outcome.source_shards_read,
        outcome.used_local_repair && !outcome.used_global_repair,
    ))
}

fn xor_into(dst: &mut [u8], src: &[u8]) {
    for (d, s) in dst.iter_mut().zip(src.iter()) {
        *d ^= *s;
    }
}

fn assemble_data(data_shards: &[Option<Vec<u8>>], original_size: usize) -> Vec<u8> {
    let mut out = Vec::with_capacity(original_size);
    for slot in data_shards {
        if let Some(buf) = slot {
            out.extend_from_slice(buf);
        }
    }
    out.truncate(original_size);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lrc_6_2_2_single_shard_repair_reads_only_3_shards() {
        let profile = LrcProfile::balanced(); // LRC(6, 2, 2)
        assert_eq!(profile.total_shards(), 10);
        assert!((profile.repair_savings_percent() - 50.0).abs() < 1e-6);

        let payload: Vec<u8> = (0..131_077).map(|i| ((i * 73 + 19) % 251) as u8).collect();
        let encoded = encode_lrc(profile, &payload).unwrap();
        assert_eq!(encoded.shards.len(), 10);

        // Erase data shard #1 (belongs to local group 0: [0, 1, 2], local parity at idx 6)
        let mut damaged: Vec<Option<Vec<u8>>> = encoded.shards.iter().cloned().map(Some).collect();
        damaged[1] = None;

        let (repaired, reads) = repair_single_shard_local(profile, 1, &damaged).unwrap();
        assert_eq!(reads, 3, "LRC(6,2,2) must read only 3 shards (50% savings vs RS(6,4))");
        assert_eq!(repaired, encoded.shards[1]);

        let (healed_all, heal_reads, was_local_only) =
            heal_lrc_shards(profile, damaged, payload.len()).unwrap();
        assert!(was_local_only);
        assert_eq!(heal_reads, 3);
        assert_eq!(healed_all, encoded.shards);
    }

    #[test]
    fn lrc_6_2_2_survives_three_and_four_simultaneous_losses() {
        let profile = LrcProfile::balanced();
        let payload = b"S3-Hive Azure-style Local Reconstruction Codes cut residential repair traffic in half!".repeat(400);
        let encoded = encode_lrc(profile, &payload).unwrap();

        // Lose 3 data shards across both local groups (1 in group 0, 2 in group 1) ->
        // group 0 repairs locally, leaving 2 missing in group 1 which global RS(6,2) recovers!
        let mut damaged: Vec<Option<Vec<u8>>> = encoded.shards.iter().cloned().map(Some).collect();
        damaged[0] = None; // group 0
        damaged[3] = None; // group 1
        damaged[5] = None; // group 1
        let outcome = decode_lrc(profile, damaged, payload.len()).unwrap();
        assert!(outcome.used_local_repair);
        assert!(outcome.used_global_repair);
        assert_eq!(outcome.data, payload);

        // Lose 4 shards: 1 data in group 0 + 1 data in group 1 + both global parities -> pure local!
        let mut damaged4: Vec<Option<Vec<u8>>> = encoded.shards.iter().cloned().map(Some).collect();
        damaged4[2] = None;
        damaged4[4] = None;
        damaged4[8] = None;
        damaged4[9] = None;
        let outcome4 = decode_lrc(profile, damaged4, payload.len()).unwrap();
        assert!(outcome4.used_local_repair);
        assert!(!outcome4.used_global_repair);
        assert_eq!(outcome4.data, payload);
    }

    #[test]
    fn can_decode_lrc_rejects_linearly_dependent_subsets() {
        let profile = LrcProfile::balanced(); // LRC(6, 2, 2): G0=[0,1,2]->L0=6, G1=[3,4,5]->L1=7, Global=[8,9]

        // 6 shards present, BUT L0 (idx 6) is linearly dependent on [0,1,2] while idx 5 is missing!
        let mut redundant = vec![false; 10];
        for idx in [0, 1, 2, 3, 4, 6] {
            redundant[idx] = true;
        }
        assert!(
            !can_decode_lrc(profile, &redundant),
            "6 shards with redundant L0 cannot recover missing shard 5 in group 1"
        );

        // Replacing L0 (6) with L1 (7) makes the 6-shard subset decodable via local XOR in group 1!
        redundant[6] = false;
        redundant[7] = true;
        assert!(can_decode_lrc(profile, &redundant));

        // 3 missing data shards across both groups (1 in G0, 2 in G1) + L0 + G0 + G1 -> decodable!
        let mut mixed = vec![true; 10];
        mixed[0] = false;
        mixed[3] = false;
        mixed[5] = false;
        mixed[7] = false;
        assert!(can_decode_lrc(profile, &mixed));

        // Losing all 3 data shards in G0 plus both global parities is NOT decodable even with L0/L1.
        let mut unrecoverable = vec![true; 10];
        unrecoverable[0] = false;
        unrecoverable[1] = false;
        unrecoverable[2] = false;
        unrecoverable[8] = false;
        unrecoverable[9] = false;
        assert!(!can_decode_lrc(profile, &unrecoverable));
    }

    #[test]
    fn local_repair_group_peers_returns_exact_group_size_siblings() {
        let profile = LrcProfile::balanced(); // LRC(6, 2, 2)
        assert_eq!(local_repair_group_peers(profile, 1), Some(vec![0, 2, 6]));
        assert_eq!(local_repair_group_peers(profile, 4), Some(vec![3, 5, 7]));
        assert_eq!(local_repair_group_peers(profile, 6), Some(vec![0, 1, 2]));
        assert_eq!(local_repair_group_peers(profile, 7), Some(vec![3, 4, 5]));
        assert_eq!(local_repair_group_peers(profile, 8), None);
        assert_eq!(local_repair_group_peers(profile, 9), None);
    }
}
