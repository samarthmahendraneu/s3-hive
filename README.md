<div align="center">

# S3-Hive: Bio-Distributed Object Storage in Pure Rust

**Pool the computers and drives you already own into an S3-compatible object store.**

[![Latest Release](https://img.shields.io/github/v/release/samarthmahendraneu/s3-hive?style=flat-square&label=Release&color=D2FF00&labelColor=1E231A)](https://github.com/samarthmahendraneu/s3-hive/releases/latest)
[![Rust core](https://img.shields.io/badge/Core-Rust-D2FF00?style=flat-square&labelColor=1E231A&logo=rust)](Cargo.toml)
[![MIT license](https://img.shields.io/badge/License-MIT-DCE0D5?style=flat-square&labelColor=1E231A)](LICENSE)
[![Protocol](https://img.shields.io/badge/Protocol-v2_Binary_QUIC_%2B_S3_XML-DCE0D5?style=flat-square&labelColor=1E231A)](PROTOCOL.md)
[![Book](https://img.shields.io/badge/Engineering_Book-216_Page_PDF-DCE0D5?style=flat-square&labelColor=1E231A)](docs/book/S3-Hive-Bio-Distributed-Object-Storage.pdf)
[![Diagrams](https://img.shields.io/badge/Visuals-Excalidraw_v2_%2B_Animated_GIFs-DCE0D5?style=flat-square&labelColor=1E231A)](docs/diagrams/)
[![UI](https://img.shields.io/badge/Desktop_%2B_Web-GPUI_Metal_%2B_Apple_HIG_PWA-DCE0D5?style=flat-square&labelColor=1E231A)](crates/s3-fly-desktop/)

[Download installers](https://github.com/samarthmahendraneu/s3-hive/releases/latest) · [Project site](https://samarthmahendraneu.github.io/s3-hive/) · [Try it locally](#try-it-locally) · [Contributing](CONTRIBUTING.md) · [Report a vulnerability](SECURITY.md)

<img src="docs/assets/editorial/hardware-mesh.jpg" alt="A laptop, desktop, NAS, phone, and vault appliance linked by lime signal paths" width="880" />

*A peer-to-peer storage swarm with Reed–Solomon repair, encrypted Private Vault files, and optional offsite Cloud Witnesses.*

</div>

---

## Download

Grab one-click installers directly from **[GitHub Releases](https://github.com/samarthmahendraneu/s3-hive/releases/latest)** (public downloads, no GitHub account required):

| Platform | Package | Notes |
|---|---|---|
| **macOS (Apple Silicon)** | [`S3-Hive-macOS-arm64.zip`](https://github.com/samarthmahendraneu/s3-hive/releases/latest) | Unzip and move `S3-Hive.app` to Applications |
| **Linux (x86_64)** | [`.deb` package / `.tar.gz`](https://github.com/samarthmahendraneu/s3-hive/releases/latest) | Includes `s3-fly-desktop` GUI + `s3-fly-node` CLI |
| **Windows (x86_64)** | [Setup `.exe` / Portable `.zip`](https://github.com/samarthmahendraneu/s3-hive/releases/latest) | Native DirectX 11 app + `s3-fly-node.exe` |
| **Android** | [`S3Hive-Android-0.1.0.apk`](https://github.com/samarthmahendraneu/s3-hive/releases/latest) | Signed release APK for in-place upgrades |
| **iOS / iPadOS** | [`S3HiveApp-unsigned.ipa` + `XCFramework`](https://github.com/samarthmahendraneu/s3-hive/releases/latest) | Sideload via AltStore / SideStore / Sideloadly ([iOS guide](ios/README.md)) |

Every release includes `SHA256SUMS.txt` so you can verify downloads locally with `sha256sum -c SHA256SUMS.txt`.

### Verify a single downloaded installer

`SHA256SUMS.txt` lists every artifact in the release. If you downloaded only one file, checking the whole manifest reports the other platforms' files as missing — verify just your file's line instead. Download `SHA256SUMS.txt` into the same folder as your installer, substitute your file's name for the example below, and run:

**Linux**

```bash
grep 'S3-Hive-Setup-0.1.0-x64.exe$' SHA256SUMS.txt | sha256sum -c -
# S3-Hive-Setup-0.1.0-x64.exe: OK
```

**macOS**

```bash
grep 'S3-Hive-Setup-0.1.0-x64.exe$' SHA256SUMS.txt | shasum -a 256 -c -
```

**Windows PowerShell**

```powershell
$expected = (Select-String -Path SHA256SUMS.txt -Pattern 'S3-Hive-Setup-0\.1\.0-x64\.exe$').Line.Split(' ')[0]
$actual = (Get-FileHash .\S3-Hive-Setup-0.1.0-x64.exe -Algorithm SHA256).Hash.ToLower()
$actual -eq $expected  # True means verified
```

If you downloaded all artifacts, the whole-directory check (`sha256sum -c SHA256SUMS.txt` on Linux) verifies every file in the manifest.

## Try it locally

With [stable Rust](https://rustup.rs/) and a system linker installed, start a headless demo from a fresh clone.

```sh
git clone https://github.com/samarthmahendraneu/s3-hive.git
cd s3-hive
cargo run --locked -p s3-fly-server --bin s3-fly-node -- --disable-iroh --virtual-peers 9
```

The demo runs nine virtual peers on your machine. Open the Web UI and upload a test file. [Local Web UI](http://127.0.0.1:9000/ui)

For a demo with separate containers, use the [five-node Docker setup](#2-live-5-node-multi-zone-docker-cluster--22-check-e2e-chaos-suite).

Nightly branch builds are also archived on the [GitHub Actions](https://github.com/samarthmahendraneu/s3-hive/actions) tab if you want to test an untagged commit before the next release.

## Why S3-Hive?

Saving personal or team files usually leaves you stuck between two frustrating choices. You can pay monthly rent to a cloud giant forever while they hold your metadata and index your files, or you can trust a single external USB drive and hope coffee, disk corruption, or ransomware never catches up with you.

**S3-Hive** gives you a third path. Inspired by how a honeybee colony stores food, repairs broken cells, and defends itself with **no central boss**, S3-Hive pools the hardware you already own into a self-healing, S3-compatible swarm with a separate encrypted Private Vault. It comes with a **pure-Rust Apple Metal desktop app** (`GPUI`, zero Electron), a built-in **Apple HIG Daylight and Dark Web PWA**, **Dropbox-style local folder sync**, and drop-in support for `aws s3`, `restic`, and `rclone`.

| Capability | How S3-Hive Does It | What You Get |
|---|---|---|
| **Striped Reed-Solomon `RS(k,m)`** | Splits files into **4 MiB** stripes over `GF(2⁸)` (`RS(6,4)` default = `1.67×` disk overhead, survives any **4** simultaneous losses) with BLAKE3 Merkle roots | HTTP `206` range reads reconstruct only the stripes that cover the requested bytes |
| **Honest Durability Math** | Reports both theoretical IID Markov nines and realistic correlated-failure `effective_durability_nines` using exact **Poisson-Binomial DP** | Clear warnings (`quorum_warning`) whenever sleeping laptops or single-house power risks threaten your files |
| **Three storage scopes** | Per-file `Common`, `PrivateVault` (**16-word 128-bit Argon2id** encrypted *before* sharding), and `LocalOnly` lanes, plus forward-secret `key_epoch` rotation | Private Vault peers store opaque shards and key aliases. Guests can access shared Common files |
| **Encrypted S3 Cloud Witness** | `PeerBackend::S3Witness` talks genuine **AWS SigV4** (`AWS4-HMAC-SHA256`) to Backblaze B2, Cloudflare R2, AWS S3, or MinIO | Keeps quorum alive when laptops close their lids and adds an offsite failure zone for pennies a month |
| **NAT-Traversing P2P (`iroh` QUIC v2)** | `iroh 1.6` mutual Ed25519 QUIC hole-punching, `SH\x02\x00` binary `postcard` frames (`ALPN: s3-hive/p2p/2`), LAN UDP multicast discovery, and `X-Hive-Auth` BLAKE3 MACs | Macs and NAS boxes sync smoothly across home routers and continents with less than `1.02×` framing overhead |
| **Hardware Empathy & Youth Migration** | Live OS probes (`df -k`, `pmset`/sysfs, `boottime`, NVMe SMART wear), weighted HRW (`-w / ln u`), and `ClientOnly` mode for phones | Automatically moves shards off aging (`≥ 4 yr`), worn (`≥ 75%` SMART), or nearly full (`≥ 90%`) drives onto newer Macs and NAS servers |
| **Adaptive Immune & AI Cortex** | BLAKE3 bit-rot quarantine, LEDBAT-paced Macrophage healing, Ransomware Mass-Delete Shield (`DeleteMarkers`), and an online **UCB1 Bandit** with automatic rollback | Blocks corrupt peers, turns mass-delete storms into recoverable versions, and tunes cache/hedging automatically |
| **3-Way Bidirectional Folder Sync** | `FolderSyncManager` 5-second loop with a 3-way BLAKE3 ledger (`folder_sync.json`), atomic `.tmp → fsync → rename` writes, and `.sync-conflict` copies | Conflict copies preserve both edits when two machines modify the same tracked file offline |
| **Everyday, Standard & Pro UIs** | Unified **Apple HIG Daylight** plus toggleable Dark Studio across both the **Rust GPUI 60 FPS Metal Desktop** and the zero-CDN **Web PWA** | Clean and jargon-free for family members in *Everyday*, with a full 3D Hive, AI Cortex, Immune lab, and S3 console in *Pro* |

---

## Animated Architecture in Motion

> Every diagram in S3-Hive draws **real physical hardware** (MacBook Pro, Mac Studio, 4-Bay Linux NAS, iPhone, and Encrypted Cloud Witness) instead of plain boxes.

<table>
  <tr>
    <td width="50%" align="center">
      <b>1. Striped RS(6,4) Scatter &amp; Macrophage Self-Healing</b><br/><br/>
      <picture>
        <source media="(prefers-reduced-motion: reduce)" srcset="docs/diagrams/animated/anim-reed-solomon-healing.png" />
        <img src="docs/diagrams/animated/anim-reed-solomon-healing.gif" alt="Reed-Solomon Self-Healing Animation" width="100%" />
      </picture>
    </td>
    <td width="50%" align="center">
      <b>2. Hedged Speculative Quorum Read (Straggler Cancellation)</b><br/><br/>
      <picture>
        <source media="(prefers-reduced-motion: reduce)" srcset="docs/diagrams/animated/anim-hedged-quorum-read.png" />
        <img src="docs/diagrams/animated/anim-hedged-quorum-read.gif" alt="Hedged Quorum Read Animation" width="100%" />
      </picture>
    </td>
  </tr>
  <tr>
    <td width="50%" align="center">
      <b>3. Three Privacy Lanes: Member vs. Pollinator Guest Isolation</b><br/><br/>
      <picture>
        <source media="(prefers-reduced-motion: reduce)" srcset="docs/diagrams/animated/anim-three-lanes-privacy.png" />
        <img src="docs/diagrams/animated/anim-three-lanes-privacy.gif" alt="Three Privacy Lanes Animation" width="100%" />
      </picture>
    </td>
    <td width="50%" align="center">
      <b>4. 3-Way BLAKE3 Bidirectional Folder Sync &amp; Conflict Safety</b><br/><br/>
      <picture>
        <source media="(prefers-reduced-motion: reduce)" srcset="docs/diagrams/animated/anim-folder-sync.png" />
        <img src="docs/diagrams/animated/anim-folder-sync.gif" alt="Bidirectional Folder Sync Animation" width="100%" />
      </picture>
    </td>
  </tr>
</table>

---

## Read the Book (Conversational O'Reilly-Style PDF)

<table>
  <tr>
    <td width="270" align="center" valign="top">
      <a href="docs/book/S3-Hive-Bio-Distributed-Object-Storage.pdf">
        <img src="docs/assets/editorial/book-study.jpg" alt="A honeybee resting on a machined hexagonal lattice" width="230" />
      </a>
      <br/><br/>
      <a href="docs/book/S3-Hive-Bio-Distributed-Object-Storage.pdf">
        <b>Download Full 216-Page PDF (10.6 MB)</b>
      </a>
      <br/>
      <sub><i>US Trade Edition · 216 Pages · 15 Chapters + 4 Appendices · 20 Figures · Clickable Bookmarks</i></sub>
    </td>
    <td valign="top">
      <h3><i>Designing Bio-Distributed Object Storage: Inside S3-Hive</i></h3>
      <p>A readable, story-driven engineering book written so both curious beginners and seasoned Rust developers can enjoy it cover to cover. Every topic opens with a plain-English mental model and everyday analogy before walking straight into the real Rust structs, equations, wire diagrams, and quantitative charts from the Rust workspace.</p>
      <ul>
        <li><b>Part I: Foundations (Ch. 1 to 4).</b> Leaderless beehive design, Galois Field <code>GF(2⁸)</code> and 4 MiB striped Reed-Solomon with O(1) video seeking, honest correlated-failure Markov and Poisson-Binomial math, crash-safe <code>fsync</code> disks, ACID <code>redb</code>, HLC CRDTs, and safe Orphan GC.</li>
        <li><b>Part II: Cryptography &amp; Swarms (Ch. 5 to 8).</b> Three strict privacy lanes, 16-word Argon2id vaults, sealed <code>0600</code> keystores, BitTorrent-style <code>MetadataTorrent</code> and Pollinator guest passes, forward-secret key epoch rotation, <code>iroh</code> QUIC v2 binary framing, and zero-knowledge S3 Cloud Witnesses.</li>
        <li><b>Part III: Biological Intelligence (Ch. 9 to 12).</b> Weighted Rendezvous placement (<code>-w / ln u</code>), hedged speculative quorum reads, viral mitosis, live OS hardware probing and Youth Migration, Byzantine quarantine, LEDBAT Macrophages, the Ransomware Shield, and online UCB1 bandit tuning.</li>
        <li><b>Part IV &amp; Appendices (Ch. 13 to 15, App. A to D).</b> 3-way BLAKE3 local folder sync, full S3 REST XML gateway, pure-Rust 60 FPS GPUI Apple Metal architecture, <b>S3-Hive v3 adaptive storage</b> (availability-aware placement, Azure-style LRC, vault-scoped FastCDC dedup, constrained multi-objective optimization, WORM snapshots, Shamir threshold recovery, Proof of Retrievability, and the 224-node deterministic simulation lab), plus complete API reference, Docker chaos playbook, threat model, and glossary.</li>
      </ul>
    </td>
  </tr>
</table>

---

## Editable Excalidraw & Vector Architecture Diagrams

All **8 system architecture diagrams** come both as crisp, infinitely scalable SVGs and as **editable `.excalidraw` v2 source files** you can open and customize directly in [excalidraw.com](https://excalidraw.com) or VS Code.

### System Overview: Real Multi-Zone Hardware Mesh
<img src="docs/diagrams/01-system-architecture.svg" alt="S3-Hive System Architecture" width="100%" />

<details>
<summary><b>Browse all 8 Realistic-Hardware Architecture Diagrams (SVG + Editable Excalidraw Sources)</b></summary>

| # | Architecture View | Editable Source |
|---|---|---|
| 1 | **Bio-Distributed Hardware Mesh** (Clients, S3 Engine, Multi-Zone Devices & Cloud Witness) | [`01-system-architecture.excalidraw`](docs/diagrams/01-system-architecture.excalidraw) · [`SVG`](docs/diagrams/01-system-architecture.svg) |
| 2 | **4 MiB Striped Reed-Solomon `RS(6,4)` & O(1) HTTP 206 Seeking** | [`02-striped-reed-solomon.excalidraw`](docs/diagrams/02-striped-reed-solomon.excalidraw) · [`SVG`](docs/diagrams/02-striped-reed-solomon.svg) |
| 3 | **Three Strict Privacy Lanes** (`Common` vs. `PrivateVault` vs. `LocalOnly`) | [`03-three-privacy-lanes.excalidraw`](docs/diagrams/03-three-privacy-lanes.excalidraw) · [`SVG`](docs/diagrams/03-three-privacy-lanes.svg) |
| 4 | **Cryptographic Key Hierarchy, Argon2id & Sealed `0600` Keystore** | [`04-crypto-key-hierarchy.excalidraw`](docs/diagrams/04-crypto-key-hierarchy.excalidraw) · [`SVG`](docs/diagrams/04-crypto-key-hierarchy.svg) |
| 5 | **Pheromone Routing, Hedged Quorum Reads & UCB1 AI Cortex** | [`05-hedged-reads-and-cortex.excalidraw`](docs/diagrams/05-hedged-reads-and-cortex.excalidraw) · [`SVG`](docs/diagrams/05-hedged-reads-and-cortex.svg) |
| 6 | **Adaptive Immune Defense, Bit-Rot Quarantine & LEDBAT Healing** | [`06-immune-and-healing.excalidraw`](docs/diagrams/06-immune-and-healing.excalidraw) · [`SVG`](docs/diagrams/06-immune-and-healing.svg) |
| 7 | **Live OS Hardware Telemetry, Youth Migration & Cloud Witness Quorum** | [`07-cloud-witness-and-youth-migration.excalidraw`](docs/diagrams/07-cloud-witness-and-youth-migration.excalidraw) · [`SVG`](docs/diagrams/07-cloud-witness-and-youth-migration.svg) |
| 8 | **Bidirectional 3-Way BLAKE3 Folder Sync & `iroh` QUIC v2 Wire Framing** | [`08-bidirectional-folder-sync-and-p2p.excalidraw`](docs/diagrams/08-bidirectional-folder-sync-and-p2p.excalidraw) · [`SVG`](docs/diagrams/08-bidirectional-folder-sync-and-p2p.svg) |

<br/>

<img src="docs/diagrams/02-striped-reed-solomon.svg" alt="Striped Reed-Solomon" width="100%" />
<br/>
<img src="docs/diagrams/03-three-privacy-lanes.svg" alt="Three Privacy Lanes" width="100%" />
<br/>
<img src="docs/diagrams/05-hedged-reads-and-cortex.svg" alt="Hedged Reads and AI Cortex" width="100%" />
<br/>
<img src="docs/diagrams/08-bidirectional-folder-sync-and-p2p.svg" alt="Folder Sync and iroh QUIC" width="100%" />

</details>

---

## Quick Start

### 1. Native Pure-Rust GPU Desktop Apps (macOS, Linux & Windows)

```bash
cargo run --locked -p s3-fly-desktop
```

This launches a native GPU-accelerated window (`Rust + GPUI 0.2.2`, zero Electron: Metal on macOS, Vulkan/Wayland/X11 on Linux, DirectX 11 on Windows) with an `iroh` QUIC P2P endpoint, S3 REST XML API on `http://127.0.0.1:9000`, and a matching Web PWA at `http://127.0.0.1:9000/ui`. You can switch anytime between **Everyday** (a calm personal drive with zero jargon), **Standard** (family cloud plus live 3D Hive), and **Pro** (AI Cortex, Immune chaos controls, and S3 API tools).

GitHub Actions builds desktop packages and native mobile apps.

- **Linux**: `.deb` package + portable `.tar.gz` via [`desktop/linux/build_linux_packages.sh`](desktop/linux/build_linux_packages.sh) & [`.github/workflows/desktop-build.yml`](.github/workflows/desktop-build.yml)
- **Windows**: Inno Setup `.exe` installer + portable `.zip` via [`desktop/windows/build_windows_packages.ps1`](desktop/windows/build_windows_packages.ps1) & [`.github/workflows/desktop-build.yml`](.github/workflows/desktop-build.yml)
- **macOS**: `S3-Hive.app` bundle via [`desktop/macos/build_macos_app.sh`](desktop/macos/build_macos_app.sh)
- **Android**: Native Kotlin + Jetpack Compose `.apk` with embedded pure-Rust JNI (`crates/s3-fly-android`) via [`android/README.md`](android/README.md) & [`.github/workflows/android-build.yml`](.github/workflows/android-build.yml)
- **iOS / iPadOS**: Unsigned SwiftUI `.ipa` with embedded Rust XCFramework by default (`crates/s3-fly-ios`) via [`ios/README.md`](ios/README.md) & [`.github/workflows/ios-build.yml`](.github/workflows/ios-build.yml)

### 2. Live 5-Node Multi-Zone Docker Cluster + 22-Check E2E Chaos Suite

Start 5 real networked containers across `az-1` through `az-5` (`RS(3,2)`, mixing Mac Studio, MacBook M4, Linux NAS, Cloud Witness, and Aging 6.5-year PC hardware profiles):

```bash
export S3_HIVE_WEB_PASSCODE="$(openssl rand -hex 16)"
docker compose up -d --build
# Open the Web UI in your browser:
open http://127.0.0.1:9101/ui

# Run the live 22-check E2E verification and chaos suite
# (cross-container RS scatter, SigV4 auth, live node kill, disk bit-rot healing,
#  S3 Cloud Witness offload, 3-way folder sync .sync-conflict, orphan shard GC):
python3 scripts/docker_e2e_test.py
```

Sign in with the value of `S3_HIVE_WEB_PASSCODE`. Set the same environment variable before starting a headless node to enable Web UI owner access from another device.

### 3. Drop-In AWS CLI v2, Restic & Rclone Integration

S3 SigV4 authentication is **required by default** (`docker-compose.yml` binds demo ports strictly to `127.0.0.1` and uses explicit demo credentials):

```bash
export AWS_ACCESS_KEY_ID=s3hive-demo-access-key
export AWS_SECRET_ACCESS_KEY=s3hive-demo-secret-key
export AWS_DEFAULT_REGION=us-east-1
export AWS_REQUEST_CHECKSUM_CALCULATION=when_required

# AWS CLI v2 (authentic AWS4-HMAC-SHA256 SigV4 signing)
aws --endpoint-url http://127.0.0.1:9101 s3 mb s3://family-cloud
printf 'Hello from S3-Hive\n' | aws --endpoint-url http://127.0.0.1:9101 s3 cp - s3://family-cloud/hello.txt
aws --endpoint-url http://127.0.0.1:9101 s3 cp s3://family-cloud/hello.txt -

# Restic encrypted snapshots directly into S3-Hive
aws --endpoint-url http://127.0.0.1:9101 s3 mb s3://dna-backups
restic -r s3:http://127.0.0.1:9101/dna-backups init
restic -r s3:http://127.0.0.1:9101/dna-backups backup ~/Documents

# Rclone round trip (verified with rclone v1.76.0 against the Docker demo)
# Configure a named remote once (the endpoint's `http://` colon breaks the
# on-the-fly `:s3,...:` string form):
rclone config create s3hive s3 \
  provider=Other \
  endpoint=http://127.0.0.1:9101 \
  access_key_id=s3hive-demo-access-key \
  secret_access_key=s3hive-demo-secret-key \
  region=us-east-1

printf 'Hello from rclone + S3-Hive round trip!\n' > /tmp/hello.txt
rclone mkdir s3hive:rclone-demo
rclone copyto /tmp/hello.txt s3hive:rclone-demo/hello.txt
rclone copyto s3hive:rclone-demo/hello.txt /tmp/hello-download.txt
cmp /tmp/hello.txt /tmp/hello-download.txt && echo "rclone round trip OK"

# Then sync or mount with the same remote, e.g. `rclone sync ./folder s3hive:rclone-demo`
rclone lsd s3hive:
```

### 4. Attach an Encrypted S3 Cloud Witness & Local Folder Sync

`s3-fly-node` binds `127.0.0.1:9000` with S3 SigV4 authentication enabled by default. Keep the HTTP listener behind a trusted network boundary. The Web UI and control routes are outside the S3 authentication boundary. See the [protocol security boundaries](PROTOCOL.md#25-security-boundaries).

```bash
# Start a local headless node with an offsite witness and local folder sync
cargo run --locked -p s3-fly-server -- \
  --node-id mac-studio-01 \
  --bind 127.0.0.1:9000 \
  --zone home-studio \
  --data-dir ./.s3-fly-data \
  --access-key "prod-access-key-change-me" \
  --secret-key "prod-secret-key-change-me" \
  --cluster-secret "prod-cluster-secret-change-me" \
  --s3-witness "b2-offsite|https://s3.us-west-004.backblazeb2.com|my-opaque-shards|KEY|SECRET|us-west-004|offsite-b2" \
  --sync-folder "$HOME/Documents/FamilySync:family-cloud:common"
```

---

## S3-Hive v3 Adaptive Engine & 224-Node Deterministic Simulation Lab

Inspired by FoundationDB's deterministic simulation testing, `crates/s3-fly-sim` replays identical seeded fault schedules (`ChaCha8Rng` + virtual clock) across **224 heterogeneous nodes** (100 phones, 100 laptops, 20 NAS anchors, and 4 Cloud Witnesses) under 23 network partitions, 17 zone power outages, 3 permanent disk failures, 7 Byzantine peers, and ±4,500 ms clock skew:

<div align="center">
  <img src="docs/assets/benchmark-224-node.svg" alt="Seed 42 benchmark comparing read availability, repair traffic, and storage amplification across three storage strategies" width="600" />
</div>

| Architecture (`seed=42`, 15 simulated days) | Data Loss | Read Avail | 15-Day Repair Traffic | Storage Amp | p99 Latency | Energy/Day | Meta Errors |
|---|---:|---:|---:|---:|---:|---:|---:|
| **MeshHold-Style Replication (`3x`)** | `0.0000%` | `99.873%` | `3,034.3 GB` | `3.00x` | `7.2 ms` | `2,101 Wh` | `0` |
| **Static Reed-Solomon `RS(6,4)`** | `0.0000%` | `99.340%` | `5,804.8 GB` | `1.67x` | `12.8 ms` | `2,249 Wh` | `0` |
| **S3-Hive v3 Adaptive (Hybrid + LRC + Lazy + Dedup)** | **`0.0000%`** | **`99.959%`** | **`391.4 GB`** | **`1.20x`** | **`9.9 ms`** | **`1,960 Wh`** | **`0`** |

Run the seeded simulation with `cargo run --locked -p s3-fly-sim -- --seed 42`. For interactive experiments, explore the live **Interactive Erasure-Coding & Availability Simulator**, **Constrained Cortex Optimizer**, **Immutable WORM Snapshots**, **Shamir `(t, n)` Vault Recovery**, **Proof of Retrievability Auditor**, and **Dynamic Storage Roles (`Anchor` / `Mobile` / `Dormant` / `CloudWitness` / `EdgeCache` / `ClientOnly`)** inside the **Lab & SLA** tab in both the Web UI and native GPUI desktop app.

---

## Workspace Architecture (10 Pure-Rust Crates + Native iOS, Android, Linux, Windows & macOS Apps)

```text
crates/
├── s3-fly-core/      # GF(2^8) Reed-Solomon & Azure-style LRC(k,l,g), FastCDC vault-scoped dedup +
│                     # pre-encrypt compression, hybrid redundancy, AES-256-GCM, Argon2id 16-word Vault,
│                     # Shamir (t,n) recovery, Ed25519 SignedManifest, ReplayGuard, PoR, QuorumLog,
│                     # AWS SigV4, Poisson-Binomial availability-aware placement, dynamic StorageRole
├── s3-fly-storage/   # Crash-safe atomic DiskShardStore (65,536-bucket fanout + Causally Stable GC),
│                     # ACID redb catalog + HLC CRDT merge, WORM Immutable Snapshots, VaultDedupIndex
├── s3-fly-immune/    # Byzantine peer trust decay & quarantine, T-Cell adaptive token-bucket limiter,
│                     # 10s sliding-window Ransomware Mass-Delete Shield (auto-versioning DeleteMarkers)
├── s3-fly-cortex/    # Constrained multi-objective optimizer (min C_cloud + a*C_stor + b*C_energy + g*C_net)
│                     # with deterministic hard safety bounds + online contextual UCB1 bandit with rollback
├── s3-fly-swarm/     # HiveOrganism: availability-aware scatter, hybrid Rep/RS/LRC, risk-based lazy repair,
│                     # hedged quorum reads, LEDBAT Macrophage healing, Youth Migration, Viral Mitosis,
│                     # iroh QUIC v2 binary P2P, PeerBackend::S3Witness, 3-way BLAKE3 FolderSyncManager
├── s3-fly-sim/       # FoundationDB-style deterministic discrete-event simulator benchmarking 224-node
│                     # heterogeneous fleets across MeshHold 3x, Static RS(6,4), and S3-Hive v3 Adaptive
├── s3-fly-ios/       # Embedded pure-Rust C ABI staticlib (S3HiveCore.xcframework) for native iOS/iPadOS
├── s3-fly-android/   # Embedded pure-Rust JNI shared library (libs3_fly_android.so) for native Android
├── s3-fly-server/    # Axum 0.8 S3 REST XML API + /_fly/* & /_fly/v3/* Control APIs + /_peer/* Mesh RPC,
│                     # embedded Apple HIG Everyday/Standard/Pro Web PWA with live Lab & SLA simulator
└── s3-fly-desktop/   # Pure-Rust GPU-accelerated Desktop App (GPUI 0.2.2: Metal / Vulkan / DirectX 11),
                      # non-blocking Tokio<->GPUI bridge, 60fps 3D honeycomb + interactive v3 Lab & SLA
desktop/              # Linux (.deb + .tar.gz), Windows (Inno Setup .exe + .zip) & macOS (.app) packagers
android/              # Native Kotlin + Jetpack Compose Material 3 Android app (CameraX QR + WorkManager)
ios/                  # Native SwiftUI iPhone & iPad Xcode project (PhotosPicker, Face ID Vault, Live QR)
```

---

## Specifications, Book & Tests

- **Wire & Security Spec**: [`PROTOCOL.md`](PROTOCOL.md) (framing, v3 adaptive storage, LRC, FastCDC, Shamir recovery, PoR, Quorum Consensus, S3 Witness, and 3-way folder sync contracts).
- **Full Engineering Book**: [`docs/book/S3-Hive-Bio-Distributed-Object-Storage.pdf`](docs/book/S3-Hive-Bio-Distributed-Object-Storage.pdf) (216-page illustrated guide with plain-English analogies, math, diagrams, charts, and Rust code).
- **Visual Assets**: [`docs/diagrams/`](docs/diagrams/) (8 editable `.excalidraw` scenes, 8 vector `.svg` files, and 4 animated `.gif` visuals).
- **Native iOS App**: [`ios/README.md`](ios/README.md) (SwiftUI + embedded pure-Rust `S3HiveCore.xcframework` Xcode project with Face ID Keychain Vault and `BGProcessingTask` overnight Mobile Peer support).
- **Test Suites**:
  ```bash
  cargo test --locked -p s3-fly-core -p s3-fly-storage -p s3-fly-immune \
    -p s3-fly-cortex -p s3-fly-swarm -p s3-fly-sim -p s3-fly-server
  cargo run --locked -p s3-fly-sim -- --seed 42 # Seeded 224-node benchmark
  python3 scripts/docker_e2e_test.py     # Live 5-container multi-zone chaos & feature verification
  ```

## Contributing and license

See [CONTRIBUTING.md](CONTRIBUTING.md) for development setup and pull request guidance and [CODE_OF_CONDUCT.md](CODE_OF_CONDUCT.md) for community standards. Report security issues through the private channel in [SECURITY.md](SECURITY.md).

S3-Hive is available under the [MIT License](LICENSE). Vendored code retains its own license notices.
