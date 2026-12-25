# Multi-Tenant Bucket ACL Policy Templates (Family & Small-Team NAS)

S3-Hive enforces standard **AWS S3 Bucket Policies** (`GET`/`PUT`/`DELETE /{bucket}?policy`) directly on its S3 REST API with `ExplicitDeny > ExplicitAllow > ImplicitDeny` evaluation semantics, `Condition` matching (`StringEquals`, `StringNotEquals`, `StringLike`, `StringNotLike` on `s3:prefix`), and built-in validation (`400 MalformedPolicy` on invalid JSON or cross-bucket ARNs; `404 NoSuchBucketPolicy` when unset).

This guide provides copy-pasteable policy templates for common **family NAS**, **anti-ransomware backup**, **LAN/public read-only sharing**, and **small-team multi-tenant** deployments — and explains how they compose with S3-Hive's **Three Privacy Lanes** and P2P **`DeviceCapability`** ACLs.

---

## How Policy Evaluation Works in S3-Hive

1. **Strict Validation on Write**: `PUT /{bucket}?policy` validates JSON structure, `Version` (`2012-10-17`), non-empty `Statement` / `Action` / `Resource`, and guarantees every `Resource` ARN targets `arn:aws:s3:::<bucket>` or `arn:aws:s3:::<bucket>/*`.
2. **Explicit Deny Always Wins**: Any matching `Effect: "Deny"` statement returns `403 AccessDenied`, even for authenticated SigV4 clients (including batch `POST /{bucket}?delete` requests).
3. **Safe Anonymous Read-Only**: When a `Common` bucket attaches a `Principal: "*"` policy granting `s3:GetObject` (and optionally prefix-scoped `s3:ListBucket`), unauthenticated HTTP clients can fetch those objects without SigV4 even when `--require-s3-auth` is enabled.
   - **Privacy Lane Hard Boundary**: Objects in `PrivateVault` or `LocalOnly` buckets/scopes are **never** exposed to anonymous bucket policies.
4. **Owner Recovery Guarantee**: Authenticated bucket owners retain `GET`/`PUT`/`DELETE /{bucket}?policy` access so an overly strict policy can always be inspected or removed via `aws s3api delete-bucket-policy`.
5. **Template Discovery Endpoint**: Authenticated owners can also fetch all 5 instantiated templates for any bucket as JSON from:
   ```bash
   curl -sS "http://127.0.0.1:9000/_fly/buckets/family-photos/policy-templates" | jq .
   ```

---

## Setup Environment

```bash
export AWS_ACCESS_KEY_ID="your-access-key"
export AWS_SECRET_ACCESS_KEY="your-secret-key"
export AWS_DEFAULT_REGION="us-east-1"
export AWS_REQUEST_CHECKSUM_CALCULATION="when_required"
export S3_HIVE_URL="http://127.0.0.1:9000"
```

---

## Template 1: Family Shared NAS (Read/Write with No-Delete Guard)

Best for a household photo/document bucket where phones, laptops, and Immich/Nextcloud clients can upload and browse freely, while accidental or scripted deletions are blocked at the S3 API boundary.

Save as `family-shared-no-delete.json`:
```json
{
  "Version": "2012-10-17",
  "Id": "s3-hive-family-shared-nodelete-family-photos",
  "Statement": [
    {
      "Sid": "AllowFamilyReadWrite",
      "Effect": "Allow",
      "Principal": "*",
      "Action": [
        "s3:GetObject",
        "s3:PutObject",
        "s3:ListBucket"
      ],
      "Resource": [
        "arn:aws:s3:::family-photos",
        "arn:aws:s3:::family-photos/*"
      ]
    },
    {
      "Sid": "DenyAllObjectDeletes",
      "Effect": "Deny",
      "Principal": "*",
      "Action": [
        "s3:DeleteObject",
        "s3:DeleteObjectVersion"
      ],
      "Resource": "arn:aws:s3:::family-photos/*"
    }
  ]
}
```

Apply and verify:
```bash
aws --endpoint-url "$S3_HIVE_URL" s3 mb s3://family-photos
aws --endpoint-url "$S3_HIVE_URL" s3api put-bucket-policy \
  --bucket family-photos \
  --policy file://family-shared-no-delete.json
```

---

## Template 2: Append-Only Anti-Ransomware Backup Bucket

Best for **Restic**, **Kopia**, or **Duplicati** backup targets. Even if a workstation's S3 credentials are compromised by ransomware, the attacker cannot delete existing snapshots or wipe the bucket. Pair this with S3-Hive's built-in WORM Snapshots and Ransomware Delete-Storm Shield.

Save as `append-only-backup.json`:
```json
{
  "Version": "2012-10-17",
  "Id": "s3-hive-append-only-backup-homelab-backups",
  "Statement": [
    {
      "Sid": "AllowBackupReadsAndWrites",
      "Effect": "Allow",
      "Principal": "*",
      "Action": [
        "s3:GetObject",
        "s3:PutObject",
        "s3:ListBucket",
        "s3:AbortMultipartUpload",
        "s3:ListMultipartUploadParts"
      ],
      "Resource": [
        "arn:aws:s3:::homelab-backups",
        "arn:aws:s3:::homelab-backups/*"
      ]
    },
    {
      "Sid": "DenyDestructiveBackupMutations",
      "Effect": "Deny",
      "Principal": "*",
      "Action": [
        "s3:DeleteObject",
        "s3:DeleteObjectVersion",
        "s3:DeleteBucket"
      ],
      "Resource": [
        "arn:aws:s3:::homelab-backups",
        "arn:aws:s3:::homelab-backups/*"
      ]
    }
  ]
}
```

Apply:
```bash
aws --endpoint-url "$S3_HIVE_URL" s3 mb s3://homelab-backups
aws --endpoint-url "$S3_HIVE_URL" s3api put-bucket-policy \
  --bucket homelab-backups \
  --policy file://append-only-backup.json
```

> **Pruning tip**: When you intentionally run a scheduled `restic forget --prune`, temporarily remove the policy from your trusted admin host (`delete-bucket-policy`), run prune, and re-apply `append-only-backup.json`.

---

## Template 3: Read-Only LAN / Public Share Prefix

Best for sharing a specific subfolder (`public/*`) over your LAN or Tailnet without handing out SigV4 keys — for example, smart-TV media browsing, family event galleries, or static site assets — while keeping sibling prefixes (`private/*`) strictly authenticated.

Save as `public-read-prefix.json`:
```json
{
  "Version": "2012-10-17",
  "Id": "s3-hive-public-readonly-media-share",
  "Statement": [
    {
      "Sid": "PublicReadObjects",
      "Effect": "Allow",
      "Principal": "*",
      "Action": "s3:GetObject",
      "Resource": "arn:aws:s3:::media-share/public/*"
    },
    {
      "Sid": "PublicListBucket",
      "Effect": "Allow",
      "Principal": "*",
      "Action": "s3:ListBucket",
      "Resource": "arn:aws:s3:::media-share",
      "Condition": {
        "StringLike": {
          "s3:prefix": [
            "public",
            "public/*"
          ]
        }
      }
    }
  ]
}
```

Verify unauthenticated access works only inside `public/`:
```bash
# Succeeds (200 OK) with no AWS credentials
curl -i "$S3_HIVE_URL/media-share/public/welcome.txt"
curl -i "$S3_HIVE_URL/media-share?list-type=2&prefix=public/"

# Blocked (403 AccessDenied) outside public/
curl -i "$S3_HIVE_URL/media-share/private/tax-return.pdf"
```

---

## Template 4: Small-Team Prefix Isolation

Best for a small team sharing a single NAS bucket (`studio-shared`) where a member or CI service (`team-design`) should only list and upload inside `design/*` and cannot list sibling prefixes (`finance/`, `hr/`) or delete files.

Save as `team-prefix-isolated.json`:
```json
{
  "Version": "2012-10-17",
  "Id": "s3-hive-team-prefix-studio-shared-design",
  "Statement": [
    {
      "Sid": "AllowTeamPrefixList",
      "Effect": "Allow",
      "Principal": { "AWS": "team-design" },
      "Action": "s3:ListBucket",
      "Resource": "arn:aws:s3:::studio-shared",
      "Condition": {
        "StringLike": {
          "s3:prefix": ["design", "design/*"]
        }
      }
    },
    {
      "Sid": "AllowTeamPrefixObjects",
      "Effect": "Allow",
      "Principal": { "AWS": "team-design" },
      "Action": ["s3:GetObject", "s3:PutObject"],
      "Resource": "arn:aws:s3:::studio-shared/design/*"
    },
    {
      "Sid": "DenyOtherPrefixListing",
      "Effect": "Deny",
      "Principal": { "AWS": "team-design" },
      "Action": "s3:ListBucket",
      "Resource": "arn:aws:s3:::studio-shared",
      "Condition": {
        "StringNotLike": {
          "s3:prefix": ["design", "design/*"]
        }
      }
    },
    {
      "Sid": "DenyTeamPrefixDeletes",
      "Effect": "Deny",
      "Principal": { "AWS": "team-design" },
      "Action": ["s3:DeleteObject", "s3:DeleteObjectVersion"],
      "Resource": "arn:aws:s3:::studio-shared/*"
    }
  ]
}
```

---

## Template 5: Private Owner-Only Lockout (`NotPrincipal`)

Best for locking down a sensitive bucket (`records-vault`) so only the designated owner principal is permitted and every other caller (including guest Pollinator passes) receives an immediate `403 AccessDenied`.

Save as `private-owner-only.json`:
```json
{
  "Version": "2012-10-17",
  "Id": "s3-hive-private-owner-records-vault",
  "Statement": [
    {
      "Sid": "DenyEveryoneExceptOwner",
      "Effect": "Deny",
      "NotPrincipal": { "AWS": "your-owner-access-key" },
      "Action": "s3:*",
      "Resource": [
        "arn:aws:s3:::records-vault",
        "arn:aws:s3:::records-vault/*"
      ]
    }
  ]
}
```

---

## Defense-in-Depth: Combining Bucket Policies, Privacy Lanes & Swarm ACLs

| Layer | Enforced At | Recommended Pairing |
|---|---|---|
| **S3 Bucket Policy** (`s3_fly_core::policy::BucketPolicy`) | HTTP / S3 REST API (`PUT`/`GET`/`DELETE`) | Use `AppendOnlyBackup` or `FamilySharedNoDelete` on shared NAS buckets |
| **Three Privacy Lanes** (`Common` / `PrivateVault` / `LocalOnly`) | Cryptographic encryption & replication scope | Put truly confidential files in a `PrivateVault` bucket (client-side Argon2id + AES-256-GCM; anonymous policies can never read it) |
| **Swarm `DeviceCapability` ACL** (`s3_fly_core::security`) | P2P peer-to-peer mesh replication | Scope non-anchor family devices with `PolicyTemplate::recommended_capability(device_id)` (`can_delete: false`, `can_rotate_keys: false`) |

### Inspect or Remove a Bucket Policy

```bash
# View currently active policy
aws --endpoint-url "$S3_HIVE_URL" s3api get-bucket-policy --bucket family-photos

# Remove policy (restores default owner-authenticated S3 behavior)
aws --endpoint-url "$S3_HIVE_URL" s3api delete-bucket-policy --bucket family-photos
```
