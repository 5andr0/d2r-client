//! CPU results from the same default-equipment loader as bestiary_census.
use crate::bestiary_view::{self as view, SourceIssue, load_preview_actor};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

pub struct Pose {
    set: std::sync::Arc<d2r_render::map_actor::ActorSet>,
    pub entity: String,
    pub archive: Option<String>,
    pub posed: BTreeSet<String>,
    pub aliases: BTreeMap<String, String>,
    pub failures: BTreeMap<String, String>,
    pub note: String,
}

#[derive(Debug)]
pub enum Unposed {
    Invisible(String),
    EffectsOnly(String, Vec<String>),
    MissingBody {
        entity: String,
        skeleton: Option<String>,
        models: Vec<String>,
        archives: Vec<String>,
    },
    LoadFailure(String),
}

pub fn default_weapon(weapon: Option<(String, String)>) -> Option<(String, String)> {
    view::equipped_weapon(weapon)
}

pub fn load(root: &Path, dir: &str, weapon: Option<(String, String)>) -> Result<Pose, Unposed> {
    let actor = load_preview_actor(root, dir, weapon.clone(), None, &wgpu::Limits::default()).map_err(|error| {
        // Only a failed load needs a source probe. Preserve unavailable/invalid data as failures
        // unless the loader explicitly reports an invisible actor, effects only or missing assets.
        let game = d2r_assets::gamefiles::require();
        let read = |path: &str| game.read(path).map_err(|e| format!("{path}: {e}"));
        let parts = view::PartRequest::default();
        let row2 = view::parts::resolve_row2(&read, dir, None, &parts);
        match view::source_parts_for(dir, None, weapon.as_ref(), &parts, &row2, &read) {
            Err(SourceIssue::Invisible(entity)) => Unposed::Invisible(entity),
            Err(SourceIssue::EffectsOnly { entity_path, effects }) => Unposed::EffectsOnly(entity_path, effects),
            Err(SourceIssue::MissingBody {
                entity_path,
                skeleton,
                models,
                archives,
            }) => Unposed::MissingBody {
                entity: entity_path,
                skeleton,
                models,
                archives,
            },
            _ => Unposed::LoadFailure(error),
        }
    })?;
    Ok(Pose {
        set: actor.set,
        entity: actor.entity_path,
        archive: actor.animation_path,
        posed: actor.clouds.into_keys().collect(),
        aliases: actor.clip_aliases,
        failures: actor.clip_failures,
        note: actor.note,
    })
}

impl Pose {
    pub fn moves(&self, clip: &str) -> bool {
        let duration = self.set.duration(clip).unwrap();
        let (start, _) = self.set.skin(clip, 0.).unwrap();
        let (later, _) = self.set.skin(clip, 0.4 * duration).unwrap();
        start != later
    }
}
