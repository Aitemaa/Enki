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
}
