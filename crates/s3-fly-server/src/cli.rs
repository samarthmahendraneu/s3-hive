use anyhow::Result;
use clap::{CommandFactory, FromArgMatches, Parser};
use s3_fly_core::crypto::SigV4Credentials;
use s3_fly_core::{DeviceClass, DeviceProfile, ErasureProfile, StorageVisibility};
use crate::{build_router_with_cors, resolve_server_security_config, WebUiAuth};
use s3_fly_swarm::{HiveOrganism, S3WitnessConfig};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tracing_subscriber::EnvFilter;

/// Release builds set `S3_HIVE_VERSION` from the git tag; local builds report the crate version.
const VERSION: &str = match option_env!("S3_HIVE_VERSION") {
    Some(v) if !v.is_empty() => v,
    _ => env!("CARGO_PKG_VERSION"),
};

#[derive(Parser, Debug)]
#[command(
    name = "s3-hive",
    version = VERSION,
    about = "S3-Hive self-hosted peer-to-peer S3-compatible object storage node & gateway"
)]
struct Args {
    /// Unique host/bee node ID in the hive (default: random, saved in the data folder; env: S3_HIVE_NODE_ID)
    #[arg(long)]
    node_id: Option<String>,

    /// Bind address for S3 REST API + Swarm RPC + /_fly/* Control API + Web UI (/ui) (env: S3_HIVE_BIND)
    #[arg(long)]
    bind: Option<String>,

    /// Advertised peer URL reachable by other nodes/containers (env: S3_HIVE_ADVERTISE_ADDR)
    #[arg(long)]
    advertise_addr: Option<String>,

    /// Availability zone / failure domain label (env: S3_HIVE_ZONE)
    #[arg(long)]
    zone: Option<String>,

    /// Local directory for crash-safe shards and S3 catalog (env: S3_HIVE_DATA_DIR)
    #[arg(long)]
    data_dir: Option<PathBuf>,

    /// Number of virtual local hosts to spawn (0 for pure multi-container/multi-host clusters; env: S3_HIVE_VIRTUAL_PEERS)
    #[arg(long)]
    virtual_peers: Option<usize>,

    /// Optional seed peer URL to join an existing hive (env: S3_HIVE_JOIN)
    #[arg(long)]
    join: Option<String>,

    /// Optional comma-separated peer list (`id=http://host:port=zone` or `http://host:port`; env: S3_HIVE_PEERS)
    #[arg(long)]
    peers: Option<String>,

    /// Optional BitTorrent-style Swarm Group magnet link (`s3fly://join?...`) to join on boot (env: S3_HIVE_JOIN_GROUP)
    #[arg(long)]
    join_group: Option<String>,

    /// Device hardware class (`mac_desktop`, `mac_laptop`, `linux_server_nas`, `phone`, `windows_desktop`, `edge_virtual`)
    #[arg(long)]
    device_class: Option<String>,

    /// Human-readable device model label (env: S3_HIVE_DEVICE_MODEL)
    #[arg(long)]
    device_model: Option<String>,

    /// Estimated hardware age in years (env: S3_HIVE_DEVICE_AGE)
    #[arg(long)]
    device_age: Option<f64>,

    /// Override Reed-Solomon data shards k (env: S3_HIVE_ERASURE_DATA)
    #[arg(long)]
    erasure_data: Option<usize>,

    /// Override Reed-Solomon parity shards m (env: S3_HIVE_ERASURE_PARITY)
    #[arg(long)]
    erasure_parity: Option<usize>,

    /// Disable external iroh N0 relay startup (env: S3_HIVE_DISABLE_IROH=true)
    #[arg(long, default_value_t = false)]
    disable_iroh: bool,

    /// Optional per-node hard disk storage quota in MiB (0 = unlimited; env: S3_HIVE_QUOTA_MB)
    #[arg(long)]
    storage_quota_mb: Option<u64>,

    /// Optional chunked streaming stripe size in KiB (default 4096 KiB = 4 MiB; env: S3_HIVE_STRIPE_SIZE_KB)
    #[arg(long)]
    stripe_size_kb: Option<usize>,

    /// Optional background Macrophage/Youth repair bandwidth cap in MiB/s (default 16; env: S3_HIVE_REPAIR_BUDGET_MBPS)
    #[arg(long)]
    repair_budget_mbps: Option<u64>,

    /// Cluster master secret for SSE-S3 AES-256-GCM at-rest encryption (env: S3_HIVE_CLUSTER_SECRET)
    #[arg(long)]
    cluster_secret: Option<String>,

    /// AWS SigV4 Access Key ID (env: S3_HIVE_ACCESS_KEY)
    #[arg(long)]
    access_key: Option<String>,

    /// AWS SigV4 Secret Access Key (env: S3_HIVE_SECRET_KEY)
    #[arg(long)]
    secret_key: Option<String>,

    /// Require valid AWS SigV4 Authorization header (or presigned query) on S3 API calls (default: true; env: S3_HIVE_REQUIRE_S3_AUTH)
    #[arg(long, default_value_t = false)]
    require_s3_auth: bool,

    /// Explicitly allow unsigned S3 requests on loopback binds ONLY (env: S3_HIVE_ALLOW_UNAUTHENTICATED_S3=true)
    #[arg(long, default_value_t = false)]
    allow_unauthenticated_s3: bool,

    /// Attach a bidirectional local sync folder on boot (`local_path:bucket[:scope[:prefix]]`; env: S3_HIVE_SYNC_FOLDER)
    #[arg(long)]
    sync_folder: Vec<String>,

    /// Attach an encrypted S3 Cloud Witness on boot (`id|endpoint|bucket|access_key|secret_key[|region][|zone][|prefix]`; env: S3_HIVE_S3_WITNESS)
    #[arg(long)]
    s3_witness: Vec<String>,

    /// Optional Web UI passcode hash/secret on boot (env: S3_HIVE_WEB_PASSCODE)
    #[arg(long)]
    web_passcode: Option<String>,

    /// Browser origin allowed to call the S3 API cross-origin, repeatable, or `*` (default: none; env: S3_HIVE_CORS_ORIGINS, comma-separated)
    #[arg(long = "cors-origin")]
    cors_origins: Vec<String>,
}

/// Every computer in a hive needs its own id, so a new data folder gets a random one. Folders made
/// before that keep the old shared default, because their files are stored under it.
pub fn load_or_create_node_id(data_dir: &Path) -> std::io::Result<String> {
    const OLD_DEFAULT: &str = "bee-queen-01";
    let file = data_dir.join("node_id");
    if let Ok(saved) = std::fs::read_to_string(&file) {
        if !saved.trim().is_empty() {
            return Ok(saved.trim().to_string());
        }
    }
    let id = if data_dir.join("nodes").join(OLD_DEFAULT).exists() {
        OLD_DEFAULT.to_string()
    } else {
        format!("bee-{}", &uuid::Uuid::new_v4().simple().to_string()[..8])
    };
    std::fs::create_dir_all(data_dir)?;
    std::fs::write(&file, &id)?;
    Ok(id)
}

fn env_str(key: &str) -> Option<String> {
    std::env::var(key).ok().filter(|s| !s.trim().is_empty())
}

/// Parse a `--sync-folder` spec (`local_path:bucket[:scope[:prefix]]`).
///
/// Handles Windows drive-letter prefixes (`C:\...` or `C:/...`) so the drive
/// letter stays with the local path instead of being split off as a bucket.
/// Extended-length/device prefixes (`\\?\C:\...`, `\\.\C:\...`, and the
/// forward-slash forms) carry a drive colon of their own and are split off
/// the same way; plain UNC paths contain no colon before the bucket
/// separator, so they need no special handling. Drive-relative paths
/// (`C:folder`) are intentionally unsupported: without a separator after
/// the colon there is no way to tell the drive colon from the bucket
/// separator in this format — use the `C:\` or `C:/` form.
/// Returns `None` when no bucket field is present, or the path/bucket
/// field is empty (a typo must not silently slugify to a default bucket).
fn parse_sync_folder_spec(
    spec: &str,
) -> Option<(PathBuf, String, StorageVisibility, String)> {
    let spec = spec.trim();
    let (drive_prefix, rest) = match spec.as_bytes() {
        // `\\?\C:\...`, `\\.\C:\...`, `//?/C:/...`, `//./C:/...`
        [b'\\' | b'/', b'\\' | b'/', b'?' | b'.', b'\\' | b'/', drive, b':', sep, ..]
            if drive.is_ascii_alphabetic() && (*sep == b'\\' || *sep == b'/') =>
        {
            (&spec[..6], &spec[6..])
        }
        [drive, b':', sep, ..]
            if drive.is_ascii_alphabetic() && (*sep == b'\\' || *sep == b'/') =>
        {
            (&spec[..2], &spec[2..])
        }
        _ => ("", spec),
    };
    let parts: Vec<&str> = rest.split(':').map(str::trim).collect();
    if parts.len() < 2 {
        return None;
    }
    if parts[0].is_empty() || parts[1].is_empty() {
        return None;
    }
    let local_path = PathBuf::from(format!("{drive_prefix}{}", parts[0]));
    let bucket = s3_fly_core::slugify_bucket(parts[1]);
    let scope = parts
        .get(2)
        .and_then(|s| StorageVisibility::from_str_loose(s))
        .unwrap_or(StorageVisibility::Common);
    let prefix = parts.get(3).map(|s| (*s).to_string()).unwrap_or_default();
    Some((local_path, bucket, scope, prefix))
}

/// Run the S3-Hive server CLI under the given binary name (`s3-hive` or `s3-fly-node`).
pub async fn run_cli(bin_name: &'static str) -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")),
        )
        .init();

    let cmd = Args::command().name(bin_name);
    let matches = cmd.get_matches();
    let args = Args::from_arg_matches(&matches)?;

    let bind = args
        .bind
        .or_else(|| env_str("S3_HIVE_BIND"))
        .unwrap_or_else(|| "127.0.0.1:9000".to_string());
    let advertise_addr = args.advertise_addr.or_else(|| env_str("S3_HIVE_ADVERTISE_ADDR"));
    let zone = args
        .zone
        .or_else(|| env_str("S3_HIVE_ZONE"))
        .unwrap_or_else(|| "az-alpha".to_string());
    let data_dir = args
        .data_dir
        .or_else(|| env_str("S3_HIVE_DATA_DIR").map(PathBuf::from))
        .unwrap_or_else(|| PathBuf::from("./.s3-fly-data"));
    let node_id = match args.node_id.or_else(|| env_str("S3_HIVE_NODE_ID")) {
        Some(id) => id,
        None => load_or_create_node_id(&data_dir)?,
    };
    let virtual_peers = args
        .virtual_peers
        .or_else(|| env_str("S3_HIVE_VIRTUAL_PEERS").and_then(|s| s.parse().ok()))
        .unwrap_or(0);
    let join = args.join.or_else(|| env_str("S3_HIVE_JOIN"));
    let peers = args.peers.or_else(|| env_str("S3_HIVE_PEERS"));
    let join_group = args.join_group.or_else(|| env_str("S3_HIVE_JOIN_GROUP"));
    let device_class = args.device_class.or_else(|| env_str("S3_HIVE_DEVICE_CLASS"));
    let device_model = args.device_model.or_else(|| env_str("S3_HIVE_DEVICE_MODEL"));
    let device_age = args
        .device_age
        .or_else(|| env_str("S3_HIVE_DEVICE_AGE").and_then(|s| s.parse().ok()));
    let erasure_data = args
        .erasure_data
        .or_else(|| env_str("S3_HIVE_ERASURE_DATA").and_then(|s| s.parse().ok()));
    let erasure_parity = args
        .erasure_parity
        .or_else(|| env_str("S3_HIVE_ERASURE_PARITY").and_then(|s| s.parse().ok()));
    let disable_iroh = args.disable_iroh
        || env_str("S3_HIVE_DISABLE_IROH")
            .map(|v| matches!(v.to_ascii_lowercase().as_str(), "1" | "true" | "yes"))
            .unwrap_or(false);
    let storage_quota_mb = args
        .storage_quota_mb
        .or_else(|| env_str("S3_HIVE_QUOTA_MB").and_then(|s| s.parse().ok()));
    let stripe_size_kb = args
        .stripe_size_kb
        .or_else(|| env_str("S3_HIVE_STRIPE_SIZE_KB").and_then(|s| s.parse().ok()));
    let repair_budget_mbps = args
        .repair_budget_mbps
        .or_else(|| env_str("S3_HIVE_REPAIR_BUDGET_MBPS").and_then(|s| s.parse().ok()));
    let explicit_cluster_secret = args
        .cluster_secret
        .or_else(|| env_str("S3_HIVE_CLUSTER_SECRET"));
    let explicit_access_key = args
        .access_key
        .or_else(|| env_str("S3_HIVE_ACCESS_KEY"));
    let explicit_secret_key = args
        .secret_key
        .or_else(|| env_str("S3_HIVE_SECRET_KEY"));
    let allow_unauth_env = env_str("S3_HIVE_ALLOW_UNAUTHENTICATED_S3")
        .map(|v| matches!(v.to_ascii_lowercase().as_str(), "1" | "true" | "yes"))
        .unwrap_or(false);
    let require_s3_auth_override = if args.require_s3_auth {
        Some(true)
    } else if args.allow_unauthenticated_s3 || allow_unauth_env {
        Some(false)
    } else if let Some(v) = env_str("S3_HIVE_REQUIRE_S3_AUTH") {
        match v.to_ascii_lowercase().as_str() {
            "1" | "true" | "yes" => Some(true),
            "0" | "false" | "no" => Some(false),
            _ => Some(true),
        }
    } else {
        None // Defaults to `true` (S3 SigV4 auth required by default!)
    };

    let security = resolve_server_security_config(
        &bind,
        explicit_access_key,
        explicit_secret_key,
        explicit_cluster_secret,
        require_s3_auth_override,
    )
    .map_err(|msg| anyhow::anyhow!(msg))?;
    let cluster_secret = security.cluster_secret;
    let access_key = security.access_key;
    let secret_key = security.secret_key;
    let require_s3_auth = security.require_s3_auth;
    let mut sync_folders = args.sync_folder;
    if let Some(env_sf) = env_str("S3_HIVE_SYNC_FOLDER") {
        for item in env_sf.split(',').map(str::trim).filter(|s| !s.is_empty()) {
            sync_folders.push(item.to_string());
        }
    }
    let mut s3_witnesses = args.s3_witness;
    if let Some(env_w) = env_str("S3_HIVE_S3_WITNESS") {
        for item in env_w.split(',').map(str::trim).filter(|s| !s.is_empty()) {
            s3_witnesses.push(item.to_string());
        }
    }

    let endpoint_url = advertise_addr
        .clone()
        .unwrap_or_else(|| format!("http://{bind}"));

    let creds = SigV4Credentials {
        access_key,
        secret_key,
        region: "us-east-1".to_string(),
    };

    let hive = HiveOrganism::boot(
        &data_dir,
        &node_id,
        &bind,
        &zone,
        virtual_peers,
        &cluster_secret,
        creds,
    )?;

    if let Some(adv) = &advertise_addr {
        hive.set_advertise_addr(adv);
    }

    if device_class.is_some() || device_model.is_some() || device_age.is_some() {
        let cls = device_class
            .as_deref()
            .and_then(DeviceClass::from_str_loose)
            .unwrap_or(DeviceClass::LinuxServerNas);
        let model = device_model
            .clone()
            .unwrap_or_else(|| format!("{} ({node_id})", cls.label()));
        let age = device_age.unwrap_or(0.5);
        hive.set_local_device_profile(DeviceProfile::preset(cls, model, age));
    }

    if let (Some(k), Some(m)) = (erasure_data, erasure_parity) {
        if k >= 1 && m >= 1 {
            hive.cortex.set_recommended_profile(ErasureProfile {
                data_shards: k,
                parity_shards: m,
            });
        }
    }

    if let Some(mb) = storage_quota_mb {
        hive.set_local_quota_bytes(mb.saturating_mul(1024 * 1024));
    }
    if let Some(kb) = stripe_size_kb {
        hive.set_stripe_size(kb.saturating_mul(1024));
    }
    if let Some(mbps) = repair_budget_mbps {
        hive.set_repair_budget_bps(mbps.saturating_mul(1024 * 1024));
    }

    if !disable_iroh {
        if let Err(e) = hive.start_iroh_p2p().await {
            tracing::warn!("iroh P2P startup warning (LAN/HTTP remains active): {e}");
        }
    }

    if let Some(peers_raw) = &peers {
        for item in peers_raw.split(',').map(str::trim).filter(|s| !s.is_empty()) {
            let parts: Vec<&str> = item.split('=').collect();
            match parts.as_slice() {
                [pid, url, pzone] if *pid != node_id => {
                    hive.join_remote_peer(pid, url, pzone);
                }
                [pid, url] if *pid != node_id => {
                    hive.join_remote_peer(pid, url, "az-peer");
                }
                [url] => {
                    let clean_id = url
                        .trim_start_matches("http://")
                        .trim_start_matches("https://")
                        .split(':')
                        .next()
                        .unwrap_or("peer");
                    if clean_id != node_id {
                        hive.join_remote_peer(clean_id, url, "az-peer");
                    }
                }
                _ => {}
            }
        }
    }

    if let Some(seed) = &join {
        hive.join_remote_peer("seed-peer", seed, "az-seed");
    }

    if peers.is_some() || join.is_some() {
        hive.gossip_tick().await;
    }

    if let Some(magnet) = &join_group {
        match hive.join_group_by_magnet(magnet).await {
            Ok(ov) => tracing::info!(
                "Joined Swarm Group '{}' (info_hash {}.., {} pieces synced)",
                ov.group.name,
                &ov.group.metadata_torrent.metadata_info_hash[..10],
                ov.total_pieces
            ),
            Err(e) => tracing::error!("Failed to join group magnet: {e}"),
        }
    }

    for spec in &s3_witnesses {
        let parts: Vec<&str> = spec.split('|').map(str::trim).collect();
        if parts.len() >= 5 {
            let cfg = S3WitnessConfig {
                node_id: parts[0].to_string(),
                endpoint: parts[1].to_string(),
                bucket: parts[2].to_string(),
                access_key: parts[3].to_string(),
                secret_key: parts[4].to_string(),
                region: parts
                    .get(5)
                    .filter(|s| !s.is_empty())
                    .map(|s| (*s).to_string())
                    .unwrap_or_else(|| "us-east-1".to_string()),
                zone: parts
                    .get(6)
                    .filter(|s| !s.is_empty())
                    .map(|s| (*s).to_string())
                    .unwrap_or_else(|| "cloud-witness".to_string()),
                prefix: parts.get(7).map(|s| (*s).to_string()).unwrap_or_default(),
            };
            match hive.attach_s3_witness(cfg) {
                Ok(info) => tracing::info!(
                    "Attached encrypted S3 Cloud Witness '{}' (zone {})",
                    info.id,
                    info.zone
                ),
                Err(e) => tracing::error!("Failed to attach S3 Cloud Witness '{spec}': {e}"),
            }
        } else {
            tracing::warn!(
                "Ignoring malformed --s3-witness '{spec}' (expected id|endpoint|bucket|access_key|secret_key[|region][|zone][|prefix])"
            );
        }
    }

    for spec in &sync_folders {
        let Some((local_path, bucket, scope, prefix)) = parse_sync_folder_spec(spec) else {
            tracing::warn!(
                "Ignoring malformed --sync-folder '{spec}' (expected local_path:bucket[:scope[:prefix]])"
            );
            continue;
        };
        match hive.folder_sync.add_rule(local_path, bucket, prefix, scope) {
            Ok(rule) => tracing::info!(
                "Registered bidirectional sync folder '{}' <-> bucket '{}' ({:?})",
                rule.local_path.display(),
                rule.bucket,
                rule.scope
            ),
            Err(e) => tracing::error!("Failed to register sync folder '{spec}': {e}"),
        }
    }

    let _ = hive.refresh_local_telemetry();
    let _loops = hive.spawn_background_loops();
    let status = hive.organism_status();
    let p2p = hive.p2p_status();

    tracing::info!(
        "S3-Hive node '{}' online at {} (bind {}) | Web UI: {} | hosts={} | profile={} | durability={:.2} nines (effective {:.2}) | s3_auth_required={}",
        node_id,
        endpoint_url,
        bind,
        p2p.web_ui_url,
        status.alive_nodes,
        status.durability.profile.label(),
        status.durability.durability_nines,
        status.durability.effective_durability_nines,
        require_s3_auth,
    );

    let web_auth = Arc::new(WebUiAuth::open(&data_dir));
    if let Some(passcode) = args
        .web_passcode
        .filter(|s| !s.trim().is_empty())
        .or_else(|| env_str("S3_HIVE_WEB_PASSCODE"))
    {
        web_auth.set_passcode(Some(&passcode));
    }
    let mut cors_origins = args.cors_origins;
    if cors_origins.is_empty() {
        cors_origins = env_str("S3_HIVE_CORS_ORIGINS")
            .map(|raw| {
                raw.split(',')
                    .map(|o| o.trim().to_string())
                    .filter(|o| !o.is_empty())
                    .collect()
            })
            .unwrap_or_default();
    }
    let app = build_router_with_cors(
        hive,
        endpoint_url,
        web_auth,
        require_s3_auth,
        &cors_origins,
    );
    let listener = tokio::net::TcpListener::bind(&bind).await?;
    axum::serve(
        listener,
        app.into_make_service_with_connect_info::<std::net::SocketAddr>(),
    )
    .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sync_folder_parser_preserves_windows_drive_letter() {
        let (path, bucket, scope, prefix) =
            parse_sync_folder_spec(r"C:\HiveDemo:demo-bucket:common").unwrap();
        assert_eq!(path, PathBuf::from(r"C:\HiveDemo"));
        assert_eq!(bucket, "demo-bucket");
        assert_eq!(scope, StorageVisibility::Common);
        assert_eq!(prefix, "");

        let (path, bucket, scope, prefix) =
            parse_sync_folder_spec("C:/HiveDemo:demo-bucket:private_vault:docs/incoming").unwrap();
        assert_eq!(path, PathBuf::from("C:/HiveDemo"));
        assert_eq!(bucket, "demo-bucket");
        assert_eq!(scope, StorageVisibility::PrivateVault);
        assert_eq!(prefix, "docs/incoming");
    }

    #[test]
    fn sync_folder_parser_preserves_extended_length_and_unc_prefixes() {
        let (path, bucket, _, _) =
            parse_sync_folder_spec(r"\\?\C:\HiveDemo:demo-bucket:common").unwrap();
        assert_eq!(path, PathBuf::from(r"\\?\C:\HiveDemo"));
        assert_eq!(bucket, "demo-bucket");

        let (path, bucket, _, _) =
            parse_sync_folder_spec(r"\\.\C:\HiveDemo:demo-bucket").unwrap();
        assert_eq!(path, PathBuf::from(r"\\.\C:\HiveDemo"));
        assert_eq!(bucket, "demo-bucket");

        let (path, bucket, _, _) =
            parse_sync_folder_spec("//?/C:/HiveDemo:demo-bucket").unwrap();
        assert_eq!(path, PathBuf::from("//?/C:/HiveDemo"));
        assert_eq!(bucket, "demo-bucket");

        // Plain and extended UNC paths have no colon before the bucket
        // separator, so the plain split already keeps them whole.
        let (path, bucket, _, _) =
            parse_sync_folder_spec(r"\\server\share\HiveDemo:demo-bucket").unwrap();
        assert_eq!(path, PathBuf::from(r"\\server\share\HiveDemo"));
        assert_eq!(bucket, "demo-bucket");

        let (path, bucket, _, _) =
            parse_sync_folder_spec(r"\\?\UNC\server\share\HiveDemo:demo-bucket").unwrap();
        assert_eq!(path, PathBuf::from(r"\\?\UNC\server\share\HiveDemo"));
        assert_eq!(bucket, "demo-bucket");

        // Lowercase drive letters are preserved as written.
        let (path, bucket, _, _) = parse_sync_folder_spec(r"c:\HiveDemo:demo-bucket").unwrap();
        assert_eq!(path, PathBuf::from(r"c:\HiveDemo"));
        assert_eq!(bucket, "demo-bucket");
    }

    #[test]
    fn sync_folder_parser_keeps_spaces_in_path() {
        let (path, bucket, scope, prefix) =
            parse_sync_folder_spec(r"C:\My Hive Demo:demo-bucket:local_only:my docs").unwrap();
        assert_eq!(path, PathBuf::from(r"C:\My Hive Demo"));
        assert_eq!(bucket, "demo-bucket");
        assert_eq!(scope, StorageVisibility::LocalOnly);
        assert_eq!(prefix, "my docs");

        let (path, bucket, scope, prefix) = parse_sync_folder_spec("/home/user/My Hive:demo-bucket")
            .unwrap();
        assert_eq!(path, PathBuf::from("/home/user/My Hive"));
        assert_eq!(bucket, "demo-bucket");
        assert_eq!(scope, StorageVisibility::Common);
        assert_eq!(prefix, "");
    }

    #[test]
    fn sync_folder_parser_keeps_existing_unix_and_relative_rules() {
        let (path, bucket, scope, prefix) =
            parse_sync_folder_spec("/home/user/Documents/FamilySync:family-cloud:common").unwrap();
        assert_eq!(path, PathBuf::from("/home/user/Documents/FamilySync"));
        assert_eq!(bucket, "family-cloud");
        assert_eq!(scope, StorageVisibility::Common);
        assert_eq!(prefix, "");

        let (path, bucket, scope, prefix) =
            parse_sync_folder_spec("sync/incoming:demo-bucket:private_vault:photos/2026").unwrap();
        assert_eq!(path, PathBuf::from("sync/incoming"));
        assert_eq!(bucket, "demo-bucket");
        assert_eq!(scope, StorageVisibility::PrivateVault);
        assert_eq!(prefix, "photos/2026");

        let (path, bucket, scope, prefix) = parse_sync_folder_spec("data:demo-bucket").unwrap();
        assert_eq!(path, PathBuf::from("data"));
        assert_eq!(bucket, "demo-bucket");
        assert_eq!(scope, StorageVisibility::Common);
        assert_eq!(prefix, "");
    }

    #[test]
    fn sync_folder_parser_rejects_specs_without_a_bucket() {
        assert!(parse_sync_folder_spec("only-a-path").is_none());
        assert!(parse_sync_folder_spec(r"C:\HiveDemo").is_none());
        assert!(parse_sync_folder_spec("").is_none());
    }

    #[test]
    fn sync_folder_parser_rejects_empty_path_or_bucket() {
        // Empty bucket must not silently slugify to the "hive-grp" default.
        assert!(parse_sync_folder_spec(r"C:\HiveDemo:").is_none());
        assert!(parse_sync_folder_spec("C:").is_none());
        assert!(parse_sync_folder_spec("/data/:").is_none());
        // Empty path likewise.
        assert!(parse_sync_folder_spec(":demo-bucket").is_none());
        assert!(parse_sync_folder_spec(":").is_none());
    }
}
