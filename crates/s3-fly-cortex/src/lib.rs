pub mod optimizer;
pub use optimizer::{
    solve_constrained_optimization, ConstrainedDecision, OptimizationTargets,
};

use chrono::{DateTime, Utc};
use parking_lot::RwLock;
use s3_fly_core::durability::{compute_durability_report, recommend_profile};
use s3_fly_core::{ErasureProfile, NodeInfo};
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};

/// Mutable "DNA" (live operational hyperparameters) evolved autonomously by the AI Cortex.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OrganismGenome {
    /// Extra speculative peers queried in parallel during hedged quorum reads (`0..=4`).
    pub hedged_read_fanout: usize,
    /// L1 hot-object cache memory budget in MiB (`16..=256`).
    pub hot_cache_mb: usize,
    /// Access count threshold before Viral Mitosis clones an object to extra edge peers.
    pub mitosis_access_threshold: u64,
    /// Background Macrophage bit-rot scrubbing cadence in seconds.
    pub scrub_interval_secs: u64,
    /// Adaptive T-cell rate limit per client (requests/sec).
    pub rate_limit_rps: u32,
    /// Recommended Reed-Solomon profile for new objects/buckets to sustain >= 11 nines.
    pub recommended_profile: ErasureProfile,
}

impl Default for OrganismGenome {
    fn default() -> Self {
        Self {
            hedged_read_fanout: 2,
            hot_cache_mb: 64,
            mitosis_access_threshold: 5,
            scrub_interval_secs: 15,
            rate_limit_rps: 500,
            recommended_profile: ErasureProfile::eleven_nines(),
        }
    }
}

/// Real-time telemetry snapshot observed by the AI Cortex at each evolution cycle.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct OrganismMetrics {
    pub p50_latency_ms: f64,
    pub p99_latency_ms: f64,
    pub cache_hit_rate: f64,
    pub durability_nines: f64,
    pub availability_nines: f64,
    pub alive_nodes: usize,
    pub total_nodes: usize,
    pub degraded_shards: usize,
    pub bit_rot_events: u64,
    pub total_requests: u64,
}

/// Mutation operators available as arms in the UCB1 contextual multi-armed bandit.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum MutationArm {
    IncreaseHedgeFanout,
    DecreaseHedgeFanout,
    ExpandHotCache,
    TightenMitosis,
    AccelerateScrubbing,
    OptimizeErasureProfile,
}

impl MutationArm {
    pub const ALL: [MutationArm; 6] = [
        MutationArm::IncreaseHedgeFanout,
        MutationArm::DecreaseHedgeFanout,
        MutationArm::ExpandHotCache,
        MutationArm::TightenMitosis,
        MutationArm::AccelerateScrubbing,
        MutationArm::OptimizeErasureProfile,
    ];

    pub fn name(&self) -> &'static str {
        match self {
            Self::IncreaseHedgeFanout => "increase_hedge_fanout",
            Self::DecreaseHedgeFanout => "decrease_hedge_fanout",
            Self::ExpandHotCache => "expand_hot_cache",
            Self::TightenMitosis => "tighten_viral_mitosis",
            Self::AccelerateScrubbing => "accelerate_macrophage_scrub",
            Self::OptimizeErasureProfile => "optimize_erasure_profile",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ArmStats {
    pub arm: MutationArm,
    pub pulls: u64,
    pub mean_reward: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CortexDecision {
    pub generation: u64,
    pub timestamp: DateTime<Utc>,
    pub arm: MutationArm,
    pub fitness_before: f64,
    pub fitness_after: f64,
    pub rolled_back: bool,
    pub rationale: String,
    pub genome: OrganismGenome,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CortexStatus {
    pub generation: u64,
    pub current_fitness: f64,
    pub best_fitness: f64,
    pub rollbacks: u64,
    pub active_genome: OrganismGenome,
    pub champion_genome: OrganismGenome,
    pub bandit_arms: Vec<ArmStats>,
    pub history: Vec<CortexDecision>,
    pub llm_advisor_configured: bool,
    pub optimization_targets: OptimizationTargets,
    pub last_constrained_decision: Option<ConstrainedDecision>,
}

struct CortexInner {
    generation: u64,
    active_genome: OrganismGenome,
    champion_genome: OrganismGenome,
    last_fitness: f64,
    best_fitness: f64,
    last_arm: Option<MutationArm>,
    rollbacks: u64,
    arms: [ArmStats; 6],
    history: VecDeque<CortexDecision>,
    llm_advisor_configured: bool,
    targets: OptimizationTargets,
    last_constrained_decision: Option<ConstrainedDecision>,
}

/// Autonomous Evolutionary + UCB1 Multi-Armed Bandit Optimizer ("Neuro-Endocrine Cortex").
/// Runs continuously in a feedback loop:
/// 1. Observes live durability, availability, tail latency (p99), cache hit rate, and bit-rot.
/// 2. Evaluates composite fitness score of the active mutation; rolls back if fitness regressed.
/// 3. Updates UCB1 bandit reward estimates.
/// 4. Selects the highest-potential mutation given live telemetry + UCB1 exploration bonus.
pub struct AiCortex {
    inner: RwLock<CortexInner>,
    erasure_profile_locked: AtomicBool,
}

impl Default for AiCortex {
    fn default() -> Self {
        Self::new(OrganismGenome::default())
    }
}

impl AiCortex {
    pub fn new(initial: OrganismGenome) -> Self {
        let arms = MutationArm::ALL.map(|arm| ArmStats {
            arm,
            pulls: 0,
            mean_reward: 0.5,
        });
        let llm_advisor_configured = std::env::var("S3_FLY_AI_ENDPOINT").is_ok();
        Self {
            inner: RwLock::new(CortexInner {
                generation: 0,
                active_genome: initial.clone(),
                champion_genome: initial,
                last_fitness: 0.75,
                best_fitness: 0.75,
                last_arm: None,
                rollbacks: 0,
                arms,
                history: VecDeque::with_capacity(48),
                llm_advisor_configured,
                targets: OptimizationTargets::default(),
                last_constrained_decision: None,
            }),
            erasure_profile_locked: AtomicBool::new(false),
        }
    }

    pub fn targets(&self) -> OptimizationTargets {
        self.inner.read().targets.clone()
    }

    pub fn set_targets(&self, targets: OptimizationTargets) {
        self.inner.write().targets = targets;
    }

    /// Override the active hedged-read speculative fanout (`0..=4`).
    pub fn set_hedged_read_fanout(&self, fanout: usize) {
        self.inner.write().active_genome.hedged_read_fanout = fanout.min(4);
    }

    /// Run the deterministic-constraint multi-objective solver over the live fleet and apply its
    /// verified safe outputs (hedged fanout & recommended erasure profile) to the active genome.
    pub fn optimize_for_fleet(
        &self,
        nodes: &[NodeInfo],
        observed_p99_ms: f64,
    ) -> ConstrainedDecision {
        let targets = self.inner.read().targets.clone();
        let decision = solve_constrained_optimization(nodes, &targets, observed_p99_ms);
        let mut guard = self.inner.write();
        if decision.all_constraints_satisfied {
            if !self.erasure_profile_locked.load(Ordering::Relaxed) {
                guard.active_genome.recommended_profile = decision.strategy.to_erasure_profile();
            }
            guard.active_genome.hedged_read_fanout = decision.hedged_read_fanout.min(4);
        }
        guard.last_constrained_decision = Some(decision.clone());
        decision
    }

    pub fn last_constrained_decision(&self) -> Option<ConstrainedDecision> {
        self.inner.read().last_constrained_decision.clone()
    }

    pub fn genome(&self) -> OrganismGenome {
        self.inner.read().active_genome.clone()
    }

    pub fn set_recommended_profile(&self, profile: ErasureProfile) {
        self.erasure_profile_locked.store(true, Ordering::Relaxed);
        let mut guard = self.inner.write();
        guard.active_genome.recommended_profile = profile;
        guard.champion_genome.recommended_profile = profile;
    }

    /// Composite multi-objective fitness score in `[0.0, 1.0]`:
    /// - 35% Durability margin (hitting >= 11 nines)
    /// - 20% Availability margin (hitting >= 4 nines)
    /// - 25% Ultra-low p99 latency (`exp(-p99_ms / 40.0)`)
    /// - 10% L1 cache hit rate
    /// - 10% Swarm health (zero degraded shards & efficient storage overhead)
    pub fn evaluate_fitness(metrics: &OrganismMetrics, genome: &OrganismGenome) -> f64 {
        let durability_score = (metrics.durability_nines / 11.0).clamp(0.0, 1.15).min(1.0);
        let avail_score = (metrics.availability_nines / 4.0).clamp(0.0, 1.15).min(1.0);
        let latency_score = (-metrics.p99_latency_ms.max(0.0) / 40.0).exp().clamp(0.0, 1.0);
        let cache_score = metrics.cache_hit_rate.clamp(0.0, 1.0);
        let health_penalty = (metrics.degraded_shards as f64 * 0.08).min(0.6);
        let hedge_cost = (genome.hedged_read_fanout as f64 * 0.015).min(0.08);
        let health_score = (1.0 - health_penalty - hedge_cost).clamp(0.0, 1.0);

        (0.35 * durability_score
            + 0.20 * avail_score
            + 0.25 * latency_score
            + 0.10 * cache_score
            + 0.10 * health_score)
            .clamp(0.0, 1.0)
    }

    /// Execute one Observe -> Evaluate -> (Commit or Rollback) -> Mutate evolutionary cycle.
    pub fn evolve_step(&self, metrics: &OrganismMetrics) -> CortexDecision {
        let mut guard = self.inner.write();
        let current_fitness = Self::evaluate_fitness(metrics, &guard.active_genome);
        let prev_fitness = guard.last_fitness;
        let mut rolled_back = false;

        // 1. Evaluate previous generation's mutation and update bandit reward
        if let Some(prev_arm) = guard.last_arm {
            let delta = current_fitness - prev_fitness;
            let reward = (0.5 + delta * 4.0).clamp(0.0, 1.0);
            if let Some(arm_stat) = guard.arms.iter_mut().find(|a| a.arm == prev_arm) {
                arm_stat.pulls += 1;
                let n = arm_stat.pulls as f64;
                arm_stat.mean_reward += (reward - arm_stat.mean_reward) / n;
            }

            if current_fitness + 0.015 < guard.best_fitness {
                // Fitness regressed — roll back to champion DNA!
                guard.active_genome = guard.champion_genome.clone();
                guard.rollbacks += 1;
                rolled_back = true;
            } else if current_fitness >= guard.best_fitness {
                guard.best_fitness = current_fitness;
                guard.champion_genome = guard.active_genome.clone();
            }
        } else {
            guard.best_fitness = current_fitness;
        }

        // 2. Contextual UCB1 arm selection weighted by live operational pressure
        let total_pulls: u64 = guard.arms.iter().map(|a| a.pulls).sum::<u64>().max(1);
        let mut best_arm = MutationArm::OptimizeErasureProfile;
        let mut best_ucb = f64::NEG_INFINITY;

        for arm_stat in &guard.arms {
            if self.erasure_profile_locked.load(Ordering::Relaxed)
                && arm_stat.arm == MutationArm::OptimizeErasureProfile
            {
                continue;
            }
            let exploration = if arm_stat.pulls == 0 {
                1.2
            } else {
                0.35 * ((total_pulls as f64).ln() / arm_stat.pulls as f64).sqrt()
            };
            let contextual_bias = Self::contextual_priority(arm_stat.arm, metrics, &guard.active_genome);
            let score = arm_stat.mean_reward + exploration + contextual_bias;
            if score > best_ucb {
                best_ucb = score;
                best_arm = arm_stat.arm;
            }
        }

        // 3. Apply candidate mutation to active genome
        let locked_profile = if self.erasure_profile_locked.load(Ordering::Relaxed) {
            Some(guard.active_genome.recommended_profile)
        } else {
            None
        };
        let rationale = Self::apply_mutation(best_arm, metrics, &mut guard.active_genome);
        if let Some(fixed) = locked_profile {
            guard.active_genome.recommended_profile = fixed;
        }
        guard.generation += 1;
        guard.last_arm = Some(best_arm);
        guard.last_fitness = current_fitness;

        let decision = CortexDecision {
            generation: guard.generation,
            timestamp: Utc::now(),
            arm: best_arm,
            fitness_before: prev_fitness,
            fitness_after: current_fitness,
            rolled_back,
            rationale: if rolled_back {
                format!("Rolled back regressing gene; next trial: {rationale}")
            } else {
                rationale
            },
            genome: guard.active_genome.clone(),
        };

        if guard.history.len() >= 48 {
            guard.history.pop_front();
        }
        guard.history.push_back(decision.clone());
        decision
    }

    fn contextual_priority(
        arm: MutationArm,
        m: &OrganismMetrics,
        g: &OrganismGenome,
    ) -> f64 {
        match arm {
            MutationArm::IncreaseHedgeFanout => {
                if m.p99_latency_ms > 18.0 && g.hedged_read_fanout < 4 {
                    0.85
                } else {
                    -0.1
                }
            }
            MutationArm::DecreaseHedgeFanout => {
                if m.p99_latency_ms < 4.0 && g.hedged_read_fanout > 1 {
                    0.45
                } else {
                    -0.25
                }
            }
            MutationArm::ExpandHotCache => {
                if m.cache_hit_rate < 0.70 && g.hot_cache_mb < 256 {
                    0.75
                } else {
                    0.0
                }
            }
            MutationArm::TightenMitosis => {
                if m.total_requests > 20 && m.cache_hit_rate < 0.85 && g.mitosis_access_threshold > 3 {
                    0.55
                } else {
                    0.0
                }
            }
            MutationArm::AccelerateScrubbing => {
                if (m.degraded_shards > 0 || m.bit_rot_events > 0 || m.durability_nines < 11.5)
                    && g.scrub_interval_secs > 5
                {
                    0.95
                } else {
                    0.0
                }
            }
            MutationArm::OptimizeErasureProfile => {
                let ideal = recommend_profile(m.alive_nodes.max(4), 11.0, 4.0, 0.02, 1.0, 0.99);
                if ideal != g.recommended_profile {
                    0.9
                } else {
                    0.15
                }
            }
        }
    }

    fn apply_mutation(
        arm: MutationArm,
        m: &OrganismMetrics,
        g: &mut OrganismGenome,
    ) -> String {
        match arm {
            MutationArm::IncreaseHedgeFanout => {
                let before = g.hedged_read_fanout;
                g.hedged_read_fanout = (g.hedged_read_fanout + 1).min(4);
                format!(
                    "Boosted hedged quorum fanout {before} -> {} to crush p99 tail latency ({:.1}ms)",
                    g.hedged_read_fanout, m.p99_latency_ms
                )
            }
            MutationArm::DecreaseHedgeFanout => {
                let before = g.hedged_read_fanout;
                g.hedged_read_fanout = g.hedged_read_fanout.saturating_sub(1).max(1);
                format!(
                    "Trimmed hedged fanout {before} -> {} (p99={:.1}ms already healthy) to save peer bandwidth",
                    g.hedged_read_fanout, m.p99_latency_ms
                )
            }
            MutationArm::ExpandHotCache => {
                let before = g.hot_cache_mb;
                g.hot_cache_mb = (g.hot_cache_mb + 32).min(256);
                format!(
                    "Expanded L1 hot cache {before}MiB -> {}MiB (hit_rate={:.1}%)",
                    g.hot_cache_mb,
                    m.cache_hit_rate * 100.0
                )
            }
            MutationArm::TightenMitosis => {
                let before = g.mitosis_access_threshold;
                g.mitosis_access_threshold = g.mitosis_access_threshold.saturating_sub(1).max(3);
                format!(
                    "Lowered viral mitosis threshold {before} -> {} reads for faster hot-key edge cloning",
                    g.mitosis_access_threshold
                )
            }
            MutationArm::AccelerateScrubbing => {
                let before = g.scrub_interval_secs;
                g.scrub_interval_secs = g.scrub_interval_secs.saturating_sub(3).max(5);
                format!(
                    "Accelerated Macrophage bit-rot scrub cadence {before}s -> {}s to shrink MTTR & harden 11-9s",
                    g.scrub_interval_secs
                )
            }
            MutationArm::OptimizeErasureProfile => {
                let mttr = (g.scrub_interval_secs as f64 / 15.0).clamp(0.25, 4.0);
                let rec = recommend_profile(m.alive_nodes.max(4), 11.0, 4.0, 0.02, mttr, 0.99);
                let report = compute_durability_report(rec, 0.02, mttr, 0.99);
                g.recommended_profile = rec;
                format!(
                    "Evolved RS profile to {} across {} alive hosts ({:.2} nines durability, {:.2} nines avail)",
                    rec.label(),
                    m.alive_nodes,
                    report.durability_nines,
                    report.availability_nines
                )
            }
        }
    }

    pub fn status(&self) -> CortexStatus {
        let guard = self.inner.read();
        CortexStatus {
            generation: guard.generation,
            current_fitness: guard.last_fitness,
            best_fitness: guard.best_fitness,
            rollbacks: guard.rollbacks,
            active_genome: guard.active_genome.clone(),
            champion_genome: guard.champion_genome.clone(),
            bandit_arms: guard.arms.to_vec(),
            history: guard.history.iter().cloned().collect(),
            llm_advisor_configured: guard.llm_advisor_configured,
            optimization_targets: guard.targets.clone(),
            last_constrained_decision: guard.last_constrained_decision.clone(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cortex_evolves_and_rolls_back_on_regression() {
        let cortex = AiCortex::default();
        let healthy = OrganismMetrics {
            p50_latency_ms: 1.5,
            p99_latency_ms: 25.0,
            cache_hit_rate: 0.5,
            durability_nines: 14.5,
            availability_nines: 6.5,
            alive_nodes: 10,
            total_nodes: 10,
            degraded_shards: 0,
            bit_rot_events: 0,
            total_requests: 100,
        };
        let d1 = cortex.evolve_step(&healthy);
        assert_eq!(d1.generation, 1);
        assert!(!d1.rolled_back);

        // Simulate severe regression after mutation
        let regressed = OrganismMetrics {
            p99_latency_ms: 250.0,
            degraded_shards: 4,
            durability_nines: 9.0,
            ..healthy
        };
        let d2 = cortex.evolve_step(&regressed);
        assert_eq!(d2.generation, 2);
        assert!(d2.rolled_back);
        assert_eq!(cortex.status().rollbacks, 1);

        // User-pinned RS profile must stay locked across evolve steps & optimizer runs
        let pinned = ErasureProfile {
            data_shards: 3,
            parity_shards: 2,
        };
        cortex.set_recommended_profile(pinned);
        for _ in 0..8 {
            cortex.evolve_step(&healthy);
        }
        assert_eq!(cortex.genome().recommended_profile, pinned);
    }
}
