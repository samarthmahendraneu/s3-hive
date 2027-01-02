<div align="center">

# S3-Hive: Self-Hosted, Peer-to-Peer S3 Storage in Pure Rust

**Pool the Macs, Linux NAS boxes, and phones you already own into a single S3-compatible object store.**

*Zero central server, survives 4 dead drives (`RS(6,4)`), encrypts private files before sharding, and works out of the box with `aws s3`, `restic`, and `rclone`.*

[![Latest Release](https://img.shields.io/github/v/release/samarthmahendraneu/s3-hive?style=flat-square&label=Release&color=D2FF00&labelColor=1E231A)](https://github.com/samarthmahendraneu/s3-hive/releases/latest)
[![Pull Request Checks](https://github.com/samarthmahendraneu/s3-hive/actions/workflows/pull-request.yml/badge.svg)](https://github.com/samarthmahendraneu/s3-hive/actions/workflows/pull-request.yml)
[![S3 Compatibility Suite](https://github.com/samarthmahendraneu/s3-hive/actions/workflows/s3-compat.yml/badge.svg)](https://github.com/samarthmahendraneu/s3-hive/actions/workflows/s3-compat.yml)
[![Rust core](https://img.shields.io/badge/Core-Rust-D2FF00?style=flat-square&labelColor=1E231A&logo=rust)](Cargo.toml)
[![MIT license](https://img.shields.io/badge/License-MIT-DCE0D5?style=flat-square&labelColor=1E231A)](LICENSE)
[![Technical Reference](https://img.shields.io/badge/Technical_Reference-AI_Assisted_PDF-DCE0D5?style=flat-square&labelColor=1E231A)](docs/book/S3-Hive-Bio-Distributed-Object-Storage.pdf)

[1-Command Install](#1-command-install) · [Download Installers](#download-native-apps) · [How It Compares](#how-s3-hive-compares) · [Benchmarks & Chaos](#reproducible-benchmarks--fault-injection) · [Ecosystem Recipes](docs/recipes/README.md) · [Project Site](https://samarthmahendraneu.github.io/s3-hive/)

<img src="docs/assets/editorial/hardware-mesh.jpg" alt="A laptop, desktop, NAS, phone, and vault appliance linked by lime signal paths" width="880" />

</div>

---

**Development, AI attribution & non-affiliation note.** Most of the source code, documentation, architecture diagrams, and the companion technical reference PDF in this repository were generated using AI coding tools under my high-level architectural direction and testing oversight. S3-Hive is an experimental early-stage MIT project, so start with sample or backed-up data and verify behavior against the automated checks below:
- **78+ automated Rust unit & HTTP integration tests** on every PR ([`pull-request.yml`](.github/workflows/pull-request.yml)), covering Reed–Solomon recovery, causal GC, key epochs, and SigV4 XML compliance.
- **External S3 client CI** ([`s3-compat.yml`](.github/workflows/s3-compat.yml)) running real `aws` CLI v2, `rclone`, and `restic` backup/restore suites plus degraded `RS(6,4)` reads with 4 of 10 nodes killed.
- **One-command local benchmark & fault-injection suite** ([`scripts/bench_and_chaos.sh`](scripts/bench_and_chaos.sh)) that kills 4/10 peers, corrupts shards directly on disk, verifies BLAKE3 healing, and checks SHA-256 byte-for-byte.
- **22-check live 5-container Docker chaos suite** ([`scripts/docker_e2e_test.py`](scripts/docker_e2e_test.py)) and a **FoundationDB-style 224-node deterministic simulator** ([`crates/s3-fly-sim`](crates/s3-fly-sim)).

*Non-affiliation:* S3-Hive is an independent open-source project and is not affiliated with, endorsed by, or sponsored by Amazon Web Services, Apple, Cloudflare, Backblaze, Restic, Rclone, or any third-party project or trademark referenced for interoperability.

---

## 1-Command Install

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
Start a 10-host (`RS(6,4)`, 9 virtual peers) S3-Hive swarm locally in one command:

### Docker (GHCR, `linux/amd64` + `linux/arm64`)

Non-loopback binds (`0.0.0.0:9000` inside a container) require explicit credentials by design:

```sh
docker run -d --name s3-hive -p 9000:9000 -v s3hive-data:/data \
  -e S3_HIVE_ACCESS_KEY=my-access-key \
  -e S3_HIVE_SECRET_KEY=my-secret-key \
  -e S3_HIVE_CLUSTER_SECRET=my-cluster-secret \
  -e S3_HIVE_WEB_PASSCODE=my-web-passcode \
  ghcr.io/samarthmahendraneu/s3-hive:latest --virtual-peers 9 --disable-iroh
```

Open the Web UI at [http://127.0.0.1:9000/ui](http://127.0.0.1:9000/ui) and sign in with `my-web-passcode`.

Browser apps on other sites cannot call this server by default. To let one use the S3 API, name its origin with `--cors-origin https://app.example.com` (or `S3_HIVE_CORS_ORIGINS`). The control API behind the Web UI never accepts requests from other sites.

`--virtual-peers` simulates extra devices on one disk so you can try S3-Hive out. They are not a backup: connect a second machine or a Cloud Witness before you store anything you need.

### Add a second computer

Start both with the same keys and cluster secret, and point the second at the first:

```bash
# On both computers
export S3_HIVE_ACCESS_KEY=... S3_HIVE_SECRET_KEY=... S3_HIVE_CLUSTER_SECRET=... S3_HIVE_WEB_PASSCODE=...

s3-hive --bind 0.0.0.0:9000                                      # first computer
s3-hive --bind 0.0.0.0:9000 --join http://<first-computer>:9000  # second computer
```

Files are then stored so that either computer can be lost, including files saved before the second one joined. **Backup & Safety** in the web UI shows how many computers you can lose right now. Drives created in the web UI are shared groups: they are copied to each device that joins the group, so invite the second computer from **Sharing**. "This device only" files are never copied.

### Cargo (Rust CLI binary `s3-hive`)

```sh
cargo install --git https://github.com/samarthmahendraneu/s3-hive --locked s3-hive
s3-hive --virtual-peers 9 --disable-iroh
```

> Publishing `s3-hive` to crates.io (`cargo install s3-hive`) is next on the release checklist. Both `s3-hive` and the legacy `s3-fly-node` binary name are supported.

### Homebrew (macOS & Linux)

```sh
brew install samarthmahendraneu/tap/s3-hive
s3-hive --virtual-peers 9 --disable-iroh
```

The Homebrew formula definition lives in [`packaging/homebrew/s3-hive.rb`](packaging/homebrew/s3-hive.rb) and is regenerated automatically on tagged releases.

### Quick Local Demo from Source

```sh
git clone https://github.com/samarthmahendraneu/s3-hive.git
cd s3-hive
cargo run --locked -p s3-hive --bin s3-hive -- --disable-iroh --virtual-peers 9
```

For a step-by-step multi-device walkthrough, see the [Linux and Android quickstart](docs/quickstart-linux-android.md) or the [5-node Docker cluster](#2-live-5-node-multi-zone-docker-cluster--22-check-e2e-chaos-suite).

---

## Download Native Apps

Grab desktop and mobile builds directly from **[GitHub Releases](https://github.com/samarthmahendraneu/s3-hive/releases/latest)** (public downloads, no GitHub sign-in required):

| Platform | Package | Notes |
|---|---|---|
| **macOS (Apple Silicon)** | [`S3-Hive-macOS-arm64.zip`](https://github.com/samarthmahendraneu/s3-hive/releases/latest) | Drag `S3-Hive.app` to Applications. Currently unsigned: if Gatekeeper blocks first launch, run `xattr -cr /Applications/S3-Hive.app` |
| **Linux (x86_64)** | [`.deb` package / `.tar.gz`](https://github.com/samarthmahendraneu/s3-hive/releases/latest) | Includes `s3-fly-desktop` GPU app, `s3-hive`, and `s3-fly-node` |
| **Windows (x86_64)** | [Setup `.exe` / Portable `.zip`](https://github.com/samarthmahendraneu/s3-hive/releases/latest) | Native DirectX 11 app + `s3-hive.exe` / `s3-fly-node.exe` |
| **Android** | [Android release `.apk`](https://github.com/samarthmahendraneu/s3-hive/releases/latest) | Signed release APK for in-place upgrades |
| **iOS / iPadOS** | [`S3HiveApp-unsigned.ipa` + `XCFramework`](https://github.com/samarthmahendraneu/s3-hive/releases/latest) | Sideload via AltStore / SideStore / Sideloadly ([iOS guide](ios/README.md)) |

Every release includes `SHA256SUMS.txt` so you can verify downloads locally with `sha256sum -c SHA256SUMS.txt`. Nightly branch builds are archived on [GitHub Actions](https://github.com/samarthmahendraneu/s3-hive/actions).

---

## Why S3-Hive?

Storing personal or small-team files usually forces a compromise between renting cloud storage forever (while a third party holds metadata and indexes) or trusting a single external drive that fails from bit-rot, theft, or ransomware.

S3-Hive pools the Macs, Linux NAS servers, and phones you already own into a leaderless, self-healing S3-compatible store. It ships with a pure-Rust desktop app (`GPUI`, zero Electron), a built-in Web PWA, 3-way local folder sync, encrypted per-file Private Vaults, and drop-in support for `aws s3`, `restic`, and `rclone`.

| Capability | Plain-English Engineering Summary |
|---|---|
| **Striped Reed–Solomon `RS(k,m)`** | Splits files into 4 MiB stripes over `GF(2^8)` (`RS(6,4)` default = `1.67x` overhead, survives any 4 simultaneous node/drive failures) with BLAKE3 integrity hashes and O(1) HTTP `206` byte-range reads. |
| **Zero-Knowledge Private Vault** | Per-file `Common`, `PrivateVault` (16-word 128-bit Argon2id + AES-256-GCM encrypted before sharding), and `LocalOnly` lanes with forward-secret `key_epoch` rotation. |
| **NAT-Traversing P2P (`iroh` QUIC)** | Mutual Ed25519 QUIC hole-punching (`iroh 1.6`), binary `postcard` frames (`ALPN: s3-hive/p2p/2`), LAN UDP discovery, and `X-Hive-Auth` BLAKE3 MACs across home routers. |
| **Encrypted S3 Cloud Witness** | `PeerBackend::S3Witness` writes opaque parity shards via authentic AWS SigV4 (`AWS4-HMAC-SHA256`) to Cloudflare R2, Backblaze B2, or AWS S3 to keep quorum alive when laptops sleep. |
| **Hardware Telemetry & Auto-Healing** | Live OS probes (`df`, power/battery state, uptime, NVMe SMART wear) steer shards off aging/full drives, while background bit-rot checks quarantine bad shards and repair parity cleanly. |
| **Ransomware & Conflict Protection** | 10-second sliding-window mass-delete detection (`DeleteMarkers`), WORM immutable snapshots, and 3-way BLAKE3 local folder sync that saves `.sync-conflict` copies instead of overwriting offline edits. |

---

## How S3-Hive Compares

| Feature | **S3-Hive** | **MinIO** | **Garage** | **SeaweedFS** | **Syncthing** |
|---|---|---|---|---|---|
| **Architecture** | Leaderless P2P swarm + optional Cloud Witness | Symmetric distributed cluster (always-on servers) | CRDT + Dynamo-style geo-distributed cluster | Master/Volume/Filer servers | Pure P2P folder sync |
| **S3 REST API + SigV4** | Built-in (`aws s3`, `restic`, `rclone`) | Reference S3 implementation | Strong S3 support | Via S3 Gateway | None (files only) |
| **NAT Traversal (Home Routers)** | Built-in (`iroh` QUIC hole-punching) | Requires public IP / VPN / LB | Manual / WireGuard | Requires VPN / LAN | Built-in relays & UPnP |
| **Idle RAM Footprint** | **~87 MiB RSS** (10-host swarm) | ~500+ MiB per server | ~50–150 MiB | ~200+ MiB across components | ~50–150 MiB |
| **Heterogeneous Laptops + Phones** | First-class (mobile `ClientOnly`, Cloud Witness quorum) | No (designed for homogeneous rack servers) | Partial (server nodes across WANs) | Server-oriented | Yes (macOS/Linux/Win/Android) |
| **Native Desktop & Mobile UI** | GPUI Desktop + iOS SwiftUI + Android Compose + Web PWA | Community UI recently scaled back | Web admin via third-party tools | Master/Filer basic UI | Web UI + Android wrappers |
| **License & Maturity** | **MIT** (Early-stage v0.1.x) | AGPLv3 / Commercial | AGPLv3 (Mature for self-hosted S3) | Apache 2.0 (Mature at scale) | MPL 2.0 (Very mature P2P sync) |

### When NOT to Use S3-Hive Yet

- **Large multi-petabyte production enterprise clusters:** Use SeaweedFS, Ceph RGW, or MinIO on dedicated rack servers.
- **Unauthenticated or public-internet S3 hosting:** S3-Hive binds S3 SigV4 auth on all routes, and its Web UI / control plane should stay behind loopback, LAN, WireGuard, or Tailscale.
- **Organizations requiring formal external security audits / compliance certifications:** S3-Hive is an early-stage MIT project under active hardening.

---

## S3 Compatibility Matrix

Tested automatically on every PR and push to `main` in [`.github/workflows/s3-compat.yml`](.github/workflows/s3-compat.yml) via [`scripts/s3_compat_suite.sh`](scripts/s3_compat_suite.sh):

| Client / Check | Operations Verified in CI | Status |
|---|---|---|
| **AWS CLI v2 (`aws s3` + `s3api`)** | `mb`, `ls`, `cp` up/down, 6 MiB multipart upload, `head-object`, `--range bytes=0-1023` HTTP 206, server-side copy, `rm`, `rb` | Tested in CI |
| **Rclone (`rclone` S3 backend)** | `mkdir`, recursive directory upload/download, `lsf`, byte-identical `diff -rq`, `purge` | Tested in CI |
| **Restic (`s3:` repository)** | Encrypted `init`, `backup`, `snapshots`, full `check --read-data`, `restore` + `diff -rq` byte match | Tested in CI |
| **RS(6,4) Degraded Quorum Read** | Kill 4 of 10 swarm nodes, flush L1 cache, read back cold object over SigV4 with exact SHA-256 match | Verified locally & in CI |

> Note for AWS SDK v2 clients (`aws` CLI v2.23+): export `AWS_REQUEST_CHECKSUM_CALCULATION=when_required` so the CLI does not inject unsupported trailing checksum headers on path-style local endpoints.

---

## Reproducible Benchmarks & Fault Injection

Anyone can reproduce throughput, tail latency, memory usage, 4-node crash survival, and 2-shard on-disk bit-rot healing in one command:

```sh
./scripts/bench_and_chaos.sh
```

Measured locally on **Apple M3 Pro (`Darwin arm64`, release build, 10-host `RS(6,4)` swarm, 25.0 MiB encrypted `AES-256-GCM` dataset across `20 x 256 KiB` + `5 x 4 MiB` objects)**:

| Metric | Measured Result |
|---|---|
| **PUT Throughput (`RS(6,4)` + `AES-256-GCM`)** | `21.8 MiB/s` (`1.15 s`) |
| **PUT Latency (p50 / p95 / p99)** | `28.8 ms` / `96.3 ms` / `100.2 ms` |
| **Cold-Cache GET Throughput** | `93.3 MiB/s` (`0.27 s`) |
| **Cold-Cache GET Latency (p50 / p95 / p99)** | `3.2 ms` / `39.1 ms` / `39.2 ms` |
| **Resident Memory (10-host swarm)** | `87.4 MiB RSS` |
| **Chaos: Kill 4 of 10 nodes (max `RS(6,4)` parity)** | `PASS` (0 bytes lost, SHA-256 verified) |
| **Chaos: Corrupt 2 shards on disk + BLAKE3 heal** | `PASS` (0 bytes lost, 2/2 shards healed) |

---

## Ecosystem Recipes (Plug-and-Play)

Ready-to-copy configs in [`docs/recipes/`](docs/recipes/README.md):

1. **[Restic & Kopia Encrypted Backups](docs/recipes/restic-kopia-backups.md)**: Encrypted multi-machine snapshots, retention pruning, and full restore verification.
2. **[Nextcloud & Immich S3 Backend](docs/recipes/immich-nextcloud-s3.md)**: Path-style `config.php` for Nextcloud and automated Rclone backup sync for Immich photo libraries.
3. **[Homelab Templates](docs/recipes/homelab-templates.md)**: Docker Compose + Tailscale tailnet, CasaOS import, Unraid container template, TrueNAS SCALE Custom App, and Proxmox LXC setup.
4. **[Cloudflare R2 & Backblaze B2 Cloud Witness](docs/recipes/cloud-witness-r2-b2.md)**: Store encrypted, opaque parity shards offsite for pennies per month so laptop swarms stay at quorum 24/7.

---

## Animated Architecture in Motion

> Every diagram draws **real physical hardware** (MacBook Pro, Mac Studio, 4-Bay Linux NAS, iPhone, and Encrypted Cloud Witness) rather than abstract boxes.

<table>
  <tr>
    <td width="50%" align="center">
      <b>1. Striped RS(6,4) Scatter &amp; Background Self-Healing</b><br/><br/>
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
      <b>3. Three Privacy Lanes: Member vs. Guest Pass Isolation</b><br/><br/>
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

## Read the Technical Reference (216-Page AI-Assisted PDF)

<table>
  <tr>
    <td width="270" align="center" valign="top">
      <a href="docs/book/S3-Hive-Bio-Distributed-Object-Storage.pdf">
        <img src="docs/diagrams/01-system-architecture.svg" alt="S3-Hive Technical Reference System Diagram" width="240" />
      </a>
      <br/><br/>
      <a href="docs/book/S3-Hive-Bio-Distributed-Object-Storage.pdf">
        <b>Download Full 216-Page PDF (10.35 MB)</b>
      </a>
      <br/>
      <sub><i>S3-Hive Contributors (AI-Assisted) · 216 Pages · 15 Chapters + 4 Appendices · 20 Figures · Clickable Bookmarks</i></sub>
    </td>
    <td valign="top">
      <h3><i>S3-Hive Technical Reference (AI-Assisted Draft)</i></h3>
      <p>An AI-assisted open-source technical reference that pairs plain-English mental models with the real Rust structs, Galois Field math, wire diagrams, and simulator charts from the workspace.</p>
      <ul>
        <li><b>Part I: Foundations (Ch. 1 to 4).</b> Leaderless storage placement, Galois Field <code>GF(2^8)</code> and 4 MiB striped Reed–Solomon with O(1) range seeking, Poisson-Binomial correlated-failure math, crash-safe <code>fsync</code> disks, ACID <code>redb</code>, HLC CRDTs, and causally safe Orphan GC.</li>
        <li><b>Part II: Cryptography &amp; Swarms (Ch. 5 to 8).</b> Three privacy lanes, 16-word Argon2id vaults, sealed <code>0600</code> keystores, swarm invite groups and guest passes, forward-secret key epoch rotation, <code>iroh</code> QUIC v2 binary framing, and zero-knowledge S3 Cloud Witnesses.</li>
        <li><b>Part III: Adaptive Placement &amp; Defense (Ch. 9 to 12).</b> Weighted Rendezvous placement (<code>-w / ln u</code>), hedged quorum reads, hotspot replication, OS hardware telemetry migration, Byzantine shard quarantine, paced repair, ransomware mass-delete shields, and online UCB1 bandit tuning.</li>
        <li><b>Part IV &amp; Appendices (Ch. 13 to 15, App. A to D).</b> 3-way BLAKE3 folder sync, S3 REST XML gateway, pure-Rust GPUI desktop architecture, adaptive v3 storage (Azure-style LRC, FastCDC vault dedup, WORM snapshots, Shamir threshold recovery, Proof of Retrievability, and the 224-node deterministic simulator), plus API reference, chaos playbook, and threat model.</li>
      </ul>
    </td>
  </tr>
</table>

---

## Editable Excalidraw & Vector Architecture Diagrams

All **8 system architecture diagrams** ship both as SVGs and as **editable `.excalidraw` v2 source files** you can open in [excalidraw.com](https://excalidraw.com) or VS Code.

### System Overview: Multi-Zone Hardware Mesh
<img src="docs/diagrams/01-system-architecture.svg" alt="S3-Hive System Architecture" width="100%" />

<details>
<summary><b>Browse all 8 Architecture Diagrams (SVG + Editable Excalidraw Sources)</b></summary>

| # | Architecture View | Editable Source |
|---|---|---|
| 1 | **Multi-Zone Hardware Mesh** (Clients, S3 Engine, Devices & Cloud Witness) | [`01-system-architecture.excalidraw`](docs/diagrams/01-system-architecture.excalidraw) · [`SVG`](docs/diagrams/01-system-architecture.svg) |
| 2 | **4 MiB Striped Reed–Solomon `RS(6,4)` & O(1) HTTP 206 Seeking** | [`02-striped-reed-solomon.excalidraw`](docs/diagrams/02-striped-reed-solomon.excalidraw) · [`SVG`](docs/diagrams/02-striped-reed-solomon.svg) |
| 3 | **Three Strict Privacy Lanes** (`Common` vs. `PrivateVault` vs. `LocalOnly`) | [`03-three-privacy-lanes.excalidraw`](docs/diagrams/03-three-privacy-lanes.excalidraw) · [`SVG`](docs/diagrams/03-three-privacy-lanes.svg) |
| 4 | **Cryptographic Key Hierarchy, Argon2id & Sealed `0600` Keystore** | [`04-crypto-key-hierarchy.excalidraw`](docs/diagrams/04-crypto-key-hierarchy.excalidraw) · [`SVG`](docs/diagrams/04-crypto-key-hierarchy.svg) |
| 5 | **Rendezvous Placement, Hedged Quorum Reads & UCB1 Tuning** | [`05-hedged-reads-and-cortex.excalidraw`](docs/diagrams/05-hedged-reads-and-cortex.excalidraw) · [`SVG`](docs/diagrams/05-hedged-reads-and-cortex.svg) |
| 6 | **Shard Integrity Defense, Quarantine & Paced Healing** | [`06-immune-and-healing.excalidraw`](docs/diagrams/06-immune-and-healing.excalidraw) · [`SVG`](docs/diagrams/06-immune-and-healing.svg) |
| 7 | **OS Hardware Telemetry, Aging Migration & Cloud Witness Quorum** | [`07-cloud-witness-and-youth-migration.excalidraw`](docs/diagrams/07-cloud-witness-and-youth-migration.excalidraw) · [`SVG`](docs/diagrams/07-cloud-witness-and-youth-migration.svg) |
| 8 | **Bidirectional 3-Way BLAKE3 Folder Sync & `iroh` QUIC v2 Wire Framing** | [`08-bidirectional-folder-sync-and-p2p.excalidraw`](docs/diagrams/08-bidirectional-folder-sync-and-p2p.excalidraw) · [`SVG`](docs/diagrams/08-bidirectional-folder-sync-and-p2p.svg) |

<br/>

<img src="docs/diagrams/02-striped-reed-solomon.svg" alt="Striped Reed-Solomon" width="100%" />
<br/>
<img src="docs/diagrams/03-three-privacy-lanes.svg" alt="Three Privacy Lanes" width="100%" />
<br/>
<img src="docs/diagrams/05-hedged-reads-and-cortex.svg" alt="Hedged Reads and Adaptive Tuning" width="100%" />
<br/>
<img src="docs/diagrams/08-bidirectional-folder-sync-and-p2p.svg" alt="Folder Sync and iroh QUIC" width="100%" />

</details>

---

## Quick Start Workflows

### 1. Native Pure-Rust GPU Desktop Apps (macOS, Linux & Windows)

```bash
cargo run --locked -p s3-fly-desktop
```

This launches a native GPU-accelerated window (`Rust + GPUI 0.2.2`, zero Electron: Metal on macOS, Vulkan/Wayland/X11 on Linux, DirectX 11 on Windows) with an `iroh` QUIC P2P endpoint, S3 REST XML API on `http://127.0.0.1:9000`, and a matching Web PWA at `http://127.0.0.1:9000/ui`. Switch modes anytime between **Everyday** (zero jargon), **Standard** (family cloud + 3D Hive), and **Pro** (diagnostics, chaos simulator, and S3 console).

### 2. Live 5-Node Multi-Zone Docker Cluster + 22-Check E2E Chaos Suite

Start 5 networked containers across `az-1` through `az-5` (`RS(3,2)`, mixing desktop, laptop, NAS, Cloud Witness, and aging PC profiles):

```bash
export S3_HIVE_WEB_PASSCODE="$(openssl rand -hex 16)"
docker compose up -d --build
# Open the Web UI in your browser:
open http://127.0.0.1:9101/ui

# Run the live 22-check E2E verification and chaos suite:
python3 scripts/docker_e2e_test.py
```

Sign in with the value of `S3_HIVE_WEB_PASSCODE`.

### 3. Drop-In AWS CLI v2, Restic & Rclone Commands

S3 SigV4 authentication is **required by default** (`docker-compose.yml` binds demo ports strictly to `127.0.0.1` and uses explicit demo credentials):

```bash
export AWS_ACCESS_KEY_ID=s3hive-demo-access-key
export AWS_SECRET_ACCESS_KEY=s3hive-demo-secret-key
export AWS_DEFAULT_REGION=us-east-1
export AWS_REQUEST_CHECKSUM_CALCULATION=when_required

# AWS CLI v2 (AWS4-HMAC-SHA256 SigV4 signing)
aws --endpoint-url http://127.0.0.1:9101 s3 mb s3://family-cloud
printf 'Hello from S3-Hive\n' | aws --endpoint-url http://127.0.0.1:9101 s3 cp - s3://family-cloud/hello.txt
aws --endpoint-url http://127.0.0.1:9101 s3 cp s3://family-cloud/hello.txt -

# Restic encrypted backup + restore round trip (verified with restic 0.20.0)
export AWS_REGION=us-east-1
export RESTIC_PASSWORD="s3-hive-demo-restic-password"
mkdir -p /tmp/restic-demo-src
printf 'Hello from Restic + S3-Hive restore!\n' > /tmp/restic-demo-src/hello.txt
restic -r s3:http://127.0.0.1:9101/restic-demo init
restic -r s3:http://127.0.0.1:9101/restic-demo backup /tmp/restic-demo-src
mkdir -p /tmp/restic-demo-restore
restic -r s3:http://127.0.0.1:9101/restic-demo restore latest --target /tmp/restic-demo-restore
cmp /tmp/restic-demo-src/hello.txt /tmp/restic-demo-restore/tmp/restic-demo-src/hello.txt && echo "restic round trip OK"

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

`s3-hive` binds `127.0.0.1:9000` with S3 SigV4 authentication enabled by default. Keep the HTTP listener behind a trusted network boundary. See [protocol security boundaries](PROTOCOL.md#25-security-boundaries).

```bash
s3-hive \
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

On Windows, the drive-letter colon stays part of the local path:

```powershell
# Windows PowerShell: disposable sample folder + sync rule
New-Item -ItemType Directory -Force -Path C:\HiveDemo | Out-Null
cargo run --locked -p s3-fly-server -- `
  --node-id windows-01 `
  --bind 127.0.0.1:9000 `
  --data-dir .\.s3-fly-data `
  --sync-folder "C:\HiveDemo:demo-bucket:common"
```

---

## 224-Node Deterministic Simulation Lab (`s3-fly-sim`)

Inspired by FoundationDB's deterministic simulation testing, `crates/s3-fly-sim` replays identical seeded fault schedules (`ChaCha8Rng` + virtual clock) across **224 heterogeneous nodes** (100 phones, 100 laptops, 20 NAS anchors, and 4 Cloud Witnesses) under 23 network partitions, 17 zone power outages, 3 permanent disk failures, 7 Byzantine peers, and ±4,500 ms clock skew:

<div align="center">
  <img src="docs/assets/benchmark-224-node.svg" alt="Seed 42 benchmark comparing read availability, repair traffic, and storage amplification across three storage strategies" width="600" />
</div>

| Architecture (`seed=42`, 15 simulated days) | Data Loss | Read Avail | 15-Day Repair Traffic | Storage Amp | p99 Latency | Energy/Day | Meta Errors |
|---|---:|---:|---:|---:|---:|---:|---:|
| **MeshHold-Style Replication (`3x`)** | `0.0000%` | `99.873%` | `3,034.3 GB` | `3.00x` | `7.2 ms` | `2,101 Wh` | `0` |
| **Static Reed–Solomon `RS(6,4)`** | `0.0000%` | `99.340%` | `5,804.8 GB` | `1.67x` | `12.8 ms` | `2,249 Wh` | `0` |
| **S3-Hive v3 Adaptive (Hybrid + LRC + Lazy + Dedup)** | **`0.0000%`** | **`99.959%`** | **`391.4 GB`** | **`1.20x`** | **`9.9 ms`** | **`1,960 Wh`** | **`0`** |

Run the seeded simulation with `cargo run --locked -p s3-fly-sim -- --seed 42`, or use the interactive **Lab & SLA** tab inside the Web UI and desktop app.

#### Reproduce seed 42 as JSON

Export the deterministic seed-42 report:

```bash
cargo run --locked -p s3-fly-sim -- --seed 42 --json-out seed42-report.json
```

In `seed42-report.json`, check the top-level `seed` (`42`) and `simulated_days` (`15.0` — 1,440 fifteen-minute ticks). The `results` array holds the three architecture entries (`mesh_hold_replication`, `static_reed_solomon`, `s3_hive_adaptive_v3`); each entry carries its `label` plus metrics such as `data_loss_probability`, `read_availability_percent`, `repair_bandwidth_gb`, `storage_amplification`, `p99_latency_ms`, `energy_consumption_wh_day`, and `metadata_correctness_violations`. With `jq` available, summarize the report with:

```bash
jq '{seed, simulated_days, results: [.results[] | {architecture, read_availability_percent, repair_bandwidth_gb, storage_amplification, p99_latency_ms}]}' seed42-report.json
```

---

## Workspace Architecture (11 Pure-Rust Crates + Native iOS, Android, Linux, Windows & macOS Apps)

```text
crates/
├── s3-hive/          # Primary CLI entrypoint binary (`s3-hive`) for Cargo, Homebrew & Docker
├── s3-fly-core/      # GF(2^8) Reed-Solomon & LRC, FastCDC vault dedup, AES-256-GCM, Argon2id Vault,
│                     # Shamir (t,n) recovery, Ed25519 SignedManifest, PoR, SigV4, Poisson-Binomial math
├── s3-fly-storage/   # Crash-safe atomic DiskShardStore (65,536-bucket fanout + Causally Stable GC),
│                     # ACID redb catalog + HLC CRDT merge, WORM Immutable Snapshots, VaultDedupIndex
├── s3-fly-immune/    # Byzantine peer trust decay & quarantine, adaptive rate limiter,
│                     # 10s sliding-window Ransomware Mass-Delete Shield (auto-versioning DeleteMarkers)
├── s3-fly-cortex/    # Constrained multi-objective optimizer + online contextual UCB1 bandit with rollback
├── s3-fly-swarm/     # HiveOrganism: placement, hybrid Rep/RS/LRC, lazy repair, hedged quorum reads,
│                     # iroh QUIC v2 binary P2P, PeerBackend::S3Witness, 3-way BLAKE3 FolderSyncManager
├── s3-fly-sim/       # FoundationDB-style deterministic discrete-event simulator across 224 nodes
├── s3-fly-ios/       # Embedded pure-Rust C ABI staticlib (S3HiveCore.xcframework) for iOS/iPadOS
├── s3-fly-android/   # Embedded pure-Rust JNI shared library (libs3_fly_android.so) for Android
├── s3-fly-server/    # Axum 0.8 S3 REST XML API + /_fly/* & /_fly/v3/* Control APIs + Web PWA (`s3-fly-node`)
└── s3-fly-desktop/   # Pure-Rust GPU Desktop App (GPUI 0.2.2: Metal / Vulkan / DirectX 11)
desktop/              # Linux (.deb + .tar.gz), Windows (Inno Setup .exe + .zip) & macOS (.app) packagers
packaging/homebrew/   # Homebrew formula (s3-hive.rb)
docs/recipes/         # Restic/Kopia, Nextcloud/Immich, Homelab & R2/B2 Cloud Witness guides
android/              # Native Kotlin + Jetpack Compose Material 3 Android app
ios/                  # Native SwiftUI iPhone & iPad Xcode project (PhotosPicker, Face ID Vault, Live QR)
```

---

## Specifications, Reference Guide & Tests

- **Wire & Security Spec**: [`PROTOCOL.md`](PROTOCOL.md)
- **Technical Reference (AI-Assisted Draft)**: [`docs/book/S3-Hive-Bio-Distributed-Object-Storage.pdf`](docs/book/S3-Hive-Bio-Distributed-Object-Storage.pdf) (216 pages)
- **Visual Assets**: [`docs/diagrams/`](docs/diagrams/) (8 editable `.excalidraw` scenes, 8 SVGs, 4 animated GIFs)
- **Native iOS App**: [`ios/README.md`](ios/README.md) · **Native Android App**: [`android/README.md`](android/README.md)
- **Test & Verification Suites**:
  ```bash
  cargo test --locked -p s3-fly-core -p s3-fly-storage -p s3-fly-immune \
    -p s3-fly-cortex -p s3-fly-swarm -p s3-fly-sim -p s3-fly-server -p s3-hive
  ./scripts/bench_and_chaos.sh          # throughput, p99 latency, RSS, 4-node kill + 2-shard bit-rot
  ./scripts/s3_compat_suite.sh          # aws-cli, rclone, restic, RS(6,4) degraded reads
  cargo run --locked -p s3-fly-sim -- --seed 42
  python3 scripts/docker_e2e_test.py    # 5-container multi-zone chaos & feature verification
  ```

## Contributing and license

See [CONTRIBUTING.md](CONTRIBUTING.md) for development setup and pull request guidance, and [CODE_OF_CONDUCT.md](CODE_OF_CONDUCT.md) for community standards. Report security issues through the private channel in [SECURITY.md](SECURITY.md).

S3-Hive is available under the [MIT License](LICENSE). Vendored code retains its own license notices.
