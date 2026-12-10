use gpui::{
    canvas, div, fill, point, prelude::*, px, rgb, rgba, size, Bounds, BoxShadow, Div, FontWeight,
};

// =============================================================================
// S3-Hive Unified Apple HIG Daylight Design System
// Shared across Everyday, Standard, and Pro modes (macOS Sequoia / iCloud clarity)
// =============================================================================

// --- Apple HIG Daylight Palette (WCAG AA >= 4.5:1 on Card/Canvas/Well) ---
pub const LIGHT_CANVAS: u32 = 0xf5f5f7;
pub const LIGHT_SIDEBAR: u32 = 0xfbfbfd;
pub const LIGHT_CARD: u32 = 0xffffff;
pub const LIGHT_WELL: u32 = 0xededf0;
pub const LIGHT_HOVER: u32 = 0xf2f2f7;
pub const LIGHT_DROP_BG: u32 = 0xf0f7ff;
pub const LIGHT_DROP_BD: u32 = 0xb6d8ffff;
pub const LIGHT_RIM: u32 = 0x00000012;
pub const LIGHT_RIM_SUBTLE: u32 = 0x0000000c;
pub const LIGHT_INK_PRIMARY: u32 = 0x1d1d1f;
pub const LIGHT_INK_SECONDARY: u32 = 0x59595f;
pub const LIGHT_INK_MUTED: u32 = 0x636369;
pub const APPLE_BLUE: u32 = 0x0066d6;
pub const APPLE_BLUE_HOVER: u32 = 0x0058bd;
pub const APPLE_BLUE_TINT: u32 = 0x0066d618;
pub const APPLE_GREEN: u32 = 0x1d7a34;
pub const APPLE_GREEN_DOT: u32 = 0x28a745;
pub const APPLE_GREEN_TINT: u32 = 0x34c7591f;
pub const APPLE_AMBER: u32 = 0xa84b00;
pub const APPLE_AMBER_DOT: u32 = 0xff9500;
pub const APPLE_AMBER_TINT: u32 = 0xff95001f;
pub const APPLE_RED: u32 = 0xd70015;
pub const APPLE_RED_TINT: u32 = 0xff3b301a;
pub const APPLE_VIOLET: u32 = 0x7d4cdb;
pub const APPLE_VIOLET_TINT: u32 = 0xaf52de1a;
pub const APPLE_CYAN: u32 = 0x0066cc;

// --- Unified Apple HIG Daylight Tokens (Standard & Pro Views) ---
pub const HIVE_STAGE_BG: u32 = 0x0b0d14;
pub const SURFACE_RAIL: u32 = LIGHT_SIDEBAR;
pub const SURFACE_CANVAS: u32 = LIGHT_CANVAS;
pub const SURFACE_CARD: u32 = LIGHT_CARD;
pub const SURFACE_ELEVATED: u32 = LIGHT_HOVER;
pub const SURFACE_WELL: u32 = LIGHT_WELL;

pub const GLASS_BTN_BG: u32 = 0x0000000a;
pub const GLASS_BTN_HOVER: u32 = 0x00000014;

pub const RIM_SUBTLE: u32 = 0x0000000f;
pub const RIM_MEDIUM: u32 = 0x0000001c;

pub const INK_PRIMARY: u32 = LIGHT_INK_PRIMARY;
pub const INK_SECONDARY: u32 = LIGHT_INK_SECONDARY;
pub const INK_MUTED: u32 = LIGHT_INK_MUTED;
pub const INK_ON_ACCENT: u32 = 0xffffff;

pub const ACCENT_BLUE: u32 = APPLE_BLUE;
pub const ACCENT_BLUE_HOVER: u32 = APPLE_BLUE_HOVER;
pub const ACCENT_HONEY: u32 = APPLE_AMBER;
pub const ACCENT_EMERALD: u32 = APPLE_GREEN;
pub const ACCENT_CYAN: u32 = APPLE_CYAN;
pub const ACCENT_VIOLET: u32 = APPLE_VIOLET;
pub const ACCENT_ROSE: u32 = APPLE_RED;

pub const TINT_GREEN_BG: u32 = APPLE_GREEN_TINT;
pub const TINT_GREEN_BD: u32 = 0x34c75938;
pub const TINT_BLUE_BG: u32 = APPLE_BLUE_TINT;
pub const TINT_BLUE_BD: u32 = 0x0071e338;
pub const TINT_GOLD_BG: u32 = APPLE_AMBER_TINT;
pub const TINT_GOLD_BD: u32 = 0xff95003a;
pub const TINT_RED_BG: u32 = APPLE_RED_TINT;
pub const TINT_RED_BD: u32 = 0xff3b3038;
pub const TINT_CYAN_BG: u32 = 0x007aff18;
pub const TINT_CYAN_BD: u32 = 0x007aff38;
pub const TINT_VIOLET_BG: u32 = APPLE_VIOLET_TINT;
pub const TINT_VIOLET_BD: u32 = 0xaf52de38;

pub fn float_shadows() -> Vec<BoxShadow> {
    vec![BoxShadow {
        color: rgba(0x00000024).into(),
        offset: point(px(0.0), px(12.0)),
        blur_radius: px(36.0),
        spread_radius: px(-2.0),
    }]
}

/// Apple-style soft multi-layer diffuse elevation shadow for Daylight cards.
pub fn light_card_shadows() -> Vec<BoxShadow> {
    vec![
        BoxShadow {
            color: rgba(0x0000000c).into(),
            offset: point(px(0.0), px(1.0)),
            blur_radius: px(3.0),
            spread_radius: px(0.0),
        },
        BoxShadow {
            color: rgba(0x0000000a).into(),
            offset: point(px(0.0), px(8.0)),
            blur_radius: px(24.0),
            spread_radius: px(-4.0),
        },
    ]
}

/// Pure white Apple-style elevated sheet for Everyday view (zero heavy borders).
pub fn light_sheet() -> Div {
    div()
        .w_full()
        .flex()
        .flex_col()
        .flex_shrink_0()
        .min_w_0()
        .rounded(px(16.0))
        .bg(rgb(LIGHT_CARD))
        .border_1()
        .border_color(rgba(LIGHT_RIM_SUBTLE))
        .shadow(light_card_shadows())
}

/// Clean Apple pill badge for Everyday Daylight mode.
pub fn light_pill(label: impl Into<String>, bg_rgba: u32, ink_rgb: u32) -> Div {
    div()
        .px(px(10.0))
        .py(px(4.0))
        .rounded_full()
        .bg(rgba(bg_rgba))
        .text_color(rgb(ink_rgb))
        .text_xs()
        .font_weight(FontWeight::SEMIBOLD)
        .whitespace_nowrap()
        .flex_shrink_0()
        .child(label.into())
}

/// Crisp Apple rounded-square icon tile for Everyday Daylight mode.
pub fn light_icon_tile(label: &'static str, bg_rgba: u32, ink_rgb: u32) -> Div {
    div()
        .w(px(36.0))
        .h(px(36.0))
        .rounded(px(10.0))
        .flex_shrink_0()
        .bg(rgba(bg_rgba))
        .flex()
        .items_center()
        .justify_center()
        .text_xs()
        .font_weight(FontWeight::BOLD)
        .text_color(rgb(ink_rgb))
        .child(label)
}

/// Clean semantic colors for Everyday Daylight file tiles.
pub fn light_file_style(key: &str) -> (&'static str, u32, u32) {
    let ext = key.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
    match ext.as_str() {
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "svg" | "heic" => {
            ("IMG", APPLE_VIOLET_TINT, APPLE_VIOLET)
        }
        "mp4" | "mov" | "mkv" | "webm" | "m4v" => ("VID", APPLE_RED_TINT, APPLE_RED),
        "mp3" | "wav" | "flac" | "m4a" | "ogg" => ("AUD", APPLE_AMBER_TINT, APPLE_AMBER),
        "pdf" | "doc" | "docx" => ("DOC", APPLE_BLUE_TINT, APPLE_BLUE),
        "txt" | "md" | "json" | "csv" | "log" => ("TXT", APPLE_GREEN_TINT, APPLE_GREEN),
        _ => ("FILE", 0x0000000a, LIGHT_INK_SECONDARY),
    }
}

/// Convert raw S3 bucket slug (`family-cloud`, `dna-backups`) into clean Title Case (`Family Cloud`).
pub fn humanize_space_name(slug: &str) -> String {
    slug.split(['-', '_'])
        .filter(|w| !w.is_empty())
        .map(|w| {
            let mut chars = w.chars();
            match chars.next() {
                Some(c) => c.to_uppercase().collect::<String>() + chars.as_str(),
                None => String::new(),
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// Elevated pure white Apple HIG sheet (unified across Everyday, Standard & Pro).
pub fn glass_panel() -> Div {
    div()
        .w_full()
        .flex()
        .flex_col()
        .flex_shrink_0()
        .min_w_0()
        .rounded(px(16.0))
        .bg(rgb(SURFACE_CARD))
        .border_1()
        .border_color(rgba(RIM_SUBTLE))
        .shadow(light_card_shadows())
}

/// Clean tinted Apple pill badge (Standard & Pro).
pub fn soft_chip(label: impl Into<String>, bg_rgba: u32, _bd_rgba: u32, ink_rgb: u32) -> Div {
    div()
        .px(px(10.0))
        .py(px(3.5))
        .rounded_full()
        .bg(rgba(bg_rgba))
        .text_color(rgb(ink_rgb))
        .text_xs()
        .font_weight(FontWeight::SEMIBOLD)
        .whitespace_nowrap()
        .flex_shrink_0()
        .child(label.into())
}

/// Quiet soft neutral pill (Standard & Pro).
pub fn neutral_chip(label: impl Into<String>) -> Div {
    div()
        .px(px(10.0))
        .py(px(3.5))
        .rounded_full()
        .bg(rgba(GLASS_BTN_BG))
        .text_color(rgb(INK_SECONDARY))
        .text_xs()
        .font_weight(FontWeight::MEDIUM)
        .whitespace_nowrap()
        .flex_shrink_0()
        .child(label.into())
}

/// Strictly non-overflowing (`min_w_0`) elevated KPI stat card.
pub fn stat_tile(label: &str, value: String, detail: String, accent_rgb: u32) -> Div {
    glass_panel()
        .flex_1()
        .min_w_0()
        .px_4()
        .py_4()
        .gap(px(6.0))
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap_2()
                .child(
                    div()
                        .w(px(7.0))
                        .h(px(7.0))
                        .rounded_full()
                        .flex_shrink_0()
                        .bg(rgb(accent_rgb)),
                )
                .child(
                    div()
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(INK_MUTED))
                        .whitespace_nowrap()
                        .child(label.to_string()),
                ),
        )
        .child(
            div()
                .text_xl()
                .font_weight(FontWeight::BOLD)
                .text_color(rgb(INK_PRIMARY))
                .whitespace_nowrap()
                .child(value),
        )
        .child(
            div()
                .w_full()
                .text_xs()
                .text_color(rgb(INK_SECONDARY))
                .child(detail),
        )
}

/// Smooth progress track.
pub fn progress_meter(ratio: f64, fill_rgb: u32) -> Div {
    let clamped = ratio.clamp(0.0, 1.0) as f32;
    div()
        .w_full()
        .h(px(6.0))
        .rounded_full()
        .bg(rgb(SURFACE_WELL))
        .border_1()
        .border_color(rgba(RIM_SUBTLE))
        .overflow_hidden()
        .child(
            div()
                .h_full()
                .w(gpui::relative(clamped))
                .rounded_full()
                .bg(rgb(fill_rgb)),
        )
}

/// Apple-style daylight progress bar.
pub fn light_progress_meter(ratio: f64, fill_rgb: u32) -> Div {
    let clamped = ratio.clamp(0.0, 1.0) as f32;
    div()
        .w_full()
        .h(px(6.0))
        .rounded_full()
        .bg(rgb(LIGHT_WELL))
        .overflow_hidden()
        .child(
            div()
                .h_full()
                .w(gpui::relative(clamped))
                .rounded_full()
                .bg(rgb(fill_rgb)),
        )
}

/// Tactile macOS-style sliding toggle knob.
pub fn toggle_knob(on: bool, accent_rgb: u32) -> Div {
    let mut track = div()
        .w(px(44.0))
        .h(px(24.0))
        .rounded_full()
        .p(px(2.5))
        .bg(if on {
            rgb(accent_rgb)
        } else {
            rgb(0xd1d1d6)
        })
        .flex()
        .flex_row()
        .items_center()
        .flex_shrink_0();

    track = if on {
        track.justify_end()
    } else {
        track.justify_start()
    };

    track.child(
        div()
            .w(px(19.0))
            .h(px(19.0))
            .rounded_full()
            .bg(rgb(INK_ON_ACCENT))
            .shadow(light_card_shadows()),
    )
}

pub fn format_bytes(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = KB * 1024.0;
    const GB: f64 = MB * 1024.0;
    let b = bytes as f64;
    if b >= GB {
        format!("{:.2} GB", b / GB)
    } else if b >= MB {
        format!("{:.2} MB", b / MB)
    } else if b >= KB {
        format!("{:.1} KB", b / KB)
    } else {
        format!("{bytes} B")
    }
}

/// Render a razor-sharp, ISO-18004 camera-scannable QR code natively on GPUI Metal canvas.
pub fn render_qr_code(payload: &str, px_size: f32) -> Div {
    let matrix = s3_fly_core::QrMatrix::encode_bytes(payload.as_bytes()).ok();
    div()
        .w(px(px_size))
        .h(px(px_size))
        .flex_shrink_0()
        .rounded(px(12.0))
        .bg(rgb(0xffffff))
        .border_1()
        .border_color(rgba(LIGHT_RIM))
        .overflow_hidden()
        .child(
            canvas(
                move |bounds, _window, _cx| bounds,
                move |bounds, _, window, _cx| {
                    let Some(qr) = matrix.as_ref() else {
                        return;
                    };
                    let quiet = 4usize;
                    let total = (qr.size + quiet * 2) as f32;
                    let side = f32::from(bounds.size.width).min(f32::from(bounds.size.height));
                    let cell = (side / total).floor().max(1.0);
                    let used = cell * total;
                    let ox = f32::from(bounds.origin.x) + ((side - used) * 0.5).floor();
                    let oy = f32::from(bounds.origin.y) + ((side - used) * 0.5).floor();

                    window.paint_quad(fill(bounds, rgb(0xffffff)));
                    for y in 0..qr.size {
                        for x in 0..qr.size {
                            if qr.get(x, y) {
                                let rx = ox + (x + quiet) as f32 * cell;
                                let ry = oy + (y + quiet) as f32 * cell;
                                window.paint_quad(fill(
                                    Bounds::new(point(px(rx), px(ry)), size(px(cell), px(cell))),
                                    rgb(0x111111),
                                ));
                            }
                        }
                    }
                },
            )
            .size_full(),
        )
}

/// Two-tone color pairs for 3D stacked file badges (Standard / Pro).
pub fn file_badge_style(key: &str) -> (&'static str, u32, u32) {
    let ext = key.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
    match ext.as_str() {
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "svg" | "heic" => ("IMG", 0xa78bfa, 0x7c3aed),
        "mp4" | "mov" | "mkv" | "webm" => ("VID", 0xfb7185, 0xf97316),
        "mp3" | "wav" | "flac" | "m4a" => ("AUD", 0xf5b841, 0xf43f5e),
        "pdf" => ("PDF", 0xf43f5e, 0xd946ef),
        "json" | "yaml" | "yml" | "toml" | "xml" | "csv" => ("DAT", 0x38bdf8, 0x3b82f6),
        "rs" | "ts" | "js" | "py" | "go" | "md" | "txt" | "log" => ("TXT", 0x34d399, 0x06b6d4),
        "zip" | "tar" | "gz" | "zst" => ("ARC", 0xf5b841, 0xf97316),
        _ => ("BIN", 0x6366f1, 0x3b82f6),
    }
}

/// Format how long ago a peer was last seen into a compact human-readable label.
pub fn format_last_seen_ago(ts: chrono::DateTime<chrono::Utc>) -> String {
    let secs = (chrono::Utc::now() - ts).num_seconds().max(0);
    if secs < 15 {
        "just now".to_string()
    } else if secs < 60 {
        format!("{secs}s ago")
    } else if secs < 3600 {
        format!("{}m ago", secs / 60)
    } else if secs < 86_400 {
        format!("{}h ago", secs / 3600)
    } else {
        format!("{}d ago", secs / 86_400)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn relative_luminance(rgb24: u32) -> f64 {
        let ch = |shift: u32| -> f64 {
            let s = ((rgb24 >> shift) & 0xff) as f64 / 255.0;
            if s <= 0.03928 {
                s / 12.92
            } else {
                ((s + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * ch(16) + 0.7152 * ch(8) + 0.0722 * ch(0)
    }

    fn contrast_ratio(a: u32, b: u32) -> f64 {
        let la = relative_luminance(a);
        let lb = relative_luminance(b);
        let (hi, lo) = if la >= lb { (la, lb) } else { (lb, la) };
        (hi + 0.05) / (lo + 0.05)
    }

    #[test]
    fn daylight_tokens_meet_wcag_aa_contrast() {
        let surfaces = [
            ("LIGHT_CARD", LIGHT_CARD),
            ("LIGHT_CANVAS", LIGHT_CANVAS),
            ("LIGHT_WELL", LIGHT_WELL),
        ];
        let foregrounds = [
            ("LIGHT_INK_PRIMARY", LIGHT_INK_PRIMARY),
            ("LIGHT_INK_SECONDARY", LIGHT_INK_SECONDARY),
            ("LIGHT_INK_MUTED", LIGHT_INK_MUTED),
            ("APPLE_BLUE", APPLE_BLUE),
            ("APPLE_GREEN", APPLE_GREEN),
            ("APPLE_AMBER", APPLE_AMBER),
            ("APPLE_RED", APPLE_RED),
            ("APPLE_VIOLET", APPLE_VIOLET),
            ("APPLE_CYAN", APPLE_CYAN),
        ];
        for (fg_name, fg) in foregrounds {
            for (bg_name, bg) in surfaces {
                let ratio = contrast_ratio(fg, bg);
                assert!(
                    ratio >= 4.5,
                    "{fg_name} (#{fg:06x}) on {bg_name} (#{bg:06x}) has contrast {ratio:.2}:1 (< 4.5:1 WCAG AA)"
                );
            }
        }
        assert!(contrast_ratio(INK_ON_ACCENT, APPLE_BLUE) >= 4.5);
        assert!(contrast_ratio(INK_ON_ACCENT, APPLE_RED) >= 4.5);
    }
}
