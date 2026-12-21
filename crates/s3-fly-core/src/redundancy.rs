//! Intelligent Hybrid Redundancy & Automatic Object Lifecycle Transitions.
//!
//! Rather than forcing every 4 KB config file and every 4 GB 4K video through the exact same
//! Reed-Solomon profile, S3-Hive classifies each object and picks the optimal redundancy strategy:
//!
//! | Object Class        | Preferred Strategy                  | Rationale                                     |
//! |---------------------|-------------------------------------|-----------------------------------------------|
//! | `SmallHot`          | `Replication(3)`                    | Zero RS encode/decode latency on tiny reads   |
//! | `MutableActive`     | `Replication(3)` -> `LRC` on stable | Fast overwrites initially, efficient at rest  |
//! | `LargeVideo`        | `LRC(6, 2, 2)` / `StripedRS(6, 4)`  | 1.67x overhead + O(1) seek + 50% repair save  |
//! | `ArchivedMedia`     | `LRC(12, 2, 2)` or `RS(8, 4)`       | Highest storage efficiency for cold archives  |
//! | `CriticalDocument`  | `RS(6, 4)` + Cloud Witness required | Maximum survival margin + offsite resilience  |
//! | `Temporary`         | `Replication(2)` or `RS(2, 1)`      | Minimal disk & network overhead               |

use crate::lrc::LrcProfile;
use crate::types::{ErasureProfile, StorageVisibility};
use serde::{Deserialize, Serialize};

/// Semantic workload class driving hybrid redundancy selection.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ObjectClass {
    SmallHot,
    MutableActive,
    LargeVideo,
    #[default]
    Standard,
    ArchivedMedia,
    CriticalDocument,
    Temporary,
}

impl ObjectClass {
    pub fn label(&self) -> &'static str {
        match self {
            Self::SmallHot => "Small & Hot",
            Self::MutableActive => "Frequently Modified",
            Self::LargeVideo => "Large Video",
            Self::Standard => "Standard Object",
            Self::ArchivedMedia => "Archived Photos / Cold",
            Self::CriticalDocument => "Critical Document",
            Self::Temporary => "Temporary / Scratch",
        }
    }
}

/// Per-object redundancy strategy (can evolve over an object's lifetime without user action).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "mode", rename_all = "snake_case")]
pub enum RedundancyStrategy {
    /// Direct full-copy replication across `factor` failure domains (lowest latency for small/hot).
    Replication { factor: usize },
    /// Standard striped Reed-Solomon `RS(k, m)` over `GF(2^8)`.
    StripedRS { k: usize, m: usize },
    /// Azure-style Local Reconstruction Code `LRC(k, l, g)` for 50% lower repair bandwidth.
    LocalReconstruction { k: usize, l: usize, g: usize },
}

impl Default for RedundancyStrategy {
    fn default() -> Self {
        Self::StripedRS { k: 6, m: 4 }
    }
}

impl RedundancyStrategy {
    pub fn total_shards(&self) -> usize {
        match *self {
            Self::Replication { factor } => factor,
            Self::StripedRS { k, m } => k + m,
            Self::LocalReconstruction { k, l, g } => k + l + g,
        }
    }

    pub fn required_for_read(&self) -> usize {
        match *self {
            Self::Replication { .. } => 1,
            Self::StripedRS { k, .. } => k,
            Self::LocalReconstruction { k, .. } => k,
        }
    }

    pub fn storage_amplification(&self) -> f64 {
        match *self {
            Self::Replication { factor } => factor as f64,
            Self::StripedRS { k, m } => (k + m) as f64 / k.max(1) as f64,
            Self::LocalReconstruction { k, l, g } => (k + l + g) as f64 / k.max(1) as f64,
        }
    }

    /// Number of source shards read to repair 1 missing shard.
    pub fn single_shard_repair_reads(&self) -> f64 {
        match *self {
            Self::Replication { .. } => 1.0,
            Self::StripedRS { k, .. } => k as f64,
            Self::LocalReconstruction { k, l, .. } => k as f64 / l.max(1) as f64,
        }
    }

    pub fn label(&self) -> String {
        match *self {
            Self::Replication { factor } => format!("Rep({factor}x)"),
            Self::StripedRS { k, m } => format!("RS({k},{m})"),
            Self::LocalReconstruction { k, l, g } => format!("LRC({k},{l},{g})"),
        }
    }

    pub fn to_erasure_profile(&self) -> ErasureProfile {
        match *self {
            Self::Replication { factor } => ErasureProfile {
                data_shards: 1,
                parity_shards: factor.saturating_sub(1).max(1),
            },
            Self::StripedRS { k, m } => ErasureProfile {
                data_shards: k,
                parity_shards: m,
            },
            Self::LocalReconstruction { k, l, g } => ErasureProfile {
                data_shards: k,
                parity_shards: l + g,
            },
        }
    }

    pub fn to_lrc_profile(&self) -> Option<LrcProfile> {
        match *self {
            Self::LocalReconstruction { k, l, g } => Some(LrcProfile {
                data_shards: k,
                local_groups: l,
                global_parity: g,
            }),
            _ => None,
        }
    }
}

/// Decision emitted by the hybrid redundancy selector for a single object.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HybridDecision {
    pub object_class: ObjectClass,
    pub strategy: RedundancyStrategy,
    pub require_offsite_witness: bool,
    pub enable_dedup: bool,
    pub enable_compression: bool,
    pub rationale: String,
}

/// Classify an object from its size, content type, key path, visibility, and access telemetry.
pub fn classify_object(
    key: &str,
    content_type: &str,
    size_bytes: u64,
    visibility: StorageVisibility,
    access_count: u64,
    write_count_recent: u32,
    age_days: f64,
) -> ObjectClass {
    let lower_key = key.to_ascii_lowercase();
    let ct = content_type.to_ascii_lowercase();

    // 1. Temporary / scratch paths
    if lower_key.starts_with("tmp/")
        || lower_key.starts_with("temp/")
        || lower_key.contains("/.cache/")
        || lower_key.ends_with(".tmp")
        || lower_key.ends_with(".part")
    {
        return ObjectClass::Temporary;
    }

    // 2. Critical documents (PrivateVault, tax/legal/passport/keys, or PDFs/docs in vaults)
    if visibility == StorageVisibility::PrivateVault
        || lower_key.contains("tax")
        || lower_key.contains("passport")
        || lower_key.contains("medical")
        || lower_key.contains("recovery")
        || lower_key.contains("vault")
        || lower_key.ends_with(".kdbx")
    {
        return ObjectClass::CriticalDocument;
    }

    // 3. Frequently modified files (e.g. active documents, spreadsheets, code, DBs)
    if write_count_recent >= 3 && age_days < 7.0 {
        return ObjectClass::MutableActive;
    }

    // 4. Small & hot objects (<= 256 KiB): replication avoids RS overhead & gives instant reads
    if size_bytes <= 256 * 1024 && (access_count >= 3 || size_bytes <= 64 * 1024) {
        return ObjectClass::SmallHot;
    }

    // 5. Large videos (>= 8 MiB video/* or .mp4/.mov/.mkv)
    if ct.starts_with("video/")
        || lower_key.ends_with(".mp4")
        || lower_key.ends_with(".mov")
        || lower_key.ends_with(".mkv")
    {
        return ObjectClass::LargeVideo;
    }

    // 6. Archived cold photos/backups (older than 30 days & low recent access)
    if age_days >= 30.0 && access_count <= 2 {
        return ObjectClass::ArchivedMedia;
    }

    ObjectClass::Standard
}

/// Select the optimal hybrid redundancy strategy for an object given the available storage peers.
#[allow(clippy::too_many_arguments)]
pub fn select_hybrid_strategy(
    key: &str,
    content_type: &str,
    size_bytes: u64,
    visibility: StorageVisibility,
    eligible_peers: usize,
    access_count: u64,
    write_count_recent: u32,
    age_days: f64,
) -> HybridDecision {
    let class = classify_object(
        key,
        content_type,
        size_bytes,
        visibility,
        access_count,
        write_count_recent,
        age_days,
    );

    if visibility == StorageVisibility::LocalOnly {
        return HybridDecision {
            object_class: class,
            strategy: RedundancyStrategy::Replication { factor: 1 },
            require_offsite_witness: false,
            enable_dedup: size_bytes >= 32 * 1024,
            enable_compression: true,
            rationale: "LocalOnly lane stays pinned to local disk with 1 copy".into(),
        };
    }

    let (strategy, witness, rationale) = match class {
        ObjectClass::Temporary => (
            RedundancyStrategy::Replication {
                factor: eligible_peers.clamp(1, 2),
            },
            false,
            "Temporary object uses minimal 2x replication to conserve disk and bandwidth".into(),
        ),
        ObjectClass::SmallHot => (
            RedundancyStrategy::Replication {
                factor: eligible_peers.clamp(1, 3),
            },
            false,
            "Small/hot file uses 3x replication for sub-millisecond reads without RS decode overhead".into(),
        ),
        ObjectClass::MutableActive => (
            RedundancyStrategy::Replication {
                factor: eligible_peers.clamp(1, 3),
            },
            false,
            "Frequently modified object starts on 3x replication and transitions to LRC once stable".into(),
        ),
        ObjectClass::CriticalDocument => {
            if eligible_peers >= 10 {
                (
                    RedundancyStrategy::StripedRS { k: 6, m: 4 },
                    true,
                    "Critical document gets maximum RS(6,4) survival margin plus offsite Cloud Witness".into(),
                )
            } else if eligible_peers >= 6 {
                (
                    RedundancyStrategy::StripedRS { k: 3, m: 3 },
                    true,
                    "Critical document gets high-parity RS(3,3) plus offsite Cloud Witness".into(),
                )
            } else {
                (
                    RedundancyStrategy::Replication {
                        factor: eligible_peers.clamp(1, 3),
                    },
                    true,
                    "Critical document uses full replication plus offsite Cloud Witness on compact fleet".into(),
                )
            }
        }
        ObjectClass::ArchivedMedia => {
            if eligible_peers >= 16 {
                (
                    RedundancyStrategy::LocalReconstruction { k: 12, l: 2, g: 2 },
                    false,
                    "Cold archive uses high-efficiency LRC(12,2,2) (1.33x overhead, local repair)".into(),
                )
            } else if eligible_peers >= 10 {
                (
                    RedundancyStrategy::LocalReconstruction { k: 6, l: 2, g: 2 },
                    false,
                    "Cold archive uses LRC(6,2,2) (1.67x overhead, 50% lower repair traffic)".into(),
                )
            } else if eligible_peers >= 6 {
                (
                    RedundancyStrategy::StripedRS { k: 4, m: 2 },
                    false,
                    "Cold archive uses compact RS(4,2) (1.5x overhead)".into(),
                )
            } else {
                (
                    RedundancyStrategy::Replication {
                        factor: eligible_peers.clamp(1, 2),
                    },
                    false,
                    "Small fleet archival fallback to replication".into(),
                )
            }
        }
        ObjectClass::LargeVideo | ObjectClass::Standard => {
            if eligible_peers >= 10 {
                (
                    RedundancyStrategy::LocalReconstruction { k: 6, l: 2, g: 2 },
                    false,
                    "Striped LRC(6,2,2) delivers 1.67x overhead, O(1) seek, and 50% lower repair bandwidth".into(),
                )
            } else if eligible_peers >= 8 {
                (
                    RedundancyStrategy::LocalReconstruction { k: 4, l: 2, g: 2 },
                    false,
                    "Striped LRC(4,2,2) delivers local 2-shard repair across mid-sized fleet".into(),
                )
            } else if eligible_peers >= 6 {
                (
                    RedundancyStrategy::StripedRS { k: 4, m: 2 },
                    false,
                    "Striped RS(4,2) balances 1.5x overhead and 2-peer failure tolerance".into(),
                )
            } else {
                (
                    RedundancyStrategy::Replication {
                        factor: eligible_peers.clamp(1, 3),
                    },
                    false,
                    "Compact fleet uses direct replication until >= 6 storage peers join".into(),
                )
            }
        }
    };

    HybridDecision {
        object_class: class,
        strategy,
        require_offsite_witness: witness,
        enable_dedup: size_bytes >= 32 * 1024,
        enable_compression: true,
        rationale,
    }
}

/// Evaluate whether an existing object should automatically transition its redundancy strategy
/// (for example: a `MutableActive` object that has stabilized for >= 7 days transitions from
/// `Replication(3)` (`3.0x` disk) down to `LRC(6,2,2)` (`1.67x` disk), freeing 44% disk space!).
pub fn evaluate_lifecycle_transition(
    current: RedundancyStrategy,
    size_bytes: u64,
    age_days: f64,
    access_count: u64,
    eligible_peers: usize,
) -> Option<(RedundancyStrategy, &'static str)> {
    match current {
        RedundancyStrategy::Replication { factor }
            if factor >= 3 && size_bytes > 256 * 1024 && age_days >= 7.0 && eligible_peers >= 10 =>
        {
            Some((
                RedundancyStrategy::LocalReconstruction { k: 6, l: 2, g: 2 },
                "stabilized mutable object compacted from 3x replication to LRC(6,2,2) (44% space saved)",
            ))
        }
        RedundancyStrategy::LocalReconstruction { k: 6, l: 2, g: 2 }
            if age_days >= 60.0 && access_count <= 2 && eligible_peers >= 16 =>
        {
            Some((
                RedundancyStrategy::LocalReconstruction { k: 12, l: 2, g: 2 },
                "cold archive compacted from LRC(6,2,2) to LRC(12,2,2) (1.33x overhead)",
            ))
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hybrid_policy_matches_object_workloads_and_transitions_on_stabilization() {
        let small = select_hybrid_strategy(
            "notes/todo.md",
            "text/markdown",
            8_192,
            StorageVisibility::Common,
            10,
            5,
            1,
            1.0,
        );
        assert_eq!(small.object_class, ObjectClass::SmallHot);
        assert!(matches!(small.strategy, RedundancyStrategy::Replication { factor: 3 }));

        let video = select_hybrid_strategy(
            "trips/iceland-4k.mp4",
            "video/mp4",
            250 * 1024 * 1024,
            StorageVisibility::Common,
            10,
            1,
            0,
            2.0,
        );
        assert_eq!(video.object_class, ObjectClass::LargeVideo);
        assert_eq!(
            video.strategy,
            RedundancyStrategy::LocalReconstruction { k: 6, l: 2, g: 2 }
        );

        let critical = select_hybrid_strategy(
            "2026-tax-return.pdf",
            "application/pdf",
            2 * 1024 * 1024,
            StorageVisibility::PrivateVault,
            10,
            1,
            0,
            1.0,
        );
        assert_eq!(critical.object_class, ObjectClass::CriticalDocument);
        assert!(critical.require_offsite_witness);

        let transition = evaluate_lifecycle_transition(
            RedundancyStrategy::Replication { factor: 3 },
            4 * 1024 * 1024,
            10.0,
            2,
            10,
        );
        assert_eq!(
            transition.map(|(s, _)| s),
            Some(RedundancyStrategy::LocalReconstruction { k: 6, l: 2, g: 2 })
        );
    }
}
