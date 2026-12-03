//! Command-line argument parsing for Enki Darkroom GUI, benchmarks, offscreen screenshots, and headless export.

use std::path::PathBuf;

use enki_codec::ExportFormat;
use enki_core::lut::BuiltinLut;
use enki_core::theme::ThemeMode;
use enki_ui::ToolCategory;

#[derive(Debug, Clone)]
pub struct ScreenshotArgs {
    pub input: String,
    pub output: PathBuf,
    pub panel: ToolCategory,
    pub theme: Option<ThemeMode>,
    pub split_wipe: bool,
    pub builtin_lut: Option<BuiltinLut>,
    pub lut_path: Option<PathBuf>,
    pub preset: Option<String>,
    pub width: u32,
    pub height: u32,
    pub scale: f32,
}

#[derive(Debug, Clone)]
pub struct ExportArgs {
    pub input: PathBuf,
    pub output: PathBuf,
    pub recipe: Option<PathBuf>,
    pub lut: Option<PathBuf>,
    pub lut_intensity: Option<f32>,
    pub quality: u8,
    pub max_long_edge: Option<u32>,
    pub format: Option<ExportFormat>,
}

#[derive(Debug, Clone)]
pub enum Command {
    Version,
    Help,
    BenchStartup { input: String },
    BenchPipeline { input: String, lut: Option<PathBuf> },
    Screenshot(ScreenshotArgs),
    Export(ExportArgs),
    Gui { path: Option<PathBuf> },
}

pub fn parse_args(args: impl IntoIterator<Item = String>) -> Result<Command, String> {
    let mut it = args.into_iter().peekable();
    let Some(first) = it.next() else {
        return Ok(Command::Gui { path: None });
    };

    match first.as_str() {
        "-V" | "--version" => Ok(Command::Version),
        "-h" | "--help" => Ok(Command::Help),
        "--bench-startup" => {
            let input = it.next().unwrap_or_else(|| "demo".to_string());
            Ok(Command::BenchStartup { input })
        }
        "--bench-pipeline" => {
            let input = it.next().unwrap_or_else(|| "demo".to_string());
            let mut lut = None;
            while let Some(flag) = it.next() {
                if flag == "--lut" {
                    lut = it.next().map(PathBuf::from);
                }
            }
            Ok(Command::BenchPipeline { input, lut })
        }
        "--screenshot" => {
            let input = it
                .next()
                .ok_or_else(|| "--screenshot requires <image|demo> <out.png>".to_string())?;
            let output = PathBuf::from(
                it.next()
                    .ok_or_else(|| "--screenshot requires <out.png>".to_string())?,
            );
            let mut cfg = ScreenshotArgs {
                input,
                output,
                panel: ToolCategory::Light,
                theme: None,
                split_wipe: false,
                builtin_lut: None,
                lut_path: None,
                preset: None,
                width: 1440,
                height: 900,
                scale: 1.0,
            };
            while let Some(flag) = it.next() {
                match flag.as_str() {
                    "--light" => cfg.theme = Some(ThemeMode::Light),
                    "--dark" => cfg.theme = Some(ThemeMode::Dark),
                    "--split" => cfg.split_wipe = true,
                    "--panel" => {
                        let p = it.next().unwrap_or_default().to_ascii_lowercase();
                        cfg.panel = match p.as_str() {
                            "auto" => ToolCategory::Auto,
                            "crop" => ToolCategory::Crop,
                            "color" | "hsl" => ToolCategory::Color,
                            "lut" => ToolCategory::Lut,
                            _ => ToolCategory::Light,
                        };
                    }
                    "--lut-builtin" => {
                        let name = it.next().unwrap_or_default().to_ascii_lowercase();
                        cfg.builtin_lut = match name.as_str() {
                            "warm" | "kodak" => Some(BuiltinLut::KodakWarm),
                            "cool" | "fuji" => Some(BuiltinLut::FujiCool),
                            "matte" | "cinema" => Some(BuiltinLut::MatteCinema),
                            "noir" | "mono" => Some(BuiltinLut::NoirMono),
                            _ => None,
                        };
                    }
                    "--lut" => cfg.lut_path = it.next().map(PathBuf::from),
                    "--preset" => cfg.preset = it.next(),
                    "--width" => {
                        if let Some(v) = it.next().and_then(|s| s.parse::<u32>().ok()) {
                            cfg.width = v.clamp(640, 3840);
                        }
                    }
                    "--height" => {
                        if let Some(v) = it.next().and_then(|s| s.parse::<u32>().ok()) {
                            cfg.height = v.clamp(400, 2160);
                        }
                    }
                    "--scale" => {
                        if let Some(v) = it.next().and_then(|s| s.parse::<f32>().ok()) {
                            cfg.scale = v.clamp(1.0, 2.0);
                        }
                    }
                    other => return Err(format!("unknown --screenshot option: {other}")),
                }
            }
            Ok(Command::Screenshot(cfg))
        }
        "--export" => {
            let input = PathBuf::from(
                it.next()
                    .ok_or_else(|| "--export requires <input-image> -o <out-file>".to_string())?,
            );
            let mut output = None;
            let mut recipe = None;
            let mut lut = None;
            let mut lut_intensity = None;
            let mut quality = 92u8;
            let mut max_long_edge = None;
            let mut format = None;

            while let Some(flag) = it.next() {
                match flag.as_str() {
                    "-o" | "--output" => output = it.next().map(PathBuf::from),
                    "--recipe" => recipe = it.next().map(PathBuf::from),
                    "--lut" => lut = it.next().map(PathBuf::from),
                    "--lut-intensity" => {
                        lut_intensity = it.next().and_then(|s| s.parse::<f32>().ok());
                    }
                    "--quality" => {
                        if let Some(q) = it.next().and_then(|s| s.parse::<u8>().ok()) {
                            quality = q.clamp(50, 100);
                        }
                    }
                    "--long-edge" => {
                        max_long_edge = it.next().and_then(|s| s.parse::<u32>().ok());
                    }
                    "--png" => format = Some(ExportFormat::Png),
                    "--jpeg" | "--jpg" => format = Some(ExportFormat::Jpeg),
                    other => return Err(format!("unknown --export option: {other}")),
                }
            }

            let output = output.ok_or_else(|| "--export requires -o <output-path>".to_string())?;
            Ok(Command::Export(ExportArgs {
                input,
                output,
                recipe,
                lut,
                lut_intensity,
                quality,
                max_long_edge,
                format,
            }))
        }
        other if other.starts_with('-') => Err(format!("unknown option: {other} (try --help)")),
        path => Ok(Command::Gui {
            path: Some(PathBuf::from(path)),
        }),
    }
}
