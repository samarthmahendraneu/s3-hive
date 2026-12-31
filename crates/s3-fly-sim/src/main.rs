use s3_fly_sim::{run_deterministic_comparison, SimulationConfig};

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let seed = match args
        .iter()
        .position(|arg| arg == "--seed" || arg.starts_with("--seed="))
    {
        None => 42,
        Some(index) => {
            let value = args[index]
                .strip_prefix("--seed=")
                .or_else(|| args.get(index + 1).map(String::as_str));
            let Some(seed) = value.and_then(|value| value.parse::<u64>().ok()) else {
                eprintln!("error: --seed requires an unsigned 64-bit integer (use --seed 42 or --seed=42)");
                std::process::exit(2);
            };
            seed
        }
    };
    let json_out = args
        .iter()
        .position(|a| a == "--json-out")
        .and_then(|i| args.get(i + 1))
        .cloned();

    let cfg = SimulationConfig::full_scale(seed);
    let report = run_deterministic_comparison(&cfg);

    println!("=== S3-Hive Deterministic Distributed Systems Lab (seed={}) ===", report.seed);
    println!("Fleet          : {}", report.fleet_summary);
    println!("Simulated Time : {:.1} days", report.simulated_days);
    println!(
        "Faults Injected: {} partitions | {} power outages | {} disk deaths | {} malicious peers | +/-{}ms clock skew\n",
        report.faults_injected.network_partitions,
        report.faults_injected.power_outage_events,
        report.faults_injected.permanent_disk_failures,
        report.faults_injected.malicious_peers,
        report.faults_injected.max_clock_skew_ms
    );

    println!(
        "{:<48} | {:>9} | {:>10} | {:>10} | {:>7} | {:>8} | {:>9} | {:>9} | {:>6}",
        "Architecture", "Loss Prob", "Read Avail", "Repair GB", "Amp", "p99 ms", "Cloud/TB", "Wh/day", "MetaErr"
    );
    println!("{}", "-".repeat(134));
    for r in &report.results {
        println!(
            "{:<48} | {:>8.4}% | {:>9.3}% | {:>10.2} | {:>6.2}x | {:>8.1} | ${:>8.2} | {:>9.1} | {:>6}",
            r.label,
            r.data_loss_probability * 100.0,
            r.read_availability_percent,
            r.repair_bandwidth_gb,
            r.storage_amplification,
            r.p99_latency_ms,
            r.cloud_expenditure_usd_tb_mo,
            r.energy_consumption_wh_day,
            r.metadata_correctness_violations
        );
    }
    println!();
    for h in &report.highlights {
        println!("  * {h}");
    }

    if let Some(path) = json_out {
        let json = serde_json::to_string_pretty(&report).expect("serialize sim report");
        std::fs::write(&path, json).expect("write json report");
        println!("\nSaved full deterministic report to {path}");
    }
}
