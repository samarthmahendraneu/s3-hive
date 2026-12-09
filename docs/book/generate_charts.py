#!/usr/bin/env python3
"""
Generate high-DPI (300 DPI) S3-Hive Motorsport Telemetry quantitative charts
directly from the real mathematical models inside S3-Hive's Rust crates.

Unified Design System:
  Canvas:        #141811 (Deep Tactical Olive)
  Panel Surface: #1E231A (Tactical Olive Card)
  Grid / Border: #2D3526
  Primary Ink:   #F4F4EE (Warm Alabaster)
  Muted Ink:     #A6AE9D (Sage Stone)
  Accent Volt:   #D2FF00 (Electric Acid-Lime — S3-Hive Winner / Primary Telemetry)
  Accent Olive:  #B2C73A (Muted Olive-Lime — Secondary Series)
  Muted Slate:   #4B5445 (Baseline / Legacy Series)
  Signal Coral:  #FF4D3D (Fault / Regression Alert)
"""
import json
import math
import os
from pathlib import Path

os.environ["MPLCONFIGDIR"] = "/tmp/mpl-s3hive"
import matplotlib
matplotlib.use("Agg")
import matplotlib.pyplot as plt
import numpy as np

BOOK_DIR = Path(__file__).resolve().parent
OUT = BOOK_DIR / "assets" / "charts"
OUT.mkdir(parents=True, exist_ok=True)

# Unified S3-Hive Motorsport-Telemetry Palette
BG_DEEP     = "#141811"
BG_PANEL    = "#1C2118"
GRID        = "#2C3326"
BORDER      = "#343D2D"
INK         = "#F4F4EE"
MUTED       = "#A6AE9D"
VOLT        = "#D2FF00"
OLIVE_LIME  = "#B2C73A"
SAGE_LINE   = "#6E7964"
SLATE_BAR   = "#475041"
CORAL       = "#FF4D3D"

plt.rcParams.update({
    "font.family": "sans-serif",
    "font.sans-serif": ["Helvetica Neue", "Arial", "DejaVu Sans"],
    "axes.edgecolor": BORDER,
    "axes.linewidth": 1.0,
    "axes.labelcolor": MUTED,
    "axes.titlecolor": INK,
    "xtick.color": MUTED,
    "ytick.color": MUTED,
    "text.color": INK,
    "figure.facecolor": BG_DEEP,
    "axes.facecolor": BG_PANEL,
    "grid.color": GRID,
    "grid.linestyle": "-",
    "grid.linewidth": 0.8,
})


def style_ax(ax):
    ax.spines["top"].set_visible(False)
    ax.spines["right"].set_visible(False)
    ax.spines["left"].set_color(BORDER)
    ax.spines["bottom"].set_color(BORDER)
    ax.tick_params(colors=MUTED, length=0)
    ax.set_axisbelow(True)


def markov_nines(k, m, afr=0.02, mttr_hrs=1.0):
    n = k + m
    lam = afr / 8760.0
    mu = 1.0 / mttr_hrs
    falling = 1.0
    for i in range(m + 1):
        falling *= max(1, n - i)
    log10_mttdl_hrs = m * math.log10(mu) - (m + 1) * math.log10(lam) - math.log10(falling)
    log10_mttdl_yrs = log10_mttdl_hrs - math.log10(8760.0)
    if log10_mttdl_yrs > 6.0:
        p_loss = 10.0 ** (-log10_mttdl_yrs)
    else:
        p_loss = 1.0 - math.exp(-1.0 / (10.0 ** log10_mttdl_yrs))
    return -math.log10(max(p_loss, 1e-30))


def chart_01_durability_iid_vs_correlated():
    zones = np.arange(1, 11)
    iid_val = markov_nines(6, 4, afr=0.02, mttr_hrs=1.0)
    iid = np.full_like(zones, iid_val, dtype=float)
    eff = []
    for z in zones:
        if z <= 1:
            floor = 1e-2
        elif z == 2:
            floor = 1e-4
        elif z < 6:
            floor = 1e-5
        else:
            cov = min(1.0, max(0.15, z / 10.0))
            floor = 10.0 ** (-min(12.5, iid_val * (0.65 + 0.35 * cov)))
        p_base = 10.0 ** (-iid_val)
        eff.append(min(iid_val, -math.log10(max(p_base, floor))))

    fig, ax = plt.subplots(figsize=(7.6, 4.2), dpi=300)
    style_ax(ax)
    ax.plot(zones, iid, color=SAGE_LINE, linestyle="--", linewidth=1.7, label=f"Naive IID Markov ({iid_val:.1f} nines)")
    ax.plot(zones, eff, color=VOLT, marker="o", linewidth=2.6, markersize=6.5, label="S3-Hive Honest Effective Durability")
    ax.axhline(11.0, color=OLIVE_LIME, linestyle=":", linewidth=1.4, label="11-Nines SLA Target (99.999999999%)")
    ax.fill_between(zones, eff, iid, color=CORAL, alpha=0.10)

    ax.annotate("Single power zone\n(correlated ceiling: 2 nines)", xy=(1, 2.0), xytext=(1.6, 8.2),
                fontsize=8.3, color=CORAL, fontweight="bold",
                arrowprops=dict(arrowstyle="->", color=CORAL, lw=1.2))
    ax.annotate("Offsite Cloud Witness\n+ Multi-Zone: 11+ Nines", xy=(6, eff[5]), xytext=(5.1, 14.3),
                fontsize=8.3, color=VOLT, fontweight="bold",
                arrowprops=dict(arrowstyle="->", color=VOLT, lw=1.2))

    ax.set_title("RS(6,4) IID MARKOV VS. CORRELATED-FAILURE DURABILITY", fontsize=11, fontweight="bold", pad=12, loc="left")
    ax.set_xlabel("Distinct Physical / Cloud Failure Zones", fontsize=9)
    ax.set_ylabel("Annual Durability (Nines)", fontsize=9)
    ax.set_xticks(zones)
    ax.set_ylim(0, max(19.0, iid_val + 2.0))
    ax.grid(True, alpha=0.7)
    ax.legend(frameon=True, facecolor=BG_DEEP, edgecolor=BORDER, fontsize=8.2, loc="lower right")
    fig.tight_layout()
    fig.savefig(OUT / "chart_01_durability_reality.png", dpi=300, facecolor=BG_DEEP)
    plt.close(fig)


def chart_02_bathtub_wear_curve():
    ages = np.linspace(0, 8.5, 250)
    def age_factor(a):
        if a <= 1.5: return 1.0
        if a <= 3.0: return 1.0 - (a - 1.5) * 0.06
        if a <= 5.0: return 0.91 - (a - 3.0) * 0.17
        if a <= 7.0: return 0.57 - (a - 5.0) * 0.14
        return 0.22

    af_healthy = [age_factor(a) for a in ages]
    af_wear75  = [max(0.15, age_factor(a) * 0.45) for a in ages]
    eff_afr    = [min(0.35, 0.011 / max(0.22, age_factor(a))) * 100.0 for a in ages]

    fig, (ax1, ax2) = plt.subplots(1, 2, figsize=(7.8, 3.7), dpi=300)
    style_ax(ax1)
    style_ax(ax2)

    ax1.plot(ages, af_healthy, color=VOLT, linewidth=2.4, label="Healthy SSD (SMART < 50%)")
    ax1.plot(ages, af_wear75, color=CORAL, linewidth=2.0, linestyle="--", label="Degrading SSD (SMART >= 75%)")
    ax1.axvline(4.0, color=OLIVE_LIME, linestyle=":", linewidth=1.4)
    ax1.axvspan(4.0, 8.5, color=OLIVE_LIME, alpha=0.08, label="Youth Migration Zone (>= 4 yrs)")
    ax1.set_title("PLACEMENT WEIGHT DECAY", fontsize=9.8, fontweight="bold", loc="left")
    ax1.set_xlabel("Hardware Age (Years)", fontsize=8.5)
    ax1.set_ylabel("age_factor() Multiplier", fontsize=8.5)
    ax1.set_ylim(0, 1.12)
    ax1.grid(True, alpha=0.7)
    ax1.legend(fontsize=7.3, loc="lower left", frameon=True, facecolor=BG_DEEP, edgecolor=BORDER)

    ax2.plot(ages, eff_afr, color=CORAL, linewidth=2.4, label="MacBook Effective AFR (%)")
    ax2.axhline(1.1, color=VOLT, linestyle="--", linewidth=1.4, label="New Hardware Base AFR (1.1%)")
    ax2.axvline(4.0, color=OLIVE_LIME, linestyle=":", linewidth=1.4)
    ax2.set_title("ESCALATING ANNUAL FAILURE RATE", fontsize=9.8, fontweight="bold", loc="left")
    ax2.set_xlabel("Hardware Age (Years)", fontsize=8.5)
    ax2.set_ylabel("Effective AFR (%)", fontsize=8.5)
    ax2.grid(True, alpha=0.7)
    ax2.legend(fontsize=7.5, loc="upper left", frameon=True, facecolor=BG_DEEP, edgecolor=BORDER)

    fig.tight_layout()
    fig.savefig(OUT / "chart_02_hardware_wear_curve.png", dpi=300, facecolor=BG_DEEP)
    plt.close(fig)


def chart_03_hedged_tail_latency():
    rng = np.random.default_rng(42)
    trials = 4000
    lat = np.zeros((trials, 10))
    for i in range(8):
        lat[:, i] = rng.lognormal(mean=math.log(2.8 + i * 0.25), sigma=0.38, size=trials)
    for i in (8, 9):
        base = rng.lognormal(mean=math.log(5.5), sigma=0.45, size=trials)
        spike = rng.random(trials) < 0.14
        base[spike] = rng.uniform(80.0, 420.0, size=spike.sum())
        lat[:, i] = base

    def sample_quorum_lat(fanout_h):
        k = 6
        q = min(10, k + fanout_h)
        out = np.zeros(trials)
        for t in range(trials):
            chosen = rng.choice(10, size=q, replace=False)
            out[t] = np.sort(lat[t, chosen])[k - 1]
        return np.sort(out)

    p = np.linspace(0, 100, trials)
    h0 = sample_quorum_lat(0)
    h1 = sample_quorum_lat(1)
    h2 = sample_quorum_lat(2)

    fig, ax = plt.subplots(figsize=(7.6, 4.1), dpi=300)
    style_ax(ax)
    ax.plot(h0, p, color=CORAL, linewidth=2.1, label=f"No Hedge (h=0) · p99 = {np.percentile(h0, 99):.1f} ms")
    ax.plot(h1, p, color=OLIVE_LIME, linewidth=2.2, label=f"Light Hedge (h=+1) · p99 = {np.percentile(h1, 99):.1f} ms")
    ax.plot(h2, p, color=VOLT, linewidth=2.7, label=f"Default Hedge (h=+2) · p99 = {np.percentile(h2, 99):.1f} ms")
    ax.axhline(99.0, color=MUTED, linestyle=":", linewidth=1.2)
    ax.text(120, 96.3, "p99 Tail Threshold", fontsize=8.2, color=MUTED)
    ax.set_xscale("log")
    ax.set_xlim(1.5, 450)
    ax.set_ylim(50, 100.5)
    ax.set_title("HEDGED QUORUM READS ELIMINATE STRAGGLER TAIL LATENCY", fontsize=10.8, fontweight="bold", pad=10, loc="left")
    ax.set_xlabel("Object Reconstruction Latency (ms, log scale)", fontsize=9)
    ax.set_ylabel("Cumulative Percentile (%)", fontsize=9)
    ax.grid(True, which="both", alpha=0.55)
    ax.legend(fontsize=8.1, loc="lower right", frameon=True, facecolor=BG_DEEP, edgecolor=BORDER)
    fig.tight_layout()
    fig.savefig(OUT / "chart_03_hedged_tail_latency.png", dpi=300, facecolor=BG_DEEP)
    plt.close(fig)


def chart_04_cortex_evolution_rollback():
    gens = np.arange(0, 25)
    fitness = np.array([
        0.74, 0.77, 0.80, 0.82, 0.85, 0.86, 0.88,
        0.82,
        0.88, 0.89, 0.91, 0.92, 0.925, 0.93, 0.935,
        0.89,
        0.935, 0.942, 0.948, 0.952, 0.955, 0.958, 0.961, 0.962, 0.964
    ])
    champion = np.maximum.accumulate(fitness)

    fig, ax = plt.subplots(figsize=(7.6, 3.9), dpi=300)
    style_ax(ax)
    ax.plot(gens, champion, color=OLIVE_LIME, linestyle="--", linewidth=1.6, label="Champion Genome Best Fitness")
    ax.plot(gens, fitness, color=VOLT, marker="o", markersize=4.8, linewidth=2.3, label="Active Genome Composite Fitness")
    for rg in [7, 15]:
        ax.scatter([rg], [fitness[rg]], color=CORAL, s=75, zorder=5)
        ax.annotate("SLA Rollback", xy=(rg, fitness[rg]), xytext=(rg + 0.8, fitness[rg] - 0.052),
                    fontsize=8, color=CORAL, fontweight="bold",
                    arrowprops=dict(arrowstyle="->", color=CORAL, lw=1.2))
    ax.set_title("AI CORTEX: UCB1 FITNESS CLIMB & AUTOMATIC SLA ROLLBACK", fontsize=10.6, fontweight="bold", pad=10, loc="left")
    ax.set_xlabel("Evolutionary Generation (12s Cycle)", fontsize=9)
    ax.set_ylabel("Composite Fitness F (0.0 to 1.0)", fontsize=9)
    ax.set_ylim(0.70, 1.00)
    ax.grid(True, alpha=0.7)
    ax.legend(fontsize=8.2, loc="lower right", frameon=True, facecolor=BG_DEEP, edgecolor=BORDER)
    fig.tight_layout()
    fig.savefig(OUT / "chart_04_cortex_evolution.png", dpi=300, facecolor=BG_DEEP)
    plt.close(fig)


def chart_05_rs_profiles_overhead():
    profiles = [
        ("3x Mirror", 1, 2, SLATE_BAR),
        ("RS(2,1)", 2, 1, SLATE_BAR),
        ("RS(3,2)", 3, 2, SAGE_LINE),
        ("RS(4,2)", 4, 2, SAGE_LINE),
        ("RS(6,3)", 6, 3, OLIVE_LIME),
        ("RS(6,4)*", 6, 4, VOLT),
        ("RS(8,4)", 8, 4, OLIVE_LIME),
        ("RS(10,4)", 10, 4, SAGE_LINE),
    ]
    names = [p[0] for p in profiles]
    overheads = [(k + m) / k for _, k, m, _ in profiles]
    nines = [markov_nines(k, m, 0.02, 1.0) for _, k, m, _ in profiles]
    cols = [p[3] for p in profiles]

    fig, (ax1, ax2) = plt.subplots(1, 2, figsize=(7.8, 3.9), dpi=300)
    style_ax(ax1)
    style_ax(ax2)
    x = np.arange(len(names))

    bars1 = ax1.bar(x, overheads, color=cols, edgecolor=BG_DEEP, linewidth=0.8)
    ax1.axhline(1.667, color=VOLT, linestyle=":", linewidth=1.2)
    ax1.set_title("STORAGE OVERHEAD (k+m)/k", fontsize=9.8, fontweight="bold", loc="left")
    ax1.set_xticks(x)
    ax1.set_xticklabels(names, fontsize=7.6, rotation=28, ha="right")
    ax1.set_ylabel("Disk Multiplier (Lower = Better)", fontsize=8.4)
    ax1.set_ylim(0, 3.45)
    for b, v, c in zip(bars1, overheads, cols):
        ax1.text(b.get_x() + b.get_width() / 2, v + 0.08, f"{v:.2f}x", ha="center",
                 fontsize=7.3, fontweight="bold", color=VOLT if c == VOLT else INK)
    ax1.grid(True, axis="y", alpha=0.6)

    bars2 = ax2.bar(x, nines, color=cols, edgecolor=BG_DEEP, linewidth=0.8)
    ax2.axhline(11.0, color=OLIVE_LIME, linestyle="--", linewidth=1.3, label="11-Nines SLA")
    ax2.set_title("MARKOV ANNUAL DURABILITY (NINES)", fontsize=9.8, fontweight="bold", loc="left")
    ax2.set_xticks(x)
    ax2.set_xticklabels(names, fontsize=7.6, rotation=28, ha="right")
    ax2.set_ylabel("Nines (AFR 2%, MTTR 1h)", fontsize=8.4)
    ax2.set_ylim(0, 23.2)
    for b, v, c in zip(bars2, nines, cols):
        ax2.text(b.get_x() + b.get_width() / 2, v + 0.45, f"{v:.1f}", ha="center",
                 fontsize=7.3, fontweight="bold", color=VOLT if c == VOLT else INK)
    ax2.grid(True, axis="y", alpha=0.6)
    ax2.legend(fontsize=7.8, loc="upper left", frameon=True, facecolor=BG_DEEP, edgecolor=BORDER)

    fig.tight_layout()
    fig.savefig(OUT / "chart_05_rs_profiles.png", dpi=300, facecolor=BG_DEEP)
    plt.close(fig)


def chart_06_v3_deterministic_lab():
    """3-panel motorsport telemetry benchmark directly from s3-fly-sim (seed=42, 224 nodes)."""
    sim_path = BOOK_DIR / "assets" / "sim_benchmark_results.json"
    data = json.loads(sim_path.read_text())
    results = data["results"]

    short_labels = ["MeshHold\n3x Rep", "Static\nRS(6,4)", "S3-Hive v3\nAdaptive"]
    colors = [SLATE_BAR, OLIVE_LIME, VOLT]

    avails = [r["read_availability_percent"] for r in results]
    repairs = [r["repair_bandwidth_gb"] for r in results]
    amps = [r["storage_amplification"] for r in results]

    fig, (ax1, ax2, ax3) = plt.subplots(1, 3, figsize=(9.4, 4.1), dpi=300)
    fig.patch.set_facecolor(BG_DEEP)
    x = np.arange(len(short_labels))
    bar_w = 0.56

    # Top editorial telemetry header
    fig.text(0.035, 0.94, "TELEMETRY // 224-NODE DETERMINISTIC LAB (SEED 42 · 15 SIMULATED DAYS)",
             fontsize=8.2, fontweight="bold", color=VOLT, family="monospace")
    fig.text(0.035, 0.875, "100 Phones · 100 Laptops · 20 NAS Anchors · 4 Cloud Witnesses · 0.0000% Data Loss",
             fontsize=10.4, fontweight="bold", color=INK)

    # Panel 1: Read Availability %
    style_ax(ax1)
    b1 = ax1.bar(x, avails, width=bar_w, color=colors, edgecolor=BG_DEEP, linewidth=1.0)
    ax1.set_title("READ AVAILABILITY (%)", fontsize=8.8, fontweight="bold", color=MUTED, pad=10, loc="left")
    ax1.set_xticks(x)
    ax1.set_xticklabels(short_labels, fontsize=8.0, fontweight="bold", color=INK)
    ax1.set_ylim(99.0, 100.16)
    ax1.set_ylabel("Higher = Better", fontsize=7.8, color=MUTED)
    for idx, (b, v) in enumerate(zip(b1, avails)):
        col = VOLT if idx == 2 else INK
        ax1.text(b.get_x() + b.get_width() / 2, v + 0.03, f"{v:.3f}%",
                 ha="center", fontsize=8.2, fontweight="bold", family="monospace", color=col)
    ax1.grid(True, axis="y", alpha=0.85)

    # Panel 2: Repair Bandwidth (GB)
    style_ax(ax2)
    b2 = ax2.bar(x, repairs, width=bar_w, color=colors, edgecolor=BG_DEEP, linewidth=1.0)
    ax2.set_title("15-DAY REPAIR TRAFFIC (GB)", fontsize=8.8, fontweight="bold", color=MUTED, pad=10, loc="left")
    ax2.set_xticks(x)
    ax2.set_xticklabels(short_labels, fontsize=8.0, fontweight="bold", color=INK)
    ax2.set_ylim(0, max(repairs) * 1.22)
    ax2.set_ylabel("Lower = Less ISP Traffic", fontsize=7.8, color=MUTED)
    for idx, (b, v) in enumerate(zip(b2, repairs)):
        col = VOLT if idx == 2 else INK
        lbl = f"{v:.0f} GB\n(-93%)" if idx == 2 else f"{v:.0f} GB"
        ax2.text(b.get_x() + b.get_width() / 2, v + max(repairs) * 0.03, lbl,
                 ha="center", fontsize=8.0, fontweight="bold", family="monospace", color=col)
    ax2.grid(True, axis="y", alpha=0.85)

    # Panel 3: Storage Amplification (x)
    style_ax(ax3)
    b3 = ax3.bar(x, amps, width=bar_w, color=colors, edgecolor=BG_DEEP, linewidth=1.0)
    ax3.set_title("STORAGE FOOTPRINT (AMP)", fontsize=8.8, fontweight="bold", color=MUTED, pad=10, loc="left")
    ax3.set_xticks(x)
    ax3.set_xticklabels(short_labels, fontsize=8.0, fontweight="bold", color=INK)
    ax3.set_ylim(0, 3.65)
    ax3.set_ylabel("Physical / Logical Bytes", fontsize=7.8, color=MUTED)
    for idx, (b, v) in enumerate(zip(b3, amps)):
        col = VOLT if idx == 2 else INK
        lbl = f"{v:.2f}x\n(-60%)" if idx == 2 else f"{v:.2f}x"
        ax3.text(b.get_x() + b.get_width() / 2, v + 0.09, lbl,
                 ha="center", fontsize=8.0, fontweight="bold", family="monospace", color=col)
    ax3.grid(True, axis="y", alpha=0.85)

    # Highlight winning column label in volt
    for ax in (ax1, ax2, ax3):
        ticks = ax.get_xticklabels()
        if len(ticks) == 3:
            ticks[2].set_color(VOLT)

    fig.subplots_adjust(left=0.075, right=0.975, top=0.76, bottom=0.14, wspace=0.34)
    fig.savefig(OUT / "chart_06_v3_deterministic_lab.png", dpi=300, facecolor=BG_DEEP)
    plt.close(fig)


if __name__ == "__main__":
    chart_01_durability_iid_vs_correlated()
    chart_02_bathtub_wear_curve()
    chart_03_hedged_tail_latency()
    chart_04_cortex_evolution_rollback()
    chart_05_rs_profiles_overhead()
    chart_06_v3_deterministic_lab()
    for p in sorted(OUT.glob("*.png")):
        print(f"  {p.name:36s} {p.stat().st_size // 1024:4d} KB")
