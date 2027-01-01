//! Enki Darkroom: instant native pure-Rust non-destructive photo editor (K·A·R·E·L·I suite).
#![cfg_attr(windows, windows_subsystem = "windows")]

mod agent;
mod args;
mod cli;
mod platform;
mod theme;

use std::env;
use std::process::ExitCode;
use std::time::Instant;

use enki_core::{APP_ID, APP_NAME, APP_VERSION};

use crate::args::{Command, PANELS, parse_args};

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
        "{APP_NAME} {APP_VERSION}: instant native photo editor

Usage:
  {APP_ID} [PATH...]                        Open photos or a folder
  {APP_ID} --version
  {APP_ID} --export <photo|demo> -o <file>  Export one photo with its saved edits
      [--recipe <file>] [export options]
  {APP_ID} --batch-export <folder> -o <folder>
      [--picked-only] [--name <template>] [export options]
  {APP_ID} --mcp                            Serve the agent tools over MCP (stdio)
  {APP_ID} --tool [<name> [<json>|-]] [-o <preview.jpg>]
                                        Run one agent tool, or list them all
  {APP_ID} --screenshot <photo|demo> <out.png>
      [--panel {PANELS}]
      [--light|--dark] [--split] [--filmstrip] [--actual-size]
      [--preset <name|file>] [--lut <file>] [--lut-builtin warm|cool|matte|noir]
      [--width <px>] [--height <px>] [--scale <n>]
  {APP_ID} --bench-startup <photo|demo>     Load timings and memory as JSON
  {APP_ID} --bench-pipeline <photo|demo>    Render timings as JSON
      [--preset <name|file>] [--lut <file>]

Export options:
  --format jpg|png|webp|tiff   --quality 50..100   --long-edge <px>
  --16bit   --p3   --strip-exif   --preset <name|file>
  --lut <file.cube>   --lut-intensity 0..200

Name templates may use {{name}} {{seq}} {{w}} {{h}} {{rating}}."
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

    if !matches!(cmd, Command::Gui(_) | Command::Mcp) {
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
        Command::BenchStartup(input) => cli::run_bench_startup(&input, start),
        Command::BenchPipeline(input, preset, lut) => {
            cli::run_bench_pipeline(&input, preset.as_deref(), lut.as_deref())
        }
        Command::Screenshot(cfg) => cli::run_screenshot(&cfg),
        Command::Export(cfg) => cli::run_export(&cfg),
        Command::BatchExport(cfg) => cli::run_batch_export(&cfg),
        Command::Mcp => agent::serve(),
        Command::Tool {
            name,
            args,
            preview,
        } => agent::run_tool(name.as_deref(), args.as_deref(), preview.as_deref()),
        Command::Gui(paths) => platform::run_gui(&paths),
    };

    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("error: {err}");
            ExitCode::FAILURE
        }
    }
}
