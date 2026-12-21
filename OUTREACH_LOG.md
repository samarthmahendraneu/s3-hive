# S3-Hive Contributor Outreach Log

## Cadence & Quality Guardrails
- **Minimum Cooldown**: Wait at least **7 days** between posts to Reddit, or wait until a meaningful user-visible release/UI milestone ships.
- **No Spam / No Automation Evasion**: Never post daily, never cross-post identical copy simultaneously, and always tailor each post to the subreddit's rules and technical audience.
- **Goal**: Attract thoughtful Rust, distributed-systems, homelab, and UI/UX contributors with concrete starter tasks.

---

## Outreach History
*(No live Reddit posts published yet — awaiting manual post or milestone trigger. Last draft check: `2026-12-21`, 13 days after Draft #1; refreshed Draft #2 below for manual review and posting without automated login/CAPTCHA bypass.)*

---

## Draft #2 — Refreshed & Ready for Manual Review (Status: `DRAFT`, Created `2026-12-21`)

### Target Subreddits (pick 1–2 max, spaced at least 7 days apart, respecting each subreddit's self-promotion rules)
1. **`r/rust`** — Highlight pure-Rust workspace (11 crates, strict `clippy -D warnings`, `RS(6,4)` + LRC over `GF(2^8)`, `iroh 1.6` QUIC binary `postcard` framing, `redb` + HLC CRDT, GPUI native desktop app, 224-node deterministic simulator, and zero-sorry Lean 4 proofs).
2. **`r/selfhosted`** — Highlight turning existing Macs, Linux NAS boxes, Windows PCs, iPhones, and Android phones into a zero-rent S3 backend for `restic`, `rclone`, `Immich`, and `Nextcloud` (~87 MiB RSS, optional R2/B2 Cloud Witness).
3. **`r/opensource`** — Highlight clear architecture docs, 105 automated Rust tests + strict CI clippy gate, and concrete scoped starter tasks.

### Draft Post (`r/rust` / `r/selfhosted` / `r/opensource` — adapt intro to subreddit)
**Title:**
`S3-Hive (Pure Rust): Leaderless, zero-knowledge P2P S3 storage across your Macs, NAS, and phones — looking for feedback & contributors`

**Body:**
Hey everyone — I've been building **S3-Hive** (`MIT`, 11 pure-Rust crates), a self-hosted, leaderless S3-compatible object store that pools the devices you already own (macOS, Linux NAS, Windows, iOS, Android) instead of requiring homogeneous rack servers.

**What's working today (`v0.1.2` + main):**
- **Storage & Durability**: 4 MiB striped Reed-Solomon `RS(6,4)` + Azure-style LRC over `GF(2^8)`, BLAKE3 integrity + background bit-rot healing, `redb` + HLC CRDT metadata, WORM snapshots, FastCDC dedup, and `AES-256-GCM` + Argon2id client-side Private Vaults with Shamir `(t, n)` recovery.
- **P2P & Cloud Witness**: `iroh 1.6` QUIC hole-punching (`s3-hive/p2p/2` binary `postcard` framing), LAN UDP discovery, 3-way BLAKE3 folder sync, and an optional encrypted S3 Cloud Witness backend (Cloudflare R2 / Backblaze B2 / S3) to keep quorum alive when laptops sleep.
- **Drop-in S3 API**: Axum 0.8 SigV4 REST XML server with RFC 9110 conditional requests, `aws-chunked` streaming uploads, multipart uploads, and presigned URLs — tested in CI against `aws` CLI v2, `rclone`, and `restic`.
- **Native UIs**: Pure-Rust `GPUI` desktop app + embedded Web PWA (`/ui`), plus native Kotlin/Compose (Android) and SwiftUI (iOS) apps backed by the shared Rust core.
- **Verification**: 105 Rust unit/HTTP/FFI tests, zero-warning `clippy -D warnings` CI gate across all 11 crates, zero-sorry Lean 4 formal proofs (`formal/`), a 5-container Docker chaos suite, and a 224-node FoundationDB-style deterministic simulator (`s3-fly-sim`).

**Concrete Good First Issue areas for contributors:**
1. **Ecosystem Recipes (`docs/recipes/`)**: Tested setup guides for Duplicati, Velero, Borg/Rclone sync, or Synology/TrueNAS Docker templates.
2. **Web PWA & GitHub Pages Polish (`crates/s3-fly-server/src/web_ui.html`, `docs/`)**: Interactive sandbox tour linked from `docs/index.html`, keyboard shortcut cheat-sheet, and accessibility refinements.
3. **Storage & S3 Edge Cases (`crates/s3-fly-core`, `crates/s3-fly-server`)**: Multi-user bucket ACL policy templates for family/small-team NAS setups and additional SigV4/XML edge-case tests.
4. **Release Signing & Packaging Docs (`desktop/`, `packaging/`)**: Signed macOS `.app` notarization and Windows Authenticode documentation.

- Repo: https://github.com/samarthmahendraneu/s3-hive
- Architecture & Wire Spec: `PROTOCOL.md` & `docs/ARCHITECTURE.md`
- Contributing Guide: `CONTRIBUTING.md`

*(Transparency note: S3-Hive was built with heavy AI coding assistance under my architectural direction and verified via automated S3-compat, Docker chaos, Lean 4 formal proofs, and 224-node deterministic simulation suites — candid code review, S3 edge-case bug reports, and PRs are very welcome!)*

---

## Draft #1 — Superseded Archive (Status: `ARCHIVED`, Created `2026-12-08`)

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
