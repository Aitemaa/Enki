//! Kalab — instant native pure-Rust non-destructive photo editor (ka-suite).
#![cfg_attr(windows, windows_subsystem = "windows")]

mod args;
mod cli;
mod platform;
mod theme;

use std::env;
use std::process::ExitCode;
use std::time::Instant;

use kalab_core::{APP_ID, APP_NAME, APP_VERSION};

use crate::args::{Command, parse_args};

#[cfg(windows)]
fn attach_parent_console() {
    use windows_sys::Win32::System::Console::{ATTACH_PARENT_PROCESS, AttachConsole};
    // SAFETY: Attaching to parent console when invoked from CLI (no-op if launched via Explorer).
    unsafe {
        let _ = AttachConsole(ATTACH_PARENT_PROCESS);
    }
}

fn print_help() {
    println!(
        "{APP_NAME} {APP_VERSION} — Instant native pure-Rust photo editor (ka-suite)\n\
         \n\
         Usage:\n\
         \x20 {APP_ID} [PATH]                                  Open image or folder in GUI\n\
         \x20 {APP_ID} --version                               Print version\n\
         \x20 {APP_ID} --bench-startup <image|demo>            JSON startup & RAM timings\n\
         \x20 {APP_ID} --bench-pipeline <image|demo> [--lut f] JSON DAG & export timings\n\
         \x20 {APP_ID} --screenshot <image|demo> <out.png>     Offscreen UI render\n\
         \x20         [--panel light|curve|color|grading|lut|effects|presets|versions|crop|auto]\n\
         \x20         [--light] [--split] [--filmstrip] [--preset <name>] [--lut-builtin warm|cool|matte|noir]\n\
         \x20 {APP_ID} --export <image> -o <out>               Headless export\n\
         \x20         [--recipe f.json] [--lut f.cube] [--lut-intensity 100] [--quality 92]\n\
         \x20 {APP_ID} --batch-export <dir> -o <out-dir>       Batch folder export\n\
         \x20         [--preset <name>] [--lut f.cube] [--picked-only] [--png|--jpeg] [--quality 92]"
    );
}

fn main() -> ExitCode {
    let start = Instant::now();
    let cmd = match parse_args(env::args().skip(1)) {
        Ok(c) => c,
        Err(err) => {
            #[cfg(windows)]
            attach_parent_console();
            eprintln!("error: {err}");
            return ExitCode::FAILURE;
        }
    };

    if !matches!(cmd, Command::Gui { .. }) {
        #[cfg(windows)]
        attach_parent_console();
    }

    let result = match cmd {
        Command::Version => {
            println!("{APP_ID} {APP_VERSION}");
            Ok(())
        }
        Command::Help => {
            print_help();
            Ok(())
        }
        Command::BenchStartup { input } => cli::run_bench_startup(&input, start),
        Command::BenchPipeline { input, lut } => cli::run_bench_pipeline(&input, lut.as_deref()),
        Command::Screenshot(cfg) => cli::run_screenshot(&cfg),
        Command::Export(cfg) => cli::run_export(&cfg),
        Command::BatchExport(cfg) => cli::run_batch_export(&cfg),
        Command::Gui { path } => {
            #[cfg(target_os = "linux")]
            {
                platform::linux::run_gui(path.as_deref())
            }
            #[cfg(windows)]
            {
                platform::windows::run_gui(path.as_deref())
            }
            #[cfg(not(any(target_os = "linux", windows)))]
            {
                let _ = path;
                Err("Kalab GUI supports Windows 10/11 and Linux (Wayland).".to_string())
            }
        }
    };

    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("error: {err}");
            ExitCode::FAILURE
        }
    }
}
