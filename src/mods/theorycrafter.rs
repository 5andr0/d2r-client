//! Theorycrafter: an item and hero editor, damage numbers and log, and game tools for the assistant.
//!
//! The mod has two parts. This native plugin holds the tables, the tools and the shared state; the window draws
//! them (`presentation/window/theorycrafter.rs`) and the local game worker carries them out. The Wasm module
//! `mods/theorycrafter/server.wasm` runs in the local game server and reports the hits it has applied.
//!
//! Nothing works outside a private local game: see [`hub::Hosted`].

pub mod build;
pub mod calc;
pub mod damage;
pub mod data;
pub mod describe;
pub mod draft;
pub mod edits;
pub mod hub;
pub mod kb;
pub mod panel;
pub mod settings;
pub mod tools;
pub mod view;
pub mod words;

use std::path::{Path, PathBuf};
use std::sync::Arc;

use d2_mod::{ModContext, ModError, ModManifest, ModPlugin, ModResult, PluginMetadata};

use crate::mods::assistant::extensions::{Extension, Runner, Tool, extensions};
use crate::mods::files::write_file;
use hub::hub;

pub const MOD_ID: &str = "theorycrafter";
pub const VERSION: &str = "0.1.0";
pub const BUNDLED_MANIFEST_TOML: &str = include_str!("../../mods/theorycrafter/mod.toml");
const SERVER_MODULE: &[u8] = include_bytes!("../../mods/theorycrafter/server.wasm");

/// The manifest for registration without a mod directory. The server module is not for the client.
pub fn bundled_manifest() -> ModResult<ModManifest> {
    let mut manifest = ModManifest::parse_toml(BUNDLED_MANIFEST_TOML)?;
    manifest.wasm_module = None;
    Ok(manifest)
}

/// What the Mods panel shows while the mod has no directory of its own.
pub fn bundled_display_meta(id: &str) -> Option<super::ragdoll_physics::BundledModDisplayMeta> {
    let manifest = (id == MOD_ID).then(|| ModManifest::parse_toml(BUNDLED_MANIFEST_TOML).ok())??;
    Some(super::ragdoll_physics::BundledModDisplayMeta {
        author: "5andr0".to_owned(),
        description: manifest.description,
        source_label: "Bundled (mods/theorycrafter)".to_owned(),
        layer_summary: "native plugin, wasm:server.wasm".to_owned(),
    })
}

#[derive(Default)]
pub struct TheorycrafterPlugin;

impl ModPlugin for TheorycrafterPlugin {
    fn metadata(&self) -> PluginMetadata {
        PluginMetadata::new(MOD_ID, "Theorycrafter", VERSION)
    }

    fn on_enable(&mut self, _ctx: &mut ModContext) -> ModResult<()> {
        if let Some(dir) = crate::mods_ui::current_config().effective_dir() {
            install_server_part(&dir, true).map_err(ModError::Plugin)?;
        }
        hub().set_enabled(true);
        extensions().register(MOD_ID, extension());
        Ok(())
    }

    fn on_disable(&mut self, _ctx: &mut ModContext) -> ModResult<()> {
        hub().set_enabled(false);
        extensions().remove(MOD_ID);
        if let Some(dir) = crate::mods_ui::current_config().effective_dir() {
            install_server_part(&dir, false).map_err(ModError::Plugin)?;
        }
        Ok(())
    }
}

/// What the mod gives the assistant. Its prompts are in the manifest.
fn extension() -> Extension {
    let tools = tools::TOOLS.iter().map(|t| Tool {
        name: t.name.into(),
        description: t.description.into(),
        schema: t.schema(),
        writes: t.writes,
        // The tables can be read anywhere. What needs the hero says so itself.
        online: !t.writes,
        run: Runner::Native(Arc::new(|arguments| tools::call(hub(), t.name, arguments))),
    });
    Extension {
        title: "Theorycrafter".into(),
        instructions: tools::INSTRUCTIONS.into(),
        tools: tools.collect(),
        prompts: Vec::new(),
        words: Some(Arc::new(|| words::words(hub()))),
    }
}

/// The game server reads mods only from the mods directory and only the `enabled` value of their manifests. It has no
/// assistant, so its copy does not ask for one.
fn install_server_part(mods: &Path, on: bool) -> Result<(), String> {
    let dir = mods.join(MOD_ID);
    let manifest = BUNDLED_MANIFEST_TOML.replace("dependencies = [\"assistant\"]", "dependencies = []");
    let manifest = if on { manifest.replace("enabled = false", "enabled = true") } else { manifest };
    for (name, bytes) in [("server.wasm", SERVER_MODULE), ("mod.toml", manifest.as_bytes())] {
        let path = dir.join(name);
        let present = std::fs::read(&path).ok();
        if present.as_deref() != Some(bytes) && (on || present.is_some()) {
            write_file(&path, bytes)?;
        }
    }
    Ok(())
}

/// A build name that is safe as a file name.
pub fn build_name(name: &str) -> Result<String, String> {
    let name = name.trim();
    let fits = !name.is_empty() && name.chars().count() <= 40 && name.chars().all(|c| c.is_alphanumeric() || matches!(c, ' ' | '-' | '_' | '+'));
    // Windows opens devices by these names, whatever the extension is.
    let device = ["con", "prn", "aux", "nul"].contains(&name.to_ascii_lowercase().as_str())
        || (name.len() == 4 && ["com", "lpt"].iter().any(|d| name.to_ascii_lowercase().starts_with(d)) && name.ends_with(|c: char| c.is_ascii_digit()));
    if fits && !device { Ok(name.to_string()) } else { Err("a build name is 1 to 40 letters, digits, spaces, - _ or +".into()) }
}

/// Stored builds of one character, as copies of its save.
pub struct BuildFiles(PathBuf);

impl BuildFiles {
    pub fn of(character: &str) -> Result<Self, String> {
        Ok(Self(settings::directory().ok_or("no settings directory")?.join("builds").join(build_name(character)?.to_lowercase())))
    }

    fn names(&self) -> Vec<String> {
        let mut names: Vec<_> = std::fs::read_dir(&self.0)
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|e| Some(e.file_name().to_str()?.strip_suffix(".d2s")?.to_string()))
            .collect();
        names.sort();
        names
    }
}

impl edits::Builds for BuildFiles {
    fn store(&self, name: &str, save: &[u8]) -> Result<(), String> {
        write_file(&self.0.join(format!("{}.d2s", build_name(name)?)), save)
    }

    fn load(&self, name: &str) -> Result<Vec<u8>, String> {
        std::fs::read(self.0.join(format!("{}.d2s", build_name(name)?))).map_err(|_| format!("there is no build '{name}'"))
    }
}

pub fn builds_of(character: &str) -> Vec<String> {
    BuildFiles::of(character).map(|b| b.names()).unwrap_or_default()
}

/// Applies the queued edits of a character to its save image. `None` when nothing waits for it.
pub fn edited_save(character: &str, edition: u8, save: &[u8]) -> Option<Result<Applied, String>> {
    let hub = hub();
    let queued = if hub.enabled() { hub.edits_for(character) } else { Vec::new() };
    if queued.is_empty() {
        return None;
    }
    let apply = || {
        let data = data::Data::for_edition(edition)?;
        let wanted: Vec<_> = queued.iter().map(|q| q.edit.clone()).collect();
        let (bytes, outcomes) = edits::apply(&data, save, &wanted, &BuildFiles::of(character)?)?;
        Ok(Applied { bytes, outcomes, queued: queued.clone() })
    };
    Some(apply())
}

/// An edited save that is not written yet.
pub struct Applied {
    pub bytes: Vec<u8>,
    outcomes: Vec<edits::Outcome>,
    queued: Vec<hub::Queued>,
}

impl Applied {
    /// Call once the save is written: the edits leave the queue.
    pub fn done(self) {
        hub().applied(&self.queued, &self.outcomes);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use edits::Builds;

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("theorycrafter-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn the_server_part_follows_the_switch() {
        let manifest = bundled_manifest().unwrap();
        assert_eq!((manifest.id.as_str(), manifest.version.as_str(), manifest.enabled), (MOD_ID, VERSION, false));
        let mods = temp("mods");
        install_server_part(&mods, false).unwrap();
        assert!(!mods.exists(), "a mod that was never on leaves no files");
        for on in [true, false, true] {
            install_server_part(&mods, on).unwrap();
            let text = std::fs::read_to_string(mods.join(MOD_ID).join("mod.toml")).unwrap();
            let manifest = ModManifest::parse_toml(&text).unwrap();
            assert!(manifest.enabled == on && manifest.dependencies.is_empty(), "the server has no assistant");
        }
        assert_eq!(std::fs::read(mods.join(MOD_ID).join("server.wasm")).unwrap(), SERVER_MODULE);
        std::fs::remove_dir_all(mods).unwrap();
    }

    #[test]
    fn the_assistant_gets_every_tool_and_prompt() {
        assert_eq!(bundled_manifest().unwrap().dependencies, [crate::mods::assistant::MOD_ID]);
        let all = crate::mods::assistant::extensions::Extensions::default();
        all.register(MOD_ID, extension());
        let declared = crate::mods::assistant::extensions::Manifest { mod_id: MOD_ID.into(), name: "Theorycrafter".into(), toml: BUNDLED_MANIFEST_TOML.into() };
        assert_eq!(all.declare(vec![declared]), []);
        assert_eq!(all.tools().len(), tools::TOOLS.len());
        assert!(all.tools().iter().all(|t| t.name.len() <= 50));
        for prompt in ["hero-check", "build-plan", "damage", "item"] {
            assert!(all.prompt(MOD_ID, prompt).is_some(), "{prompt}");
        }
    }

    #[test]
    fn builds_are_files_with_safe_names() {
        for bad in ["", "../x", "a/b", "a\\b", "con", "COM1", "a.b", &"x".repeat(41)] {
            assert!(build_name(bad).is_err(), "{bad}");
        }
        let builds = BuildFiles(temp("builds"));
        assert!(builds.load("Fire Wall").is_err());
        builds.store("Fire Wall", b"one").unwrap();
        builds.store("Blizzard+", b"two").unwrap();
        assert_eq!(builds.names(), ["Blizzard+", "Fire Wall"]);
        assert_eq!(builds.load(" Fire Wall ").unwrap(), b"one");
        std::fs::remove_dir_all(&builds.0).unwrap();
    }
}
