//! Native windowing backends: Wayland on Linux and Win32 on Windows.

#[cfg(target_os = "linux")]
mod dialogs;
#[cfg(target_os = "linux")]
mod keymap;
#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
pub use linux::run_gui;

#[cfg(windows)]
mod windows;
#[cfg(windows)]
pub use windows::run_gui;

#[cfg(not(any(target_os = "linux", windows)))]
pub fn run_gui(_paths: &[std::path::PathBuf]) -> Result<(), String> {
    Err("Enki Darkroom supports Windows 10/11 and Linux (Wayland).".to_string())
}
