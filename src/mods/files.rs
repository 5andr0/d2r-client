//! The files mods keep outside the game: settings, tokens, stored builds.

use std::path::{Path, PathBuf};

/// `<config root>/<mod id>`, a mod's own directory.
pub fn directory(mod_id: &str) -> Option<PathBuf> {
    Some(d2r_assets::app_paths::config_root()?.join(mod_id))
}

/// Writes the part of a bundled mod that runs in the local game server. The server reads mods only from the mods
/// directory and only the `enabled` value of their manifests. A mod that was never on leaves no files.
///
/// Only files that the client wrote itself are replaced, also those of another version of it, and the `known` contents.
/// When one of them is somebody else's, nothing is written.
pub fn install_server_part(mods: &Path, mod_id: &str, manifest: &str, module: &[u8], known: &[&[u8]], on: bool) -> Result<(), String> {
    let dir = mods.join(mod_id);
    let on_text = manifest.replace("enabled = false", "enabled = true");
    let record = dir.join(WRITTEN_FILES);
    let mut written: Vec<String> = match read_present(&record)? {
        Some(bytes) => String::from_utf8_lossy(&bytes).lines().map(|l| l.trim().to_string()).collect(),
        None => Vec::new(),
    };
    let own = [module, manifest.as_bytes(), on_text.as_bytes()];
    let mut stale = Vec::new();
    for (name, bytes) in [("server.wasm", module), ("mod.toml", if on { on_text.as_bytes() } else { manifest.as_bytes() })] {
        let path = dir.join(name);
        let present = read_present(&path)?;
        if present.as_deref().is_some_and(|p| !own.contains(&p) && !known.contains(&p) && !written.contains(&digest(p))) {
            return Err(format!("{} was changed or comes from somebody else, so it stays as it is. Move it away to use the one of the client.", path.display()));
        }
        if present.as_deref() != Some(bytes) && (on || present.is_some()) {
            stale.push((path, bytes));
        }
    }
    // First the record: a stop in between must not make the files look like somebody else's.
    let before = written.len();
    for (_, bytes) in &stale {
        let hash = digest(bytes);
        if !written.contains(&hash) {
            written.push(hash);
        }
    }
    if written.len() > before {
        write_file(&record, (written.join("\n") + "\n").as_bytes())?;
    }
    stale.into_iter().try_for_each(|(path, bytes)| write_file(&path, bytes))
}

/// The SHA-256 of every file that a client wrote into the directory of a server part, one in each line.
pub const WRITTEN_FILES: &str = "written-by-client.sha256";

/// The SHA-256 in hexadecimal digits.
pub fn digest(bytes: &[u8]) -> String {
    use sha2::Digest;
    sha2::Sha256::digest(bytes).iter().map(|b| format!("{b:02x}")).collect()
}

/// `None` only when there is no such file.
fn read_present(path: &Path) -> Result<Option<Vec<u8>>, String> {
    match std::fs::read(path) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("{}: {e}", path.display())),
    }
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
