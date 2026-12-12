import S3HiveFormal.HlcCrdt

/-!
# Causally Stable Garbage Collection & WORM Snapshot Safety Proofs

Formalizes and proves the zero-data-loss invariants of:
- `ImmutableSnapshot` & `SnapshotStore::delete_snapshot` in `crates/s3-fly-storage/src/v3_store.rs`
- `CausalGcTracker::{causal_stable_hlc, filter_causally_safe_orphans}` in `crates/s3-fly-storage/src/v3_store.rs`

Key proven theorems:
1. `worm_refuses_delete_before_expiry`: WORM snapshots cannot be deleted while `now < lockedUntil`.
2. `worm_pinned_shard_never_reclaimed`: Any shard pinned by an active snapshot is never GC-reclaimed.
3. `offline_peer_protects_unseen_orphan`: If ANY peer within the dormancy grace window has not yet
   synced past `orphanHlc`, the orphaned shard is strictly protected from garbage collection.
4. `reclaimable_once_all_peers_advance`: Once a shard is neither live nor WORM-pinned and all
   in-grace peers have synced to `≥ orphanHlc`, the shard becomes reclaimable (no storage leak).
-/

namespace S3HiveFormal

-- =============================================================================
-- 1. WORM Immutable Recovery Snapshots
-- =============================================================================

structure WormSnapshot where
  snapshotId : Nat
  lockedUntil : Nat
  pinnedShards : List Nat
  deriving DecidableEq, Repr

def WormSnapshot.isLocked (s : WormSnapshot) (now : Nat) : Bool :=
  decide (now < s.lockedUntil)

/-- Models `SnapshotStore::delete_snapshot` (`v3_store.rs:222-237`). -/
def deleteSnapshot (store : List WormSnapshot) (snapId now : Nat) :
    Except String (List WormSnapshot) :=
  match store.find? (fun s => s.snapshotId == snapId) with
  | none => Except.error "snapshot not found"
  | some snap =>
    if snap.isLocked now then
      Except.error "immutable snapshot is WORM-locked"
    else
      Except.ok (store.filter (fun s => s.snapshotId != snapId))

/-- Helper: if a snapshot with unique `snapshotId` is in `store`, `find?` finds it. -/
theorem find?_of_unique_id :
    ∀ (store : List WormSnapshot) (s : WormSnapshot),
      s ∈ store →
      (∀ t ∈ store, t.snapshotId = s.snapshotId → t = s) →
      store.find? (fun x => x.snapshotId == s.snapshotId) = some s
  | [], _, hMem, _ => by cases hMem
  | x :: xs, s, hMem, hUniq => by
    simp only [List.find?]
    by_cases hx : (x.snapshotId == s.snapshotId) = true
    · have hid : x.snapshotId = s.snapshotId := eq_of_beq hx
      have heq : x = s := hUniq x (List.Mem.head xs) hid
      subst heq
      simp [hx]
    · simp only [Bool.not_eq_true] at hx
      simp only [hx]
      have hMemXs : s ∈ xs := by
        rcases List.mem_cons.mp hMem with rfl | hIn
        · simp at hx
        · exact hIn
      exact find?_of_unique_id xs s hMemXs (fun t ht htid => hUniq t (List.Mem.tail x ht) htid)

/-- **WORM Ransomware Resistance Theorem**:
    While `now < snap.lockedUntil`, `deleteSnapshot` strictly returns `Except.error`. -/
theorem worm_refuses_delete_before_expiry
    (store : List WormSnapshot) (snap : WormSnapshot) (now : Nat)
    (hMem : snap ∈ store)
    (hUniq : ∀ t ∈ store, t.snapshotId = snap.snapshotId → t = snap)
    (hLocked : now < snap.lockedUntil) :
    ∃ msg, deleteSnapshot store snap.snapshotId now = Except.error msg := by
  unfold deleteSnapshot
  rw [find?_of_unique_id store snap hMem hUniq]
  have hLockTrue : snap.isLocked now = true := by
    unfold WormSnapshot.isLocked
    exact decide_eq_true hLocked
  simp [hLockTrue]

-- =============================================================================
-- 2. Causally Stable HLC Watermark & Safe Orphan GC
-- =============================================================================

structure PeerWatermark where
  peerId : Nat
  lastSyncedHlc : Hlc
  lastSeen : Nat
  deriving DecidableEq, Repr

def hlcMin (a b : Hlc) : Hlc :=
  if Hlc.le a b then a else b

theorem hlcMin_le_left (a b : Hlc) : Hlc.le (hlcMin a b) a := by
  unfold hlcMin
  split
  · exact Hlc.le_refl a
  · rename_i h
    rcases Hlc.le_total a b with hab | hba
    · exact False.elim (h hab)
    · exact hba

theorem hlcMin_le_right (a b : Hlc) : Hlc.le (hlcMin a b) b := by
  unfold hlcMin
  split
  · assumption
  · exact Hlc.le_refl b

theorem le_hlcMin {t a b : Hlc} (ha : Hlc.le t a) (hb : Hlc.le t b) : Hlc.le t (hlcMin a b) := by
  unfold hlcMin
  split
  · exact ha
  · exact hb

/-- Minimum HLC over a list (models `.min()` in `CausalGcTracker::causal_stable_hlc`). -/
def minHlc : List Hlc → Option Hlc
  | [] => none
  | x :: xs =>
    match minHlc xs with
    | none => some x
    | some m => some (hlcMin x m)

theorem minHlc_isSome_of_mem : ∀ (xs : List Hlc) (x : Hlc), x ∈ xs → ∃ m, minHlc xs = some m
  | [], _, h => by cases h
  | a :: as, _, _ => by
    unfold minHlc
    cases h : minHlc as with
    | none => exact ⟨a, rfl⟩
    | some m => exact ⟨hlcMin a m, rfl⟩

theorem minHlc_le_of_mem :
    ∀ (xs : List Hlc) (m x : Hlc), minHlc xs = some m → x ∈ xs → Hlc.le m x
  | [], _, _, h, _ => by cases h
  | a :: as, m, x, hMin, hMem => by
    unfold minHlc at hMin
    cases hRest : minHlc as with
    | none =>
      rw [hRest] at hMin
      injection hMin with hEq
      subst hEq
      rcases List.mem_cons.mp hMem with rfl | hInAs
      · exact Hlc.le_refl _
      · rcases minHlc_isSome_of_mem as x hInAs with ⟨m', hm'⟩
        rw [hRest] at hm'
        cases hm'
    | some mRest =>
      rw [hRest] at hMin
      injection hMin with hEq
      subst hEq
      rcases List.mem_cons.mp hMem with rfl | hInAs
      · exact hlcMin_le_left _ mRest
      · exact Hlc.le_trans (hlcMin_le_right a mRest) (minHlc_le_of_mem as mRest x hRest hInAs)

theorem le_minHlc_of_forall :
    ∀ (xs : List Hlc) (m t : Hlc), minHlc xs = some m → (∀ x ∈ xs, Hlc.le t x) → Hlc.le t m
  | [], _, _, h, _ => by cases h
  | a :: as, m, t, hMin, hAll => by
    unfold minHlc at hMin
    cases hRest : minHlc as with
    | none =>
      rw [hRest] at hMin
      injection hMin with hEq
      subst hEq
      exact hAll a (List.Mem.head as)
    | some mRest =>
      rw [hRest] at hMin
      injection hMin with hEq
      subst hEq
      have ha : Hlc.le t a := hAll a (List.Mem.head as)
      have hRestLe : Hlc.le t mRest :=
        le_minHlc_of_forall as mRest t hRest (fun x hx => hAll x (List.Mem.tail a hx))
      exact le_hlcMin ha hRestLe

/-- Peers observed within `max_dormancy_grace_secs` (`lastSeen ≥ cutoff`). -/
def activePeers (peers : List PeerWatermark) (cutoff : Nat) : List PeerWatermark :=
  peers.filter (fun p => decide (cutoff ≤ p.lastSeen))

/-- Global causally stable HLC watermark (`v3_store.rs:294-302`). -/
def causalStableHlc (peers : List PeerWatermark) (cutoff : Nat) : Option Hlc :=
  minHlc ((activePeers peers cutoff).map PeerWatermark.lastSyncedHlc)

/-- Exact shard protection predicate matching `CausalGcTracker::filter_causally_safe_orphans`
    combined with `SnapshotStore::all_pinned_shard_hashes`. -/
def isProtected
    (liveShards : List Nat)
    (snapshots : List WormSnapshot)
    (peers : List PeerWatermark)
    (cutoff : Nat)
    (orphanHlc : Hlc)
    (shard : Nat) : Prop :=
  shard ∈ liveShards ∨
  (∃ s ∈ snapshots, shard ∈ s.pinnedShards) ∨
  (∃ stable, causalStableHlc peers cutoff = some stable ∧ Hlc.lt stable orphanHlc)

/-- **WORM Pinning Safety**: No shard referenced by any active WORM snapshot is ever reclaimed. -/
theorem worm_pinned_shard_never_reclaimed
    (liveShards : List Nat) (snapshots : List WormSnapshot)
    (peers : List PeerWatermark) (cutoff : Nat) (orphanHlc : Hlc)
    (s : WormSnapshot) (shard : Nat)
    (hSnap : s ∈ snapshots) (hPin : shard ∈ s.pinnedShards) :
    isProtected liveShards snapshots peers cutoff orphanHlc shard :=
  Or.inr (Or.inl ⟨s, hSnap, hPin⟩)

/-- **Causal GC Safety Theorem**:
    If there exists ANY peer `p` within the dormancy grace window (`cutoff ≤ p.lastSeen`)
    whose synchronized watermark `p.lastSyncedHlc` has not yet reached `orphanHlc`,
    then `causalStableHlc ≤ p.lastSyncedHlc < orphanHlc` and the orphaned shard is
    strictly protected from deletion. -/
theorem offline_peer_protects_unseen_orphan
    (liveShards : List Nat) (snapshots : List WormSnapshot)
    (peers : List PeerWatermark) (cutoff : Nat) (orphanHlc : Hlc) (shard : Nat)
    (p : PeerWatermark)
    (hPeer : p ∈ peers)
    (hInGrace : cutoff ≤ p.lastSeen)
    (hBehind : Hlc.lt p.lastSyncedHlc orphanHlc) :
    isProtected liveShards snapshots peers cutoff orphanHlc shard := by
  have hActive : p ∈ activePeers peers cutoff := by
    unfold activePeers
    exact List.mem_filter.mpr ⟨hPeer, decide_eq_true hInGrace⟩
  have hInHlcs : p.lastSyncedHlc ∈ (activePeers peers cutoff).map PeerWatermark.lastSyncedHlc :=
    List.mem_map.mpr ⟨p, hActive, rfl⟩
  rcases minHlc_isSome_of_mem _ _ hInHlcs with ⟨stable, hStable⟩
  have hStableLe : Hlc.le stable p.lastSyncedHlc :=
    minHlc_le_of_mem _ stable p.lastSyncedHlc hStable hInHlcs
  have hStableLt : Hlc.lt stable orphanHlc :=
    Hlc.lt_of_le_of_lt hStableLe hBehind
  exact Or.inr (Or.inr ⟨stable, hStable, hStableLt⟩)

/-- **Causal GC Liveness Theorem**:
    Once a shard is neither live nor WORM-pinned, and every peer within the dormancy grace
    window has synchronized to at least `orphanHlc`, the shard is NOT protected and can be
    safely reclaimed (preventing permanent storage leaks). -/
theorem reclaimable_once_all_peers_advance
    (liveShards : List Nat) (snapshots : List WormSnapshot)
    (peers : List PeerWatermark) (cutoff : Nat) (orphanHlc : Hlc) (shard : Nat)
    (hNotLive : shard ∉ liveShards)
    (hNotPinned : ∀ s ∈ snapshots, shard ∉ s.pinnedShards)
    (hAllCaughtUp : ∀ p ∈ peers, cutoff ≤ p.lastSeen → Hlc.le orphanHlc p.lastSyncedHlc) :
    ¬ isProtected liveShards snapshots peers cutoff orphanHlc shard := by
  intro hProt
  rcases hProt with hLive | ⟨s, hs, hPin⟩ | ⟨stable, hStable, hLt⟩
  · exact hNotLive hLive
  · exact hNotPinned s hs hPin
  · have hAllInList : ∀ x ∈ (activePeers peers cutoff).map PeerWatermark.lastSyncedHlc,
        Hlc.le orphanHlc x := by
      intro x hx
      rcases List.mem_map.mp hx with ⟨p, hp, rfl⟩
      rcases List.mem_filter.mp hp with ⟨hpMem, hpGrace⟩
      exact hAllCaughtUp p hpMem (of_decide_eq_true hpGrace)
    have hOrphanLeStable : Hlc.le orphanHlc stable :=
      le_minHlc_of_forall _ stable orphanHlc hStable hAllInList
    exact Hlc.not_lt_of_le hOrphanLeStable hLt

end S3HiveFormal
