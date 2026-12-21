//! Pure-Rust, zero-dependency ISO/IEC 18004 QR Code encoder (Byte mode, Versions 1..=12, Level L).
//!
//! Used to render crisp, scannable **"Link My Devices"** QR codes natively inside the macOS GPUI
//! desktop app and Web UI without external crate dependencies.

use crate::{Result, S3FlyError};

/// Scannable square QR matrix (`size × size` dark/light modules, without quiet zone).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QrMatrix {
    pub version: usize,
    pub size: usize,
    pub modules: Vec<bool>,
}

impl QrMatrix {
    /// Encode arbitrary UTF-8 / binary payload (up to 367 bytes) into an ISO-18004 Level-L QR code.
    pub fn encode_bytes(data: &[u8]) -> Result<Self> {
        let spec = select_version_l(data.len()).ok_or_else(|| {
            S3FlyError::InvalidArgument(format!(
                "QR payload too large ({} bytes, max 367)",
                data.len()
            ))
        })?;

        let data_cw = build_byte_mode_codewords(data, spec);
        let interleaved = interleave_with_ec(&data_cw, spec);

        let size = 17 + 4 * spec.version;
        let mut base = vec![false; size * size];
        let mut is_func = vec![false; size * size];

        draw_function_patterns(spec.version, size, &mut base, &mut is_func);
        draw_codewords(size, &interleaved, &mut base, &is_func);

        // Evaluate all 8 ISO-18004 mask patterns and pick the lowest-penalty scannable matrix
        let mut best_modules = Vec::new();
        let mut best_penalty = u32::MAX;
        for mask in 0u8..8 {
            let mut candidate = base.clone();
            apply_mask(size, mask, &mut candidate, &is_func);
            draw_format_bits(size, mask, &mut candidate);
            if spec.version >= 7 {
                draw_version_bits(spec.version, size, &mut candidate);
            }
            let pen = penalty_score(size, &candidate);
            if pen < best_penalty {
                best_penalty = pen;
                best_modules = candidate;
            }
        }

        Ok(Self {
            version: spec.version,
            size,
            modules: best_modules,
        })
    }

    #[inline]
    pub fn get(&self, x: usize, y: usize) -> bool {
        self.modules[y * self.size + x]
    }

    /// Render a crisp inline SVG with a standard 4-module quiet zone (ready for Web UI / HTML).
    pub fn to_svg(&self, px_size: usize) -> String {
        let quiet = 4usize;
        let total = self.size + quiet * 2;
        let mut path = String::with_capacity(self.size * self.size * 6);
        for y in 0..self.size {
            for x in 0..self.size {
                if self.get(x, y) {
                    use std::fmt::Write;
                    let _ = write!(path, "M{},{}h1v1h-1z", x + quiet, y + quiet);
                }
            }
        }
        format!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 {total} {total}\" width=\"{px_size}\" height=\"{px_size}\" shape-rendering=\"crispEdges\"><rect width=\"{total}\" height=\"{total}\" fill=\"#ffffff\"/><path d=\"{path}\" fill=\"#111111\"/></svg>"
        )
    }
}

#[derive(Clone, Copy)]
struct VersionSpecL {
    version: usize,
    ec_per_block: usize,
    g1_blocks: usize,
    g1_data_cw: usize,
    g2_blocks: usize,
    g2_data_cw: usize,
}

impl VersionSpecL {
    const fn total_data_cw(&self) -> usize {
        self.g1_blocks * self.g1_data_cw + self.g2_blocks * self.g2_data_cw
    }
}

// Exact ISO/IEC 18004 Level-L block tables for Versions 1..=12
const SPECS_L: [VersionSpecL; 12] = [
    VersionSpecL { version: 1,  ec_per_block: 7,  g1_blocks: 1, g1_data_cw: 19,  g2_blocks: 0, g2_data_cw: 0 },
    VersionSpecL { version: 2,  ec_per_block: 10, g1_blocks: 1, g1_data_cw: 34,  g2_blocks: 0, g2_data_cw: 0 },
    VersionSpecL { version: 3,  ec_per_block: 15, g1_blocks: 1, g1_data_cw: 55,  g2_blocks: 0, g2_data_cw: 0 },
    VersionSpecL { version: 4,  ec_per_block: 20, g1_blocks: 1, g1_data_cw: 80,  g2_blocks: 0, g2_data_cw: 0 },
    VersionSpecL { version: 5,  ec_per_block: 26, g1_blocks: 1, g1_data_cw: 108, g2_blocks: 0, g2_data_cw: 0 },
    VersionSpecL { version: 6,  ec_per_block: 18, g1_blocks: 2, g1_data_cw: 68,  g2_blocks: 0, g2_data_cw: 0 },
    VersionSpecL { version: 7,  ec_per_block: 20, g1_blocks: 2, g1_data_cw: 78,  g2_blocks: 0, g2_data_cw: 0 },
    VersionSpecL { version: 8,  ec_per_block: 24, g1_blocks: 2, g1_data_cw: 97,  g2_blocks: 0, g2_data_cw: 0 },
    VersionSpecL { version: 9,  ec_per_block: 30, g1_blocks: 2, g1_data_cw: 116, g2_blocks: 0, g2_data_cw: 0 },
    VersionSpecL { version: 10, ec_per_block: 18, g1_blocks: 2, g1_data_cw: 68,  g2_blocks: 2, g2_data_cw: 69 },
    VersionSpecL { version: 11, ec_per_block: 20, g1_blocks: 4, g1_data_cw: 81,  g2_blocks: 0, g2_data_cw: 0 },
    VersionSpecL { version: 12, ec_per_block: 24, g1_blocks: 2, g1_data_cw: 92,  g2_blocks: 2, g2_data_cw: 93 },
];

fn select_version_l(byte_len: usize) -> Option<VersionSpecL> {
    for spec in SPECS_L {
        let count_bits = if spec.version <= 9 { 8 } else { 16 };
        let needed_bits = 4 + count_bits + byte_len * 8;
        if needed_bits <= spec.total_data_cw() * 8 {
            return Some(spec);
        }
    }
    None
}

fn alignment_centers(version: usize) -> &'static [usize] {
    match version {
        1 => &[],
        2 => &[6, 18],
        3 => &[6, 22],
        4 => &[6, 26],
        5 => &[6, 30],
        6 => &[6, 34],
        7 => &[6, 22, 38],
        8 => &[6, 24, 42],
        9 => &[6, 26, 46],
        10 => &[6, 28, 50],
        11 => &[6, 30, 54],
        12 => &[6, 32, 58],
        _ => &[],
    }
}

fn push_bits(bits: &mut Vec<u8>, val: usize, count: usize) {
    for i in (0..count).rev() {
        bits.push(((val >> i) & 1) as u8);
    }
}

fn build_byte_mode_codewords(data: &[u8], spec: VersionSpecL) -> Vec<u8> {
    let cap_bits = spec.total_data_cw() * 8;
    let mut bits = Vec::with_capacity(cap_bits);

    // Byte mode indicator = 0100
    push_bits(&mut bits, 0b0100, 4);
    let count_bits = if spec.version <= 9 { 8 } else { 16 };
    push_bits(&mut bits, data.len(), count_bits);
    for &b in data {
        push_bits(&mut bits, b as usize, 8);
    }

    // Terminator (up to 4 zero bits)
    let term = (cap_bits - bits.len()).min(4);
    push_bits(&mut bits, 0, term);
    // Align to byte boundary
    while bits.len() % 8 != 0 {
        bits.push(0);
    }

    let mut cw = Vec::with_capacity(spec.total_data_cw());
    for chunk in bits.chunks_exact(8) {
        let mut byte = 0u8;
        for &b in chunk {
            byte = (byte << 1) | b;
        }
        cw.push(byte);
    }

    // Pad alternating 0xEC, 0x11
    let mut pad_idx = 0usize;
    while cw.len() < spec.total_data_cw() {
        cw.push(if pad_idx.is_multiple_of(2) { 0xEC } else { 0x11 });
        pad_idx += 1;
    }
    cw
}

// GF(256) multiplication modulo primitive polynomial x^8 + x^4 + x^3 + x^2 + 1 (0x11D)
fn gf_mul(mut a: u8, mut b: u8) -> u8 {
    let mut res = 0u8;
    for _ in 0..8 {
        if (b & 1) != 0 {
            res ^= a;
        }
        let hi = (a & 0x80) != 0;
        a <<= 1;
        if hi {
            a ^= 0x1D;
        }
        b >>= 1;
    }
    res
}

fn rs_generator(degree: usize) -> Vec<u8> {
    // Polynomial coefficients with leading x^degree term omitted (always 1)
    let mut poly = vec![0u8; degree];
    poly[degree - 1] = 1;
    let mut root = 1u8;
    for _ in 0..degree {
        for j in 0..degree {
            poly[j] = gf_mul(poly[j], root);
            if j + 1 < degree {
                poly[j] ^= poly[j + 1];
            }
        }
        root = gf_mul(root, 0x02);
    }
    poly
}

fn rs_remainder(data: &[u8], ec_len: usize) -> Vec<u8> {
    let gen = rs_generator(ec_len);
    let mut rem = vec![0u8; ec_len];
    for &b in data {
        let factor = b ^ rem[0];
        rem.rotate_left(1);
        rem[ec_len - 1] = 0;
        for j in 0..ec_len {
            rem[j] ^= gf_mul(gen[j], factor);
        }
    }
    rem
}

fn interleave_with_ec(data_cw: &[u8], spec: VersionSpecL) -> Vec<u8> {
    let mut blocks: Vec<(Vec<u8>, Vec<u8>)> = Vec::new();
    let mut offset = 0usize;
    for _ in 0..spec.g1_blocks {
        let slice = data_cw[offset..offset + spec.g1_data_cw].to_vec();
        let ec = rs_remainder(&slice, spec.ec_per_block);
        blocks.push((slice, ec));
        offset += spec.g1_data_cw;
    }
    for _ in 0..spec.g2_blocks {
        let slice = data_cw[offset..offset + spec.g2_data_cw].to_vec();
        let ec = rs_remainder(&slice, spec.ec_per_block);
        blocks.push((slice, ec));
        offset += spec.g2_data_cw;
    }

    let max_data = spec.g1_data_cw.max(spec.g2_data_cw);
    let mut out = Vec::with_capacity(
        spec.total_data_cw() + (spec.g1_blocks + spec.g2_blocks) * spec.ec_per_block,
    );
    for i in 0..max_data {
        for (d, _) in &blocks {
            if i < d.len() {
                out.push(d[i]);
            }
        }
    }
    for i in 0..spec.ec_per_block {
        for (_, ec) in &blocks {
            out.push(ec[i]);
        }
    }
    out
}

fn set_func(size: usize, x: usize, y: usize, dark: bool, mods: &mut [bool], func: &mut [bool]) {
    mods[y * size + x] = dark;
    func[y * size + x] = true;
}

fn draw_finder(size: usize, cx: isize, cy: isize, mods: &mut [bool], func: &mut [bool]) {
    for dy in -4..=4 {
        for dx in -4..=4 {
            let xx = cx + dx;
            let yy = cy + dy;
            if xx >= 0 && xx < size as isize && yy >= 0 && yy < size as isize {
                let dist = dx.abs().max(dy.abs());
                let dark = dist != 2 && dist != 4;
                set_func(size, xx as usize, yy as usize, dark, mods, func);
            }
        }
    }
}

fn draw_alignment(size: usize, cx: usize, cy: usize, mods: &mut [bool], func: &mut [bool]) {
    for dy in -2isize..=2 {
        for dx in -2isize..=2 {
            let dist = dx.abs().max(dy.abs());
            let dark = dist != 1;
            set_func(
                size,
                (cx as isize + dx) as usize,
                (cy as isize + dy) as usize,
                dark,
                mods,
                func,
            );
        }
    }
}

fn draw_function_patterns(version: usize, size: usize, mods: &mut [bool], func: &mut [bool]) {
    // Timing patterns
    for i in 0..size {
        set_func(size, 6, i, i % 2 == 0, mods, func);
        set_func(size, i, 6, i % 2 == 0, mods, func);
    }

    // 3 Finder patterns + separators
    draw_finder(size, 3, 3, mods, func);
    draw_finder(size, (size - 4) as isize, 3, mods, func);
    draw_finder(size, 3, (size - 4) as isize, mods, func);

    // Alignment patterns
    let centers = alignment_centers(version);
    let n = centers.len();
    for (i, &cy) in centers.iter().enumerate() {
        for (j, &cx) in centers.iter().enumerate() {
            let skip = (i == 0 && (j == 0 || j + 1 == n)) || (i + 1 == n && j == 0);
            if !skip {
                draw_alignment(size, cx, cy, mods, func);
            }
        }
    }

    // Reserve format info strips + fixed dark module
    for i in 0..=5 {
        set_func(size, 8, i, false, mods, func);
        set_func(size, i, 8, false, mods, func);
    }
    set_func(size, 8, 7, false, mods, func);
    set_func(size, 8, 8, false, mods, func);
    set_func(size, 7, 8, false, mods, func);
    for i in 0..8 {
        set_func(size, size - 1 - i, 8, false, mods, func);
    }
    for i in 0..7 {
        set_func(size, 8, size - 7 + i, false, mods, func);
    }
    set_func(size, 8, size - 8, true, mods, func);

    // Reserve version info blocks for Versions >= 7
    if version >= 7 {
        for i in 0..6 {
            for j in 0..3 {
                set_func(size, size - 11 + j, i, false, mods, func);
                set_func(size, i, size - 11 + j, false, mods, func);
            }
        }
    }
}

fn draw_codewords(size: usize, codewords: &[u8], mods: &mut [bool], func: &[bool]) {
    let mut bit_idx = 0usize;
    let total_bits = codewords.len() * 8;
    let mut right = (size as isize) - 1;
    let mut upward = true;

    while right >= 1 {
        if right == 6 {
            right -= 1;
        }
        for vert in 0..size {
            let y = if upward { size - 1 - vert } else { vert };
            for j in 0..2 {
                let x = (right - j as isize) as usize;
                if !func[y * size + x] {
                    let dark = if bit_idx < total_bits {
                        let byte = codewords[bit_idx / 8];
                        ((byte >> (7 - (bit_idx % 8))) & 1) != 0
                    } else {
                        false
                    };
                    mods[y * size + x] = dark;
                    bit_idx += 1;
                }
            }
        }
        upward = !upward;
        right -= 2;
    }
}

fn apply_mask(size: usize, mask: u8, mods: &mut [bool], func: &[bool]) {
    for y in 0..size {
        for x in 0..size {
            if func[y * size + x] {
                continue;
            }
            let invert = match mask {
                0 => (x + y) % 2 == 0,
                1 => y % 2 == 0,
                2 => x % 3 == 0,
                3 => (x + y) % 3 == 0,
                4 => (x / 3 + y / 2) % 2 == 0,
                5 => (x * y) % 2 + (x * y) % 3 == 0,
                6 => ((x * y) % 2 + (x * y) % 3) % 2 == 0,
                7 => ((x + y) % 2 + (x * y) % 3) % 2 == 0,
                _ => false,
            };
            if invert {
                mods[y * size + x] = !mods[y * size + x];
            }
        }
    }
}

fn bch_format_bits_level_l(mask: u8) -> u16 {
    // Error correction Level L format indicator = 01
    let data: u16 = (0b01 << 3) | (mask as u16 & 0x7);
    let mut rem = data << 10;
    for i in (0..5).rev() {
        if (rem >> (i + 10)) & 1 != 0 {
            rem ^= 0x537 << i;
        }
    }
    ((data << 10) | rem) ^ 0x5412
}

fn draw_format_bits(size: usize, mask: u8, mods: &mut [bool]) {
    let bits = bch_format_bits_level_l(mask);
    // Bit 0 is LSB, bit 14 is MSB
    let bit = |i: usize| ((bits >> i) & 1) != 0;

    // Copy 1: around top-left finder
    for i in 0..=5 {
        mods[i * size + 8] = bit(i);
    }
    mods[7 * size + 8] = bit(6);
    mods[8 * size + 8] = bit(7);
    mods[8 * size + 7] = bit(8);
    for i in 9..15 {
        mods[8 * size + (14 - i)] = bit(i);
    }

    // Copy 2: top-right & bottom-left
    for i in 0..8 {
        mods[8 * size + (size - 1 - i)] = bit(i);
    }
    for i in 8..15 {
        mods[(size - 15 + i) * size + 8] = bit(i);
    }
    mods[(size - 8) * size + 8] = true;
}

fn draw_version_bits(version: usize, size: usize, mods: &mut [bool]) {
    let mut rem = (version as u32) << 12;
    for i in (0..6).rev() {
        if (rem >> (i + 12)) & 1 != 0 {
            rem ^= 0x1F25 << i;
        }
    }
    let bits = ((version as u32) << 12) | rem;
    for i in 0..18 {
        let dark = ((bits >> i) & 1) != 0;
        let a = size - 11 + (i % 3);
        let b = i / 3;
        mods[b * size + a] = dark;
        mods[a * size + b] = dark;
    }
}

fn penalty_score(size: usize, mods: &[bool]) -> u32 {
    let mut score = 0u32;
    // Rule 1: runs of >= 5 same-color modules in rows & cols
    for y in 0..size {
        let mut run_color = mods[y * size];
        let mut run_len = 1u32;
        for x in 1..size {
            let c = mods[y * size + x];
            if c == run_color {
                run_len += 1;
                if run_len == 5 {
                    score += 3;
                } else if run_len > 5 {
                    score += 1;
                }
            } else {
                run_color = c;
                run_len = 1;
            }
        }
    }
    for x in 0..size {
        let mut run_color = mods[x];
        let mut run_len = 1u32;
        for y in 1..size {
            let c = mods[y * size + x];
            if c == run_color {
                run_len += 1;
                if run_len == 5 {
                    score += 3;
                } else if run_len > 5 {
                    score += 1;
                }
            } else {
                run_color = c;
                run_len = 1;
            }
        }
    }
    // Rule 2: 2x2 solid blocks
    for y in 0..size - 1 {
        for x in 0..size - 1 {
            let c = mods[y * size + x];
            if c == mods[y * size + x + 1]
                && c == mods[(y + 1) * size + x]
                && c == mods[(y + 1) * size + x + 1]
            {
                score += 3;
            }
        }
    }
    // Rule 4: dark/light balance
    let dark = mods.iter().filter(|&&b| b).count();
    let total = size * size;
    let pct = (dark * 100) / total;
    let k = pct.abs_diff(50) / 5;
    score += (k as u32) * 10;
    score
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_iso_18004_reed_solomon_and_bch_known_answer_vectors() {
        // Published ISO/IEC 18004 Annex I Version 1-M ("HELLO WORLD") RS(26, 16) test vector
        let data = [32, 91, 11, 120, 209, 114, 220, 77, 67, 64, 236, 17, 236, 17, 236, 17];
        let expected_ec = vec![196, 35, 39, 119, 235, 215, 231, 226, 93, 23];
        assert_eq!(rs_remainder(&data, 10), expected_ec);

        // Published ISO/IEC 18004 Annex C Table C.1 Level-L format strings (masks 0..=7)
        let iso_fmt_l: [u16; 8] = [0x77C4, 0x72F3, 0x7DAA, 0x789D, 0x662F, 0x6318, 0x6C41, 0x6976];
        for (mask, &expected) in iso_fmt_l.iter().enumerate() {
            assert_eq!(bch_format_bits_level_l(mask as u8), expected);
        }
    }

    #[test]
    fn encodes_and_roundtrip_verifies_short_identity_and_multigroup_qr_matrices() {
        let payloads = [
            "HELLO",
            "https://s3-hive.local",
            "s3fly://identity?v=1&n=Samarth&p=amber-cedar-falcon-glacier-harbor-indigo-jasper-kestrel-lantern-meadow-nectar-obsidian-pebble-quartz-river-solstice",
            "s3fly://identity?v=1&n=Samarth%20Family%20MacBook%20Pro%20Studio%20Home%20Vault%20Backup%202026&p=amber-cedar-falcon-glacier-harbor-indigo-jasper-kestrel-lantern-meadow-nectar-obsidian-pebble-quartz-river-solstice-extra-padding-for-version-10-two-group-interleaving-test",
        ];

        for payload in payloads {
            let m = QrMatrix::encode_bytes(payload.as_bytes()).unwrap();
            let size = m.size;
            assert_eq!(size, 17 + 4 * m.version);
            // Top-left, top-right, bottom-left finder centers & dark module
            assert!(m.get(3, 3));
            assert!(m.get(size - 4, 3));
            assert!(m.get(3, size - 4));
            assert!(m.get(8, size - 8));

            // Read both format copies and verify identical valid Level-L BCH string
            let mut fmt1 = 0u16;
            for i in 0..=5 {
                if m.get(8, i) { fmt1 |= 1 << i; }
            }
            if m.get(8, 7) { fmt1 |= 1 << 6; }
            if m.get(8, 8) { fmt1 |= 1 << 7; }
            if m.get(7, 8) { fmt1 |= 1 << 8; }
            for i in 9..15 {
                if m.get(14 - i, 8) { fmt1 |= 1 << i; }
            }
            let mut fmt2 = 0u16;
            for i in 0..8 {
                if m.get(size - 1 - i, 8) { fmt2 |= 1 << i; }
            }
            for i in 8..15 {
                if m.get(8, size - 15 + i) { fmt2 |= 1 << i; }
            }
            assert_eq!(fmt1, fmt2);
            let mask = (0u8..8)
                .find(|&mk| bch_format_bits_level_l(mk) == fmt1)
                .expect("valid Level-L format string");

            // Unmask & reconstruct codewords, check every RS block syndrome == 0, decode exact UTF-8 bytes
            let mut dummy = vec![false; size * size];
            let mut is_func = vec![false; size * size];
            draw_function_patterns(m.version, size, &mut dummy, &mut is_func);
            let mut unmasked = m.modules.clone();
            apply_mask(size, mask, &mut unmasked, &is_func);

            let mut bits = Vec::new();
            let mut right = (size as isize) - 1;
            let mut upward = true;
            while right >= 1 {
                if right == 6 {
                    right -= 1;
                }
                for vert in 0..size {
                    let y = if upward { size - 1 - vert } else { vert };
                    for j in 0..2 {
                        let x = (right - j as isize) as usize;
                        if !is_func[y * size + x] {
                            bits.push(if unmasked[y * size + x] { 1u8 } else { 0u8 });
                        }
                    }
                }
                upward = !upward;
                right -= 2;
            }
            let cw: Vec<u8> = bits
                .chunks_exact(8)
                .map(|c| c.iter().fold(0u8, |acc, &b| (acc << 1) | b))
                .collect();

            let spec = SPECS_L[m.version - 1];
            let n_blocks = spec.g1_blocks + spec.g2_blocks;
            let mut data_blocks: Vec<Vec<u8>> = vec![Vec::new(); n_blocks];
            let mut ec_blocks: Vec<Vec<u8>> = vec![Vec::new(); n_blocks];
            let mut idx = 0usize;
            let max_d = spec.g1_data_cw.max(spec.g2_data_cw);
            for i in 0..max_d {
                for (b, block) in data_blocks.iter_mut().enumerate().take(n_blocks) {
                    let limit = if b < spec.g1_blocks { spec.g1_data_cw } else { spec.g2_data_cw };
                    if i < limit {
                        block.push(cw[idx]);
                        idx += 1;
                    }
                }
            }
            for _ in 0..spec.ec_per_block {
                for block in ec_blocks.iter_mut().take(n_blocks) {
                    block.push(cw[idx]);
                    idx += 1;
                }
            }
            for b in 0..n_blocks {
                let mut poly = data_blocks[b].clone();
                poly.extend_from_slice(&ec_blocks[b]);
                let mut root = 1u8;
                for _ in 0..spec.ec_per_block {
                    let mut syndrome = 0u8;
                    for &coeff in &poly {
                        syndrome = gf_mul(syndrome, root) ^ coeff;
                    }
                    assert_eq!(syndrome, 0, "RS syndrome must be zero for V{} block {}", m.version, b);
                    root = gf_mul(root, 0x02);
                }
            }

            let all_data: Vec<u8> = data_blocks.into_iter().flatten().collect();
            let mut dbits = Vec::with_capacity(all_data.len() * 8);
            for byte in all_data {
                for k in (0..8).rev() {
                    dbits.push((byte >> k) & 1);
                }
            }
            let mode = (dbits[0] << 3) | (dbits[1] << 2) | (dbits[2] << 1) | dbits[3];
            assert_eq!(mode, 0b0100);
            let clen_bits = if m.version <= 9 { 8 } else { 16 };
            let mut len = 0usize;
            for i in 0..clen_bits {
                len = (len << 1) | (dbits[4 + i] as usize);
            }
            let mut decoded = Vec::with_capacity(len);
            let start = 4 + clen_bits;
            for k in 0..len {
                let mut byte = 0u8;
                for j in 0..8 {
                    byte = (byte << 1) | dbits[start + k * 8 + j];
                }
                decoded.push(byte);
            }
            assert_eq!(std::str::from_utf8(&decoded).unwrap(), payload);

            let svg = m.to_svg(220);
            assert!(svg.starts_with("<svg"));
            assert!(svg.contains("</svg>"));
        }
    }
}
