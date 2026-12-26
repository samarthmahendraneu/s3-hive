# S3-Hive Contributor Outreach Log

## Cadence & Quality Guardrails
- **Minimum Cooldown**: Wait at least **7 days** between posts to Reddit, or wait until a meaningful user-visible release/UI milestone ships.
- **No Spam / No Automation Evasion**: Never post daily, never cross-post identical copy simultaneously, and always tailor each post to the subreddit's rules and technical audience.
- **Goal**: Attract thoughtful Rust, distributed-systems, homelab, and UI/UX contributors with concrete starter tasks.

---

## Outreach History
*(No live Reddit posts published yet — awaiting manual post or milestone trigger.)*

---

## Draft #1 — Ready for Review (Status: `DRAFT`, Created `2026-12-08`)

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

---

## Draft #2 — Ready for Review (Status: `DRAFT`, Created `2026-12-26`)

### Target Subreddit
- **`r/selfhosted`** — Homelab / family NAS angle (distinct from Draft #1's `r/rust` architecture angle; publish only after reviewing open `auto/*` PRs or cutting `v0.1.3`, and never within 7 days of any previous live Reddit post).

### Draft Post (`r/selfhosted` angle)
**Title:**
`S3-Hive (MIT, Pure Rust): Turn your Macs, Linux NAS boxes, and phones into a self-healing S3 object store (~87 MiB RAM, drop-in for restic & rclone)`

**Body:**
If you've ever wanted a self-hosted S3 store for `restic` backups or family files without running a dedicated rack of homogeneous servers, I've been building **S3-Hive** (`MIT`, pure Rust) to pool heterogeneous devices you already own — Macs, Linux homelab boxes, Windows PCs, Android, and iOS.

**Why it's built for real homelabs (not just datacenters):**
- **Survives sleeping laptops & drive wear**: Striped `RS(6,4)` + LRC erasure coding with live disk/battery/SMART wear telemetry, plus an optional encrypted **S3 Cloud Witness** (Cloudflare R2 / Backblaze B2 / S3) that holds opaque parity shards so quorum stays alive when personal devices go offline.
- **Drop-in S3 API**: SigV4 REST XML server tested in CI against `aws` CLI v2, `rclone`, and `restic` (including RFC 9110 conditional headers, byte-range `206` seeks, streaming `aws-chunked` uploads, and multipart transfers).
- **Zero-knowledge Private Vault + Ransomware Shield**: Per-file `Common`, `PrivateVault` (`AES-256-GCM` + Argon2id encrypted client-side before sharding), and `LocalOnly` lanes, paired with delete-storm detection and WORM snapshots.
- **Native UIs (zero Electron)**: Lightweight embedded Web PWA (`/ui`), pure-Rust GPUI desktop app (`macOS`/`Linux`/`Windows`), and native Android/iOS apps — ~87 MiB RSS on the headless node.
- **Verified**: 104 Rust unit/HTTP/FFI tests on `main`, a 5-container Docker chaos suite, and a 224-node deterministic simulator.

**Good first areas if you'd like to kick the tires or contribute:**
1. **Homelab recipes (`docs/recipes/`)**: Tested setup guides for Kopia, Duplicati, Synology/TrueNAS Docker Compose templates, or Kubernetes Velero.
2. **S3 compatibility (`crates/s3-fly-server`)**: Live CORS preflight (`OPTIONS`) response enforcement, `GetObjectAttributes`, and additional `rclone`/`restic` edge-case tests.
3. **Web PWA & Desktop UI (`crates/s3-fly-server/src/web_ui.html`, `crates/s3-fly-desktop`)**: Visual bucket policy / CORS editors, keyboard shortcuts, and responsive polish.
4. **Release & packaging (`desktop/`, `packaging/`)**: Linux AppImage/Flatpak packaging and multi-host WAN benchmark profiles.

Repo: https://github.com/samarthmahendraneu/s3-hive
Quickstart (Docker / single binary / Homebrew): see `README.md`
Contributing guide: `CONTRIBUTING.md`

*(Disclosure: Built with heavy AI coding assistance under my architectural direction and verified via automated S3-compat CI, Docker chaos tests, and deterministic simulation — honest homelab feedback and rough-edge bug reports are super appreciated!)*
