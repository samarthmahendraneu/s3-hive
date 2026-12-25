# S3-Hive Ecosystem Recipes

Drop-in configurations for using S3-Hive as your encrypted, self-healing S3 backend or homelab storage swarm.

| Recipe | Best For | Link |
|---|---|---|
| **Restic & Kopia Encrypted Backups** | Multi-machine snapshots with zero cloud rent, verification, and restore | [restic-kopia-backups.md](restic-kopia-backups.md) |
| **Nextcloud & Immich S3 Backends** | Photo libraries, family cloud drives, and automated offsite media sync | [immich-nextcloud-s3.md](immich-nextcloud-s3.md) |
| **Homelab One-Click Templates** | Docker Compose + Tailscale, Unraid, TrueNAS SCALE, CasaOS, and Proxmox LXC | [homelab-templates.md](homelab-templates.md) |
| **Cloudflare R2 & Backblaze B2 Cloud Witness** | Keeping `RS(6,4)` quorum alive when laptops sleep for pennies per month | [cloud-witness-r2-b2.md](cloud-witness-r2-b2.md) |
| **Multi-Tenant Bucket ACL Policy Templates** | Family NAS no-delete guards, append-only backups, read-only LAN prefixes, and team isolation | [multi-tenant-nas-acl.md](multi-tenant-nas-acl.md) |

## Security Reminder

- When binding beyond `127.0.0.1` (for example `0.0.0.0:9000` in Docker or on a LAN/Tailnet), `s3-hive` refuses built-in dev credentials. Set unique values for `S3_HIVE_ACCESS_KEY`, `S3_HIVE_SECRET_KEY`, `S3_HIVE_CLUSTER_SECRET`, and `S3_HIVE_WEB_PASSCODE`.
- Keep HTTP endpoints inside a trusted LAN, WireGuard, or Tailscale tailnet. For cross-internet peer replication, keep `iroh` QUIC P2P enabled (`--disable-iroh` omitted).
- Set `AWS_REQUEST_CHECKSUM_CALCULATION=when_required` for newer AWS SDK v2 clients (`aws` CLI v2, Restic) when talking to path-style S3 endpoints.
