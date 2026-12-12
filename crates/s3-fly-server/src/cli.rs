use anyhow::{anyhow, Result};
use clap::{CommandFactory, FromArgMatches, Parser};
use s3_fly_core::crypto::SigV4Credentials;
use s3_fly_core::{DeviceClass, DeviceProfile, ErasureProfile, StorageVisibility};
use crate::{build_router_with_options, resolve_server_security_config, WebUiAuth};
use s3_fly_swarm::{HiveOrganism, S3WitnessConfig};
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::str::FromStr;
use std::sync::Arc;
use tracing_subscriber::EnvFilter;

#[derive(Parser, Debug)]
#[command(
    name = "s3-hive",
    about = "S3-Hive self-hosted peer-to-peer S3-compatible object storage node & gateway"
)]
struct Args {
    /// Unique host/bee node ID in the hive (env: S3_HIVE_NODE_ID)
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
}

const VALID_DEVICE_CLASSES: &str =
    "mac_desktop, mac_laptop, linux_server_nas, windows_desktop, phone, cloud_witness, edge_virtual";
const VALID_STORAGE_SCOPES: &str = "common, private_vault, local_only";
const MAX_GF256_SHARDS: usize = 255;

fn env_str(key: &str) -> Option<String> {
    std::env::var(key).ok().filter(|s| !s.trim().is_empty())
}

fn parse_env_value<T: FromStr>(key: &str, raw: &str, expected: &str) -> Result<T> {
    let trimmed = raw.trim();
    trimmed.parse::<T>().map_err(|_| {
        anyhow!(
            "Invalid value '{trimmed}' for environment variable {key}; expected {expected}."
        )
    })
}

fn env_parsed<T: FromStr>(key: &str, expected: &str) -> Result<Option<T>> {
    match env_str(key) {
        Some(raw) => parse_env_value(key, &raw, expected).map(Some),
        None => Ok(None),
    }
}

fn parse_bool_str(key: &str, raw: &str) -> Result<bool> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "1" | "true" | "yes" | "on" => Ok(true),
        "0" | "false" | "no" | "off" => Ok(false),
        other => Err(anyhow!(
            "Invalid boolean '{other}' for environment variable {key}; expected true/false, 1/0, or yes/no."
        )),
    }
}

fn env_bool(key: &str) -> Result<Option<bool>> {
    match env_str(key) {
        Some(raw) => parse_bool_str(key, &raw).map(Some),
        None => Ok(None),
    }
}

/// Mask access_key and secret_key inside a pipe-delimited `--s3-witness` spec before logging.
pub(crate) fn redact_s3_witness_spec(spec: &str) -> String {
    let parts: Vec<&str> = spec.split('|').map(str::trim).collect();
    if parts.len() <= 3 {
        return format!(
            "<redacted malformed --s3-witness spec ({} field(s))>",
            parts.len()
        );
    }
    let mut masked: Vec<String> = parts.iter().map(|p| (*p).to_string()).collect();
    if let Some(ak) = masked.get_mut(3) {
        *ak = "***".to_string();
    }
    if let Some(sk) = masked.get_mut(4) {
        *sk = "***".to_string();
    }
    masked.join("|")
}

pub(crate) fn validate_erasure_override(
    erasure_data: Option<usize>,
    erasure_parity: Option<usize>,
) -> Result<Option<ErasureProfile>> {
    match (erasure_data, erasure_parity) {
        (None, None) => Ok(None),
        (Some(_), None) | (None, Some(_)) => Err(anyhow!(
            "Incomplete erasure override: specify BOTH --erasure-data <k> (S3_HIVE_ERASURE_DATA) \
             and --erasure-parity <m> (S3_HIVE_ERASURE_PARITY), e.g. --erasure-data 6 --erasure-parity 4."
        )),
        (Some(k), Some(m)) => {
            if k == 0 || m == 0 {
                return Err(anyhow!(
                    "Invalid erasure override (data={k}, parity={m}): both k and m must be >= 1 \
                     (e.g. --erasure-data 6 --erasure-parity 4)."
                ));
            }
            if k.saturating_add(m) > MAX_GF256_SHARDS {
                return Err(anyhow!(
                    "Invalid erasure override (data={k}, parity={m}): total shards k+m={} exceeds GF(2^8) limit of {MAX_GF256_SHARDS} \
                     (try e.g. --erasure-data 6 --erasure-parity 4).",
                    k.saturating_add(m)
                ));
            }
            Ok(Some(ErasureProfile {
                data_shards: k,
                parity_shards: m,
            }))
        }
    }
}

pub(crate) fn parse_device_class(raw: &str) -> Result<DeviceClass> {
    DeviceClass::from_str_loose(raw).ok_or_else(|| {
        anyhow!(
            "Unknown --device-class / S3_HIVE_DEVICE_CLASS value '{}'; supported values: {VALID_DEVICE_CLASSES}.",
            raw.trim()
        )
    })
}

pub(crate) fn validate_http_url(label: &str, url: &str) -> Result<()> {
    let trimmed = url.trim();
    let rest = trimmed
        .strip_prefix("http://")
        .or_else(|| trimmed.strip_prefix("https://"))
        .ok_or_else(|| {
            anyhow!(
                "Invalid {label} URL '{trimmed}': must start with http:// or https:// (e.g. http://192.168.1.20:9000)."
            )
        })?;
    let host = rest.split('/').next().unwrap_or("").trim();
    if host.is_empty() || host.starts_with(':') {
        return Err(anyhow!(
            "Invalid {label} URL '{trimmed}': missing host name or IP address."
        ));
    }
    Ok(())
}

pub(crate) fn parse_peer_spec(
    item: &str,
    self_node_id: &str,
) -> Result<Option<(String, String, String)>> {
    let parts: Vec<&str> = item.split('=').map(str::trim).collect();
    let (pid, url, zone) = match parts.as_slice() {
        [pid, url, pzone] if !pid.is_empty() && !url.is_empty() && !pzone.is_empty() => {
            ((*pid).to_string(), (*url).to_string(), (*pzone).to_string())
        }
        [pid, url] if !pid.is_empty() && !url.is_empty() => {
            ((*pid).to_string(), (*url).to_string(), "az-peer".to_string())
        }
        [url] if !url.is_empty() => {
            validate_http_url("--peers", url)?;
            let clean_id = url
                .trim_start_matches("http://")
                .trim_start_matches("https://")
                .split('/')
                .next()
                .unwrap_or("peer")
                .split(':')
                .next()
                .filter(|s| !s.is_empty())
                .unwrap_or("peer")
                .to_string();
            (clean_id, (*url).to_string(), "az-peer".to_string())
        }
        _ => {
            return Err(anyhow!(
                "Malformed --peers entry '{item}': expected 'id=http://host:port=zone', 'id=http://host:port', or 'http://host:port'."
            ));
        }
    };
    validate_http_url("--peers", &url)?;
    if pid == self_node_id {
        return Ok(None);
    }
    Ok(Some((pid, url, zone)))
}

pub(crate) fn parse_s3_witness_spec(spec: &str) -> Result<S3WitnessConfig> {
    let redacted = redact_s3_witness_spec(spec);
    let parts: Vec<&str> = spec.split('|').map(str::trim).collect();
    if parts.len() < 5 || parts.len() > 8 {
        return Err(anyhow!(
            "Malformed --s3-witness '{redacted}': expected 5 to 8 '|'-delimited fields \
             'id|endpoint|bucket|access_key|secret_key[|region][|zone][|prefix]' \
             (e.g. 'r2-witness|https://<account>.r2.cloudflarestorage.com|my-bucket|<ak>|<sk>|auto|cloud-witness')."
        ));
    }
    if parts[0].is_empty() || parts[2].is_empty() || parts[3].is_empty() || parts[4].is_empty() {
        return Err(anyhow!(
            "Malformed --s3-witness '{redacted}': id, endpoint, bucket, access_key, and secret_key must all be non-empty."
        ));
    }
    if let Err(e) = validate_http_url("--s3-witness endpoint", parts[1]) {
        return Err(anyhow!("{e} (in '{redacted}')"));
    }
    Ok(S3WitnessConfig {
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
    })
}

/// Split `--sync-folder` (`local_path:bucket[:scope[:prefix]]`) without breaking Windows drive letters like `C:\Users\...`.
pub(crate) fn parse_sync_folder_spec(
    spec: &str,
) -> Result<(PathBuf, String, StorageVisibility, String)> {
    let trimmed = spec.trim();
    let bytes = trimmed.as_bytes();
    let has_windows_drive = bytes.len() >= 3
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && (bytes[2] == b'\\' || bytes[2] == b'/');

    let (drive_prefix, remainder) = if has_windows_drive {
        (&trimmed[..2], &trimmed[2..])
    } else {
        ("", trimmed)
    };

    let parts: Vec<&str> = remainder.splitn(4, ':').map(str::trim).collect();
    if parts.len() < 2 {
        return Err(anyhow!(
            "Malformed --sync-folder '{trimmed}': expected 'local_path:bucket[:scope[:prefix]]' \
             (e.g. '/Users/me/Photos:family-photos:common' or 'C:\\Photos:family-photos:private_vault:2026/')."
        ));
    }

    let local_path_str = format!("{drive_prefix}{}", parts[0]);
    if local_path_str.trim().is_empty() {
        return Err(anyhow!(
            "Malformed --sync-folder '{trimmed}': local_path cannot be empty."
        ));
    }
    let bucket = s3_fly_core::slugify_bucket(parts[1]);
    if bucket.is_empty() || parts[1].is_empty() {
        return Err(anyhow!(
            "Malformed --sync-folder '{trimmed}': bucket name cannot be empty."
        ));
    }
    let scope = match parts.get(2).copied().filter(|s| !s.is_empty()) {
        None => StorageVisibility::Common,
        Some(raw_scope) => StorageVisibility::from_str_loose(raw_scope).ok_or_else(|| {
            anyhow!(
                "Invalid sync folder scope '{raw_scope}' in '--sync-folder {trimmed}'; \
                 expected one of: {VALID_STORAGE_SCOPES}."
            )
        })?,
    };
    let prefix = parts.get(3).map(|s| (*s).to_string()).unwrap_or_default();
    Ok((PathBuf::from(local_path_str), bucket, scope, prefix))
}

pub(crate) fn format_boot_error(data_dir: &Path, err: anyhow::Error) -> anyhow::Error {
    let lower = format!("{err:#}").to_ascii_lowercase();
    let dir_display = data_dir.display();
    let hint = if lower.contains("already open")
        || lower.contains("cannot acquire lock")
        || lower.contains("database already open")
        || lower.contains("resource temporarily unavailable")
    {
        format!(
            "Hint: Another s3-hive node or S3-Hive Desktop instance is already using '{dir_display}'. \
             Stop the other process or pass a separate --data-dir <path> (or S3_HIVE_DATA_DIR)."
        )
    } else if lower.contains("permission denied") || lower.contains("read-only file system") {
        format!(
            "Hint: '{dir_display}' is not writable by the current user. \
             Check directory permissions/ownership or pass a writable --data-dir <path> (or S3_HIVE_DATA_DIR)."
        )
    } else if lower.contains("no space left") || lower.contains("disk full") {
        format!(
            "Hint: The filesystem hosting '{dir_display}' is full. \
             Free disk space or point --data-dir to a volume with available capacity."
        )
    } else {
        format!(
            "Hint: Verify --data-dir '{dir_display}' is accessible, writable, and not shared concurrently with another s3-hive process."
        )
    };
    anyhow!("Failed to boot S3-Hive node in '{dir_display}': {err:#}\n{hint}")
}

pub(crate) fn format_bind_error(bind: &str, err: std::io::Error) -> anyhow::Error {
    let port = bind.rsplit_once(':').map(|(_, p)| p).unwrap_or("9000");
    let hint = match err.kind() {
        ErrorKind::AddrInUse => format!(
            "Hint: Port {port} on '{bind}' is already in use by another process. \
             Inspect listeners (e.g. `lsof -i :{port}` on macOS/Linux) or start on another port with `--bind 127.0.0.1:9001` (or `S3_HIVE_BIND`)."
        ),
        ErrorKind::PermissionDenied => format!(
            "Hint: Binding '{bind}' was denied by the OS (ports below 1024 require elevated privileges). \
             Use an unprivileged port such as `--bind 127.0.0.1:9000`."
        ),
        ErrorKind::AddrNotAvailable => format!(
            "Hint: The IP address in '{bind}' is not assigned to a local network interface. \
             Use `--bind 127.0.0.1:{port}` for local access or `--bind 0.0.0.0:{port}` (with explicit credentials) for LAN/Docker."
        ),
        ErrorKind::InvalidInput => format!(
            "Hint: '{bind}' is not a valid socket address. Use `host:port` syntax such as `127.0.0.1:9000`, `0.0.0.0:9000`, or `[::1]:9000`."
        ),
        _ => format!(
            "Hint: Verify `--bind {bind}` (`S3_HIVE_BIND`) uses valid `host:port` syntax and an available local interface."
        ),
    };
    anyhow!("Failed to bind S3-Hive listener on '{bind}': {err}\n{hint}")
}

pub(crate) fn format_magnet_error(magnet: &str, err: &str) -> String {
    let trimmed = magnet.trim();
    if !trimmed.starts_with("s3fly://join?") {
        format!(
            "Failed to join group magnet: {err}. Hint: copy the full invite link starting with 's3fly://join?...' from S3-Hive Desktop or Web UI."
        )
    } else {
        format!(
            "Failed to join group magnet: {err}. Hint: verify the inviter node is online and reachable over Wi-Fi/LAN or iroh P2P, and that the magnet link was not truncated."
        )
    }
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

    let node_id = args
        .node_id
        .or_else(|| env_str("S3_HIVE_NODE_ID"))
        .unwrap_or_else(|| "bee-queen-01".to_string());
    let bind = args
        .bind
        .or_else(|| env_str("S3_HIVE_BIND"))
        .unwrap_or_else(|| "127.0.0.1:9000".to_string());
    let advertise_addr = args.advertise_addr.or_else(|| env_str("S3_HIVE_ADVERTISE_ADDR"));
    if let Some(adv) = &advertise_addr {
        validate_http_url("--advertise-addr / S3_HIVE_ADVERTISE_ADDR", adv)?;
    }
    let zone = args
        .zone
        .or_else(|| env_str("S3_HIVE_ZONE"))
        .unwrap_or_else(|| "az-alpha".to_string());
    let data_dir = args
        .data_dir
        .or_else(|| env_str("S3_HIVE_DATA_DIR").map(PathBuf::from))
        .unwrap_or_else(|| PathBuf::from("./.s3-fly-data"));
    let virtual_peers = match args.virtual_peers {
        Some(v) => v,
        None => env_parsed("S3_HIVE_VIRTUAL_PEERS", "a non-negative integer (e.g. 0 or 5)")?
            .unwrap_or(0),
    };
    let join = args.join.or_else(|| env_str("S3_HIVE_JOIN"));
    if let Some(seed) = &join {
        validate_http_url("--join / S3_HIVE_JOIN", seed)?;
    }
    let peers = args.peers.or_else(|| env_str("S3_HIVE_PEERS"));
    let join_group = args.join_group.or_else(|| env_str("S3_HIVE_JOIN_GROUP"));
    let device_class = args.device_class.or_else(|| env_str("S3_HIVE_DEVICE_CLASS"));
    let parsed_device_class = match device_class.as_deref() {
        Some(raw) => Some(parse_device_class(raw)?),
        None => None,
    };
    let device_model = args.device_model.or_else(|| env_str("S3_HIVE_DEVICE_MODEL"));
    let device_age = match args.device_age {
        Some(v) => Some(v),
        None => env_parsed("S3_HIVE_DEVICE_AGE", "a non-negative number of years (e.g. 1.5)")?,
    };
    if let Some(age) = device_age {
        if !age.is_finite() || age < 0.0 {
            return Err(anyhow!(
                "Invalid --device-age / S3_HIVE_DEVICE_AGE value '{age}': expected a non-negative finite number of years (e.g. 0.5 or 3.0)."
            ));
        }
    }
    let erasure_data = match args.erasure_data {
        Some(v) => Some(v),
        None => env_parsed("S3_HIVE_ERASURE_DATA", "a positive integer (e.g. 6)")?,
    };
    let erasure_parity = match args.erasure_parity {
        Some(v) => Some(v),
        None => env_parsed("S3_HIVE_ERASURE_PARITY", "a positive integer (e.g. 4)")?,
    };
    let erasure_override = validate_erasure_override(erasure_data, erasure_parity)?;
    let disable_iroh = args.disable_iroh || env_bool("S3_HIVE_DISABLE_IROH")?.unwrap_or(false);
    let storage_quota_mb = match args.storage_quota_mb {
        Some(v) => Some(v),
        None => env_parsed("S3_HIVE_QUOTA_MB", "a non-negative integer in MiB (e.g. 10240)")?,
    };
    let stripe_size_kb = match args.stripe_size_kb {
        Some(v) => Some(v),
        None => env_parsed(
            "S3_HIVE_STRIPE_SIZE_KB",
            "a positive integer in KiB (default 4096)",
        )?,
    };
    if let Some(0) = stripe_size_kb {
        return Err(anyhow!(
            "Invalid --stripe-size-kb / S3_HIVE_STRIPE_SIZE_KB value '0': stripe size must be >= 1 KiB (default 4096 KiB = 4 MiB)."
        ));
    }
    let repair_budget_mbps = match args.repair_budget_mbps {
        Some(v) => Some(v),
        None => env_parsed(
            "S3_HIVE_REPAIR_BUDGET_MBPS",
            "a non-negative integer in MiB/s (default 16)",
        )?,
    };
    let explicit_cluster_secret = args
        .cluster_secret
        .or_else(|| env_str("S3_HIVE_CLUSTER_SECRET"));
    let explicit_access_key = args
        .access_key
        .or_else(|| env_str("S3_HIVE_ACCESS_KEY"));
    let explicit_secret_key = args
        .secret_key
        .or_else(|| env_str("S3_HIVE_SECRET_KEY"));
    let allow_unauth_env = env_bool("S3_HIVE_ALLOW_UNAUTHENTICATED_S3")?.unwrap_or(false);
    let require_s3_auth_override = if args.require_s3_auth {
        Some(true)
    } else if args.allow_unauthenticated_s3 || allow_unauth_env {
        Some(false)
    } else {
        env_bool("S3_HIVE_REQUIRE_S3_AUTH")?
    };

    let security = resolve_server_security_config(
        &bind,
        explicit_access_key,
        explicit_secret_key,
        explicit_cluster_secret,
        require_s3_auth_override,
    )
    .map_err(|msg| anyhow!(msg))?;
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
    )
    .map_err(|e| format_boot_error(&data_dir, e.into()))?;

    if let Some(adv) = &advertise_addr {
        hive.set_advertise_addr(adv);
    }

    if parsed_device_class.is_some() || device_model.is_some() || device_age.is_some() {
        let cls = parsed_device_class.unwrap_or(DeviceClass::LinuxServerNas);
        let model = device_model
            .clone()
            .unwrap_or_else(|| format!("{} ({node_id})", cls.label()));
        let age = device_age.unwrap_or(0.5);
        hive.set_local_device_profile(DeviceProfile::preset(cls, model, age));
    }

    if let Some(profile) = erasure_override {
        hive.cortex.set_recommended_profile(profile);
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
            tracing::warn!(
                "iroh P2P startup warning (LAN/HTTP remains active; pass --disable-iroh in offline/airgapped networks): {e}"
            );
        }
    }

    if let Some(peers_raw) = &peers {
        for item in peers_raw.split(',').map(str::trim).filter(|s| !s.is_empty()) {
            match parse_peer_spec(item, &node_id) {
                Ok(Some((pid, url, pzone))) => {
                    hive.join_remote_peer(&pid, &url, &pzone);
                }
                Ok(None) => {}
                Err(e) => tracing::warn!("Ignoring invalid peer entry: {e}"),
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
            Err(e) => tracing::error!("{}", format_magnet_error(magnet, &e.to_string())),
        }
    }

    for spec in &s3_witnesses {
        match parse_s3_witness_spec(spec) {
            Ok(cfg) => {
                let witness_id = cfg.node_id.clone();
                let witness_endpoint = cfg.endpoint.clone();
                match hive.attach_s3_witness(cfg) {
                    Ok(info) => tracing::info!(
                        "Attached encrypted S3 Cloud Witness '{}' (zone {})",
                        info.id,
                        info.zone
                    ),
                    Err(e) => tracing::error!(
                        "Failed to attach S3 Cloud Witness '{witness_id}' ({witness_endpoint}): {e}. \
                         Hint: verify bucket existence, endpoint URL, clock skew, and R2/B2/S3 credentials."
                    ),
                }
            }
            Err(e) => tracing::warn!("Ignoring S3 Cloud Witness spec: {e}"),
        }
    }

    for spec in &sync_folders {
        match parse_sync_folder_spec(spec) {
            Ok((local_path, bucket, scope, prefix)) => {
                match hive.folder_sync.add_rule(local_path, bucket, prefix, scope) {
                    Ok(rule) => tracing::info!(
                        "Registered bidirectional sync folder '{}' <-> bucket '{}' ({:?})",
                        rule.local_path.display(),
                        rule.bucket,
                        rule.scope
                    ),
                    Err(e) => tracing::error!(
                        "Failed to register sync folder '{spec}': {e}. \
                         Hint: ensure the local directory exists and is readable/writable by s3-hive."
                    ),
                }
            }
            Err(e) => tracing::warn!("Ignoring sync folder spec: {e}"),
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
    let app = build_router_with_options(hive, endpoint_url, web_auth, require_s3_auth);
    let listener = tokio::net::TcpListener::bind(&bind)
        .await
        .map_err(|e| format_bind_error(&bind, e))?;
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
    fn witness_spec_redacts_credentials_even_on_errors() {
        let raw = "r2|https://acct.r2.cloudflarestorage.com|bucket|AKIA_SECRET_ID|SUPER_SECRET_KEY|auto|cloud-witness|prefix/";
        let redacted = redact_s3_witness_spec(raw);
        assert!(!redacted.contains("AKIA_SECRET_ID"));
        assert!(!redacted.contains("SUPER_SECRET_KEY"));
        assert_eq!(
            redacted,
            "r2|https://acct.r2.cloudflarestorage.com|bucket|***|***|auto|cloud-witness|prefix/"
        );

        // Malformed spec with too few fields must also never leak secrets
        let malformed = "r2|not-a-url|SECRET_LEAK_TOKEN";
        let err = parse_s3_witness_spec(malformed).unwrap_err().to_string();
        assert!(!err.contains("SECRET_LEAK_TOKEN"));
        assert!(err.contains("5 to 8"));

        // Invalid endpoint scheme still redacts credentials
        let bad_scheme = "r2|ftp://example.com|bkt|MY_AK|MY_SK";
        let err2 = parse_s3_witness_spec(bad_scheme).unwrap_err().to_string();
        assert!(!err2.contains("MY_AK"));
        assert!(!err2.contains("MY_SK"));
        assert!(err2.contains("http:// or https://"));
    }

    #[test]
    fn sync_folder_spec_handles_posix_and_windows_drive_paths() {
        let (path, bucket, scope, prefix) =
            parse_sync_folder_spec("/Users/alice/Photos:Family Photos:private_vault:2026/trip")
                .unwrap();
        assert_eq!(path, PathBuf::from("/Users/alice/Photos"));
        assert_eq!(bucket, "family-photos");
        assert_eq!(scope, StorageVisibility::PrivateVault);
        assert_eq!(prefix, "2026/trip");

        // Windows drive-letter path must not split C: as local_path and \Users\... as bucket
        let (w_path, w_bucket, w_scope, w_prefix) =
            parse_sync_folder_spec(r"C:\Users\alice\Photos:photos:local_only:raw/").unwrap();
        assert_eq!(w_path, PathBuf::from(r"C:\Users\alice\Photos"));
        assert_eq!(w_bucket, "photos");
        assert_eq!(w_scope, StorageVisibility::LocalOnly);
        assert_eq!(w_prefix, "raw/");

        // Unknown scope gives actionable hint
        let err = parse_sync_folder_spec("/tmp/docs:docs:bogus_lane")
            .unwrap_err()
            .to_string();
        assert!(err.contains("bogus_lane"));
        assert!(err.contains("private_vault"));
    }

    #[test]
    fn env_and_erasure_validation_emit_actionable_errors() {
        assert_eq!(
            parse_env_value::<u64>("S3_HIVE_QUOTA_MB", "1024", "a non-negative integer").unwrap(),
            1024
        );
        let bad_num = parse_env_value::<u64>("S3_HIVE_QUOTA_MB", "10GB", "a non-negative integer")
            .unwrap_err()
            .to_string();
        assert!(bad_num.contains("S3_HIVE_QUOTA_MB"));
        assert!(bad_num.contains("10GB"));

        assert!(parse_bool_str("S3_HIVE_DISABLE_IROH", "YES").unwrap());
        assert!(!parse_bool_str("S3_HIVE_DISABLE_IROH", "0").unwrap());
        let bad_bool = parse_bool_str("S3_HIVE_REQUIRE_S3_AUTH", "maybe")
            .unwrap_err()
            .to_string();
        assert!(bad_bool.contains("S3_HIVE_REQUIRE_S3_AUTH"));
        assert!(bad_bool.contains("true/false"));

        // Erasure validation
        assert!(validate_erasure_override(Some(6), None).is_err());
        assert!(validate_erasure_override(Some(0), Some(4)).is_err());
        assert!(validate_erasure_override(Some(200), Some(60)).is_err());
        let ok_prof = validate_erasure_override(Some(6), Some(4))
            .unwrap()
            .unwrap();
        assert_eq!(ok_prof.data_shards, 6);
        assert_eq!(ok_prof.parity_shards, 4);
    }

    #[test]
    fn peer_device_and_startup_error_hints_are_actionable() {
        assert!(parse_device_class("mac_laptop").is_ok());
        let bad_cls = parse_device_class("toaster").unwrap_err().to_string();
        assert!(bad_cls.contains("mac_desktop"));

        assert_eq!(
            parse_peer_spec("bee-2=http://10.0.0.2:9000=az-b", "bee-1").unwrap(),
            Some((
                "bee-2".to_string(),
                "http://10.0.0.2:9000".to_string(),
                "az-b".to_string()
            ))
        );
        assert_eq!(
            parse_peer_spec("bee-1=http://10.0.0.1:9000=az-a", "bee-1").unwrap(),
            None
        );
        assert!(parse_peer_spec("bee-2=10.0.0.2:9000", "bee-1").is_err());

        let bind_err = format_bind_error(
            "127.0.0.1:9000",
            std::io::Error::new(ErrorKind::AddrInUse, "address in use"),
        )
        .to_string();
        assert!(bind_err.contains("already in use"));
        assert!(bind_err.contains("lsof -i :9000"));
        assert!(bind_err.contains("--bind"));

        let boot_err = format_boot_error(
            Path::new("/tmp/hive-data"),
            anyhow!("Database already open. Cannot acquire lock."),
        )
        .to_string();
        assert!(boot_err.contains("Another s3-hive node"));
        assert!(boot_err.contains("--data-dir"));

        let mag_err = format_magnet_error("https://wrong", "bad scheme");
        assert!(mag_err.contains("s3fly://join?"));
    }
}
