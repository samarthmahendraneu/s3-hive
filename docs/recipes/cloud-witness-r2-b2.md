# Recipe: Cloudflare R2 & Backblaze B2 Encrypted Cloud Witness

When laptops close their lids or home internet drops briefly, a purely local swarm can dip below quorum. Attaching a **Cloud Witness** (`PeerBackend::S3Witness`) stores encrypted, opaque parity shards in a remote S3-compatible bucket over AWS SigV4 (`AWS4-HMAC-SHA256`), giving you an independent offsite failure domain for pennies per month.

## Privacy Guarantee

- Your files are encrypted client-side (**AES-256-GCM**) and split with **Reed-Solomon** *before* any shard touches R2 or B2.
- The cloud provider sees only content-addressed opaque shard blobs (`shards/<blake3>`). Plaintext filenames, directory trees, and Vault keys stay local in your cluster metadata.
- Witness credentials are sealed on disk inside `witnesses.json` with `0600` permissions.

---

## S3-Witness Argument Format

Both CLI `--s3-witness` and env `S3_HIVE_S3_WITNESS` use pipe-delimited fields:

```text
id|endpoint|bucket|access_key|secret_key|region|zone|prefix
```

---

## Option A: Cloudflare R2 (Zero Egress Fees)

Cloudflare R2 includes 10 GB/month free tier storage and zero egress charges when S3-Hive heals or reads a parity shard back.

```bash
export R2_ACCOUNT_ID="your-cloudflare-account-id"
export R2_ACCESS_KEY="your-r2-access-key-id"
export R2_SECRET_KEY="your-r2-secret-access-key"

s3-hive \
  --node-id home-nas-01 \
  --bind 127.0.0.1:9000 \
  --zone home-rack \
  --data-dir "$HOME/.s3-hive-data" \
  --access-key "hive-access-change-me" \
  --secret-key "hive-secret-change-me" \
  --cluster-secret "hive-cluster-secret-change-me" \
  --s3-witness "r2-offsite|https://${R2_ACCOUNT_ID}.r2.cloudflarestorage.com|s3hive-witness|${R2_ACCESS_KEY}|${R2_SECRET_KEY}|auto|cloud-r2|hive-shards/"
```

---

## Option B: Backblaze B2 (Low Cost Per-GB Storage)

```bash
export B2_REGION="us-west-004"
export B2_KEY_ID="your-b2-key-id"
export B2_APP_KEY="your-b2-application-key"

s3-hive \
  --node-id home-nas-01 \
  --bind 127.0.0.1:9000 \
  --zone home-rack \
  --data-dir "$HOME/.s3-hive-data" \
  --access-key "hive-access-change-me" \
  --secret-key "hive-secret-change-me" \
  --cluster-secret "hive-cluster-secret-change-me" \
  --s3-witness "b2-offsite|https://s3.${B2_REGION}.backblazeb2.com|s3hive-witness|${B2_KEY_ID}|${B2_APP_KEY}|${B2_REGION}|cloud-b2|hive-shards/"
```

---

## Attaching via Environment Variable (Docker / systemd)

```bash
S3_HIVE_S3_WITNESS="r2-offsite|https://ACCOUNT_ID.r2.cloudflarestorage.com|s3hive-witness|ACCESS|SECRET|auto|cloud-r2|hive-shards/"
```

You can also attach or inspect witnesses live in the Web UI (`http://127.0.0.1:9000/ui`) or desktop app without restarting the node.
