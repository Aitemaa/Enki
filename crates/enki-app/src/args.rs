//! Command-line parsing for the GUI, benchmarks, offscreen screenshots, and headless export.

use std::path::PathBuf;
use std::str::FromStr;

use enki_codec::{ExportFormat, ExportOptions};
use enki_core::lut::BuiltinLut;
use enki_core::theme::ThemeMode;
use enki_ui::ToolCategory;
use enki_ui::state::{ColorSubTab, LightSubTab};

/// Panel selected by `--panel`, including the sub-tabs reachable from the inspector.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Panel {
    pub tool: ToolCategory,
    pub light: LightSubTab,
    pub color: ColorSubTab,
    pub export: bool,
    pub shortcuts: bool,
}

#[derive(Debug, Clone)]
pub struct ScreenshotArgs {
    pub input: String,
    pub output: PathBuf,
    pub panel: Panel,
    pub filmstrip: bool,
    pub theme: Option<ThemeMode>,
    pub split: bool,
    pub actual_size: bool,
    pub builtin_lut: Option<BuiltinLut>,
    pub lut: Option<PathBuf>,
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
    pub preset: Option<String>,
    pub lut: Option<PathBuf>,
    pub lut_intensity: Option<f32>,
    pub picked_only: bool,
    pub options: ExportOptions,
}

#[derive(Debug, Clone)]
pub enum Command {
    Version,
    Help,
    BenchStartup(String),
    BenchPipeline(String, Option<String>, Option<PathBuf>),
    Screenshot(Box<ScreenshotArgs>),
    Export(Box<ExportArgs>),
    BatchExport(Box<ExportArgs>),
    Mcp,
    Tool {
        name: Option<String>,
        args: Option<String>,
        preview: Option<PathBuf>,
    },
    Gui(Vec<PathBuf>),
}

pub const PANELS: &str = "auto|crop|light|curve|color|point|grading|lut|effects|detail|optics|\
masking|heal|presets|versions|export|shortcuts";

fn parse_panel(name: &str) -> Result<Panel, String> {
    let mut p = Panel {
        tool: ToolCategory::Light,
        light: LightSubTab::Basic,
        color: ColorSubTab::Mix,
        export: false,
        shortcuts: false,
    };
    p.tool = match name.to_ascii_lowercase().as_str() {
        "auto" => ToolCategory::Auto,
        "crop" => ToolCategory::Crop,
        "light" => ToolCategory::Light,
        "curve" | "curves" => {
            p.light = LightSubTab::Curve;
            ToolCategory::Light
        }
        "color" | "hsl" => ToolCategory::Color,
        "point" => {
            p.color = ColorSubTab::Point;
            ToolCategory::Color
        }
        "grading" | "grade" => {
            p.color = ColorSubTab::Grading;
            ToolCategory::Color
        }
        "lut" => ToolCategory::Lut,
        "effects" | "fx" => ToolCategory::Effects,
        "detail" => ToolCategory::Detail,
        "optics" => ToolCategory::Optics,
        "masking" | "mask" => ToolCategory::Masking,
        "heal" => ToolCategory::Heal,
        "presets" | "preset" => ToolCategory::Presets,
        "versions" | "version" => ToolCategory::Versions,
        "export" => {
            p.export = true;
            ToolCategory::Light
        }
        "shortcuts" => {
            p.shortcuts = true;
            ToolCategory::Light
        }
        _ => return Err(format!("unknown panel '{name}' (use {PANELS})")),
    };
    Ok(p)
}

fn parse_lut(name: &str) -> Result<BuiltinLut, String> {
    match name.to_ascii_lowercase().as_str() {
        "warm" | "kodak" => Ok(BuiltinLut::KodakWarm),
        "cool" | "fuji" => Ok(BuiltinLut::FujiCool),
        "matte" | "cinema" => Ok(BuiltinLut::MatteCinema),
        "noir" | "mono" => Ok(BuiltinLut::NoirMono),
        _ => Err(format!(
            "unknown built-in LUT '{name}' (use warm|cool|matte|noir)"
        )),
    }
}

fn parse_format(name: &str) -> Result<ExportFormat, String> {
    ExportFormat::from_path(&PathBuf::from(format!("x.{name}")))
        .ok_or_else(|| format!("unknown format '{name}' (use jpg|png|webp|tiff)"))
}

struct Rest<I: Iterator<Item = String>>(I);

impl<I: Iterator<Item = String>> Rest<I> {
    fn value(&mut self, flag: &str) -> Result<String, String> {
        self.0.next().ok_or_else(|| format!("{flag} needs a value"))
    }

    fn path(&mut self, flag: &str) -> Result<PathBuf, String> {
        self.value(flag).map(PathBuf::from)
    }

    fn number<T: FromStr + PartialOrd>(&mut self, flag: &str, lo: T, hi: T) -> Result<T, String> {
        let text = self.value(flag)?;
        let v = text
            .parse::<T>()
            .map_err(|_| format!("{flag} needs a number, not '{text}'"))?;
        if v < lo || v > hi {
            return Err(format!("{flag} {text} is out of range"));
        }
        Ok(v)
    }
}

fn parse_export<I: Iterator<Item = String>>(
    mode: &str,
    rest: &mut Rest<I>,
) -> Result<ExportArgs, String> {
    let input = rest.path(mode)?;
    let batch = mode == "--batch-export";
    let (mut output, mut format) = (None, None);
    let mut args = ExportArgs {
        input,
        output: PathBuf::new(),
        recipe: None,
        preset: None,
        lut: None,
        lut_intensity: None,
        picked_only: false,
        options: ExportOptions::default(),
    };
    while let Some(flag) = rest.0.next() {
        let f = flag.as_str();
        match f {
            "-o" | "--output" => output = Some(rest.path(f)?),
            "--recipe" if !batch => args.recipe = Some(rest.path(f)?),
            "--preset" => args.preset = Some(rest.value(f)?),
            "--lut" => args.lut = Some(rest.path(f)?),
            "--lut-intensity" => args.lut_intensity = Some(rest.number(f, 0.0, 200.0)?),
            "--quality" => args.options.quality = rest.number(f, 50, 100)?,
            "--long-edge" => args.options.max_long_edge = Some(rest.number(f, 16, 60_000)?),
            "--format" => format = Some(parse_format(&rest.value(f)?)?),
            "--png" => format = Some(ExportFormat::Png),
            "--jpeg" | "--jpg" => format = Some(ExportFormat::Jpeg),
            "--16bit" => args.options.sixteen_bit = true,
            "--p3" => args.options.display_p3 = true,
            "--strip-exif" => args.options.keep_exif = false,
            "--name" if batch => args.options.name_template = rest.value(f)?,
            "--picked-only" if batch => args.picked_only = true,
            _ => return Err(format!("unknown {mode} option: {flag}")),
        }
    }
    args.output = output.ok_or_else(|| format!("{mode} requires -o <output>"))?;
    let named = (!batch)
        .then(|| ExportFormat::from_path(&args.output))
        .flatten();
    args.options.format = format.or(named).unwrap_or(ExportFormat::Jpeg);
    Ok(args)
}

pub fn parse_args(args: impl IntoIterator<Item = String>) -> Result<Command, String> {
    let mut rest = Rest(args.into_iter());
    let Some(first) = rest.0.next() else {
        return Ok(Command::Gui(Vec::new()));
    };
    match first.as_str() {
        "-V" | "--version" => Ok(Command::Version),
        "-h" | "--help" => Ok(Command::Help),
        "--bench-startup" => Ok(Command::BenchStartup(
            rest.0.next().unwrap_or_else(|| "demo".to_string()),
        )),
        "--bench-pipeline" => {
            let input = rest.0.next().unwrap_or_else(|| "demo".to_string());
            let (mut preset, mut lut) = (None, None);
            while let Some(flag) = rest.0.next() {
                match flag.as_str() {
                    "--preset" => preset = Some(rest.value(&flag)?),
                    "--lut" => lut = Some(rest.path(&flag)?),
                    _ => return Err(format!("unknown --bench-pipeline option: {flag}")),
                }
            }
            Ok(Command::BenchPipeline(input, preset, lut))
        }
        "--screenshot" => {
            let mut cfg = ScreenshotArgs {
                input: rest.value("--screenshot")?,
                output: rest.path("--screenshot <image>")?,
                panel: parse_panel("light")?,
                filmstrip: false,
                theme: None,
                split: false,
                actual_size: false,
                builtin_lut: None,
                lut: None,
                preset: None,
                width: 1440,
                height: 900,
                scale: 1.0,
            };
            while let Some(flag) = rest.0.next() {
                let f = flag.as_str();
                match f {
                    "--light" => cfg.theme = Some(ThemeMode::Light),
                    "--dark" => cfg.theme = Some(ThemeMode::Dark),
                    "--split" => cfg.split = true,
                    "--actual-size" => cfg.actual_size = true,
                    "--filmstrip" => cfg.filmstrip = true,
                    "--panel" => cfg.panel = parse_panel(&rest.value(f)?)?,
                    "--lut-builtin" => cfg.builtin_lut = Some(parse_lut(&rest.value(f)?)?),
                    "--lut" => cfg.lut = Some(rest.path(f)?),
                    "--preset" => cfg.preset = Some(rest.value(f)?),
                    "--width" => cfg.width = rest.number(f, 320, 7680)?,
                    "--height" => cfg.height = rest.number(f, 240, 4320)?,
                    "--scale" => cfg.scale = rest.number(f, 1.0, 4.0)?,
                    _ => return Err(format!("unknown --screenshot option: {flag}")),
                }
            }
            Ok(Command::Screenshot(Box::new(cfg)))
        }
        "--export" => Ok(Command::Export(Box::new(parse_export(&first, &mut rest)?))),
        "--batch-export" => Ok(Command::BatchExport(Box::new(parse_export(
            &first, &mut rest,
        )?))),
        "--mcp" => match rest.0.next() {
            None => Ok(Command::Mcp),
            Some(extra) => Err(format!("unknown --mcp option: {extra}")),
        },
        "--tool" => {
            let (mut name, mut args, mut preview) = (None, None, None);
            while let Some(part) = rest.0.next() {
                match part.as_str() {
                    "-o" | "--output" => preview = Some(rest.path(&part)?),
                    _ if name.is_none() && !part.starts_with('-') => name = Some(part),
                    _ if name.is_some() && args.is_none() => args = Some(part),
                    _ => return Err(format!("unknown --tool option: {part}")),
                }
            }
            if name.is_none() && preview.is_some() {
                return Err("--tool -o needs a tool name".to_string());
            }
            Ok(Command::Tool {
                name,
                args,
                preview,
            })
        }
        "--" => Ok(Command::Gui(rest.0.map(PathBuf::from).collect())),
        flag if flag.starts_with('-') && flag.len() > 1 => {
            Err(format!("unknown option: {flag} (try --help)"))
        }
        _ => {
            let paths = std::iter::once(first).chain(rest.0);
            Ok(Command::Gui(paths.map(PathBuf::from).collect()))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(line: &str) -> Result<Command, String> {
        parse_args(line.split_whitespace().map(str::to_string))
    }

    #[test]
    fn several_paths_open_together() {
        let Ok(Command::Gui(paths)) = parse("a.jpg b.cr3") else {
            panic!("expected the GUI command");
        };
        assert_eq!(paths.len(), 2);
    }

    #[test]
    fn export_format_follows_the_output_name_unless_given() {
        let Ok(Command::Export(a)) = parse("--export a.jpg -o b.tiff --16bit --p3") else {
            panic!("expected an export");
        };
        assert_eq!(a.options.format, ExportFormat::Tiff);
        assert!(a.options.sixteen_bit && a.options.display_p3);
        let Ok(Command::Export(a)) = parse("--export a.jpg -o b.out --format webp") else {
            panic!("expected an export");
        };
        assert_eq!(a.options.format, ExportFormat::WebP);
    }

    #[test]
    fn a_tool_call_takes_its_input_and_a_preview_file() {
        let Ok(Command::Tool {
            name,
            args,
            preview,
        }) = parse("--tool view_photo - -o a.jpg")
        else {
            panic!("expected a tool call");
        };
        assert_eq!(name.as_deref(), Some("view_photo"));
        assert_eq!(args.as_deref(), Some("-"));
        assert_eq!(preview, Some(PathBuf::from("a.jpg")));
    }

    #[test]
    fn mistakes_are_reported_instead_of_ignored() {
        for line in [
            "--export a.jpg",
            "--export a.jpg -o b.jpg --quality high",
            "--export a.jpg -o b.jpg --quality 900",
            "--export a.jpg -o b.jpg --picked-only",
            "--screenshot demo o.png --panel nope",
            "--screenshot demo o.png --width",
            "--nope",
            "--mcp now",
            "--tool -o a.jpg",
            "--tool view_photo {} extra",
        ] {
            assert!(parse(line).is_err(), "{line}");
        }
    }
}
