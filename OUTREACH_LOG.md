# S3-Hive Contributor Outreach Log

## Cadence & Quality Guardrails
- **Minimum Cooldown**: Wait at least **7 days** between posts to Reddit, or wait until a meaningful user-visible release/UI milestone ships.
- **No Spam / No Automation Evasion**: Never post daily, never cross-post identical copy simultaneously, and always tailor each post to the subreddit's rules and technical audience.
- **Goal**: Attract thoughtful Rust, distributed-systems, homelab, and UI/UX contributors with concrete starter tasks.

---

## Outreach History
| Date (UTC) | Subreddit | Account | Title / Link | Notes |
| --- | --- | --- | --- | --- |
| `2026-12-08` | `r/coolgithubprojects` | `u/Jazzlike_Society4084` | [S3-Hive: Open-source, peer-to-peer S3-compatible storage in Rust (RS(6,4), iroh QUIC, tested with aws s3, rclone, and restic)](https://www.reddit.com/r/coolgithubprojects/comments/1yfrbpm/s3hive_opensource_peertopeer_s3compatible_storage/) | Live post |
| `2026-12-08` | `r/SideProject` | `u/Jazzlike_Society4084` | [Built an experimental P2P S3 storage pool in Rust so spare laptops and a NAS can act like your own mini-S3 (MIT, looking for feedback)](https://www.reddit.com/r/SideProject/comments/1yfrhix/built_an_experimental_p2p_s3_storage_pool_in_rust/) | Live post |

- **Active 7-Day Cooldown**: Last live Reddit posts went out on **`2026-12-08`**. Do **not** post to Reddit again before **`2026-12-15`** unless a major user-visible release/UI milestone ships. When eligible, publish Draft #1 to **one** fresh community (`r/rust` or `r/selfhosted`, never repeating `r/SideProject` or `r/coolgithubprojects`).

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
