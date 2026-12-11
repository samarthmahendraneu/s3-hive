# S3-Hive Formal Verification (Lean 4)

Standalone, zero-dependency (no Mathlib) Lean 4 formal proofs covering S3-Hive's core distributed-storage, erasure-coding, and security invariants.

## Verified Modules & Rust Mapping

| Lean Module | Mirrors Rust Source | Proven Theorems |
| --- | --- | --- |
| [`S3HiveFormal/HlcCrdt.lean`](S3HiveFormal/HlcCrdt.lean) | `crates/s3-fly-core/src/types.rs` (`HlcTimestamp`), `crates/s3-fly-storage/src/metadata.rs` (`merge_snapshot`) | `Hlc.le_total` / `le_antisymm` / `le_trans`, `Hlc.tick_gt` (monotonic under backwards clock skew), `Hlc.observe_gt_local` & `observe_gt_remote`, `Hlc.observe_symm_phys` & `observe_symm_logical`, `VersionRecord.merge_{idem,comm,assoc}`, `VersionRecord.delete_dominates_stale_replay` (anti-resurrection) |
| [`S3HiveFormal/CausalGcWorm.lean`](S3HiveFormal/CausalGcWorm.lean) | `crates/s3-fly-storage/src/v3_store.rs` (`SnapshotStore`, `CausalGcTracker`) | `worm_refuses_delete_before_expiry`, `worm_pinned_shard_never_reclaimed`, `offline_peer_protects_unseen_orphan` (causal GC safety), `reclaimable_once_all_peers_advance` (causal GC liveness) |
| [`S3HiveFormal/LrcXor.lean`](S3HiveFormal/LrcXor.lean) | `crates/s3-fly-core/src/lrc.rs` (`LrcProfile`, `repair_single_shard_local`), `GF(2^8)` (`0x11D`) | `lrc_any_group_local_repair` (exact bit-for-bit single-shard recovery reading only `group_size` shards), `lrc_{balanced,compact,archival}_partition_valid`, `lrc_balanced_group_sizes`, `gf256_has_inverse` (all 255 nonzero bytes invertible mod `0x11D`) |
| [`S3HiveFormal/QuorumConsensus.lean`](S3HiveFormal/QuorumConsensus.lean) | `crates/s3-fly-core/src/security.rs` (`QuorumConsensusLog`), `crates/s3-fly-core/src/types.rs` (`ViewerContext`) | `quorums_intersect` (pigeonhole majority overlap), `no_conflicting_commits_same_epoch` (split-brain prevention), `pollinator_cannot_view_{private,local}`, `colony_bee_cannot_view_local`, `cross_tenant_private_vault_isolated`, `unauthorized_bucket_blocked` |

## Running Verification Locally

1. Initialize the Lean 4 toolchain (`elan` is already available via Homebrew `elan-init`):
   ```sh
   elan-init -y --default-toolchain leanprover/lean4:v4.16.0
   export PATH="$HOME/.elan/bin:$PATH"
   ```
2. Build and machine-check all proofs (zero `sorry` permitted):
   ```sh
   cd formal
   lake build
   ```
3. Verify zero `sorry` / `axiom` shortcuts:
   ```sh
   rg -n '\b(sorry|admit|axiom)\b' S3HiveFormal/
   ```
