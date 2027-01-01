<p align="center">
  <img src="assets/banner.svg" alt="Enki Darkroom: Instant native pure-Rust photo editor" width="100%">
</p>

<p align="center">
  <img src="https://img.shields.io/badge/platform-Windows%2010%2F11%20%7C%20Linux%20Wayland-262626?style=flat-square&labelColor=0a0a0a" alt="Platform: Windows 10/11 | Linux Wayland">
  <img src="https://img.shields.io/badge/built%20with-Rust%20%C2%B7%20Win32%20%C2%B7%20Wayland-262626?style=flat-square&labelColor=0a0a0a" alt="Built with Rust · Win32 · Wayland">
  <img src="https://img.shields.io/badge/version-v1.1.0-e8262d?style=flat-square&labelColor=0a0a0a" alt="Version: v1.1.0">
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-MIT-262626?style=flat-square&labelColor=0a0a0a" alt="License: MIT"></a>
</p>

<p align="center">
  <a href="#screenshots">Screenshots</a> ·
  <a href="#features">Features</a> ·
  <a href="#footprint">Footprint</a> ·
  <a href="#shortcuts">Shortcuts</a> ·
  <a href="#cli">CLI</a> ·
  <a href="#agents">Agents</a> ·
  <a href="#installation">Installation</a> ·
  <a href="#building">Building</a> ·
  <a href="docs/PRD.md">PRD</a> ·
  <a href="docs/ROADMAP.md">Roadmap</a>
</p>

---

Instant native non-destructive photo editor for **Windows** and **Linux (Wayland)**: camera RAW, curves, color grading, masks, and healing in one **7.0 MiB** pure-Rust binary with zero C dependencies.

**Enki Darkroom** (*formerly Kalab*) is named after **Enki**, the Sumerian god of craft and creation, and represents the **E** in the **K · A · R · E · L · I** native desktop suite alongside [Klio Pad](https://github.com/Aitemaa/Klio), [Argus Snap](https://github.com/Aitemaa/Argus), [Rhea Reel](https://github.com/Aitemaa/Rhea), [Lyra Audio](https://github.com/Aitemaa/Lyra), and [Iris Loupe](https://github.com/Aitemaa/Iris): the same warm neutral palette, hairline chrome, embedded Archivo typography, and single `#E8262D` accent, following your OS dark/light theme automatically.

## Screenshots

<p align="center">
  <img src="docs/screenshots/darkroom-dark.png" alt="Enki Darkroom — Dark theme with Light panel, live RGB histogram, and interactive Before/After split wipe" width="100%">
</p>

<p align="center">
  <img src="docs/screenshots/curves-dark.png" alt="Enki Tone Curves — Monotone cubic RGB point & parametric curves over live histogram" width="49%">
  <img src="docs/screenshots/grading-light.png" alt="Enki 3-Way Color Grading Wheels — Light theme with Shadows, Midtones, Highlights & Global Oklab wheels" width="49%">
</p>

<p align="center">
  <img src="docs/screenshots/effects-filmstrip-dark.png" alt="Enki Effects & Filmstrip — Post-Crop Vignette, Film Grain, and thumbnail filmstrip with ratings & flags" width="49%">
  <img src="docs/screenshots/presets-dark.png" alt="Enki Presets & Copy/Paste — Curated starter presets, selective CopyMask, and user presets" width="49%">
</p>

<p align="center">
  <img src="docs/screenshots/color-hsl-light.png" alt="Enki Color & 8-Band OkLCh HSL Mixer — Light theme" width="49%">
  <img src="docs/screenshots/lut-dark.png" alt="Enki 3D LUT Profiles — Dark theme with Pre/Post placement and .cube export" width="49%">
</p>

<p align="center">
  <img src="docs/screenshots/masking-dark.png" alt="Enki Masking: radial and brush masks with the red overlay and local adjustments" width="49%">
  <img src="docs/screenshots/export-light.png" alt="Enki Export: format, size, color space, and file name template" width="49%">
</p>

## Features

- **Camera RAW:** DNG, CR2, CR3, NEF, NRW, ARW, SR2, RAF, ORF, RW2, PEF, SRW, IIQ, and 3FR through the pure-Rust `rawler` decoder. The camera's embedded preview shows first while the full develop runs. Cameras `rawler` does not know yet open as that preview, with a message.
- **Photos:** JPEG, PNG, WebP, and 8/16-bit TIFF, with EXIF orientation and embedded ICC profiles applied.
- **Light and tone curves:** Exposure, Contrast, Highlights, Shadows, Whites, Blacks, one-click Auto, a parametric curve with movable splits, and RGB/R/G/B point curves over the live histogram.
- **Color:** white balance presets, eyedropper, Kelvin for RAW, Vibrance, Saturation, 8-band color mixer, black and white mix, on-photo targeted adjustment, 3-way and global grading wheels, and Point Color for one sampled color.
- **Effects and detail:** Texture, Clarity, Dehaze, Vignette, Grain, sharpening with an edge-mask preview (hold `Alt`), luminance and color noise reduction.
- **Masking:** linear, radial, brush, luminance range, and color range masks combined with add, subtract, intersect, and invert. Each mask has its own light, color, effects, detail, and curve adjustments.
- **Healing:** Heal and Clone brush strokes with movable source, Size, Feather, and Opacity.
- **Crop, geometry, and optics:** aspect presets, straighten, rotate, flip, perspective, lens distortion, lens vignette, chromatic aberration, and defringe.
- **3D LUTs:** `.cube` import (17³ to 65³), before or after your edits, 0 to 200% intensity, four built-in film looks, and saving your current look as a `.cube`.
- **Presets and versions:** six starter presets, your own `.enki-preset.json` presets with live preview, copy and paste by category, and named versions per photo.
- **Folder workflow:** filmstrip with star ratings, pick/reject flags, and edit markers. No catalog and no import step.
- **Export:** JPEG, PNG, WebP, and 8/16-bit TIFF, resized or full size, sRGB or Display P3, with or without EXIF, file name templates, and batch export.
- **Agents:** a built-in MCP server lets an assistant view and edit photos and save presets, with changes showing live in the open window.
- **Interop:** edits stay in a per-user store by default, or in `<photo>.enki.json` sidecars. Basic Camera Raw settings import from and export to `.xmp`.
- **Your originals are never changed.**
- **Native windows:** Win32 on Windows, pure-Rust Wayland on Linux. No GTK, Qt, WebView, or background process.

Edits are matched to the photo's content, so moving or renaming a file keeps them, and identical copies share them.

Full specification: [docs/PRD.md](docs/PRD.md) · Milestones: [docs/ROADMAP.md](docs/ROADMAP.md).

## Footprint

Measured on Linux x86_64 with the v1.0.0 release build. The laptop (Core i7-1270P) was in power-saver mode, which held the CPU near 1 GHz, so the timings are pessimistic.

| Metric | **Enki Darkroom v1.0.0** | Budget |
| :--- | :--- | :--- |
| **Binary (Linux x64, with RAW)** | **6.71 MiB** (`7,040,296 bytes`) | 6.5 MiB target / 8.0 MiB CI cap |
| **Shared libraries (`ldd`)** | `libc`, `libm`, `libgcc_s` only | No GUI libraries |
| **RAM, empty window** | **20 MB** | ≤ 24 MB |
| **RAM, 24 MP JPEG open** | **145 MB** (**240 MB** with the next photo preloaded) | ≤ 240 MB |
| **Idle CPU** | **0%** | 0% |
| **12 MP JPEG: decode, proxy, first render** | **223 ms** at ~1 GHz | ≤ 150 ms |
| **24 MP JPEG: decode, proxy, first render** | **333 ms** at ~1 GHz | |
| **12 MP Canon CR3: full develop** | **1.1 s** at ~1 GHz | |
| **24 MP export** | **0.8 s** unedited, **1.5 s** with a full preset, at ~1 GHz | ≤ 1.5 s |
| **Slider drag, every color stage active** | **11 ms** at ~1 GHz | ≤ 16 ms |
| **Slider drag, plus Clarity, Dehaze, and sharpening** | **11 ms** at ~1 GHz | ≤ 25 ms |

Run `enki --bench-startup <photo>` and `enki --bench-pipeline <photo>` for your own numbers. Opening a folder of large photos uses more memory for a few seconds while thumbnails are made.

## Shortcuts

| Shortcut | Action |
| :--- | :--- |
| `Ctrl+O` / `O` | Open photo |
| `Ctrl+Shift+O` | Open folder |
| `Ctrl+Shift+E` | Export |
| `Ctrl+Z` | Undo |
| `Ctrl+Shift+Z` | Redo |
| `Shift+R` | Reset all edits |
| `Ctrl+Shift+C` / `V` | Copy / paste edits |
| `\` | Hold or tap for the original |
| `Y` | Split before / after |
| `J` | Clipping warning |
| `Z` | Fit / 100% |
| `Ctrl+0` / `Ctrl+1` | Fit / 100% |
| `Ctrl +` / `Ctrl -` | Zoom in / out |
| `Space + drag` | Pan |
| `B` | Canvas background |
| `C` | Crop and straighten |
| `Enter` / `Esc` | Apply / cancel crop |
| `M` | Masking |
| `O` / `Shift+O` | Mask overlay / mask only |
| `H` | Healing |
| `[` / `]` | Brush size |
| `Shift+[` / `Shift+]` | Brush feather |
| `Delete` | Remove mask, spot, or curve point |
| `W` | White balance picker |
| `L` | LUT panel |
| `Left` / `Right` | Previous / next photo |
| `1 to 5` / `0` | Star rating / clear |
| `P` / `X` / `U` | Pick / reject / unflag |
| `F` | Filmstrip |
| `Tab` | Inspector |
| `?` | This list |
| `Esc` / `Ctrl+W` | Close tool / close window |
| Double-click a slider or its label | Reset it |
| `Shift` + drag | Fine slider control (keeps the hue on a color wheel) |

## CLI

```text
Usage:
  enki [PATH...]                        Open photos or a folder
  enki --version
  enki --export <photo|demo> -o <file>  Export one photo with its saved edits
      [--recipe <file>] [export options]
  enki --batch-export <folder> -o <folder>
      [--picked-only] [--name <template>] [export options]
  enki --mcp                            Serve the agent tools over MCP (stdio)
  enki --tool [<name> [<json>|-]] [-o <preview.jpg>]
                                        Run one agent tool, or list them all
  enki --screenshot <photo|demo> <out.png>
      [--panel auto|crop|light|curve|color|point|grading|lut|effects|detail|optics|masking|heal|presets|versions|export|shortcuts]
      [--light|--dark] [--split] [--filmstrip] [--actual-size]
      [--preset <name|file>] [--lut <file>] [--lut-builtin warm|cool|matte|noir]
      [--width <px>] [--height <px>] [--scale <n>]
  enki --bench-startup <photo|demo>     Load timings and memory as JSON
  enki --bench-pipeline <photo|demo>    Render timings as JSON
      [--preset <name|file>] [--lut <file>]

Export options:
  --format jpg|png|webp|tiff   --quality 50..100   --long-edge <px>
  --16bit   --p3   --strip-exif   --preset <name|file>
  --lut <file.cube>   --lut-intensity 0..200

Name templates may use {name} {seq} {w} {h} {rating}.
```

`demo` works in place of a photo. On Linux, `ENKI_THEME=dark` or `ENKI_THEME=light` overrides the detected theme.

## Agents

`enki --mcp` is a [Model Context Protocol](https://modelcontextprotocol.io) server over standard input and output, so you can ask an assistant to "warm this up and darken the sky" or "make a faded film preset from these edits". Add it to any MCP client:

```json
{
  "mcpServers": {
    "enki": { "command": "enki", "args": ["--mcp"] }
  }
}
```

| Tool | What it does |
| :--- | :--- |
| `list_photos` | Photos in a folder with ratings, flags, and which edits they have |
| `view_photo` | The photo as edited, original, uncropped, or zoomed in, with its settings and tone statistics |
| `edit_photo` | Changes any setting, including masks, healing, and crop, then returns the result. Can apply presets and Auto, start from a version, or only preview |
| `list_presets` / `save_preset` | Reads presets, or saves a new one from a photo or from settings |
| `export_photo` | Writes the finished photo to a new file |

- Originals are never changed. Edits go where the app saves them, and an open Enki window shows them right away on Linux, or when it gets focus on Windows. Undo works as usual.
- Edits you made by hand are kept as a version named `Before agent edit`.
- Presets and exports never replace an existing file unless asked to.
- Enki sends nothing over the network. The assistant you connect receives the previews it asks for.

Scripts can call the same tools directly:

```bash
enki --tool                                   # every tool and setting, as JSON
enki --tool edit_photo '{"path": "/photos/a.cr3", "changes": {"light": {"exposure": 0.5}}}' -o preview.jpg
```

## Architecture

| Crate | Role |
| :--- | :--- |
| [`crates/enki-core`](crates/enki-core) | Zero-dependency domain model (edit recipe, masks and heals, tone curve splines, presets, `.cube` LUTs, palette, color math, undo history, viewport, storage policy) |
| [`crates/enki-codec`](crates/enki-codec) | Camera RAW (`rawler`), JPEG, PNG, WebP, and TIFF decode and encode, EXIF and ICC, thumbnails, edit records, sidecars, `.xmp`, presets, and `.cube` files |
| [`crates/enki-engine`](crates/enki-engine) | Linear-`f32` pipeline: optics, geometry, healing, noise reduction, tone and color with AVX2/FMA paths, local effects, masks, sharpening, finishing, histogram, and export |
| [`crates/enki-ui`](crates/enki-ui) | Shared interface drawn with `tiny-skia` and `ab_glyph`: panels, on-photo tools, filmstrip, dialogs, input, and background jobs |
| [`crates/enki-app`](crates/enki-app) | Native Windows (Win32) & Linux (Wayland/Niri) window shells and CLI |

## Installation

**Windows 10/11:** run `enki-<version>-windows-x64-setup.exe` (per user, no administrator prompt) or unpack the portable zip.

**Linux (Wayland):** needs glibc 2.36 or newer, plus `zenity` or `kdialog` for file dialogs. From the release tarball or a clone:

```bash
./packaging/linux/install.sh        # ~/.local/bin/enki, menu entry, icon
```

On Arch and CachyOS, run `makepkg -si` in `packaging/arch`. For Niri, include [`packaging/niri/enki.kdl`](packaging/niri/enki.kdl) in your config.

Any app can hand a photo over with `enki <path>`.

## Building

Requires Rust 1.89+ (edition 2024). No C compiler or system headers are needed on Linux.

```bash
cargo test --workspace
cargo build --release -p enki-app   # → target/release/enki(.exe)
./target/release/enki --version
```

## Credits & License

- **License:** MIT — Ignatius Karel. See [LICENSE](LICENSE).
- **Camera RAW:** [rawler](https://github.com/dnglab/dnglab) by the dnglab project, licensed under LGPL-2.1 and linked into the binary.
- **Typography:** Embedded subset of [Archivo](https://github.com/Omnibus-Type/Archivo) by Omnibus-Type, licensed under the SIL Open Font License 1.1 ([assets/fonts/OFL.txt](assets/fonts/OFL.txt)).
- **All bundled software:** see [THIRD-PARTY-LICENSES.txt](THIRD-PARTY-LICENSES.txt). After changing dependencies, run `packaging/licenses/generate.sh` (needs [cargo-about](https://github.com/EmbarkStudios/cargo-about)).
