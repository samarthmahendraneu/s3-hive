/-!
# Hybrid Logical Clock (HLC) & Metadata CRDT Merge Proofs

Formalizes and proves core safety/convergence properties of:
- `HlcTimestamp::{tick, observe}` in `crates/s3-fly-core/src/types.rs`
- `MetadataStore::merge_snapshot` (`causal_order_key` and LWW/tombstone convergence)
  in `crates/s3-fly-storage/src/metadata.rs`

All proofs are standalone Lean 4 Core (zero external dependencies, zero `sorry`).
-/

namespace S3HiveFormal

/-- Hybrid Logical Clock timestamp (`physicalMs`, `logical`, `nodeId`).
    `nodeId` is modeled as a totally ordered `Nat` (isomorphic to unique peer IDs). -/
structure Hlc where
  physicalMs : Nat
  logical : Nat
  nodeId : Nat
  deriving DecidableEq, Repr

namespace Hlc

/-- Strict ordering on the `(physicalMs, logical)` component (independent of tie-breaking `nodeId`). -/
def physLogLt (a b : Hlc) : Prop :=
  a.physicalMs < b.physicalMs ∨
  (a.physicalMs = b.physicalMs ∧ a.logical < b.logical)

/-- Total strict lexicographic order on `Hlc`, matching `#[derive(Ord)]` in Rust. -/
def lt (a b : Hlc) : Prop :=
  a.physicalMs < b.physicalMs ∨
  (a.physicalMs = b.physicalMs ∧ a.logical < b.logical) ∨
  (a.physicalMs = b.physicalMs ∧ a.logical = b.logical ∧ a.nodeId < b.nodeId)

/-- Non-strict lexicographic order on `Hlc`. -/
def le (a b : Hlc) : Prop :=
  lt a b ∨ a = b

instance (a b : Hlc) : Decidable (physLogLt a b) := by
  unfold physLogLt; infer_instance

instance (a b : Hlc) : Decidable (lt a b) := by
  unfold lt; infer_instance

instance (a b : Hlc) : Decidable (le a b) := by
  unfold le; infer_instance

theorem physLogLt_implies_lt {a b : Hlc} (h : physLogLt a b) : lt a b := by
  unfold physLogLt at h
  unfold lt
  rcases h with h | h
  · exact Or.inl h
  · exact Or.inr (Or.inl h)

theorem lt_irrefl (a : Hlc) : ¬ lt a a := by
  unfold lt; omega

theorem lt_trans {a b c : Hlc} (hab : lt a b) (hbc : lt b c) : lt a c := by
  unfold lt at *; omega

theorem lt_asymm {a b : Hlc} (hab : lt a b) : ¬ lt b a := by
  unfold lt at *; omega

theorem le_refl (a : Hlc) : le a a :=
  Or.inr rfl

theorem le_trans {a b c : Hlc} (hab : le a b) (hbc : le b c) : le a c := by
  rcases hab with hab | rfl
  · rcases hbc with hbc | rfl
    · exact Or.inl (lt_trans hab hbc)
    · exact Or.inl hab
  · exact hbc

theorem le_antisymm {a b : Hlc} (hab : le a b) (hba : le b a) : a = b := by
  rcases hab with hab | rfl
  · rcases hba with hba | rfl
    · exact False.elim (lt_asymm hab hba)
    · rfl
  · rfl

theorem le_total (a b : Hlc) : le a b ∨ le b a := by
  cases a; cases b
  unfold le lt
  simp only [Hlc.mk.injEq]
  omega

theorem lt_of_le_of_lt {a b c : Hlc} (hab : le a b) (hbc : lt b c) : lt a c := by
  rcases hab with hab | rfl
  · exact lt_trans hab hbc
  · exact hbc

theorem lt_of_lt_of_le {a b c : Hlc} (hab : lt a b) (hbc : le b c) : lt a c := by
  rcases hbc with hbc | rfl
  · exact lt_trans hab hbc
  · exact hab

theorem not_lt_of_le {a b : Hlc} (h : le a b) : ¬ lt b a := by
  rcases h with h | rfl
  · exact lt_asymm h
  · exact lt_irrefl a

/-- Advance local HLC on a write/mutation event (mirrors `HlcTimestamp::tick`). -/
def tick (prev : Hlc) (nowMs nodeId : Nat) : Hlc :=
  if nowMs > prev.physicalMs then
    { physicalMs := nowMs, logical := 0, nodeId := nodeId }
  else
    { physicalMs := prev.physicalMs, logical := prev.logical + 1, nodeId := nodeId }

/-- Merge a remote peer's HLC into the local clock on gossip receive
    (mirrors `HlcTimestamp::observe`). -/
def observe (localClk remoteClk : Hlc) (nowMs nodeId : Nat) : Hlc :=
  let maxPhys := max (max nowMs localClk.physicalMs) remoteClk.physicalMs
  let logical :=
    if maxPhys = localClk.physicalMs ∧ maxPhys = remoteClk.physicalMs then
      max localClk.logical remoteClk.logical + 1
    else if maxPhys = localClk.physicalMs then
      localClk.logical + 1
    else if maxPhys = remoteClk.physicalMs then
      remoteClk.logical + 1
    else
      0
  { physicalMs := maxPhys, logical := logical, nodeId := nodeId }

/-- `tick` strictly advances `(physicalMs, logical)` even when wall clock `nowMs` jumps backwards. -/
theorem tick_advances_physLog (prev : Hlc) (nowMs nodeId : Nat) :
    physLogLt prev (tick prev nowMs nodeId) := by
  unfold tick physLogLt
  split <;> dsimp <;> omega

/-- `tick` strictly advances the full HLC timestamp regardless of wall-clock skew or node ID. -/
theorem tick_gt (prev : Hlc) (nowMs nodeId : Nat) :
    lt prev (tick prev nowMs nodeId) :=
  physLogLt_implies_lt (tick_advances_physLog prev nowMs nodeId)

/-- `observe` strictly advances past `localClk` under arbitrary wall-clock skew. -/
theorem observe_advances_local (localClk remoteClk : Hlc) (nowMs nodeId : Nat) :
    physLogLt localClk (observe localClk remoteClk nowMs nodeId) := by
  unfold observe physLogLt
  dsimp
  split
  · omega
  · split
    · omega
    · split <;> omega

/-- `observe` strictly advances past `remoteClk` under arbitrary wall-clock skew. -/
theorem observe_advances_remote (localClk remoteClk : Hlc) (nowMs nodeId : Nat) :
    physLogLt remoteClk (observe localClk remoteClk nowMs nodeId) := by
  unfold observe physLogLt
  dsimp
  split
  · omega
  · split
    · omega
    · split <;> omega

theorem observe_gt_local (localClk remoteClk : Hlc) (nowMs nodeId : Nat) :
    lt localClk (observe localClk remoteClk nowMs nodeId) :=
  physLogLt_implies_lt (observe_advances_local localClk remoteClk nowMs nodeId)

theorem observe_gt_remote (localClk remoteClk : Hlc) (nowMs nodeId : Nat) :
    lt remoteClk (observe localClk remoteClk nowMs nodeId) :=
  physLogLt_implies_lt (observe_advances_remote localClk remoteClk nowMs nodeId)

/-- The physical component of `observe` is symmetric in `localClk` and `remoteClk`. -/
theorem observe_symm_phys (a b : Hlc) (nowMs nodeId : Nat) :
    (observe a b nowMs nodeId).physicalMs = (observe b a nowMs nodeId).physicalMs := by
  unfold observe; dsimp; omega

/-- The logical component of `observe` is symmetric in `localClk` and `remoteClk`. -/
theorem observe_symm_logical (a b : Hlc) (nowMs nodeId : Nat) :
    (observe a b nowMs nodeId).logical = (observe b a nowMs nodeId).logical := by
  unfold observe; dsimp only
  split <;> (try split) <;> (try split) <;> (try split) <;> (try split) <;> (try split) <;> omega

end Hlc

-- =============================================================================
-- Metadata CRDT Version Record & Join-Semilattice Merge
-- =============================================================================

/-- Abstract object metadata revision record matching `causal_order_key` in
    `crates/s3-fly-storage/src/metadata.rs`:
    `(hlc.physical_ms, hlc.logical, created_at_ms, hlc.node_id, revision_id)`. -/
structure VersionRecord where
  hlc : Hlc
  createdAtMs : Nat
  revisionId : Nat
  isDeleteMarker : Bool
  payloadHash : Nat
  deriving DecidableEq, Repr

namespace VersionRecord

/-- Exact 5-tuple strict causal key order from `MetadataStore::merge_snapshot`. -/
def causalKeyLt (a b : VersionRecord) : Prop :=
  a.hlc.physicalMs < b.hlc.physicalMs ∨
  (a.hlc.physicalMs = b.hlc.physicalMs ∧ a.hlc.logical < b.hlc.logical) ∨
  (a.hlc.physicalMs = b.hlc.physicalMs ∧ a.hlc.logical = b.hlc.logical ∧
    a.createdAtMs < b.createdAtMs) ∨
  (a.hlc.physicalMs = b.hlc.physicalMs ∧ a.hlc.logical = b.hlc.logical ∧
    a.createdAtMs = b.createdAtMs ∧ a.hlc.nodeId < b.hlc.nodeId) ∨
  (a.hlc.physicalMs = b.hlc.physicalMs ∧ a.hlc.logical = b.hlc.logical ∧
    a.createdAtMs = b.createdAtMs ∧ a.hlc.nodeId = b.hlc.nodeId ∧
    a.revisionId < b.revisionId)

def sameCausalKey (a b : VersionRecord) : Prop :=
  a.hlc.physicalMs = b.hlc.physicalMs ∧
  a.hlc.logical = b.hlc.logical ∧
  a.createdAtMs = b.createdAtMs ∧
  a.hlc.nodeId = b.hlc.nodeId ∧
  a.revisionId = b.revisionId

instance (a b : VersionRecord) : Decidable (causalKeyLt a b) := by
  unfold causalKeyLt; infer_instance

theorem causalKeyLt_irrefl (a : VersionRecord) : ¬ causalKeyLt a a := by
  unfold causalKeyLt; omega

theorem causalKeyLt_asymm {a b : VersionRecord} (h : causalKeyLt a b) : ¬ causalKeyLt b a := by
  unfold causalKeyLt at *
  rcases h with h1 | ⟨h1, h2⟩ | ⟨h1, h2, h3⟩ | ⟨h1, h2, h3, h4⟩ | ⟨h1, h2, h3, h4, h5⟩ <;> omega

theorem causalKeyLt_trans {a b c : VersionRecord}
    (hab : causalKeyLt a b) (hbc : causalKeyLt b c) : causalKeyLt a c := by
  unfold causalKeyLt at *
  rcases hab with h1 | ⟨h1, h2⟩ | ⟨h1, h2, h3⟩ | ⟨h1, h2, h3, h4⟩ | ⟨h1, h2, h3, h4, h5⟩ <;>
  rcases hbc with g1 | ⟨g1, g2⟩ | ⟨g1, g2, g3⟩ | ⟨g1, g2, g3, g4⟩ | ⟨g1, g2, g3, g4, g5⟩ <;>
  omega

theorem causalKey_trichotomy (a b : VersionRecord) :
    causalKeyLt a b ∨ sameCausalKey a b ∨ causalKeyLt b a := by
  unfold causalKeyLt sameCausalKey
  rcases Nat.lt_trichotomy a.hlc.physicalMs b.hlc.physicalMs with h | h | h
  · exact Or.inl (Or.inl h)
  · rcases Nat.lt_trichotomy a.hlc.logical b.hlc.logical with h2 | h2 | h2
    · exact Or.inl (Or.inr (Or.inl ⟨h, h2⟩))
    · rcases Nat.lt_trichotomy a.createdAtMs b.createdAtMs with h3 | h3 | h3
      · exact Or.inl (Or.inr (Or.inr (Or.inl ⟨h, h2, h3⟩)))
      · rcases Nat.lt_trichotomy a.hlc.nodeId b.hlc.nodeId with h4 | h4 | h4
        · exact Or.inl (Or.inr (Or.inr (Or.inr (Or.inl ⟨h, h2, h3, h4⟩))))
        · rcases Nat.lt_trichotomy a.revisionId b.revisionId with h5 | h5 | h5
          · exact Or.inl (Or.inr (Or.inr (Or.inr (Or.inr ⟨h, h2, h3, h4, h5⟩))))
          · exact Or.inr (Or.inl ⟨h, h2, h3, h4, h5⟩)
          · exact Or.inr (Or.inr (Or.inr (Or.inr (Or.inr (Or.inr ⟨h.symm, h2.symm, h3.symm, h4.symm, h5⟩)))))
        · exact Or.inr (Or.inr (Or.inr (Or.inr (Or.inr (Or.inl ⟨h.symm, h2.symm, h3.symm, h4⟩)))))
      · exact Or.inr (Or.inr (Or.inr (Or.inr (Or.inl ⟨h.symm, h2.symm, h3⟩))))
    · exact Or.inr (Or.inr (Or.inr (Or.inl ⟨h.symm, h2⟩)))
  · exact Or.inr (Or.inr (Or.inl h))

theorem causalKeyLt_of_same_left {a b c : VersionRecord}
    (hs : sameCausalKey a b) (hbc : causalKeyLt b c) : causalKeyLt a c := by
  rcases hs with ⟨e1, e2, e3, e4, e5⟩
  unfold causalKeyLt at *
  rw [e1, e2, e3, e4, e5]
  exact hbc

theorem causalKeyLt_of_same_right {a b c : VersionRecord}
    (hab : causalKeyLt a b) (hs : sameCausalKey b c) : causalKeyLt a c := by
  rcases hs with ⟨e1, e2, e3, e4, e5⟩
  unfold causalKeyLt at *
  rw [← e1, ← e2, ← e3, ← e4, ← e5]
  exact hab

theorem causalKeyLt_of_physLogLt {a b : VersionRecord} (h : Hlc.physLogLt a.hlc b.hlc) :
    causalKeyLt a b := by
  unfold Hlc.physLogLt at h
  unfold causalKeyLt
  rcases h with h | h
  · exact Or.inl h
  · exact Or.inr (Or.inl h)

/-- CRDT merge for a single S3 version slot (e.g. unversioned `"null"` overwrites and tombstones):
    keeps the causally newer revision (`metadata.rs:1524`). -/
def merge (localRec remoteRec : VersionRecord) : VersionRecord :=
  if causalKeyLt localRec remoteRec then remoteRec else localRec

/-- Idempotence: merging a record with itself is a no-op. -/
theorem merge_idem (a : VersionRecord) : merge a a = a := by
  unfold merge
  simp [causalKeyLt_irrefl]

/-- Commutativity: provided distinct writes carry distinct unique `revisionId`s
    (enforced via UUIDv4 in `metadata.rs:527`), merge order does not matter. -/
theorem merge_comm (a b : VersionRecord) (hUnique : sameCausalKey a b → a = b) :
    merge a b = merge b a := by
  unfold merge
  rcases causalKey_trichotomy a b with hab | heq | hba
  · have hn : ¬ causalKeyLt b a := causalKeyLt_asymm hab
    simp [hab, hn]
  · have hab_eq : a = b := hUnique heq
    subst hab_eq
    simp [causalKeyLt_irrefl]
  · have hn : ¬ causalKeyLt a b := causalKeyLt_asymm hba
    simp [hba, hn]

/-- Associativity: holds unconditionally for any delivery grouping of 3 gossip snapshots. -/
theorem merge_assoc (a b c : VersionRecord) :
    merge (merge a b) c = merge a (merge b c) := by
  unfold merge
  by_cases hab : causalKeyLt a b <;> by_cases hbc : causalKeyLt b c <;> by_cases hac : causalKeyLt a c
  · simp [hab, hbc, hac]
  · exact False.elim (hac (causalKeyLt_trans hab hbc))
  · simp [hab, hbc, hac]
  · simp [hab, hbc, hac]
  · simp [hab, hbc, hac]
  · simp [hab, hbc, hac]
  · -- ¬(a < b), ¬(b < c), yet a < c is impossible under total preorder
    exfalso
    rcases causalKey_trichotomy a b with h1 | h1 | h1
    · exact hab h1
    · rcases causalKey_trichotomy b c with h2 | h2 | h2
      · exact hbc h2
      · exact causalKeyLt_irrefl a (causalKeyLt_of_same_right (causalKeyLt_of_same_right hac ⟨h2.1.symm, h2.2.1.symm, h2.2.2.1.symm, h2.2.2.2.1.symm, h2.2.2.2.2.symm⟩) ⟨h1.1.symm, h1.2.1.symm, h1.2.2.1.symm, h1.2.2.2.1.symm, h1.2.2.2.2.symm⟩)
      · exact causalKeyLt_asymm hac (causalKeyLt_of_same_right h2 ⟨h1.1.symm, h1.2.1.symm, h1.2.2.1.symm, h1.2.2.2.1.symm, h1.2.2.2.2.symm⟩)
    · rcases causalKey_trichotomy b c with h2 | h2 | h2
      · exact hbc h2
      · exact causalKeyLt_asymm hac (causalKeyLt_of_same_left ⟨h2.1.symm, h2.2.1.symm, h2.2.2.1.symm, h2.2.2.2.1.symm, h2.2.2.2.2.symm⟩ h1)
      · exact causalKeyLt_asymm hac (causalKeyLt_trans h2 h1)
  · simp [hab, hbc, hac]

/-- **Anti-Resurrection Theorem (Backwards Clock-Skew Safe)**:
    When a node observes a live record `live`, advances its HLC via `observe` + `tick`
    (matching `metadata.rs:791-815`), and emits a delete marker `del`, merging any stale
    gossip replay of `live` in EITHER order preserves `isDeleteMarker = true` — even if
    the deleting node's physical wall clock jumped backwards! -/
theorem delete_dominates_stale_replay
    (localClk : Hlc) (live del : VersionRecord) (now1 now2 nodeId : Nat)
    (hDelHlc : del.hlc = Hlc.tick (Hlc.observe localClk live.hlc now1 nodeId) now2 nodeId)
    (hDelMark : del.isDeleteMarker = true) :
    (merge del live).isDeleteMarker = true ∧ (merge live del).isDeleteMarker = true := by
  have h1 : Hlc.physLogLt live.hlc (Hlc.observe localClk live.hlc now1 nodeId) :=
    Hlc.observe_advances_remote localClk live.hlc now1 nodeId
  have h2 : Hlc.physLogLt (Hlc.observe localClk live.hlc now1 nodeId) del.hlc := by
    rw [hDelHlc]
    exact Hlc.tick_advances_physLog _ now2 nodeId
  have hPhysLog : Hlc.physLogLt live.hlc del.hlc := by
    unfold Hlc.physLogLt at *; omega
  have hLt : causalKeyLt live del := causalKeyLt_of_physLogLt hPhysLog
  have hNotRev : ¬ causalKeyLt del live := causalKeyLt_asymm hLt
  constructor
  · unfold merge; simp [hNotRev, hDelMark]
  · unfold merge; simp [hLt, hDelMark]

end VersionRecord

end S3HiveFormal
