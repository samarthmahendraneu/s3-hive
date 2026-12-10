use gpui::{canvas, point, prelude::*, px, rgba, IntoElement, PathBuilder, Pixels, Point, Window};
use std::f32::consts::{PI, TAU};

/// JetBrains Toolbox–inspired **3D Isometric Shaded Cube Brand Mark** rendered on Apple Metal.
/// Features 3 shaded 3D faces (luminous golden top, warm magenta-orange left, deep obsidian right)
/// with crisp specular edges and gentle breathing shimmer.
pub fn render_3d_hive_cube(t: f32) -> impl IntoElement {
    canvas(
        |bounds, _, _| bounds,
        move |bounds, _, window, _| {
            let cx = f32::from(bounds.origin.x) + f32::from(bounds.size.width) * 0.5;
            let cy = f32::from(bounds.origin.y) + f32::from(bounds.size.height) * 0.5;
            let r = (f32::from(bounds.size.width).min(f32::from(bounds.size.height))) * 0.44;
            let bob = (t * 2.2).sin() * 1.1;
            let cy = cy + bob;

            let dx = r * 0.866;
            let dy = r * 0.5;

            let top = point(px(cx), px(cy - r));
            let tr = point(px(cx + dx), px(cy - dy));
            let br = point(px(cx + dx), px(cy + dy));
            let bot = point(px(cx), px(cy + r));
            let bl = point(px(cx - dx), px(cy + dy));
            let tl = point(px(cx - dx), px(cy - dy));
            let mid = point(px(cx), px(cy));

            // Subtle executive cobalt ambient glow behind the 3D cube
            paint_disc(window, cx, cy, r * 1.24, 0x5b7cfa1c);

            // Top face (warm refined gold)
            paint_poly(window, &[top, tr, mid, tl], 0xf2b84bff);
            // Left face (crisp executive cobalt blue)
            paint_poly(window, &[tl, mid, bot, bl], 0x5b7cfaee);
            // Right face (deep slate obsidian)
            paint_poly(window, &[mid, tr, br, bot], 0x1b2033ff);

            // Crisp glowing front bevel highlight along the inner 3D ridges
            let mut ridge = PathBuilder::stroke(px(1.2));
            ridge.move_to(tl);
            ridge.line_to(mid);
            ridge.line_to(tr);
            ridge.move_to(mid);
            ridge.line_to(bot);
            if let Ok(path) = ridge.build() {
                window.paint_path(path, rgba(0xffffff66));
            }
        },
    )
    .w(px(28.0))
    .h(px(28.0))
    .flex_shrink_0()
}

/// MongoDB Compass × Apple Arcade–inspired **3D Floating Isometric Vault Prism Sculpture**
/// hovering gently over a soft ground shadow with 2 tiny golden orbital bees — used inside the
/// File Upload Dropzone and empty states.
pub fn render_3d_upload_prism(t: f32) -> impl IntoElement {
    canvas(
        |bounds, _, _| bounds,
        move |bounds, _, window, _| {
            let cx = f32::from(bounds.origin.x) + f32::from(bounds.size.width) * 0.5;
            let cy = f32::from(bounds.origin.y) + f32::from(bounds.size.height) * 0.5;
            let hover = (t * 2.4).sin() * 2.6;

            // Soft Daylight ground shadow oval underneath the hovering 3D vault
            let shadow_scale = 1.0 - hover * 0.03;
            paint_oval(window, cx, cy + 19.0, 21.0 * shadow_scale, 6.5 * shadow_scale, 0x0000001e);
            paint_oval(window, cx, cy + 18.0, 25.0 * shadow_scale, 8.0 * shadow_scale, 0x0066d616);

            // 3D Isometric Vault Cube hovering at (cx, cy - 3 + hover)
            let vy = cy - 3.0 + hover;
            let r = 17.0;
            let dx = r * 0.866;
            let dy = r * 0.48;

            let top = point(px(cx), px(vy - r));
            let tr = point(px(cx + dx), px(vy - dy));
            let br = point(px(cx + dx), px(vy + dy));
            let bot = point(px(cx), px(vy + r));
            let bl = point(px(cx - dx), px(vy + dy));
            let tl = point(px(cx - dx), px(vy - dy));
            let mid = point(px(cx), px(vy));

            // Glowing top cap + lit left + deep right
            paint_poly(window, &[top, tr, mid, tl], 0x5b7cfaee);
            paint_poly(window, &[tl, mid, bot, bl], 0x0066d6dd);
            paint_poly(window, &[mid, tr, br, bot], 0x1e2544ff);

            // Inner glowing honey core diamond on top face
            let inner_r = 8.5;
            let idx = inner_r * 0.866;
            paint_poly(
                window,
                &[
                    point(px(cx), px(vy - r + 4.2)),
                    point(px(cx + idx), px(vy - dy + 0.5)),
                    point(px(cx), px(vy - 3.2)),
                    point(px(cx - idx), px(vy - dy + 0.5)),
                ],
                0xf5b841f0,
            );

            // Crisp specular edges
            let mut edges = PathBuilder::stroke(px(1.2));
            edges.move_to(top);
            edges.line_to(tr);
            edges.line_to(br);
            edges.line_to(bot);
            edges.line_to(bl);
            edges.line_to(tl);
            edges.line_to(top);
            edges.move_to(tl);
            edges.line_to(mid);
            edges.line_to(tr);
            edges.move_to(mid);
            edges.line_to(bot);
            if let Ok(path) = edges.build() {
                window.paint_path(path, rgba(0xffffff66));
            }

            // 2 tiny golden orbital spark bees circling the 3D upload prism
            for i in 0..2 {
                let a = t * 2.1 + i as f32 * PI;
                let ox = cx + a.cos() * 25.0;
                let oy = vy + a.sin() * 10.0;
                paint_disc(window, ox, oy, 4.4, 0xf5b84138);
                paint_disc(window, ox, oy, 2.2, 0xf59e0bff);
            }
        },
    )
    .w(px(60.0))
    .h(px(54.0))
    .flex_shrink_0()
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
