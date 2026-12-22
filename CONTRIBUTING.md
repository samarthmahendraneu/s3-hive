# Contributing to S3-Hive

Documentation, ecosystem recipes, bug reports, tests, UI polish, and code patches are all welcome. Search the [existing issues](https://github.com/samarthmahendraneu/s3-hive/issues) before opening a new one, or use the [bug report](.github/ISSUE_TEMPLATE/bug-report.yml) and [feature request](.github/ISSUE_TEMPLATE/feature-request.yml) templates. Open an issue first if you want to discuss changes to the wire protocol, on-disk metadata format, or cross-platform FFI contracts.

Report suspected security vulnerabilities privately through [SECURITY.md](SECURITY.md), and follow [CODE_OF_CONDUCT.md](CODE_OF_CONDUCT.md) in all discussions.

---

## Workspace Map (11 Pure-Rust Crates + Native Surfaces)

| Path | Role | Key Entry Points |
| --- | --- | --- |
| [`crates/s3-hive`](crates/s3-hive) | Primary CLI binary (`s3-hive`) for Cargo, Homebrew, and Docker | `src/main.rs` |
| [`crates/s3-fly-core`](crates/s3-fly-core) | `GF(2^8)` Reed–Solomon & LRC, FastCDC dedup, AES-256-GCM / Argon2id Vault, Shamir recovery, SigV4, HRW placement, QR encoder | `src/erasure.rs`, `src/lrc.rs`, `src/dedup.rs`, `src/crypto.rs`, `src/placement.rs`, `src/durability.rs`, `src/qr.rs`, `src/security.rs` |
| [`crates/s3-fly-storage`](crates/s3-fly-storage) | Atomic disk shard store, causal orphan GC, `redb` catalog + HLC CRDT merge, WORM snapshots | `src/metadata.rs`, `src/v3_store.rs` |
| [`crates/s3-fly-immune`](crates/s3-fly-immune) | Peer trust decay, Byzantine quarantine, adaptive rate limiter, Ransomware Mass-Delete Shield | `src/lib.rs` |
| [`crates/s3-fly-cortex`](crates/s3-fly-cortex) | Multi-objective storage optimizer and contextual UCB1 bandit | `src/lib.rs` |
| [`crates/s3-fly-swarm`](crates/s3-fly-swarm) | `HiveOrganism`, `iroh` QUIC P2P (`s3-hive/p2p/2`), LAN discovery, `PeerBackend::S3Witness`, 3-way folder sync | `src/organism.rs`, `src/p2p.rs`, `src/dht.rs`, `src/groups.rs` |
| [`crates/s3-fly-sim`](crates/s3-fly-sim) | Deterministic 224-node discrete-event fault simulator (`ChaCha8Rng`) | `src/lib.rs` |
| [`crates/s3-fly-server`](crates/s3-fly-server) | Axum 0.8 S3 REST XML API, `/_fly/*` control plane, CLI args, embedded Web PWA (`/ui`) | `src/router.rs`, `src/xml.rs`, `src/cli.rs`, `src/web_auth.rs`, `src/web_ui.html` |
| [`crates/s3-fly-desktop`](crates/s3-fly-desktop) | Pure-Rust GPUI desktop app (Metal / Vulkan / DX11) | `src/main.rs`, `src/views.rs`, `src/everyday_views.rs`, `src/theme.rs`, `src/hive_canvas.rs` |
| [`crates/s3-fly-android`](crates/s3-fly-android) & [`android/`](android/) | Embedded Rust JNI shared library + native Kotlin/Compose app | `crates/s3-fly-android/src/lib.rs`, [`android/README.md`](android/README.md) |
| [`crates/s3-fly-ios`](crates/s3-fly-ios) & [`ios/`](ios/) | Embedded Rust C-FFI staticlib + native SwiftUI app | `crates/s3-fly-ios/src/lib.rs`, [`ios/README.md`](ios/README.md) |
| [`formal/`](formal/) | Zero-`sorry` Lean 4 formal proofs for HLC CRDT, causal GC/WORM, LRC XOR, and quorum safety | [`formal/README.md`](formal/README.md) |
| [`docs/`](docs/) | Architecture notes, GPUI design language, ecosystem recipes, and GitHub Pages showcase site | `docs/ARCHITECTURE.md`, `docs/DESIGN_LANGUAGE.md`, `docs/recipes/`, `docs/index.html` |
| [`scripts/`](scripts/) | Reproducible benchmarks, S3 compatibility tests, and 5-container Docker chaos verification | `bench_and_chaos.sh`, `s3_compat_suite.sh`, `docker_e2e_test.py` |

Read [`docs/ARCHITECTURE.md`](docs/ARCHITECTURE.md) and [`PROTOCOL.md`](PROTOCOL.md) for deeper design and wire-protocol details.

---

## Build and Test

Install [stable Rust](https://rustup.rs/) and Git, then clone your fork and run the workspace checks from the repository root:

```sh
# 1. Core, storage, swarm, simulator, S3 HTTP API, and CLI tests
cargo test --locked -p s3-fly-core -p s3-fly-storage -p s3-fly-immune \
  -p s3-fly-cortex -p s3-fly-swarm -p s3-fly-sim -p s3-fly-server -p s3-hive

# 2. Mobile FFI crate tests
cargo test --locked -p s3-fly-android -p s3-fly-ios

# 3. GPUI desktop compile check (and Daylight WCAG AA contrast test)
cargo check --locked -p s3-fly-desktop
cargo test --locked -p s3-fly-desktop
```

### Area-Specific Verification

| Area | Command / Setup |
| --- | --- |
| **Clippy lint check** | `cargo clippy --locked -p s3-fly-core -p s3-fly-storage -p s3-fly-immune -p s3-fly-cortex -p s3-fly-swarm -p s3-fly-sim -p s3-fly-server -p s3-hive -p s3-fly-android -p s3-fly-ios --all-targets --no-deps -- -D warnings` |
| **Web PWA JS syntax** | Extract the `<script>` block in `crates/s3-fly-server/src/web_ui.html` and check it with `node --check`, or run `s3-hive --virtual-peers 9 --disable-iroh` and test `http://127.0.0.1:9000/ui`. |
| **Desktop app** | Install platform dependencies from [`.github/workflows/desktop-build.yml`](.github/workflows/desktop-build.yml) and run `cargo run --locked -p s3-fly-desktop`. |
| **S3 compatibility** | `./scripts/s3_compat_suite.sh` (runs `aws`, `rclone`, `restic`, and degraded `RS(6,4)` checks). |
| **Benchmarks & chaos** | `./scripts/bench_and_chaos.sh` (throughput, p99 latency, RSS, 4-node crash, 2-shard bit-rot heal). |
| **5-node Docker chaos** | Start the disposable cluster from [README.md](README.md#2-live-5-node-multi-zone-docker-cluster--22-check-e2e-chaos-suite) and run `python3 scripts/docker_e2e_test.py`. |
| **Lean 4 formal proofs** | Follow [`formal/README.md`](formal/README.md) and run `cd formal && lake build`. |
| **Android / iOS** | Follow [`android/README.md`](android/README.md) or [`ios/README.md`](ios/README.md). |
| **GitHub Pages (`docs/`)** | Run `python3 -m http.server --bind 127.0.0.1 --directory docs 8080` and open `http://127.0.0.1:8080/`. |

---

## Good First Issues

These starter tasks are intentionally scoped to a single crate, document, or script so you can ship a clean first PR without needing to modify the P2P wire protocol or on-disk storage format. Comment on an existing issue (or open a short one before starting larger changes) to avoid duplicate effort.

### 1. Rust Core (`crates/s3-fly-core`)

1. **Expand pre-compressed media & archive skip heuristics in FastCDC (`dedup.rs`)**
   - **Where**: [`crates/s3-fly-core/src/dedup.rs`](crates/s3-fly-core/src/dedup.rs) (`is_likely_compressible`, `compress_before_encrypt`)
   - **Goal**: Add case-insensitive extension and MIME skip rules for modern already-compressed formats (for example `.avif`, `.jxl`, `.heif`, `.opus`, `.parquet`, `.zst`, `.br`, `.7z`, `.apk`, `.ipa`) so uploads avoid wasting CPU on zlib before AES-256-GCM encryption.
   - **Verify**: `cargo test --locked -p s3-fly-core dedup`

2. **Add a compact Unicode terminal QR renderer (`qr.rs`)**
   - **Where**: [`crates/s3-fly-core/src/qr.rs`](crates/s3-fly-core/src/qr.rs) (`QrMatrix`)
   - **Goal**: `QrMatrix` currently provides `encode_bytes`, `get`, and `to_svg`. Add a pure-Rust `to_terminal_utf8(&self) -> String` method using Unicode half-block characters (`▀`, `▄`, `█`, space) and a 1-module quiet zone so headless CLI operators can scan device-pairing QR codes over SSH.
   - **Verify**: `cargo test --locked -p s3-fly-core qr`

3. **Add boundary & degenerate-input tests for HRW placement and durability math (`placement.rs`, `durability.rs`)**
   - **Where**: [`crates/s3-fly-core/src/placement.rs`](crates/s3-fly-core/src/placement.rs) (`select_placement_nodes`, `select_availability_aware_nodes`) and [`crates/s3-fly-core/src/durability.rs`](crates/s3-fly-core/src/durability.rs) (`evaluate_poisson_binomial_read_availability`, `recommend_profile`)
   - **Goal**: Add unit tests covering edge cases such as `count == 0`, all-`ClientOnly` peers, single-zone clusters, extreme `mttr_hours`, and `0.0` / `1.0` online probabilities, asserting no NaNs, panics, or duplicate host selections.
   - **Verify**: `cargo test --locked -p s3-fly-core`

### 2. Web PWA, GPUI Desktop & GitHub Pages (`web_ui.html`, `s3-fly-desktop`, `docs/`)

4. **Add a `?` keyboard shortcuts cheat-sheet modal & `j`/`k` row navigation in the Web PWA**
   - **Where**: [`crates/s3-fly-server/src/web_ui.html`](crates/s3-fly-server/src/web_ui.html) (around the global `keydown` handler)
   - **Goal**: Extend the existing `Cmd+K` / `Ctrl+K` and `Escape` bindings with an accessible `role="dialog"` shortcut reference modal triggered by `?`, plus `j`/`k`/`Enter` navigation over visible file rows (ignoring keystrokes while focus is inside `<input>`, `<textarea>`, or `<select>`).
   - **Verify**: Run `node --check` on the inline `<script>`, run `cargo test --locked -p s3-fly-server`, and verify light/dark mode + keyboard focus rings in a browser at `http://127.0.0.1:9000/ui`.

5. **Build a zero-backend interactive Web UI sandbox tour linked from `docs/index.html`**
   - **Where**: [`docs/index.html`](docs/index.html), [`docs/site.css`](docs/site.css), [`docs/site.js`](docs/site.js) (or a standalone `docs/tour.html`)
   - **Goal**: Let visitors explore the 3 privacy lanes (`Common`, `Private Vault`, `Local Only`), simulated `RS(6,4)` shard placement, and 4-node failure recovery right in GitHub Pages without running a local server.
   - **Verify**: Preview locally with `python3 -m http.server --bind 127.0.0.1 --directory docs 8080` at desktop and mobile (`375px`) viewports, checking keyboard navigation and `:focus-visible` states.

### 3. Ecosystem Recipes & Packaging Docs (`docs/recipes/`, `desktop/`)

6. **Add a tested backup or sync recipe under `docs/recipes/`**
   - **Where**: [`docs/recipes/README.md`](docs/recipes/README.md) and a new markdown guide alongside [`restic-kopia-backups.md`](docs/recipes/restic-kopia-backups.md) and [`immich-nextcloud-s3.md`](docs/recipes/immich-nextcloud-s3.md)
   - **Goal**: Write an end-to-end, redacted configuration guide for **Duplicati**, **Velero** (Kubernetes backups), **Synology Hyper Backup**, or **rclone bisync**, including the `AWS_REQUEST_CHECKSUM_CALCULATION=when_required` note for AWS SDK v2 clients and non-loopback credential reminders.
   - **Verify**: Test the commands against a disposable local `s3-hive --virtual-peers 9 --disable-iroh` instance and link the new guide from `docs/recipes/README.md`.

7. **Document macOS `.app` notarization & Windows Authenticode code signing**
   - **Where**: [`desktop/macos/build_macos_app.sh`](desktop/macos/build_macos_app.sh), [`desktop/windows/build_windows_packages.ps1`](desktop/windows/build_windows_packages.ps1), and a short signing guide under `desktop/`
   - **Goal**: Document the exact environment variables and optional CI steps for Apple Developer ID `codesign` + `xcrun notarytool` and Windows `signtool` / Azure Trusted Signing without breaking unsigned community builds.
   - **Verify**: Confirm existing unsigned packaging scripts still syntax-check (`bash -n desktop/macos/build_macos_app.sh`).

### 4. Verification Scripts & Formal Proofs (`scripts/`, `formal/`)

8. **Add `--json` output mode to `scripts/bench_and_chaos.sh`**
   - **Where**: [`scripts/bench_and_chaos.sh`](scripts/bench_and_chaos.sh)
   - **Goal**: Add an optional `--json <path>` flag that emits structured throughput, p99 latency, peak RSS, and fault-injection pass/fail fields so contributors can compare benchmark runs across branches with `jq`.
   - **Verify**: `bash -n scripts/bench_and_chaos.sh` and `./scripts/bench_and_chaos.sh --json /tmp/s3hive-bench.json`.

9. **Add `--only <check>` filtering and per-check timing summary to `scripts/docker_e2e_test.py`**
   - **Where**: [`scripts/docker_e2e_test.py`](scripts/docker_e2e_test.py)
   - **Goal**: Add standard-library `argparse` options (`--list`, `--only <pattern>`) and print a concise duration summary at the end so contributors iterating on one distributed scenario don't need to re-run all 22 checks every time.
   - **Verify**: `python3 -m py_compile scripts/docker_e2e_test.py` and `python3 scripts/docker_e2e_test.py --list`.

10. **Extend `scripts/s3_compat_suite.sh` or Lean 4 formal proofs (`formal/S3HiveFormal/`)**
    - **Where**: [`scripts/s3_compat_suite.sh`](scripts/s3_compat_suite.sh) or [`formal/S3HiveFormal/`](formal/S3HiveFormal/)
    - **Goal**: Add optional MinIO Client (`mc`) / `s5cmd` smoke checks and a `--keep-logs` debug flag to `s3_compat_suite.sh`, **or** add zero-`sorry` Lean 4 theorems (e.g., Shamir `(t, n)` threshold bounds or `FastCdcConfig` window invariants) to `formal/S3HiveFormal/`.
    - **Verify**: `bash -n scripts/s3_compat_suite.sh` (or `cd formal && lake build && ! rg -n '\b(sorry|admit|axiom)\b' S3HiveFormal/`).

---

## UI & Design Guidelines

- **GPUI Desktop (`crates/s3-fly-desktop`)**: Follow [`docs/DESIGN_LANGUAGE.md`](docs/DESIGN_LANGUAGE.md). Every `flex_1()` card, column, and text wrapper must declare `.min_w_0()` and `.overflow_hidden()` to prevent horizontal clipping, and Daylight tokens must pass `cargo test --locked -p s3-fly-desktop` (`>= 4.5:1` WCAG AA contrast).
- **Web PWA (`web_ui.html`) & Docs Site (`docs/`)**: Keep controls responsive down to `375px`, preserve semantic HTML / ARIA roles (`role="dialog"`, `aria-live`), and ensure every interactive link or button shows a clear `:focus-visible` indicator in both light and dark modes.

---

## Open a Pull Request

1. Base your branch on `main` (`git fetch origin && git checkout -b <type>/<short-slug> origin/main`).
2. Keep commits focused with clear messages (for example `feat(core): ...`, `fix(server): ...`, `docs(recipes): ...`).
3. Run the verification commands above before pushing, and list the exact commands you ran in your PR description.
4. Include before/after screenshots for UI changes, and explain any migration impact if you touch on-disk metadata, S3 XML responses, or the `s3-hive/p2p/2` wire protocol.
5. Use disposable test data and redact credentials, secret keys, private file names, and real device identifiers from logs and examples.
