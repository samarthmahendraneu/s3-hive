//! Reproducible benchmark & profiler for `s3-fly-swarm`:
//! 1. Hedged read tail latency & `JoinSet` straggler task cancellation (`fanout = 0` vs `2`).
//! 2. `LRC(6, 2, 2)` vs `RS(6, 4)` single-shard and multi-shard churn repair traffic & latency.
//!
//! Run with:
//! ```sh
//! cargo run --release --locked -p s3-fly-swarm --example bench_hedged_lrc_churn
//! ```

use bytes::Bytes;
use s3_fly_core::crypto::SigV4Credentials;
use s3_fly_core::{DeviceClass, DeviceProfile};
use s3_fly_swarm::HiveOrganism;
use std::collections::BTreeMap;
use std::time::{Duration, Instant};
use uuid::Uuid;

fn percentile(sorted: &[f64], p: f64) -> f64 {
    if sorted.is_empty() {
        return 0.0;
    }
    let idx = ((sorted.len() - 1) as f64 * p).round() as usize;
    sorted[idx.min(sorted.len() - 1)]
}

#[tokio::main]
async fn main() {
    let dir = std::env::temp_dir().join(format!("s3-hive-bench-{}", Uuid::new_v4()));
    let hive = HiveOrganism::boot(
        &dir,
        "bench-queen",
        "127.0.0.1:19400",
        "az-alpha",
        9, // 10-host local mesh (RS(6,4) & LRC(6,2,2))
        "bench-cluster-secret",
        SigV4Credentials::default(),
    )
    .expect("boot hive");

    hive.set_local_device_profile(DeviceProfile::preset(
        DeviceClass::LinuxServerNas,
        "Benchmark NAS",
        1.0,
    ));
    hive.set_repair_budget_bps(0); // measure unthrottled repair throughput
    hive.create_bucket("bench").expect("create bucket");

    // 4 MiB full stripe payload (realistic residential media / backup stripe)
    let stripe_bytes = 4 * 1024 * 1024usize;
    let payload = Bytes::from(
        (0..stripe_bytes)
            .map(|i| ((i.wrapping_mul(131) ^ (i >> 4)) & 0xFF) as u8)
            .collect::<Vec<u8>>(),
    );

    println!("=== S3-Hive Swarm Profiler: Hedged Read Cancellation & LRC Churn Repair ===");
    println!("Stripe size: {:.2} MiB | Fleet: 10 storage hosts\n", stripe_bytes as f64 / (1024.0 * 1024.0));

    // -------------------------------------------------------------------------
    // Benchmark 1: Hedged Read Tail Latency & Straggler Cancellation
    // -------------------------------------------------------------------------
    let lrc_meta = hive
        .put_object(
            "bench",
            "video/4mb-lrc.mp4",
            payload.clone(),
            "video/mp4".into(),
            BTreeMap::new(),
            None,
        )
        .await
        .expect("put LRC object");
    let shards = &lrc_meta.stripes[0].shards;
    let straggler_delay_ms = 120u64;
    let iterations = 8usize;

    println!("1) Hedged Read Cancellation (injected {straggler_delay_ms} ms straggler delay, {iterations} reads/config)");
    println!("| Fanout | Slow Peers | p50 (ms) | p95 (ms) | p99 (ms) | Cancelled Tasks | Leaked In-Flight |");
    println!("|-------:|-----------:|---------:|---------:|---------:|----------------:|-----------------:|");

    for fanout in [0usize, 2usize] {
        hive.cortex.set_hedged_read_fanout(fanout);
        for slow_count in [0usize, 1usize, 2usize] {
            hive.clear_peer_read_delays();
            // Inject stragglers across distinct LRC local groups (D0 in G0, D3 in G1)
            let slow_indices: &[usize] = match slow_count {
                0 => &[],
                1 => &[0],
                _ => &[0, 3],
            };
            for &idx in slow_indices {
                hive.set_peer_read_delay_ms(&shards[idx].assigned_nodes[0], straggler_delay_ms);
            }

            let cancelled_before = hive.hedged_reads_cancelled();
            let mut latencies_ms = Vec::with_capacity(iterations);
            for _ in 0..iterations {
                hive.cache.invalidate_prefix("bench/");
                let t0 = Instant::now();
                let (_, data) = hive
                    .get_object("bench", "video/4mb-lrc.mp4", None)
                    .await
                    .expect("get LRC object");
                assert_eq!(data.len(), payload.len());
                latencies_ms.push(t0.elapsed().as_secs_f64() * 1000.0);
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
            let cancelled_delta = hive.hedged_reads_cancelled() - cancelled_before;
            let leaked = hive.in_flight_shard_reads();
            latencies_ms.sort_by(|a, b| a.total_cmp(b));

            println!(
                "| {:>6} | {:>10} | {:>8.2} | {:>8.2} | {:>8.2} | {:>15} | {:>16} |",
                fanout,
                slow_count,
                percentile(&latencies_ms, 0.50),
                percentile(&latencies_ms, 0.95),
                percentile(&latencies_ms, 0.99),
                cancelled_delta,
                leaked
            );
        }
    }
    hive.clear_peer_read_delays();

    // -------------------------------------------------------------------------
    // Benchmark 2: Single-Shard & Two-Shard Churn Repair (LRC(6,2,2) vs RS(6,4))
    // -------------------------------------------------------------------------
    println!("\n2) Churn Repair Traffic & Latency (4 MiB stripe, shard size ~{:.1} KiB)",
        shards[0].size as f64 / 1024.0);
    println!("| Scheme     | Churn Scenario      | Healed | Shards Read | Read MiB | Local LRC Heals | Elapsed (ms) |");
    println!("|------------|---------------------|-------:|------------:|---------:|----------------:|-------------:|");

    // 2a. LRC(6,2,2) single-shard churn
    let dead_lrc_1 = lrc_meta.stripes[0].shards[1].assigned_nodes[0].clone();
    hive.kill_node(&dead_lrc_1).expect("kill host");
    let t0 = Instant::now();
    let rep_lrc_1 = hive.repair_unavailable_shards().await.expect("repair LRC 1");
    let ms_lrc_1 = t0.elapsed().as_secs_f64() * 1000.0;
    let shard_mib = shards[0].size as f64 / (1024.0 * 1024.0);
    println!(
        "| LRC(6,2,2) | 1-peer single shard | {:>6} | {:>11} | {:>8.2} | {:>15} | {:>12.2} |",
        rep_lrc_1.shards_healed,
        rep_lrc_1.repair_shard_reads,
        rep_lrc_1.repair_shard_reads as f64 * shard_mib,
        rep_lrc_1.lrc_local_heals,
        ms_lrc_1
    );
    hive.revive_node(&dead_lrc_1).expect("revive host");

    // 2b. LRC(6,2,2) 2-peer cross-group churn (shard #2 in G0 + shard #4 in G1, avoiding viral clone on #0)
    let refreshed_lrc = hive
        .head_object("bench", "video/4mb-lrc.mp4", None)
        .expect("head LRC");
    let dead_lrc_2a = refreshed_lrc.stripes[0].shards[2].assigned_nodes[0].clone();
    let dead_lrc_2b = refreshed_lrc.stripes[0].shards[4].assigned_nodes[0].clone();
    hive.kill_node(&dead_lrc_2a).expect("kill host a");
    hive.kill_node(&dead_lrc_2b).expect("kill host b");
    let t0 = Instant::now();
    let rep_lrc_2 = hive.repair_unavailable_shards().await.expect("repair LRC 2");
    let ms_lrc_2 = t0.elapsed().as_secs_f64() * 1000.0;
    println!(
        "| LRC(6,2,2) | 2-peer cross-group  | {:>6} | {:>11} | {:>8.2} | {:>15} | {:>12.2} |",
        rep_lrc_2.shards_healed,
        rep_lrc_2.repair_shard_reads,
        rep_lrc_2.repair_shard_reads as f64 * shard_mib,
        rep_lrc_2.lrc_local_heals,
        ms_lrc_2
    );
    hive.revive_node(&dead_lrc_2a).expect("revive a");
    hive.revive_node(&dead_lrc_2b).expect("revive b");

    // 2c. RS(6,4) single-shard churn (delete LRC object first so repair targets only RS object)
    hive.delete_object("bench", "video/4mb-lrc.mp4", None, "bench")
        .expect("delete LRC");
    let mut targets = hive.cortex.targets();
    targets.prefer_lrc = false;
    hive.set_optimization_targets(targets);

    let rs_meta = hive
        .put_object(
            "bench",
            "video/4mb-rs.mp4",
            payload.clone(),
            "video/mp4".into(),
            BTreeMap::new(),
            None,
        )
        .await
        .expect("put RS object");
    let rs_shard_mib = rs_meta.stripes[0].shards[0].size as f64 / (1024.0 * 1024.0);
    let dead_rs_1 = rs_meta.stripes[0].shards[1].assigned_nodes[0].clone();
    hive.kill_node(&dead_rs_1).expect("kill RS host");
    let t0 = Instant::now();
    let rep_rs_1 = hive.repair_unavailable_shards().await.expect("repair RS 1");
    let ms_rs_1 = t0.elapsed().as_secs_f64() * 1000.0;
    println!(
        "| RS(6,4)    | 1-peer single shard | {:>6} | {:>11} | {:>8.2} | {:>15} | {:>12.2} |",
        rep_rs_1.shards_healed,
        rep_rs_1.repair_shard_reads,
        rep_rs_1.repair_shard_reads as f64 * rs_shard_mib,
        rep_rs_1.lrc_local_heals,
        ms_rs_1
    );
    hive.revive_node(&dead_rs_1).expect("revive RS host");

    let savings_pct = (1.0
        - (rep_lrc_1.repair_shard_reads as f64 / rep_rs_1.repair_shard_reads.max(1) as f64))
        * 100.0;
    println!("\nMeasured single-shard repair read savings (LRC vs RS): {savings_pct:.1}%");

    let _ = std::fs::remove_dir_all(&dir);
}
