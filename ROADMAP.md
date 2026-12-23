# S3-Hive Roadmap

This living roadmap tracks upcoming engineering, UI/UX, packaging, and community milestones for **S3-Hive** (`samarthmahendraneu/s3-hive`), maintained daily alongside [MAINTENANCE_LOG.md](MAINTENANCE_LOG.md) and [OUTREACH_LOG.md](OUTREACH_LOG.md).

## Current Baseline (v0.1.2)
- **Core & Storage Engine**: `RS(6,4)` + LRC erasure coding, BLAKE3 integrity + healing, `AES-256-GCM` + Argon2id Private Vault, Shamir `(t, n)` recovery, `redb` + HLC CRDT metadata, WORM snapshots, and FastCDC vault dedup.
- **Swarm & Immune**: `iroh 1.6` QUIC P2P (`s3-hive/p2p/2`), LAN UDP discovery, `PeerBackend::S3Witness` (R2/B2/S3), 3-way BLAKE3 folder sync, Byzantine peer quarantine, and ransomware delete-storm shield.
- **Surfaces**: `s3-hive` CLI, Axum S3 XML REST API + Web PWA (`/ui`), pure-Rust GPUI desktop app (`s3-fly-desktop`), Android (Kotlin/Compose), iOS (SwiftUI/XCFramework), and GitHub Pages site (`docs/`).
- **CI & Verification**: 104 Rust unit/HTTP/FFI tests (`pull-request.yml` + desktop contrast test), zero-sorry Lean 4 formal proofs (`formal/`), external `aws`/`rclone`/`restic` S3 compat CI (`s3-compat.yml`), 224-node deterministic sim (`s3-fly-sim`), and 5-container Docker chaos (`scripts/docker_e2e_test.py`).

---

## Near-Term Priorities (Next 2 Weeks)

### 1. Packaging & Distribution (`crates.io` + Homebrew + Installers)
- [ ] Prepare `crates.io` publish readiness for `s3-hive` and workspace dependency crates (`cargo publish --dry-run` checks, metadata, README/license verification) *(implemented on open branch `auto/2026-12-19-crates-io-homebrew-packaging`, pending merge)*.
- [ ] Verify Homebrew formula updates (`packaging/homebrew/s3-hive.rb`) and macOS/Linux/Windows release artifact smoke tests *(implemented on open branch `auto/2026-12-19-crates-io-homebrew-packaging`, pending merge)*.
- [ ] Add `clippy -- -D warnings` CI gate across workspace crates *(implemented on open branch `auto/2026-12-21-workspace-clippy-ci-gate`, pending merge)* and enable workspace-wide `cargo fmt --all -- --check` once open `auto/*` PRs merge.

### 2. UI/UX Design & Visual Polish (Web PWA + GPUI Desktop + iOS + Docs Site)
- [x] Audit and refine `crates/s3-fly-server/src/web_ui.html` for restrained real-world visual craft (Linear/Finder/Stripe architectural `8px` controls, quiet neutral drop surface, ghost hover row actions, calm 3-lane switcher, dark-mode token consistency), responsive mobile/tablet breakpoints (scrollable nav pill, iconified PWA bottom bar), `:focus-visible` keyboard focus rings, and 66 ARIA/dialog/live-region semantics.
- [x] Upgrade native iOS SwiftUI app (`ios/S3HiveApp/`) with Apple Files-style grouped inset lists, lazy cached photo thumbnails, pinch-to-zoom image viewer, native `PDFKit` & `AVKit` media previewers, inline search & sort, interactive breadcrumbs, New Folder creation, multi-select batch delete, matched-geometry lane/mode toggles, haptics, auto-dismissing notifications, and Dynamic Type / VoiceOver polish.
- [x] Audit `crates/s3-fly-desktop` (`theme.rs`, `main.rs`, `everyday_views.rs`, `views.rs`, `icons_3d.rs`, `hive_canvas.rs`, `state.rs`) against [docs/DESIGN_LANGUAGE.md](docs/DESIGN_LANGUAGE.md): fixed `rgba()` 24-bit RGB channel-shift toast color bug, calibrated Apple HIG Daylight tokens to >= 4.5:1 WCAG AA contrast (enforced by unit test), added a global non-blocking transfer & shard burst-sync dock across all tabs, hardened responsive Spotlight topbar & `min_w_0()` wrapping, wired the 3D upload vault prism, and resolved all desktop dead-code & clippy warnings (0 errors, 0 warnings).
- [x] Sync `docs/index.html` GitHub Pages landing page release badge (`v0.1.2`) and crate count (`11` pure-Rust crates) with the latest release.
- [x] Build a zero-backend Interactive Web UI Sandbox & 5-Step Guided Tour (`docs/demo.html`, `docs/demo.css`, `docs/demo.js`) linked from `docs/index.html` — featuring local in-browser file upload with Web Crypto hashing, live `RS(6,4)+LRC` 10-shard placement & quorum toggling, Private Vault Argon2id/AES-256-GCM unlock simulation, interactive 3D extruded Honeycomb Swarm canvas, Ransomware Delete-Storm & WORM snapshot drills, S3 CLI (`aws`/`rclone`/`restic`) + RFC 9110 wire simulator, Daylight/Studio Dark themes, keyboard shortcuts (`j`/`k`, `/`, `1`–`4`, `t`, `?`), and mobile bottom-bar responsiveness.

### 3. S3 Compatibility & Storage Hardening
- [x] Expand S3 edge-case handling & test coverage in `crates/s3-fly-core/src/crypto.rs`, `crates/s3-fly-server/src/router.rs`, and `crates/s3-fly-server/tests/s3_api.rs` (RFC 9110 `If-Match`/`If-None-Match`/`If-Modified-Since`/`If-Unmodified-Since` on `GET`/`HEAD` in O(1), conditional `PUT` writes, `If-Range`, `416` with `Content-Range: bytes */<size>`, multipart `ListParts`/`AbortMultipartUpload`, and presigned URL `X-Amz-Expires`/scope/method edge cases).
- [ ] Extend conditional headers to `CopyObject` (`x-amz-copy-source-if-match`, `x-amz-copy-source-if-none-match`) and add `ListMultipartUploads` (`GET /{bucket}?uploads`) *(implemented on open branch `auto/2026-12-11-s3-copy-multipart-compat`, pending merge)*.
- [ ] Benchmark and profile `s3-fly-swarm` hedged read cancellation and `LRC` single-shard repair under churn *(implemented on open branch `auto/2026-12-18-swarm-hedged-cancel-lrc-repair`, pending merge)*.
- [ ] Audit error messages in CLI (`crates/s3-fly-server/src/cli.rs`) and Web UI for actionable troubleshooting hints *(implemented on open branch `auto/2026-12-12-cli-webui-error-hints`, pending merge)*.

### 4. Contributor Onboarding & Community Growth
- [ ] Curate a `Good First Issues` section in `CONTRIBUTING.md` covering isolated improvements in `s3-fly-core`, `web_ui.html`, `docs/recipes/`, and `scripts/` *(implemented on open branch `auto/2026-12-22-contributor-good-first-issues`, pending merge)*.
- [ ] Execute milestone-based community outreach (tracked in [OUTREACH_LOG.md](OUTREACH_LOG.md) — minimum 7-day cooldown between Reddit posts; Draft #2 refreshed `2026-12-23` highlighting the Interactive Web Sandbox).

---

## Backlog / Medium-Term Ideas
- [ ] Signed macOS `.app` notarization & Windows Authenticode setup docs when signing certificates are available.
- [ ] Prometheus/OpenMetrics `/metrics` endpoint for homelab Grafana dashboards *(implemented on open branch `auto/2026-12-15-prometheus-metrics-endpoint`, pending merge)*.
- [ ] Multi-user / multi-tenant bucket ACL policy templates for family & small-team NAS setups.
- [x] Interactive Web UI tour / sandbox demo mode linked from `docs/index.html` *(shipped in `docs/demo.html` on `auto/2026-12-23-interactive-web-sandbox-tour`)*.
