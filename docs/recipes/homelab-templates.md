# Recipe: Homelab One-Click Templates (Docker, Tailscale, Unraid, TrueNAS, CasaOS, Proxmox)

Deploy S3-Hive on common homelab platforms in under two minutes.

> Required security rule: Whenever `S3_HIVE_BIND` is non-loopback (for example `0.0.0.0:9000` inside containers), you must supply unique values for `S3_HIVE_ACCESS_KEY`, `S3_HIVE_SECRET_KEY`, and `S3_HIVE_CLUSTER_SECRET`.

---

## 1. Docker Compose + Tailscale Mesh (Recommended Multi-Host Pattern)

Run this `compose.yaml` on each NAS or homelab server and connect the nodes over your private Tailscale tailnet (`100.x.y.z`) while letting `iroh` QUIC handle direct P2P hole-punching:

```yaml
services:
  s3-hive:
    image: ghcr.io/samarthmahendraneu/s3-hive:latest
    container_name: s3-hive
    restart: unless-stopped
    ports:
      - "9000:9000"
    volumes:
      - ./s3hive-data:/data
    environment:
      S3_HIVE_NODE_ID: "nas-main-01"
      S3_HIVE_BIND: "0.0.0.0:9000"
      S3_HIVE_ADVERTISE_ADDR: "http://nas-main-01.tailnet.ts.net:9000"
      S3_HIVE_ZONE: "home-rack"
      S3_HIVE_DEVICE_CLASS: "linux_server_nas"
      S3_HIVE_DEVICE_MODEL: "Homelab NAS"
      S3_HIVE_VIRTUAL_PEERS: "0" # Set to 9 for single-machine demo quorum
      S3_HIVE_ACCESS_KEY: "${S3_HIVE_ACCESS_KEY:?set access key}"
      S3_HIVE_SECRET_KEY: "${S3_HIVE_SECRET_KEY:?set secret key}"
      S3_HIVE_CLUSTER_SECRET: "${S3_HIVE_CLUSTER_SECRET:?set cluster secret}"
      S3_HIVE_WEB_PASSCODE: "${S3_HIVE_WEB_PASSCODE:-change-me-web-passcode}"
      # Optional: comma-separated peers, e.g. node-b=http://mac-studio.tailnet.ts.net:9000=studio
      S3_HIVE_PEERS: "${S3_HIVE_PEERS:-}"
```

Start and open the Web UI at `http://<host-ip>:9000/ui`:

```bash
docker compose up -d
```

---

## 2. CasaOS (Import Docker Compose)

In the CasaOS dashboard, click **App Store -> Custom Install -> Import**, paste the `compose.yaml` above (replacing `${...}` placeholders with generated secrets and setting `S3_HIVE_VIRTUAL_PEERS: "9"` if running a single CasaOS box), and set Web UI port to `9000` with path `/ui`.

---

## 3. Unraid (Docker Tab -> Add Container)

| Field | Value |
|---|---|
| **Name** | `s3-hive` |
| **Repository** | `ghcr.io/samarthmahendraneu/s3-hive:latest` |
| **WebUI** | `http://[IP]:[PORT:9000]/ui` |
| **Port Mapping** | Host `9000` -> Container `9000` (TCP) |
| **Path Mapping** | `/mnt/user/appdata/s3-hive` -> `/data` |
| **Variables** | `S3_HIVE_NODE_ID`, `S3_HIVE_BIND=0.0.0.0:9000`, `S3_HIVE_ACCESS_KEY`, `S3_HIVE_SECRET_KEY`, `S3_HIVE_CLUSTER_SECRET`, `S3_HIVE_WEB_PASSCODE` |

---

## 4. TrueNAS SCALE (Apps -> Discover -> Custom App)

1. Set **Image Repository** to `ghcr.io/samarthmahendraneu/s3-hive` and tag `latest`.
2. Add **Container Port** `9000` (Publish to host port `9000`).
3. Add **Host Path Volume** pointing your pool dataset (e.g. `/mnt/tank/apps/s3-hive`) to `/data`.
4. Add environment variables `S3_HIVE_BIND=0.0.0.0:9000`, `S3_HIVE_NODE_ID=truenas-01`, `S3_HIVE_ZONE=rack-pool`, `S3_HIVE_ACCESS_KEY`, `S3_HIVE_SECRET_KEY`, `S3_HIVE_CLUSTER_SECRET`, and `S3_HIVE_WEB_PASSCODE`.

---

## 5. Proxmox VE (Ubuntu/Debian LXC Container)

Inside a Debian 12 / Ubuntu 24.04 LXC container, either run the Docker Compose stack above or install the native `.deb` release package directly:

```bash
LATEST_URL="$(curl -fsSL https://api.github.com/repos/samarthmahendraneu/s3-hive/releases/latest \
  | grep -oE 'https://[^"]+\.deb' | head -n 1)"
curl -fsSL "$LATEST_URL" -o /tmp/s3-hive.deb
sudo apt-get update && sudo apt-get install -y /tmp/s3-hive.deb
s3-hive --help
```

---

## 6. Prometheus & Grafana Monitoring

Every S3-Hive node exposes native **Prometheus (`0.0.4`)** and **OpenMetrics (`1.0.0`)** telemetry at `/_fly/metrics` (and `/metrics` whenever no S3 bucket named `metrics` exists). The endpoint exports cluster health, per-node RTT/trust/capacity, erasure durability nines, L1 hot-cache hit ratios, adaptive immune/ransomware counters, AI Cortex fitness, and HTTP request latency histograms without leaking credentials, IP addresses, or bucket/object names.

Add a scrape job to `prometheus.yml`:

```yaml
scrape_configs:
  - job_name: "s3-hive"
    metrics_path: /_fly/metrics
    scrape_interval: 15s
    static_configs:
      - targets:
          - "nas-main-01.tailnet.ts.net:9000"
```

Recommended starter alert rules (`s3-hive-alerts.yml`):

```yaml
groups:
  - name: s3-hive
    rules:
      - alert: S3HiveQuorumWarning
        expr: s3_hive_quorum_warning_active == 1
        for: 5m
        labels:
          severity: warning
        annotations:
          summary: "S3-Hive quorum or failure-domain warning active on {{ $labels.instance }}"

      - alert: S3HiveDegradedShards
        expr: s3_hive_shards_degraded > 0
        for: 10m
        labels:
          severity: warning
        annotations:
          summary: "{{ $value }} degraded erasure shards detected on {{ $labels.instance }}"

      - alert: S3HiveRansomwareShieldTriggered
        expr: increase(s3_hive_immune_ransomware_shields_triggered_total[15m]) > 0
        labels:
          severity: critical
        annotations:
          summary: "S3-Hive ransomware delete-storm shield triggered on {{ $labels.instance }}"

      - alert: S3HiveQuarantinedPeer
        expr: s3_hive_immune_quarantined_nodes > 0
        for: 1m
        labels:
          severity: critical
        annotations:
          summary: "{{ $value }} Byzantine/corrupted peer(s) quarantined by S3-Hive immune system"
```
