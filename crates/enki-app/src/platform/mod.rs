//! Native OS windowing backends (Linux Wayland/Niri and Windows Win32).

#[cfg(target_os = "linux")]
pub mod linux;

#[cfg(windows)]
pub mod windows;
