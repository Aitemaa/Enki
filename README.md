<p align="center">
  <img src="assets/banner.svg" alt="Enki Darkroom: Instant native pure-Rust photo editor" width="100%">
</p>

<p align="center">
  <img src="https://img.shields.io/badge/platform-Windows%2010%2F11%20%7C%20Linux%20Wayland-262626?style=flat-square&labelColor=0a0a0a" alt="Platform: Windows 10/11 | Linux Wayland">
  <img src="https://img.shields.io/badge/built%20with-Rust%20%C2%B7%20Win32%20%C2%B7%20Wayland-262626?style=flat-square&labelColor=0a0a0a" alt="Built with Rust · Win32 · Wayland">
  <img src="https://img.shields.io/badge/version-v0.1.0%20(M1)-e8262d?style=flat-square&labelColor=0a0a0a" alt="Version: v0.1.0 (M1)">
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

Instant native non-destructive photo editor for **Windows** and **Linux (Wayland)** — **1.8 MiB**, 100% pure Rust, zero C dependencies, zero bloat.

**Enki Darkroom** (*formerly Kalab*) is named after **Enki**, the Sumerian god of craft and creation, and represents the **E** in the **K · A · R · E · L · I** native desktop suite alongside [Klio Pad](https://github.com/Aitemaa/Kadex), [Argus Snap](https://github.com/Aitemaa/Kapix), [Rhea Reel](https://github.com/Aitemaa/Karec), [Lyra Audio](https://github.com/Aitemaa/Kavox), and [Iris Loupe](https://github.com/Aitemaa/Kalux): the same warm neutral palette, hairline chrome, embedded Archivo typography, and single `#E8262D` accent, following your OS dark/light theme automatically.

## Screenshots

<p align="center">
  <img src="docs/screenshots/darkroom-dark.png" alt="Enki Darkroom — Dark theme with Light panel, live RGB histogram, and interactive Before/After split wipe" width="100%">
</p>

<p align="center">
  <img src="docs/screenshots/color-hsl-light.png" alt="Enki Darkroom Color & 8-Band OkLCh HSL Mixer — Light theme" width="49%">
  <img src="docs/screenshots/lut-dark.png" alt="Enki Darkroom 3D LUT Profiles — Dark theme with Pre/Post placement and .cube export" width="49%">
</p>

## Features

Implemented in **v0.1.0 (M1 — Core Darkroom MVP + HSL & 3D LUTs)**:

- **Scene-referred linear-`f32` engine:** Parallel multi-threaded fused Stage 5 color pipeline with compact `u8` source storage, 1600 px linear `f32` preview proxy, and 960 px fast-drag mip that refines automatically on pointer release.
- **Light & Tone:** Exposure (`-5..+5 EV`), Contrast (0.18-pivot linear curve), Highlights, Shadows, Whites, Blacks, plus one-click Auto Tone.
- **Color & 8-Band OkLCh HSL Mixer:** Luminance-preserving White Balance (Temp / Tint), skin-protected Oklab Vibrance, Saturation, per-band **Hue / Saturation / Luminance** across 8 perceptual bands (Red, Orange, Yellow, Green, Aqua, Blue, Purple, Magenta), and one-click **B&W Mix**.
- **`.cube` 3D LUT Profiles:** Pure-Rust `.cube` parser (17³ / 33³ / 65³) with tetrahedral interpolation, **Profile (Pre)** vs **Look (Post)** placement, `0..200%` Intensity, 4 built-in film profiles (*Kodak Warm*, *Fuji Cool*, *Matte Cinema*, *Noir Mono*), and **Export Edits as 33³ `.cube` LUT**.
- **Non-Destructive Geometry:** 90° rotate, horizontal/vertical flip, auto-scaled straighten (`-45°..+45°`), aspect-ratio presets (`Original`, `1:1`, `4:3`, `3:2`, `16:9`, `4:5`, `9:16`), and rule-of-thirds overlay.
- **Darkroom Inspection:** Live 256-bin RGB histogram, shadow/highlight clipping overlay (`J`), instant Before/After toggle (`\`), draggable Split Wipe (`Y`), cursor-anchored zoom (`Fit`, `100%`, `200%`), drag-coalescing Undo/Redo (`Ctrl+Z` / `Ctrl+Shift+Z`), and non-destructive per-user recipe persistence (`$XDG_DATA_HOME/enki/edits` / `%APPDATA%\enki\edits`).
- **100% Pure-Rust Native Shells:**
  - **Linux (CachyOS / Niri):** Pure-Rust `wayrs-client` + `wayrs-protocols` + `rustix` over `$WAYLAND_DISPLAY`, double-buffered `wl_shm` (`memfd`), `xdg-decoration` `ServerSide`, `wp_fractional_scale_v1` + `wp_viewporter`, `wp_cursor_shape_v1`, `poll(2)` 0.0% idle loop, zero GUI `.so` dependencies (`ldd` links only `libc`, `libm`, `libgcc_s`).
  - **Windows 10/11:** Pure-Rust `windows-sys` Win32 shell, Per-Monitor DPI v2, DWM dark/light caption/border/text styling, `WM_SETTINGCHANGE` live theme sync, `SetDIBitsToDevice`, native Open/Save dialogs, and `WM_DROPFILES`.

Full specification: [docs/PRD.md](docs/PRD.md) · Upcoming milestones (Tone Curves, 3-Way Grading, Camera RAW, Masking, Healing): [docs/ROADMAP.md](docs/ROADMAP.md).

## Footprint

Measured on Linux x86_64 (Intel Core i7-1270P, release build `v0.1.0`, real 6 MP `3000×2000` JPEG):

| Metric | **Enki Darkroom v0.1.0** | Target / Cap |
| :--- | :--- | :--- |
| **Stripped binary (Linux x64)** | **1.81 MiB** (`1,898,160 bytes`) | ≤ 4.5 MiB target / ≤ 8.0 MiB CI cap |
| **GUI shared libraries (`ldd`)** | **0** (`libc`, `libm`, `libgcc_s` only) | 0 (`libwayland`/`libX11`/`libgtk`/`libQt`) |
| **Cold open → first preview (6 MP JPEG)** | **108.0 ms** (`44.5 ms` decode + `40.4 ms` proxy + `23.1 ms` render) | ≤ 150 ms |
| **RSS with 6 MP photo loaded** | **60.5 MiB** (`49.5 MiB` working buffers) | ≤ 240 MiB |
| **Fast-drag Stage 5 + 8-band HSL + 3D LUT** | **35.4 ms** (960×640, single-threaded laptop power profile) | 60 FPS target (SIMD pass in M3) |
| **Full-res 6 MP export (HSL + 3D LUT)** | **367.8 ms** | — |
| **Bake entire edit to 33³ `.cube` LUT** | **21.5 ms** | — |
| **Idle CPU / background daemons** | **0.0% / 0** (`poll(2)` / `GetMessageW`) | 0.0% / 0 |

## Shortcuts

| Shortcut | Action |
| :--- | :--- |
| `Ctrl+O` | Open photo (JPEG, PNG, WebP) |
| `Ctrl+E` | Export edited photo (JPEG / PNG) |
| `Ctrl+L` | Load external `.cube` 3D LUT |
| `\` | Hold / toggle Before & After |
| `Y` | Toggle draggable Split Before/After wipe |
| `J` | Toggle Shadow / Highlight clipping overlay |
| `C` | Crop & Straighten panel |
| `R` / `H` | Rotate 90° CW / Flip Horizontal |
| `Ctrl+Z` / `Ctrl+Shift+Z` | Undo / Redo (slider drags coalesce into one step) |
| `0` / `1` / `+` / `-` | Zoom Fit / 100% / Zoom In / Zoom Out |
| `Tab` | Toggle Inspector & Tool Rail (zen canvas) |
| `Left` / `Right` | Previous / Next photo in folder |
| `Double-click slider` | Reset slider to default (`Shift`+drag for 4× fine control) |
| `?` | Toggle keyboard shortcuts overlay |

## CLI

```bash
enki [PATH]                                  # Open image or folder in native GUI
enki --version                               # Print version
enki --bench-startup <image|demo>            # JSON decode, proxy, first-preview & RSS timings
enki --bench-pipeline <image|demo> [--lut f] # JSON Stage 5 + HSL + 3D LUT + export + LUT bake timings
enki --screenshot <image|demo> <out.png>     # Offscreen deterministic UI render
      [--panel light|color|lut|crop|auto] [--light] [--split]
      [--preset editorial|cinematic] [--lut-builtin warm|cool|matte|noir]
enki --export <image|demo> -o <out>          # Headless batch/CLI export
      [--recipe f.json] [--lut f.cube] [--lut-intensity 100] [--quality 92]
```

## Architecture

| Crate | Role |
| :--- | :--- |
| [`crates/enki-core`](crates/enki-core) | Zero-dependency domain model (`EditRecipe`, `Lut3D` `.cube` parser/tetrahedral sampler/writer, `Palette::DARK`/`LIGHT`, linear sRGB / Oklab / OkLCh math, `UndoStack`, `Viewport`, storage policy) |
| [`crates/enki-codec`](crates/enki-codec) | Pure-Rust decode/encode (`zune-jpeg`, `png`, `image-webp`, `jpeg-encoder`, `kamadak-exif`), recipe JSON & `.cube` I/O |
| [`crates/enki-engine`](crates/enki-engine) | Parallel scene-referred linear-`f32` pipeline (Light, Color, 8-band HSL, 3D LUT, Geometry, Histogram, Clipping, Export, 33³ `.cube` bake) |
| [`crates/enki-ui`](crates/enki-ui) | Shared pure-Rust darkroom layout, `tiny-skia` vector widgets, `ab_glyph` Archivo text renderer, pointer/keyboard controller |
| [`crates/enki-app`](crates/enki-app) | Native Windows (Win32) & Linux (Wayland/Niri) window shells and CLI |

## Building

Requires Rust 1.88+ (edition 2024). Zero external C/system dev headers required.

```bash
cargo test --workspace
cargo build --release -p enki-app   # → target/release/enki(.exe)
./target/release/enki --version
```

## Credits & License

- **License:** MIT — Ignatius Karel. See [LICENSE](LICENSE).
- **Typography:** Embedded subset of [Archivo](https://github.com/Omnibus-Type/Archivo) by Omnibus-Type, licensed under the SIL Open Font License 1.1 ([assets/fonts/OFL.txt](assets/fonts/OFL.txt)).
