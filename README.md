<p align="center">
  <img src="assets/banner.svg" alt="Kalab: Instant native pure-Rust photo editor" width="100%">
</p>

<p align="center">
  <img src="https://img.shields.io/badge/platform-Windows%2010%2F11%20%7C%20Linux%20Wayland-262626?style=flat-square&labelColor=0a0a0a" alt="Platform: Windows 10/11 | Linux Wayland">
  <img src="https://img.shields.io/badge/built%20with-Rust%20%C2%B7%20Win32%20%C2%B7%20Wayland-262626?style=flat-square&labelColor=0a0a0a" alt="Built with Rust · Win32 · Wayland">
  <img src="https://img.shields.io/badge/version-v0.2.0%20(M2)-e8262d?style=flat-square&labelColor=0a0a0a" alt="Version: v0.2.0 (M2)">
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-MIT-262626?style=flat-square&labelColor=0a0a0a" alt="License: MIT"></a>
</p>

<p align="center">
  <a href="#screenshots">Screenshots</a> ·
  <a href="#features">Features</a> ·
  <a href="#footprint">Footprint</a> ·
  <a href="#shortcuts">Shortcuts</a> ·
  <a href="#cli">CLI</a> ·
  <a href="#building">Building</a> ·
  <a href="docs/PRD.md">PRD</a> ·
  <a href="docs/ROADMAP.md">Roadmap</a>
</p>

---

Instant native non-destructive photo editor for **Windows** and **Linux (Wayland)** — **1.97 MiB**, 100% pure Rust, zero C dependencies, zero bloat.

Kalab = **Ka**rel + **lab** (photo darkroom & CIELAB perceptual color space). Same family as [Kavox](https://github.com/Aitemaa/Kavox), [Kadex](https://github.com/Aitemaa/Kadex), [Kapix](https://github.com/Aitemaa/Kapix), [Kalux](https://github.com/Aitemaa/Kalux), and [Karec](https://github.com/Aitemaa/Karec): the same warm neutral palette, hairline chrome, embedded Archivo typography, and single `#E8262D` accent, following your OS dark/light theme automatically.

## Screenshots

<p align="center">
  <img src="docs/screenshots/darkroom-dark.png" alt="Kalab Darkroom — Dark theme with Light panel, live RGB histogram, and interactive Before/After split wipe" width="100%">
</p>

<p align="center">
  <img src="docs/screenshots/curves-dark.png" alt="Kalab Tone Curves — Monotone cubic RGB point & parametric curves over live histogram" width="49%">
  <img src="docs/screenshots/grading-light.png" alt="Kalab 3-Way Color Grading Wheels — Light theme with Shadows, Midtones, Highlights & Global Oklab wheels" width="49%">
</p>

<p align="center">
  <img src="docs/screenshots/effects-filmstrip-dark.png" alt="Kalab Effects & Filmstrip — Post-Crop Vignette, Film Grain, and thumbnail filmstrip with ratings & flags" width="49%">
  <img src="docs/screenshots/presets-dark.png" alt="Kalab Presets & Copy/Paste — Curated starter presets, selective CopyMask, and user presets" width="49%">
</p>

<p align="center">
  <img src="docs/screenshots/color-hsl-light.png" alt="Kalab Color & 8-Band OkLCh HSL Mixer — Light theme" width="49%">
  <img src="docs/screenshots/lut-dark.png" alt="Kalab 3D LUT Profiles — Dark theme with Pre/Post placement and .cube export" width="49%">
</p>

## Features

Implemented through **v0.2.0 (M2 — Curves, Color Grading & Darkroom Workflow)**:

- **Scene-referred linear-`f32` engine:** Parallel multi-threaded fused Stage 5 color pipeline with compact `u8` source storage, 1600 px linear `f32` preview proxy, and 960 px fast-drag mip that refines automatically on pointer release.
- **Light & Tone Curves:** Exposure (`-5..+5 EV`), Contrast (0.18-pivot linear curve), Highlights, Shadows, Whites, Blacks, one-click Auto Tone, plus **Parametric & RGB Point Tone Curves** (Fritsch-Carlson zero-overshoot monotone cubic splines for Master / R / G / B over the live histogram with curve presets).
- **Color, 8-Band OkLCh HSL & 3-Way Color Grading:** Luminance-preserving White Balance (Temp / Tint), skin-protected Oklab Vibrance & Saturation, 8-band **HSL Mixer** & **B&W Mix**, plus **3-Way + Global Color Grading Wheels** (Shadows / Midtones / Highlights / Global Oklab tint & luminance, Blending, Balance, `Shift`/`Ctrl` axis locks).
- **`.cube` 3D LUT Profiles:** Pure-Rust `.cube` parser (17³ / 33³ / 65³) with tetrahedral interpolation, **Profile (Pre)** vs **Look (Post)** placement, `0..200%` Intensity, 4 built-in film profiles (*Kodak Warm*, *Fuji Cool*, *Matte Cinema*, *Noir Mono*), and **Export Edits as 33³ `.cube` LUT**.
- **Effects (Finishing):** Post-Crop **Vignette** (Amount, Midpoint, Roundness, Feather, Highlights protection) and deterministic resolution-independent multi-octave **Film Grain** (Amount, Size, Roughness).
- **Presets, Copy/Paste & Named Versions:** 6 curated starter presets (*Editorial Warm*, *Cinematic Teal*, *Portra Soft*, *Nordic Cool*, *Tri-X Mono*, *Vivid Alpine*), save/delete user `.kalab-preset.json` presets, **Copy/Paste Settings** (`Ctrl+Shift+C` / `Ctrl+Shift+V`) with selective 8-category `CopyMask`, and per-photo **Named Versions / Snapshots** with Original baseline compare & undoable restore.
- **Thumbnail Filmstrip & Batch Export:** Collapsible bottom Filmstrip (`F`) with decoded thumbnails, persisted 1–5 star ratings, Pick/Reject flags (`P`/`X`/`U`), `#E8262D` edited indicator dots, horizontal scroll, and **Batch Export** (`This Photo` / `All` / `Picked` in UI Export Modal + headless `--batch-export` CLI).
- **Non-Destructive Geometry & Inspection:** 90° rotate, flip, auto-scaled straighten (`-45°..+45°`), aspect presets, live 256-bin RGB histogram, clipping overlay (`J`), Before/After (`\`), Split Wipe (`Y`), cursor-anchored zoom, drag-coalescing Undo/Redo, and backwards-compatible v2 edit persistence (`$XDG_DATA_HOME/kalab/edits` / `%APPDATA%\kalab\edits`).
- **100% Pure-Rust Native Shells:**
  - **Linux (CachyOS / Niri):** Pure-Rust `wayrs-client` + `wayrs-protocols` + `rustix` over `$WAYLAND_DISPLAY`, double-buffered `wl_shm` (`memfd`), `xdg-decoration` `ServerSide`, `wp_fractional_scale_v1` + `wp_viewporter`, `wp_cursor_shape_v1`, `poll(2)` 0.0% idle loop, zero GUI `.so` dependencies (`ldd` links only `libc`, `libm`, `libgcc_s`).
  - **Windows 10/11:** Pure-Rust `windows-sys` Win32 shell, Per-Monitor DPI v2, DWM dark/light caption/border/text styling, `WM_SETTINGCHANGE` live theme sync, `SetDIBitsToDevice`, native Open/Save/Folder dialogs, and `WM_DROPFILES`.

Full specification: [docs/PRD.md](docs/PRD.md) · Upcoming milestones (Camera RAW, Texture/Clarity/Dehaze, Sharpening/NR, SIMD, Masking, Healing): [docs/ROADMAP.md](docs/ROADMAP.md).

## Footprint

Measured on Linux x86_64 (release build `v0.2.0`, 6 MP `3000×2000` photo, full M2 pipeline active — Light + Tone Curve + HSL + 3-Way Grading + 3D LUT + Vignette + Film Grain):

| Metric | **Kalab v0.2.0** | Target / Cap |
| :--- | :--- | :--- |
| **Stripped binary (Linux x64)** | **1.97 MiB** (`2,070,760 bytes`) | ≤ 4.5 MiB target / ≤ 8.0 MiB CI cap |
| **GUI shared libraries (`ldd`)** | **0** (`libc`, `libm`, `libgcc_s` only) | 0 (`libwayland`/`libX11`/`libgtk`/`libQt`) |
| **First preview render (1600×1067)** | **30.9–48.6 ms** | ≤ 150 ms |
| **RSS with 6 MP photo loaded** | **60.6 MiB** (`49.5 MiB` working buffers) | ≤ 240 MiB |
| **Fast-drag full M2 stack (Curve+HSL+Grading+LUT+FX)** | **61.1–90.6 ms** (960×640, scalar CPU) | Multi-core + SIMD pass in M3 |
| **Full-res 6 MP export (full M2 stack)** | **572.1–777.1 ms** | — |
| **Bake entire edit to 33³ `.cube` LUT** | **28.9–37.4 ms** | — |
| **Idle CPU / background daemons** | **0.0% / 0** (`poll(2)` / `GetMessageW`) | 0.0% / 0 |

## Shortcuts

| Shortcut | Action |
| :--- | :--- |
| `Ctrl+O` | Open photo (JPEG, PNG, WebP) |
| `Ctrl+E` | Export / Batch Export photo(s) (JPEG / PNG) |
| `Ctrl+L` | Load external `.cube` 3D LUT |
| `Ctrl+Shift+C` / `V` | Copy / Paste edit settings (using selective `CopyMask`) |
| `\` | Hold / toggle Before & After |
| `Y` | Toggle draggable Split Before/After wipe |
| `J` | Toggle Shadow / Highlight clipping overlay |
| `C` | Crop & Straighten panel |
| `R` / `H` | Rotate 90° CW / Flip Horizontal |
| `1`–`5` / `0` | Set 1–5 star rating / Clear rating (with `Shift`, or `P`/`X`/`U` for Pick/Reject/Unflag) |
| `F` | Toggle bottom Thumbnail Filmstrip |
| `Ctrl+Z` / `Ctrl+Shift+Z` | Undo / Redo (slider drags coalesce into one step) |
| `0` / `1` / `+` / `-` | Zoom Fit / 100% / Zoom In / Zoom Out |
| `Tab` | Toggle Inspector & Tool Rail (zen canvas) |
| `Left` / `Right` | Previous / Next photo in folder |
| `Double-click slider/wheel` | Reset control to default (`Shift`+drag for fine control / wheel hue lock) |
| `?` | Toggle keyboard shortcuts overlay |

## CLI

```bash
kalab [PATH]                                  # Open image or folder in native GUI
kalab --version                               # Print version
kalab --bench-startup <image|demo>            # JSON decode, proxy, first-preview & RSS timings
kalab --bench-pipeline <image|demo> [--lut f] # JSON full M2 pipeline + export + LUT bake timings
kalab --screenshot <image|demo> <out.png>     # Offscreen deterministic UI render
      [--panel light|curve|color|grading|lut|effects|presets|versions|crop|auto]
      [--light] [--split] [--filmstrip] [--preset <name>] [--lut-builtin warm|cool|matte|noir]
kalab --export <image|demo> -o <out>          # Headless single-photo CLI export
      [--recipe f.json] [--lut f.cube] [--lut-intensity 100] [--quality 92]
kalab --batch-export <dir> -o <out-dir>       # Headless batch folder export
      [--preset <name>] [--lut f.cube] [--picked-only] [--png|--jpeg] [--quality 92]
```

## Architecture

| Crate | Role |
| :--- | :--- |
| [`crates/kalab-core`](crates/kalab-core) | Zero-dependency domain model (`EditRecipe`, Fritsch-Carlson `MonotoneSpline` Tone Curves, 3-Way Grading & Effects params, `Preset` & `CopyMask`, `Lut3D` `.cube` parser/sampler/writer, `Palette::DARK`/`LIGHT`, linear sRGB / Oklab / OkLCh math, `UndoStack`, `Viewport`, storage policy) |
| [`crates/kalab-codec`](crates/kalab-codec) | Pure-Rust decode/encode (`zune-jpeg`, `png`, `image-webp`, `jpeg-encoder`, `kamadak-exif`), fast thumbnail decoder, v2 recipe/rating/version JSON, user presets & `.cube` I/O |
| [`crates/kalab-engine`](crates/kalab-engine) | Scene-referred linear-`f32` pipeline (Light, Tone Curves, Color, 8-band HSL, 3-Way Oklab Grading, 3D LUT, Post-Crop Vignette, Film Grain, Geometry, Histogram, Clipping, Export, 33³ `.cube` bake) |
| [`crates/kalab-ui`](crates/kalab-ui) | Shared pure-Rust darkroom layout, `tiny-skia` vector widgets (Tone Curve graph, HSV Grading Wheels, thumbnail Filmstrip, Presets, Versions, Export modal), `ab_glyph` Archivo text renderer, pointer/keyboard controller |
| [`crates/kalab-app`](crates/kalab-app) | Native Windows (Win32) & Linux (Wayland/Niri) window shells and CLI |

## Building

Requires Rust 1.88+ (edition 2024). Zero external C/system dev headers required.

```bash
cargo test --workspace
cargo build --release -p kalab-app   # → target/release/kalab(.exe)
./target/release/kalab --version
```

## Credits & License

- **License:** MIT — Ignatius Karel. See [LICENSE](LICENSE).
- **Typography:** Embedded subset of [Archivo](https://github.com/Omnibus-Type/Archivo) by Omnibus-Type, licensed under the SIL Open Font License 1.1 ([assets/fonts/OFL.txt](assets/fonts/OFL.txt)).
