/// Self-contained Aero Hive 3D Web UI served at `/ui` (zero external CDN dependencies).
pub const INDEX_HTML: &str = include_str!("web_ui.html");

/// Figtree, self-hosted so the page never calls out to a font service. Licence: `fonts/OFL.txt`.
pub const FONT_LATIN: &[u8] = include_bytes!("fonts/figtree-latin.woff2");
pub const FONT_LATIN_EXT: &[u8] = include_bytes!("fonts/figtree-latin-ext.woff2");
