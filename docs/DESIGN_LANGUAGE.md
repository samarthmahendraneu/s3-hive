# S3-Fly Design Language — **Aero Hive 3D**

> *Spatial warmth of Apple Arcade · Structural calm of MongoDB Compass · Velvet dark craft & 3D isometric iconography of JetBrains Toolbox — rendered natively at 120 FPS on Apple Metal via Rust + GPUI.*

---

## 1. Design Philosophy & Visual Synthesis

S3-Fly serves two audiences in one seamless macOS application (toggled by the **Simple ↔ Pro / Tech** mode knob):
- **Simple Mode** feels like an effortless, warm personal cloud powered by a living 3D honeycomb organism.
- **Pro / Tech Mode** transforms into an authoritative distributed-systems workbench with zero visual clutter.

Every surface, icon, and motion borrows deliberately from three design benchmarks:

| Inspiration Source | Principle Adopted in **Aero Hive 3D** |
|---|---|
| **Apple Arcade / macOS Spatial UI** | Centered **floating translucent glass pill navigation**, atmospheric violet-to-amber aurora horizon backdrop, **3D perspective floor grid**, sculpted floating 3D hero stage, clean horizontal category/action pills, and generous rounded card geometry (`14–18px`). |
| **JetBrains Toolbox** | **Velvet cosmic-plum dark surfaces** (never dead flat gray), **3D isometric shaded cube brand mark**, **layered stacked-card 3D icons** with luminous vibrant edges and crisp dark front faces, clean underline tab states, and warm amber contextual alert banners. |
| **MongoDB Compass** | **Extreme layout clarity & breathing room**, clean collapsible left Spaces/Connections rail with instant `+ New` creation, bespoke **layered vector hero illustrations** on empty/upload stages, and crystal-clear primary CTAs. |

---

## 2. Color & Lighting Token System

Instead of lifeless monochrome grays, Aero Hive 3D uses a **deep cosmic velvet-obsidian ladder** lifted by a subtle top aurora atmosphere and warm honey-gold / electric-indigo accents.

### 2.1 Surface Elevation Ladder
| Token | Hex | Role |
|---|---|---|
| `VOID_BASE` | `#0b0a12` | Deepest window abyss & 3D canvas floor |
| `SURFACE_RAIL` | `#100f1b` | Left Spaces/Groups sidebar with velvet undertone |
| `SURFACE_CANVAS` | `#12111f` | Main scrollable stage background |
| `SURFACE_CARD` | `#181728` | Primary content cards (`14px` radius + specular hairline border) |
| `SURFACE_ELEVATED` | `#211f35` | Raised pills, segmented controls, hover states |
| `SURFACE_GLASS_NAV` | `rgba(34, 31, 56, 0.82)` | Floating top Apple-style glass navigation capsule |
| `SURFACE_WELL` | `#0e0d18` | Recessed code blocks, dropzone wells, progress tracks |

### 2.2 Hairline Rim Borders & Shadows
| Token | Value | Role |
|---|---|---|
| `RIM_SUBTLE` | `rgba(255, 255, 255, 0.07)` | Soft specular card edge (replaces harsh black lines) |
| `RIM_MEDIUM` | `rgba(255, 255, 255, 0.13)` | Floating glass nav pill & interactive button rims |
| `RIM_ACTIVE_GOLD` | `rgba(251, 191, 36, 0.45)` | Active Simple mode / Hive gold focus ring |
| `RIM_ACTIVE_INDIGO` | `rgba(99, 102, 241, 0.55)` | Active Pro/Tech mode / primary focus ring |
| `SHADOW_FLOAT` | `0 12px 32px rgba(0, 0, 0, 0.48)` | Floating top nav pill & elevated 3D hero stages |
| `SHADOW_CARD` | `0 6px 20px rgba(0, 0, 0, 0.30)` | Standard card ambient occlusion lift |

### 2.3 Atmospheric Aurora Backdrop (GPU Painted)
Behind hero stages (the top header wash, Upload Stage, and Live 3D Hive Colony):
- Soft radial violet nebula (`#5b21b6` at 22% opacity, upper-left)
- Warm magenta-rose mid-horizon bloom (`#9d174d` at 14% opacity, center)
- Warm honey-amber hive glow (`#d97706` at 16% opacity, upper-right / center-horizon)
- Smooth fade into `#0b0a12` vanishing grid floor.

### 2.4 Ink & Semantic Palette
| Token | Hex | Contrast Target |
|---|---|---|
| `INK_PRIMARY` | `#f5f6fa` | >= 14:1 crisp titles, filenames, active labels |
| `INK_SECONDARY` | `#b2b4c8` | >= 7:1 readable descriptions & metadata |
| `INK_MUTED` | `#747792` | Section labels, timestamps, subtle counters |
| `ACCENT_BLUE` | `#4f7cff` (hover `#3d68eb`) | JetBrains-inspired crisp primary action buttons (`Upload`, `Create`, `Sync`) |
| `ACCENT_HONEY` | `#fbbf24` | Living hive gold, bees, active Simple mode |
| `ACCENT_EMERALD` | `#34d399` | Healthy cells, protected files, 100% seeding |
| `ACCENT_CYAN` | `#38bdf8` | Macrophage healer bees, network/torrent links |
| `ACCENT_VIOLET` | `#c084fc` | AI Cortex, Immune Quarantine cages |
| `ACCENT_ROSE` | `#fb7185` | Offline cells, destructive chaos drills, errors |

---

## 3. Typography & Layout Invariants (Anti-Clipping Rules)

1. **Clear Type Scale**:
   - **Hero Title**: `20px` Bold (`-0.02em` feel) — view headlines & empty-state welcomes
   - **Section / Card Heading**: `14px` SemiBold — card headers, group names, filenames
   - **Body / Controls**: `13px` Regular/Medium — descriptions, buttons, sidebar items
   - **Micro Metadata**: `11.5px` Medium — chips, sizes, hashes, timestamps (never unreadable dim gray)
2. **Strict Flexbox Wrapping Law (Zero Overflow)**:
   - Every `flex_1()` card, column, or text wrapper **MUST** declare `.min_w_0()` and `.overflow_hidden()` so long strings wrap cleanly onto multiple lines instead of pushing past card edges or window boundaries.
   - Multi-column rows (`2-up` mode cards, `3-up` KPI tiles, `2-up` host cards) always constrain each column with `flex_1().min_w_0()`.
3. **Generous Spatial Rhythm**:
   - Main canvas padding: `24px–28px` horizontal, `20px` vertical; `18px–20px` gap between major bands.
   - Card internal padding: `18px–20px`; rounded `14px` corners; `48–52px` file list rows.

---

## 4. 3D Elements & Procedural Metal GPU Visual Grammar

All 3D artwork is rendered natively on Apple Metal at **60–120 FPS** via `gpui::canvas` + `PathBuilder` — zero raster PNG bloat, crisp on Retina displays at every scale.

### 4.1 3D Isometric Brand Cube (`icons_3d::render_3d_hive_cube`)
- Inspired by JetBrains Toolbox's 3D isometric cube mark:
  - **Top diamond face**: luminous warm honey-gold (`#fde047` -> `#f59e0b`)
  - **Left shaded face**: vibrant sunset magenta-amber (`#f97316`)
  - **Right deep face**: rich cosmic obsidian (`#18152b`) with glowing golden specular ridge
  - Subtle animated breathing shimmer along the top edges.

### 4.2 3D Stacked-Card File & Group Icons (`icons_3d::render_3d_layered_icon`)
- Inspired by JetBrains Toolbox's stacked product cards (PyCharm / All Products Pack):
  - **Back tilted/offset luminous plate** (colored by file/entity category: purple for `IMG`, rose-orange for `VID`, red-amber for `PDF`, emerald-cyan for `TXT`, blue-violet for `DAT`, honey-gold for `GRP`)
  - **Mid offset glow plate**
  - **Crisp dark obsidian front rounded card (`#11101d`)** with bold white typographic monogram (`IMG`, `PDF`, `RS`, `ZIP`, etc.) and clean `1px` specular rim.

### 4.3 3D Floating Upload Cloud-Prism Sculpture (`icons_3d::render_3d_upload_prism`)
- Inspired by MongoDB Compass's clean vector hero + Apple Arcade's floating 3D focal art:
  - An **isometric floating glass-and-gold hexagonal vault prism** hovering gently (`sin(t * 2.2)`) over an elliptical ground shadow, orbited by **2 tiny shimmering golden bees** and a crisp upward arrow emblem inside the dropzone.

### 4.4 3D Perspective Floor Grid + Extruded 3D Honeycomb Colony (`hive_canvas.rs`)
- Inspired directly by **Apple Arcade's 3D perspective horizon grid + floating characters**:
  - **Aurora Horizon Sky**: layered translucent violet, magenta, and warm honey radial blooms at the top third of the canvas.
  - **3D Perspective Vanishing-Point Floor**: true perspective-projected grid lines converging toward a distant horizon point `(center_x, horizon_y)`, fading smoothly into the dark horizon so the entire hive sits in palpable 3D depth!
  - **3D Extruded Hexagonal Prism Cells**:
    - Every host in the cluster is rendered as a **true 3D hexagonal column** projected in isometric perspective (`y_scale = 0.56` foreshortening):
      - Cast dark shadow hex on the 3D floor below;
      - **Three visible vertical 3D side facets** (left warm-lit, center mid-tone, right deep shadow) whose vertical height (`extrude_h`) rises dynamically with stored shards & traffic!
      - **Bright lit top hexagonal cap** with glowing inner honey cell fill and emerald/gold core crystal;
      - **Offline hosts** collapse into sunken dark fractured prisms with rose-red rim pulses;
      - **Quarantined hosts** are surrounded by an elevated rotating 3D violet containment cage.
  - **3D Depth-Sorted Animated Bees with Floor Shadows**:
    - Bees fly along smooth 3D curves `(x, y, altitude)` with perspective scale & depth sorting.
    - Each bee projects a **soft dark elliptical shadow onto the 3D floor grid directly below it**, visually selling flight altitude and motion!
    - Shaded golden abdomen with glossy white highlight, crisp dark stripes, 26 Hz fluttering translucent wings, delicate antennae, and luminous golden/cyan pollen wakes.

---

## 5. Component Specifications

1. **Top Unified Titlebar & Floating Glass Navigation Pill (`60px` height)**:
   - Left (`pl: 84px` to clear macOS traffic lights): 3D Isometric Cube logo + `S3-Fly` wordmark.
   - Center: **Floating Glass Capsule Pill** (`Files` | `Groups` | `Hive 3D` | ... | `Settings`) with soft translucent active pill highlight.
   - Right: Tactile `Simple / Pro` quick badge + single crisp primary CTA button (`↑ Upload Files`, `+ New Group`, etc.).
2. **Sleek Left Spaces Rail (`228px`, velvet obsidian `#100f1b`)**:
   - Clean `SPACES` list (each row shows a miniature glowing hex dot, name, and file count pill) + `+ New` button.
   - `SWARM GROUPS` quick jump list showing active BitTorrent groups & device counts.
   - Compact bottom Hive Status card showing live cell health (`10/10 cells online`) + active mode.
3. **Hero Upload Dropzone Card (Files View)**:
   - Features the **3D Floating Vault Prism** illustration on the left, crisp bold title + calm subtitle (strictly wrapped inside `min_w_0()`), and tactile **`Choose Files`** glass button on the right. Dragging files from Finder anywhere onto the window uploads asynchronously with a smooth **Live Transfer Progress Bar**.
4. **File Rows**:
   - `52px` spacious height, **3D Stacked-Card Icon** (`36x36`) on left, crisp filename (`14px`) + clean subtitle, aligned size column, soft translucent `Protected` / `10 shards` badge, and clean glass action buttons (`Download`, `Share`, `Verify` in Pro mode, `×`).
5. **Settings & Mode Knob**:
   - Tactile sliding **Simple ↔ Pro / Tech** knob + strictly non-overflowing (`min_w_0`) 2-up mode comparison cards with warm gold highlight for Simple and electric indigo highlight for Pro/Tech, followed by clean grouped protection switches (Version History, Encryption, Ransomware Shield).

---

## 6. Web UI

Sections 1 to 5 describe the desktop app. The web UI (`crates/s3-fly-server/src/web_ui.html`) follows its own, simpler rules.

- **One app for everyone.** Files, Photos, Sharing, Backup and Settings. Engineering pages appear only after **Advanced tools** is switched on in Settings. Each job has one place.
- **A filled honey cell means "a computer holds your files".** An outlined cell is a computer without them, and a dotted cell is offline or missing. Honey is used for nothing else, so it can be trusted at a glance.
- **Blue is for actions.** One filled blue button per area. Red is only for deleting and failures.
- **Lines and space before boxes.** Lists use hairlines. A tinted block marks one thing worth noticing on a page.
- **Plain words.** Drive (group), section (bucket), guest link (Pollinator pass), piece (shard). Say what happened and what to do next. Never call a copy on the same computer a backup.
- **Pictures look like pictures.** Thumbnails are made in the browser and kept in memory only, because the server cannot read private files.
- **Type** is Figtree, served from the app (`src/fonts`, SIL Open Font License), so the page never contacts another site.
- **Theme** follows the device until the person picks one. Text contrast is at least 4.5:1 in both themes.
- **Phones** get the same five places in a bottom bar.

`tests/web-ui` checks the main flows and runs an accessibility scan on every page in both themes.
