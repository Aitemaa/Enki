//! Native OS dark/light theme auto-detection (Windows Registry & Linux GTK/env).

use std::env;

use kalab_core::theme::ThemeMode;

pub fn detect_theme_mode() -> ThemeMode {
    if let Ok(val) = env::var("KALAB_THEME") {
        match val.trim().to_ascii_lowercase().as_str() {
            "light" => return ThemeMode::Light,
            "dark" => return ThemeMode::Dark,
            _ => {}
        }
    }

    #[cfg(windows)]
    {
        if let Some(mode) = detect_windows_theme() {
            return mode;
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

#[cfg(windows)]
fn detect_windows_theme() -> Option<ThemeMode> {
    use windows_sys::Win32::System::Registry::{
        HKEY, HKEY_CURRENT_USER, KEY_READ, REG_DWORD, RegCloseKey, RegOpenKeyExW, RegQueryValueExW,
    };

    let subkey: Vec<u16> = "Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize\0"
        .encode_utf16()
        .collect();
    let value_name: Vec<u16> = "AppsUseLightTheme\0".encode_utf16().collect();

    let mut hkey: HKEY = std::ptr::null_mut();
    // SAFETY: Valid NUL-terminated UTF-16 subkey path and out-pointer for HKEY.
    let status =
        unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, subkey.as_ptr(), 0, KEY_READ, &mut hkey) };
    if status != 0 {
        return None;
    }

    let mut data: u32 = 0;
    let mut data_len: u32 = std::mem::size_of::<u32>() as u32;
    let mut reg_type: u32 = 0;
    // SAFETY: `hkey` is open; `data` is a valid 4-byte aligned buffer of length `data_len`.
    let q = unsafe {
        RegQueryValueExW(
            hkey,
            value_name.as_ptr(),
            std::ptr::null_mut(),
            &mut reg_type,
            (&mut data as *mut u32).cast::<u8>(),
            &mut data_len,
        )
    };
    // SAFETY: Closing key handle obtained from `RegOpenKeyExW`.
    unsafe { RegCloseKey(hkey) };

    if q == 0 && reg_type == REG_DWORD {
        Some(if data == 0 {
            ThemeMode::Dark
        } else {
            ThemeMode::Light
        })
    } else {
        None
    }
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
