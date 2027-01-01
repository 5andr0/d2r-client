//! The files mods keep outside the game: settings, tokens, stored builds.

use std::path::{Path, PathBuf};

/// `<config root>/<mod id>`, a mod's own directory.
pub fn directory(mod_id: &str) -> Option<PathBuf> {
    Some(d2r_assets::app_paths::config_root()?.join(mod_id))
}

/// Writes a file next to its target first, so that a stop in between leaves the old file.
pub fn write_file(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let text = |e: std::io::Error| format!("{}: {e}", path.display());
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(text)?;
    }
    let staged = path.with_extension("new");
    std::fs::write(&staged, bytes).map_err(text)?;
    std::fs::rename(&staged, path).map_err(text)
}
