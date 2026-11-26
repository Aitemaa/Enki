//! Thin native binary entrypoint for Kalab (M0 scaffold).
//!
//! M1 will attach the native Win32 (`windows-sys`) and Linux Wayland (`wayrs-client`)
//! window backends plus `--bench-startup`, `--bench-pipeline`, `--screenshot`, and `--export`.

use std::env;
use std::process::ExitCode;

use kalab_core::theme::ThemeMode;
use kalab_core::{APP_ID, APP_NAME, APP_VERSION};

fn detect_theme_mode() -> ThemeMode {
    if let Ok(val) = env::var("KALAB_THEME") {
        match val.trim().to_ascii_lowercase().as_str() {
            "light" => return ThemeMode::Light,
            "dark" => return ThemeMode::Dark,
            _ => {}
        }
    }

    #[cfg(target_os = "linux")]
    {
        if let Some(mode) = detect_linux_gtk_theme() {
            return mode;
        }
    }

    ThemeMode::Dark
}

#[cfg(target_os = "linux")]
fn detect_linux_gtk_theme() -> Option<ThemeMode> {
    let config_dir = env::var_os("XDG_CONFIG_HOME")
        .map(std::path::PathBuf::from)
        .or_else(|| env::var_os("HOME").map(|h| std::path::PathBuf::from(h).join(".config")));

    if let Some(dir) = config_dir {
        let ini_path = dir.join("gtk-3.0").join("settings.ini");
        if let Ok(content) = std::fs::read_to_string(ini_path) {
            for line in content.lines() {
                let trimmed = line.trim();
                if let Some(v) = trimmed.strip_prefix("gtk-application-prefer-dark-theme")
                    && let Some((_, val)) = v.split_once('=')
                {
                    let val = val.trim().to_ascii_lowercase();
                    if val == "1" || val == "true" {
                        return Some(ThemeMode::Dark);
                    }
                    if val == "0" || val == "false" {
                        return Some(ThemeMode::Light);
                    }
                }
                if let Some(v) = trimmed.strip_prefix("gtk-theme-name")
                    && let Some((_, val)) = v.split_once('=')
                {
                    let lower = val.trim().to_ascii_lowercase();
                    if lower.ends_with("-dark") || lower.ends_with(":dark") {
                        return Some(ThemeMode::Dark);
                    }
                }
            }
        }
    }

    if let Ok(gtk_theme) = env::var("GTK_THEME") {
        let lower = gtk_theme.to_ascii_lowercase();
        if lower.contains(":dark") || lower.ends_with("-dark") {
            return Some(ThemeMode::Dark);
        }
    }

    None
}

fn print_help() {
    println!(
        "{APP_NAME} {APP_VERSION} — Instant native pure-Rust photo editor (ka-suite)\n\
         \n\
         Usage:\n\
         \x20 {APP_ID} [OPTIONS] [PATH...]\n\
         \n\
         Options:\n\
         \x20 -V, --version   Print version information\n\
         \x20 -h, --help      Print help information"
    );
}

fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    for arg in &args {
        match arg.as_str() {
            "-V" | "--version" => {
                println!("{APP_ID} {APP_VERSION}");
                return ExitCode::SUCCESS;
            }
            "-h" | "--help" => {
                print_help();
                return ExitCode::SUCCESS;
            }
            _ => {}
        }
    }

    let theme = detect_theme_mode();
    let tools = kalab_ui::ToolCategory::ALL.len();
    println!(
        "{APP_NAME} {APP_VERSION} (M0 scaffold, theme={theme:?}, {tools} tool categories). \
         Native darkroom UI lands in M1 — see docs/ROADMAP.md."
    );
    ExitCode::SUCCESS
}
