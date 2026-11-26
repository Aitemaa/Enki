<p align="center">
  <img src="assets/banner.svg" alt="Kalab: Instant native pure-Rust photo editor" width="100%">
</p>

<p align="center">
  <img src="https://img.shields.io/badge/platform-Windows%2010%2F11%20%7C%20Linux%20Wayland-262626?style=flat-square&labelColor=0a0a0a" alt="Platform: Windows 10/11 | Linux Wayland">
  <img src="https://img.shields.io/badge/built%20with-Rust%20%C2%B7%20Win32%20%C2%B7%20Wayland-262626?style=flat-square&labelColor=0a0a0a" alt="Built with Rust · Win32 · Wayland">
  <img src="https://img.shields.io/badge/status-M0%20scaffold-e8262d?style=flat-square&labelColor=0a0a0a" alt="Status: M0 scaffold">
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-MIT-262626?style=flat-square&labelColor=0a0a0a" alt="License: MIT"></a>
</p>

<p align="center">
  <a href="#architecture">Architecture</a> ·
  <a href="#footprint-targets">Footprint Targets</a> ·
  <a href="#building">Building</a> ·
  <a href="docs/PRD.md">PRD</a> ·
  <a href="docs/ROADMAP.md">Roadmap</a> ·
  <a href="#license">License</a>
</p>

---

Instant native non-destructive photo editor for **Windows** and **Linux (Wayland)** — 100% pure Rust, one portable binary, zero bloat.

Kalab = **Ka**rel + **lab** (photo darkroom & CIELAB perceptual color space). Same family as [Kavox](https://github.com/Aitemaa/Kavox), [Kadex](https://github.com/Aitemaa/Kadex), [Kapix](https://github.com/Aitemaa/Kapix), [Kalux](https://github.com/Aitemaa/Kalux), and [Karec](https://github.com/Aitemaa/Karec): the same warm neutral tokens, hairline chrome, and one red accent, with light/dark following your OS theme.

- **Lightroom Mobile depth on desktop:** Light, Parametric & RGB Point Tone Curves, 8-band HSL Color Mixer, 3-Way Color Grading wheels, Texture/Clarity/Dehaze, Detail, Optics, Selective Masking, Healing, Presets/LUTs, and Versions — without mandatory catalog lock-in.
- **Linear-`f32` tiled engine:** Scene-referred linear processing with dirty-tracked DAG caching, compact `u8`/`u16` source storage, and 60 FPS interactive preview proxies.
- **100% pure Rust frontend & backend:** Raw Win32 on Windows; pure-Rust `wayrs-client` over `$WAYLAND_DISPLAY` on Linux (CachyOS + Niri `prefer-no-csd`, fractional scale, zero GUI `.so` dependencies).
- **Zero residue:** No Electron, no WebView2, no Creative Cloud daemons, 0% idle CPU, no telemetry, no accounts.

Full specification: [docs/PRD.md](docs/PRD.md) · Engineering milestones: [docs/ROADMAP.md](docs/ROADMAP.md).

## Architecture

| Crate | Role |
| :--- | :--- |
| `crates/kalab-core` | Zero-dependency domain model (`EditRecipe`, `Palette::DARK`/`LIGHT`, linear sRGB / Oklab color math, storage policy) |
| `crates/kalab-codec` | Pure-Rust decode/encode (JPEG, PNG, WebP, TIFF, EXIF, ICC, and M3 Camera RAW via `rawler`) |
| `crates/kalab-engine` | Scene-referred linear-`f32` tiled DAG renderer, SIMD kernels, histogram, masking, healing, 3D LUTs |
| `crates/kalab-ui` | Shared pure-Rust darkroom layout & `tiny-skia` widget renderer |
| `crates/kalab-app` | Native Windows (Win32) & Linux (Wayland/Niri) window shells and CLI |

## Footprint Targets

PRD budgets (measured numbers will replace targets as M1 lands):

| Metric | Lightroom Desktop (est.) | **Kalab Target** | CI Hard Cap |
| :--- | :--- | :--- | :--- |
| **Release binary** | ~2.5–4.0 GB installed | **≤ 4.5 MiB** (≤ 6.5 MiB w/ RAW) | **≤ 8.0 MiB** |
| **Private RAM (24 MP edit)** | 1.2–3.5 GB | **≤ 240 MB** | — |
| **Cold start → first preview** | 5,000–15,000 ms | **≤ 150 ms** | — |
| **Slider drag latency** | 16–50 ms | **≤ 16 ms (60 FPS)** | — |
| **Idle CPU / after close** | 1–5% / 5–12 daemons | **0.0% / 0 processes** | **0%** |

## Building

Requires Rust 1.88+ (edition 2024).

```bash
cargo test --workspace
cargo build --release -p kalab-app   # → target/release/kalab(.exe)
./target/release/kalab --version
```

## License

MIT — Ignatius Karel. See [LICENSE](LICENSE).
