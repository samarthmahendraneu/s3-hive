use crate::types::NodeInfo;
use std::collections::HashSet;

/// Highest Random Weight (HRW / Rendezvous) placement with failure-domain (zone) anti-affinity
/// and bio-inspired pheromone health weighting.
///
/// Guarantees:
/// - Minimal shard movement when hosts join or leave the hive (`1/N` keys move).
/// - Spreads shards across distinct availability zones/racks first so a single rack/zone outage
///   never wipes out quorum.
/// - Excludes Dead or Quarantined nodes automatically.
pub fn select_placement_nodes(
    object_key: &str,
    nodes: &[NodeInfo],
    count: usize,
) -> Vec<NodeInfo> {
    // Strictly prefer storage-eligible nodes (excludes ClientOnly phones and quota-full hosts);
    // fall back to routable nodes only if zero storage-eligible nodes exist.
    let mut routable: Vec<&NodeInfo> = nodes.iter().filter(|n| n.is_storage_eligible()).collect();
    if routable.is_empty() {
        routable = nodes.iter().filter(|n| n.is_routable()).collect();
    }
    if routable.is_empty() || count == 0 {
        return Vec::new();
    }

    // Score each node using deterministic HRW hash weighted by trust, free capacity & pheromone.
    routable.sort_by(|a, b| {
        let sa = hrw_score(object_key, a);
        let sb = hrw_score(object_key, b);
        sb.total_cmp(&sa)
    });

    // Pass 1: maximize zone diversity (1 shard per failure domain first)
    let mut chosen = Vec::with_capacity(count.min(routable.len()));
    let mut used_ids = HashSet::new();
    let mut used_zones = HashSet::new();

    for node in &routable {
        if chosen.len() >= count {
            break;
        }
        if used_zones.insert(node.zone.clone()) {
            used_ids.insert(node.id.clone());
            chosen.push((*node).clone());
        }
    }

    // Pass 2: fill remaining shard slots in strict HRW order across distinct hosts
    for node in &routable {
        if chosen.len() >= count {
            break;
        }
        if used_ids.insert(node.id.clone()) {
            chosen.push((*node).clone());
        }
    }

    chosen
}

/// Rank candidate peer hosts for ultra-low-latency hedged reads using ant-colony pheromone trails
/// (combining EWMA RTT, trust score, and pheromone reinforcement).
pub fn rank_peers_for_read<'a>(peers: &[&'a NodeInfo]) -> Vec<&'a NodeInfo> {
    let mut ranked: Vec<&NodeInfo> = peers.iter().copied().filter(|n| n.is_routable()).collect();
    ranked.sort_by(|a, b| {
        let sa = read_affinity_score(a);
        let sb = read_affinity_score(b);
        sb.total_cmp(&sa)
    });
    ranked
}

pub fn read_affinity_score(node: &NodeInfo) -> f64 {
    let latency_factor = 1.0 / (1.0 + node.ewma_rtt_ms.max(0.05) / 10.0);
    let pheromone = node.pheromone_score.clamp(0.05, 1.0);
    let trust = node.trust_score.clamp(0.0, 1.0);
    let hw_factor = 0.65 + 0.35 * node.device_profile.health_weight();
    trust * latency_factor * (0.4 + 0.6 * pheromone) * hw_factor
}

fn hrw_score(object_key: &str, node: &NodeInfo) -> f64 {
    let mut hasher = blake3::Hasher::new();
    hasher.update(object_key.as_bytes());
    hasher.update(b"::");
    hasher.update(node.id.as_bytes());
    let digest = hasher.finalize();
    let raw = u64::from_le_bytes(digest.as_bytes()[0..8].try_into().unwrap());
    // Uniform (0, 1]
    let u = ((raw as f64) + 1.0) / ((u64::MAX as f64) + 1.0);
    // Device-Aware Weighted Replication: reliable Apple Silicon Macs, NAS servers,
    // and newer devices carry significantly higher HRW weightage than aging disks.
    let device_weight = node.device_profile.health_weight().powf(1.45);
    let weight = (node.trust_score
        * (0.3 + 0.7 * node.free_ratio())
        * (0.5 + 0.5 * node.pheromone_score)
        * device_weight)
        .clamp(0.01, 2.0);
    // Weighted HRW formula: -weight / ln(u)
    -weight / u.ln()
}

/// Availability-aware placement driven directly by exact heterogeneous Poisson-Binomial read
/// availability + zone anti-affinity + minimum-cost cloud witness usage.
///
/// Unlike uniform HRW (which treats a 45%-online mobile peer and a 99%-online NAS similarly aside
/// from heuristic weights), this selector:
/// 1. Starts with diverse local Anchor/EdgeCache/Mobile peers scored by HRW * online probability.
/// 2. Evaluates exact Poisson-Binomial `P(online >= k)` over the selected peer set.
/// 3. Pulls in Cloud Witness peers ONLY when local peers alone cannot meet `target_read_avail`
///    (or when `require_offsite_witness` is true), minimizing monthly cloud expenditure!
pub fn select_availability_aware_nodes(
    object_key: &str,
    nodes: &[NodeInfo],
    k_required: usize,
    total_shards: usize,
    target_read_avail: f64,
    require_offsite_witness: bool,
) -> Vec<NodeInfo> {
    let eligible: Vec<&NodeInfo> = nodes.iter().filter(|n| n.is_storage_eligible()).collect();
    if eligible.is_empty() || total_shards == 0 {
        return Vec::new();
    }

    let mut local_pool: Vec<&NodeInfo> = eligible
        .iter()
        .copied()
        .filter(|n| !n.device_profile.storage_role.is_cloud())
        .collect();
    let mut cloud_pool: Vec<&NodeInfo> = eligible
        .iter()
        .copied()
        .filter(|n| n.device_profile.storage_role.is_cloud())
        .collect();

    // Weight HRW score explicitly by heterogeneous online probability so high-availability Anchors
    // anchor the stripe before intermittent laptops/mobile peers fill remaining slots.
    let score_avail = |n: &NodeInfo| {
        let p = n.device_profile.effective_online_probability().clamp(0.1, 0.9999);
        hrw_score(object_key, n) * (0.35 + 0.65 * p.powi(2))
    };
    local_pool.sort_by(|a, b| score_avail(b).total_cmp(&score_avail(a)));
    cloud_pool.sort_by(|a, b| {
        a.device_profile
            .cloud_cost_per_gb_month
            .total_cmp(&b.device_profile.cloud_cost_per_gb_month)
            .then_with(|| score_avail(b).total_cmp(&score_avail(a)))
    });

    let mut chosen: Vec<NodeInfo> = Vec::with_capacity(total_shards.min(eligible.len()));
    let mut used_ids: HashSet<String> = HashSet::new();
    let mut used_zones: HashSet<String> = HashSet::new();

    // Reserve 1 cheapest offsite Cloud Witness up front if policy requires offsite protection
    if require_offsite_witness {
        if let Some(w) = cloud_pool.first() {
            used_ids.insert(w.id.clone());
            used_zones.insert(w.zone.clone());
            chosen.push((*w).clone());
        }
    }

    // Pass 1: maximize zone diversity across local peers first
    for n in &local_pool {
        if chosen.len() >= total_shards {
            break;
        }
        if used_zones.insert(n.zone.clone()) && used_ids.insert(n.id.clone()) {
            chosen.push((*n).clone());
        }
    }

    // Pass 2: fill remaining slots from local peers first (minimizing cloud spend)
    for n in &local_pool {
        if chosen.len() >= total_shards {
            break;
        }
        if used_ids.insert(n.id.clone()) {
            chosen.push((*n).clone());
        }
    }

    // Pass 3: if still short of `total_shards`, fill from cloud witnesses
    for w in &cloud_pool {
        if chosen.len() >= total_shards {
            break;
        }
        if used_ids.insert(w.id.clone()) {
            chosen.push((*w).clone());
        }
    }

    // Pass 4 (Minimum-Cost Cloud Substitution): check exact Poisson-Binomial read availability.
    // If local-heavy set falls below `target_read_avail`, swap lowest-availability local peers
    // one by one for the cheapest unused Cloud Witness until `target_read_avail` is met!
    for w in &cloud_pool {
        if used_ids.contains(&w.id) {
            continue;
        }
        let probs: Vec<f64> = chosen
            .iter()
            .map(|n| n.device_profile.effective_online_probability())
            .collect();
        let current_avail =
            crate::durability::evaluate_poisson_binomial_read_availability(&probs, k_required);
        if current_avail >= target_read_avail {
            break;
        }
        // Replace the lowest-online-probability non-cloud peer
        if let Some((worst_idx, _)) = chosen
            .iter()
            .enumerate()
            .filter(|(_, n)| !n.device_profile.storage_role.is_cloud())
            .min_by(|(_, a), (_, b)| {
                a.device_profile
                    .effective_online_probability()
                    .total_cmp(&b.device_profile.effective_online_probability())
            })
        {
            used_ids.remove(&chosen[worst_idx].id);
            used_ids.insert(w.id.clone());
            chosen[worst_idx] = (*w).clone();
        } else {
            break;
        }
    }

    chosen
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::device::DeviceClass;

    #[test]
    fn placement_spreads_across_zones_and_skips_dead_nodes() {
        let mut nodes = Vec::new();
        for i in 0..10 {
            let mut n = NodeInfo::new(
                format!("bee-{i:02}"),
                format!("127.0.0.1:{}", 9100 + i),
                format!("zone-{}", i % 5),
            );
            if i == 2 {
                n.state = crate::types::NodeState::Dead;
            }
            if i == 8 {
                n.state = crate::types::NodeState::Quarantined;
            }
            nodes.push(n);
        }

        let selected = select_placement_nodes("bucket/photo.jpg", &nodes, 5);
        assert_eq!(selected.len(), 5);
        assert!(selected.iter().all(|n| n.is_routable()));
        // All 5 distinct zones should be represented!
        let zones: HashSet<_> = selected.iter().map(|n| n.zone.as_str()).collect();
        assert_eq!(zones.len(), 5);
    }

    #[test]
    fn pheromone_ranking_prefers_low_latency_high_trust_peers() {
        let mut fast = NodeInfo::new("fast", "127.0.0.1:9101", "z1");
        fast.ewma_rtt_ms = 0.8;
        fast.pheromone_score = 0.98;

        let mut slow = NodeInfo::new("slow", "127.0.0.1:9102", "z2");
        slow.ewma_rtt_ms = 48.0;
        slow.pheromone_score = 0.5;

        let ranked = rank_peers_for_read(&[&slow, &fast]);
        assert_eq!(ranked[0].id, "fast");
    }

    #[test]
    fn device_aware_hrw_favors_newer_mac_over_aging_node() {
        use crate::device::{DeviceClass, DeviceProfile};

        let mut fresh_mac = NodeInfo::new("mac-studio-new", "127.0.0.1:9101", "z1");
        fresh_mac.device_profile =
            DeviceProfile::preset(DeviceClass::MacDesktop, "Mac Studio M4", 0.3);

        let mut old_pc = NodeInfo::new("old-pc-2018", "127.0.0.1:9102", "z2");
        old_pc.device_profile =
            DeviceProfile::preset(DeviceClass::WindowsDesktop, "Old PC 2018", 7.2);

        let nodes = vec![fresh_mac, old_pc];
        let mut mac_wins = 0usize;
        for i in 0..400 {
            let chosen = select_placement_nodes(&format!("family/photo-{i}.heic"), &nodes, 1);
            if chosen[0].id == "mac-studio-new" {
                mac_wins += 1;
            }
        }
        // New Mac should win the clear majority (> 75%) of top-1 placements!
        assert!(
            mac_wins > 300,
            "expected new Mac to dominate HRW placement (>300/400), got {mac_wins}/400"
        );
    }

    #[test]
    fn placement_excludes_client_only_phones_and_quota_exhausted_hosts() {
        use crate::device::{DeviceClass, DeviceProfile};

        let mut mac = NodeInfo::new("mac-studio", "http://10.0.0.1:9000", "z1");
        mac.device_profile = DeviceProfile::preset(DeviceClass::MacDesktop, "Mac Studio M4", 0.3);

        let mut witness = NodeInfo::new("cloud-witness", "http://10.0.0.2:9000", "z2");
        witness.device_profile =
            DeviceProfile::preset(DeviceClass::CloudWitness, "Hetzner Witness", 0.2);

        let mut iphone = NodeInfo::new("iphone-16", "http://10.0.0.3:9000", "z3");
        iphone.device_profile = DeviceProfile::preset(DeviceClass::Phone, "iPhone 16 Pro", 0.4);

        let mut full_nas = NodeInfo::new("full-nas", "http://10.0.0.4:9000", "z4");
        full_nas.device_profile =
            DeviceProfile::preset(DeviceClass::LinuxServerNas, "Full NAS", 1.0);
        full_nas.storage_quota_bytes = 1024;
        full_nas.bytes_stored = 1024; // 100% full!

        let selected = select_placement_nodes(
            "family/passport.pdf",
            &[mac, witness, iphone, full_nas],
            4,
        );
        let ids: Vec<&str> = selected.iter().map(|n| n.id.as_str()).collect();
        assert_eq!(ids.len(), 2);
        assert!(ids.contains(&"mac-studio"));
        assert!(ids.contains(&"cloud-witness"));
        assert!(!ids.contains(&"iphone-16"), "ClientOnly phone must receive 0 shards");
        assert!(!ids.contains(&"full-nas"), "Quota-full host must receive 0 shards");
    }

    fn placement_node(id: &str, zone: &str, class: DeviceClass) -> NodeInfo {
        use crate::device::DeviceProfile;

        let mut node = NodeInfo::new(id.to_string(), format!("{id}.local:9000"), zone.to_string());
        node.device_profile = DeviceProfile::preset(class, id.to_string(), 0.5);
        node
    }

    fn witness_node(id: &str, zone: &str, cloud_cost_per_gb_month: f64) -> NodeInfo {
        let mut node = placement_node(id, zone, DeviceClass::CloudWitness);
        node.device_profile.cloud_cost_per_gb_month = cloud_cost_per_gb_month;
        node
    }

    fn anchor_locals() -> Vec<NodeInfo> {
        vec![
            placement_node("anchor-desktop", "zone-desktop", DeviceClass::MacDesktop),
            placement_node("anchor-nas", "zone-nas", DeviceClass::LinuxServerNas),
            placement_node(
                "anchor-windows",
                "zone-windows",
                DeviceClass::WindowsDesktop,
            ),
        ]
    }

    fn laptop_locals() -> Vec<NodeInfo> {
        vec![
            placement_node("laptop-1", "zone-laptop-1", DeviceClass::MacLaptop),
            placement_node("laptop-2", "zone-laptop-2", DeviceClass::MacLaptop),
            placement_node("laptop-3", "zone-laptop-3", DeviceClass::MacLaptop),
        ]
    }

    fn witnesses() -> Vec<NodeInfo> {
        vec![
            witness_node("witness-cheap", "zone-cloud-cheap", 0.002),
            witness_node("witness-expensive", "zone-cloud-expensive", 0.012),
        ]
    }

    fn selected_ids(selected: &[NodeInfo]) -> HashSet<String> {
        selected.iter().map(|n| n.id.clone()).collect()
    }

    fn assert_unique_ids(selected: &[NodeInfo]) {
        let ids = selected_ids(selected);
        assert_eq!(
            ids.len(),
            selected.len(),
            "selected node IDs must be unique: {ids:?}"
        );
    }

    fn cloud_ids(selected: &[NodeInfo]) -> Vec<String> {
        selected
            .iter()
            .filter(|n| n.device_profile.storage_role.is_cloud())
            .map(|n| n.id.clone())
            .collect()
    }

    fn read_availability(nodes: &[NodeInfo], k_required: usize) -> f64 {
        let probs: Vec<f64> = nodes
            .iter()
            .map(|n| n.device_profile.effective_online_probability())
            .collect();
        crate::durability::evaluate_poisson_binomial_read_availability(&probs, k_required)
    }

    #[test]
    fn availability_aware_selection_stays_local_when_locals_meet_target() {
        let locals = anchor_locals();
        let mut nodes = locals.clone();
        nodes.extend(witnesses());

        let target = 0.99;
        assert!(
            read_availability(&locals, 2) >= target,
            "fixture premise: anchor locals alone must meet the target"
        );

        let selected =
            select_availability_aware_nodes("bucket/object.bin", &nodes, 2, 3, target, false);
        assert_eq!(selected.len(), 3);
        assert_unique_ids(&selected);
        assert!(
            cloud_ids(&selected).is_empty(),
            "no cloud witness when locals meet target: {:?}",
            cloud_ids(&selected)
        );
        assert_eq!(
            selected_ids(&selected),
            locals.iter().map(|n| n.id.clone()).collect::<HashSet<_>>()
        );
    }

    #[test]
    fn availability_aware_selection_required_witness_uses_cheapest_eligible() {
        let locals = anchor_locals();
        let witnesses = witnesses();
        assert!(
            witnesses[0].device_profile.cloud_cost_per_gb_month
                < witnesses[1].device_profile.cloud_cost_per_gb_month,
            "fixture premise: first witness is the cheaper one"
        );
        let mut nodes = locals;
        nodes.extend(witnesses);

        let selected =
            select_availability_aware_nodes("bucket/object.bin", &nodes, 2, 3, 0.99, true);
        assert_eq!(selected.len(), 3);
        assert_unique_ids(&selected);
        assert_eq!(cloud_ids(&selected), vec!["witness-cheap".to_string()]);
        assert_eq!(
            selected
                .iter()
                .filter(|n| !n.device_profile.storage_role.is_cloud())
                .count(),
            2
        );
    }

    #[test]
    fn availability_aware_selection_swaps_in_witness_to_reach_target() {
        let locals = laptop_locals();
        let target = 0.90;
        assert!(
            read_availability(&locals, 2) < target,
            "fixture premise: laptop locals alone must miss the target"
        );
        let mut nodes = locals;
        nodes.extend(witnesses());

        let selected =
            select_availability_aware_nodes("bucket/object.bin", &nodes, 2, 3, target, false);
        assert_eq!(selected.len(), 3);
        assert_unique_ids(&selected);
        assert_eq!(
            cloud_ids(&selected),
            vec!["witness-cheap".to_string()],
            "the cheapest witness is swapped in to reach the target"
        );
        assert!(
            read_availability(&selected, 2) >= target,
            "selection with witness must meet the target"
        );
    }
}
