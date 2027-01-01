# Enki Darkroom: Product Requirements Document

| | |
|---|---|
| **Product** | Enki Darkroom (`enki`, *formerly Kalab*) — instant native non-destructive photo editor (Lightroom Mobile depth for desktop) |
| **Family** | **K · A · R · E · L · I** suite: **K**lio Pad (notes), **A**rgus Snap (screenshot & OCR), **R**hea Reel (replay recorder), **E**nki Darkroom (photo editor), **L**yra Audio (voice & soundboard), **I**ris Loupe (image viewer) |
| **Owner** | Ignatius Karel |
| **Status** | v1.0.0 implemented. Windows hardware sign-off and the tagged release are open |
| **Date** | 2026-11-27 |
| **Language** | 100% Rust (native frontend & backend) |

---

## 0. Positioning & Suite Fit

**Enki Darkroom** (named after **Enki**, the Sumerian god of craft and creation — **E** in **K · A · R · E · L · I**) extends the suite (`Klio Pad`, `Argus Snap`, `Rhea Reel`, `Lyra Audio`, `Iris Loupe`) with a dedicated non-destructive photographic darkroom.

### Relationship with Iris Loupe
- **Iris Loupe** (`iris`) is the zero-wait **image viewer** (Windows Photos replacement): instant open, folder browsing, culling, and fast inspection.
- **Enki Darkroom** (`enki`) is the dedicated **non-destructive photo darkroom**: Lightroom Mobile-grade light, tone curve, HSL color mixer, 3-way color grading, local masks, detail/optics, presets, and high-quality export — without a bloated catalog or subscription.
- Both work standalone and integrate cleanly via CLI (`enki <path>`, allowing a future `E` → *"Edit in Enki"* handoff from Iris Loupe).

---

## 1. Summary

**Enki Darkroom** replaces Adobe Lightroom Desktop/Classic and heavy GTK/Electron photo editors with an instant, single-binary, 100% pure-Rust desktop darkroom for **Windows 10/11** and **Linux (Wayland / CachyOS + Niri)**. It brings the focused, uncluttered workflow and deep non-destructive editing toolkit of **Lightroom Mobile** (Light, Tone Curves, HSL Color Mixer, 3-Way Color Grading, Effects, Detail, Optics, Selective Masking, Healing, Presets, and Versions) to desktop hardware with 60 FPS slider responsiveness, zero mandatory catalog import, and zero background bloat.

The name comes from **Enki**, Sumerian god of craft, artistry, and creation, paired with **Darkroom** — a quiet, precision photographic darkroom built in the same warm-neutral aesthetic as the rest of the **K · A · R · E · L · I** suite. Compact in-app UI surfaces and the CLI use the short label **`Enki`** / **`enki`** so window chrome never feels crowded.

---

## 2. Problem & Competitive Baseline

Photographers and everyday creators who love **Lightroom Mobile's** clean, fast, focused editing UX face poor choices on desktop:

- **Adobe Lightroom / Lightroom Classic:** Requires Creative Cloud subscription + always-running background daemons (5–12 processes), ~2.5–4.0 GB disk footprint, 4–12 s cold start, 1.2–3.5 GB RAM on a single 24 MP photo, mandatory catalog ingestion, telemetry, and **zero Linux support**.
- **Darktable / RawTherapee:** Powerful open-source RAW engines, but weighed down by sprawling multi-panel GTK interfaces, 150–350 MB runtime installs, steep UX friction for quick edits, and sluggish startup on Wayland/Windows.
- **Web / Electron editors (Photopea, Polarr, Lightroom Web):** High memory overhead, slow file I/O, cloud/account friction, poor offline RAW handling, and non-native feel.

> **Baseline discipline:** All competitor metrics in §4 are community-reported estimates until verified locally. Measuring Darktable / incumbent cold start, private RAM, and install footprint on reference Windows 11 and CachyOS/Niri hardware is an explicit **M0 deliverable**.

---

## 3. Goals and Non-Goals

### Goals
1. **Lightroom Mobile depth, desktop precision:** Full non-destructive editing pipeline — Light, Parametric & Point Tone Curves, 8-band HSL Color Mixer, 3-Way Color Grading wheels, Texture/Clarity/Dehaze, Vignette/Grain, Sharpening & Noise Reduction, Optics, Crop/Geometry, Selective Masking, Healing, Presets/LUTs, and Edit History/Versions.
2. **60 FPS real-time interaction:** Dragging any tone, color, or curve control updates the canvas within **≤ 16 ms** via a dirty-tracked linear-`f32` preview proxy + multi-threaded SIMD pipeline.
3. **Instant, zero-catalog workflow:** Open any image or folder directly from the file manager, CLI, or drag-and-drop — no database import wizard. Non-destructive edits are stored transparently without ever mutating original files.
4. **100% pure Rust, native frontend & backend:** Single portable binary, zero C/C++ build dependencies, zero Electron/WebView2/GTK/Qt/winit/wgpu; native Win32 on Windows and pure-Rust Wayland (`wayrs-client`) on Linux/Niri.
5. **Consistent K · A · R · E · L · I suite UX:** Shared warm neutral tokens (`Palette::DARK` / `Palette::LIGHT`), Archivo typography, hairline framing, OS theme following, and `#E8262D` reserved strictly for 1–2 focal accents.
6. **Zero residue:** 0.0% idle CPU (`poll(2)` / Win32 message wait), zero background daemons after close, zero accounts, zero cloud sync, zero telemetry.

### Non-Goals (v1)
- **No cloud sync, Adobe ID, or user accounts.** All presets, edit histories, and files remain 100% local.
- **No mandatory DAM / SQLite media catalog** (folders, filmstrip, star ratings, and pick/reject flags are handled directly on disk/sidecar without database lock-in).
- **No generative AI / cloud inpainting / AI denoise models** (bloats binary by hundreds of megabytes and breaks the pure-Rust tiny-binary contract; classical algorithmic Spot Heal/Clone and edge-aware wavelet/bilateral Denoise are built in instead).
- **No layer-based compositing / Photoshop pixel painting / vector text design.** Enki Darkroom is a photographic darkroom, not a raster/vector illustration suite.
- **No video color grading or printing module in v1.**
- **No mobile (iOS/Android) or macOS build targets in v1** (architecture stays portable, but shipping targets are Windows 10/11 x64 and Linux Wayland x64).

---

## 4. Performance & Footprint Budgets

### Memory Math (24 MP / 6000×4000 Reference Photo)
Holding a full-resolution 24 MP image as uncompressed `f32` RGBA would cost `6000 × 4000 × 16 B = 384 MB` per intermediate buffer. To keep RAM tiny while maintaining full float32 precision:
- **Source tile store:** Decoded image is stored compactly as `u8` (8-bit JPEG/PNG = **~96 MB** for 24 MP) or `u16` (16-bit TIFF/RAW = **~144 MB** RGB), converted to linear `f32` on the fly per `256×256` tile.
- **Interactive preview proxy:** Downsampled once on load to fit ≤ 2048 px long edge in linear `f32` RGBA (**~44 MB**), plus a 1024 px fast-drag mip (**~11 MB**) when heavy spatial filters (Clarity/Dehaze) are dragged continuously.
- **Total working RAM for a 24 MP edit:** `~96–144 MB (source) + ~44 MB (proxy) + ~35 MB (DAG caches + UI)` ≈ **180–240 MB**.

### Hard Targets & CI Gates

| Metric | Lightroom Desktop (est.) | Darktable (est.) | **Enki Target (bare-metal)** | **CI Hard Cap** |
| :--- | :--- | :--- | :--- | :--- |
| **Release binary** | ~2.5–4.0 GB installed | ~200–350 MB installed | **≤ 4.5 MiB** (M1–M2) / **≤ 6.5 MiB** (w/ RAW) | **≤ 8.0 MiB** |
| **Private RAM (idle / empty)** | 400–800 MB | 180–300 MB | **≤ 24 MB** | — |
| **Private RAM (24 MP JPEG edit)** | 1.2–3.5 GB | 500–900 MB | **≤ 240 MB** | — |
| **Cold start → window visible** | 4,000–12,000 ms | 1,500–4,000 ms | **≤ 60 ms** | — |
| **Cold start → first preview (12 MP JPEG)** | 5,000–15,000 ms | 2,000–5,000 ms | **≤ 150 ms** | — |
| **Slider drag latency (tone/color proxy)** | 16–50 ms | 30–120 ms | **≤ 16 ms (60 FPS)** | — |
| **Slider drag latency (spatial Clarity/Dehaze)** | 30–80 ms | 50–200 ms | **≤ 25 ms p95** | — |
| **Full-res 24 MP JPEG export** | 1.5–4.0 s | 2.0–5.0 s | **≤ 1.5 s** (8-core CPU) | — |
| **Idle CPU / processes after close** | 1–5% / 5–12 daemons | 0–1% / 0 | **0.0% / 0 processes** | **0%** |

---

## 5. Functional Requirements

### 5.1 Editing Toolkit (Lightroom Mobile Parity Matrix)

| Category | Controls & Behavior | Target Milestone |
| :--- | :--- | :--- |
| **Auto** | One-click auto tone & white balance (percentile-based exposure/contrast/highlight/shadow/white/black solver) | M2 (v0.2) |
| **Crop & Geometry** | Aspect ratio presets (`Original`, `Free`, `1:1`, `4:5`, `3:2`, `16:9`, `2:3`), lock aspect, rotation dial (`-45°..+45°`), 90° rotate, H/V flip, rule-of-thirds / golden-ratio / grid overlay, Upright / manual perspective (Vertical, Horizontal, Aspect, Scale, X/Y offset) | M1 (crop/rotate/flip) · M4 (perspective) |
| **Light** | **Exposure** (`-5.0..+5.0 EV`), **Contrast** (`-100..+100`), **Highlights** (`-100..+100`), **Shadows** (`-100..+100`), **Whites** (`-100..+100`), **Blacks** (`-100..+100`) | M1 (v0.1 MVP) |
| **Tone Curve** | **Parametric Curve** (Highlights, Lights, Darks, Shadows + 3 split points) + **Point Curve** (monotone cubic spline for Master RGB, Red, Green, Blue; add/drag/delete control points; live histogram backdrop) | M2 (v0.2) |
| **Color** | **White Balance** (As Shot / Auto / Daylight / Cloudy / Shade / Tungsten / Fluorescent / Custom + Eyedropper), **Temp** (`-100..+100` / Kelvin for RAW), **Tint** (`-100..+100`), **Vibrance** (`-100..+100`), **Saturation** (`-100..+100`) | M1 (v0.1 MVP) |
| **Color Mixer (HSL)** | 8 perceptual color channels (**Red, Orange, Yellow, Green, Aqua, Blue, Purple, Magenta**) × **Hue / Saturation / Luminance** (`-100..+100`), plus **B&W Mix** toggle and on-canvas **Targeted Adjustment Tool (TAT)** drag | M2 (v0.2) |
| **Color Grading** | 3-Way interactive color wheels (**Shadows, Midtones, Highlights**) + **Global** wheel (Hue, Saturation, Luminance per wheel) + **Blending** (`0..100`) & **Balance** (`-100..+100`) | M2 (v0.2) |
| **Point Color** | Eyedropper-sampled target color with customizable Hue/Sat/Lum range & falloff for surgical color shifts | M5 (v0.5) |
| **Effects** | **Texture** (`-100..+100`), **Clarity** (`-100..+100`), **Dehaze** (`-100..+100`), **Vignette** (Amount, Midpoint, Feather, Roundness, Highlights), **Grain** (Amount, Size, Roughness) | M2 (Vignette/Grain) · M3 (Texture/Clarity/Dehaze) |
| **Detail** | **Sharpening** (Amount, Radius, Detail, Masking w/ `Alt`-preview mask), **Noise Reduction** (Luminance, Detail, Contrast), **Color Noise Reduction** (Color, Detail, Smoothness) | M3 (v0.3) |
| **Optics** | Remove Chromatic Aberration (lateral R/B radial shift + purple/green defringe), manual Lens Distortion (`-100..+100`) & Lens Vignette correction | M4 (v0.4) |
| **Masking (Selective)** | Unlimited named masks composed via **Add / Subtract / Intersect** from: **Linear Gradient**, **Radial Gradient**, **Brush** (Size, Feather, Flow, Erase), **Luminance Range**, **Color Range**. Each mask overrides Light, Color, Tone Curve, Effects, and Detail locally. Toggle red overlay (`O`). | M4 (v0.4) |
| **Healing / Spot** | Non-destructive **Heal** (seamless Poisson/gradient blend) and **Clone** brush/spot stamps with Size, Feather, Opacity, and draggable source patch | M5 (v0.5) |
| **Presets & LUTs** | Curated built-in starter presets, save/organize custom user presets (`.enki-preset.json`), live hover preview thumbnails, `.cube` 3D LUT import with Amount slider, Copy/Paste settings across photos (with selective category checkboxes) | M2 (Presets/Copy-Paste) · M3 (`.cube` LUTs) |
| **Versions & History** | Full non-destructive Undo/Redo stack (`Ctrl+Z` / `Ctrl+Shift+Z`), named **Versions / Snapshots** per photo, Reset Single Slider / Reset Panel / Reset All | M1 (Undo/Redo/Reset) · M2 (Named Versions) |
| **File & Batch Workflow** | Open single file or folder, collapsible **Filmstrip** with 1–5 star ratings + Pick/Reject flags + edited indicator dot, **Before/After** hold (`\`) & split-screen wipe (`Y`), live **RGB Histogram** with Shadow/Highlight clipping overlay (`J`), high-quality **Export** (JPEG/PNG/WebP/16-bit TIFF, resize long-edge, quality, ICC output sRGB/P3, EXIF preserve/strip, filename template, batch export) | M1 (Single open/export/Before-After/Histogram) · M2 (Filmstrip/Batch export) |
| **Camera RAW Support** | Pure-Rust RAW decoding (`.dng`, `.cr2`, `.cr3`, `.nef`, `.arw`, `.raf`, `.orf`, `.rw2`) with instant embedded-JPEG preview → async 14/16-bit linear demosaic + camera color matrices | M3 (v0.3) |

### 5.2 Keyboard Shortcuts

| Key | Action |
| :--- | :--- |
| `O` (no modal) / `Ctrl+O` | Open image or folder |
| `Ctrl+Shift+E` | Open Export dialog |
| `\` (hold or tap) | Toggle Before / After original comparison |
| `Y` | Toggle Split-screen Before / After wipe |
| `J` | Toggle Shadow (blue) & Highlight (red) clipping overlay |
| `C` | Crop & Straighten tool (`Enter` apply, `Esc` cancel) |
| `M` | Masking panel (`O` toggles mask overlay while masking) |
| `H` | Healing / Spot removal tool |
| `W` | White Balance eyedropper |
| `Space` + Drag | Pan zoomed canvas |
| `Ctrl+0` / `Z` | Fit to window / toggle 100% zoom |
| `Ctrl++` / `Ctrl+-` / Scroll | Zoom in / out (cursor-anchored) |
| `Ctrl+Z` / `Ctrl+Shift+Z` | Undo / Redo |
| `Ctrl+Shift+C` / `Ctrl+Shift+V` | Copy / Paste edit recipe |
| `Left` / `Right` | Previous / Next image in filmstrip |
| `1`–`5` / `0` | Set star rating / clear rating |
| `P` / `X` / `U` | Pick / Reject / Unflag |
| `F` | Toggle Filmstrip visibility |
| `Tab` | Toggle Inspector rail (distraction-free canvas) |
| `Shift+R` | Reset all edits (undoable) |
| `?` | Keyboard shortcuts overlay |
| `Esc` / `Ctrl+W` | Close active tool / Close window |

### 5.3 CLI & Automation Interface

```bash
enki [path...]                                     # Open image(s) or folder
enki --version                                     # Print version and build info
enki --bench-startup <image>                       # JSON cold-start, decode & RAM timings
enki --bench-pipeline <image> [--preset <file>]    # JSON per-stage proxy & full-res ms
enki --screenshot <image> <out.png> [--preset <file>] [--panel <name>] [--light]
                                                   # Deterministic offscreen UI screenshot
enki --export <image> -o <out> --recipe <file> [--quality 92] [--long-edge 2048]
                                                   # Headless CLI batch render
enki --mcp                                         # Agent tools over MCP (stdio)
enki --tool [<name> [<json>|-]] [-o <preview.jpg>] # One agent tool call, or the tool list
```

On Linux, override auto-detected GTK theme with `ENKI_THEME=dark` or `ENKI_THEME=light`.

---

## 6. Architecture (100% Pure Rust)

### 6.1 Workspace Layout

Rust Edition `2024`, `rust-version = "1.89"`, `resolver = "3"`.

```text
Enki Darkroom/
├── Cargo.toml
├── assets/
│   ├── icon.svg / icon.ico / banner.svg
│   └── fonts/ (Archivo subset + OFL.txt)
├── crates/
│   ├── enki-core/        # ZERO external deps: EditRecipe, MaskGraph, History, Palette,
│   │                     #   Actions, Keybindings, Crop/Geometry math, Color space math
│   ├── enki-codec/       # Pure-Rust decode/encode (JPEG, PNG, WebP, TIFF, EXIF, ICC,
│   │                     #   and M3 `rawler` camera RAW + embedded preview extraction)
│   ├── enki-engine/      # Pure-Rust linear-f32 tiled DAG renderer, SIMD kernels (AVX2/SSE4),
│   │                     #   worker pool, mip proxy cache, histogram, masking, healing, LUTs
│   ├── enki-ui/          # Pure-Rust native UI renderer (`tiny-skia` + `ab_glyph`/Archivo),
│   │                     #   layout engine, custom darkroom widgets (sliders, tone curve,
│   │                     #   color wheels, histogram, crop overlay, filmstrip, export modal)
│   └── enki-app/         # Thin binary entrypoint, CLI, native OS window & input backends:
│                         #   - Windows: Win32 (`windows-sys`) + DWM theme + DPI v2 + dialogs
│                         #   - Linux:   `wayrs-client` + `wayrs-protocols` + `rustix` (wl_shm,
│                         #              xdg-decoration ServerSide, fractional scale, poll loop)
├── packaging/
│   ├── windows/enki.iss
│   ├── linux/ (enki.desktop, install.sh)
│   ├── niri/enki.kdl
│   └── arch/PKGBUILD
└── docs/
    ├── PRD.md
    ├── ROADMAP.md
    └── screenshots/
```

### 6.2 Pure-Rust Dependency Policy (Enforced in CI)
- **Strictly forbidden:** `cc`, `cmake`, `pkg-config`, `wayland-sys`, `webview2`, `wry`, `tauri`, `winit`, `wgpu`, `gtk`, `qt`, `libraw-sys`, `lcms2-sys`.
- **Approved pure-Rust building blocks:**
  - Decode/Encode: `zune-jpeg`, `jpeg-encoder`, `png`, `image-webp`, `tiff`, `kamadak-exif`, `moxcms` (pure-Rust ICC color management), `rawler` (pure-Rust RAW, M3).
  - UI Rasterization: `tiny-skia` (SIMD software vector/compositor), `ab_glyph` or `fontdue` (pure-Rust font rasterization).
  - Serialization: `serde` + `serde_json` (for edit recipes, presets, config, benchmark JSON).
  - Parallelism & SIMD: `std::thread` scoped tile worker pool (zero Rayon bloat if unnecessary, or lightweight `rayon-core`), `std::arch::x86_64` runtime-detected AVX2/FMA/SSE4.1 hot loops with portable scalar fallback.
  - Platform OS bindings: `windows-sys` / `windows` (Win32) and `wayrs-client` + `wayrs-protocols` + `rustix` (Linux Wayland).
- **Linux dynamic library gate:** `ldd target/release/enki` must link **only** `libc`/`libm`/`libgcc_s` — zero `libwayland`, `libX11`, `libgtk`, `libQt`, or `libfontconfig`.

### 6.3 Color Science & Dirty-Tracked Render DAG

All image math runs in **scene-referred linear `f32` working space** (Linear Rec.2020 / Linear sRGB wide-gamut) to avoid clipping and hue shifts:

```text
[1. Source Tile / Proxy (u8/u16 → Linear f32)]
        │
        ▼ (cached until Optics/Crop changes)
[2. Optics & Geometry]  ── Distortion, CA radial shift, Perspective, Straighten, Crop, Flip
        │
        ▼ (cached until Heal stamps change)
[3. Healing / Clone]    ── Patch-based seamless Poisson/gradient heal & clone stamps
        │
        ▼ (cached until Denoise changes)
[4. Pre-Tone Detail]    ── Luminance & Chroma Noise Reduction (Oklab/YCbCr edge-aware)
        │
        ▼ (fast per-pixel SIMD fused pass — ~2–4 ms on 1.5 MP proxy!)
[5. Global Tone & Color]── Bradford/CAT16 WB (Temp/Tint)
                        → Exposure (2^EV w/ highlight rolloff) + Contrast (0.18-pivot log S)
                        → Edge-aware Highlights/Shadows + Whites/Blacks
                        → Parametric & Point Tone Curve (monotone Hermite 1D LUTs)
                        → Oklab Vibrance (skin-protected) + Saturation
                        → 8-Band HSL Color Mixer (smooth cosine hue weights)
                        → 3-Way + Global Color Grading (Shadows/Mid/High wheels + Balance)
        │
        ▼ (skipped when zero; cached when unchanged)
[6. Local Effects]      ── Texture (Laplacian mid-high), Clarity (guided local contrast), Dehaze (DCP)
        │
        ▼ (evaluated only for active masks)
[7. Masking Stack]      ── Linear / Radial / Brush / Luma-Range / Color-Range masks
                        → Add/Subtract/Intersect alpha → local Tone/Color/Effects/Detail blend
        │
        ▼
[8. Detail & Finishing] ── Unsharp Mask (Radius, Detail, Edge Masking)
                        → Post-crop Vignette + Procedural Film Grain + Optional 3D `.cube` LUT
        │
        ▼
[9. Display / Export]   ── Output ICC transform (sRGB / Display P3) + TPDF Dithering → sRGB u8 / 16-bit
                        → Simultaneous 256-bin RGB Histogram accumulation
```

**Why this hits 60 FPS on CPU:**
1. **Stage Fusion:** Stage 5 (WB, Exposure, Contrast, Curves, Vibrance, Saturation, HSL, Color Grading) fuses into a **single cache-coherent tile pass** over L1-resident `64×64` blocks using AVX2/SSE4.1 SIMD across all cores.
2. **Dirty-Stage Memoization:** Moving Exposure skips Stages 1–4 completely; moving Vignette or Grain skips Stages 1–7 completely and finishes in **< 2 ms**.
3. **Progressive Resolution:** While dragging a slider (`PointerDown`), the engine renders the 1024–2048 px proxy immediately (`≤ 16 ms`). On `PointerUp` (or zoom > 100%), a cancellable background job refines only the **visible viewport tiles** at native resolution.
4. **Startup Critical Path:** Window creation runs in parallel with initial file header + thumbnail/proxy decode; folder filmstrip scanning and preset thumbnail generation are strictly deferred until after the first frame is presented.

### 6.4 Non-Destructive Storage & Sidecars
- **Original images are NEVER overwritten.**
- Default edit recipes are stored in a clean per-user edit store keyed by `(blake3/xxhash64 prefix + filesize)` so photo directories stay uncluttered:
  - Windows: `%APPDATA%\enki\edits\` and `%APPDATA%\enki\presets\`
  - Linux: `$XDG_DATA_HOME/enki/edits/` and `$XDG_CONFIG_HOME/enki/config.toml`
- **Optional Sidecar Mode:** Users can enable `<photo>.enki.json` sidecars alongside photos (for portable folders/NAS sync) and export/import basic Lightroom `.xmp` develop tags (M5).

### 6.5 Safety & Release Profile
- `// SAFETY:` comment mandatory on every `unsafe` block (restricted to Win32 FFI, Wayland `mmap`, and SIMD intrinsics).
- Zero `.unwrap()` / `.expect()` on file I/O, image decoding, recipe parsing, or user input — corrupted or unsupported files display an in-window error card.
- Panics unwind instead of aborting, so a damaged file that trips a decoder shows an error card and never closes the app.
- Root `Cargo.toml` release profile (`opt-level = 3` also covers `enki-core`, `jpeg-encoder`, `tiny-skia`, and `zune-jpeg`):
  ```toml
  [profile.release]
  opt-level = "z"
  lto = "fat"
  codegen-units = 1
  strip = "symbols"

  # Full speed for the image math, JPEG, and drawing crates
  [profile.release.package.enki-engine]
  opt-level = 3
  ```

---

## 7. Design & UX Specification

### 7.1 Visual Design System (Exact K · A · R · E · L · I Suite Tokens)
Uses the shared `Palette::DARK` and `Palette::LIGHT` tokens verbatim (`#141414` bg / `#1B1B1B` panel / `#222222` surface / `#2B2B2B` line / `#F2F1EE` text / `#E8262D` brand red in dark; `#EFEEE9` bg / `#F8F7F4` panel / `#E4E3DE` surface / `#191919` text / `#E8262D` brand red in light), following the OS theme automatically (`AppsUseLightTheme` + `WM_SETTINGCHANGE` on Windows; `ENKI_THEME` → GTK `settings.ini` → dark default on Linux).

- **Canvas backdrop option:** Defaults to `bg` (`#141414` dark / `#EFEEE9` light), with a quick canvas-mat cycle (`Theme` / `18% Neutral Gray #2E2E2E` / `Black #0A0A0A`) for critical color grading in light mode.
- **Typography:** Embedded subset **Archivo** (`Archivo-Regular`, `Archivo-Medium`, `ArchivoSemiExpanded-SemiBold`, SIL OFL 1.1) for UI chrome + crisp tabular monospace numbers for slider readouts, EV stops, pixel dimensions, and EXIF metadata.
- **Icons:** Custom Lucide-style stroked geometric vectors on a `24×24` grid (`1.75 px` stroke, rounded caps/joins) rendered cleanly at any fractional DPI via `tiny-skia`.
- **Single red accent (`#E8262D`):** Reserved strictly for the active tool indicator bar, edited-photo dot in the filmstrip, highlight clipping warning, and destructive hover states. Color-semantic controls (Temp/Tint track gradients, HSL channel pills, Color Wheels) sit inside crisp 1 px `#2B2B2B` hairline containers so chrome remains 95%+ warm neutral.

### 7.2 Desktop Workspace Layout (Lightroom Mobile Clarity × Desktop Ergonomics)

```text
┌──────────────────────────────────────────────────────────────────────────────┐
│ [Enki]   IMG_4821.CR3 · 6000×4000 · 35mm f/1.8   [Fit ▾] [\] [Y] [↶][↷] [Export] │ 38px panel
├────────────────────────────────────────────────────────┬────────────────┬────┤
│                                                        │ [ RGB Histog ] │ Au │
│                                                        │ ────────────── │ Cr │
│                                                        │ LIGHT          │ Lt │← 44px
│                                                        │ Exposure  +0.45│ Co │  Tool
│                 LIVE PHOTO CANVAS                      │ ──────●─────── │ Fx │  Rail
│              (Pan, Zoom, Crop Overlay,                 │ Contrast   +12 │ Dt │  (red
│               Mask Brush, Before/After)                │ ─────●──────── │ Op │  bar on
│                                                        │ Highlights -48 │ Mk │  active)
│                                                        │ ───●────────── │ Hl │
│                                                        │ Shadows    +34 │ Pr │
│                                                        │ ───────●────── │ Vr │
│                                                        │ [Tone Curve ▸] │    │
├────────────────────────────────────────────────────────┴────────────────┴────┤
│ [ ▪ thumb ] [ ▪ thumb • ] [ ▪ ACTIVE • ] [ ▪ thumb ]   ★★★☆☆  [P][X]  12/48 │ 76px filmstrip
└──────────────────────────────────────────────────────────────────────────────┘
                    Canvas (flexible)                      312px Drawer
```

### 7.3 Precision Darkroom Widget Ergonomics
- **Sliders:** Bi-directional or uni-directional `2 px` hairline track with `12 px` circular thumb; drag for live 60 FPS update, `Shift+Drag` for `0.1×` fine precision, scroll wheel over slider for `±1` nudge, **double-click track or label to reset**, click numeric readout to type exact value.
- **Tone Curve:** `240×240` square with live luminance histogram backdrop, `4×4` hairline grid, `RGB / R / G / B` channel pills, click to insert node, drag out of bounds or right-click to delete.
- **Color Wheels:** Clean circular hue/sat wheels with luminance slider underneath, draggable control puck, `Shift` locks hue (saturation-only), `Ctrl` locks saturation (hue-only).
- **Interactive Canvas Tools:** Zoom-to-cursor scroll, Spacebar pan, on-canvas crop corner/edge handles + live rotation protractor dial, live brush cursor circle (`[` / `]` resize, `Shift+[` / `Shift+]` feather).

### 7.4 Brand Assets (`assets/icon.svg`, `assets/icon.ico`, `assets/banner.svg`)
- **Tile & Split `E`:** Suite-standard `1024×1024` `#222222` rounded tile (`rx="216"`) + bold geometric split white `E` (clean vertical spine, top/bottom bars, shortened split middle bar).
- **`#4A4A4A` domain motif:** A subtle diagonal S-tone-curve arc passing through the center node behind the `E`.
- **`#E8262D` focal mark at `(448.0, 512.0)`:** A crisp rounded diamond tone-curve control node nestled cleanly as the center node of the `E`.
- **`assets/banner.svg` (`1280×320`):** Suite-standard `#141414` rounded card (`rx="24"`), `165×165` Enki icon tile + grain-filtered geometric uppercase `ENKI` wordmark with matching red diamond inside the `E` + clean tracked editorial `DARKROOM` subtitle.

---

## 8. Packaging, Installers & Distribution

- **Windows 10/11 (x64):**
  - Inno Setup 6 per-user installer (`enki-<ver>-windows-x64-setup.exe`, `AppName=Enki Darkroom`) installing to `%LOCALAPPDATA%\Programs\Enki Darkroom` with no UAC prompt, Start Menu shortcut, optional Desktop shortcut, `"Open with Enki Darkroom"` for `.jpg`/`.jpeg`/`.png`/`.webp`/`.tif`/`.tiff`/`.dng`/`.cr2`/`.cr3`/`.nef`/`.arw`/`.raf`, clean uninstaller that preserves `%APPDATA%\enki`.
  - Standalone portable `enki.exe` + `.zip` + `SHA256SUMS-windows.txt`.
- **Linux (Wayland / CachyOS / Arch / Niri):**
  - `packaging/linux/enki.desktop` (`Name=Enki Darkroom`, `StartupWMClass=enki`, `MimeType=image/jpeg;image/png;image/webp;image/tiff;image/x-adobe-dng;...`).
  - `packaging/linux/install.sh` (installs `~/.local/bin/enki`, `.desktop`, scalable SVG icon, refreshes desktop/icon caches).
  - `packaging/niri/enki.kdl` (window rule matching `app-id=r#"^enki$"#`, clean tiling/maximize defaults).
  - `packaging/arch/PKGBUILD` for native Arch/CachyOS `makepkg -si`.
- **CI & Releases (`.github/workflows/ci.yml` & `release.yml`):**
  - Dual `windows-latest` + `ubuntu-latest` CI enforcing `rustfmt`, `clippy -D warnings`, `cargo test --workspace`, pure-Rust `cargo tree` gate, Linux `ldd` zero-GUI-lib gate, binary size cap, `--bench-startup`, `--bench-pipeline`, and `--screenshot` smoke checks.
  - Tagged `v*` releases auto-build Windows installer/portable + Linux tarball + SHA-256 sums into a draft GitHub Release.

---

## 9. Verification Plan & Quality Gates

1. **Color & Math Accuracy Tests (`enki-engine`):** Golden reference tests verifying exposure EV linearity (`+1.0 EV` doubles linear luminance), white balance gray-card neutrality, monotone curve non-overshoot, Oklab round-trip error `< 1e-5`, and proxy-vs-full-res PSNR consistency (`> 45 dB`).
2. **Performance Regression Benchmarks:** `--bench-startup` and `--bench-pipeline` JSON outputs run in CI and tracked against §4 budgets on real Windows 11 + CachyOS/Niri hardware.
3. **Deterministic Visual Testing:** `--screenshot` renders dark & light themes across core panels (`light`, `color-mixer`, `tone-curve`, `masking`) into `docs/screenshots/` and is visually verified before every release.
4. **Pure-Rust & Footprint Audit:** Automated CI gates block any C toolchain or forbidden GUI crate and enforce the `8 MiB` hard cap and `0` Linux GUI `.so` dependencies.
5. **Memory & Leak Check:** Repeated open/edit/close cycles across 50 images on both Windows and Linux verify bounded RAM and `0` lingering processes / `0.0%` idle CPU.
