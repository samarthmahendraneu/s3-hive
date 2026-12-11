use crate::web_auth::{is_loopback_bind, WebUiAuth};
use crate::web_ui;
use crate::xml;
use axum::body::Bytes;
use axum::extract::{ConnectInfo, DefaultBodyLimit, Path, Query, Request, State};
use axum::http::{Extensions, HeaderMap, HeaderName, HeaderValue, Method, StatusCode, Uri};
use axum::middleware::{self, Next};
use axum::response::{Html, IntoResponse, Redirect, Response};
use axum::routing::{any, get, post, put};
use axum::{Json, Router};
use chrono::Utc;
use percent_encoding::percent_decode_str;
use s3_fly_core::crypto::{
    blake3_hex, canonical_s3_query, generate_presigned_url, generate_presigned_url_with_params,
    sha256_hex, verify_presigned_query, verify_sigv4_header,
};
use s3_fly_core::{
    DeviceClass, DeviceProfile, EncryptionConfig, S3FlyError, StorageVisibility, VersioningState,
    ViewerContext,
};
use s3_fly_swarm::{
    GossipMessage, HiveOrganism, S3WitnessConfig, TorrentHandshakeReq, TorrentSyncMsg,
    PEER_AUTH_HEADER,
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;
use tower_http::cors::{Any, CorsLayer};
use uuid::Uuid;

#[derive(Clone)]
pub struct AppState {
    pub hive: Arc<HiveOrganism>,
    pub endpoint_url: String,
    pub web_auth: Arc<WebUiAuth>,
    pub require_s3_auth: bool,
}

pub fn build_router(hive: Arc<HiveOrganism>, endpoint_url: String) -> Router {
    let web_auth = Arc::new(WebUiAuth::open(&hive.data_dir));
    build_router_with_options(hive, endpoint_url, web_auth, true)
}

pub fn build_router_with_auth(
    hive: Arc<HiveOrganism>,
    endpoint_url: String,
    web_auth: Arc<WebUiAuth>,
) -> Router {
    build_router_with_options(hive, endpoint_url, web_auth, true)
}

pub fn build_router_with_options(
    hive: Arc<HiveOrganism>,
    endpoint_url: String,
    web_auth: Arc<WebUiAuth>,
    require_s3_auth: bool,
) -> Router {
    let state = AppState {
        hive,
        endpoint_url,
        web_auth,
        require_s3_auth,
    };

    let cors = CorsLayer::new()
        .allow_origin(Any)
        .allow_methods(Any)
        .allow_headers(Any);

    let owner_controls = Router::new()
        .route("/_fly/groups/sync-all", post(fly_sync_all_groups))
        .route("/_fly/groups", get(fly_list_groups).post(fly_create_group))
        .route("/_fly/groups/join", post(fly_join_group))
        .route(
            "/_fly/groups/join-passphrase",
            post(fly_join_group_passphrase),
        )
        .route("/_fly/groups/{id}/torrent", get(fly_inspect_group_torrent))
        .route("/_fly/groups/{id}/sync", post(fly_sync_group))
        .route("/_fly/groups/{id}/devices", post(fly_add_group_device))
        .route("/_fly/groups/{id}/revoke", post(fly_revoke_group_device))
        .route(
            "/_fly/groups/{id}/quota",
            put(fly_set_group_quota).post(fly_set_group_quota),
        )
        .route("/_fly/ui/auth/passcode", post(fly_ui_set_passcode))
        .route(
            "/_fly/pollinators",
            get(fly_list_pollinators).post(fly_issue_pollinator),
        )
        .route(
            "/_fly/pollinators/{id}/revoke",
            post(fly_revoke_pollinator),
        )
        .route("/_fly/vault", get(fly_vault_info))
        .route("/_fly/vault/recover", post(fly_vault_recover))
        .route("/_fly/presign", get(fly_presign))
        .route("/_fly/p2p", get(fly_p2p_status))
        .route("/_fly/events", get(fly_events))
        .route("/_fly/sync-progress", get(fly_sync_progress))
        .route("/_fly/viewer/name", post(fly_set_viewer_name))
        .route("/_fly/buckets", post(fly_create_bucket))
        .route(
            "/_fly/buckets/{bucket}/visibility",
            post(fly_set_bucket_visibility),
        )
        .route(
            "/_fly/buckets/{bucket}/settings",
            post(fly_update_bucket_settings),
        )
        .route_layer(middleware::from_fn_with_state(
            state.clone(),
            require_web_owner,
        ));

    let viewer_controls = Router::new()
        .route("/_fly/viewer", get(fly_viewer))
        .route("/_fly/search", get(fly_search))
        .route("/_fly/buckets", get(fly_list_buckets))
        .route("/_fly/browse/{bucket}", get(fly_browse_bucket))
        .route("/_fly/folders/{bucket}", post(fly_create_folder))
        .route("/_fly/preview/{bucket}/{*key}", get(fly_preview_object))
        .route(
            "/_fly/objects/{bucket}/{*key}",
            get(fly_get_object)
                .put(fly_put_object)
                .delete(fly_delete_object),
        )
        .route_layer(middleware::from_fn_with_state(
            state.clone(),
            require_web_viewer,
        ));

    Router::new()
        .merge(owner_controls)
        .merge(viewer_controls)
        // Built-in Aero Hive 3D Web UI + Mobile PWA Manifest (installable on iPhone / Android!)
        .route("/ui", get(serve_web_ui))
        .route("/ui/", get(serve_web_ui))
        .route("/ui/manifest.json", get(serve_pwa_manifest))
        .route("/_fly/ui/auth/status", get(fly_ui_auth_status))
        .route("/_fly/ui/auth/login", post(fly_ui_auth_login))
        // Organism Control, Device-Aware Weightage & Youth Migration API (JSON)
        .route("/_fly/status", get(fly_status))
        .route("/_fly/nodes", get(fly_nodes))
        .route("/_fly/nodes/join", post(fly_join_node))
        .route("/_fly/nodes/add-device", post(fly_add_typed_device))
        .route("/_fly/nodes/migrate-youth", post(fly_migrate_youth))
        .route("/_fly/nodes/quota", post(fly_set_local_quota))
        .route("/_fly/nodes/telemetry", post(fly_refresh_telemetry))
        .route("/_fly/nodes/{id}/smart-wear", post(fly_report_smart_wear))
        .route("/_fly/nodes/{id}/kill", post(fly_kill_node))
        .route("/_fly/nodes/{id}/revive", post(fly_revive_node))
        // Encrypted S3 Cloud Witness Management (AWS S3 / Backblaze B2 / Cloudflare R2 / MinIO)
        .route(
            "/_fly/witnesses",
            get(fly_list_witnesses).post(fly_attach_witness),
        )
        .route("/_fly/witnesses/{id}/remove", post(fly_remove_witness))
        // Bidirectional Local OS Folder Sync Daemon (Finder / Linux <-> S3-Hive)
        .route(
            "/_fly/sync-folders",
            get(fly_list_sync_folders).post(fly_add_sync_folder),
        )
        .route("/_fly/sync-folders/{id}/run", post(fly_run_sync_folder))
        .route("/_fly/sync-folders/{id}/toggle", post(fly_toggle_sync_folder))
        .route("/_fly/sync-folders/{id}/remove", post(fly_remove_sync_folder))
        .route("/_fly/chaos/corrupt", post(fly_corrupt_shard))
        .route("/_fly/heal", post(fly_heal))
        .route("/_fly/gc", post(fly_gc_orphans))
        .route("/_fly/stripe-size", post(fly_set_stripe_size))
        .route("/_fly/gossip", post(fly_gossip_now))
        .route("/_fly/cache/clear", post(fly_clear_cache))
        .route("/_fly/cortex", get(fly_cortex))
        .route("/_fly/cortex/evolve", post(fly_cortex_evolve))
        .route("/_fly/immune", get(fly_immune))
        // S3-Hive v3: Constrained Optimizer, Interactive Availability Simulator, WORM Snapshots,
        // Dynamic Storage Roles, Shamir Threshold Vault Recovery, PoR Audits & Deterministic Lab
        .route("/_fly/v3/status", get(fly_v3_status))
        .route("/_fly/v3/simulate/erasure", post(fly_v3_simulate_erasure))
        .route("/_fly/v3/optimizer/targets", post(fly_v3_set_targets))
        .route(
            "/_fly/v3/snapshots",
            get(fly_v3_list_snapshots).post(fly_v3_create_snapshot),
        )
        .route(
            "/_fly/v3/snapshots/{id}/restore",
            post(fly_v3_restore_snapshot),
        )
        .route("/_fly/v3/nodes/{id}/role", post(fly_v3_set_node_role))
        .route(
            "/_fly/v3/vault/threshold-split",
            post(fly_v3_threshold_split),
        )
        .route(
            "/_fly/v3/vault/threshold-recover",
            post(fly_v3_threshold_recover),
        )
        .route("/_fly/v3/por/audit", post(fly_v3_por_audit))
        .route("/_fly/v3/lab/run", post(fly_v3_lab_run))
        // Peer-to-Peer Swarm Mesh & BitTorrent Piece RPC
        .route("/_peer/ping", get(peer_ping))
        .route("/_peer/shard/{hash}", put(peer_put_shard).get(peer_get_shard))
        .route("/_peer/gossip", post(peer_gossip))
        .route("/_peer/torrent/handshake", post(peer_torrent_handshake))
        .route("/_peer/torrent/sync", post(peer_torrent_sync))
        .route(
            "/_peer/torrent/piece/{hash}",
            get(peer_torrent_piece).put(peer_torrent_put_piece),
        )
        // Full AWS S3 REST XML API
        .route("/", get(s3_list_buckets))
        .route("/{bucket}", any(s3_bucket_dispatch))
        .route("/{bucket}/", any(s3_bucket_dispatch))
        .route("/{bucket}/{*key}", any(s3_object_dispatch))
        .layer(DefaultBodyLimit::max(2 * 1024 * 1024 * 1024))
        .layer(cors)
        .with_state(state)
}

fn is_local_web_request(state: &AppState, headers: &HeaderMap, extensions: &Extensions) -> bool {
    let local_peer = extensions
        .get::<ConnectInfo<SocketAddr>>()
        .map(|peer| peer.0.ip().is_loopback())
        .unwrap_or_else(|| {
            let bind = state.hive.bind_addr.as_str();
            is_loopback_bind(
                bind.strip_prefix("http://")
                    .or_else(|| bind.strip_prefix("https://"))
                    .unwrap_or(bind),
            )
        });
    let same_origin = headers.get("origin").is_none_or(|origin| {
        origin
            .to_str()
            .ok()
            .and_then(|origin| origin.parse::<Uri>().ok())
            .and_then(|uri| uri.authority().map(ToString::to_string))
            .zip(headers.get("host").and_then(|host| host.to_str().ok()))
            .is_some_and(|(origin, host)| origin.eq_ignore_ascii_case(host))
    });
    local_peer && same_origin && WebUiAuth::is_localhost_request(headers)
}

fn is_web_owner(state: &AppState, request: &Request) -> bool {
    state.web_auth.has_valid_session_token(request.headers())
        || is_local_web_request(state, request.headers(), request.extensions())
}

fn request_has_guest_pass(request: &Request) -> bool {
    let pass = Query::<PassQuery>::try_from_uri(request.uri())
        .ok()
        .and_then(|Query(query)| query.pass);
    extract_pass_token(request.headers(), pass.as_deref()).is_some()
}

async fn require_web_owner(State(state): State<AppState>, request: Request, next: Next) -> Response {
    if request_has_guest_pass(&request) {
        return StatusCode::FORBIDDEN.into_response();
    }
    if !is_web_owner(&state, &request) {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    next.run(request).await
}

async fn require_web_viewer(State(state): State<AppState>, request: Request, next: Next) -> Response {
    if !request_has_guest_pass(&request) && !is_web_owner(&state, &request) {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    next.run(request).await
}

// =============================================================================
// Error & Response Helpers
// =============================================================================

fn s3_err_response(err: S3FlyError, resource: &str) -> Response {
    let req_id = Uuid::new_v4().to_string();
    let status = StatusCode::from_u16(err.status_code()).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
    let body = xml::error_xml(err.s3_code(), &err.to_string(), resource, &req_id);
    (
        status,
        [
            ("content-type", "application/xml"),
            ("x-amz-request-id", req_id.as_str()),
        ],
        body,
    )
        .into_response()
}

fn xml_ok(body: String) -> Response {
    (
        StatusCode::OK,
        [
            ("content-type", "application/xml"),
            ("server", "S3-Fly/0.1 (Bio-Distributed Rust)"),
        ],
        body,
    )
        .into_response()
}

fn parse_query_map(uri: &Uri) -> BTreeMap<String, String> {
    let mut map = BTreeMap::new();
    if let Some(q) = uri.query() {
        for pair in q.split('&') {
            if pair.is_empty() {
                continue;
            }
            if let Some((k, v)) = pair.split_once('=') {
                let kd = percent_decode_str(k).decode_utf8_lossy().to_string();
                let vd = percent_decode_str(v).decode_utf8_lossy().to_string();
                map.insert(kd, vd);
            } else {
                let kd = percent_decode_str(pair).decode_utf8_lossy().to_string();
                map.insert(kd, String::new());
            }
        }
    }
    map
}

fn client_key_from_headers(headers: &HeaderMap) -> String {
    headers
        .get("x-forwarded-for")
        .or_else(|| headers.get("x-fly-client"))
        .and_then(|v| v.to_str().ok())
        .unwrap_or("default-client")
        .to_string()
}

fn check_immune_and_presign(
    state: &AppState,
    method: &Method,
    uri: &Uri,
    headers: &HeaderMap,
    query: &BTreeMap<String, String>,
    body: &[u8],
) -> std::result::Result<(), Response> {
    let client = client_key_from_headers(headers);
    if let Err(wait_ms) = state.hive.immune.check_rate_limit(&client) {
        return Err(s3_err_response(
            S3FlyError::SlowDown(format!("retry after {wait_ms}ms")),
            uri.path(),
        ));
    }

    let mut authenticated = false;

    if query.contains_key("X-Amz-Algorithm") {
        let host = headers
            .get("host")
            .and_then(|v| v.to_str().ok())
            .unwrap_or(&state.hive.bind_addr);
        if let Err(e) = verify_presigned_query(
            method.as_str(),
            uri.path(),
            host,
            query,
            &state.hive.creds,
            Utc::now(),
        ) {
            return Err(s3_err_response(e, uri.path()));
        }
        authenticated = true;
    } else if let Some(auth_hdr) = headers.get("authorization").and_then(|v| v.to_str().ok()) {
        if auth_hdr.starts_with("AWS4-HMAC-SHA256 ") {
            let mut hdr_map = BTreeMap::new();
            for (k, v) in headers.iter() {
                if let Ok(s) = v.to_str() {
                    hdr_map.insert(k.as_str().to_ascii_lowercase(), s.to_string());
                }
            }
            let declared_sha = hdr_map
                .get("x-amz-content-sha256")
                .map(String::as_str)
                .unwrap_or("");
            let actual_sha = sha256_hex(body);
            let payload_hash = if declared_sha == "UNSIGNED-PAYLOAD"
                || declared_sha.starts_with("STREAMING-")
            {
                declared_sha
            } else {
                if !declared_sha.is_empty() && declared_sha != actual_sha {
                    return Err(s3_err_response(
                        S3FlyError::SignatureDoesNotMatch(
                            "x-amz-content-sha256 mismatch with request body".into(),
                        ),
                        uri.path(),
                    ));
                }
                actual_sha.as_str()
            };
            let canonical_query = canonical_s3_query(query);
            if let Err(e) = verify_sigv4_header(
                method.as_str(),
                uri.path(),
                &canonical_query,
                &hdr_map,
                payload_hash,
                auth_hdr,
                &state.hive.creds,
            ) {
                return Err(s3_err_response(e, uri.path()));
            }
            authenticated = true;
        }
    }

    if state.require_s3_auth && !authenticated {
        let is_ui_session = state.web_auth.has_valid_session_token(headers);
        let has_valid_pass = extract_pass_token(headers, query.get("pass").map(String::as_str))
            .and_then(|p| state.hive.resolve_viewer_by_pass(p))
            .is_some();
        if !is_ui_session && !has_valid_pass {
            return Err(s3_err_response(
                S3FlyError::AccessDenied(
                    "S3 request requires AWS SigV4 Authorization header or presigned URL".into(),
                ),
                uri.path(),
            ));
        }
    }

    Ok(())
}

// =============================================================================
// AWS S3 Service & Bucket Endpoints
// =============================================================================

async fn s3_list_buckets(
    State(state): State<AppState>,
    headers: HeaderMap,
    uri: Uri,
) -> Response {
    let query = parse_query_map(&uri);
    // If opened directly in a web browser (`Accept: text/html`) with no S3 query params,
    // redirect cleanly to the matching Aero Hive 3D Web UI (`/ui`). AWS CLI & curl still get pure S3 XML!
    if query.is_empty() {
        if let Some(accept) = headers.get("accept").and_then(|v| v.to_str().ok()) {
            if accept.contains("text/html") {
                return Redirect::temporary("/ui").into_response();
            }
        }
    }
    if let Err(resp) = check_immune_and_presign(&state, &Method::GET, &uri, &headers, &query, b"") {
        return resp;
    }
    let buckets = state.hive.list_buckets();
    xml_ok(xml::list_buckets_xml(&buckets, &state.hive.local_node_id))
}

async fn s3_bucket_dispatch(
    State(state): State<AppState>,
    method: Method,
    Path(bucket): Path<String>,
    uri: Uri,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let query = parse_query_map(&uri);
    if let Err(resp) = check_immune_and_presign(&state, &method, &uri, &headers, &query, &body) {
        return resp;
    }
    let resource = format!("/{bucket}");
    let body = match decode_aws_chunked_if_needed(&headers, body) {
        Ok(decoded) => decoded,
        Err(e) => return s3_err_response(e, &resource),
    };

    // Sub-resources: versioning, encryption, lifecycle, tagging, policy, cors, versions, uploads, delete
    if query.contains_key("versioning") {
        return match method {
            Method::GET => match state.hive.get_bucket(&bucket) {
                Ok(cfg) => xml_ok(xml::versioning_xml(cfg.versioning)),
                Err(e) => s3_err_response(e, &resource),
            },
            Method::PUT => {
                let text = String::from_utf8_lossy(&body);
                let status = xml::extract_tag_values(&text, "Status")
                    .into_iter()
                    .next()
                    .unwrap_or_default();
                let v = match status.as_str() {
                    "Enabled" => VersioningState::Enabled,
                    "Suspended" => VersioningState::Suspended,
                    _ => VersioningState::Disabled,
                };
                match state.hive.set_bucket_versioning(&bucket, v) {
                    Ok(()) => StatusCode::OK.into_response(),
                    Err(e) => s3_err_response(e, &resource),
                }
            }
            _ => StatusCode::METHOD_NOT_ALLOWED.into_response(),
        };
    }

    if query.contains_key("encryption") {
        return match method {
            Method::GET => match state.hive.get_bucket(&bucket) {
                Ok(cfg) => xml_ok(xml::encryption_xml(
                    cfg.encryption.enabled,
                    &cfg.encryption.algorithm,
                )),
                Err(e) => s3_err_response(e, &resource),
            },
            Method::PUT => {
                let text = String::from_utf8_lossy(&body);
                let algo = xml::extract_tag_values(&text, "SSEAlgorithm")
                    .into_iter()
                    .next()
                    .unwrap_or_else(|| "AES256".to_string());
                match state.hive.set_bucket_encryption(
                    &bucket,
                    EncryptionConfig {
                        enabled: true,
                        algorithm: algo,
                    },
                ) {
                    Ok(()) => StatusCode::OK.into_response(),
                    Err(e) => s3_err_response(e, &resource),
                }
            }
            Method::DELETE => match state.hive.set_bucket_encryption(
                &bucket,
                EncryptionConfig {
                    enabled: false,
                    algorithm: "NONE".to_string(),
                },
            ) {
                Ok(()) => StatusCode::NO_CONTENT.into_response(),
                Err(e) => s3_err_response(e, &resource),
            },
            _ => StatusCode::METHOD_NOT_ALLOWED.into_response(),
        };
    }

    if query.contains_key("lifecycle") {
        return match method {
            Method::GET => match state.hive.get_bucket(&bucket) {
                Ok(cfg) => xml_ok(xml::lifecycle_xml(&cfg.lifecycle_rules)),
                Err(e) => s3_err_response(e, &resource),
            },
            Method::PUT => {
                let rules = xml::parse_lifecycle_xml(&String::from_utf8_lossy(&body));
                match state.hive.set_bucket_lifecycle(&bucket, rules) {
                    Ok(()) => StatusCode::OK.into_response(),
                    Err(e) => s3_err_response(e, &resource),
                }
            }
            Method::DELETE => match state.hive.set_bucket_lifecycle(&bucket, Vec::new()) {
                Ok(()) => StatusCode::NO_CONTENT.into_response(),
                Err(e) => s3_err_response(e, &resource),
            },
            _ => StatusCode::METHOD_NOT_ALLOWED.into_response(),
        };
    }

    if query.contains_key("tagging") {
        return match method {
            Method::GET => match state.hive.get_bucket(&bucket) {
                Ok(cfg) => xml_ok(xml::tagging_xml(&cfg.tags)),
                Err(e) => s3_err_response(e, &resource),
            },
            Method::PUT => {
                let tags = xml::parse_tags_xml(&String::from_utf8_lossy(&body));
                match state.hive.set_bucket_tags(&bucket, tags) {
                    Ok(()) => StatusCode::NO_CONTENT.into_response(),
                    Err(e) => s3_err_response(e, &resource),
                }
            }
            Method::DELETE => match state.hive.set_bucket_tags(&bucket, BTreeMap::new()) {
                Ok(()) => StatusCode::NO_CONTENT.into_response(),
                Err(e) => s3_err_response(e, &resource),
            },
            _ => StatusCode::METHOD_NOT_ALLOWED.into_response(),
        };
    }

    if query.contains_key("policy") {
        return match method {
            Method::GET => match state.hive.get_bucket(&bucket) {
                Ok(cfg) => match cfg.policy_json {
                    Some(pol) => (StatusCode::OK, [("content-type", "application/json")], pol)
                        .into_response(),
                    None => s3_err_response(
                        S3FlyError::NoSuchKey("bucket policy not found".into()),
                        &resource,
                    ),
                },
                Err(e) => s3_err_response(e, &resource),
            },
            Method::PUT => {
                let pol = String::from_utf8_lossy(&body).to_string();
                match state.hive.set_bucket_policy(&bucket, Some(pol)) {
                    Ok(()) => StatusCode::NO_CONTENT.into_response(),
                    Err(e) => s3_err_response(e, &resource),
                }
            }
            Method::DELETE => match state.hive.set_bucket_policy(&bucket, None) {
                Ok(()) => StatusCode::NO_CONTENT.into_response(),
                Err(e) => s3_err_response(e, &resource),
            },
            _ => StatusCode::METHOD_NOT_ALLOWED.into_response(),
        };
    }

    if query.contains_key("cors") {
        return match method {
            Method::GET => match state.hive.get_bucket(&bucket) {
                Ok(cfg) => xml_ok(xml::cors_xml(&cfg.cors_rules)),
                Err(e) => s3_err_response(e, &resource),
            },
            Method::PUT => {
                let rules = xml::parse_cors_xml(&String::from_utf8_lossy(&body));
                match state.hive.set_bucket_cors(&bucket, rules) {
                    Ok(()) => StatusCode::OK.into_response(),
                    Err(e) => s3_err_response(e, &resource),
                }
            }
            Method::DELETE => match state.hive.set_bucket_cors(&bucket, Vec::new()) {
                Ok(()) => StatusCode::NO_CONTENT.into_response(),
                Err(e) => s3_err_response(e, &resource),
            },
            _ => StatusCode::METHOD_NOT_ALLOWED.into_response(),
        };
    }

    if query.contains_key("location") && method == Method::GET {
        return match state.hive.get_bucket(&bucket) {
            Ok(cfg) => xml_ok(xml::bucket_location_xml(&cfg.region)),
            Err(e) => s3_err_response(e, &resource),
        };
    }

    if query.contains_key("versions") && method == Method::GET {
        let prefix = query.get("prefix").map(String::as_str).unwrap_or("");
        return match state.hive.list_object_versions(&bucket, prefix) {
            Ok(versions) => xml_ok(xml::list_versions_xml(&bucket, prefix, &versions)),
            Err(e) => s3_err_response(e, &resource),
        };
    }

    if query.contains_key("uploads") && method == Method::GET {
        let prefix = query.get("prefix").map(String::as_str).unwrap_or("");
        let delimiter = query
            .get("delimiter")
            .map(String::as_str)
            .filter(|s| !s.is_empty());
        let key_marker = query
            .get("key-marker")
            .map(String::as_str)
            .filter(|s| !s.is_empty());
        let upload_id_marker = query
            .get("upload-id-marker")
            .map(String::as_str)
            .filter(|s| !s.is_empty());
        let max_uploads = match query.get("max-uploads") {
            Some(raw) => match raw.trim().parse::<usize>() {
                Ok(n) => n.min(1000),
                Err(_) => {
                    return s3_err_response(
                        S3FlyError::InvalidArgument(format!("invalid max-uploads '{raw}'")),
                        &resource,
                    );
                }
            },
            None => 1000,
        };
        return match state.hive.list_multipart_uploads(&bucket) {
            Ok(uploads) => {
                let page = paginate_multipart_uploads(
                    &bucket,
                    uploads,
                    prefix,
                    delimiter,
                    key_marker,
                    upload_id_marker,
                    max_uploads,
                );
                xml_ok(xml::list_multipart_uploads_page_xml(&page))
            }
            Err(e) => s3_err_response(e, &resource),
        };
    }

    if query.contains_key("delete") && method == Method::POST {
        let keys = xml::extract_tag_values(&String::from_utf8_lossy(&body), "Key");
        let client = client_key_from_headers(&headers);
        let mut deleted = Vec::new();
        for key in keys {
            if state.hive.delete_object(&bucket, &key, None, &client).is_ok() {
                deleted.push(key);
            }
        }
        return xml_ok(xml::batch_delete_xml(&deleted));
    }

    // Standard bucket lifecycle operations
    match method {
        Method::PUT => match state.hive.create_bucket(&bucket) {
            Ok(_) => (StatusCode::OK, [("location", resource.as_str())]).into_response(),
            Err(e) => s3_err_response(e, &resource),
        },
        Method::DELETE => match state.hive.delete_bucket(&bucket) {
            Ok(()) => StatusCode::NO_CONTENT.into_response(),
            Err(e) => s3_err_response(e, &resource),
        },
        Method::HEAD => match state.hive.get_bucket(&bucket) {
            Ok(cfg) => (
                StatusCode::OK,
                [
                    ("x-amz-bucket-region", cfg.region.as_str()),
                    ("x-fly-erasure-profile", cfg.erasure_profile.label().as_str()),
                ],
            )
                .into_response(),
            Err(e) => s3_err_response(e, &resource),
        },
        Method::GET => {
            let prefix = query.get("prefix").map(String::as_str).unwrap_or("");
            let delimiter = query.get("delimiter").map(String::as_str);
            let max_keys = query
                .get("max-keys")
                .and_then(|s| s.parse::<usize>().ok())
                .unwrap_or(1000);
            let token = query
                .get("continuation-token")
                .or_else(|| query.get("marker"))
                .map(String::as_str);
            match state
                .hive
                .list_objects_v2(&bucket, prefix, delimiter, max_keys, token)
            {
                Ok(res) => xml_ok(xml::list_objects_v2_xml(&res)),
                Err(e) => s3_err_response(e, &resource),
            }
        }
        _ => StatusCode::METHOD_NOT_ALLOWED.into_response(),
    }
}

// =============================================================================
// AWS S3 Object & Multipart Endpoints
// =============================================================================

async fn s3_object_dispatch(
    State(state): State<AppState>,
    method: Method,
    Path((bucket, key)): Path<(String, String)>,
    uri: Uri,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let query = parse_query_map(&uri);
    if let Err(resp) = check_immune_and_presign(&state, &method, &uri, &headers, &query, &body) {
        return resp;
    }
    let resource = format!("/{bucket}/{key}");
    let body = match decode_aws_chunked_if_needed(&headers, body) {
        Ok(decoded) => decoded,
        Err(e) => return s3_err_response(e, &resource),
    };
    let version_id = query.get("versionId").map(String::as_str);

    // Object Tagging sub-resource
    if query.contains_key("tagging") {
        return match method {
            Method::GET => match state.hive.head_object(&bucket, &key, version_id) {
                Ok(meta) => xml_ok(xml::tagging_xml(&meta.tags)),
                Err(e) => s3_err_response(e, &resource),
            },
            Method::PUT => {
                let tags = xml::parse_tags_xml(&String::from_utf8_lossy(&body));
                match state.hive.set_object_tags(&bucket, &key, version_id, tags) {
                    Ok(()) => StatusCode::OK.into_response(),
                    Err(e) => s3_err_response(e, &resource),
                }
            }
            Method::DELETE => match state
                .hive
                .set_object_tags(&bucket, &key, version_id, BTreeMap::new())
            {
                Ok(()) => StatusCode::NO_CONTENT.into_response(),
                Err(e) => s3_err_response(e, &resource),
            },
            _ => StatusCode::METHOD_NOT_ALLOWED.into_response(),
        };
    }

    // Multipart upload initiation: POST /{bucket}/{key}?uploads
    if query.contains_key("uploads") && method == Method::POST {
        let ct = headers
            .get("content-type")
            .and_then(|v| v.to_str().ok())
            .unwrap_or("application/octet-stream")
            .to_string();
        let user_meta = extract_user_metadata(&headers);
        return match state
            .hive
            .create_multipart_upload(&bucket, &key, ct, user_meta)
        {
            Ok(up) => xml_ok(xml::initiate_multipart_xml(&up)),
            Err(e) => s3_err_response(e, &resource),
        };
    }

    // Multipart operations keyed by ?uploadId=...
    if let Some(upload_id) = query.get("uploadId") {
        let existing_upload = match state.hive.get_multipart_upload(upload_id) {
            Ok(up) if up.bucket == bucket && up.key == key => up,
            Ok(_) => {
                return s3_err_response(S3FlyError::NoSuchUpload(upload_id.clone()), &resource);
            }
            Err(e) => return s3_err_response(e, &resource),
        };
        return match method {
            Method::PUT => {
                let Some(part_num) = query.get("partNumber").and_then(|p| p.parse::<u32>().ok())
                else {
                    return s3_err_response(
                        S3FlyError::InvalidPart("missing partNumber".into()),
                        &resource,
                    );
                };
                // UploadPartCopy when x-amz-copy-source is present
                if let Some(copy_src) = headers
                    .get("x-amz-copy-source")
                    .and_then(|v| v.to_str().ok())
                {
                    let (src_bucket, src_key, src_version_id) = match parse_copy_source(copy_src) {
                        Ok(parsed) => parsed,
                        Err(e) => return s3_err_response(e, &resource),
                    };
                    let viewer = match resolve_s3_viewer(&state, &headers, &query) {
                        Ok(v) => v,
                        Err(resp) => return resp,
                    };
                    let src_meta = match state.hive.head_object(
                        &src_bucket,
                        &src_key,
                        src_version_id.as_deref(),
                    ) {
                        Ok(m) => m,
                        Err(e) => return s3_err_response(e, &resource),
                    };
                    if !viewer.can_view_object(&src_meta) {
                        return s3_err_response(
                            S3FlyError::AccessDenied("access denied for current viewer".into()),
                            &resource,
                        );
                    }
                    if let Some(cond_resp) =
                        evaluate_copy_source_preconditions(&headers, &src_meta, &resource)
                    {
                        return cond_resp;
                    }
                    let part_bytes = if let Some(range_hdr) = headers
                        .get("x-amz-copy-source-range")
                        .and_then(|v| v.to_str().ok())
                    {
                        let (start, end) = match parse_copy_source_range(range_hdr, src_meta.size) {
                            Ok(r) => r,
                            Err(S3FlyError::InvalidRange(msg)) => {
                                return invalid_range_response(
                                    S3FlyError::InvalidRange(msg),
                                    src_meta.size,
                                    &resource,
                                );
                            }
                            Err(e) => return s3_err_response(e, &resource),
                        };
                        match state
                            .hive
                            .get_object_range_for_viewer(
                                &src_bucket,
                                &src_key,
                                src_version_id.as_deref(),
                                start,
                                end,
                                &viewer,
                            )
                            .await
                        {
                            Ok((_, slice, _)) => slice,
                            Err(e) => return s3_err_response(e, &resource),
                        }
                    } else {
                        match state
                            .hive
                            .get_object_for_viewer(
                                &src_bucket,
                                &src_key,
                                src_version_id.as_deref(),
                                &viewer,
                            )
                            .await
                        {
                            Ok((_, bytes)) => bytes,
                            Err(e) => return s3_err_response(e, &resource),
                        }
                    };
                    return match state.hive.upload_part(upload_id, part_num, &part_bytes) {
                        Ok(part) => {
                            let mut resp = xml_ok(xml::copy_part_result_xml(&part));
                            if src_meta.version_id != "null" {
                                insert_header(
                                    resp.headers_mut(),
                                    "x-amz-copy-source-version-id",
                                    &src_meta.version_id,
                                );
                            }
                            resp
                        }
                        Err(e) => s3_err_response(e, &resource),
                    };
                }
                match state.hive.upload_part(upload_id, part_num, &body) {
                    Ok(part) => (
                        StatusCode::OK,
                        [("etag", format!("\"{}\"", part.etag))],
                    )
                        .into_response(),
                    Err(e) => s3_err_response(e, &resource),
                }
            }
            Method::POST => {
                let parts = xml::parse_complete_parts_xml(&String::from_utf8_lossy(&body));
                match state.hive.complete_multipart_upload(upload_id, &parts).await {
                    Ok(meta) => {
                        let loc = format!("{}/{}/{}", state.endpoint_url, meta.bucket, meta.key);
                        xml_ok(xml::complete_multipart_xml(&meta, &loc))
                    }
                    Err(e) => s3_err_response(e, &resource),
                }
            }
            Method::DELETE => match state.hive.abort_multipart_upload(upload_id) {
                Ok(()) => StatusCode::NO_CONTENT.into_response(),
                Err(e) => s3_err_response(e, &resource),
            },
            Method::GET => xml_ok(xml::list_parts_xml(&existing_upload)),
            _ => StatusCode::METHOD_NOT_ALLOWED.into_response(),
        };
    }

    match method {
        Method::PUT => {
            let scope_override = headers
                .get("x-s3fly-scope")
                .and_then(|v| v.to_str().ok())
                .or_else(|| query.get("scope").map(String::as_str))
                .and_then(StorageVisibility::from_str_loose);
            let viewer = match resolve_s3_viewer(&state, &headers, &query) {
                Ok(v) => v,
                Err(resp) => return resp,
            };

            // CopyObject when x-amz-copy-source header is present
            if let Some(copy_src) = headers.get("x-amz-copy-source").and_then(|v| v.to_str().ok()) {
                let (src_bucket, src_key, src_version_id) = match parse_copy_source(copy_src) {
                    Ok(parsed) => parsed,
                    Err(e) => return s3_err_response(e, &resource),
                };
                let metadata_directive = headers
                    .get("x-amz-metadata-directive")
                    .and_then(|v| v.to_str().ok())
                    .map(|s| s.trim().to_ascii_uppercase())
                    .unwrap_or_else(|| "COPY".to_string());
                if metadata_directive != "COPY" && metadata_directive != "REPLACE" {
                    return s3_err_response(
                        S3FlyError::InvalidArgument(format!(
                            "invalid x-amz-metadata-directive '{metadata_directive}'"
                        )),
                        &resource,
                    );
                }

                // Evaluate source metadata visibility & copy-source preconditions in O(1)
                let src_meta = match state.hive.head_object(
                    &src_bucket,
                    &src_key,
                    src_version_id.as_deref(),
                ) {
                    Ok(m) => m,
                    Err(e) => return s3_err_response(e, &resource),
                };
                if !viewer.can_view_object(&src_meta) {
                    return s3_err_response(
                        S3FlyError::AccessDenied("access denied for current viewer".into()),
                        &resource,
                    );
                }
                if let Some(cond_resp) =
                    evaluate_copy_source_preconditions(&headers, &src_meta, &resource)
                {
                    return cond_resp;
                }
                // Evaluate destination conditional write headers (If-None-Match / If-Match)
                if let Some(cond_resp) =
                    evaluate_write_preconditions(&state, &bucket, &key, &headers, &resource)
                {
                    return cond_resp;
                }

                let (src_meta, src_bytes) = match state
                    .hive
                    .get_object_for_viewer(
                        &src_bucket,
                        &src_key,
                        src_version_id.as_deref(),
                        &viewer,
                    )
                    .await
                {
                    Ok(res) => res,
                    Err(e) => return s3_err_response(e, &resource),
                };
                let (ct, user_meta) = if metadata_directive == "REPLACE" {
                    let ct = headers
                        .get("content-type")
                        .and_then(|v| v.to_str().ok())
                        .unwrap_or("application/octet-stream")
                        .to_string();
                    (ct, extract_user_metadata(&headers))
                } else {
                    (src_meta.content_type.clone(), src_meta.user_metadata.clone())
                };

                return match state
                    .hive
                    .put_object_burst(
                        &bucket,
                        &key,
                        src_bytes,
                        ct,
                        user_meta,
                        None,
                        scope_override,
                        Some(&viewer),
                    )
                    .await
                {
                    Ok(meta) => {
                        let mut resp = xml_ok(xml::copy_object_xml(&meta));
                        insert_header(resp.headers_mut(), "x-amz-version-id", &meta.version_id);
                        if src_meta.version_id != "null" {
                            insert_header(
                                resp.headers_mut(),
                                "x-amz-copy-source-version-id",
                                &src_meta.version_id,
                            );
                        }
                        if meta.encrypted {
                            insert_header(
                                resp.headers_mut(),
                                "x-amz-server-side-encryption",
                                "AES256",
                            );
                        }
                        resp
                    }
                    Err(e) => s3_err_response(e, &resource),
                };
            }

            let ct = headers
                .get("content-type")
                .and_then(|v| v.to_str().ok())
                .unwrap_or("application/octet-stream")
                .to_string();
            let user_meta = extract_user_metadata(&headers);

            // Conditional write preconditions (AWS S3 PutObject If-None-Match / If-Match)
            if let Some(cond_resp) =
                evaluate_write_preconditions(&state, &bucket, &key, &headers, &resource)
            {
                return cond_resp;
            }

            match state
                .hive
                .put_object_burst(
                    &bucket,
                    &key,
                    body,
                    ct,
                    user_meta,
                    None,
                    scope_override,
                    Some(&viewer),
                )
                .await
            {
                Ok(meta) => {
                    let mut resp_headers = HeaderMap::new();
                    insert_header(&mut resp_headers, "etag", &format!("\"{}\"", meta.etag));
                    insert_header(&mut resp_headers, "x-amz-version-id", &meta.version_id);
                    insert_header(
                        &mut resp_headers,
                        "x-fly-erasure-profile",
                        &meta.erasure_profile.label(),
                    );
                    insert_header(&mut resp_headers, "x-fly-blake3-root", &meta.blake3_root);
                    insert_header(
                        &mut resp_headers,
                        "x-fly-storage-scope",
                        meta.storage_scope.short_label(),
                    );
                    if meta.encrypted {
                        insert_header(&mut resp_headers, "x-amz-server-side-encryption", "AES256");
                    }
                    (StatusCode::OK, resp_headers).into_response()
                }
                Err(e) => s3_err_response(e, &resource),
            }
        }

        Method::GET => {
            let viewer = match resolve_s3_viewer(&state, &headers, &query) {
                Ok(v) => v,
                Err(resp) => return resp,
            };

            // Evaluate metadata visibility and RFC 9110 conditional headers in O(1) before
            // touching erasure shards or hot cache (prevents unnecessary shard decoding on 304/412
            // and prevents range probing on unauthorized objects).
            let head_meta = match state.hive.head_object(&bucket, &key, version_id) {
                Ok(m) => m,
                Err(e) => return s3_err_response(e, &resource),
            };
            if !viewer.can_view_object(&head_meta) {
                return s3_err_response(
                    S3FlyError::AccessDenied("access denied for current viewer".into()),
                    &resource,
                );
            }
            if let Some(cond_resp) =
                evaluate_read_preconditions(&headers, &head_meta, &resource, false)
            {
                return cond_resp;
            }

            // Fast O(1) Stripe-Selective HTTP 206 Byte-Range Read (respecting If-Range)
            if let Some(range_hdr) = headers.get("range").and_then(|v| v.to_str().ok()) {
                if should_apply_range(&headers, &head_meta) {
                    let (start, end) = match parse_byte_range(range_hdr, head_meta.size as usize) {
                        Ok(r) => r,
                        Err(e) => return invalid_range_response(e, head_meta.size, &resource),
                    };
                    return match state
                        .hive
                        .get_object_range_for_viewer(
                            &bucket,
                            &key,
                            version_id,
                            start as u64,
                            end as u64,
                            &viewer,
                        )
                        .await
                    {
                        Ok((meta, slice, stripes_decoded)) => {
                            let mut resp_headers = build_object_headers(&meta);
                            insert_header(
                                &mut resp_headers,
                                "content-range",
                                &format!("bytes {start}-{end}/{}", meta.size),
                            );
                            insert_header(
                                &mut resp_headers,
                                "content-length",
                                &slice.len().to_string(),
                            );
                            insert_header(
                                &mut resp_headers,
                                "x-hive-stripes-decoded",
                                &stripes_decoded.to_string(),
                            );
                            if let Some(disp) = query.get("response-content-disposition") {
                                insert_header(&mut resp_headers, "content-disposition", disp);
                            } else if query.contains_key("download") {
                                let fname = key.rsplit('/').next().unwrap_or(&key);
                                insert_header(
                                    &mut resp_headers,
                                    "content-disposition",
                                    &format!("attachment; filename=\"{fname}\""),
                                );
                            }
                            (StatusCode::PARTIAL_CONTENT, resp_headers, slice).into_response()
                        }
                        Err(e) => s3_err_response(e, &resource),
                    };
                }
            }

            match state
                .hive
                .get_object_for_viewer(&bucket, &key, version_id, &viewer)
                .await
            {
                Ok((meta, bytes)) => {
                    let mut resp_headers = build_object_headers(&meta);
                    if let Some(disp) = query.get("response-content-disposition") {
                        insert_header(&mut resp_headers, "content-disposition", disp);
                    } else if query.contains_key("download") {
                        let fname = key.rsplit('/').next().unwrap_or(&key);
                        insert_header(
                            &mut resp_headers,
                            "content-disposition",
                            &format!("attachment; filename=\"{fname}\""),
                        );
                    }

                    insert_header(&mut resp_headers, "content-length", &bytes.len().to_string());
                    (StatusCode::OK, resp_headers, bytes).into_response()
                }
                Err(e) => s3_err_response(e, &resource),
            }
        }

        Method::HEAD => {
            let viewer = match resolve_s3_viewer(&state, &headers, &query) {
                Ok(v) => v,
                Err(resp) => return resp,
            };
            match state.hive.head_object(&bucket, &key, version_id) {
                Ok(meta) => {
                    if !viewer.can_view_object(&meta) {
                        return s3_err_response(
                            S3FlyError::AccessDenied("access denied for current viewer".into()),
                            &resource,
                        );
                    }
                    if let Some(cond_resp) =
                        evaluate_read_preconditions(&headers, &meta, &resource, true)
                    {
                        return cond_resp;
                    }
                    let mut resp_headers = build_object_headers(&meta);
                    if let Some(disp) = query.get("response-content-disposition") {
                        insert_header(&mut resp_headers, "content-disposition", disp);
                    } else if query.contains_key("download") {
                        let fname = key.rsplit('/').next().unwrap_or(&key);
                        insert_header(
                            &mut resp_headers,
                            "content-disposition",
                            &format!("attachment; filename=\"{fname}\""),
                        );
                    }
                    insert_header(&mut resp_headers, "content-length", &meta.size.to_string());
                    (StatusCode::OK, resp_headers).into_response()
                }
                Err(e) => s3_err_response(e, &resource),
            }
        }

        Method::DELETE => {
            let viewer = match resolve_s3_viewer(&state, &headers, &query) {
                Ok(v) => v,
                Err(resp) => return resp,
            };
            if viewer.role.is_pollinator() {
                return s3_err_response(
                    S3FlyError::AccessDenied(
                        "Pollinator visitors cannot delete files from the hive".into(),
                    ),
                    &resource,
                );
            }
            let client = client_key_from_headers(&headers);
            match state.hive.delete_object(&bucket, &key, version_id, &client) {
                Ok((is_dm, vid)) => {
                    let mut resp_headers = HeaderMap::new();
                    if is_dm {
                        insert_header(&mut resp_headers, "x-amz-delete-marker", "true");
                    }
                    if let Some(v) = vid {
                        insert_header(&mut resp_headers, "x-amz-version-id", &v);
                    }
                    (StatusCode::NO_CONTENT, resp_headers).into_response()
                }
                Err(e) => s3_err_response(e, &resource),
            }
        }

        _ => StatusCode::METHOD_NOT_ALLOWED.into_response(),
    }
}

fn extract_user_metadata(headers: &HeaderMap) -> BTreeMap<String, String> {
    let mut map = BTreeMap::new();
    for (k, v) in headers {
        let name = k.as_str().to_ascii_lowercase();
        if let Some(meta_k) = name.strip_prefix("x-amz-meta-") {
            if let Ok(val) = v.to_str() {
                map.insert(meta_k.to_string(), val.to_string());
            }
        }
    }
    map
}

fn build_object_headers(meta: &s3_fly_core::ObjectMetadata) -> HeaderMap {
    let mut h = HeaderMap::new();
    insert_header(&mut h, "content-type", &meta.content_type);
    insert_header(&mut h, "etag", &format!("\"{}\"", meta.etag));
    insert_header(&mut h, "accept-ranges", "bytes");
    insert_header(&mut h, "last-modified", &format_http_date(meta.created_at));
    insert_header(&mut h, "x-amz-version-id", &meta.version_id);
    insert_header(&mut h, "x-amz-storage-class", &meta.storage_class);
    insert_header(&mut h, "x-fly-erasure-profile", &meta.erasure_profile.label());
    insert_header(&mut h, "x-fly-blake3-root", &meta.blake3_root);
    if meta.encrypted {
        insert_header(&mut h, "x-amz-server-side-encryption", "AES256");
    }
    for (k, v) in &meta.user_metadata {
        insert_header(&mut h, &format!("x-amz-meta-{k}"), v);
    }
    h
}

fn insert_header(map: &mut HeaderMap, name: &str, value: &str) {
    if let (Ok(hn), Ok(hv)) = (
        HeaderName::from_bytes(name.as_bytes()),
        HeaderValue::from_str(value),
    ) {
        map.insert(hn, hv);
    }
}

fn is_aws_chunked_request(headers: &HeaderMap) -> bool {
    let streaming_sha = headers
        .get("x-amz-content-sha256")
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.trim().starts_with("STREAMING-"));
    let aws_chunked_enc = headers
        .get("content-encoding")
        .and_then(|v| v.to_str().ok())
        .is_some_and(|enc| {
            enc.split(',')
                .map(str::trim)
                .any(|tok| tok.eq_ignore_ascii_case("aws-chunked"))
        });
    streaming_sha || aws_chunked_enc
}

/// Decodes AWS SigV4 streaming (`aws-chunked`) request bodies so clients like
/// `restic` (`minio-go`) and AWS SDK v2 store clean object bytes rather than
/// raw chunk framing.
fn decode_aws_chunked_if_needed(headers: &HeaderMap, body: Bytes) -> s3_fly_core::Result<Bytes> {
    if !is_aws_chunked_request(headers) {
        return Ok(body);
    }

    let expected_len = match headers.get("x-amz-decoded-content-length") {
        Some(v) => {
            let s = v.to_str().map_err(|_| {
                S3FlyError::InvalidArgument("non-UTF-8 x-amz-decoded-content-length".into())
            })?;
            Some(s.trim().parse::<usize>().map_err(|_| {
                S3FlyError::InvalidArgument(format!("invalid x-amz-decoded-content-length '{s}'"))
            })?)
        }
        None => None,
    };

    if body.is_empty() {
        return match expected_len {
            Some(n) if n > 0 => Err(S3FlyError::InvalidArgument(
                "empty aws-chunked body with non-zero x-amz-decoded-content-length".into(),
            )),
            _ => Ok(body),
        };
    }

    let raw = body.as_ref();
    let mut cursor = 0usize;
    let mut out = Vec::with_capacity(expected_len.unwrap_or(raw.len()));
    let mut saw_terminator = false;

    while cursor < raw.len() {
        let Some(crlf_rel) = raw[cursor..].windows(2).position(|w| w == b"\r\n") else {
            return Err(S3FlyError::InvalidArgument(
                "malformed aws-chunked frame: missing CRLF header terminator".into(),
            ));
        };
        let header_line = std::str::from_utf8(&raw[cursor..cursor + crlf_rel]).map_err(|_| {
            S3FlyError::InvalidArgument("non-UTF-8 aws-chunked header line".into())
        })?;
        let size_hex = header_line.split(';').next().unwrap_or("").trim();
        let chunk_size = usize::from_str_radix(size_hex, 16).map_err(|_| {
            S3FlyError::InvalidArgument(format!("invalid aws-chunked chunk size '{size_hex}'"))
        })?;
        cursor += crlf_rel + 2;

        if chunk_size == 0 {
            saw_terminator = true;
            break;
        }

        let Some(data_end) = cursor.checked_add(chunk_size) else {
            return Err(S3FlyError::InvalidArgument(
                "aws-chunked chunk size overflow".into(),
            ));
        };
        let Some(after_crlf) = data_end.checked_add(2) else {
            return Err(S3FlyError::InvalidArgument(
                "aws-chunked chunk length overflow".into(),
            ));
        };
        if after_crlf > raw.len() || &raw[data_end..after_crlf] != b"\r\n" {
            return Err(S3FlyError::InvalidArgument(
                "truncated aws-chunked data chunk or missing trailing CRLF".into(),
            ));
        }
        out.extend_from_slice(&raw[cursor..data_end]);
        cursor = after_crlf;
    }

    if !saw_terminator {
        return Err(S3FlyError::InvalidArgument(
            "truncated aws-chunked payload: missing zero-length terminating chunk".into(),
        ));
    }

    if let Some(expected) = expected_len {
        if out.len() != expected {
            return Err(S3FlyError::InvalidArgument(format!(
                "x-amz-decoded-content-length mismatch: expected {expected}, decoded {}",
                out.len()
            )));
        }
    }

    Ok(Bytes::from(out))
}

fn format_http_date(dt: chrono::DateTime<Utc>) -> String {
    dt.format("%a, %d %b %Y %H:%M:%S GMT").to_string()
}

/// Parse an RFC 9110 §5.6.7 HTTP-date (IMF-fixdate / RFC 2822, RFC 850, or ANSI C asctime).
fn parse_http_date(raw: &str) -> Option<chrono::DateTime<Utc>> {
    let trimmed = raw.trim();
    if let Ok(dt) = chrono::DateTime::parse_from_rfc2822(trimmed) {
        return Some(dt.with_timezone(&Utc));
    }
    if let Ok(naive) = chrono::NaiveDateTime::parse_from_str(trimmed, "%a, %d %b %Y %H:%M:%S GMT")
    {
        return Some(naive.and_utc());
    }
    if let Ok(naive) = chrono::NaiveDateTime::parse_from_str(trimmed, "%A, %d-%b-%y %H:%M:%S GMT")
    {
        return Some(naive.and_utc());
    }
    if let Ok(naive) = chrono::NaiveDateTime::parse_from_str(trimmed, "%a %b %e %H:%M:%S %Y") {
        return Some(naive.and_utc());
    }
    None
}

/// Match an `If-Match` / `If-None-Match` header value against an object's ETag per RFC 9110 §8.8.3.
/// Supports `*`, comma-separated ETag lists, quoted/unquoted values, and strong vs weak comparison.
fn etag_matches(header_val: &str, object_etag: &str, weak_comparison: bool) -> bool {
    let trimmed = header_val.trim();
    if trimmed == "*" {
        return true;
    }
    let clean_target = object_etag.trim().trim_matches('"');
    for candidate in trimmed.split(',') {
        let item = candidate.trim();
        if item.is_empty() {
            continue;
        }
        let tag = if let Some(rest) = item.strip_prefix("W/").or_else(|| item.strip_prefix("w/")) {
            if !weak_comparison {
                continue;
            }
            rest.trim()
        } else {
            item
        };
        if tag.trim_matches('"') == clean_target {
            return true;
        }
    }
    false
}

/// Evaluate RFC 9110 §13.2.2 conditional read headers (`If-Match`, `If-Unmodified-Since`,
/// `If-None-Match`, `If-Modified-Since`) for `GET` and `HEAD` requests.
fn evaluate_read_preconditions(
    headers: &HeaderMap,
    meta: &s3_fly_core::ObjectMetadata,
    resource: &str,
    is_head: bool,
) -> Option<Response> {
    let last_mod_secs = meta.created_at.timestamp();
    let make_412 = |msg: &str| -> Response {
        if is_head {
            let mut h = HeaderMap::new();
            insert_header(&mut h, "x-amz-request-id", &Uuid::new_v4().to_string());
            (StatusCode::PRECONDITION_FAILED, h).into_response()
        } else {
            s3_err_response(S3FlyError::PreconditionFailed(msg.into()), resource)
        }
    };
    let make_304 = || -> Response {
        let mut h = HeaderMap::new();
        insert_header(&mut h, "etag", &format!("\"{}\"", meta.etag));
        insert_header(&mut h, "last-modified", &format_http_date(meta.created_at));
        insert_header(&mut h, "x-amz-version-id", &meta.version_id);
        (StatusCode::NOT_MODIFIED, h).into_response()
    };

    // 1. If-Match (strong comparison) -> 412 Precondition Failed
    if let Some(im) = headers.get("if-match").and_then(|v| v.to_str().ok()) {
        if !etag_matches(im, &meta.etag, false) {
            return Some(make_412("ETag mismatch (If-Match)"));
        }
    } else if let Some(ius) = headers
        .get("if-unmodified-since")
        .and_then(|v| v.to_str().ok())
    {
        // 2. If-Unmodified-Since (evaluated only when If-Match is absent) -> 412
        if let Some(since) = parse_http_date(ius) {
            if last_mod_secs > since.timestamp() {
                return Some(make_412("object modified after If-Unmodified-Since"));
            }
        }
    }

    // 3. If-None-Match (weak comparison) -> 304 Not Modified
    if let Some(inm) = headers.get("if-none-match").and_then(|v| v.to_str().ok()) {
        if etag_matches(inm, &meta.etag, true) {
            return Some(make_304());
        }
    } else if let Some(ims) = headers
        .get("if-modified-since")
        .and_then(|v| v.to_str().ok())
    {
        // 4. If-Modified-Since (evaluated only when If-None-Match is absent) -> 304
        if let Some(since) = parse_http_date(ims) {
            if last_mod_secs <= since.timestamp() {
                return Some(make_304());
            }
        }
    }

    None
}

/// Evaluate RFC 9110 §13.1.5 `If-Range`: returns `true` when `Range` should be applied,
/// or `false` when the server should ignore `Range` and return the full `200 OK` representation.
fn should_apply_range(headers: &HeaderMap, meta: &s3_fly_core::ObjectMetadata) -> bool {
    let Some(if_range) = headers.get("if-range").and_then(|v| v.to_str().ok()) else {
        return true;
    };
    let trimmed = if_range.trim();
    if trimmed.starts_with('"') || trimmed.starts_with("W/") || trimmed.starts_with("w/") {
        etag_matches(trimmed, &meta.etag, false)
    } else if let Some(since) = parse_http_date(trimmed) {
        meta.created_at.timestamp() <= since.timestamp()
    } else {
        trimmed == meta.etag
    }
}

/// Return HTTP `416 Range Not Satisfiable` with the RFC 9110 required `Content-Range: bytes */<len>`.
fn invalid_range_response(err: S3FlyError, total_len: u64, resource: &str) -> Response {
    let mut resp = s3_err_response(err, resource);
    if let Ok(val) = HeaderValue::from_str(&format!("bytes */{total_len}")) {
        resp.headers_mut().insert(HeaderName::from_static("content-range"), val);
    }
    resp
}

fn parse_byte_range(header: &str, total_len: usize) -> s3_fly_core::Result<(usize, usize)> {
    if total_len == 0 {
        return Err(S3FlyError::InvalidRange("empty object".into()));
    }
    let spec = header
        .trim()
        .strip_prefix("bytes=")
        .ok_or_else(|| S3FlyError::InvalidRange(header.into()))?
        .trim();
    let (start_s, end_s) = spec
        .split_once('-')
        .ok_or_else(|| S3FlyError::InvalidRange(header.into()))?;
    let start_s = start_s.trim();
    let end_s = end_s.trim();

    let (start, end) = if start_s.is_empty() {
        let suffix: usize = end_s
            .parse()
            .map_err(|_| S3FlyError::InvalidRange(header.into()))?;
        if suffix == 0 {
            return Err(S3FlyError::InvalidRange(header.into()));
        }
        (total_len.saturating_sub(suffix), total_len - 1)
    } else {
        let start: usize = start_s
            .parse()
            .map_err(|_| S3FlyError::InvalidRange(header.into()))?;
        let end = if end_s.is_empty() {
            total_len - 1
        } else {
            end_s
                .parse::<usize>()
                .map_err(|_| S3FlyError::InvalidRange(header.into()))?
                .min(total_len - 1)
        };
        (start, end)
    };

    if start > end || start >= total_len {
        return Err(S3FlyError::InvalidRange(header.into()));
    }
    Ok((start, end))
}

/// Parse an AWS S3 `x-amz-copy-source` header into `(bucket, key, optional_version_id)`.
/// Supports optional leading `/`, percent-encoded keys/query values, `?versionId=...`,
/// and legacy SDKs that percent-encode the slash between bucket and key (`bucket%2Fkey`).
fn parse_copy_source(raw: &str) -> s3_fly_core::Result<(String, String, Option<String>)> {
    let trimmed_raw = raw.trim();
    let (raw_path, version_id) = match trimmed_raw.split_once('?') {
        Some((path_part, query_part)) => {
            let mut vid = None;
            for pair in query_part.split('&') {
                if let Some((k, v)) = pair.split_once('=') {
                    if k == "versionId" && !v.is_empty() {
                        vid = Some(percent_decode_str(v).decode_utf8_lossy().to_string());
                    }
                }
            }
            (path_part, vid)
        }
        None => (trimmed_raw, None),
    };

    let stripped = raw_path.trim_start_matches('/');
    let (src_bucket, src_key) = if let Some((raw_b, raw_k)) = stripped.split_once('/') {
        (
            percent_decode_str(raw_b).decode_utf8_lossy().to_string(),
            percent_decode_str(raw_k).decode_utf8_lossy().to_string(),
        )
    } else {
        let decoded = percent_decode_str(raw_path).decode_utf8_lossy();
        let dec_trimmed = decoded.trim_start_matches('/');
        let Some((b, k)) = dec_trimmed.split_once('/') else {
            return Err(S3FlyError::InvalidArgument(
                "invalid x-amz-copy-source".into(),
            ));
        };
        (b.to_string(), k.to_string())
    };

    if src_bucket.is_empty() || src_key.is_empty() {
        return Err(S3FlyError::InvalidArgument(
            "invalid x-amz-copy-source".into(),
        ));
    }
    Ok((src_bucket, src_key, version_id))
}

/// Parse AWS S3 `UploadPartCopy` `x-amz-copy-source-range` header (`bytes=first-last`).
/// Both bounds are inclusive zero-based offsets and must lie within `0..total_len`.
fn parse_copy_source_range(header: &str, total_len: u64) -> s3_fly_core::Result<(u64, u64)> {
    let spec = header
        .trim()
        .strip_prefix("bytes=")
        .ok_or_else(|| {
            S3FlyError::InvalidArgument(format!("invalid x-amz-copy-source-range '{header}'"))
        })?
        .trim();
    let (start_s, end_s) = spec.split_once('-').ok_or_else(|| {
        S3FlyError::InvalidArgument(format!("invalid x-amz-copy-source-range '{header}'"))
    })?;
    let start_s = start_s.trim();
    let end_s = end_s.trim();
    if start_s.is_empty() || end_s.is_empty() {
        return Err(S3FlyError::InvalidArgument(format!(
            "x-amz-copy-source-range must specify explicit bytes=first-last: '{header}'"
        )));
    }
    let start = start_s.parse::<u64>().map_err(|_| {
        S3FlyError::InvalidArgument(format!("invalid x-amz-copy-source-range '{header}'"))
    })?;
    let end = end_s.parse::<u64>().map_err(|_| {
        S3FlyError::InvalidArgument(format!("invalid x-amz-copy-source-range '{header}'"))
    })?;
    if start > end {
        return Err(S3FlyError::InvalidArgument(format!(
            "invalid x-amz-copy-source-range '{header}'"
        )));
    }
    if total_len == 0 || end >= total_len {
        return Err(S3FlyError::InvalidRange(header.into()));
    }
    Ok((start, end))
}

/// Evaluate AWS S3 `CopyObject` / `UploadPartCopy` source preconditions:
/// `x-amz-copy-source-if-match`, `x-amz-copy-source-if-unmodified-since`,
/// `x-amz-copy-source-if-none-match`, and `x-amz-copy-source-if-modified-since`.
/// Per AWS S3 specification, any failed precondition returns `412 PreconditionFailed`.
fn evaluate_copy_source_preconditions(
    headers: &HeaderMap,
    src_meta: &s3_fly_core::ObjectMetadata,
    resource: &str,
) -> Option<Response> {
    let last_mod_secs = src_meta.created_at.timestamp();
    let fail = |msg: &str| s3_err_response(S3FlyError::PreconditionFailed(msg.into()), resource);

    if let Some(im) = headers
        .get("x-amz-copy-source-if-match")
        .and_then(|v| v.to_str().ok())
    {
        if !etag_matches(im, &src_meta.etag, false) {
            return Some(fail("ETag mismatch (x-amz-copy-source-if-match)"));
        }
    } else if let Some(ius) = headers
        .get("x-amz-copy-source-if-unmodified-since")
        .and_then(|v| v.to_str().ok())
    {
        if let Some(since) = parse_http_date(ius) {
            if last_mod_secs > since.timestamp() {
                return Some(fail(
                    "source object modified after x-amz-copy-source-if-unmodified-since",
                ));
            }
        }
    }

    if let Some(inm) = headers
        .get("x-amz-copy-source-if-none-match")
        .and_then(|v| v.to_str().ok())
    {
        if etag_matches(inm, &src_meta.etag, true) {
            return Some(fail("ETag matched (x-amz-copy-source-if-none-match)"));
        }
    } else if let Some(ims) = headers
        .get("x-amz-copy-source-if-modified-since")
        .and_then(|v| v.to_str().ok())
    {
        if let Some(since) = parse_http_date(ims) {
            if last_mod_secs <= since.timestamp() {
                return Some(fail(
                    "source object not modified since x-amz-copy-source-if-modified-since",
                ));
            }
        }
    }

    None
}

/// Evaluate AWS S3 destination conditional write preconditions (`If-None-Match` / `If-Match`)
/// shared across `PutObject` and `CopyObject`.
fn evaluate_write_preconditions(
    state: &AppState,
    bucket: &str,
    key: &str,
    headers: &HeaderMap,
    resource: &str,
) -> Option<Response> {
    let if_none_match = headers.get("if-none-match").and_then(|v| v.to_str().ok());
    let if_match = headers.get("if-match").and_then(|v| v.to_str().ok());
    if if_none_match.is_none() && if_match.is_none() {
        return None;
    }

    let existing = match state.hive.head_object(bucket, key, None) {
        Ok(meta) => Some(meta),
        Err(S3FlyError::NoSuchKey(_)) => None,
        Err(e) => return Some(s3_err_response(e, resource)),
    };
    if let Some(inm) = if_none_match {
        if let Some(ref meta) = existing {
            if etag_matches(inm, &meta.etag, true) {
                return Some(s3_err_response(
                    S3FlyError::PreconditionFailed("object already exists (If-None-Match)".into()),
                    resource,
                ));
            }
        }
    }
    if let Some(im) = if_match {
        match existing {
            None => {
                let err = if im.trim() == "*" {
                    S3FlyError::PreconditionFailed("object does not exist (If-Match: *)".into())
                } else {
                    S3FlyError::NoSuchKey(format!("{bucket}/{key}"))
                };
                return Some(s3_err_response(err, resource));
            }
            Some(ref meta) => {
                if !etag_matches(im, &meta.etag, false) {
                    return Some(s3_err_response(
                        S3FlyError::PreconditionFailed("ETag mismatch (If-Match)".into()),
                        resource,
                    ));
                }
            }
        }
    }
    None
}

/// Filter, group, and paginate active multipart uploads per AWS S3 `ListMultipartUploads` rules:
/// sorted lexicographically by `(key, upload_id)`, honoring `prefix`, `delimiter`, `key-marker`,
/// `upload-id-marker` (only active when `key-marker` is present), and `max-uploads`.
fn paginate_multipart_uploads<'a>(
    bucket: &'a str,
    mut uploads: Vec<s3_fly_core::MultipartUpload>,
    prefix: &'a str,
    delimiter: Option<&'a str>,
    key_marker: Option<&'a str>,
    upload_id_marker: Option<&'a str>,
    max_uploads: usize,
) -> xml::ListMultipartUploadsPage<'a> {
    let effective_uid_marker = key_marker.and(upload_id_marker);
    uploads.retain(|u| u.key.starts_with(prefix));
    uploads.sort_by(|a, b| {
        a.key
            .cmp(&b.key)
            .then_with(|| a.upload_id.cmp(&b.upload_id))
    });

    enum EmittedMarker {
        Upload(String, String),
        Prefix(String),
    }

    let mut out_uploads = Vec::new();
    let mut out_prefixes = Vec::new();
    let mut seen_prefixes = std::collections::BTreeSet::new();
    let mut last_emitted: Option<EmittedMarker> = None;
    let mut is_truncated = false;

    if max_uploads > 0 {
        for upload in uploads {
            let suffix = &upload.key[prefix.len()..];
            if let Some(delim) = delimiter {
                if let Some(pos) = suffix.find(delim) {
                    let cp = format!("{prefix}{}", &suffix[..pos + delim.len()]);
                    if let Some(km) = key_marker {
                        if cp.as_str() <= km {
                            continue;
                        }
                    }
                    if !seen_prefixes.insert(cp.clone()) {
                        continue;
                    }
                    if out_uploads.len() + out_prefixes.len() >= max_uploads {
                        is_truncated = true;
                        break;
                    }
                    last_emitted = Some(EmittedMarker::Prefix(cp.clone()));
                    out_prefixes.push(cp);
                    continue;
                }
            }

            if let Some(km) = key_marker {
                match effective_uid_marker {
                    Some(um) => {
                        if (upload.key.as_str(), upload.upload_id.as_str()) <= (km, um) {
                            continue;
                        }
                    }
                    None => {
                        if upload.key.as_str() <= km {
                            continue;
                        }
                    }
                }
            }

            if out_uploads.len() + out_prefixes.len() >= max_uploads {
                is_truncated = true;
                break;
            }
            last_emitted = Some(EmittedMarker::Upload(
                upload.key.clone(),
                upload.upload_id.clone(),
            ));
            out_uploads.push(upload);
        }
    }

    let (next_key_marker, next_upload_id_marker) = if is_truncated {
        match last_emitted {
            Some(EmittedMarker::Upload(k, uid)) => (Some(k), Some(uid)),
            Some(EmittedMarker::Prefix(cp)) => (Some(cp), None),
            None => (None, None),
        }
    } else {
        (None, None)
    };

    xml::ListMultipartUploadsPage {
        bucket,
        prefix,
        delimiter,
        key_marker,
        upload_id_marker: effective_uid_marker,
        next_key_marker,
        next_upload_id_marker,
        max_uploads,
        is_truncated,
        uploads: out_uploads,
        common_prefixes: out_prefixes,
    }
}

// =============================================================================
// Organism Control & Telemetry JSON API (/_fly/*)
// =============================================================================

async fn fly_status(State(state): State<AppState>) -> impl IntoResponse {
    Json(state.hive.organism_status())
}

async fn fly_nodes(State(state): State<AppState>) -> impl IntoResponse {
    Json(state.hive.list_nodes())
}

#[derive(Deserialize)]
struct JoinNodeReq {
    id: String,
    addr: Option<String>,
    zone: Option<String>,
    #[serde(default)]
    virtual_host: bool,
}

async fn fly_join_node(
    State(state): State<AppState>,
    Json(req): Json<JoinNodeReq>,
) -> Response {
    let zone = req.zone.unwrap_or_else(|| "az-alpha".to_string());
    if req.virtual_host || req.addr.is_none() {
        match state.hive.add_virtual_host(&req.id, &zone) {
            Ok(info) => (StatusCode::OK, Json(info)).into_response(),
            Err(e) => s3_err_response(e, "/_fly/nodes/join"),
        }
    } else {
        let info = state
            .hive
            .join_remote_peer(&req.id, req.addr.as_deref().unwrap_or(""), &zone);
        (StatusCode::OK, Json(info)).into_response()
    }
}

#[derive(Deserialize)]
struct AddTypedDeviceReq {
    name: Option<String>,
    device_class: Option<String>,
    model_name: Option<String>,
    age_years: Option<f64>,
    zone: Option<String>,
}

async fn fly_add_typed_device(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(req): Json<AddTypedDeviceReq>,
) -> Response {
    if !state.web_auth.is_authorized(&headers) {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    let cls = req
        .device_class
        .as_deref()
        .and_then(DeviceClass::from_str_loose)
        .unwrap_or(DeviceClass::MacLaptop);
    let model = req
        .model_name
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| cls.label().to_string());
    let age = req.age_years.unwrap_or(0.3).clamp(0.0, 15.0);
    let id = req.name.filter(|s| !s.trim().is_empty()).unwrap_or_else(|| {
        let idx = state.hive.list_nodes().len() + 1;
        format!("bee-{}-{idx:02}", s3_fly_core::slugify_bucket(&model))
    });
    let zone = req.zone.unwrap_or_else(|| "az-fresh".to_string());
    let profile = DeviceProfile::preset(cls, model, age);
    match state.hive.add_typed_host(&id, &zone, profile) {
        Ok(info) => (StatusCode::OK, Json(info)).into_response(),
        Err(e) => s3_err_response(e, "/_fly/nodes/add-device"),
    }
}

async fn fly_migrate_youth(State(state): State<AppState>, headers: HeaderMap) -> Response {
    if !state.web_auth.is_authorized(&headers) {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    match state.hive.migrate_from_aging_devices().await {
        Ok(rep) => (StatusCode::OK, Json(rep)).into_response(),
        Err(e) => s3_err_response(e, "/_fly/nodes/migrate-youth"),
    }
}

#[derive(Deserialize)]
struct SetQuotaReq {
    quota_bytes: u64,
}

async fn fly_set_local_quota(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(req): Json<SetQuotaReq>,
) -> Response {
    if !state.web_auth.is_authorized(&headers) {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    state.hive.set_local_quota_bytes(req.quota_bytes);
    Json(serde_json::json!({
        "ok": true,
        "quota_bytes": req.quota_bytes,
    }))
    .into_response()
}

async fn fly_refresh_telemetry(State(state): State<AppState>, headers: HeaderMap) -> Response {
    if !state.web_auth.is_authorized(&headers) {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    match state.hive.refresh_local_telemetry() {
        Some(info) => (StatusCode::OK, Json(info)).into_response(),
        None => StatusCode::NOT_FOUND.into_response(),
    }
}

#[derive(Deserialize)]
struct SmartWearReq {
    wear_percent: u8,
}

async fn fly_report_smart_wear(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(req): Json<SmartWearReq>,
) -> Response {
    if !state.web_auth.is_authorized(&headers) {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    match state.hive.report_node_smart_wear(&id, req.wear_percent) {
        Ok(info) => (StatusCode::OK, Json(info)).into_response(),
        Err(e) => s3_err_response(e, "/_fly/nodes/smart-wear"),
    }
}

// =============================================================================
// Encrypted S3 Cloud Witness Endpoints (B2 / R2 / AWS S3 / MinIO / S3-Hive)
// =============================================================================

async fn fly_list_witnesses(State(state): State<AppState>, headers: HeaderMap) -> Response {
    if !state.web_auth.is_authorized(&headers) {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    Json(state.hive.list_s3_witnesses()).into_response()
}

async fn fly_attach_witness(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(cfg): Json<S3WitnessConfig>,
) -> Response {
    if !state.web_auth.is_authorized(&headers) {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    match state.hive.attach_s3_witness(cfg) {
        Ok(info) => (StatusCode::OK, Json(info)).into_response(),
        Err(e) => s3_err_response(e, "/_fly/witnesses"),
    }
}

async fn fly_remove_witness(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Response {
    if !state.web_auth.is_authorized(&headers) {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    match state.hive.remove_s3_witness(&id) {
        Ok(()) => Json(serde_json::json!({ "ok": true, "removed": id })).into_response(),
        Err(e) => s3_err_response(e, "/_fly/witnesses/remove"),
    }
}

// =============================================================================
// Bidirectional Local Folder Sync Endpoints (Finder / Linux <-> S3-Hive)
// =============================================================================

async fn fly_list_sync_folders(State(state): State<AppState>, headers: HeaderMap) -> Response {
    if !state.web_auth.is_authorized(&headers) {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    Json(state.hive.folder_sync.list_rules()).into_response()
}

#[derive(Deserialize)]
struct AddSyncFolderReq {
    local_path: String,
    bucket: String,
    #[serde(default)]
    prefix: String,
    scope: Option<String>,
}

async fn fly_add_sync_folder(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(req): Json<AddSyncFolderReq>,
) -> Response {
    if !state.web_auth.is_authorized(&headers) {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    let scope = req
        .scope
        .as_deref()
        .and_then(StorageVisibility::from_str_loose)
        .unwrap_or(StorageVisibility::Common);
    let bucket = s3_fly_core::slugify_bucket(&req.bucket);
    match state.hive.folder_sync.add_rule(
        PathBuf::from(req.local_path.trim()),
        bucket,
        req.prefix,
        scope,
    ) {
        Ok(rule) => (StatusCode::OK, Json(rule)).into_response(),
        Err(e) => s3_err_response(e, "/_fly/sync-folders"),
    }
}

async fn fly_run_sync_folder(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Response {
    if !state.web_auth.is_authorized(&headers) {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    match state.hive.folder_sync.sync_rule_once(&state.hive, &id).await {
        Ok(rep) => (StatusCode::OK, Json(rep)).into_response(),
        Err(e) => s3_err_response(e, "/_fly/sync-folders/run"),
    }
}

#[derive(Deserialize)]
struct ToggleSyncReq {
    enabled: bool,
}

async fn fly_toggle_sync_folder(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(req): Json<ToggleSyncReq>,
) -> Response {
    if !state.web_auth.is_authorized(&headers) {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    match state.hive.folder_sync.set_enabled(&id, req.enabled) {
        Ok(rule) => (StatusCode::OK, Json(rule)).into_response(),
        Err(e) => s3_err_response(e, "/_fly/sync-folders/toggle"),
    }
}

async fn fly_remove_sync_folder(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Response {
    if !state.web_auth.is_authorized(&headers) {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    match state.hive.folder_sync.remove_rule(&id) {
        Ok(()) => Json(serde_json::json!({ "ok": true, "removed": id })).into_response(),
        Err(e) => s3_err_response(e, "/_fly/sync-folders/remove"),
    }
}

#[derive(Deserialize)]
struct GcQuery {
    min_age: Option<u64>,
}

async fn fly_gc_orphans(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(q): Query<GcQuery>,
) -> Response {
    if !state.web_auth.is_authorized(&headers) {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    let min_age = q.min_age.unwrap_or(0);
    match state.hive.gc_orphan_shards(min_age) {
        Ok(rep) => (StatusCode::OK, Json(rep)).into_response(),
        Err(e) => s3_err_response(e, "/_fly/gc"),
    }
}

#[derive(Deserialize)]
struct SetStripeSizeReq {
    stripe_size_bytes: usize,
}

async fn fly_set_stripe_size(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(req): Json<SetStripeSizeReq>,
) -> Response {
    if !state.web_auth.is_authorized(&headers) {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    state.hive.set_stripe_size(req.stripe_size_bytes);
    Json(serde_json::json!({
        "ok": true,
        "stripe_size_bytes": state.hive.stripe_size(),
    }))
    .into_response()
}

async fn fly_kill_node(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Response {
    if !state.web_auth.is_authorized(&headers) {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    match state.hive.kill_node(&id) {
        Ok(info) => (StatusCode::OK, Json(info)).into_response(),
        Err(e) => s3_err_response(e, "/_fly/nodes/kill"),
    }
}

async fn fly_revive_node(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Response {
    if !state.web_auth.is_authorized(&headers) {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    match state.hive.revive_node(&id) {
        Ok(info) => (StatusCode::OK, Json(info)).into_response(),
        Err(e) => s3_err_response(e, "/_fly/nodes/revive"),
    }
}

async fn fly_corrupt_shard(State(state): State<AppState>, headers: HeaderMap) -> Response {
    if !state.web_auth.is_authorized(&headers) {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    match state.hive.inject_bit_rot() {
        Ok(res) => (StatusCode::OK, Json(res)).into_response(),
        Err(e) => s3_err_response(e, "/_fly/chaos/corrupt"),
    }
}

async fn fly_heal(State(state): State<AppState>) -> Response {
    match state.hive.heal_swarm().await {
        Ok(rep) => {
            state.hive.gossip_tick().await;
            (StatusCode::OK, Json(rep)).into_response()
        }
        Err(e) => s3_err_response(e, "/_fly/heal"),
    }
}

async fn fly_gossip_now(State(state): State<AppState>) -> impl IntoResponse {
    state.hive.gossip_tick().await;
    Json(serde_json::json!({
        "ok": true,
        "nodes": state.hive.list_nodes().len(),
    }))
}

async fn fly_clear_cache(State(state): State<AppState>) -> impl IntoResponse {
    state.hive.cache.invalidate_prefix("");
    Json(serde_json::json!({ "ok": true }))
}

async fn fly_cortex(State(state): State<AppState>) -> impl IntoResponse {
    Json(state.hive.cortex.status())
}

async fn fly_cortex_evolve(State(state): State<AppState>) -> impl IntoResponse {
    Json(state.hive.evolve_cortex())
}

async fn fly_immune(State(state): State<AppState>) -> impl IntoResponse {
    Json(state.hive.immune.status())
}

async fn fly_events(State(state): State<AppState>) -> impl IntoResponse {
    Json(state.hive.recent_events())
}

#[derive(Deserialize)]
struct PresignQuery {
    bucket: String,
    key: String,
    method: Option<String>,
    expires: Option<u64>,
}

#[derive(Serialize)]
struct PresignResp {
    url: String,
    download_url: String,
    expires_secs: u64,
    hive_name: Option<String>,
    hive_invite_uri: Option<String>,
}

async fn fly_presign(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(q): Query<PresignQuery>,
) -> impl IntoResponse {
    let expires = q.expires.unwrap_or(300).clamp(10, 604800);
    let method = q.method.unwrap_or_else(|| "GET".to_string());
    let lan_base = state.hive.lan_endpoint_url();
    let host_base = headers
        .get("host")
        .and_then(|v| v.to_str().ok())
        .map(|h| format!("http://{h}"));
    // Never emit `http://127.0.0.1` or `http://localhost` when a real LAN IP is available!
    let base = match host_base {
        Some(ref hb)
            if !hb.contains("127.0.0.1")
                && !hb.contains("localhost")
                && !hb.contains("[::1]") =>
        {
            hb.clone()
        }
        _ if !lan_base.contains("127.0.0.1") && !lan_base.contains(":0") => lan_base,
        Some(hb) => hb,
        None => state.endpoint_url.clone(),
    };
    let now = Utc::now();
    let url = generate_presigned_url(
        &base,
        &method,
        &q.bucket,
        &q.key,
        &state.hive.creds,
        expires,
        now,
    );
    let fname = q.key.rsplit('/').next().unwrap_or(&q.key).replace('"', "");
    let disp = format!("attachment; filename=\"{fname}\"");
    let download_url = generate_presigned_url_with_params(
        &base,
        &method,
        &q.bucket,
        &q.key,
        &state.hive.creds,
        expires,
        now,
        &[("response-content-disposition", &disp)],
    );
    let (hive_name, hive_invite_uri) = state
        .hive
        .list_groups()
        .into_iter()
        .find(|ov| ov.group.buckets.iter().any(|b| b == &q.bucket))
        .map(|ov| (Some(ov.group.name), Some(ov.magnet_uri)))
        .unwrap_or((None, None));
    Json(PresignResp {
        url,
        download_url,
        expires_secs: expires,
        hive_name,
        hive_invite_uri,
    })
}

async fn fly_sync_progress(State(state): State<AppState>) -> impl IntoResponse {
    Json(state.hive.active_sync_progress())
}

async fn fly_sync_all_groups(State(state): State<AppState>) -> impl IntoResponse {
    state.hive.dht_sync_all_groups().await;
    let groups = state.hive.list_groups();
    Json(serde_json::json!({
        "synced_groups": groups.len(),
        "groups": groups,
    }))
}

// =============================================================================
// Mutually Authenticated Peer-to-Peer Swarm Mesh RPC (/_peer/*)
// =============================================================================

fn verify_peer_http_auth(
    state: &AppState,
    headers: &HeaderMap,
    method: &str,
    path: &str,
    body: &[u8],
) -> std::result::Result<(), Response> {
    let Some(tag) = headers.get(PEER_AUTH_HEADER).and_then(|v| v.to_str().ok()) else {
        return Err((StatusCode::UNAUTHORIZED, "missing X-Hive-Auth peer MAC").into_response());
    };
    let body_hash = blake3_hex(body);
    state
        .hive
        .peer_auth
        .verify(tag, method, path, &body_hash, Utc::now().timestamp(), 120)
        .map_err(|_| (StatusCode::UNAUTHORIZED, "invalid X-Hive-Auth peer MAC").into_response())
}

async fn peer_ping(State(state): State<AppState>, headers: HeaderMap) -> Response {
    if let Err(resp) = verify_peer_http_auth(&state, &headers, "GET", "/_peer/ping", b"") {
        return resp;
    }
    (StatusCode::OK, state.hive.local_node_id.clone()).into_response()
}

#[derive(Deserialize)]
struct ShardPutQuery {
    heal: Option<u8>,
}

async fn peer_put_shard(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(hash): Path<String>,
    Query(q): Query<ShardPutQuery>,
    body: Bytes,
) -> Response {
    let path = format!("/_peer/shard/{hash}");
    if let Err(resp) = verify_peer_http_auth(&state, &headers, "PUT", &path, &body) {
        return resp;
    }
    let Some(store) = state.hive.local_shard_store() else {
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    };
    let res = if q.heal.unwrap_or(0) == 1 {
        store.overwrite_healed_shard(&hash, &body)
    } else {
        store.put_shard(&hash, &body)
    };
    match res {
        Ok(()) => StatusCode::OK.into_response(),
        Err(e) => s3_err_response(e, "/_peer/shard"),
    }
}

async fn peer_get_shard(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(hash): Path<String>,
) -> Response {
    let path = format!("/_peer/shard/{hash}");
    if let Err(resp) = verify_peer_http_auth(&state, &headers, "GET", &path, b"") {
        return resp;
    }
    if let Err(error) = state.hive.authorize_cluster_shard_read(&hash) {
        return s3_err_response(error, "/_peer/shard");
    }
    let Some(store) = state.hive.local_shard_store() else {
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    };
    match store.get_shard_raw(&hash) {
        Ok(Some(bytes)) => (StatusCode::OK, Bytes::from(bytes)).into_response(),
        Ok(None) => StatusCode::NOT_FOUND.into_response(),
        Err(e) => s3_err_response(e, "/_peer/shard"),
    }
}

async fn peer_gossip(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    if let Err(resp) = verify_peer_http_auth(&state, &headers, "POST", "/_peer/gossip", &body) {
        return resp;
    }
    let incoming: GossipMessage = match serde_json::from_slice(&body) {
        Ok(m) => m,
        Err(e) => return s3_err_response(S3FlyError::Serialization(e.to_string()), "/_peer/gossip"),
    };
    let remote_digests = incoming.catalog_digest.bucket_digests.clone();
    let _ = state.hive.merge_gossip(incoming);
    Json(state.hive.build_gossip_message_for_digests(Some(&remote_digests))).into_response()
}

// =============================================================================
// BitTorrent-Style Swarm Group Control & P2P Piece RPC
// =============================================================================

async fn fly_list_groups(State(state): State<AppState>) -> impl IntoResponse {
    Json(state.hive.list_groups())
}

#[derive(Deserialize)]
struct CreateGroupReq {
    name: String,
    passphrase: Option<String>,
    bucket: Option<String>,
}

async fn fly_create_group(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(req): Json<CreateGroupReq>,
) -> Response {
    if !state.web_auth.is_authorized(&headers) {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    match state.hive.create_group_with_passphrase(
        &req.name,
        req.passphrase.as_deref(),
        req.bucket.as_deref(),
    ) {
        Ok(overview) => {
            let hive_bg = state.hive.clone();
            let gid_bg = overview.group.id.clone();
            tokio::spawn(async move {
                let _ = hive_bg.announce_and_discover_group_dht(&gid_bg).await;
            });
            (StatusCode::OK, Json(overview)).into_response()
        }
        Err(e) => s3_err_response(e, "/_fly/groups"),
    }
}

#[derive(Deserialize)]
struct JoinGroupPassphraseReq {
    name: String,
    passphrase: String,
    peer_hint: Option<String>,
}

async fn fly_join_group_passphrase(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(req): Json<JoinGroupPassphraseReq>,
) -> Response {
    if !state.web_auth.is_authorized(&headers) {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    match state
        .hive
        .join_group_by_passphrase(&req.name, &req.passphrase, req.peer_hint.as_deref())
        .await
    {
        Ok(overview) => (StatusCode::OK, Json(overview)).into_response(),
        Err(e) => s3_err_response(e, "/_fly/groups/join-passphrase"),
    }
}

#[derive(Deserialize)]
struct JoinGroupReq {
    magnet_uri: String,
}

async fn fly_join_group(
    State(state): State<AppState>,
    Json(req): Json<JoinGroupReq>,
) -> Response {
    match state.hive.join_group_by_magnet(&req.magnet_uri).await {
        Ok(overview) => (StatusCode::OK, Json(overview)).into_response(),
        Err(e) => s3_err_response(e, "/_fly/groups/join"),
    }
}

async fn fly_inspect_group_torrent(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Response {
    match state.hive.inspect_group_torrent(&id) {
        Ok(insp) => (StatusCode::OK, Json(insp)).into_response(),
        Err(e) => s3_err_response(e, "/_fly/groups/torrent"),
    }
}

async fn fly_sync_group(State(state): State<AppState>, Path(id): Path<String>) -> Response {
    match state.hive.announce_and_discover_group_dht(&id).await {
        Ok(overview) => (StatusCode::OK, Json(overview)).into_response(),
        Err(e) => s3_err_response(e, "/_fly/groups/sync"),
    }
}

#[derive(Deserialize)]
struct SetGroupQuotaReq {
    quota_bytes: Option<u64>,
}

async fn fly_set_group_quota(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(req): Json<SetGroupQuotaReq>,
) -> Response {
    if !state.web_auth.is_authorized(&headers) {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    match state.hive.set_group_quota_bytes(&id, req.quota_bytes) {
        Ok(overview) => (StatusCode::OK, Json(overview)).into_response(),
        Err(e) => s3_err_response(e, "/_fly/groups/quota"),
    }
}

#[derive(Deserialize)]
struct AddDeviceReq {
    device_name: String,
}

async fn fly_add_group_device(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(req): Json<AddDeviceReq>,
) -> Response {
    match state
        .hive
        .add_local_device_to_group(&id, &req.device_name)
        .await
    {
        Ok(overview) => (StatusCode::OK, Json(overview)).into_response(),
        Err(e) => s3_err_response(e, "/_fly/groups/devices"),
    }
}

#[derive(Deserialize)]
struct RevokeGroupDeviceReq {
    device_id: String,
}

async fn fly_revoke_group_device(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(req): Json<RevokeGroupDeviceReq>,
) -> Response {
    if !state.web_auth.is_authorized(&headers) {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    match state.hive.revoke_group_device(&id, &req.device_id) {
        Ok(ov) => (StatusCode::OK, Json(ov)).into_response(),
        Err(e) => s3_err_response(e, "/_fly/groups/revoke"),
    }
}

async fn peer_torrent_handshake(
    State(state): State<AppState>,
    Json(req): Json<TorrentHandshakeReq>,
) -> Response {
    match state.hive.handle_torrent_handshake(req) {
        Ok(resp) => (StatusCode::OK, Json(resp)).into_response(),
        Err(e) => s3_err_response(e, "/_peer/torrent/handshake"),
    }
}

async fn peer_torrent_sync(
    State(state): State<AppState>,
    Json(msg): Json<TorrentSyncMsg>,
) -> Response {
    match state.hive.handle_torrent_sync(msg) {
        Ok(reply) => (StatusCode::OK, Json(reply)).into_response(),
        Err(e) => s3_err_response(e, "/_peer/torrent/sync"),
    }
}

async fn peer_torrent_piece(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(hash): Path<String>,
) -> Response {
    let (Some(group_id), Some(device_id), Some(proof)) = (
        headers.get("x-group-id").and_then(|v| v.to_str().ok()),
        headers.get("x-device-id").and_then(|v| v.to_str().ok()),
        headers.get("x-group-proof").and_then(|v| v.to_str().ok()),
    ) else {
        return (StatusCode::UNAUTHORIZED, "peer piece fetch requires group proof")
            .into_response();
    };
    if let Err(error) = state
        .hive
        .authorize_group_piece_read(group_id, device_id, proof, &hash)
    {
        return s3_err_response(error, "/_peer/torrent/piece");
    }
    match state.hive.get_piece_from_cluster(&hash).await {
        Ok(Some(bytes)) => (StatusCode::OK, Bytes::from(bytes)).into_response(),
        Ok(None) => StatusCode::NOT_FOUND.into_response(),
        Err(e) => s3_err_response(e, "/_peer/torrent/piece"),
    }
}

/// High-speed LAN HTTP shard burst receive endpoint (`PUT /_peer/torrent/piece/{hash}`),
/// authenticated via group `join_proof` + strict BLAKE3 integrity check.
async fn peer_torrent_put_piece(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(hash): Path<String>,
    body: Bytes,
) -> Response {
    let Some(gid) = headers.get("x-group-id").and_then(|v| v.to_str().ok()) else {
        return (StatusCode::UNAUTHORIZED, "missing x-group-id").into_response();
    };
    let Some(did) = headers.get("x-device-id").and_then(|v| v.to_str().ok()) else {
        return (StatusCode::UNAUTHORIZED, "missing x-device-id").into_response();
    };
    let Some(proof) = headers.get("x-group-proof").and_then(|v| v.to_str().ok()) else {
        return (StatusCode::UNAUTHORIZED, "missing x-group-proof").into_response();
    };
    if let Err(error) = state.hive.authorize_group_member(gid, did, proof) {
        return s3_err_response(error, "/_peer/torrent/piece");
    }
    if blake3_hex(&body) != hash {
        return (StatusCode::BAD_REQUEST, "BLAKE3 shard integrity mismatch").into_response();
    }
    match state.hive.store_incoming_group_piece(gid, &hash, &body) {
        Ok(()) => StatusCode::OK.into_response(),
        Err(e) => s3_err_response(e, "/_peer/torrent/piece"),
    }
}

// =============================================================================
// Aero Hive 3D Web UI, Passcode Auth, Global Search, Folder Browser & Vault APIs
// =============================================================================

async fn serve_web_ui() -> impl IntoResponse {
    Html(web_ui::INDEX_HTML)
}

async fn serve_pwa_manifest() -> impl IntoResponse {
    let icon_svg = "data:image/svg+xml,%3Csvg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 128 128'%3E%3Crect width='128' height='128' rx='28' fill='%2309080f'/%3E%3Cpolygon points='64,16 106,40 106,88 64,112 22,88 22,40' fill='%233b2d5a' stroke='%23eab308' stroke-width='6'/%3E%3Cpolygon points='64,34 90,49 90,79 64,94 38,79 38,49' fill='%23eab308'/%3E%3C/svg%3E";
    let manifest = serde_json::json!({
        "name": "S3-Hive · Bio-Distributed Cloud",
        "short_name": "S3-Hive",
        "description": "End-to-end encrypted family & friend cloud drive with 11-nines Reed-Solomon durability and device-aware replication.",
        "start_url": "/ui",
        "scope": "/",
        "display": "standalone",
        "background_color": "#09080f",
        "theme_color": "#09080f",
        "icons": [
            { "src": icon_svg, "sizes": "192x192", "type": "image/svg+xml", "purpose": "any maskable" },
            { "src": icon_svg, "sizes": "512x512", "type": "image/svg+xml", "purpose": "any maskable" }
        ]
    });
    (
        StatusCode::OK,
        [("content-type", "application/manifest+json")],
        manifest.to_string(),
    )
}

fn extract_pass_token<'a>(headers: &'a HeaderMap, query_pass: Option<&'a str>) -> Option<&'a str> {
    headers
        .get("x-s3fly-pass")
        .and_then(|v| v.to_str().ok())
        .or(query_pass)
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

/// Resolve viewer identity for S3 object endpoints (`PUT`/`GET`/`HEAD`/`DELETE`).
/// Standard S3 clients without a Pollinator pass operate as the local owner; requests carrying
/// `X-S3Fly-Pass` or `?pass=pol-...` are strictly constrained to that Pollinator Guest Pass.
fn resolve_s3_viewer(
    state: &AppState,
    headers: &HeaderMap,
    query: &BTreeMap<String, String>,
) -> std::result::Result<ViewerContext, Response> {
    if let Some(pass) = extract_pass_token(headers, query.get("pass").map(String::as_str)) {
        state.hive.resolve_viewer_by_pass(pass).ok_or_else(|| {
            s3_err_response(
                S3FlyError::AccessDenied("invalid, expired, or revoked Pollinator Pass".into()),
                "/",
            )
        })
    } else {
        Ok(state.hive.local_viewer())
    }
}

/// Resolve viewer identity for Web UI `/_fly/*` API endpoints:
/// - Valid `X-S3Fly-Pass` / `?pass=pol-...` -> authenticates directly as that **Pollinator** guest!
/// - Invalid/revoked pass -> `403 Forbidden`.
/// - No pass -> checks LAN passcode (`web_auth`) and returns Owner Bee `ViewerContext`.
fn resolve_ui_viewer(
    state: &AppState,
    headers: &HeaderMap,
    query_pass: Option<&str>,
) -> std::result::Result<ViewerContext, Response> {
    if let Some(pass) = extract_pass_token(headers, query_pass) {
        return state.hive.resolve_viewer_by_pass(pass).ok_or_else(|| {
            (
                StatusCode::FORBIDDEN,
                Json(serde_json::json!({
                    "error": "Invalid, expired, or revoked Pollinator Pass"
                })),
            )
                .into_response()
        });
    }
    if !state.web_auth.is_authorized(headers) {
        return Err(StatusCode::UNAUTHORIZED.into_response());
    }
    Ok(state.hive.local_viewer())
}

#[derive(Deserialize)]
struct PassQuery {
    pass: Option<String>,
}

async fn fly_viewer(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(q): Query<PassQuery>,
) -> Response {
    match resolve_ui_viewer(&state, &headers, q.pass.as_deref()) {
        Ok(v) => Json(v).into_response(),
        Err(resp) => resp,
    }
}

#[derive(Deserialize)]
struct SetViewerNameReq {
    display_name: String,
}

async fn fly_set_viewer_name(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(req): Json<SetViewerNameReq>,
) -> Response {
    let viewer = match resolve_ui_viewer(&state, &headers, None) {
        Ok(v) => v,
        Err(resp) => return resp,
    };
    if viewer.role.is_pollinator() {
        return StatusCode::FORBIDDEN.into_response();
    }
    match state.hive.set_local_bee_name(&req.display_name) {
        Ok(v) => (StatusCode::OK, Json(v)).into_response(),
        Err(e) => s3_err_response(e, "/_fly/viewer/name"),
    }
}

async fn fly_list_pollinators(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let viewer = match resolve_ui_viewer(&state, &headers, None) {
        Ok(v) => v,
        Err(resp) => return resp,
    };
    if viewer.role.is_pollinator() {
        return StatusCode::FORBIDDEN.into_response();
    }
    Json(state.hive.list_pollinator_passes()).into_response()
}

#[derive(Deserialize)]
struct IssuePollinatorReq {
    guest_name: String,
    #[serde(default)]
    allowed_buckets: Vec<String>,
    #[serde(default = "default_can_upload")]
    can_upload_common: bool,
    expires_hours: Option<u64>,
}

fn default_can_upload() -> bool {
    true
}

async fn fly_issue_pollinator(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(req): Json<IssuePollinatorReq>,
) -> Response {
    let viewer = match resolve_ui_viewer(&state, &headers, None) {
        Ok(v) => v,
        Err(resp) => return resp,
    };
    if viewer.role.is_pollinator() {
        return StatusCode::FORBIDDEN.into_response();
    }
    match state.hive.issue_pollinator_pass(
        &req.guest_name,
        req.allowed_buckets,
        req.can_upload_common,
        req.expires_hours,
    ) {
        Ok(pass) => (StatusCode::OK, Json(pass)).into_response(),
        Err(e) => s3_err_response(e, "/_fly/pollinators"),
    }
}

async fn fly_revoke_pollinator(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Response {
    let viewer = match resolve_ui_viewer(&state, &headers, None) {
        Ok(v) => v,
        Err(resp) => return resp,
    };
    if viewer.role.is_pollinator() {
        return StatusCode::FORBIDDEN.into_response();
    }
    match state.hive.revoke_pollinator_pass(&id) {
        Ok(pass) => (StatusCode::OK, Json(pass)).into_response(),
        Err(e) => s3_err_response(e, "/_fly/pollinators/revoke"),
    }
}

#[derive(Serialize)]
struct UiAuthStatusResp {
    passcode_enabled: bool,
    authenticated: bool,
    is_localhost: bool,
}

async fn fly_ui_auth_status(
    State(state): State<AppState>,
    request: Request,
) -> impl IntoResponse {
    Json(UiAuthStatusResp {
        passcode_enabled: state.web_auth.is_enabled(),
        authenticated: is_web_owner(&state, &request),
        is_localhost: is_local_web_request(&state, request.headers(), request.extensions()),
    })
}

#[derive(Deserialize)]
struct UiLoginReq {
    passcode: String,
}

async fn fly_ui_auth_login(
    State(state): State<AppState>,
    Json(req): Json<UiLoginReq>,
) -> Response {
    if let Some(token) = state.web_auth.verify_and_issue_token(&req.passcode) {
        let cookie = format!("s3fly_ui_session={token}; Path=/; HttpOnly; SameSite=Lax");
        let mut resp = (
            StatusCode::OK,
            Json(serde_json::json!({ "ok": true, "token": token })),
        )
            .into_response();
        if let Ok(val) = HeaderValue::from_str(&cookie) {
            resp.headers_mut().insert(HeaderName::from_static("set-cookie"), val);
        }
        resp
    } else {
        (
            StatusCode::UNAUTHORIZED,
            Json(serde_json::json!({ "ok": false, "error": "Incorrect passcode" })),
        )
            .into_response()
    }
}

#[derive(Deserialize)]
struct SetPasscodeReq {
    passcode: Option<String>,
}

async fn fly_ui_set_passcode(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(req): Json<SetPasscodeReq>,
) -> Response {
    if !state.web_auth.is_authorized(&headers) {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    state.web_auth.set_passcode(req.passcode.as_deref());
    Json(serde_json::json!({
        "ok": true,
        "passcode_enabled": state.web_auth.is_enabled()
    }))
    .into_response()
}

#[derive(Deserialize)]
struct SearchQuery {
    q: Option<String>,
    pass: Option<String>,
}

async fn fly_search(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(q): Query<SearchQuery>,
) -> Response {
    let viewer = match resolve_ui_viewer(&state, &headers, q.pass.as_deref()) {
        Ok(v) => v,
        Err(resp) => return resp,
    };
    Json(
        state
            .hive
            .search_all_for_viewer(q.q.as_deref().unwrap_or(""), &viewer),
    )
    .into_response()
}

#[derive(Serialize)]
struct BucketSummary {
    name: String,
    visibility: StorageVisibility,
    visibility_label: &'static str,
    owner_group_id: Option<String>,
    vault_locked: bool,
    object_count: usize,
    common_count: usize,
    private_count: usize,
    local_count: usize,
    versioning: VersioningState,
    encryption_enabled: bool,
    erasure_label: String,
}

async fn fly_list_buckets(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(q): Query<PassQuery>,
) -> Response {
    let viewer = match resolve_ui_viewer(&state, &headers, q.pass.as_deref()) {
        Ok(v) => v,
        Err(resp) => return resp,
    };
    let list: Vec<BucketSummary> = state
        .hive
        .list_buckets()
        .into_iter()
        .filter(|b| {
            if viewer.role.is_pollinator() {
                b.visibility.replicates_to_group()
                    && (viewer.allowed_buckets.is_empty()
                        || viewer.allowed_buckets.iter().any(|ab| ab == &b.name))
            } else {
                true
            }
        })
        .map(|b| {
            let br = state
                .hive
                .browse_bucket_for_viewer(&b.name, "", None, &viewer)
                .ok();
            let (object_count, common_count, private_count, local_count, vault_locked) = br
                .map(|r| {
                    (
                        r.total_files,
                        r.common_count,
                        r.private_count,
                        r.local_count,
                        r.vault_locked,
                    )
                })
                .unwrap_or((0, 0, 0, 0, false));
            BucketSummary {
                visibility_label: b.visibility.short_label(),
                name: b.name,
                visibility: b.visibility,
                owner_group_id: b.owner_group_id,
                vault_locked,
                object_count,
                common_count,
                private_count,
                local_count,
                versioning: b.versioning,
                encryption_enabled: b.encryption.enabled,
                erasure_label: b.erasure_profile.label(),
            }
        })
        .collect();
    Json(list).into_response()
}

#[derive(Deserialize)]
struct CreateBucketApiReq {
    name: String,
    visibility: Option<String>,
    group_id: Option<String>,
}

async fn fly_create_bucket(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(req): Json<CreateBucketApiReq>,
) -> Response {
    if !state.web_auth.is_authorized(&headers) {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    let vis = req
        .visibility
        .as_deref()
        .and_then(StorageVisibility::from_str_loose)
        .unwrap_or(StorageVisibility::Common);
    let slug = s3_fly_core::slugify_bucket(&req.name);
    match state
        .hive
        .create_bucket_with_visibility(&slug, vis, req.group_id.as_deref())
    {
        Ok(cfg) => {
            if let Some(gid) = cfg.owner_group_id.clone() {
                let hive_bg = state.hive.clone();
                tokio::spawn(async move {
                    let _ = hive_bg.announce_and_discover_group_dht(&gid).await;
                });
            }
            (StatusCode::OK, Json(cfg)).into_response()
        }
        Err(e) => s3_err_response(e, "/_fly/buckets"),
    }
}

#[derive(Deserialize)]
struct UpdateVisibilityReq {
    visibility: String,
    group_id: Option<String>,
}

async fn fly_set_bucket_visibility(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(bucket): Path<String>,
    Json(req): Json<UpdateVisibilityReq>,
) -> Response {
    if !state.web_auth.is_authorized(&headers) {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    let Some(vis) = StorageVisibility::from_str_loose(&req.visibility) else {
        return s3_err_response(
            S3FlyError::InvalidArgument("visibility must be common, private_vault, or local_only".into()),
            "/_fly/buckets/visibility",
        );
    };
    match state
        .hive
        .set_bucket_visibility(&bucket, vis, req.group_id.as_deref())
    {
        Ok(cfg) => (StatusCode::OK, Json(cfg)).into_response(),
        Err(e) => s3_err_response(e, "/_fly/buckets/visibility"),
    }
}

#[derive(Deserialize)]
struct UpdateBucketSettingsReq {
    versioning: Option<bool>,
    encryption: Option<bool>,
}

async fn fly_update_bucket_settings(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(bucket): Path<String>,
    Json(req): Json<UpdateBucketSettingsReq>,
) -> Response {
    if !state.web_auth.is_authorized(&headers) {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    if let Some(ver) = req.versioning {
        let v = if ver {
            VersioningState::Enabled
        } else {
            VersioningState::Suspended
        };
        if let Err(e) = state.hive.set_bucket_versioning(&bucket, v) {
            return s3_err_response(e, "/_fly/buckets/settings");
        }
    }
    if let Some(enc) = req.encryption {
        let cfg = EncryptionConfig {
            enabled: enc,
            algorithm: if enc { "AES256".into() } else { "NONE".into() },
        };
        if let Err(e) = state.hive.set_bucket_encryption(&bucket, cfg) {
            return s3_err_response(e, "/_fly/buckets/settings");
        }
    }
    match state.hive.get_bucket(&bucket) {
        Ok(cfg) => (StatusCode::OK, Json(cfg)).into_response(),
        Err(e) => s3_err_response(e, "/_fly/buckets/settings"),
    }
}

#[derive(Deserialize)]
struct BrowseQuery {
    prefix: Option<String>,
    scope: Option<String>,
    pass: Option<String>,
}

async fn fly_browse_bucket(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(bucket): Path<String>,
    Query(q): Query<BrowseQuery>,
) -> Response {
    let viewer = match resolve_ui_viewer(&state, &headers, q.pass.as_deref()) {
        Ok(v) => v,
        Err(resp) => return resp,
    };
    let scope = q
        .scope
        .as_deref()
        .and_then(StorageVisibility::from_str_loose);
    match state.hive.browse_bucket_for_viewer(
        &bucket,
        q.prefix.as_deref().unwrap_or(""),
        scope,
        &viewer,
    ) {
        Ok(resp) => (StatusCode::OK, Json(resp)).into_response(),
        Err(e) => s3_err_response(e, "/_fly/browse"),
    }
}

#[derive(Deserialize)]
struct CreateFolderReq {
    path: String,
    scope: Option<String>,
}

async fn fly_create_folder(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(bucket): Path<String>,
    Query(q): Query<PassQuery>,
    Json(req): Json<CreateFolderReq>,
) -> Response {
    let viewer = match resolve_ui_viewer(&state, &headers, q.pass.as_deref()) {
        Ok(v) => v,
        Err(resp) => return resp,
    };
    let scope = req
        .scope
        .as_deref()
        .and_then(StorageVisibility::from_str_loose);
    match state
        .hive
        .create_folder_scoped(&bucket, &req.path, scope, &viewer)
        .await
    {
        Ok(prefix) => {
            (StatusCode::OK, Json(serde_json::json!({ "prefix": prefix }))).into_response()
        }
        Err(e) => s3_err_response(e, "/_fly/folders"),
    }
}

async fn fly_preview_object(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path((bucket, key)): Path<(String, String)>,
    Query(q): Query<PassQuery>,
) -> Response {
    let viewer = match resolve_ui_viewer(&state, &headers, q.pass.as_deref()) {
        Ok(v) => v,
        Err(resp) => return resp,
    };
    let clean_key = key.trim_start_matches('/');
    match state
        .hive
        .preview_object_for_viewer(&bucket, clean_key, &viewer)
        .await
    {
        Ok(prev) => (StatusCode::OK, Json(prev)).into_response(),
        Err(e) => s3_err_response(e, "/_fly/preview"),
    }
}

async fn fly_get_object(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path((bucket, key)): Path<(String, String)>,
    uri: Uri,
    Query(q): Query<PassQuery>,
) -> Response {
    let viewer = match resolve_ui_viewer(&state, &headers, q.pass.as_deref()) {
        Ok(v) => v,
        Err(resp) => return resp,
    };
    let clean_key = key.trim_start_matches('/');
    let query = parse_query_map(&uri);

    let head_meta = match state.hive.head_object(&bucket, clean_key, None) {
        Ok(m) => m,
        Err(e) => return s3_err_response(e, "/_fly/objects"),
    };
    if !viewer.can_view_object(&head_meta) {
        return s3_err_response(
            S3FlyError::AccessDenied("access denied for current viewer".into()),
            "/_fly/objects",
        );
    }
    if let Some(cond_resp) =
        evaluate_read_preconditions(&headers, &head_meta, "/_fly/objects", false)
    {
        return cond_resp;
    }

    if let Some(range_hdr) = headers.get("range").and_then(|v| v.to_str().ok()) {
        if should_apply_range(&headers, &head_meta) {
            let (start, end) = match parse_byte_range(range_hdr, head_meta.size as usize) {
                Ok(r) => r,
                Err(e) => return invalid_range_response(e, head_meta.size, "/_fly/objects"),
            };
            return match state
                .hive
                .get_object_range_for_viewer(
                    &bucket,
                    clean_key,
                    None,
                    start as u64,
                    end as u64,
                    &viewer,
                )
                .await
            {
                Ok((meta, slice, stripes_decoded)) => {
                    let mut resp_headers = build_object_headers(&meta);
                    insert_header(
                        &mut resp_headers,
                        "content-range",
                        &format!("bytes {start}-{end}/{}", meta.size),
                    );
                    insert_header(&mut resp_headers, "content-length", &slice.len().to_string());
                    insert_header(
                        &mut resp_headers,
                        "x-hive-stripes-decoded",
                        &stripes_decoded.to_string(),
                    );
                    if let Some(disp) = query.get("response-content-disposition") {
                        insert_header(&mut resp_headers, "content-disposition", disp);
                    } else if query.contains_key("download") {
                        let fname = clean_key.rsplit('/').next().unwrap_or(clean_key).replace('"', "");
                        insert_header(
                            &mut resp_headers,
                            "content-disposition",
                            &format!("attachment; filename=\"{fname}\""),
                        );
                    }
                    (StatusCode::PARTIAL_CONTENT, resp_headers, slice).into_response()
                }
                Err(e) => s3_err_response(e, "/_fly/objects"),
            };
        }
    }

    match state
        .hive
        .get_object_for_viewer(&bucket, clean_key, None, &viewer)
        .await
    {
        Ok((meta, data)) => {
            let mut resp_headers = build_object_headers(&meta);
            insert_header(&mut resp_headers, "content-length", &data.len().to_string());
            if let Some(disp) = query.get("response-content-disposition") {
                insert_header(&mut resp_headers, "content-disposition", disp);
            } else if query.contains_key("download") {
                let fname = clean_key.rsplit('/').next().unwrap_or(clean_key).replace('"', "");
                insert_header(
                    &mut resp_headers,
                    "content-disposition",
                    &format!("attachment; filename=\"{fname}\""),
                );
            }
            (StatusCode::OK, resp_headers, data).into_response()
        }
        Err(e) => s3_err_response(e, "/_fly/objects"),
    }
}

async fn fly_put_object(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path((bucket, key)): Path<(String, String)>,
    Query(q): Query<PassQuery>,
    body: Bytes,
) -> Response {
    let viewer = match resolve_ui_viewer(&state, &headers, q.pass.as_deref()) {
        Ok(v) => v,
        Err(resp) => return resp,
    };
    let clean_key = key.trim_start_matches('/');
    let content_type = headers
        .get("content-type")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("application/octet-stream")
        .to_string();
    let requested_scope = headers
        .get("x-s3fly-scope")
        .and_then(|v| v.to_str().ok())
        .and_then(StorageVisibility::from_str_loose);
    match state
        .hive
        .put_object_scoped(
            &bucket,
            clean_key,
            body,
            content_type,
            BTreeMap::new(),
            None,
            requested_scope,
            Some(&viewer),
        )
        .await
    {
        Ok(meta) => {
            let mut resp_headers = HeaderMap::new();
            insert_header(&mut resp_headers, "etag", &meta.etag);
            insert_header(&mut resp_headers, "x-amz-version-id", &meta.version_id);
            (StatusCode::OK, resp_headers, Json(meta)).into_response()
        }
        Err(e) => s3_err_response(e, "/_fly/objects"),
    }
}

async fn fly_delete_object(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path((bucket, key)): Path<(String, String)>,
    Query(q): Query<PassQuery>,
) -> Response {
    let viewer = match resolve_ui_viewer(&state, &headers, q.pass.as_deref()) {
        Ok(v) => v,
        Err(resp) => return resp,
    };
    if viewer.role.is_pollinator() {
        return s3_err_response(
            S3FlyError::AccessDenied("Pollinator visitors cannot delete hive files".into()),
            "/_fly/objects",
        );
    }
    let clean_key = key.trim_start_matches('/');
    let client = client_key_from_headers(&headers);
    match state.hive.delete_object(&bucket, clean_key, None, &client) {
        Ok(_) => StatusCode::NO_CONTENT.into_response(),
        Err(e) => s3_err_response(e, "/_fly/objects"),
    }
}

async fn fly_p2p_status(State(state): State<AppState>, headers: HeaderMap) -> Response {
    if !state.web_auth.is_authorized(&headers) {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    Json(state.hive.p2p_status()).into_response()
}

async fn fly_vault_info(State(state): State<AppState>, headers: HeaderMap) -> Response {
    if !state.web_auth.is_authorized(&headers) {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    let info = state.hive.vault_info();
    let qr_svg = s3_fly_core::QrMatrix::encode_bytes(info.identity_uri.as_bytes())
        .map(|m| m.to_svg(210))
        .unwrap_or_default();
    Json(serde_json::json!({
        "owner_id": info.owner_id,
        "recovery_phrase": info.recovery_phrase,
        "display_name": info.display_name,
        "device_label": info.device_label,
        "identity_uri": info.identity_uri,
        "qr_svg": qr_svg,
    }))
    .into_response()
}

#[derive(Deserialize)]
struct RecoverVaultReq {
    phrase: String,
}

async fn fly_vault_recover(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(req): Json<RecoverVaultReq>,
) -> Response {
    if !state.web_auth.is_authorized(&headers) {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    match state.hive.link_user_identity(&req.phrase).await {
        Ok(report) => (StatusCode::OK, Json(report)).into_response(),
        Err(e) => s3_err_response(e, "/_fly/vault/recover"),
    }
}

// =============================================================================
// S3-HIVE V3 CONTROL API HANDLERS
// =============================================================================

async fn fly_v3_status(State(state): State<AppState>, headers: HeaderMap) -> Response {
    if !state.web_auth.is_authorized(&headers) {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    Json(state.hive.v3_status()).into_response()
}

async fn fly_v3_simulate_erasure(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(req): Json<s3_fly_core::durability::ErasureSimulationRequest>,
) -> Response {
    if !state.web_auth.is_authorized(&headers) {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    Json(state.hive.simulate_erasure_availability_req(&req)).into_response()
}

async fn fly_v3_set_targets(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(targets): Json<s3_fly_cortex::OptimizationTargets>,
) -> Response {
    if !state.web_auth.is_authorized(&headers) {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    Json(state.hive.set_optimization_targets(targets)).into_response()
}

async fn fly_v3_list_snapshots(State(state): State<AppState>, headers: HeaderMap) -> Response {
    if !state.web_auth.is_authorized(&headers) {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    Json(state.hive.list_immutable_snapshots()).into_response()
}

#[derive(Deserialize)]
struct CreateSnapshotReq {
    label: String,
    #[serde(default)]
    bucket: Option<String>,
    #[serde(default = "default_retention_days")]
    retention_days: u32,
}

fn default_retention_days() -> u32 {
    30
}

async fn fly_v3_create_snapshot(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(req): Json<CreateSnapshotReq>,
) -> Response {
    if !state.web_auth.is_authorized(&headers) {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    match state
        .hive
        .create_immutable_snapshot(req.label, req.bucket, req.retention_days)
    {
        Ok(snap) => (StatusCode::OK, Json(snap)).into_response(),
        Err(e) => s3_err_response(e, "/_fly/v3/snapshots"),
    }
}

async fn fly_v3_restore_snapshot(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Response {
    if !state.web_auth.is_authorized(&headers) {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    match state.hive.restore_immutable_snapshot(&id) {
        Ok(restored_objects) => (
            StatusCode::OK,
            Json(serde_json::json!({
                "snapshot_id": id,
                "restored_objects": restored_objects,
            })),
        )
            .into_response(),
        Err(e) => s3_err_response(e, "/_fly/v3/snapshots/restore"),
    }
}

#[derive(Deserialize)]
struct SetNodeRoleReq {
    role: String,
    #[serde(default)]
    is_charging: Option<bool>,
    #[serde(default)]
    app_active: Option<bool>,
    #[serde(default)]
    battery_percent: Option<u8>,
}

async fn fly_v3_set_node_role(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(req): Json<SetNodeRoleReq>,
) -> Response {
    if !state.web_auth.is_authorized(&headers) {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    let Some(role) = s3_fly_core::StorageRole::from_str_loose(&req.role) else {
        return s3_err_response(
            S3FlyError::InvalidArgument(format!("unknown storage role '{}'", req.role)),
            "/_fly/v3/nodes/role",
        );
    };
    match state.hive.set_node_storage_role(
        &id,
        role,
        req.is_charging,
        req.app_active,
        req.battery_percent,
    ) {
        Ok(info) => (StatusCode::OK, Json(info)).into_response(),
        Err(e) => s3_err_response(e, "/_fly/v3/nodes/role"),
    }
}

#[derive(Deserialize)]
struct ThresholdSplitReq {
    threshold: u8,
    total_shares: u8,
    #[serde(default)]
    holder_labels: Vec<String>,
}

async fn fly_v3_threshold_split(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(req): Json<ThresholdSplitReq>,
) -> Response {
    if !state.web_auth.is_authorized(&headers) {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    match state
        .hive
        .split_vault_threshold_shares(req.threshold, req.total_shares, req.holder_labels)
    {
        Ok(shares) => (StatusCode::OK, Json(shares)).into_response(),
        Err(e) => s3_err_response(e, "/_fly/v3/vault/threshold-split"),
    }
}

#[derive(Deserialize)]
struct ThresholdRecoverReq {
    shares: Vec<s3_fly_core::ShamirShare>,
}

async fn fly_v3_threshold_recover(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(req): Json<ThresholdRecoverReq>,
) -> Response {
    if !state.web_auth.is_authorized(&headers) {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    match state.hive.recover_vault_from_threshold_shares(&req.shares) {
        Ok(info) => (StatusCode::OK, Json(info)).into_response(),
        Err(e) => s3_err_response(e, "/_fly/v3/vault/threshold-recover"),
    }
}

#[derive(Deserialize, Default)]
struct PorAuditReq {
    #[serde(default = "default_por_limit")]
    max_shards: usize,
}

fn default_por_limit() -> usize {
    32
}

async fn fly_v3_por_audit(
    State(state): State<AppState>,
    headers: HeaderMap,
    req: Option<Json<PorAuditReq>>,
) -> Response {
    if !state.web_auth.is_authorized(&headers) {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    let limit = req.map(|j| j.max_shards).unwrap_or(32);
    Json(state.hive.run_por_audit(limit).await).into_response()
}

#[derive(Deserialize, Default)]
struct LabRunReq {
    #[serde(default = "default_lab_seed")]
    seed: u64,
    #[serde(default)]
    full_scale: bool,
}

fn default_lab_seed() -> u64 {
    42
}

async fn fly_v3_lab_run(
    State(state): State<AppState>,
    headers: HeaderMap,
    req: Option<Json<LabRunReq>>,
) -> Response {
    if !state.web_auth.is_authorized(&headers) {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    let params = req.map(|j| j.0).unwrap_or_default();
    let cfg = if params.full_scale {
        s3_fly_sim::SimulationConfig::full_scale(params.seed)
    } else {
        s3_fly_sim::SimulationConfig::interactive_fast(params.seed)
    };
    let report = tokio::task::spawn_blocking(move || s3_fly_sim::run_deterministic_comparison(&cfg))
        .await
        .map_err(|e| S3FlyError::Internal(format!("lab task failed: {e}")));
    match report {
        Ok(r) => (StatusCode::OK, Json(r)).into_response(),
        Err(e) => s3_err_response(e, "/_fly/v3/lab/run"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_single_chunk_streaming_sigv4_json_payload() {
        let json = br#"{"created":"2026-12-07T00:00:00Z","username":"restic","data":"secret"}"#;
        let wire = format!(
            "{:x};chunk-signature={}\r\n{}\r\n0;chunk-signature={}\r\n\r\n",
            json.len(),
            "a".repeat(64),
            std::str::from_utf8(json).unwrap(),
            "b".repeat(64)
        );
        let mut headers = HeaderMap::new();
        headers.insert(
            "x-amz-content-sha256",
            HeaderValue::from_static("STREAMING-AWS4-HMAC-SHA256-PAYLOAD"),
        );
        headers.insert(
            "x-amz-decoded-content-length",
            HeaderValue::from_str(&json.len().to_string()).unwrap(),
        );

        let decoded = decode_aws_chunked_if_needed(&headers, Bytes::from(wire)).unwrap();
        assert_eq!(decoded.as_ref(), json);
    }

    #[test]
    fn decodes_multi_chunk_unsigned_trailer_with_content_encoding() {
        let p1 = b"first part ";
        let p2 = b"second part!";
        let expected_len = p1.len() + p2.len();
        let mut wire = Vec::new();
        wire.extend_from_slice(format!("{:x}\r\n", p1.len()).as_bytes());
        wire.extend_from_slice(p1);
        wire.extend_from_slice(b"\r\n");
        wire.extend_from_slice(format!("{:x}\r\n", p2.len()).as_bytes());
        wire.extend_from_slice(p2);
        wire.extend_from_slice(b"\r\n0\r\nx-amz-checksum-crc32:AAAAAA==\r\n\r\n");

        let mut headers = HeaderMap::new();
        headers.insert(
            "x-amz-content-sha256",
            HeaderValue::from_static("STREAMING-UNSIGNED-PAYLOAD-TRAILER"),
        );
        headers.insert("content-encoding", HeaderValue::from_static("aws-chunked"));
        headers.insert(
            "x-amz-decoded-content-length",
            HeaderValue::from_str(&expected_len.to_string()).unwrap(),
        );

        let decoded = decode_aws_chunked_if_needed(&headers, Bytes::from(wire)).unwrap();
        assert_eq!(decoded.as_ref(), b"first part second part!");
    }

    #[test]
    fn decodes_empty_aws_chunked_payload() {
        let wire = format!("0;chunk-signature={}\r\n\r\n", "0".repeat(64));
        let mut headers = HeaderMap::new();
        headers.insert(
            "x-amz-content-sha256",
            HeaderValue::from_static("STREAMING-AWS4-HMAC-SHA256-PAYLOAD"),
        );
        headers.insert("x-amz-decoded-content-length", HeaderValue::from_static("0"));

        let decoded = decode_aws_chunked_if_needed(&headers, Bytes::from(wire)).unwrap();
        assert!(decoded.is_empty());
    }

    #[test]
    fn rejects_truncated_or_length_mismatched_aws_chunked_payload() {
        let mut headers = HeaderMap::new();
        headers.insert(
            "x-amz-content-sha256",
            HeaderValue::from_static("STREAMING-AWS4-HMAC-SHA256-PAYLOAD"),
        );
        headers.insert(
            "x-amz-decoded-content-length",
            HeaderValue::from_static("10"),
        );

        // Truncated chunk (claims 10 bytes, provides 4)
        let truncated = Bytes::from_static(b"a;chunk-signature=deadbeef\r\nabcd\r\n0\r\n\r\n");
        assert!(matches!(
            decode_aws_chunked_if_needed(&headers, truncated),
            Err(S3FlyError::InvalidArgument(_))
        ));

        // Valid framing of 4 bytes, mismatched decoded length header (expects 10)
        let mismatched = Bytes::from_static(b"4;chunk-signature=deadbeef\r\nabcd\r\n0\r\n\r\n");
        assert!(matches!(
            decode_aws_chunked_if_needed(&headers, mismatched),
            Err(S3FlyError::InvalidArgument(_))
        ));
    }

    #[test]
    fn passes_through_normal_non_chunked_payload() {
        let headers = HeaderMap::new();
        let body = Bytes::from_static(b"4;not-aws-chunked\r\nhello");
        let decoded = decode_aws_chunked_if_needed(&headers, body.clone()).unwrap();
        assert_eq!(decoded, body);
    }

    #[test]
    fn etag_matching_handles_wildcards_lists_and_weak_tags() {
        assert!(etag_matches("*", "abc123", false));
        assert!(etag_matches("\"abc123\"", "abc123", false));
        assert!(etag_matches("\"other\", \"abc123\", \"third\"", "abc123", false));
        assert!(!etag_matches("W/\"abc123\"", "abc123", false));
        assert!(etag_matches("W/\"abc123\"", "abc123", true));
        assert!(etag_matches("\"other\", W/\"abc123\"", "abc123", true));
        assert!(!etag_matches("\"other\"", "abc123", true));
    }

    #[test]
    fn http_date_parsing_supports_rfc9110_formats() {
        let imf = parse_http_date("Tue, 08 Dec 2026 21:45:00 GMT").unwrap();
        assert_eq!(format_http_date(imf), "Tue, 08 Dec 2026 21:45:00 GMT");
        let rfc850 = parse_http_date("Tuesday, 08-Dec-26 21:45:00 GMT").unwrap();
        assert_eq!(rfc850, imf);
        let asctime = parse_http_date("Tue Dec  8 21:45:00 2026").unwrap();
        assert_eq!(asctime, imf);
        assert!(parse_http_date("not-a-valid-date").is_none());
    }

    #[test]
    fn byte_range_parsing_covers_edge_cases() {
        assert_eq!(parse_byte_range("bytes=0-4", 10).unwrap(), (0, 4));
        assert_eq!(parse_byte_range("bytes= 5- ", 10).unwrap(), (5, 9));
        assert_eq!(parse_byte_range("bytes=-3", 10).unwrap(), (7, 9));
        assert_eq!(parse_byte_range("bytes=-999", 10).unwrap(), (0, 9));
        assert_eq!(parse_byte_range("bytes=4-999", 10).unwrap(), (4, 9));
        assert!(parse_byte_range("bytes=10-12", 10).is_err());
        assert!(parse_byte_range("bytes=6-2", 10).is_err());
        assert!(parse_byte_range("bytes=-0", 10).is_err());
        assert!(parse_byte_range("bytes=0-0", 0).is_err());
        assert!(parse_byte_range("items=0-5", 10).is_err());
    }

    #[test]
    fn parse_copy_source_handles_slashes_encoding_and_version_id() {
        assert_eq!(
            parse_copy_source("/photos/trips/alps.txt").unwrap(),
            ("photos".into(), "trips/alps.txt".into(), None)
        );
        assert_eq!(
            parse_copy_source("photos/dir/my%20file%3Fv1.txt?versionId=ver-42").unwrap(),
            (
                "photos".into(),
                "dir/my file?v1.txt".into(),
                Some("ver-42".into())
            )
        );
        assert_eq!(
            parse_copy_source("%2Fphotos%2Fencoded%2Fpath.bin").unwrap(),
            ("photos".into(), "encoded/path.bin".into(), None)
        );
        assert!(parse_copy_source("only-bucket").is_err());
        assert!(parse_copy_source("/bucket/").is_err());
        assert!(parse_copy_source("//key").is_err());
    }

    #[test]
    fn parse_copy_source_range_validates_explicit_bounds() {
        assert_eq!(parse_copy_source_range("bytes=0-4", 10).unwrap(), (0, 4));
        assert_eq!(parse_copy_source_range("bytes= 5 - 9 ", 10).unwrap(), (5, 9));
        assert!(matches!(
            parse_copy_source_range("bytes=5-", 10),
            Err(S3FlyError::InvalidArgument(_))
        ));
        assert!(matches!(
            parse_copy_source_range("bytes=-5", 10),
            Err(S3FlyError::InvalidArgument(_))
        ));
        assert!(matches!(
            parse_copy_source_range("bytes=6-3", 10),
            Err(S3FlyError::InvalidArgument(_))
        ));
        assert!(matches!(
            parse_copy_source_range("bytes=0-10", 10),
            Err(S3FlyError::InvalidRange(_))
        ));
        assert!(matches!(
            parse_copy_source_range("bytes=0-0", 0),
            Err(S3FlyError::InvalidRange(_))
        ));
    }

    #[test]
    fn paginate_multipart_uploads_sorts_groups_and_paginates_duplicate_keys() {
        let now = Utc::now();
        let make = |key: &str, id: &str| s3_fly_core::MultipartUpload {
            upload_id: id.into(),
            bucket: "b".into(),
            key: key.into(),
            content_type: "application/octet-stream".into(),
            user_metadata: BTreeMap::new(),
            parts: BTreeMap::new(),
            initiated_at: now,
        };
        let all = vec![
            make("z.bin", "u1"),
            make("a.bin", "u2"),
            make("a.bin", "u1"),
            make("dir/one.bin", "u3"),
            make("dir/two.bin", "u4"),
        ];

        // Page 1: max-uploads=2 with delimiter="/" -> a.bin(u1), a.bin(u2), truncated!
        let p1 = paginate_multipart_uploads("b", all.clone(), "", Some("/"), None, None, 2);
        assert!(p1.is_truncated);
        assert_eq!(p1.uploads.len(), 2);
        assert_eq!(p1.uploads[0].upload_id, "u1");
        assert_eq!(p1.uploads[1].upload_id, "u2");
        assert_eq!(p1.next_key_marker.as_deref(), Some("a.bin"));
        assert_eq!(p1.next_upload_id_marker.as_deref(), Some("u2"));

        // Page 2 using markers -> CommonPrefixes ["dir/"] + upload "z.bin"
        let p2 = paginate_multipart_uploads(
            "b",
            all.clone(),
            "",
            Some("/"),
            p1.next_key_marker.as_deref(),
            p1.next_upload_id_marker.as_deref(),
            2,
        );
        assert!(!p2.is_truncated);
        assert_eq!(p2.common_prefixes, vec!["dir/".to_string()]);
        assert_eq!(p2.uploads.len(), 1);
        assert_eq!(p2.uploads[0].key, "z.bin");

        // Mid-duplicate-key pagination: max-uploads=1 advances from a.bin/u1 -> a.bin/u2
        let mid1 = paginate_multipart_uploads("b", all.clone(), "", None, None, None, 1);
        assert_eq!(mid1.uploads[0].upload_id, "u1");
        let mid2 = paginate_multipart_uploads(
            "b",
            all,
            "",
            None,
            mid1.next_key_marker.as_deref(),
            mid1.next_upload_id_marker.as_deref(),
            1,
        );
        assert_eq!(mid2.uploads.len(), 1);
        assert_eq!(mid2.uploads[0].key, "a.bin");
        assert_eq!(mid2.uploads[0].upload_id, "u2");
    }
}
