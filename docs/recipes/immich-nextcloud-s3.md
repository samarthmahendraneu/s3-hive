# Recipe: Nextcloud & Immich with S3-Hive

Use S3-Hive as the S3 object store behind **Nextcloud** (primary object storage or external mount) or as the durable backup target for **Immich** photo libraries across your home machines.

## Prerequisites

1. Run your S3-Hive node on the LAN or Tailscale IP reachable by Nextcloud/Immich (never expose un-tunneled HTTP ports to the public internet):

```bash
docker run -d \
  --name s3-hive \
  --restart unless-stopped \
  -p 9000:9000 \
  -v s3-hive-data:/data \
  -e S3_HIVE_NODE_ID=nas-s3hive \
  -e S3_HIVE_BIND=0.0.0.0:9000 \
  -e S3_HIVE_ZONE=home-nas \
  -e S3_HIVE_VIRTUAL_PEERS=9 \
  -e S3_HIVE_ACCESS_KEY="replace-with-access-key" \
  -e S3_HIVE_SECRET_KEY="replace-with-secret-key" \
  -e S3_HIVE_CLUSTER_SECRET="replace-with-cluster-secret" \
  -e S3_HIVE_WEB_PASSCODE="replace-with-web-passcode" \
  ghcr.io/samarthmahendraneu/s3-hive:latest
```

2. Create a bucket using `aws` CLI or `rclone`:

```bash
export AWS_ACCESS_KEY_ID="replace-with-access-key"
export AWS_SECRET_ACCESS_KEY="replace-with-secret-key"
export AWS_DEFAULT_REGION="us-east-1"
export AWS_REQUEST_CHECKSUM_CALCULATION="when_required"

aws --endpoint-url http://127.0.0.1:9000 s3 mb s3://nextcloud-media
```

---

## 1. Nextcloud Primary S3 Object Storage (`config/config.php`)

Nextcloud requires **path-style addressing** (`use_path_style => true`) for self-hosted S3 endpoints:

```php
<?php
$CONFIG = array (
  'objectstore' => array(
    'class' => '\\OC\\Files\\ObjectStore\\S3',
    'arguments' => array(
      'bucket' => 'nextcloud-media',
      'autocreate' => false,
      'key' => 'replace-with-access-key',
      'secret' => 'replace-with-secret-key',
      'hostname' => 's3-hive', // or Tailscale / LAN IP of your S3-Hive host
      'port' => 9000,
      'use_ssl' => false,
      'region' => 'us-east-1',
      'use_path_style' => true,
    ),
  ),
);
```

To mount an S3-Hive bucket as a folder inside an existing Nextcloud instance instead, enable the **External storage support** app and configure **Amazon S3** with the same hostname, port `9000`, `use_path_style = true`, and SSL disabled inside your private LAN/Tailnet.

---

## 2. Immich Photo Library Backup to S3-Hive (via Rclone)

Immich stores originals and Postgres dumps on local disk and recommends 3-2-1 backups of its `UPLOAD_LOCATION` and DB dumps. Sync Immich directly into an erasure-coded S3-Hive swarm over `rclone` (verified in S3-Hive CI):

```bash
aws --endpoint-url http://127.0.0.1:9000 s3 mb s3://immich-library

cat > ~/.config/rclone/rclone.conf <<'EOF'
[s3hive]
type = s3
provider = Other
endpoint = http://127.0.0.1:9000
access_key_id = replace-with-access-key
secret_access_key = replace-with-secret-key
region = us-east-1
force_path_style = true
EOF

# Mirror Immich uploads and database backups cleanly into S3-Hive
rclone sync /mnt/immich-library/library s3hive:immich-library/library --checksum
rclone sync /mnt/immich-library/backups s3hive:immich-library/backups --checksum
```

Schedule that `rclone sync` right after your daily Immich database dump cron job so every photo and metadata snapshot is distributed across your S3-Hive peers.
