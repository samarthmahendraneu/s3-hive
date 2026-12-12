/-!
# Monotonic Epoch Quorum Intersection & Zero-Knowledge Viewer Isolation Proofs

Formalizes and proves core security invariants of:
- `QuorumConsensusLog::quorum_size` (`(n / 2) + 1`) in `crates/s3-fly-core/src/security.rs`
- `ViewerContext::can_view_object` in `crates/s3-fly-core/src/types.rs`

Key proven theorems:
1. `quorums_intersect`: Any two majority quorums over `N ≥ 1` Anchor voters share at least one voter.
2. `no_conflicting_commits_same_epoch`: If each honest Anchor voter signs at most one proposal
   per epoch, two distinct proposals can never both reach quorum in the same epoch.
3. `pollinator_never_views_private_or_local`, `cross_tenant_private_vault_isolated`, and
   `unauthorized_bucket_blocked`: Machine-checked access control guarantees for S3-Hive's
   3-lane privacy model (`Common`, `PrivateVault`, `LocalOnly`).
-/

namespace S3HiveFormal

-- =============================================================================
-- 1. Majority Quorum Intersection & Split-Brain Prevention
-- =============================================================================

/-- Exact quorum threshold from `QuorumConsensusLog::quorum_size` (`security.rs:748-751`). -/
def quorumSize (n : Nat) : Nat :=
  (max n 1) / 2 + 1

/-- Helper: a duplicate-free list whose elements all lie in `u` has length `≤ u.length`. -/
theorem nodup_subset_length_le :
    ∀ (a u : List Nat), a.Nodup → (∀ x ∈ a, x ∈ u) → a.length ≤ u.length
  | [], _, _, _ => Nat.zero_le _
  | x :: xs, u, hNodup, hSub => by
    have hPair : (∀ y ∈ xs, x ≠ y) ∧ xs.Nodup := List.pairwise_cons.mp hNodup
    have hxInU : x ∈ u := hSub x (List.Mem.head xs)
    have hXsInErase : ∀ y ∈ xs, y ∈ u.erase x := by
      intro y hy
      have hne : y ≠ x := Ne.symm (hPair.1 y hy)
      have hyInU : y ∈ u := hSub y (List.Mem.tail x hy)
      exact (List.mem_erase_of_ne hne).mpr hyInU
    have ih : xs.length ≤ (u.erase x).length :=
      nodup_subset_length_le xs (u.erase x) hPair.2 hXsInErase
    have hEraseLen : (u.erase x).length = u.length - 1 :=
      List.length_erase_of_mem hxInU
    have hUPos : 0 < u.length := by
      cases u with
      | nil => cases hxInU
      | cons _ _ => simp only [List.length_cons]; omega
    simp only [List.length_cons]
    omega

/-- Helper: appending two disjoint `Nodup` lists yields a `Nodup` list. -/
theorem nodup_append_of_disjoint :
    ∀ (a b : List Nat), a.Nodup → b.Nodup → (∀ x ∈ a, x ∉ b) → (a ++ b).Nodup
  | [], b, _, hb, _ => hb
  | x :: xs, b, ha, hb, hDisj => by
    have hPair : (∀ y ∈ xs, x ≠ y) ∧ xs.Nodup := List.pairwise_cons.mp ha
    have hTail : (xs ++ b).Nodup :=
      nodup_append_of_disjoint xs b hPair.2 hb (fun y hy => hDisj y (List.Mem.tail x hy))
    simp only [List.cons_append]
    apply List.pairwise_cons.mpr
    refine ⟨?_, hTail⟩
    intro y hy
    rcases List.mem_append.mp hy with hInXs | hInB
    · exact hPair.1 y hInXs
    · intro hEq
      subst hEq
      exact hDisj x (List.Mem.head xs) hInB

/-- Pigeonhole sum bound for disjoint voter subsets of `anchors`. -/
theorem disjoint_length_le
    (anchors q1 q2 : List Nat)
    (hNodup1 : q1.Nodup) (hNodup2 : q2.Nodup)
    (hSub1 : ∀ x ∈ q1, x ∈ anchors) (hSub2 : ∀ x ∈ q2, x ∈ anchors)
    (hDisj : ∀ x ∈ q1, x ∉ q2) :
    q1.length + q2.length ≤ anchors.length := by
  have hNodupApp : (q1 ++ q2).Nodup := nodup_append_of_disjoint q1 q2 hNodup1 hNodup2 hDisj
  have hSubApp : ∀ x ∈ q1 ++ q2, x ∈ anchors := by
    intro x hx
    rcases List.mem_append.mp hx with h1 | h2
    · exact hSub1 x h1
    · exact hSub2 x h2
  have hLen := nodup_subset_length_le (q1 ++ q2) anchors hNodupApp hSubApp
  rw [List.length_append] at hLen
  exact hLen

/-- **Quorum Intersection Theorem**:
    Over any non-empty Anchor voter set `anchors`, any two valid majority quorums
    (`|Q| ≥ ⌊N/2⌋ + 1`) MUST share at least one Anchor voter. -/
theorem quorums_intersect
    (anchors q1 q2 : List Nat)
    (hNonEmpty : 1 ≤ anchors.length)
    (hNodup1 : q1.Nodup) (hNodup2 : q2.Nodup)
    (hSub1 : ∀ x ∈ q1, x ∈ anchors) (hSub2 : ∀ x ∈ q2, x ∈ anchors)
    (hQ1 : quorumSize anchors.length ≤ q1.length)
    (hQ2 : quorumSize anchors.length ≤ q2.length) :
    ∃ v, v ∈ q1 ∧ v ∈ q2 := by
  by_cases hInter : ∃ v, v ∈ q1 ∧ v ∈ q2
  · exact hInter
  · exfalso
    have hDisj : ∀ x ∈ q1, x ∉ q2 := fun x hx1 hx2 => hInter ⟨x, hx1, hx2⟩
    have hBound := disjoint_length_le anchors q1 q2 hNodup1 hNodup2 hSub1 hSub2 hDisj
    unfold quorumSize at hQ1 hQ2
    omega

/-- **Split-Brain Prevention Theorem**:
    If every Anchor voter signs at most one proposal per epoch, no two conflicting proposals
    (`prop1 ≠ prop2`) can both commit in the same epoch. -/
theorem no_conflicting_commits_same_epoch
    (anchors q1 q2 : List Nat) (prop1 prop2 : Nat)
    (hNonEmpty : 1 ≤ anchors.length)
    (hNodup1 : q1.Nodup) (hNodup2 : q2.Nodup)
    (hSub1 : ∀ x ∈ q1, x ∈ anchors) (hSub2 : ∀ x ∈ q2, x ∈ anchors)
    (hQ1 : quorumSize anchors.length ≤ q1.length)
    (hQ2 : quorumSize anchors.length ≤ q2.length)
    (hSingleVotePerEpoch : ∀ v, v ∈ q1 → v ∈ q2 → prop1 = prop2) :
    prop1 = prop2 := by
  rcases quorums_intersect anchors q1 q2 hNonEmpty hNodup1 hNodup2 hSub1 hSub2 hQ1 hQ2 with ⟨v, hv1, hv2⟩
  exact hSingleVotePerEpoch v hv1 hv2

-- =============================================================================
-- 2. Zero-Knowledge 3-Lane Privacy Isolation (`ViewerContext::can_view_object`)
-- =============================================================================

inductive HiveRole where
  | queenOwner
  | colonyBee
  | pollinator
  deriving DecidableEq, Repr

inductive StorageVisibility where
  | common
  | privateVault
  | localOnly
  deriving DecidableEq, Repr

structure ViewerContext where
  beeId : Nat
  role : HiveRole
  vaultOwnerId : Option Nat
  allowedBuckets : List Nat
  authorizedBuckets : Option (List Nat)
  deriving DecidableEq, Repr

structure ObjectMeta where
  bucket : Nat
  scope : StorageVisibility
  vaultOwnerId : Option Nat
  uploadedById : Option Nat
  deriving DecidableEq, Repr

/-- Direct formalization of `ViewerContext::can_view_object` (`types.rs:100-128`). -/
def canViewObject (v : ViewerContext) (obj : ObjectMeta) : Bool :=
  let bucketOk :=
    match v.authorizedBuckets with
    | some auth => auth.contains obj.bucket
    | none => true
  if !bucketOk then
    false
  else
    match obj.scope with
    | .common =>
      if v.role == .pollinator then
        v.allowedBuckets.isEmpty || v.allowedBuckets.contains obj.bucket
      else
        true
    | .privateVault =>
      if v.role == .pollinator then
        false
      else
        match v.vaultOwnerId, obj.vaultOwnerId with
        | some viewerVid, some objVid => viewerVid == objVid
        | _, none =>
          match obj.uploadedById with
          | some uid => uid == v.beeId
          | none => false
        | none, some _ => false
    | .localOnly =>
      v.role == .queenOwner

/-- A Pollinator guest can NEVER view `PrivateVault` objects. -/
theorem pollinator_cannot_view_private (v : ViewerContext) (obj : ObjectMeta)
    (hRole : v.role = .pollinator) (hScope : obj.scope = .privateVault) :
    canViewObject v obj = false := by
  unfold canViewObject
  rw [hRole, hScope]
  cases v.authorizedBuckets <;> simp

/-- A Pollinator guest can NEVER view `LocalOnly` objects. -/
theorem pollinator_cannot_view_local (v : ViewerContext) (obj : ObjectMeta)
    (hRole : v.role = .pollinator) (hScope : obj.scope = .localOnly) :
    canViewObject v obj = false := by
  unfold canViewObject
  rw [hRole, hScope]
  cases v.authorizedBuckets <;> simp

/-- A remote `ColonyBee` peer can NEVER view another device's `LocalOnly` objects. -/
theorem colony_bee_cannot_view_local (v : ViewerContext) (obj : ObjectMeta)
    (hRole : v.role = .colonyBee) (hScope : obj.scope = .localOnly) :
    canViewObject v obj = false := by
  unfold canViewObject
  rw [hRole, hScope]
  cases v.authorizedBuckets <;> simp

/-- Cross-tenant Private Vault isolation: no viewer whose `vaultOwnerId` differs from the
    object's `vaultOwnerId` can ever access a `PrivateVault` object. -/
theorem cross_tenant_private_vault_isolated (v : ViewerContext) (obj : ObjectMeta) (oid : Nat)
    (hScope : obj.scope = .privateVault)
    (hObjOwner : obj.vaultOwnerId = some oid)
    (hDiff : v.vaultOwnerId ≠ some oid) :
    canViewObject v obj = false := by
  unfold canViewObject
  rw [hScope, hObjOwner]
  cases hAuth : v.authorizedBuckets <;> cases hRole : v.role <;> cases hVid : v.vaultOwnerId <;> simp_all

/-- Cross-hive isolation: if a viewer's joined hives authorize `auth`, objects in any
    bucket outside `auth` are strictly invisible. -/
theorem unauthorized_bucket_blocked (v : ViewerContext) (obj : ObjectMeta) (auth : List Nat)
    (hAuth : v.authorizedBuckets = some auth)
    (hNotIn : auth.contains obj.bucket = false) :
    canViewObject v obj = false := by
  unfold canViewObject
  rw [hAuth]
  dsimp only
  rw [hNotIn]
  rfl

end S3HiveFormal
