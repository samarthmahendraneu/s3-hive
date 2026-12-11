use gpui::{canvas, point, prelude::*, px, rgba, Bounds, IntoElement, PathBuilder, Pixels, Point, Window};
use s3_fly_core::{NodeInfo, NodeState};
use std::f32::consts::{PI, TAU};

/// Lightweight snapshot of a host cell passed into the 60fps Metal 3D canvas painter.
#[derive(Clone)]
pub struct HiveCellSnapshot {
    pub id: String,
    pub state: NodeState,
    pub shard_count: usize,
    pub pheromone: f32,
    pub trust: f32,
    pub is_queen: bool,
}

impl HiveCellSnapshot {
    pub fn from_nodes(nodes: &[NodeInfo], queen_id: &str) -> Vec<Self> {
        let mut out = Vec::with_capacity(nodes.len());
        if let Some(q) = nodes.iter().find(|n| n.id == queen_id) {
            out.push(Self {
                id: q.id.clone(),
                state: q.state,
                shard_count: q.shard_count,
                pheromone: q.pheromone_score as f32,
                trust: q.trust_score as f32,
                is_queen: true,
            });
        }
        for n in nodes {
            if n.id == queen_id {
                continue;
            }
            out.push(Self {
                id: n.id.clone(),
                state: n.state,
                shard_count: n.shard_count,
                pheromone: n.pheromone_score as f32,
                trust: n.trust_score as f32,
                is_queen: false,
            });
        }
        out
    }
}

const HEX_SPIRAL: [(i32, i32); 37] = [
    (0, 0),
    (1, 0), (0, 1), (-1, 1), (-1, 0), (0, -1), (1, -1),
    (2, 0), (1, 1), (0, 2), (-1, 2), (-2, 2), (-2, 1),
    (-2, 0), (-1, -1), (0, -2), (1, -2), (2, -2), (2, -1),
    (3, 0), (2, 1), (1, 2), (0, 3), (-1, 3), (-2, 3),
    (-3, 3), (-3, 2), (-3, 1), (-3, 0), (-2, -1), (-1, -2),
    (0, -3), (1, -3), (2, -3), (3, -3), (3, -2), (3, -1),
];

#[derive(Clone, Copy, PartialEq, Eq)]
enum BeeRole {
    Forager, // Warm honey-gold shard carrier
    Healer,  // Cyan Macrophage repair bee
    Guard,   // Violet Immune defense bee
}

/// Isometric vertical foreshortening factor giving true 3D tabletop/stage perspective.
const ISO_Y: f32 = 0.56;

/// Render the 60fps Apple Metal **3D Perspective Aurora Stage + Extruded 3D Honeycomb Prisms +
/// Depth-Sorted 3D Bees with Ground Shadows** (inspired by Apple Arcade & JetBrains Toolbox).
pub fn render_hive_canvas(
    cells: Vec<HiveCellSnapshot>,
    time_secs: f32,
    burst_intensity: f32,
    compact: bool,
) -> impl IntoElement {
    canvas(
        move |bounds, _window, _cx| bounds,
        move |bounds, _, window, _cx| {
            paint_3d_hive_stage(bounds, window, &cells, time_secs, burst_intensity, compact);
        },
    )
    .size_full()
}

fn paint_3d_hive_stage(
    bounds: Bounds<Pixels>,
    window: &mut Window,
    cells: &[HiveCellSnapshot],
    t: f32,
    burst: f32,
    compact: bool,
) {
    let x0 = f32::from(bounds.origin.x);
    let y0 = f32::from(bounds.origin.y);
    let w = f32::from(bounds.size.width);
    let h = f32::from(bounds.size.height);
    if w < 24.0 || h < 24.0 {
        return;
    }

    let center_x = x0 + w * 0.5;
    let horizon_y = y0 + h * (if compact { 0.30 } else { 0.34 });
    let stage_center_y = y0 + h * (if compact { 0.58 } else { 0.60 });

    // =========================================================================
    // 1. Apple Arcade–style Atmospheric Aurora Horizon Sky (feathered soft blooms)
    // =========================================================================
    let drift = (t * 0.45).sin() * 24.0;
    let glow_boost = 1.0 + burst * 0.45;
    // Deep violet left nebula
    paint_soft_bloom(
        window,
        x0 + w * 0.24 + drift,
        y0 + h * 0.20,
        w * 0.46,
        h * 0.60,
        0x6d28d9,
        (46.0 * glow_boost).min(95.0) as u32,
    );
    // Warm magenta center horizon bloom
    paint_soft_bloom(
        window,
        center_x - drift * 0.5,
        horizon_y,
        w * 0.40,
        h * 0.44,
        0xc026d3,
        (34.0 * glow_boost).min(80.0) as u32,
    );
    // Warm honey-amber sunrise glow right behind the 3D honeycomb
    paint_soft_bloom(
        window,
        x0 + w * 0.74 - drift * 0.4,
        horizon_y + h * 0.04,
        w * 0.38,
        h * 0.46,
        0xf59e0b,
        (40.0 * glow_boost).min(96.0) as u32,
    );
    // Bright subtle golden pool directly under the 3D hive center
    paint_soft_bloom(
        window,
        center_x,
        stage_center_y + 8.0,
        w * 0.28,
        h * 0.26,
        0xfbbf24,
        (26.0 + burst * 36.0) as u32,
    );

    // =========================================================================
    // 2. True 3D Perspective Vanishing-Point Floor Grid (Apple Arcade signature)
    // =========================================================================
    let bottom_y = y0 + h;
    let floor_h = (bottom_y - horizon_y).max(10.0);

    // Subtle glowing horizon seam
    paint_line(window, x0, horizon_y, x0 + w, horizon_y, 1.0, 0xc084fc24);

    // Converging perspective rays from vanishing point above horizon
    let ray_count = if compact { 14 } else { 18 };
    for i in 0..=ray_count {
        let frac = (i as f32 / ray_count as f32) * 2.0 - 1.0; // -1.0 .. 1.0
        let top_rx = center_x + frac * (w * 0.28);
        let bot_rx = center_x + frac * (w * 1.15);
        let edge_fade = (1.0 - frac.abs() * 0.65).max(0.15);
        paint_line(
            window,
            top_rx,
            horizon_y,
            bot_rx,
            bottom_y,
            1.0,
            with_alpha(0xa78bfa00, (26.0 * edge_fade) as u32),
        );
    }

    // Perspective-foreshortened horizontal depth lines
    let h_lines = if compact { 5 } else { 8 };
    for j in 1..=h_lines {
        let p = j as f32 / h_lines as f32;
        let gy = horizon_y + floor_h * p.powf(2.05);
        let alpha = (10.0 + p * 24.0) as u32;
        paint_line(window, x0, gy, x0 + w, gy, 1.0, with_alpha(0xa78bfa00, alpha));
    }

    // Expanding 3D foreshortened golden ripple ring from Queen cell during bursts!
    if burst > 0.02 {
        let wave = 1.0 - burst;
        let rx = 28.0 + wave * (w * 0.34);
        let ry = rx * ISO_Y;
        paint_oval_stroke(
            window,
            center_x,
            stage_center_y,
            rx,
            ry,
            1.8,
            with_alpha(0xfbbf2400, (burst * 165.0) as u32),
        );
    }

    if cells.is_empty() {
        return;
    }

    // =========================================================================
    // 3. Compute Isometric 3D Floor Coordinates for Every Host Prism
    // =========================================================================
    let hex_r = if compact {
        (h * 0.165).clamp(16.0, 24.0)
    } else {
        (h * 0.118).clamp(24.0, 36.0)
    };
    let spacing = hex_r * 1.18;

    struct PlacedCell<'a> {
        x: f32,
        y_floor: f32,
        extrude_h: f32,
        breath: f32,
        cell: &'a HiveCellSnapshot,
    }

    let mut placed: Vec<PlacedCell> = Vec::with_capacity(cells.len());
    for (idx, cell) in cells.iter().enumerate() {
        let (q, r) = if compact {
            compact_hex_slot(idx)
        } else {
            HEX_SPIRAL[idx % HEX_SPIRAL.len()]
        };
        let (x, y_floor) = axial_iso_to_pixel(q, r, spacing, center_x, stage_center_y);
        let phase = idx as f32 * 0.72;
        let breath = 0.5 + 0.5 * (t * 2.2 + phase).sin();

        let extrude_h = match cell.state {
            NodeState::Alive => {
                let base = if cell.is_queen {
                    if compact { 16.0 } else { 26.0 }
                } else if compact {
                    9.0
                } else {
                    14.0
                };
                let shard_lift = (cell.shard_count.min(18) as f32 / 18.0) * (if compact { 6.0 } else { 12.0 });
                base + shard_lift + breath * (if cell.is_queen { 5.0 } else { 3.0 }) + burst * 5.0
            }
            NodeState::Suspect => if compact { 6.0 } else { 10.0 },
            NodeState::Dead => if compact { 3.0 } else { 5.0 },
            NodeState::Quarantined => if compact { 11.0 } else { 18.0 },
        };

        placed.push(PlacedCell {
            x,
            y_floor,
            extrude_h,
            breath,
            cell,
        });
    }

    // Lookup queen floor position before painter-sorting
    let queen_pos = placed
        .first()
        .map(|p| (p.x, p.y_floor - p.extrude_h))
        .unwrap_or((center_x, stage_center_y));

    // Painter's algorithm: sort cells back-to-front by `y_floor` so closer 3D prisms cleanly overlap farther ones!
    let mut draw_order: Vec<usize> = (0..placed.len()).collect();
    draw_order.sort_by(|&a, &b| placed[a].y_floor.total_cmp(&placed[b].y_floor));

    // =========================================================================
    // 4. Pheromone Energy Arcs on the 3D Stage
    // =========================================================================
    for (i, p) in placed.iter().enumerate().skip(1) {
        let tx = p.x;
        let ty = p.y_floor - p.extrude_h;
        let (col, alpha) = match p.cell.state {
            NodeState::Alive => (0xfbbf2400, 38.0 + burst * 55.0),
            NodeState::Suspect => (0xfbbf2400, 26.0),
            NodeState::Dead => (0xfb718500, 26.0),
            NodeState::Quarantined => (0xc084fc00, 36.0),
        };
        paint_line(window, queen_pos.0, queen_pos.1, tx, ty, 1.0, with_alpha(col, alpha as u32));

        if p.cell.state == NodeState::Alive {
            let speed = 0.36 + burst * 0.55;
            let u = ((t * speed + i as f32 * 0.21) % 1.0 + 1.0) % 1.0;
            let px_x = queen_pos.0 + (tx - queen_pos.0) * u;
            let px_y = queen_pos.1 + (ty - queen_pos.1) * u;
            paint_disc(window, px_x, px_y, 2.4, 0xfef08acc);
        }
    }

    // =========================================================================
    // 5. Render True 3D Extruded Hexagonal Prisms (Back-to-Front!)
    // =========================================================================
    for idx in draw_order {
        let p = &placed[idx];
        let r_cell = if p.cell.is_queen { hex_r * 1.06 } else { hex_r * 0.90 };
        paint_3d_hex_prism(
            window,
            p.x,
            p.y_floor,
            r_cell,
            p.extrude_h,
            p.cell.state,
            p.cell.is_queen,
            p.breath,
            burst,
            p.cell.shard_count,
        );
    }

    // =========================================================================
    // 6. Depth-Sorted 3D Volumetric Bees with Floor Shadows!
    // =========================================================================
    let alive_ids: Vec<usize> = placed
        .iter()
        .enumerate()
        .filter(|(_, p)| p.cell.state == NodeState::Alive)
        .map(|(i, _)| i)
        .collect();
    let damaged_ids: Vec<usize> = placed
        .iter()
        .enumerate()
        .filter(|(_, p)| p.cell.state == NodeState::Dead || p.cell.state == NodeState::Suspect)
        .map(|(i, _)| i)
        .collect();
    let quarantined_ids: Vec<usize> = placed
        .iter()
        .enumerate()
        .filter(|(_, p)| p.cell.state == NodeState::Quarantined)
        .map(|(i, _)| i)
        .collect();

    struct BeeInstance {
        x: f32,
        y_floor: f32,
        altitude: f32,
        angle: f32,
        scale: f32,
        phase: f32,
        role: BeeRole,
        trail_pts: Vec<(f32, f32)>,
        trail_rgb: u32,
    }

    let mut bees: Vec<BeeInstance> = Vec::new();
    let forager_count = if compact { 6 } else { 11 };
    let speed_mult = 1.0 + burst * 1.05;

    // 6a. Golden 3D Forager Bees arcing gracefully over the 3D prisms
    if !alive_ids.is_empty() {
        for b in 0..forager_count {
            let bf = b as f32;
            let cycle = (3.4 + (bf * 0.63) % 2.1) / speed_mult;
            let raw_t = t / cycle + bf * 0.37;
            let seg = raw_t.floor() as usize;
            let u = raw_t.fract();

            let p0 = &placed[alive_ids[(seg + b * 3) % alive_ids.len()]];
            let p2 = &placed[alive_ids[(seg + b * 3 + 1 + (b % 3)) % alive_ids.len()]];

            let mx = (p0.x + p2.x) * 0.5;
            let my = (p0.y_floor + p2.y_floor) * 0.5;
            let sign = if b % 2 == 0 { 1.0 } else { -1.0 };
            let cx_c = mx - (p2.y_floor - p0.y_floor) * 0.55 * sign + (t * 1.4 + bf).sin() * 14.0;
            let cy_c = my + (p2.x - p0.x) * 0.25 * sign + (t * 1.2 + bf).cos() * 7.0;

            let (bx, by_floor, _) = eval_quad_bezier(p0.x, p0.y_floor, cx_c, cy_c, p2.x, p2.y_floor, u);
            let alt0 = p0.extrude_h + 14.0;
            let alt2 = p2.extrude_h + 14.0;
            let arc_lift = (u * PI).sin() * (if compact { 18.0 } else { 32.0 });
            let altitude = alt0 + (alt2 - alt0) * u + arc_lift;

            // Compute true screen-space 3D flight velocity tangent so bee banks cleanly in 3D!
            let u_next = (u + 0.02).min(1.0);
            let (nx, ny_f, _) = eval_quad_bezier(p0.x, p0.y_floor, cx_c, cy_c, p2.x, p2.y_floor, u_next);
            let n_alt = alt0 + (alt2 - alt0) * u_next + (u_next * PI).sin() * (if compact { 18.0 } else { 32.0 });
            let angle = ((ny_f - n_alt) - (by_floor - altitude)).atan2(nx - bx);

            // Depth-based perspective scale (bees closer to bottom of screen appear larger!)
            let depth_factor = ((by_floor - horizon_y) / floor_h).clamp(0.15, 1.0);
            let scale = (if compact { 0.72 } else { 0.90 }) * (0.78 + depth_factor * 0.42);

            let mut trail_pts = Vec::new();
            for s in 1..=4 {
                let tu = (u - s as f32 * 0.032).max(0.0);
                let (tx, ty_f, _) = eval_quad_bezier(p0.x, p0.y_floor, cx_c, cy_c, p2.x, p2.y_floor, tu);
                let t_alt = alt0 + (alt2 - alt0) * tu + (tu * PI).sin() * (if compact { 18.0 } else { 32.0 });
                trail_pts.push((tx, ty_f - t_alt));
            }

            bees.push(BeeInstance {
                x: bx,
                y_floor: by_floor,
                altitude,
                angle,
                scale,
                phase: bf * 1.9,
                role: BeeRole::Forager,
                trail_pts,
                trail_rgb: 0xfbbf2400,
            });
        }
    }

    // 6b. Cyan 3D Macrophage Healer Bees diving toward offline/damaged prisms!
    let healer_targets: Vec<usize> = if !damaged_ids.is_empty() {
        damaged_ids
    } else if burst > 0.2 && alive_ids.len() > 1 {
        vec![alive_ids[1]]
    } else {
        Vec::new()
    };

    for (h_i, &target_idx) in healer_targets.iter().take(4).enumerate() {
        let target = &placed[target_idx];
        let hf = h_i as f32;
        let orbit_a = t * 2.6 + hf * 1.7;
        let rx = hex_r * 0.95;
        let ry = rx * ISO_Y;
        let bx = target.x + orbit_a.cos() * rx;
        let by_floor = target.y_floor + orbit_a.sin() * ry;
        let altitude = target.extrude_h + 18.0 + (t * 4.0 + hf).sin() * 6.0;
        let angle = (orbit_a.cos() * ry).atan2(-orbit_a.sin() * rx);

        bees.push(BeeInstance {
            x: bx,
            y_floor: by_floor,
            altitude,
            angle,
            scale: if compact { 0.82 } else { 1.06 },
            phase: hf * 2.5,
            role: BeeRole::Healer,
            trail_pts: Vec::new(),
            trail_rgb: 0x38bdf800,
        });
    }

    // 6c. Violet 3D Immune Guard Bees orbiting Quarantined prisms
    for (g_i, &q_idx) in quarantined_ids.iter().take(3).enumerate() {
        let target = &placed[q_idx];
        let orbit_a = t * 3.0 + g_i as f32 * 2.1;
        let rx = hex_r * 1.25;
        let ry = rx * ISO_Y;
        let bx = target.x + orbit_a.cos() * rx;
        let by_floor = target.y_floor + orbit_a.sin() * ry;
        let altitude = target.extrude_h + 20.0;
        let angle = (orbit_a.cos() * ry).atan2(-orbit_a.sin() * rx);

        bees.push(BeeInstance {
            x: bx,
            y_floor: by_floor,
            altitude,
            angle,
            scale: 1.0,
            phase: g_i as f32,
            role: BeeRole::Guard,
            trail_pts: Vec::new(),
            trail_rgb: 0xc084fc00,
        });
    }

    // Sort bees back-to-front by floor depth!
    bees.sort_by(|a, b| a.y_floor.total_cmp(&b.y_floor));

    // Paint bee floor shadows first, then trails, then sculpted 3D bees!
    for bee in &bees {
        let shadow_fade = (1.0 - bee.altitude / 90.0).clamp(0.25, 0.9);
        paint_oval(
            window,
            bee.x,
            bee.y_floor,
            7.0 * bee.scale * shadow_fade,
            3.0 * bee.scale * shadow_fade,
            with_alpha(0x00000000, (95.0 * shadow_fade) as u32),
        );
    }
    for bee in &bees {
        let steps = bee.trail_pts.len();
        for (i, &(tx, ty)) in bee.trail_pts.iter().enumerate() {
            let fade = 1.0 - ((i + 1) as f32 / (steps as f32 + 1.0));
            paint_disc(
                window,
                tx,
                ty,
                (2.1 * fade).max(0.8),
                with_alpha(bee.trail_rgb, (fade * 110.0) as u32),
            );
        }
        paint_3d_bee(
            window,
            bee.x,
            bee.y_floor - bee.altitude,
            bee.angle,
            bee.scale,
            t,
            bee.phase,
            bee.role,
        );
    }
}

/// Renders a true **3D Extruded Hexagonal Prism Column** in isometric perspective with:
/// - Ground cast shadow
/// - 3 individually angle-shaded vertical side faces
/// - Lit glossy top hexagonal cap with inner glowing honey core & specular front bevel
#[allow(clippy::too_many_arguments)]
fn paint_3d_hex_prism(
    window: &mut Window,
    cx: f32,
    y_floor: f32,
    radius: f32,
    extrude_h: f32,
    state: NodeState,
    is_queen: bool,
    breath: f32,
    burst: f32,
    shard_count: usize,
) {
    let y_top = y_floor - extrude_h;

    // 6 corners of a flat-front isometric hexagon (vertices at angles 0°, 60°, 120°, 180°, 240°, 300°)
    // Front 3 visible vertical faces lie along edges: (2 -> 1), (1 -> 0), and (3 -> 2)
    let hex_pts = |cy: f32, r: f32| -> [Point<Pixels>; 6] {
        let mut pts = [point(px(0.0), px(0.0)); 6];
        for (i, slot) in pts.iter_mut().enumerate() {
            let a = (i as f32) * (PI / 3.0);
            *slot = point(
                px(cx + r * a.cos()),
                px(cy + r * a.sin() * ISO_Y),
            );
        }
        pts
    };

    // 1. Cast shadow on 3D floor grid
    let shadow_pts = hex_pts(y_floor + 3.0, radius * 1.08);
    paint_poly(window, &shadow_pts, 0x00000066);

    let bot = hex_pts(y_floor, radius);
    let top = hex_pts(y_top, radius);

    // Choose 3D face shading palette by host state (left lit, center mid, right deep shadow, top cap)
    let (left_col, mid_col, right_col, top_base, rim_col, core_col) = match state {
        NodeState::Alive if is_queen => (
            0xd97706dd, // bright honey-gold left wall
            0x92400eee, // warm amber front wall
            0x451a03ff, // deep espresso-amber right wall
            0x271e38ff, // velvet obsidian top deck
            0xfde047f0, // luminous golden rim
            0xfef08aff, // radiant crown core
        ),
        NodeState::Alive => (
            0x4338cacc, // indigo-violet lit left wall
            0x2e2854ee, // deep plum front wall
            0x18152eff, // cosmic shadow right wall
            0x1d1a33ff, // satin top deck
            with_alpha(0xfbbf2400, (145.0 + breath * 80.0 + burst * 40.0).min(255.0) as u32),
            0x34d399ee, // emerald alive crystal
        ),
        NodeState::Suspect => (
            0x92400ecc,
            0x78350fdd,
            0x451a03ee,
            0x261c12ff,
            0xfbbf24ee,
            0xfbbf24ff,
        ),
        NodeState::Dead => (
            0x4c1d24cc,
            0x311219ee,
            0x1c0a0eff,
            0x1a0e14ff,
            with_alpha(0xfb718500, (125.0 + breath * 115.0) as u32),
            0xfb7185cc,
        ),
        NodeState::Quarantined => (
            0x6b21a8cc,
            0x4c1d95dd,
            0x2e1065ee,
            0x22143aff,
            0xc084fcee,
            0xc084fcff,
        ),
    };

    // 2. Paint 3 visible 3D front vertical prism side facets (indices 3->2 left, 2->1 front-center, 1->0 right)
    paint_poly(window, &[top[3], top[2], bot[2], bot[3]], left_col);
    paint_poly(window, &[top[2], top[1], bot[1], bot[2]], mid_col);
    paint_poly(window, &[top[1], top[0], bot[0], bot[1]], right_col);

    // Subtle vertical specular bevel highlights on front prism edges
    paint_line(window, f32::from(top[2].x), f32::from(top[2].y), f32::from(bot[2].x), f32::from(bot[2].y), 1.0, 0xffffff28);
    paint_line(window, f32::from(top[1].x), f32::from(top[1].y), f32::from(bot[1].x), f32::from(bot[1].y), 1.0, 0xffffff18);

    // 3. Lit Top Hexagonal Cap
    paint_poly(window, &top, top_base);

    // Warm inner glowing honey pool on top cap (scales with shards stored!)
    if state == NodeState::Alive {
        let fill_scale = (0.44 + (shard_count.min(20) as f32 / 20.0) * 0.36).clamp(0.42, 0.82);
        let honey_pts = hex_pts(y_top, radius * fill_scale);
        let honey_col = if is_queen {
            with_alpha(0xfbbf2400, (95.0 + breath * 55.0 + burst * 60.0).min(210.0) as u32)
        } else {
            with_alpha(0xf59e0b00, (48.0 + breath * 36.0 + burst * 50.0).min(165.0) as u32)
        };
        paint_poly(window, &honey_pts, honey_col);
    }

    // Crisp luminous top rim
    paint_poly_stroke(window, &top, if is_queen { 1.8 } else { 1.3 }, rim_col);

    // Center crystal / dead fracture mark
    if state == NodeState::Dead {
        let d = radius * 0.24;
        paint_line(window, cx - d, y_top - d * ISO_Y, cx + d, y_top + d * ISO_Y, 1.5, 0xfb7185cc);
        paint_line(window, cx + d, y_top - d * ISO_Y, cx - d, y_top + d * ISO_Y, 1.5, 0xfb7185cc);
    } else {
        paint_oval(
            window,
            cx,
            y_top,
            if is_queen { 4.4 } else { 3.0 },
            if is_queen { 2.6 } else { 1.8 },
            core_col,
        );
    }

    // Floating violet immune containment halo above quarantined prisms
    if state == NodeState::Quarantined {
        let cage = hex_pts(y_top - 8.0 - breath * 3.0, radius * 1.05);
        paint_poly_stroke(window, &cage, 1.4, 0xc084fccc);
    }
}

/// Sculpted 3D-shaded minimalist bee with glossy top highlight, fluttering wings, and crisp stripes.
#[allow(clippy::too_many_arguments)]
fn paint_3d_bee(
    window: &mut Window,
    x: f32,
    y: f32,
    angle: f32,
    scale: f32,
    t: f32,
    phase: f32,
    role: BeeRole,
) {
    let cos_a = angle.cos();
    let sin_a = angle.sin();
    let xf = |lx: f32, ly: f32| -> Point<Pixels> {
        let sx = lx * scale;
        let sy = ly * scale;
        point(
            px(x + sx * cos_a - sy * sin_a),
            px(y + sx * sin_a + sy * cos_a),
        )
    };

    let (body_col, glow_rgb, wing_rgb) = match role {
        BeeRole::Forager => (0xfbbf24ff, 0xf59e0b00, 0xf1f5f900),
        BeeRole::Healer => (0x38bdf8ff, 0x0ea5e900, 0xe0f2fe00),
        BeeRole::Guard => (0xc084fcff, 0xa855f700, 0xf3e8ff00),
    };

    // Soft glowing aura
    paint_disc(window, x, y, 11.5 * scale, with_alpha(glow_rgb, 38));

    // Rapidly fluttering iridescent double wings (26 Hz!)
    let flap = (t * 28.0 + phase).sin();
    let wing_span = 7.8 + flap * 3.2;
    let wing_sweep = -2.2 + flap * 1.2;
    let wing_alpha = (130.0 + flap.abs() * 75.0) as u32;
    let wing_color = with_alpha(wing_rgb, wing_alpha);

    for side in [-1.0_f32, 1.0_f32] {
        paint_poly(
            window,
            &[
                xf(0.6, side * 1.2),
                xf(wing_sweep + 2.8, side * (wing_span * 0.78)),
                xf(wing_sweep - 0.8, side * wing_span),
                xf(wing_sweep - 2.8, side * (wing_span * 0.52)),
            ],
            wing_color,
        );
    }

    // Sculpted abdomen
    let mut body = PathBuilder::fill();
    for i in 0..14 {
        let a = (i as f32 / 14.0) * TAU;
        let pt = xf(a.cos() * 6.8 - 0.6, a.sin() * 3.6);
        if i == 0 {
            body.move_to(pt);
        } else {
            body.line_to(pt);
        }
    }
    body.close();
    if let Ok(path) = body.build() {
        window.paint_path(path, rgba(body_col));
    }

    // Glossy 3D specular top highlight along the bee's golden back
    let spec = xf(0.8, -1.2);
    paint_disc(window, f32::from(spec.x), f32::from(spec.y), 1.6 * scale, 0xffffff88);

    // Crisp dark stripes
    for sx in [-3.6_f32, -0.8_f32] {
        let p1 = xf(sx, -2.9);
        let p2 = xf(sx, 2.9);
        paint_line(window, f32::from(p1.x), f32::from(p1.y), f32::from(p2.x), f32::from(p2.y), 1.6 * scale, 0x11101dee);
    }

    // Dark head + delicate golden antennae
    let head = xf(5.6, 0.0);
    paint_disc(window, f32::from(head.x), f32::from(head.y), 2.3 * scale, 0x141224ff);
    for side in [-1.0_f32, 1.0_f32] {
        let a1 = xf(6.8, side * 0.9);
        let a2 = xf(9.6, side * 2.5);
        paint_line(window, f32::from(a1.x), f32::from(a1.y), f32::from(a2.x), f32::from(a2.y), 0.9 * scale, 0xfef08abb);
    }
}

fn eval_quad_bezier(
    x0: f32,
    y0: f32,
    cx: f32,
    cy: f32,
    x2: f32,
    y2: f32,
    u: f32,
) -> (f32, f32, f32) {
    let inv = 1.0 - u;
    let x = inv * inv * x0 + 2.0 * inv * u * cx + u * u * x2;
    let y = inv * inv * y0 + 2.0 * inv * u * cy + u * u * y2;
    let dx = 2.0 * inv * (cx - x0) + 2.0 * u * (x2 - cx);
    let dy = 2.0 * inv * (cy - y0) + 2.0 * u * (y2 - cy);
    (x, y, dy.atan2(dx))
}

fn axial_iso_to_pixel(q: i32, r: i32, size: f32, cx: f32, cy: f32) -> (f32, f32) {
    let qf = q as f32;
    let rf = r as f32;
    let x = cx + size * (3.0_f32.sqrt() * qf + 3.0_f32.sqrt() * 0.5 * rf);
    let y = cy + size * (1.5 * rf) * ISO_Y;
    (x, y)
}

fn compact_hex_slot(idx: usize) -> (i32, i32) {
    const WIDE: [(i32, i32); 15] = [
        (0, 0),
        (1, 0), (-1, 0), (0, -1), (1, -1), (0, 1), (-1, 1),
        (2, 0), (-2, 0), (2, -1), (-2, 1), (3, 0), (-3, 0), (3, -1), (-3, 1),
    ];
    WIDE[idx % WIDE.len()]
}

fn paint_poly(window: &mut Window, pts: &[Point<Pixels>], color_rgba: u32) {
    if pts.len() < 3 {
        return;
    }
    let mut b = PathBuilder::fill();
    b.move_to(pts[0]);
    for &p in &pts[1..] {
        b.line_to(p);
    }
    b.close();
    if let Ok(path) = b.build() {
        window.paint_path(path, rgba(color_rgba));
    }
}

fn paint_poly_stroke(window: &mut Window, pts: &[Point<Pixels>], w: f32, color_rgba: u32) {
    if pts.len() < 2 {
        return;
    }
    let mut b = PathBuilder::stroke(px(w));
    b.move_to(pts[0]);
    for &p in &pts[1..] {
        b.line_to(p);
    }
    b.line_to(pts[0]);
    if let Ok(path) = b.build() {
        window.paint_path(path, rgba(color_rgba));
    }
}

fn paint_disc(window: &mut Window, cx: f32, cy: f32, r: f32, color_rgba: u32) {
    paint_oval(window, cx, cy, r, r, color_rgba);
}

fn paint_oval(window: &mut Window, cx: f32, cy: f32, rx: f32, ry: f32, color_rgba: u32) {
    let mut b = PathBuilder::fill();
    let segs = 48;
    for i in 0..segs {
        let a = (i as f32 / segs as f32) * TAU;
        let pt = point(px(cx + rx * a.cos()), px(cy + ry * a.sin()));
        if i == 0 {
            b.move_to(pt);
        } else {
            b.line_to(pt);
        }
    }
    b.close();
    if let Ok(path) = b.build() {
        window.paint_path(path, rgba(color_rgba));
    }
}

fn paint_oval_stroke(window: &mut Window, cx: f32, cy: f32, rx: f32, ry: f32, w: f32, color_rgba: u32) {
    let mut b = PathBuilder::stroke(px(w));
    let segs = 28;
    for i in 0..=segs {
        let a = ((i % segs) as f32 / segs as f32) * TAU;
        let pt = point(px(cx + rx * a.cos()), px(cy + ry * a.sin()));
        if i == 0 {
            b.move_to(pt);
        } else {
            b.line_to(pt);
        }
    }
    if let Ok(path) = b.build() {
        window.paint_path(path, rgba(color_rgba));
    }
}

fn paint_line(window: &mut Window, x0: f32, y0: f32, x1: f32, y1: f32, w: f32, color_rgba: u32) {
    let mut b = PathBuilder::stroke(px(w));
    b.move_to(point(px(x0), px(y0)));
    b.line_to(point(px(x1), px(y1)));
    if let Ok(path) = b.build() {
        window.paint_path(path, rgba(color_rgba));
    }
}

fn paint_soft_bloom(
    window: &mut Window,
    cx: f32,
    cy: f32,
    rx: f32,
    ry: f32,
    color_rgb: u32,
    total_alpha: u32,
) {
    let layers = 5u32;
    let step_alpha = (total_alpha / layers).clamp(2, 255);
    for i in 0..layers {
        let scale = 1.0 - (i as f32) * 0.16;
        let rgba_u32 = (color_rgb << 8) | step_alpha;
        paint_oval(window, cx, cy, rx * scale, ry * scale, rgba_u32);
    }
}

fn with_alpha(rgb_shifted: u32, alpha: u32) -> u32 {
    (rgb_shifted & 0xFFFF_FF00) | (alpha.min(255))
}
