//! User settings stored as a small hand-editable `config.toml`.

use std::env;
use std::fs;
use std::path::PathBuf;

use enki_core::storage::StoragePolicy;

use crate::recipe_io::{default_data_dir, write_atomic};

/// Canvas surround behind the photo.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CanvasMat {
    #[default]
    Theme,
    NeutralGray,
    Black,
}

impl CanvasMat {
    pub const fn next(self) -> Self {
        match self {
            Self::Theme => Self::NeutralGray,
            Self::NeutralGray => Self::Black,
            Self::Black => Self::Theme,
        }
    }

    pub const fn key(self) -> &'static str {
        match self {
            Self::Theme => "theme",
            Self::NeutralGray => "gray",
            Self::Black => "black",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Config {
    pub storage: StoragePolicy,
    pub mat: CanvasMat,
}

/// `$XDG_CONFIG_HOME/enki/config.toml` or `%APPDATA%\enki\config.toml`.
pub fn config_path() -> PathBuf {
    let dir = if cfg!(windows) {
        default_data_dir()
    } else if let Some(xdg) = env::var_os("XDG_CONFIG_HOME").filter(|v| !v.is_empty()) {
        PathBuf::from(xdg).join("enki")
    } else if let Some(home) = env::var_os("HOME") {
        PathBuf::from(home).join(".config").join("enki")
    } else {
        default_data_dir()
    };
    dir.join("config.toml")
}

impl Config {
    pub fn load() -> Self {
        fs::read_to_string(config_path())
            .map(|t| Self::parse(&t))
            .unwrap_or_default()
    }

    /// Unknown keys and malformed values fall back to defaults.
    pub fn parse(text: &str) -> Self {
        let mut c = Self::default();
        for (key, value) in text.lines().filter_map(split_line) {
            match (key, value) {
                ("sidecar", "true") => c.storage = StoragePolicy::Sidecar,
                ("canvas_mat", "gray") => c.mat = CanvasMat::NeutralGray,
                ("canvas_mat", "black") => c.mat = CanvasMat::Black,
                _ => {}
            }
        }
        c
    }

    /// Rewrites Enki's keys in `text`, leaving comments and other lines untouched.
    pub fn merge_into(&self, text: &str) -> String {
        let sidecar = self.storage == StoragePolicy::Sidecar;
        let mut pending = vec![
            ("sidecar", format!("sidecar = {sidecar}")),
            ("canvas_mat", format!("canvas_mat = \"{}\"", self.mat.key())),
        ];
        let mut out = String::new();
        for line in text.lines() {
            let hit = split_line(line).and_then(|(k, _)| pending.iter().position(|p| p.0 == k));
            match hit {
                Some(i) => out.push_str(&pending.remove(i).1),
                None => out.push_str(line),
            }
            out.push('\n');
        }
        for (_, line) in pending {
            out.push_str(&line);
            out.push('\n');
        }
        out
    }

    pub fn save(&self) -> Result<(), String> {
        let path = config_path();
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir).map_err(|e| format!("Cannot create the config folder: {e}"))?;
        }
        let old = fs::read_to_string(&path).unwrap_or_default();
        write_atomic(&path, self.merge_into(&old).as_bytes())
            .map_err(|e| format!("Cannot save settings: {e}"))
    }
}

fn split_line(line: &str) -> Option<(&str, &str)> {
    let (k, v) = line.split_once('=')?;
    let v = v.split('#').next().unwrap_or("").trim().trim_matches('"');
    let k = k.trim();
    (!k.starts_with('#')).then_some((k, v))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_round_trip_and_preserve_foreign_lines() {
        let c = Config {
            storage: StoragePolicy::Sidecar,
            mat: CanvasMat::Black,
        };
        let text = c.merge_into("# mine\nfuture = 3\nsidecar = false # note\n");
        assert_eq!(Config::parse(&text), c);
        assert!(text.contains("# mine") && text.contains("future = 3"));
        assert_eq!(text.matches("sidecar").count(), 1);
        assert_eq!(Config::parse("canvas_mat = 9\n=\n"), Config::default());
    }
}
