# Recipe: Restic & Kopia Encrypted Backups to S3-Hive

Back up laptops, workstations, and servers to your own S3-Hive swarm using **Restic** or **Kopia**. Your backup tool encrypts client-side, and S3-Hive erasure-codes (`RS(6,4)`) and heals blocks across your drives with zero monthly cloud storage fees.

## 1. Start S3-Hive and Create a Backup Bucket

Start S3-Hive locally or on your NAS (use unique credentials if binding non-loopback):

```bash
export S3_HIVE_ACCESS_KEY="backup-access-key-change-me"
export S3_HIVE_SECRET_KEY="backup-secret-key-change-me"
export S3_HIVE_CLUSTER_SECRET="backup-cluster-secret-change-me"
export S3_HIVE_WEB_PASSCODE="$(openssl rand -hex 16)"

s3-hive \
  --node-id nas-01 \
  --bind 127.0.0.1:9000 \
  --zone home-rack \
  --data-dir "$HOME/.s3-hive-data" \
  --virtual-peers 9
```

Create a dedicated bucket (tested in CI against `aws` CLI v2):

```bash
export AWS_ACCESS_KEY_ID="$S3_HIVE_ACCESS_KEY"
export AWS_SECRET_ACCESS_KEY="$S3_HIVE_SECRET_KEY"
export AWS_DEFAULT_REGION="us-east-1"
export AWS_REQUEST_CHECKSUM_CALCULATION="when_required"

aws --endpoint-url http://127.0.0.1:9000 s3 mb s3://workstation-backups
```

---

## 2. Option A: Restic Setup (Backup, Verify, Restore)

```bash
export RESTIC_REPOSITORY="s3:http://127.0.0.1:9000/workstation-backups"
export RESTIC_PASSWORD="strong-restic-passphrase-change-me"

# 1. Initialize once
restic init

# 2. Run a snapshot backup
restic backup "$HOME/Documents" "$HOME/Projects" --exclude "node_modules" --exclude "target"

# 3. Inspect snapshots and verify every pack object end-to-end
restic snapshots
restic check --read-data

# 4. Restore latest snapshot to a verification directory
restic restore latest --target /tmp/restic-restore-test
```

### Retention Policy (Weekly Cron / systemd Timer)

```bash
restic forget --keep-daily 7 --keep-weekly 4 --keep-monthly 6 --prune
```

---

## 3. Option B: Kopia Setup (CLI + Path-Style S3)

```bash
export KOPIA_PASSWORD="strong-kopia-passphrase-change-me"

kopia repository create s3 \
  --bucket=workstation-backups \
  --endpoint=127.0.0.1:9000 \
  --disable-tls \
  --access-key="$S3_HIVE_ACCESS_KEY" \
  --secret-access-key="$S3_HIVE_SECRET_KEY" \
  --region=us-east-1

kopia snapshot create "$HOME/Documents"
kopia snapshot verify --verify-files-percent=100
```

> Tip: Add an encrypted [Cloudflare R2 or Backblaze B2 Cloud Witness](cloud-witness-r2-b2.md) if you run S3-Hive primarily on laptops so quorum stays online even when most machines sleep.
