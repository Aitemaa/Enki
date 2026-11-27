//! Best-practice non-destructive storage policy (per-user edit store + opt-in sidecars).

use std::path::{Path, PathBuf};

/// Where non-destructive edit recipes are persisted.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum StoragePolicy {
    /// Default best practice: store edits in the per-user app data directory
    /// (`%APPDATA%\kalab\edits` / `$XDG_DATA_HOME/kalab/edits`) so photo folders stay clean.
    #[default]
    UserStore,
    /// Opt-in portable workflow: write `<photo>.kalab.json` next to the source photo.
    Sidecar,
}

/// Computes the opt-in sidecar path (`<photo>.kalab.json`) for a source image.
pub fn sidecar_path_for(photo: &Path) -> PathBuf {
    let mut os = photo.as_os_str().to_os_string();
    os.push(".kalab.json");
    PathBuf::from(os)
}

/// Computes the per-user edit store recipe path given a content key (hex digest).
pub fn user_store_recipe_path(data_dir: &Path, content_key: &str) -> PathBuf {
    data_dir.join("edits").join(format!("{content_key}.json"))
}

/// Computes a fast deterministic 64-bit FNV-1a content key from file length + header bytes.
pub fn content_key(file_len: u64, head_bytes: &[u8]) -> String {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for b in file_len.to_le_bytes() {
        hash ^= b as u64;
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    for &b in head_bytes.iter().take(65_536) {
        hash ^= b as u64;
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("{hash:016x}_{file_len}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sidecar_appends_kalab_json() {
        let p = sidecar_path_for(Path::new("/photos/IMG_001.CR3"));
        assert_eq!(p, PathBuf::from("/photos/IMG_001.CR3.kalab.json"));
    }

    #[test]
    fn user_store_places_recipes_under_edits() {
        let p = user_store_recipe_path(Path::new("/home/user/.local/share/kalab"), "abcd1234");
        assert_eq!(
            p,
            PathBuf::from("/home/user/.local/share/kalab/edits/abcd1234.json")
        );
    }

    #[test]
    fn content_key_is_stable_and_sensitive() {
        let k1 = content_key(1024, b"hello");
        let k2 = content_key(1024, b"hello");
        let k3 = content_key(1024, b"hellp");
        assert_eq!(k1, k2);
        assert_ne!(k1, k3);
    }
}
