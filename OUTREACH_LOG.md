# S3-Hive Contributor Outreach Log

## Cadence & Quality Guardrails
- **Minimum Cooldown**: Wait at least **7 days** between posts to Reddit, or wait until a meaningful user-visible release/UI milestone ships.
- **No Spam / No Automation Evasion**: Never post daily, never cross-post identical copy simultaneously, and always tailor each post to the subreddit's rules and technical audience.
- **Goal**: Attract thoughtful Rust, distributed-systems, homelab, and UI/UX contributors with concrete starter tasks.

---

## Outreach History
*(No live Reddit posts published yet — awaiting manual review/posting. Draft refreshed after 7-day cadence window on `2026-12-15`.)*

---

## Draft #2 — Ready for Review (Status: `DRAFT`, Created `2026-12-15`, Replaces Draft #1)

### Target Subreddits (pick 1–2 max, spaced out by >= 7 days, check each subreddit's self-promotion rules)
1. **`r/rust`** — Pure-Rust distributed storage architecture (`RS(6,4)` + LRC, `iroh` QUIC P2P, `redb` + HLC CRDT, GPUI desktop app, 224-node deterministic simulator, zero-sorry Lean 4 formal proofs).
2. **`r/selfhosted`** — Turn spare Macs, Linux NAS boxes, and phones into a zero-rent S3 store compatible with `aws s3`, `restic`, and `rclone`, now with native Prometheus/OpenMetrics `/_fly/metrics` + Grafana alert rules and a native iOS/Android/Web PWA drive.
3. **`r/opensource`** — Well-scoped good-first-issues across Rust core, swarm benchmarks, ecosystem recipes, and packaging/CI.

### Draft Post (`r/rust` / `r/selfhosted` angle)
**Title:**
`S3-Hive (Pure Rust): Self-hosted, leaderless P2P S3 storage across your Macs, NAS boxes, and phones — now with Lean 4 proofs, GPUI/iOS UIs, and Prometheus/OpenMetrics telemetry`

**Body:**
Hey everyone — I've been building **S3-Hive** (`MIT`, pure Rust), a self-hosted, leaderless S3-compatible object store that pools existing heterogeneous devices (macOS, Linux NAS, Windows, iOS, Android) instead of requiring homogeneous always-on rack servers.

**What's working today:**
- **Storage & Durability**: 4 MiB striped Reed-Solomon `RS(6,4)` + LRC over `GF(2^8)`, BLAKE3 integrity + background bit-rot healing, `redb` + HLC CRDT metadata, FastCDC dedup, WORM snapshots, and `AES-256-GCM` + Argon2id client-side Private Vaults with Shamir `(t, n)` recovery.
- **Formal Verification & Testing**: Zero-sorry Lean 4 proofs (`formal/`) covering HLC CRDT monotonicity, Causal GC/WORM safety, LRC/`GF(2^8)` recovery, and Quorum consensus; 109 Rust unit/HTTP/FFI tests, a 5-container Docker chaos suite, and a 224-node deterministic simulator (`s3-fly-sim`).
- **P2P, Cloud Witness & Observability**: `iroh 1.6` QUIC hole-punching (`s3-hive/p2p/2`), LAN UDP discovery, optional encrypted S3 Cloud Witness (R2 / B2 / S3) for quorum continuity, and a built-in Prometheus `0.0.4` / OpenMetrics `1.0.0` endpoint (`/_fly/metrics` & `/metrics`) with starter Grafana alert rules.
- **Drop-in S3 API & Native Clients**: Axum 0.8 SigV4 REST XML server tested in CI against `aws` CLI v2, `rclone`, and `restic`, paired with a pure-Rust `GPUI` desktop app, embedded Web PWA (`/ui`), Kotlin/Compose Android app, and SwiftUI iOS app.

**Good first areas for contributors:**
1. **Swarm benchmarks & repair profiling** (`crates/s3-fly-swarm`, `scripts/`): reproducible benchmarks for hedged-read cancellation and LRC single-shard repair under node churn.
2. **Packaging & CI hygiene** (`Cargo.toml`, `packaging/homebrew/s3-hive.rb`, `.github/workflows/`): `crates.io` publish readiness, `clippy`/`rustfmt` cleanup, and release smoke tests.
3. **Homelab & backup recipes** (`docs/recipes/`): tested guides for Duplicati, Velero, or Grafana dashboard JSON imports using `/_fly/metrics`.
4. **Multi-tenant bucket ACL policy templates** (`crates/s3-fly-server`, `docs/`): simple family/small-team read-only and scoped-write bucket templates.

Repo: https://github.com/samarthmahendraneu/s3-hive
Architecture & wire spec: `PROTOCOL.md` and `docs/ARCHITECTURE.md`
Contributing guide: `CONTRIBUTING.md`

*(Transparency note: I use AI coding tools heavily under my architectural direction and gate changes with automated S3-compat, Docker chaos, deterministic simulation, and Lean 4 checks — honest feedback on edge cases, code quality, and missing S3 behaviors is very welcome!)*

---

## Draft #1 — Archived (Status: `SUPERSEDED`, Created `2026-12-08`)

### Target Subreddits (pick 1–2 max, spaced out, check subreddit self-promotion rules)
1. **`r/rust`** — Focus on pure-Rust architecture (`RS(6,4)` + LRC, `iroh` QUIC P2P, `redb` + HLC CRDT, GPUI desktop app, 224-node deterministic simulator).
2. **`r/selfhosted`** — Focus on pooling existing Macs/Linux NAS/phones into a zero-rent S3 store compatible with `aws s3`, `restic`, and `rclone`, ~87 MiB RSS.
3. **`r/opensource`** — Focus on good-first-issues across Rust core, Web PWA UI, docs/recipes, and mobile clients.

### Draft Post (`r/rust` / `r/opensource` angle)
**Title:**
`S3-Hive (Pure Rust): Self-hosted, leaderless P2P S3 storage across your Macs, NAS boxes, and phones — looking for feedback & contributors`

**Body:**
Hey everyone — I've been building **S3-Hive** (`MIT`, pure Rust), a self-hosted, leaderless S3-compatible object store that pools existing devices (macOS, Linux NAS, Windows, iOS, Android) instead of requiring homogeneous always-on rack servers.

**What's working today (`v0.1.2`):**
- **Storage & Durability**: 4 MiB striped Reed-Solomon `RS(6,4)` + LRC over `GF(2^8)`, BLAKE3 integrity + background bit-rot healing, `redb` + HLC CRDT metadata, and `AES-256-GCM` + Argon2id client-side Private Vaults.
- **P2P & Cloud Witness**: `iroh 1.6` QUIC hole-punching (`s3-hive/p2p/2`), LAN UDP discovery, and an optional encrypted S3 Cloud Witness backend (R2 / B2 / S3) to keep quorum alive when laptops sleep.
- **Drop-in S3 API**: Axum 0.8 SigV4 REST XML server tested in CI against `aws` CLI v2, `rclone`, and `restic`.
- **Native UIs**: Pure-Rust `GPUI` desktop app + embedded Web PWA (`/ui`), plus Kotlin/Compose (Android) and SwiftUI (iOS) clients via FFI.
- **Testing**: 86 Rust unit/HTTP integration tests, a 5-container Docker chaos suite, and a 224-node FoundationDB-style deterministic simulator (`s3-fly-sim`).

**Where contributors can jump in (good first areas):**
1. **S3 REST & observability** (`crates/s3-fly-server`): `CopyObject` conditional headers (`x-amz-copy-source-if-match`), `ListMultipartUploads`, and a Prometheus `/metrics` endpoint.
2. **Web PWA & Desktop UI** (`crates/s3-fly-server/src/web_ui.html`, `crates/s3-fly-desktop`): responsive mobile layout polish, keyboard shortcuts, and accessibility.
3. **Ecosystem recipes & docs** (`docs/recipes/`): tested guides for Duplicati, Synology/TrueNAS Docker templates, or Velero.
4. **Benchmarks & chaos scripts** (`scripts/`): reproducible multi-host WAN latency/churn profiles.

Repo: https://github.com/samarthmahendraneu/s3-hive
Architecture & wire spec: `PROTOCOL.md` and `docs/ARCHITECTURE.md`
Contributing guide: `CONTRIBUTING.md`

*(Transparency note: I used AI coding tools heavily under my architectural direction and verified behavior with automated S3-compat, Docker chaos, and deterministic simulation suites — feedback on rough edges, code quality, and missing S3 behaviors is very welcome!)*
