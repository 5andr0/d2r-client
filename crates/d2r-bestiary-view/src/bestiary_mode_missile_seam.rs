//! Client test seam of the plain monstats mode missiles (`skills::mode_missile`, monster-fx3 and
//! mode-missile). The copied viewer test modules do not build in this crate (lib.rs), so the
//! integration test `crates/d2r-bestiary-view/tests/mode_missile.rs` drives the same loaders as the
//! render view through these functions and reads plain data. Client only; not part of the viewer copy.
use std::collections::BTreeMap;
use std::path::Path;

use super::skills::{arrow::ArrowCast, mode_missile, reuse::ReuseCast};
use super::{ActivityChoice, activity_choice, load_preview_actor};

/// The view's off switch of the plain mode missiles (`0`: the attack clips play without a missile).
pub const MODE_MISSILE_OFF_ENV: &str = mode_missile::OFF_ENV;

/// One hosted plain mode missile attack.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub monster: String,
    /// The picker mode token (`A1` / `A2`).
    pub mode: String,
    pub rig: String,
    pub label: String,
    /// The monstats column that names the missile.
    pub column: String,
    pub clip: String,
}

fn entry_of(monster: &str, entry: mode_missile::ModeMissile) -> Entry {
    Entry { monster: monster.into(), mode: entry.mode.into(), rig: entry.rig.into(), label: entry.label.into(),
        column: entry.column().into(), clip: entry.action.clip().into() }
}

/// Every hosted (monster, mode) entry, in family order.
pub fn entries() -> Vec<Entry> {
    mode_missile::all().into_iter().map(|(monster, entry)| entry_of(monster, entry)).collect()
}

/// The view's activity for an animation-mode pick without a selected skill: Some(entry) when it
/// is the plain mode missile (`ActivityChoice::Mode`), None for any other or no activity.
pub fn mode_choice(monster: &str, mode: &str) -> Option<Entry> {
    match activity_choice(monster, mode, None) {
        Some(ActivityChoice::Mode(entry)) => Some(entry_of(monster, entry)),
        _ => None,
    }
}

/// One monster's verdict.
#[derive(Clone, Debug)]
pub struct Verdict {
    pub entry: Entry,
    /// The installed missile (monstats MissA1 / MissA2).
    pub missile: Option<String>,
    /// `arrow` (model-only entity) or `reuse` (particle program).
    pub host: Option<String>,
    /// The measured line, or the first failure.
    pub result: Result<String, String>,
}

/// Prepares and checks every hosted entry in one pass, sharing each rig: the cast loads through
/// the view's loader, its flight reaches the wall and a receiver, and the reused casts play two CPU
/// cycles. `root` is the repository (the view's root; the installed game is read when active).
pub fn report(root: &Path) -> Vec<Verdict> {
    let legacy = root.join(".local/extracted");
    let read = |path: &str| d2r_assets::gamefiles::read_under(&legacy, path).map_err(|e| format!("{path}: {e}"));
    let mut rigs = BTreeMap::new();
    let mut out = Vec::new();
    for (monster, entry) in mode_missile::all() {
        let mut verdict = Verdict { entry: entry_of(monster, entry), missile: None, host: None, result: Err(String::new()) };
        verdict.result = (|| -> Result<String, String> {
            let name = mode_missile::missile(&read, monster, entry)?;
            verdict.missile = Some(name.clone());
            let host = mode_missile::host(&read, &name)?;
            verdict.host = Some(format!("{host:?}").to_ascii_lowercase());
            let loaded = rigs.entry(entry.rig)
                .or_insert_with(|| load_preview_actor(root, entry.rig, None, None, &wgpu::Limits::default())).as_ref()?;
            let ((first, frames), action_s) = mode_missile::action(&read, monster, entry, mode_missile::clip_duration(&loaded.set, entry)?)?;
            let line = match host {
                mode_missile::Host::Arrow => ArrowCast::mode_report(root, &read, monster, entry, &loaded.entity_path, &loaded.set)?,
                mode_missile::Host::Reuse => ReuseCast::mode_report(root, &read, monster, entry, &loaded.entity_path, &loaded.set, &loaded.world0)?,
            };
            Ok(format!("missile={name} classic_action={first}/{frames}@{action_s:.4}s {line}"))
        })();
        out.push(verdict);
    }
    out
}
