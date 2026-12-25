# Enki Darkroom: Engineering Roadmap

> Companion to [docs/PRD.md](PRD.md). Breaks **Enki Darkroom** (`enki`, *formerly Kalab* — 100% pure-Rust native Lightroom Mobile-class desktop photo editor) into concrete, shippable milestones with hard verification gates at every phase.

---

## Roadmap Overview

| Milestone | Target Version | Status | Focus | Key Deliverable |
| :--- | :--- | :--- | :--- | :--- |
| **M0** | `0.0.1` | ✅ Shipped | Scaffold, Brand & CI Gates | Repo, workspace crates, `assets/icon.svg` + `banner.svg`, Archivo font subset, CI pure-Rust/size/`ldd` gates |
| **M1** | `v0.1.0` | ✅ Shipped | **Core Darkroom MVP + HSL & 3D LUTs** | Native Win32 + Wayland/Niri shell, pure-Rust JPEG/PNG/WebP + EXIF, Light + WB/Color + **8-Band OkLCh HSL & B&W Mix** + **`.cube` 3D LUTs (Pre/Post + 33³ Bake)** + Crop/Rotate/Straighten, Live RGB Histogram, Before/After Wipe, Undo/Redo, Export, `--bench-startup`, `--bench-pipeline`, `--screenshot`, `--export` |
| **M2** | `v0.2.0` | ✅ Shipped | **Lightroom Curves, Grading & Workflow** | Parametric + RGB Point Tone Curves (Fritsch-Carlson monotone splines), 3-Way + Global Oklab Color Grading Wheels, Post-Crop Vignette + multi-octave Film Grain, 6 Curated + User Presets, Copy/Paste Settings with selective `CopyMask`, Named Versions, Thumbnail Filmstrip with persisted Ratings/Flags, UI + CLI Batch Export |
| **M3** | `v0.3.0` | ✅ Done | **Pro Image Engine & Camera RAW** | Pure-Rust Camera RAW (`rawler` w/ instant embedded JPEG preview), Texture / Clarity / Dehaze, Sharpening (w/ Edge Masking) + Luminance/Color Noise Reduction, AVX2/SSE4 SIMD hot-path optimization |
| **M4** | `v0.4.0` | ✅ Done | **Selective Masking & Optics** | Multi-mask engine (Linear, Radial, Brush, Luminance Range, Color Range + Add/Subtract/Intersect), Optics (Chromatic Aberration + Distortion/Vignette), Upright/Perspective geometry |
| **M5** | `v0.5.0` | ✅ Done | **Retouching & Precision Color** | Non-destructive Heal (Poisson/gradient seamless blend) & Clone brush, Point Color eyedropper, optional `.enki.json` sidecars & basic `.xmp` import/export |
| **M6** | `v1.0.0` | Code done, release open | **Packaging, Polish & Release** | Windows Inno Setup 6 + portable zip, Linux `install.sh` + `.desktop` + Niri `.kdl` + Arch `PKGBUILD`, `release.yml`, Iris Loupe handoff integration, final README screenshots & measured footprint table |

### Open before the v1.0.0 tag

- Run the app and the installer on Windows 10/11. The Windows shell is only type-checked and linted from Linux so far.
- Run `ci.yml` and `release.yml` once on GitHub.
- Measure the slider, export, and startup budgets at normal CPU speed. The README numbers come from a power-capped laptop.
- The binary is 6.59 MiB against the 6.5 MiB target (8 MiB cap).
- Compare against Darktable and the Windows incumbents on the same hardware.
- Newer cameras depend on `rawler`: Sony A7 V, Panasonic FZ83, and Samsung EK-GN120 samples open as the embedded preview only.

---

## Detailed Milestone Breakdown

### M0 — Foundation, Brand & CI Guardrails (`0.0.1`)
**Goal:** Lock in the pure-Rust workspace architecture, visual brand identity, CI gates, and real hardware baselines before writing feature code.

- **Repo & Workspace Setup**
  - Initialize Rust 2024 (`rust-version = "1.89"`, `resolver = "3"`) 5-crate workspace: `enki-core`, `enki-codec`, `enki-engine`, `enki-ui`, `enki-app`.
  - Configure `[profile.release]` (`opt-level = "z"`, `lto = "fat"`, `codegen-units = 1`, `strip = "symbols"`, `panic = "abort"`, plus `opt-level = 3` override for `enki-core` and `enki-engine`).
- **Design Tokens & Brand Assets**
  - Implement `Palette::DARK` / `Palette::LIGHT` verbatim in `enki-core/src/theme.rs`.
  - Subset **Archivo** font (`Regular`, `Medium`, `SemiExpanded-SemiBold`) + `assets/fonts/OFL.txt`.
  - Create `assets/icon.svg` (split-`E` + `#4A4A4A` S-tone-curve motif + `#E8262D` diamond center node), `assets/icon.ico`, and `assets/banner.svg` (`1280×320`).
- **CI & Baseline Measurements**
  - Ship `.github/workflows/ci.yml` (`windows-latest` + `ubuntu-latest`) with `rustfmt`, `clippy -D warnings`, `cargo test`, pure-Rust `cargo tree` gate, Linux `ldd` gate, and 8 MiB hard cap.
  - Measure real cold-start ms, private RAM, and install size of incumbents (Darktable on CachyOS/Niri; Windows Photos / Lightroom or Darktable on Windows 11) and record in `docs/PRD.md`.

**Exit Criteria:** Both `windows` and `linux` CI jobs green on `main`; `enki --version` builds < 1 MiB.

---

### M1 — Core Darkroom MVP (`v0.1.0`)
**Goal:** A genuinely usable, daily-driver native photo editor that opens images instantaneously, edits Light/Color/Crop at 60 FPS on Windows and Linux/Niri, and exports clean full-res photos.

- **`enki-core` (Zero-Dep Domain)**
  - `EditRecipe` v1 schema: Light (`exposure`, `contrast`, `highlights`, `shadows`, `whites`, `blacks`), Color (`temp`, `tint`, `vibrance`, `saturation`), Geometry (`crop_rect`, `angle_deg`, `rotate_90`, `flip_h`, `flip_v`).
  - Command-based `UndoStack` (coalesces continuous slider drags into a single undo entry on `PointerUp`).
  - Action enum, keybinding dispatch table, and viewport zoom/pan coordinate transforms.
- **`enki-codec` (Pure-Rust I/O)**
  - Fast pure-Rust decode: `zune-jpeg`, `png`, `image-webp`, `tiff` (8/16-bit), EXIF orientation auto-apply + metadata extraction (`kamadak-exif`), input ICC → Linear working space (`moxcms`).
  - Full-res export encoder: JPEG (configurable quality + chroma subsampling), PNG (8/16-bit), WebP, TIFF, preserving EXIF + embedding sRGB/P3 ICC profile.
- **`enki-engine` (Linear `f32` Tiled DAG)**
  - Compact `u8`/`u16` source buffer + 2048 px linear `f32` preview proxy + 1024 px fast-drag mip.
  - Multi-threaded `std::thread` tile worker pool (`256×256` tiles) with cancellable generation tokens so dragging a slider immediately supersedes stale frames.
  - Fused Stage 5 kernel: Bradford CAT16 White Balance → linear EV Exposure w/ highlight roll-off → 0.18-pivot Contrast → edge-aware Highlights/Shadows → Whites/Blacks → Oklab Vibrance/Saturation → sRGB + TPDF dither.
  - Live 256-bin RGB Histogram + shadow/highlight clipping bitmask (`J`).
  - Tile-by-tile full-resolution export runner using the exact same DAG.
- **`enki-ui` (Shared `tiny-skia` Frontend)**
  - Retained layout engine + dirty-rect compositor (0% CPU when idle).
  - Top bar (EXIF summary, Zoom controls, Before/After `\`, Split wipe `Y`, Undo/Redo, Export), live pan/zoom Canvas, live RGB Histogram widget, right Inspector Drawer + 44 px Tool Rail, custom tactile Bi-directional Sliders (double-click reset, `Shift` fine drag, scroll nudge, numeric type-in), interactive on-canvas Crop & Straighten overlay, Export modal, Shortcuts modal (`?`), and error cards.
- **`enki-app` (Native OS Shells + CLI)**
  - **Windows:** Win32 window (`windows-sys`), Per-Monitor DPI v2, `DWMWA_USE_IMMERSIVE_DARK_MODE` + caption/border/text tokens, live `WM_SETTINGCHANGE`, native Open/Save dialogs, `WM_DROPFILES` drag-and-drop.
  - **Linux (CachyOS + Niri):** Pure-Rust `wayrs-client` + `wayrs-protocols` + `rustix`, `wl_shm` double-buffered `memfd`, `xdg-decoration-unstable-v1` (`ServerSide` for Niri `prefer-no-csd`), `wp_fractional_scale_v1` + `wp_viewporter`, `wp_cursor_shape_v1`, `poll(2)` idle loop, GTK theme auto-detection + `ENKI_THEME` override.
  - CLI modes: `--bench-startup`, `--bench-pipeline`, `--screenshot` (dark & light PNGs), headless `--export`.

**Exit Criteria:**
- Live tested on **CachyOS + Niri** and **Windows 10/11**.
- Cold start → first 12 MP preview ≤ 150 ms; Light/Color slider drag ≤ 16 ms; idle CPU 0.0%; release binary ≤ 4.5 MiB.
- Golden math unit tests pass (`+1.0 EV` linearity, Oklab round-trip, proxy vs full-res consistency).

---

### M2 — Lightroom Color Grading, Presets & Folder Workflow (`v0.2.0`)
**Goal:** Reach full parity with Lightroom Mobile's beloved color grading, tone curve, preset, and multi-photo filmstrip workflow.

- **Tone Curves (`enki-engine` + `enki-ui`)**
  - Parametric Curve (Highlights, Lights, Darks, Shadows + 3 draggable region dividers).
  - Point Curve with Fritsch-Carlson monotone cubic spline (zero overshoot) for Master RGB, Red, Green, Blue, baked into a fast 4096-entry 1D LUT per channel.
  - Interactive `240×240` curve widget over live histogram backdrop.
- **Color Mixer (HSL) & B&W Mix**
  - 8 perceptual hue bands (Red, Orange, Yellow, Green, Aqua, Blue, Purple, Magenta) with smooth cosine hue-weighting in OkLCh so gradients never band.
  - B&W Mix mode (per-color luminance weights) + on-canvas **Targeted Adjustment Tool (TAT)** (click color on photo and drag up/down to adjust H/S/L).
- **3-Way Color Grading Wheels**
  - Interactive Shadows / Midtones / Highlights / Global color wheels (`tiny-skia` vector wheels with luminance sliders, Blending, and Balance) + `Shift`/`Ctrl` axis lock.
- **Effects (Finishing) & Auto Tone**
  - Post-crop Vignette (Amount, Midpoint, Feather, Roundness, Highlights) and procedural multi-octave Film Grain (Amount, Size, Roughness).
  - One-click **Auto** tone & white balance solver (clipped percentile analysis + gray-world/illuminant estimation).
- **Multi-Photo Filmstrip, Presets & Versions**
  - Collapsible bottom Filmstrip (`F`) with lazy background thumbnail decoding, 1–5 star ratings, Pick/Reject flags (`P`/`X`/`U`), and `#E8262D` edited-photo indicator dot.
  - Persistent local non-destructive edit store (`%APPDATA%\enki\edits` / `$XDG_DATA_HOME/enki/edits`).
  - Named **Versions / Snapshots** per photo (save, compare, restore, delete).
  - Built-in curated starter presets + save/manage user presets (`.enki-preset.json`) + Copy/Paste settings (`Ctrl+Shift+C` / `Ctrl+Shift+V`) with selective checkboxes + multi-select Batch Export.

**Exit Criteria:**
- Fused Stage 5 (Light + Curves + HSL + Color Grading + Vignette/Grain) stays **≤ 16 ms** on 2048 px proxy.
- Switching between 50 photos in the filmstrip switches instantly (< 40 ms cached) with bounded RAM (LRU thumbnail/image eviction).

---

### M3 — Pro Image Engine, Camera RAW & SIMD Acceleration (`v0.3.0`)
**Goal:** Unlock serious photography workflows with pure-Rust Camera RAW decoding, spatial detail/clarity/dehaze operators, `.cube` LUTs, and hand-tuned SIMD acceleration.

- **Pure-Rust Camera RAW (`enki-codec`)**
  - Integrate `rawler` (zero C deps) supporting `.dng`, `.cr2`, `.cr3`, `.nef`, `.arw`, `.raf`, `.orf`, `.rw2`.
  - **Two-stage instant open:** extract embedded JPEG preview in **< 15 ms** for immediate display → demosaic 14/16-bit Bayer/X-Trans sensor data + camera color matrix + Kelvin WB on background thread (~150–400 ms) and swap smoothly.
- **Spatial Effects (`enki-engine`)**
  - **Texture:** Laplacian pyramid mid-high frequency local contrast (enhances skin/foliage micro-detail without haloing edges).
  - **Clarity:** Edge-aware guided-filter midtone local contrast.
  - **Dehaze:** Dark Channel Prior atmospheric light + guided transmission map estimation.
- **Detail Engine (`enki-engine`)**
  - **Sharpening:** Luminance Unsharp Mask with Radius, Detail high-frequency boost, and Edge Masking (`Alt`-drag shows live black-and-white edge mask just like Lightroom!).
  - **Noise Reduction:** Edge-preserving Luminance denoise (wavelet/bilateral) + Oklab chroma-only Color Noise Reduction (eliminates color blotches without blurring fine detail).
- **3D LUT Profiles**
  - Pure-Rust `.cube` parser (17³ / 33³ / 65³) with tetrahedral interpolation + Amount (`0..200%`) slider.
- **SIMD Optimization Pass**
  - Runtime-detected `std::arch::x86_64` AVX2 + FMA / SSE4.1 kernels for Stage 5 fused pipeline, linear↔sRGB transfer, Oklab conversion, and separable Gaussian/guided blur passes (with bit-accurate scalar fallback).

**Exit Criteria:**
- 24 MP RAW opens to embedded preview in ≤ 40 ms and finishes full demosaic in ≤ 450 ms.
- Clarity/Dehaze proxy drag ≤ 25 ms p95; binary remains **≤ 6.5 MiB** (well below 8 MiB CI cap).

---

### M4 — Selective Masking & Optics / Perspective (`v0.4.0`)
**Goal:** Deliver Lightroom Mobile's signature power feature — non-destructive multi-mask selective editing — alongside optical and perspective corrections.

- **Masking Stack (`enki-core` + `enki-engine` + `enki-ui`)**
  - Unlimited named masks, each built from composable sub-masks (`Add`, `Subtract`, `Intersect`, `Invert`):
    1. **Linear Gradient** (interactive 3-line handle on canvas)
    2. **Radial Gradient** (elliptical handles, rotation, feather ring, invert)
    3. **Freehand Brush** (vector stroke list for resolution independence — Size, Feather, Flow, Erase mode, `[`/`]` hotkeys, live cursor ring)
    4. **Luminance Range** (smooth luminance range slider + falloff ramps)
    5. **Color Range** (eyedropper sample + Oklab distance refine slider)
  - Per-mask local overrides: Exposure, Contrast, Highlights, Shadows, Whites, Blacks, Temp, Tint, Saturation, Hue shift, Texture, Clarity, Dehaze, Sharpness, Noise, Tone Curve.
  - Toggleable `#E8262D` semi-transparent mask overlay (`O`) + white-on-black alpha preview.
- **Optics & Perspective Geometry**
  - Lateral Chromatic Aberration correction (R/B radial sub-pixel re-sampling) + Purple/Green defringe.
  - Manual Lens Distortion (Brown-Conrady `k1`/`k2` radial model) & Lens Vignette correction.
  - Perspective / Upright homography (Vertical, Horizontal, Rotate, Aspect, Scale, X/Y offset + guided grid lines).

**Exit Criteria:**
- Editing a photo with 4 simultaneous masks (gradient + radial + brush + luma range) stays ≤ 25 ms on proxy and renders identically at full export resolution (PSNR > 45 dB).

---

### M5 — Retouching, Point Color & Interop (`v0.5.0`)
**Goal:** Round out the creative finishing toolkit and add portable sidecar interoperability.

- **Non-Destructive Healing & Clone (`enki-engine` + `enki-ui`)**
  - Spot & stroke-based **Clone** (feathered patch copy) and **Heal** (gradient-domain / seamless luminance-matched patch blend) stored in source image coordinates so spots survive crop/rotation changes.
  - Interactive draggable source/target pins on canvas with Size, Feather, and Opacity controls.
- **Point Color**
  - Eyedropper picks any exact color on canvas → displays sampled swatch + Hue/Sat/Lum shift sliders + Range & Falloff controls (surgical sky/skin/foliage grading).
- **Sidecar & XMP Interop**
  - Opt-in `<photo>.enki.json` sidecar sync alongside image files (great for Syncthing/NAS workflows).
  - Best-effort import/export of standard Adobe `.xmp` Camera Raw develop tags (Exposure, Contrast, Highlights, Shadows, Whites, Blacks, Temp, Tint, Vibrance, Saturation, HSL) so existing Lightroom edits transfer smoothly.

**Exit Criteria:**
- Healing 20 dust spots on a 24 MP portrait incurs zero re-compute cost during subsequent Light/Color slider drags (cached at Stage 3).

---

### M6 — Packaging, Polish, Suite Integration & v1.0 Release (`v1.0.0`)
**Goal:** Ship a polished, verified, zero-friction **K · A · R · E · L · I** suite release for Windows 10/11 and Linux (CachyOS / Arch / Niri).

- **Installers & Distribution**
  - `packaging/windows/enki.iss` (Inno Setup 6 per-user installer, static UUID, `lzma2/ultra`, `"Open with Enki Darkroom"` for raster + RAW extensions, clean uninstaller preserving `%APPDATA%\enki`).
  - `packaging/linux/enki.desktop`, `packaging/linux/install.sh`, `packaging/niri/enki.kdl`, and `packaging/arch/PKGBUILD`.
  - `.github/workflows/release.yml` building Windows setup exe + portable zip + Linux tarball + `SHA256SUMS` into a draft GitHub Release on `v*` tags.
- **Screenshots, Benchmarks & README**
  - Generate and visually inspect official offscreen screenshots (`docs/screenshots/darkroom-dark.png`, `docs/screenshots/grading-light.png`, `docs/screenshots/masking-dark.png`) via `enki --screenshot`.
  - Measure real release footprint, RAM, cold-start, and pipeline timings on Windows 11 + CachyOS/Niri hardware and publish exact numbers in `README.md`.
- **Suite Integration**
  - Document and verify seamless `"Edit in Enki"` CLI handoff (`enki <path>`) from **Iris Loupe**.

**Exit Criteria:**
- Full suite Final Verification Gate passes (fmt, clippy on Linux + Windows target, tests, pure-Rust tree, zero Linux GUI `.so` libs, binary size under budget, verified screenshots, live Windows + CachyOS/Niri sign-off).

---

## Technical Risk Register & Mitigations

| Risk | Severity | Mitigation |
| :--- | :--- | :--- |
| **CPU proxy lag when stacking Clarity + Dehaze + multiple Masks** | High | Split DAG with dirty-stage caching + automatic 1024 px fast-drag mip during continuous pointer movement + AVX2/SSE4 SIMD + full-res viewport tile refinement on `PointerUp`. |
| **Highlight/Shadow haloing or ugly color shifts** | High | Perform all exposure/WB math in scene-referred linear `f32`, use Bradford CAT16 for WB, Oklab/OkLCh for perceptual Vibrance/HSL, and multi-scale edge-aware guided filters for Highlights/Shadows/Clarity. |
| **Binary size creep from `rawler` camera tables & codecs** | Medium | Gate RAW crate features tightly, compile `enki-app`/`enki-ui` with `opt-level = "z"` + `lto = "fat"` + `strip = "symbols"`, subset Archivo font to Latin (~30 KB), and enforce the 8 MiB CI hard cap from M0. |
| **Memory spikes on 45–60 MP RAW photos** | Medium | Never store full-res `f32` RGBA persistently; keep source compact (`u8`/`u16`) and process native-zoom & export strictly in `256×256` / `512×512` linear `f32` tiles with an explicit LRU cache cap. |
| **HiDPI / fractional scaling blurriness on Niri & Windows** | Medium | Render all `tiny-skia` UI chrome at physical pixel scale (`wp_fractional_scale_v1` + `wp_viewporter` on Wayland; Per-Monitor DPI v2 on Windows) and sample photo canvas directly into physical framebuffer coordinates. |
| **RAW format edge cases (new cameras, compressed CR3/HEIF)** | Low–Med | Always extract embedded JPEG preview first so files open gracefully; show a clear non-fatal in-window banner if a specific camera sensor profile falls back to embedded preview or standard matrix. |
