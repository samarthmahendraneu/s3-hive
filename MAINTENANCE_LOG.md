# S3-Hive Daily Maintenance Log

Automated maintenance entries for `samarthmahendraneu/s3-hive`.

---

## 2026-12-18 — Swarm Hedged Read Cancellation (`JoinSet`), End-to-End LRC Local Churn Repair & Profiler
- **Branch**: `auto/2026-12-18-swarm-hedged-cancel-lrc-repair`
- **Summary**:
  - **True Hedged Read Cancellation (`crates/s3-fly-swarm/src/organism.rs`, `v3_ops.rs`, `crates/s3-fly-cortex/src/lib.rs`)**:
    - Replaced detached `FuturesUnordered<JoinHandle<_>>` shard-fetch loops in both `decode_single_stripe` and legacy `get_object_for_viewer` with a unified `fetch_quorum_shards` helper backed by `tokio::task::JoinSet`. Dropping a `JoinHandle` previously detached slow straggler tasks to run until timeout; `JoinSet::abort_all()` + RAII `InFlightGuard` now aborts every remaining straggler task the instant quorum arrives (0 leaked tasks).
    - Fixed fanout refill accounting (`remaining_needed.max(1) + hedged_fanout`) discovered during profiling, ensuring `hedged_read_fanout = 0` launches zero speculative extra reads on healthy paths while `hedged_read_fanout = 2` cleanly bypasses slow stragglers.
    - Added `hedged_reads_cancelled` telemetry (`HiveOrganism::hedged_reads_cancelled()`, `V3EngineStatus::hedged_reads_cancelled`), `in_flight_shard_reads()`, `set_peer_read_delay_ms()` / `clear_peer_read_delays()` profiling hooks, and `AiCortex::set_hedged_read_fanout()`.
  - **LRC Rank-Aware Decoding & Targeted Single-Shard Local Churn Repair (`crates/s3-fly-core/src/lrc.rs`, `types.rs`, `crates/s3-fly-swarm/src/organism.rs`)**:
    - Added `lrc::can_decode_lrc` (preventing premature hedged-read cancellation on linearly-dependent local-parity subsets such as `[D0, D1, D2, L0, D3, D4]`) and `lrc::local_repair_group_peers` (identifying the exact `k / l` local-group sibling shards needed for XOR repair).
    - Added backwards-compatible `#[serde(default, skip_serializing_if = "Option::is_none")] lrc_profile: Option<LrcProfile>` on `StripeDescriptor`, wired `LRC(k,l,g)` encoding/decoding in `encode_and_scatter_stripe` / `decode_single_stripe` when `prefer_lrc` and hybrid policy select a matching LRC shape (e.g., `LRC(6, 2, 2)` on 10-host fleets), upgraded `heal_swarm` for LRC stripes, and added targeted `repair_unavailable_shards()` realizing independent single- and cross-group local XOR repair (`HealReport::lrc_local_heals`, `HealReport::repair_shard_reads`).
  - **Reproducible Profiler & Regression Tests (`crates/s3-fly-swarm/examples/bench_hedged_lrc_churn.rs`, `organism.rs`, `lrc.rs`)**:
    - Added 5 unit/regression tests (`can_decode_lrc_rejects_linearly_dependent_subsets`, `local_repair_group_peers_returns_exact_group_size_siblings`, `hedged_read_cancels_slow_straggler_tasks_upon_quorum`, `lrc_hedged_read_survives_linearly_dependent_local_parity_ordering`, `lrc_single_shard_churn_repair_halves_network_reads_vs_rs`).
    - Measured on 4.00 MiB stripes across a 10-host mesh (`cargo run --release --locked -p s3-fly-swarm --example bench_hedged_lrc_churn`):
      - **Hedged Read Cancellation (2×120 ms stragglers)**: `fanout = 0` `p99 = 174.29 ms` (`0` cancelled) vs `fanout = 2` `p99 = 28.57 ms` (**83.6% p99 reduction**, `16/16` straggler tasks aborted, `0` leaked).
      - **Churn Repair (4 MiB stripe)**: `LRC(6,2,2)` 1-peer single shard read **3 shards (`2.00 MiB`, `11.49 ms`, 1 local LRC heal)** vs `RS(6,4)` **6 shards (`4.00 MiB`, `21.28 ms`)** — **50.0% network repair traffic reduction** (`LRC(6,2,2)` 2-peer cross-group repaired **2 shards** in **6 reads / `4.00 MiB` / `19.01 ms`** via 2 independent local XOR heals).
- **Verification**:
  - `cargo test --locked -p s3-fly-core -p s3-fly-storage -p s3-fly-immune -p s3-fly-cortex -p s3-fly-swarm -p s3-fly-sim -p s3-fly-server -p s3-hive`: **107 passed, 0 failed** (`core` 35, `cortex` 2, `immune` 2, `server` lib 20 + `s3_api` 13, `sim` 1, `storage` 13, `swarm` 21, `s3-hive` 0).
  - `cargo test --locked -p s3-fly-android -p s3-fly-ios`: **2 passed, 0 failed**.
  - `cargo check --locked -p s3-fly-desktop`: **passed (0 errors)**.
- **Next Priority**:
  - Curate a `Good First Issues` onboarding section in `CONTRIBUTING.md` (with concrete starter tasks & file pointers across `s3-fly-core`, `web_ui.html`, `docs/recipes/`, and `scripts/`), or prepare `crates.io` publish readiness & CI `clippy`/`rustfmt` checks.

---

## 2026-12-09 — GPUI Desktop UI Audit, Contrast Fixes, Global Transfer Dock & Zero-Warning Cleanup
- **Branch**: `auto/2026-12-09-desktop-ui-contrast-transfer-polish`
- **Summary**:
  - **Toast Color Bug Fix (`crates/s3-fly-desktop/src/main.rs`)**: Fixed a GPUI channel-shift bug where 24-bit RGB constants (`LIGHT_CARD`, `SURFACE_CARD`, `APPLE_RED`) were passed into `rgba()`, causing non-error toast banners in Everyday/Standard modes to render as neon cyan (`#00ffff`) and Everyday error borders as translucent green. Replaced with type-safe `rgb(...)`/`rgba(...)` branches, status indicator dot, and hover state on Dismiss. Also fixed a hover-contrast regression on the primary `Copy Wi-Fi Link` button in `views.rs`.
  - **WCAG AA Daylight Contrast Calibration (`crates/s3-fly-desktop/src/theme.rs`)**: Recalibrated Daylight foreground and semantic accent tokens (`LIGHT_INK_SECONDARY`, `LIGHT_INK_MUTED`, `APPLE_BLUE`, `APPLE_GREEN`, `APPLE_AMBER`, `APPLE_CYAN`) so every token achieves `>= 4.5:1` WCAG AA contrast across `LIGHT_CARD`, `LIGHT_CANVAS`, and `LIGHT_WELL`, and added unit test `theme::tests::daylight_tokens_meet_wcag_aa_contrast` to prevent regressions.
  - **Global Live Transfer & Burst-Sync Feedback (`crates/s3-fly-desktop/src/main.rs`)**: Added `render_global_transfer_dock` so active uploads, downloads, and in-flight shard burst-syncs remain visible with live percentage and progress meter on every non-Files tab (with one-click jump back to Files), surfaced a live transfer/sync chip in the Pro status bar, and extended `burst_intensity()` so the 3D Metal Hive bees pulse during background shard replication.
  - **Responsive Zero-Overflow Layout (`main.rs`, `views.rs`)**: Converted fixed-width Spotlight search pills (`360px`/`340px`) in both topbars to responsive `.flex_1().min_w_0().max_w(...)` with truncated placeholders and `.overflow_hidden()` chrome, added `.min_w_0()` to the 3 `flex_1()` scroll containers in `main.rs`, and added `.flex_1().min_w_0()` + `.truncate()` to both 3D Hive stage header title rows in `views.rs`.
  - **3D Upload Prism & Zero-Warning Cleanup (`icons_3d.rs`, `views.rs`, `everyday_views.rs`, `hive_canvas.rs`, `state.rs`, `main.rs`)**: Wired `render_3d_upload_prism` into the Standard/Pro Files dropzone (with Daylight-calibrated shadow and `std::f32::consts::PI`), removed obsolete dead-code actions/helpers (`action_hot_add_host`, `action_create_group`, `action_add_group_device`, `hot_add_host`, `create_next_group`, `spawn_add_group_device`, `render_3d_layered_badge`, `render_top_aurora_wash`), and resolved all `s3-fly-desktop` clippy diagnostics (`cargo clippy --locked -p s3-fly-desktop --no-deps`: 0 errors, 0 warnings).
- **Verification**:
  - `cargo test --locked -p s3-fly-core -p s3-fly-storage -p s3-fly-immune -p s3-fly-cortex -p s3-fly-swarm -p s3-fly-sim -p s3-fly-server -p s3-hive`: **84 passed, 0 failed** (`core` 31, `cortex` 2, `immune` 2, `server` lib 9 + `s3_api` 11, `sim` 1, `storage` 11, `swarm` 17, `s3-hive` 0).
  - `cargo test --locked -p s3-fly-android -p s3-fly-ios`: **2 passed, 0 failed**.
  - `cargo check --locked -p s3-fly-desktop` & `cargo clippy --locked -p s3-fly-desktop --no-deps`: **passed (0 errors, 0 warnings)**.
  - `cargo test --locked -p s3-fly-desktop`: **1 passed, 0 failed** (`daylight_tokens_meet_wcag_aa_contrast`).
- **Next Priority**:
  - Extend S3 conditional headers to `CopyObject` (`x-amz-copy-source-if-match`, `x-amz-copy-source-if-none-match`) and implement `ListMultipartUploads` (`GET /{bucket}?uploads`), or curate the `Good First Issues` section in `CONTRIBUTING.md`.

---

## 2026-12-08 (Run 4) — Native iOS SwiftUI Design & Functionality Upgrade
- **Branch**: `auto/2026-12-08-ios-10-of-10-redesign`
- **Summary**:
  - **Design System (`ios/S3HiveApp/Sources/Theme/HiveDesignSystem.swift`)**: Added `HiveHaptics`, bounded `HiveThumbnailCache`, native inset `HiveGroupedContainer` + `HiveSectionHeader`, spring press physics in `HivePressButtonStyle`, matched-geometry sliding thumb in `ModeSegmentedToggle`, and native previewers (`ZoomableImageView`, `NativePDFKitView`, `TempMediaPlayerView`). Linked `PDFKit.framework` and `AVKit.framework` in `ios/S3HiveApp/project.yml`.
  - **Drive Experience (`ios/S3HiveApp/Sources/Views/DriveView.swift`)**:
    - Replaced card-per-row stacks with Apple Files-style grouped inset lists with hairline inset dividers, native `.contextMenu` long-press menus, and zero redundant lane pills on single-lane file rows.
    - Added live inline Search & Sort (`Name A–Z`, `Largest First`, `File Type`), full interactive breadcrumb path navigation, matched-geometry 3-way privacy lane switcher (`Shared` / `Private` / `iPhone`), **New Folder** creation directly on iPhone, and **Multi-Select** mode with floating batch Delete bar.
    - Added lazy cached real image thumbnails (`FileThumbnailTile`) for both List and Grid views, and upgraded the file preview sheet to open immediately (`0 ms` decrypting state) with pinch-to-zoom images, native PDFKit PDFs, AVKit video/audio playback, toolbar Share button, and file metadata strip.
  - **Circles, Safety, Node, Onboarding & Chrome**: De-cluttered `SharingView` device rows into grouped inset containers (removing triple status badges), added auto-dismissing notification banners in `ContentView`, upgraded `OnboardingView` with SF Symbol feature tiles, and applied Dynamic Type + VoiceOver `.accessibilityLabel`s + haptic copy feedback across `LabSafetyView` and `MobilePeerView`.
- **Verification**:
  - `swiftc -parse -swift-version 5 ios/S3HiveApp/Sources/*.swift ios/S3HiveApp/Sources/*/*.swift` + `plutil -lint ios/S3HiveApp/Info.plist`: passed.
  - Full Rust test suite (`s3-fly-core` 31, `s3-fly-cortex` 2, `s3-fly-immune` 2, `s3-fly-server` lib 9 + `s3_api` 11, `s3-fly-sim` 1, `s3-fly-storage` 11, `s3-fly-swarm` 17, `s3-fly-android` 1, `s3-fly-ios` 1): **86 passed, 0 failed**.
  - `cargo check --locked -p s3-fly-desktop`: passed (0 errors).
- **Next Priority**:
  - Verify `ios-build.yml` GitHub Actions IPA build passes on `main`, then tackle GPUI desktop polish & `CONTRIBUTING.md` Good First Issues.

---

## 2026-12-08 (Run 3) — Real-World Web PWA Design Polish & Docs Sync
- **Branch**: `auto/2026-12-08-web-ui-craft-polish`
- **Summary**:
  - Redesigned `crates/s3-fly-server/src/web_ui.html` around restrained, real-world desktop/web product craft (inspired by macOS Finder, Linear, Stripe, and Tailscale):
    - Replaced generic pill-bubble (`999px`) controls with crisp architectural `8px`/`6px` buttons, refined light & dark neutral surface ladders, `1.45` body line-height, and clean `1px` hairlines.
    - Tamed visual noise: converted the permanent bright blue dashed dropzone into a calm neutral drop surface (lighting up on hover/dragover), replaced screaming red per-row delete pills with quiet hover-revealed `.btn-icon` / `.btn-icon-danger` ghost actions, toned down the 3-lane switcher to crisp top-accent cards, and removed hardcoded `#0071e3`/`#ffffff` inline colors that clashed in Dark Mode.
    - Hardened responsive layout: prevented narrow-viewport topbar clipping (`52px` frosted bar, scrollable `.nav-pill`, progressive hiding of subtitle/hotkey chips) and upgraded the mobile PWA bottom tab bar with crisp SVG icons and `44px` touch targets.
    - Upgraded accessibility: expanded ARIA/role semantics from 2 to 66 (`role="dialog"`, `aria-modal`, `aria-live="polite"` toast, `aria-current`, `aria-selected`), added `:focus-visible` outlines across all interactive controls, switched breadcrumbs/spotlight to semantic `<button>` elements, and added keyboard activation on rows, folders, and sidebar items.
  - Synced `docs/index.html` release metadata from `V0.1.0` / `10` crates to `V0.1.2` / `11` pure-Rust crates.
- **Verification**:
  - `node --check` on embedded `<script>` in `web_ui.html`: passed (0 syntax errors).
  - `cargo test --locked -p s3-fly-core -p s3-fly-storage -p s3-fly-immune -p s3-fly-cortex -p s3-fly-swarm -p s3-fly-sim -p s3-hive -p s3-fly-server --lib`: 73 passed, 0 failed.
  - `cargo test --locked -p s3-fly-server --test s3_api`: 11 passed, 0 failed.
  - `cargo test --locked -p s3-fly-android -p s3-fly-ios`: 2 passed, 0 failed.
  - `cargo check --locked -p s3-fly-desktop`: passed (0 errors).
- **Next Priority**:
  - Clean up `s3-fly-desktop` dead-code warnings, audit desktop dark/light visual craft against `docs/DESIGN_LANGUAGE.md`, and add `Good First Issues` to `CONTRIBUTING.md`.

---

## 2026-12-08 (Run 2) — S3 Conditional Requests, Byte-Range & Presigned URL Hardening
- **Branch**: `auto/2026-12-08-s3-conditional-range-compat`
- **Summary**:
  - Implemented full RFC 9110 §13.2.2 conditional read evaluation (`If-Match`, `If-Unmodified-Since`, `If-None-Match`, `If-Modified-Since`) on both S3 `GET` and `HEAD` (and `/_fly/objects/*`) in `crates/s3-fly-server/src/router.rs`, evaluated in O(1) against object metadata before decoding erasure shards.
  - Added strong vs. weak ETag list matching (`*`, comma-separated lists, `W/"..."`), RFC 9110 HTTP-date parsing (IMF-fixdate, RFC 850, asctime), and `If-Range` support for resumable partial downloads.
  - Added AWS S3 conditional write support (`PUT` with `If-None-Match` and `If-Match`) and enforced viewer visibility checks before range parsing to prevent range-probing unauthorized objects.
  - Added RFC 9110 `Content-Range: bytes */<size>` header to `416 Range Not Satisfiable` responses and trimmed range spec whitespace cleanly.
  - Hardened `verify_presigned_query` in `crates/s3-fly-core/src/crypto.rs` to validate `X-Amz-Expires` bounds (`1..=604800`) and credential scope (`s3/aws4_request`).
  - Added 3 unit tests in `crates/s3-fly-server/src/router.rs`, expanded presigned unit tests in `crates/s3-fly-core/src/crypto.rs`, and added `s3_conditional_headers_ranges_multipart_and_presign_edge_cases` in `crates/s3-fly-server/tests/s3_api.rs` covering conditional `GET`/`HEAD`/`PUT`, byte-range/`If-Range`/`416`, multipart `ListParts`/`AbortMultipartUpload`, and strict-auth presigned URL edge cases.
- **Verification**:
  - `cargo test --locked -p s3-fly-core -p s3-fly-storage -p s3-fly-immune -p s3-fly-cortex -p s3-fly-swarm -p s3-fly-sim -p s3-hive -p s3-fly-server --lib`: 73 passed, 0 failed (`core` 31, `cortex` 2, `immune` 2, `server` lib 9, `sim` 1, `storage` 11, `swarm` 17, `s3-hive` 0).
  - `cargo test --locked -p s3-fly-server --test s3_api`: 11 passed, 0 failed (requires local loopback socket binding).
  - `cargo test --locked -p s3-fly-android -p s3-fly-ios`: 2 passed, 0 failed.
  - `cargo check --locked -p s3-fly-desktop`: passed (0 errors; 3 pre-existing `dead_code` warnings).
- **Next Priority**:
  - Audit and polish `crates/s3-fly-server/src/web_ui.html` for responsive mobile/tablet breakpoints, `:focus-visible` keyboard focus rings, ARIA landmarks/modal semantics, and narrow-viewport topbar overflow protection.

---

## 2026-12-08 — Initial Autonomous Maintainer Bootstrap & Baseline Verification
- **Branch**: `auto/2026-12-08-bootstrap-maintainer-roadmap`
- **Summary**:
  - Cloned repository and audited workspace structure (11 Rust crates, GPUI desktop app, Android/iOS native apps, GitHub Pages site, and CI workflows).
  - Created [ROADMAP.md](ROADMAP.md) capturing current `v0.1.2` baseline, packaging/CI goals, UI/UX polish tracks across Web PWA & GPUI Desktop, S3 compatibility hardening, and contributor onboarding tasks.
  - Created [OUTREACH_LOG.md](OUTREACH_LOG.md) with a cadence policy (minimum 7 days between Reddit posts) and a ready-to-review launch/contributor outreach draft tailored for `r/rust`, `r/selfhosted`, and `r/opensource`.
- **Verification**:
  - Portable unit tests (`s3-fly-core`, `s3-fly-cortex`, `s3-fly-immune`, `s3-fly-server` lib, `s3-fly-android`, `s3-fly-ios`, `s3-fly-sim`, `s3-fly-storage`, `s3-fly-swarm`): all passed (72 tests).
  - HTTP integration suite (`cargo test --locked -p s3-fly-server --test s3_api`): 10 passed, 0 failed (requires local loopback socket binding).
  - Desktop GPUI build check (`cargo check --locked -p s3-fly-desktop`): passed with 3 `dead_code` warnings (`action_hot_add_host`, `action_create_group`, `render_3d_layered_badge`, `render_3d_upload_prism`).
- **Next Priority**:
  - Add `.github/ISSUE_TEMPLATE/` and a `Good First Issues` onboarding list in `CONTRIBUTING.md`, or run `cargo clippy` / UI audit on `web_ui.html` and `s3-fly-desktop`.
