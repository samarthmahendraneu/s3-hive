use axum::http::{HeaderMap, StatusCode};
use s3_fly_core::{DeviceClass, NodeInfo, NodeState};
use s3_fly_swarm::HiveOrganism;
use std::fmt::Write as _;
use std::sync::atomic::{AtomicI64, AtomicU64, Ordering};
use std::time::{Duration, Instant};

pub const PROMETHEUS_CONTENT_TYPE: &str = "text/plain; version=0.0.4; charset=utf-8";
pub const OPENMETRICS_CONTENT_TYPE: &str = "application/openmetrics-text; version=1.0.0; charset=utf-8";

/// Standard Prometheus HTTP latency histogram upper bounds (in seconds).
const HTTP_LATENCY_BUCKETS_SECS: [f64; 12] = [
    0.001, 0.005, 0.01, 0.025, 0.05, 0.1, 0.25, 0.5, 1.0, 2.5, 5.0, 10.0,
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(usize)]
pub enum HttpSurface {
    S3 = 0,
    Fly = 1,
    Ui = 2,
    Peer = 3,
    Metrics = 4,
}

impl HttpSurface {
    const ALL: [Self; 5] = [Self::S3, Self::Fly, Self::Ui, Self::Peer, Self::Metrics];

    pub fn from_path(path: &str) -> Self {
        if path == "/_fly/metrics" || path == "/metrics" {
            Self::Metrics
        } else if path == "/_fly" || path.starts_with("/_fly/") {
            Self::Fly
        } else if path == "/ui" || path.starts_with("/ui/") {
            Self::Ui
        } else if path == "/_peer" || path.starts_with("/_peer/") {
            Self::Peer
        } else {
            Self::S3
        }
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::S3 => "s3",
            Self::Fly => "fly",
            Self::Ui => "ui",
            Self::Peer => "peer",
            Self::Metrics => "metrics",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(usize)]
pub enum StatusClass {
    S2xx = 0,
    S3xx = 1,
    S4xx = 2,
    S5xx = 3,
    Other = 4,
}

impl StatusClass {
    const ALL: [Self; 5] = [
        Self::S2xx,
        Self::S3xx,
        Self::S4xx,
        Self::S5xx,
        Self::Other,
    ];

    pub fn from_status(status: StatusCode) -> Self {
        match status.as_u16() {
            200..=299 => Self::S2xx,
            300..=399 => Self::S3xx,
            400..=499 => Self::S4xx,
            500..=599 => Self::S5xx,
            _ => Self::Other,
        }
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::S2xx => "2xx",
            Self::S3xx => "3xx",
            Self::S4xx => "4xx",
            Self::S5xx => "5xx",
            Self::Other => "other",
        }
    }
}

/// Lock-free, bounded-cardinality HTTP metrics registry attached to `AppState`.
pub struct MetricsRegistry {
    started_at: Instant,
    in_flight: AtomicI64,
    requests: [[AtomicU64; 5]; 5],
    duration_buckets: [AtomicU64; 13],
    duration_micros_sum: AtomicU64,
    duration_count: AtomicU64,
}

impl Default for MetricsRegistry {
    fn default() -> Self {
        Self::new()
    }
}

impl MetricsRegistry {
    pub fn new() -> Self {
        Self {
            started_at: Instant::now(),
            in_flight: AtomicI64::new(0),
            requests: std::array::from_fn(|_| std::array::from_fn(|_| AtomicU64::new(0))),
            duration_buckets: std::array::from_fn(|_| AtomicU64::new(0)),
            duration_micros_sum: AtomicU64::new(0),
            duration_count: AtomicU64::new(0),
        }
    }

    /// Increment the in-flight gauge and return an RAII guard that always decrements it on drop.
    pub fn track_in_flight(&self) -> InFlightGuard<'_> {
        self.in_flight.fetch_add(1, Ordering::Relaxed);
        InFlightGuard { registry: self }
    }

    pub fn in_flight(&self) -> i64 {
        self.in_flight.load(Ordering::Relaxed).max(0)
    }

    pub fn uptime_seconds(&self) -> f64 {
        self.started_at.elapsed().as_secs_f64()
    }

    pub fn record_http_request(&self, surface: HttpSurface, status: StatusCode, elapsed: Duration) {
        let class = StatusClass::from_status(status);
        self.requests[surface as usize][class as usize].fetch_add(1, Ordering::Relaxed);

        let secs = elapsed.as_secs_f64();
        let micros = elapsed.as_micros().min(u64::MAX as u128) as u64;
        self.duration_micros_sum.fetch_add(micros, Ordering::Relaxed);
        self.duration_count.fetch_add(1, Ordering::Relaxed);

        let bucket_idx = HTTP_LATENCY_BUCKETS_SECS
            .iter()
            .position(|&bound| secs <= bound)
            .unwrap_or(HTTP_LATENCY_BUCKETS_SECS.len());
        self.duration_buckets[bucket_idx].fetch_add(1, Ordering::Relaxed);
    }
}

pub struct InFlightGuard<'a> {
    registry: &'a MetricsRegistry,
}

impl Drop for InFlightGuard<'_> {
    fn drop(&mut self) {
        self.registry.in_flight.fetch_sub(1, Ordering::Relaxed);
    }
}

/// Returns `true` if the client prefers OpenMetrics 1.0 text exposition over Prometheus 0.0.4.
///
/// Follows RFC 9110 `Accept` quality (`q`) weights between `application/openmetrics-text` and
/// `text/plain`, defaulting to Prometheus 0.0.4 when OpenMetrics is not explicitly requested or
/// has `q=0`.
pub fn wants_openmetrics(headers: &HeaderMap) -> bool {
    let mut openmetrics_q: Option<f32> = None;
    let mut text_plain_q: Option<f32> = None;

    for raw in headers
        .get_all(axum::http::header::ACCEPT)
        .iter()
        .filter_map(|v| v.to_str().ok())
    {
        for part in raw.split(',') {
            let mut segments = part.split(';').map(str::trim);
            let media_type = segments.next().unwrap_or("");
            let is_openmetrics = media_type.eq_ignore_ascii_case("application/openmetrics-text");
            let is_text_plain = media_type.eq_ignore_ascii_case("text/plain");
            if !is_openmetrics && !is_text_plain {
                continue;
            }

            let mut q = 1.0_f32;
            for param in segments {
                if let Some((k, v)) = param.split_once('=') {
                    if k.trim().eq_ignore_ascii_case("q") {
                        if let Ok(parsed) = v.trim().parse::<f32>() {
                            if parsed.is_finite() {
                                q = parsed.clamp(0.0, 1.0);
                            }
                        }
                    }
                }
            }

            if is_openmetrics {
                openmetrics_q = Some(openmetrics_q.map_or(q, |prev| prev.max(q)));
            } else {
                text_plain_q = Some(text_plain_q.map_or(q, |prev| prev.max(q)));
            }
        }
    }

    match openmetrics_q {
        Some(om_q) if om_q > 0.0 => om_q >= text_plain_q.unwrap_or(0.0),
        _ => false,
    }
}

fn escape_label_value(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for ch in raw.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            // Prometheus 0.0.4 and OpenMetrics 1.0 only permit \\, \", and \n escapes in labels.
            '\r' => {}
            other => out.push(other),
        }
    }
    out
}

fn format_f64(value: f64) -> String {
    if value.is_nan() {
        "0".to_string()
    } else if value.is_infinite() {
        if value.is_sign_positive() {
            "+Inf".to_string()
        } else {
            "-Inf".to_string()
        }
    } else if value == 0.0 {
        "0".to_string()
    } else {
        let formatted = format!("{value:.6}");
        let trimmed = formatted.trim_end_matches('0').trim_end_matches('.');
        if trimmed.is_empty() || trimmed == "-0" {
            "0".to_string()
        } else {
            trimmed.to_string()
        }
    }
}

fn device_class_slug(class: DeviceClass) -> &'static str {
    match class {
        DeviceClass::MacDesktop => "mac_desktop",
        DeviceClass::MacLaptop => "mac_laptop",
        DeviceClass::LinuxServerNas => "linux_server_nas",
        DeviceClass::WindowsDesktop => "windows_desktop",
        DeviceClass::Phone => "phone",
        DeviceClass::CloudWitness => "cloud_witness",
        DeviceClass::EdgeVirtual => "edge_virtual",
    }
}

fn write_header(out: &mut String, name: &str, help: &str, metric_type: &str) {
    let _ = writeln!(out, "# HELP {name} {help}");
    let _ = writeln!(out, "# TYPE {name} {metric_type}");
}

fn write_counter_header(out: &mut String, base_name: &str, help: &str, openmetrics: bool) {
    if openmetrics {
        write_header(out, base_name, help, "counter");
    } else {
        let full_name = format!("{base_name}_total");
        write_header(out, &full_name, help, "counter");
    }
}

fn write_u64_counter(
    out: &mut String,
    base_name: &str,
    help: &str,
    value: u64,
    openmetrics: bool,
) {
    write_counter_header(out, base_name, help, openmetrics);
    let _ = writeln!(out, "{base_name}_total {value}");
}

fn write_u64_metric(out: &mut String, name: &str, help: &str, metric_type: &str, value: u64) {
    write_header(out, name, help, metric_type);
    let _ = writeln!(out, "{name} {value}");
}

fn write_f64_metric(out: &mut String, name: &str, help: &str, metric_type: &str, value: f64) {
    write_header(out, name, help, metric_type);
    let _ = writeln!(out, "{name} {}", format_f64(value));
}

/// Render live S3-Hive cluster, storage, immune, cortex, and HTTP telemetry in Prometheus 0.0.4
/// (or OpenMetrics 1.0 when `openmetrics` is `true`) text exposition format.
///
/// Security invariant: Never emits credentials, bind IP addresses, `iroh_node_id`, recovery phrases,
/// bucket names, or object keys.
pub fn render_prometheus(
    hive: &HiveOrganism,
    registry: &MetricsRegistry,
    openmetrics: bool,
) -> String {
    let status = hive.organism_status();
    let mut nodes: Vec<NodeInfo> = hive.list_nodes();
    nodes.sort_by(|a, b| a.id.cmp(&b.id));

    let iroh_online = u64::from(hive.iroh_node_id().is_some());
    let witnesses_attached = hive.list_s3_witnesses().len() as u64;
    let sync_rules = hive.folder_sync.list_rules();
    let sync_folders_configured = sync_rules.len() as u64;
    let sync_folders_enabled = sync_rules.iter().filter(|r| r.enabled).count() as u64;
    let worm_snapshots = hive.list_immutable_snapshots().len() as u64;

    let mut out = String::with_capacity(8192);

    // -------------------------------------------------------------------------
    // 1. Build & Process Info
    // -------------------------------------------------------------------------
    if openmetrics {
        write_header(
            &mut out,
            "s3_hive_build",
            "Static build and local node metadata for this S3-Hive instance.",
            "info",
        );
    } else {
        write_header(
            &mut out,
            "s3_hive_build_info",
            "Static build and local node metadata for this S3-Hive instance.",
            "gauge",
        );
    }
    let _ = writeln!(
        out,
        "s3_hive_build_info{{version=\"{}\",node_id=\"{}\"}} 1",
        escape_label_value(env!("CARGO_PKG_VERSION")),
        escape_label_value(&status.local_node_id),
    );

    write_f64_metric(
        &mut out,
        "s3_hive_uptime_seconds",
        "Seconds since this S3-Hive HTTP server initialized.",
        "gauge",
        registry.uptime_seconds(),
    );
    write_u64_metric(
        &mut out,
        "s3_hive_p2p_iroh_online",
        "Whether the NAT-traversing iroh QUIC P2P endpoint is online (1 = online, 0 = offline).",
        "gauge",
        iroh_online,
    );

    // -------------------------------------------------------------------------
    // 2. HTTP / S3 Server Request Telemetry
    // -------------------------------------------------------------------------
    write_u64_metric(
        &mut out,
        "s3_hive_http_requests_in_flight",
        "Current number of HTTP requests being served by this S3-Hive node.",
        "gauge",
        registry.in_flight() as u64,
    );

    write_counter_header(
        &mut out,
        "s3_hive_http_requests",
        "Total HTTP requests handled by surface and HTTP status class.",
        openmetrics,
    );
    for surface in HttpSurface::ALL {
        for class in StatusClass::ALL {
            let count = registry.requests[surface as usize][class as usize].load(Ordering::Relaxed);
            if count > 0 || (surface == HttpSurface::S3 && class == StatusClass::S2xx) {
                let _ = writeln!(
                    out,
                    "s3_hive_http_requests_total{{surface=\"{}\",status_class=\"{}\"}} {count}",
                    surface.as_str(),
                    class.as_str(),
                );
            }
        }
    }

    write_header(
        &mut out,
        "s3_hive_http_request_duration_seconds",
        "HTTP request latency distribution in seconds.",
        "histogram",
    );
    let mut cumulative = 0u64;
    for (idx, bound) in HTTP_LATENCY_BUCKETS_SECS.iter().enumerate() {
        cumulative = cumulative.saturating_add(registry.duration_buckets[idx].load(Ordering::Relaxed));
        let _ = writeln!(
            out,
            "s3_hive_http_request_duration_seconds_bucket{{le=\"{}\"}} {cumulative}",
            format_f64(*bound),
        );
    }
    cumulative = cumulative
        .saturating_add(registry.duration_buckets[HTTP_LATENCY_BUCKETS_SECS.len()].load(Ordering::Relaxed));
    let total_count = registry.duration_count.load(Ordering::Relaxed).max(cumulative);
    let _ = writeln!(
        out,
        "s3_hive_http_request_duration_seconds_bucket{{le=\"+Inf\"}} {total_count}"
    );
    let total_sum_secs = registry.duration_micros_sum.load(Ordering::Relaxed) as f64 / 1_000_000.0;
    let _ = writeln!(
        out,
        "s3_hive_http_request_duration_seconds_sum {}",
        format_f64(total_sum_secs)
    );
    let _ = writeln!(
        out,
        "s3_hive_http_request_duration_seconds_count {total_count}"
    );

    // -------------------------------------------------------------------------
    // 3. Swarm Membership & Failure Domains
    // -------------------------------------------------------------------------
    write_header(
        &mut out,
        "s3_hive_nodes",
        "Number of known swarm nodes grouped by SWIM/immune membership state.",
        "gauge",
    );
    let _ = writeln!(out, "s3_hive_nodes{{state=\"alive\"}} {}", status.alive_nodes);
    let _ = writeln!(out, "s3_hive_nodes{{state=\"suspect\"}} {}", status.suspect_nodes);
    let _ = writeln!(out, "s3_hive_nodes{{state=\"dead\"}} {}", status.dead_nodes);
    let _ = writeln!(
        out,
        "s3_hive_nodes{{state=\"quarantined\"}} {}",
        status.quarantined_nodes
    );

    write_u64_metric(
        &mut out,
        "s3_hive_nodes_configured",
        "Total number of nodes registered in the swarm topology.",
        "gauge",
        status.total_nodes as u64,
    );
    write_u64_metric(
        &mut out,
        "s3_hive_nodes_aging",
        "Number of nodes flagged for proactive Youth Migration due to hardware age or SMART wear.",
        "gauge",
        status.aging_nodes as u64,
    );
    write_u64_metric(
        &mut out,
        "s3_hive_nodes_storage_eligible",
        "Number of storage-eligible nodes participating in erasure-coded shard placement.",
        "gauge",
        status.durability.storage_eligible_nodes as u64,
    );
    write_u64_metric(
        &mut out,
        "s3_hive_failure_domains",
        "Number of distinct physical or zone failure domains among storage-eligible hosts.",
        "gauge",
        status.durability.distinct_failure_domains as u64,
    );
    write_u64_metric(
        &mut out,
        "s3_hive_witnesses_attached",
        "Number of encrypted S3 Cloud Witness backends attached for quorum continuity.",
        "gauge",
        witnesses_attached,
    );
    write_u64_metric(
        &mut out,
        "s3_hive_sync_folders_configured",
        "Total number of bidirectional OS folder sync rules configured on this node.",
        "gauge",
        sync_folders_configured,
    );
    write_u64_metric(
        &mut out,
        "s3_hive_sync_folders_enabled",
        "Number of currently enabled bidirectional OS folder sync rules.",
        "gauge",
        sync_folders_enabled,
    );
    write_u64_metric(
        &mut out,
        "s3_hive_worm_snapshots",
        "Number of immutable WORM snapshots stored in metadata.",
        "gauge",
        worm_snapshots,
    );

    // -------------------------------------------------------------------------
    // 4. Storage, Erasure Coding & Durability
    // -------------------------------------------------------------------------
    write_u64_metric(
        &mut out,
        "s3_hive_buckets",
        "Total number of S3 buckets in the swarm metadata.",
        "gauge",
        status.bucket_count as u64,
    );
    write_u64_metric(
        &mut out,
        "s3_hive_objects",
        "Total number of live S3 objects tracked in the swarm metadata.",
        "gauge",
        status.object_count as u64,
    );
    write_u64_metric(
        &mut out,
        "s3_hive_logical_bytes",
        "Total logical user object payload bytes stored across all buckets.",
        "gauge",
        status.total_logical_bytes,
    );
    write_u64_metric(
        &mut out,
        "s3_hive_shards_stored",
        "Total erasure-coded shards currently stored across all known swarm nodes.",
        "gauge",
        status.total_shards_stored as u64,
    );
    write_u64_metric(
        &mut out,
        "s3_hive_shards_degraded",
        "Number of object shards currently placed on non-routable (dead or quarantined) nodes.",
        "gauge",
        status.degraded_shards as u64,
    );
    write_u64_metric(
        &mut out,
        "s3_hive_erasure_data_shards",
        "Configured Reed-Solomon data shard count (k) for the active durability profile.",
        "gauge",
        status.durability.profile.data_shards as u64,
    );
    write_u64_metric(
        &mut out,
        "s3_hive_erasure_parity_shards",
        "Configured Reed-Solomon parity shard count (m) for the active durability profile.",
        "gauge",
        status.durability.profile.parity_shards as u64,
    );
    write_f64_metric(
        &mut out,
        "s3_hive_durability_nines",
        "Theoretical IID Markov durability in nines (-log10 annual loss probability).",
        "gauge",
        status.durability.durability_nines,
    );
    write_f64_metric(
        &mut out,
        "s3_hive_effective_durability_nines",
        "Correlated-failure and failure-domain-adjusted durability in nines.",
        "gauge",
        status.durability.effective_durability_nines,
    );
    write_f64_metric(
        &mut out,
        "s3_hive_availability_percent",
        "Estimated cluster read/write availability percentage.",
        "gauge",
        status.durability.availability_percent,
    );
    write_f64_metric(
        &mut out,
        "s3_hive_correlated_risk_factor",
        "Correlated-failure coupling factor (1.0 = independent failure domains; lower = higher shared risk).",
        "gauge",
        status.durability.correlated_risk_factor,
    );
    write_u64_metric(
        &mut out,
        "s3_hive_quorum_warning_active",
        "Whether the durability engine has raised a quorum or failure-domain warning (1 = active, 0 = healthy).",
        "gauge",
        u64::from(status.durability.quorum_warning.is_some()),
    );

    // -------------------------------------------------------------------------
    // 5. Self-Healing, Viral Mitosis, Youth Migration & GC Counters
    // -------------------------------------------------------------------------
    write_u64_counter(
        &mut out,
        "s3_hive_heals",
        "Total erasure-coded shards reconstructed and healed by the background Macrophage scrubber.",
        status.total_heals,
        openmetrics,
    );
    write_u64_counter(
        &mut out,
        "s3_hive_viral_mitosis_clones",
        "Total hot-object shard clones created by Viral Mitosis.",
        status.viral_mitosis_clones,
        openmetrics,
    );
    write_u64_counter(
        &mut out,
        "s3_hive_youth_migrations",
        "Total shards proactively evacuated from aging or high-wear hardware.",
        status.total_youth_migrations,
        openmetrics,
    );
    write_u64_counter(
        &mut out,
        "s3_hive_gc_reclaimed_bytes",
        "Total orphan shard bytes reclaimed by background garbage collection.",
        status.total_gc_reclaimed_bytes,
        openmetrics,
    );

    // -------------------------------------------------------------------------
    // 6. Storage Read/Write Operations & Latency
    // -------------------------------------------------------------------------
    write_u64_counter(
        &mut out,
        "s3_hive_storage_reads",
        "Total object read operations recorded by the swarm latency tracker.",
        status.latency.total_reads,
        openmetrics,
    );
    write_u64_counter(
        &mut out,
        "s3_hive_storage_writes",
        "Total object write operations recorded by the swarm latency tracker.",
        status.latency.total_writes,
        openmetrics,
    );

    write_header(
        &mut out,
        "s3_hive_storage_latency_seconds",
        "Sliding-window storage operation latency percentiles in seconds.",
        "gauge",
    );
    let _ = writeln!(
        out,
        "s3_hive_storage_latency_seconds{{percentile=\"p50\"}} {}",
        format_f64(status.latency.p50_ms / 1000.0)
    );
    let _ = writeln!(
        out,
        "s3_hive_storage_latency_seconds{{percentile=\"p95\"}} {}",
        format_f64(status.latency.p95_ms / 1000.0)
    );
    let _ = writeln!(
        out,
        "s3_hive_storage_latency_seconds{{percentile=\"p99\"}} {}",
        format_f64(status.latency.p99_ms / 1000.0)
    );
    write_f64_metric(
        &mut out,
        "s3_hive_storage_latency_avg_seconds",
        "Sliding-window average storage operation latency in seconds.",
        "gauge",
        status.latency.avg_ms / 1000.0,
    );

    // -------------------------------------------------------------------------
    // 7. L1 Hot-Object Cache
    // -------------------------------------------------------------------------
    write_u64_metric(
        &mut out,
        "s3_hive_cache_entries",
        "Current number of cached objects in the L1 hot cache.",
        "gauge",
        status.cache.entries as u64,
    );
    write_u64_metric(
        &mut out,
        "s3_hive_cache_bytes_used",
        "Current memory bytes used by the L1 hot cache.",
        "gauge",
        status.cache.bytes_used as u64,
    );
    write_u64_metric(
        &mut out,
        "s3_hive_cache_bytes_max",
        "Configured maximum memory budget in bytes for the L1 hot cache.",
        "gauge",
        status.cache.max_bytes as u64,
    );
    write_u64_counter(
        &mut out,
        "s3_hive_cache_hits",
        "Total L1 hot-object cache hits.",
        status.cache.hits,
        openmetrics,
    );
    write_u64_counter(
        &mut out,
        "s3_hive_cache_misses",
        "Total L1 hot-object cache misses.",
        status.cache.misses,
        openmetrics,
    );
    write_u64_counter(
        &mut out,
        "s3_hive_cache_evictions",
        "Total L1 hot-object cache evictions.",
        status.cache.evictions,
        openmetrics,
    );
    write_f64_metric(
        &mut out,
        "s3_hive_cache_hit_ratio",
        "Current L1 hot-object cache hit ratio (0.0 to 1.0).",
        "gauge",
        status.cache.hit_rate,
    );

    // -------------------------------------------------------------------------
    // 8. Adaptive Immune System
    // -------------------------------------------------------------------------
    write_u64_metric(
        &mut out,
        "s3_hive_immune_quarantined_nodes",
        "Number of peers currently quarantined by the adaptive immune system.",
        "gauge",
        status.immune.quarantined_nodes.len() as u64,
    );
    write_u64_counter(
        &mut out,
        "s3_hive_immune_bit_rot_neutralized",
        "Total corrupted shards detected via BLAKE3 verification and neutralized.",
        status.immune.bit_rot_neutralized,
        openmetrics,
    );
    write_u64_counter(
        &mut out,
        "s3_hive_immune_byzantine_strikes",
        "Total Byzantine trust penalty strikes recorded against misbehaving peers.",
        status.immune.byzantine_strikes_total,
        openmetrics,
    );
    write_u64_counter(
        &mut out,
        "s3_hive_immune_throttled_requests",
        "Total client requests rejected by the adaptive T-cell token-bucket rate limiter.",
        status.immune.throttled_requests,
        openmetrics,
    );
    write_u64_counter(
        &mut out,
        "s3_hive_immune_ransomware_shields_triggered",
        "Total times the ransomware mass-delete shield intervened to protect data.",
        status.immune.ransomware_shields_triggered,
        openmetrics,
    );
    write_u64_metric(
        &mut out,
        "s3_hive_immune_rate_limit_rps",
        "Current adaptive per-client token-bucket rate limit in requests per second.",
        "gauge",
        status.immune.rate_limit_rps as u64,
    );

    // -------------------------------------------------------------------------
    // 9. AI Cortex Self-Tuning Engine
    // -------------------------------------------------------------------------
    write_u64_metric(
        &mut out,
        "s3_hive_cortex_generation",
        "Current evolutionary generation of the AI Cortex hyperparameter optimizer.",
        "gauge",
        status.cortex.generation,
    );
    write_f64_metric(
        &mut out,
        "s3_hive_cortex_fitness_current",
        "Current composite fitness score observed by the AI Cortex.",
        "gauge",
        status.cortex.current_fitness,
    );
    write_f64_metric(
        &mut out,
        "s3_hive_cortex_fitness_best",
        "Best champion composite fitness score achieved by the AI Cortex.",
        "gauge",
        status.cortex.best_fitness,
    );
    write_u64_counter(
        &mut out,
        "s3_hive_cortex_rollbacks",
        "Total evolutionary mutations automatically rolled back by the AI Cortex.",
        status.cortex.rollbacks,
        openmetrics,
    );
    write_u64_metric(
        &mut out,
        "s3_hive_cortex_hedged_read_fanout",
        "Active speculative peer fanout for hedged quorum reads.",
        "gauge",
        status.cortex.active_genome.hedged_read_fanout as u64,
    );
    write_u64_metric(
        &mut out,
        "s3_hive_cortex_scrub_interval_seconds",
        "Active Macrophage bit-rot background scrub interval in seconds.",
        "gauge",
        status.cortex.active_genome.scrub_interval_secs,
    );

    // -------------------------------------------------------------------------
    // 10. Per-Node Swarm Health & Capacity
    // -------------------------------------------------------------------------
    write_header(
        &mut out,
        "s3_hive_node_up",
        "Whether a swarm peer is currently Alive (1 = alive, 0 = suspect/dead/quarantined).",
        "gauge",
    );
    for node in &nodes {
        let up = u64::from(node.state == NodeState::Alive);
        let _ = writeln!(
            out,
            "s3_hive_node_up{{node_id=\"{}\",zone=\"{}\",device_class=\"{}\",virtual=\"{}\"}} {up}",
            escape_label_value(&node.id),
            escape_label_value(&node.zone),
            device_class_slug(node.device_profile.device_class),
            node.is_virtual,
        );
    }

    write_header(
        &mut out,
        "s3_hive_node_rtt_seconds",
        "EWMA round-trip latency to each swarm peer in seconds.",
        "gauge",
    );
    for node in &nodes {
        let _ = writeln!(
            out,
            "s3_hive_node_rtt_seconds{{node_id=\"{}\",zone=\"{}\"}} {}",
            escape_label_value(&node.id),
            escape_label_value(&node.zone),
            format_f64(node.ewma_rtt_ms / 1000.0),
        );
    }

    write_header(
        &mut out,
        "s3_hive_node_pheromone_score",
        "Ant-colony pheromone routing score [0.0, 1.0] for each swarm peer.",
        "gauge",
    );
    for node in &nodes {
        let _ = writeln!(
            out,
            "s3_hive_node_pheromone_score{{node_id=\"{}\",zone=\"{}\"}} {}",
            escape_label_value(&node.id),
            escape_label_value(&node.zone),
            format_f64(node.pheromone_score),
        );
    }

    write_header(
        &mut out,
        "s3_hive_node_trust_score",
        "Adaptive immune cryptographic trust score [0.0, 1.0] for each swarm peer.",
        "gauge",
    );
    for node in &nodes {
        let _ = writeln!(
            out,
            "s3_hive_node_trust_score{{node_id=\"{}\",zone=\"{}\"}} {}",
            escape_label_value(&node.id),
            escape_label_value(&node.zone),
            format_f64(node.trust_score),
        );
    }

    write_header(
        &mut out,
        "s3_hive_node_shards",
        "Number of erasure-coded shards currently held by each swarm peer.",
        "gauge",
    );
    for node in &nodes {
        let _ = writeln!(
            out,
            "s3_hive_node_shards{{node_id=\"{}\",zone=\"{}\"}} {}",
            escape_label_value(&node.id),
            escape_label_value(&node.zone),
            node.shard_count,
        );
    }

    write_header(
        &mut out,
        "s3_hive_node_stored_bytes",
        "Physical shard bytes stored on each swarm peer.",
        "gauge",
    );
    for node in &nodes {
        let _ = writeln!(
            out,
            "s3_hive_node_stored_bytes{{node_id=\"{}\",zone=\"{}\"}} {}",
            escape_label_value(&node.id),
            escape_label_value(&node.zone),
            node.bytes_stored,
        );
    }

    write_header(
        &mut out,
        "s3_hive_node_capacity_bytes",
        "Reported storage capacity in bytes on each swarm peer.",
        "gauge",
    );
    for node in &nodes {
        let _ = writeln!(
            out,
            "s3_hive_node_capacity_bytes{{node_id=\"{}\",zone=\"{}\"}} {}",
            escape_label_value(&node.id),
            escape_label_value(&node.zone),
            node.capacity_bytes,
        );
    }

    write_header(
        &mut out,
        "s3_hive_node_quota_bytes",
        "Configured hard storage quota in bytes on each swarm peer (0 = unbounded).",
        "gauge",
    );
    for node in &nodes {
        let _ = writeln!(
            out,
            "s3_hive_node_quota_bytes{{node_id=\"{}\",zone=\"{}\"}} {}",
            escape_label_value(&node.id),
            escape_label_value(&node.zone),
            node.storage_quota_bytes,
        );
    }

    if openmetrics {
        out.push_str("# EOF\n");
    }

    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::HeaderValue;
    use s3_fly_core::crypto::SigV4Credentials;
    use std::collections::HashSet;
    use uuid::Uuid;

    #[test]
    fn label_escaping_and_float_formatting_are_prometheus_safe() {
        assert_eq!(escape_label_value(r#"az-"east"\1"#), r#"az-\"east\"\\1"#);
        assert_eq!(escape_label_value("line1\r\nline2\r"), r"line1\nline2");

        assert_eq!(format_f64(f64::NAN), "0");
        assert_eq!(format_f64(f64::INFINITY), "+Inf");
        assert_eq!(format_f64(f64::NEG_INFINITY), "-Inf");
        assert_eq!(format_f64(-0.0), "0");
        assert_eq!(format_f64(0.005), "0.005");
        assert_eq!(format_f64(11.0), "11");
    }

    #[test]
    fn openmetrics_accept_negotiation_respects_q_values() {
        let mut headers = HeaderMap::new();
        assert!(!wants_openmetrics(&headers));

        headers.insert(
            axum::http::header::ACCEPT,
            HeaderValue::from_static(
                "application/openmetrics-text;version=1.0.0;q=0.5, text/plain;version=0.0.4;q=0.4",
            ),
        );
        assert!(wants_openmetrics(&headers));

        let mut prefer_prom = HeaderMap::new();
        prefer_prom.insert(
            axum::http::header::ACCEPT,
            HeaderValue::from_static(
                "application/openmetrics-text;version=1.0.0;q=0.4, text/plain;version=0.0.4;q=0.9",
            ),
        );
        assert!(!wants_openmetrics(&prefer_prom));

        let mut rejected = HeaderMap::new();
        rejected.insert(
            axum::http::header::ACCEPT,
            HeaderValue::from_static("application/openmetrics-text;q=0, text/plain;q=1"),
        );
        assert!(!wants_openmetrics(&rejected));
    }

    #[test]
    fn registry_tracks_in_flight_surface_and_histogram_buckets() {
        let reg = MetricsRegistry::new();
        assert_eq!(reg.in_flight(), 0);
        {
            let _g1 = reg.track_in_flight();
            let _g2 = reg.track_in_flight();
            assert_eq!(reg.in_flight(), 2);
        }
        assert_eq!(reg.in_flight(), 0);

        assert_eq!(HttpSurface::from_path("/metrics"), HttpSurface::Metrics);
        assert_eq!(HttpSurface::from_path("/_fly/metrics"), HttpSurface::Metrics);
        assert_eq!(HttpSurface::from_path("/_fly/status"), HttpSurface::Fly);
        assert_eq!(HttpSurface::from_path("/ui/manifest.json"), HttpSurface::Ui);
        assert_eq!(HttpSurface::from_path("/_peer/ping"), HttpSurface::Peer);
        assert_eq!(HttpSurface::from_path("/photos/cat.jpg"), HttpSurface::S3);

        reg.record_http_request(HttpSurface::S3, StatusCode::OK, Duration::from_millis(8));
        reg.record_http_request(
            HttpSurface::S3,
            StatusCode::NOT_FOUND,
            Duration::from_millis(300),
        );
        assert_eq!(
            reg.requests[HttpSurface::S3 as usize][StatusClass::S2xx as usize]
                .load(Ordering::Relaxed),
            1
        );
        assert_eq!(
            reg.requests[HttpSurface::S3 as usize][StatusClass::S4xx as usize]
                .load(Ordering::Relaxed),
            1
        );
        assert_eq!(reg.duration_count.load(Ordering::Relaxed), 2);
    }

    #[test]
    fn rendered_exposition_matches_prometheus_and_openmetrics_rules_without_leaking_secrets() {
        let dir = std::env::temp_dir().join(format!("s3-hive-metrics-unit-{}", Uuid::new_v4()));
        let secret_access = "AKIA_SUPER_SECRET_ACCESS";
        let secret_key = "SUPER_SECRET_SIGNING_KEY_999";
        let cluster_secret = "CLUSTER_SHARED_SECRET_XYZ";

        let hive = HiveOrganism::boot(
            &dir,
            "metrics-unit-node",
            "127.0.0.1:19999",
            "az-metrics",
            3,
            cluster_secret,
            SigV4Credentials {
                access_key: secret_access.to_string(),
                secret_key: secret_key.to_string(),
                region: "us-east-1".to_string(),
            },
        )
        .unwrap();

        hive.create_bucket("private-tax-docs").unwrap();
        let reg = MetricsRegistry::new();
        reg.record_http_request(HttpSurface::S3, StatusCode::OK, Duration::from_millis(4));

        let prom = render_prometheus(&hive, &reg, false);
        assert!(!prom.ends_with("# EOF\n"));

        let om = render_prometheus(&hive, &reg, true);
        assert!(om.ends_with("# EOF\n"));

        // Privacy invariant: never leak credentials, cluster secret, bind IP, or bucket names.
        for forbidden in [
            secret_access,
            secret_key,
            cluster_secret,
            "127.0.0.1:19999",
            "private-tax-docs",
        ] {
            assert!(
                !prom.contains(forbidden),
                "Prometheus output leaked forbidden value: {forbidden}"
            );
        }

        // Structural validation: unique # TYPE headers, valid counter naming, monotonic histogram.
        let mut seen_types = HashSet::new();
        let mut hist_buckets = Vec::new();
        let mut hist_count: Option<u64> = None;

        for line in prom.lines() {
            assert!(!line.trim().is_empty(), "unexpected blank line in exposition");
            if let Some(rest) = line.strip_prefix("# TYPE ") {
                let mut parts = rest.split_whitespace();
                let name = parts.next().unwrap();
                let kind = parts.next().unwrap();
                assert!(
                    seen_types.insert(name.to_string()),
                    "duplicate # TYPE for {name}"
                );
                if kind == "counter" {
                    assert!(
                        name.ends_with("_total"),
                        "counter metric '{name}' must end with _total"
                    );
                }
                if kind == "gauge" {
                    assert!(
                        !name.ends_with("_total"),
                        "gauge metric '{name}' must not end with _total"
                    );
                }
            } else if line.starts_with("# HELP ") {
                // Valid help line.
            } else if line.starts_with("s3_hive_http_request_duration_seconds_bucket{") {
                let val: u64 = line.split_whitespace().last().unwrap().parse().unwrap();
                hist_buckets.push(val);
            } else if let Some(rest) = line.strip_prefix("s3_hive_http_request_duration_seconds_count ") {
                hist_count = Some(rest.parse().unwrap());
            } else {
                let val_str = line.split_whitespace().last().unwrap();
                assert!(
                    val_str == "+Inf" || val_str == "-Inf" || val_str.parse::<f64>().is_ok(),
                    "invalid sample value on line: {line}"
                );
            }
        }

        assert_eq!(hist_buckets.len(), HTTP_LATENCY_BUCKETS_SECS.len() + 1);
        for pair in hist_buckets.windows(2) {
            assert!(pair[0] <= pair[1], "histogram buckets not monotonic: {hist_buckets:?}");
        }
        assert_eq!(hist_buckets.last().copied(), hist_count);
        assert_eq!(hist_count, Some(1));
        assert!(!prom.contains("quantile="));
        assert!(prom.contains("s3_hive_storage_latency_seconds{percentile=\"p50\"}"));

        // OpenMetrics 1.0 strict rules: counter family names omit `_total`, info uses `info` type,
        // no `quantile=` label on gauges, and payload terminates with `# EOF\n`.
        let mut om_seen_types = HashSet::new();
        for line in om.lines() {
            assert!(!line.trim().is_empty(), "unexpected blank line in OpenMetrics");
            if line == "# EOF" {
                continue;
            }
            if let Some(rest) = line.strip_prefix("# TYPE ") {
                let mut parts = rest.split_whitespace();
                let name = parts.next().unwrap();
                let kind = parts.next().unwrap();
                assert!(
                    om_seen_types.insert(name.to_string()),
                    "duplicate OpenMetrics # TYPE for {name}"
                );
                if kind == "counter" {
                    assert!(
                        !name.ends_with("_total"),
                        "OpenMetrics counter family '{name}' must not end with _total"
                    );
                }
                if kind == "gauge" {
                    assert!(
                        !name.ends_with("_info"),
                        "OpenMetrics gauge family '{name}' must not end with _info"
                    );
                }
            }
        }
        assert!(om.contains("# TYPE s3_hive_build info\n"));
        assert!(om.contains("# TYPE s3_hive_http_requests counter\n"));
        assert!(om.contains("s3_hive_http_requests_total{surface=\"s3\",status_class=\"2xx\"} 1\n"));
        assert!(!om.contains("quantile="));

        let _ = std::fs::remove_dir_all(&dir);
    }
}
