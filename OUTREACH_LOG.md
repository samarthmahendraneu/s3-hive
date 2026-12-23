# S3-Hive Contributor Outreach Log

## Cadence & Quality Guardrails
- **Minimum Cooldown**: Wait at least **7 days** between posts to Reddit, or wait until a meaningful user-visible release/UI milestone ships.
- **No Spam / No Automation Evasion**: Never post daily, never cross-post identical copy simultaneously, and always tailor each post to the subreddit's rules and technical audience.
- **Goal**: Attract thoughtful Rust, distributed-systems, homelab, and UI/UX contributors with concrete starter tasks.

---

## Outreach History
*(No live Reddit posts published yet — awaiting manual maintainer post. Minimum 7-day cooldown enforced between live posts.)*

---

## Draft #2 — Interactive Sandbox Milestone Ready for Review (Status: `DRAFT`, Created `2026-12-23`)

### Target Subreddits (pick 1–2 max, spaced out by >= 7 days, check subreddit self-promotion rules)
1. **`r/selfhosted`** — Lead with the zero-install Interactive Web Sandbox (`demo.html`) + pooling existing Macs/NAS/phones into a zero-rent S3 store (`aws`, `restic`, `rclone`, ~87 MiB RSS).
2. **`r/rust`** — Focus on pure-Rust architecture (11 crates, `RS(6,4)+LRC`, `iroh 1.6` QUIC, `redb` + HLC CRDT, GPUI desktop app, zero-sorry Lean 4 proofs, 224-node deterministic simulator).
3. **`r/opensource`** — Focus on concrete Good First Issues across `s3-fly-core`, Web PWA/sandbox UX, homelab recipes, and release signing docs.

### Draft Post (`r/rust` / `r/selfhosted` / `r/opensource` angle)
**Title:**
`S3-Hive (Pure Rust): Turn your Macs, NAS boxes, and phones into a self-healing, zero-knowledge S3 swarm — now with an interactive browser sandbox`

**Body:**
Hey everyone — I've been building **S3-Hive** (`MIT`, 11 pure-Rust crates), a self-hosted, leaderless Amazon S3-compatible object store that pools heterogeneous devices you already own (macOS, Linux NAS, Windows, iOS, Android) instead of requiring homogeneous always-on rack servers.

**Try it in 30 seconds (no install required):**
I just shipped a 100%-local **Interactive Web Sandbox & 5-Step Guided Tour** on GitHub Pages where you can drop a local file (stays in browser RAM), watch `RS(6,4)+LRC` stripe it across 10 simulated home devices, kill 3–4 nodes to verify quorum survival, run Macrophage LRC self-healing, unlock an Argon2id Private Vault, and trip the Ransomware Delete-Storm WORM shield:
- Live Sandbox: https://samarthmahendraneu.github.io/s3-hive/demo.html

**What's working in the real Rust workspace (`v0.1.2`):**
- **Storage & Durability**: 4 MiB striped Reed-Solomon `RS(6,4)` + Azure-style LRC over `GF(2^8)` (`-93.3%` single-shard repair traffic), BLAKE3 integrity + background bit-rot healing, `redb` + HLC CRDT metadata, WORM snapshots, and `AES-256-GCM` + Argon2id client-side Private Vaults.
- **P2P & Cloud Witness**: `iroh 1.6` QUIC hole-punching (`s3-hive/p2p/2`), BEP-14 LAN discovery, 3-way BLAKE3 folder sync, and an optional encrypted S3 Cloud Witness backend (R2 / B2 / S3) to hold quorum while laptops sleep.
- **Drop-in S3 REST API**: Axum 0.8 SigV4 XML server with RFC 9110 conditional `GET`/`HEAD`/`PUT`, `206` byte-range seeking, and multipart uploads tested in CI against `aws` CLI v2, `rclone`, and `restic`.
- **Native Clients**: Pure-Rust GPUI desktop app + embedded Web PWA (`/ui`), plus Kotlin/Compose (Android) and SwiftUI (iOS) apps via FFI.
- **Verification**: 104 Rust unit/HTTP/FFI tests, zero-sorry Lean 4 formal proofs (`formal/`), a 5-container Docker chaos suite, and a 224-node deterministic simulator (`s3-fly-sim`).

**Concrete Good First Issues for contributors:**
1. **Homelab & Backup Recipes (`docs/recipes/`)**: Tested setup guides for Duplicati, Velero, Borg/rclone sync, or multi-tenant family/team NAS ACL templates.
2. **Web PWA & Sandbox UX (`crates/s3-fly-server/src/web_ui.html`, `docs/demo.*`)**: Keyboard shortcut polish (`?` cheat-sheet, `j`/`k` row nav in `/ui`), mobile layout refinements, and accessibility audits.
3. **Core & S3 Edge Cases (`crates/s3-fly-core`, `crates/s3-fly-server`)**: Additional SigV4/XML compatibility tests, FastCDC/QR edge-case unit tests, and placement benchmarks.
4. **Release Signing & Packaging (`desktop/`, `packaging/`)**: Signed macOS `.app` notarization and Windows Authenticode setup guides.

- Repo: https://github.com/samarthmahendraneu/s3-hive
- Architecture & Wire Spec: `PROTOCOL.md` & `docs/ARCHITECTURE.md`
- Contributing Guide: `CONTRIBUTING.md`

*(Transparency note: S3-Hive was built with heavy AI coding assistance under my architectural direction and verified via automated S3-compat, Docker chaos, Lean 4 formal proofs, and 224-node deterministic simulation suites — candid code review, S3 edge-case reports, and PRs are very welcome!)*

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
