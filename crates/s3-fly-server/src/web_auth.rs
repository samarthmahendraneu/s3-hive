use axum::http::{uri::Authority, HeaderMap};
use parking_lot::RwLock;
use s3_fly_core::crypto::{enforce_private_file_perms, hash_passcode_argon2, verify_passcode_hash};
use std::collections::HashSet;
use std::net::{IpAddr, SocketAddr};
use std::path::{Path, PathBuf};
use uuid::Uuid;

pub const DEFAULT_DEV_ACCESS_KEY: &str = "s3flyadmin";
pub const DEFAULT_DEV_SECRET_KEY: &str = "s3flysecretkey";
pub const DEFAULT_DEV_CLUSTER_SECRET: &str = "s3-hive-personal-swarm";

/// Resolved startup security configuration for `s3-fly-node`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedServerSecurity {
    pub bind: String,
    pub is_loopback: bool,
    pub access_key: String,
    pub secret_key: String,
    pub cluster_secret: String,
    pub require_s3_auth: bool,
}

/// Returns `true` ONLY when `bind` targets a loopback interface (`127.0.0.0/8`, `::1`, or `localhost`).
pub fn is_loopback_bind(bind: &str) -> bool {
    let trimmed = bind.trim();
    if let Ok(sock) = trimmed.parse::<SocketAddr>() {
        return sock.ip().is_loopback();
    }
    let host = if let Some(rest) = trimmed.strip_prefix('[') {
        rest.split(']').next().unwrap_or("")
    } else {
        trimmed.rsplit_once(':').map(|(h, _)| h).unwrap_or(trimmed)
    };
    if let Ok(ip) = host.parse::<IpAddr>() {
        return ip.is_loopback();
    }
    host.eq_ignore_ascii_case("localhost")
}

/// Validate and resolve startup credentials and S3 authentication requirements.
///
/// Security invariants:
/// - S3 SigV4 authentication is **enabled (`true`) by default** everywhere.
/// - Disabling S3 auth (`require_s3_auth_override == Some(false)`) is allowed **only** on loopback binds.
/// - Network-facing (non-loopback) binds **must** supply explicit, non-default `access_key`,
///   `secret_key`, and `cluster_secret` values so a public/LAN deployment can never boot with
///   hardcoded demo credentials or unauthenticated S3 endpoints.
pub fn resolve_server_security_config(
    bind: &str,
    explicit_access_key: Option<String>,
    explicit_secret_key: Option<String>,
    explicit_cluster_secret: Option<String>,
    require_s3_auth_override: Option<bool>,
) -> std::result::Result<ResolvedServerSecurity, String> {
    let is_loopback = is_loopback_bind(bind);
    let require_s3_auth = require_s3_auth_override.unwrap_or(true);

    let clean = |opt: Option<String>| -> Option<String> {
        opt.map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
    };
    let explicit_access_key = clean(explicit_access_key);
    let explicit_secret_key = clean(explicit_secret_key);
    let explicit_cluster_secret = clean(explicit_cluster_secret);

    if !is_loopback {
        if !require_s3_auth {
            return Err(format!(
                "refusing to bind network-facing address '{bind}' with S3 authentication disabled; \
                 remove --allow-unauthenticated-s3 / S3_HIVE_ALLOW_UNAUTHENTICATED_S3 (enable S3 SigV4 auth), \
                 or bind to 127.0.0.1:9000 for local-only testing"
            ));
        }
        let access_key = explicit_access_key.ok_or_else(|| {
            format!(
                "refusing to bind network-facing address '{bind}' without explicit S3 credentials; \
                 pass --access-key / --secret-key / --cluster-secret (or set S3_HIVE_ACCESS_KEY, S3_HIVE_SECRET_KEY, S3_HIVE_CLUSTER_SECRET), \
                 or use --bind 127.0.0.1:9000 for local development"
            )
        })?;
        let secret_key = explicit_secret_key.ok_or_else(|| {
            format!(
                "refusing to bind network-facing address '{bind}' without explicit S3 secret key; \
                 set --secret-key / S3_HIVE_SECRET_KEY alongside --access-key"
            )
        })?;
        if access_key == DEFAULT_DEV_ACCESS_KEY || secret_key == DEFAULT_DEV_SECRET_KEY {
            return Err(format!(
                "refusing to bind network-facing address '{bind}' with built-in default dev S3 credentials; \
                 generate unique values for --access-key / S3_HIVE_ACCESS_KEY and --secret-key / S3_HIVE_SECRET_KEY \
                 (e.g. `openssl rand -hex 16`)"
            ));
        }
        let cluster_secret = explicit_cluster_secret.ok_or_else(|| {
            format!(
                "refusing to bind network-facing address '{bind}' without an explicit cluster secret; \
                 set --cluster-secret / S3_HIVE_CLUSTER_SECRET (must match across all nodes in the same hive)"
            )
        })?;
        if cluster_secret == DEFAULT_DEV_CLUSTER_SECRET {
            return Err(format!(
                "refusing to bind network-facing address '{bind}' with built-in default cluster secret; \
                 set a unique --cluster-secret / S3_HIVE_CLUSTER_SECRET (e.g. `openssl rand -hex 24`) shared by your hive nodes"
            ));
        }
        return Ok(ResolvedServerSecurity {
            bind: bind.to_string(),
            is_loopback,
            access_key,
            secret_key,
            cluster_secret,
            require_s3_auth: true,
        });
    }

    Ok(ResolvedServerSecurity {
        bind: bind.to_string(),
        is_loopback,
        access_key: explicit_access_key.unwrap_or_else(|| DEFAULT_DEV_ACCESS_KEY.to_string()),
        secret_key: explicit_secret_key.unwrap_or_else(|| DEFAULT_DEV_SECRET_KEY.to_string()),
        cluster_secret: explicit_cluster_secret
            .unwrap_or_else(|| DEFAULT_DEV_CLUSTER_SECRET.to_string()),
        require_s3_auth,
    })
}

/// Optional passcode protection for LAN / iPhone browsers opening the Aero Hive 3D Web UI (`/ui`).
/// Localhost (`127.0.0.1` / `localhost` / `[::1]`) always stays frictionless unless locked, while
/// external Wi-Fi/LAN browsers prompt for the passcode whenever one is configured.
pub struct WebUiAuth {
    hash_path: PathBuf,
    passcode_hash: RwLock<Option<String>>,
    sessions: RwLock<HashSet<String>>,
}

impl WebUiAuth {
    pub fn open(data_dir: &Path) -> Self {
        let hash_path = data_dir.join("web_ui_passcode.hash");
        let existing = std::fs::read_to_string(&hash_path)
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        Self {
            hash_path,
            passcode_hash: RwLock::new(existing),
            sessions: RwLock::new(HashSet::new()),
        }
    }

    pub fn is_enabled(&self) -> bool {
        self.passcode_hash.read().is_some()
    }

    pub fn set_passcode(&self, passcode: Option<&str>) {
        match passcode.map(str::trim).filter(|s| !s.is_empty()) {
            Some(code) => {
                let h = hash_passcode_argon2(code);
                if let Some(parent) = self.hash_path.parent() {
                    let _ = std::fs::create_dir_all(parent);
                }
                let _ = std::fs::write(&self.hash_path, &h);
                enforce_private_file_perms(&self.hash_path);
                *self.passcode_hash.write() = Some(h);
                self.sessions.write().clear();
            }
            None => {
                let _ = std::fs::remove_file(&self.hash_path);
                *self.passcode_hash.write() = None;
                self.sessions.write().clear();
            }
        }
    }

    pub fn verify_and_issue_token(&self, passcode: &str) -> Option<String> {
        let guard = self.passcode_hash.read();
        let expected = guard.as_deref()?;
        if !verify_passcode_hash(passcode, expected) {
            return None;
        }
        drop(guard);
        let token = format!("s3f-{}", Uuid::new_v4().simple());
        self.sessions.write().insert(token.clone());
        Some(token)
    }

    pub fn is_localhost_request(headers: &HeaderMap) -> bool {
        let Some(host) = headers.get("host") else {
            return true;
        };
        let Some(authority) = host.to_str().ok().and_then(|value| value.parse::<Authority>().ok()) else {
            return false;
        };
        let host = authority.host().trim_matches(['[', ']']);
        host.eq_ignore_ascii_case("localhost") || host.parse::<IpAddr>().is_ok_and(|ip| ip.is_loopback())
    }

    pub fn is_authorized(&self, headers: &HeaderMap) -> bool {
        if !self.is_enabled() {
            return true;
        }
        if Self::is_localhost_request(headers) {
            return true;
        }
        self.has_valid_session_token(headers)
    }

    /// Strict session-token check (does NOT trust spoofable `Host` headers).
    /// Used when deciding whether a Web UI login session may authorize S3 API calls.
    pub fn has_valid_session_token(&self, headers: &HeaderMap) -> bool {
        if !self.is_enabled() {
            return false;
        }
        if let Some(tok) = extract_token(headers) {
            return self.sessions.read().contains(&tok);
        }
        false
    }
}

fn extract_token(headers: &HeaderMap) -> Option<String> {
    if let Some(val) = headers.get("x-s3fly-token").and_then(|v| v.to_str().ok()) {
        let t = val.trim();
        if !t.is_empty() {
            return Some(t.to_string());
        }
    }
    if let Some(cookie_hdr) = headers.get("cookie").and_then(|v| v.to_str().ok()) {
        for part in cookie_hdr.split(';') {
            if let Some((k, v)) = part.trim().split_once('=') {
                if k.trim() == "s3fly_ui_session" && !v.trim().is_empty() {
                    return Some(v.trim().to_string());
                }
            }
        }
    }
    None
}
