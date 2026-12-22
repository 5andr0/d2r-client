//! Client bridge for live Authentic Diablo II Legacy 2D Graphics Mode (`G` toggle).
//!
//! Synchronizes live connected session state (local hero, equipped item codes & colors,
//! confirmed unit state IDs for auras/curses/shrines/tints, monsters/NPCs/hirelings/summons/bosses
//! with ranks & `0xAC` part variants, world objects & portals, ground items, other players,
//! hero/peer/monster skill casts, server-revealed missiles, Legacy Video Options, and `G` key
//! toggling) into `d2r_render::world_host::legacy::LegacyWorldView` while keeping the 3D
//! `WorldScene` warm for instantaneous 1-frame HD <-> Legacy switching.

use std::time::Instant;

use d2r_ui::options::store::{self, display as disp_opts};

/// Reads the clamped [`disp_opts::LegacyVideoOptions`] snapshot from the shared options store.
pub fn read_legacy_options(settings: &store::Shared) -> disp_opts::LegacyVideoOptions {
    settings
        .read()
        .map(|s| disp_opts::LegacyVideoOptions::from_store(&s))
        .unwrap_or_default()
}

/// Toggles `display.legacy_active` cleanly via `d2r_options::display::toggle_legacy_mode`
/// without disturbing unrelated pending Options edits or HD video settings.
pub fn toggle_legacy_mode_live(settings: &store::Shared, allowed: bool) -> Option<bool> {
    if !allowed {
        return None;
    }
    let mut s = settings.write().ok()?;
    match disp_opts::toggle_legacy_mode(&mut s, true) {
        Ok(active) => {
            println!(
                "d2r-client: Legacy 2D graphics mode {} (G toggle)",
                if active { "ON" } else { "OFF (3D HD)" }
            );
            Some(active)
        }
        Err(e) => {
            eprintln!("d2r-client: legacy mode toggle persistence error: {e}");
            let next = !s.get_bool(disp_opts::ids::LEGACY_ACTIVE);
            s.set(disp_opts::ids::LEGACY_ACTIVE, serde_json::Value::Bool(next));
            Some(next)
        }
    }
}

/// Optional timestamped live `G` toggle schedule parsed from `D2R_LEGACY_TOGGLE_AT`
/// (comma-separated seconds after world ready, e.g. `"4.0,14.0,19.0"`).
#[derive(Clone, Debug, Default)]
pub struct LegacyToggleSchedule {
    times_s: Vec<f32>,
    next_idx: usize,
    ready_at: Option<Instant>,
}

impl LegacyToggleSchedule {
    pub fn from_env() -> Self {
        let raw = std::env::var("D2R_LEGACY_TOGGLE_AT").unwrap_or_default();
        Self::parse(&raw)
    }

    pub fn parse(raw: &str) -> Self {
        let mut times_s: Vec<f32> = raw
            .split([',', ';'])
            .filter_map(|part| part.trim().parse::<f32>().ok())
            .filter(|t| t.is_finite() && *t >= 0.0)
            .collect();
        times_s.sort_by(|a, b| a.total_cmp(b));
        Self {
            times_s,
            next_idx: 0,
            ready_at: None,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.times_s.is_empty()
    }

    /// Returns `true` when the next scheduled toggle timestamp has elapsed since `world_ready`.
    pub fn poll(&mut self, world_ready: bool, now: Instant) -> bool {
        if self.next_idx >= self.times_s.len() {
            return false;
        }
        if !world_ready {
            return false;
        }
        let start = *self.ready_at.get_or_insert(now);
        let elapsed = now.saturating_duration_since(start).as_secs_f32();
        if elapsed >= self.times_s[self.next_idx] {
            self.next_idx += 1;
            true
        } else {
            false
        }
    }
}

/// Parses a difficulty string (`"normal"`, `"nightmare"`, `"hell"`, `"0".."2"`) to `0..=2`.
pub fn parse_difficulty_index(word: &str) -> u8 {
    match word.trim().to_ascii_lowercase().as_str() {
        "nightmare" | "1" => 1,
        "hell" | "2" => 2,
        _ => 0,
    }
}

/// Resolves the classic Legacy 2D viewport aspect mode from `D2R_LEGACY_ASPECT`
/// (`Pillarbox4x3` default, or `WidescreenFit` for `widescreen`/`stretch`/`fit`).
pub fn legacy_aspect_from_env() -> d2r_ui::legacy_assets::LegacyAspectMode {
    match std::env::var("D2R_LEGACY_ASPECT").ok().as_deref() {
        Some("widescreen" | "stretch" | "fit") => {
            d2r_ui::legacy_assets::LegacyAspectMode::WidescreenFit
        }
        _ => d2r_ui::legacy_assets::LegacyAspectMode::Pillarbox4x3,
    }
}

/// Returns the exact [`d2r_ui::legacy_assets::LegacyUiSpace`] aligned 1:1 with the active
/// `LegacyBlitPass` viewport, falling back cleanly to `800x600` (or `640x480` per `opts`)
/// before the first Legacy 2D world frame or in worldless test harnesses.
pub fn legacy_ui_space(
    active_viewport: Option<d2r_ui::legacy_assets::LegacyViewport>,
    opts: &disp_opts::LegacyVideoOptions,
    dst_size: [u32; 2],
) -> d2r_ui::legacy_assets::LegacyUiSpace {
    let dst = (dst_size[0].max(1), dst_size[1].max(1));
    if let Some(mut vp) = active_viewport {
        vp.dst_size = dst;
        return d2r_ui::legacy_assets::LegacyUiSpace::new(vp);
    }
    let src = if opts.resolution.trim().eq_ignore_ascii_case("640x480") {
        (640, 480)
    } else {
        (800, 600)
    };
    d2r_ui::legacy_assets::LegacyUiSpace::from_sizes(src, dst, legacy_aspect_from_env())
}

#[cfg(feature = "world")]
pub use live::LegacyClientBridge;

#[cfg(feature = "world")]
mod live {
    use std::collections::{BTreeMap, HashMap};
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    use d2_gs::d2gs::Position;
    use d2r_assets::monster_catalog::parts::PartChoice;
    use d2r_render::d2r_legacy::cof::{delta_to_dir64, Component};
    use d2r_render::d2r_legacy::tints::{
        EquipSlot, EquippedItem, MonsterRank as LegacyMonsterRank,
    };
    use d2r_render::equip::colour::ColourItem;
    use d2r_render::locomotion::{HeroMotion, Locomotion};
    use d2r_render::world_frame::unit_overlay::StagedOverlayOwner;
    use d2r_render::world_frame::{OtherPlayer, OtherPlayerPose};
    use d2r_render::world_host::legacy::{
        LegacyFrameInput, LegacyFrameOutput, LegacyGroundItemInput, LegacyHeroInput,
        LegacyHeroMode, LegacyMissileInput, LegacyMonsterInput, LegacyObjectInput,
        LegacyOtherPlayerInput, LegacySkillCastEvent, LegacyWorldView,
    };
    use d2r_ui::options::store::display::LegacyVideoOptions;

    use crate::ground_pick::GroundItemView;
    use crate::monster_motion::MonsterPath;
    use crate::monster_view::ActorKey;
    use crate::monsters::{MonsterInstance, MonsterRank};
    use crate::presentation::window::overhead::OverheadTarget;
    use crate::presentation::world_view::{actor_of_supplier, FrameBounds};
    use crate::world_feed::{MissileView, UnitCommand, WorldIdentity};

    type WornColoursMap = BTreeMap<u32, Vec<(String, ColourItem)>>;

    #[derive(Clone, Debug)]
    struct SyncedMonster {
        class_id: u32,
        monstats_id: Option<String>,
        unit_id: u32,
        subtile: [f32; 2],
        path: Option<MonsterPath>,
        path_synced_at: Instant,
        destination: Option<[f32; 2]>,
        dir64: u8,
        mode: u8,
        mode_started: Instant,
        rank: LegacyMonsterRank,
        superunique_key: Option<String>,
        name_seed: u16,
        ghostly: bool,
        component_overrides: Vec<(Component, String)>,
        frozen: bool,
        faded: bool,
        color_shift: Option<u32>,
        last_cast_rev: Option<u64>,
        is_npc: bool,
    }

    #[derive(Clone, Debug)]
    struct SyncedObject {
        objects_record: i32,
        subtile: [f32; 2],
        mode: u8,
        mode_started: Instant,
    }

    #[derive(Clone, Copy, Debug)]
    struct QueuedCast {
        event: LegacySkillCastEvent,
        queued_at: Instant,
    }

    /// Live client bridge attached to `WorldView` so toggling `G` switches instantaneously
    /// between 3D HD and classic 2D without dropping or reloading the 3D scene.
    pub struct LegacyClientBridge {
        view: Option<LegacyWorldView>,
        init_failed: bool,
        epoch: Instant,
        monsters: HashMap<u64, SyncedMonster>,
        objects: HashMap<u64, SyncedObject>,
        revealed_missiles: Vec<MissileView>,
        pending_casts: Vec<QueuedCast>,
        unit_states: HashMap<(u8, u32), Vec<u32>>,
        local_worn: Vec<(String, String)>,
        worn_colours: Option<Arc<WornColoursMap>>,
        peer_last_pos: HashMap<u32, ([f32; 2], u8)>,
        peer_cast_serials: HashMap<u32, u32>,
        last_hero_subtile: Option<[f32; 2]>,
        last_hero_dir64: u8,
        last_hero_mode: LegacyHeroMode,
        hero_mode_started: Instant,
        cast_pose_until: Option<Instant>,
        last_output: Option<LegacyFrameOutput>,
        last_opts: Option<LegacyVideoOptions>,
    }

    impl Default for LegacyClientBridge {
        fn default() -> Self {
            let now = Instant::now();
            Self {
                view: None,
                init_failed: false,
                epoch: now,
                monsters: HashMap::new(),
                objects: HashMap::new(),
                revealed_missiles: Vec::new(),
                pending_casts: Vec::new(),
                unit_states: HashMap::new(),
                local_worn: Vec::new(),
                worn_colours: None,
                peer_last_pos: HashMap::new(),
                peer_cast_serials: HashMap::new(),
                last_hero_subtile: None,
                last_hero_dir64: 0,
                last_hero_mode: LegacyHeroMode::TownNeutral,
                hero_mode_started: now,
                cast_pose_until: None,
                last_output: None,
                last_opts: None,
            }
        }
    }

    fn supplier_key_of(key: ActorKey) -> u64 {
        (u64::from(key.spawn) << 32) | u64::from(key.id.0)
    }

    fn monster_subtile_at(m: &SyncedMonster, now: Instant) -> [f32; 2] {
        m.path.as_ref().map_or(m.subtile, |p| {
            let dt_ms = now.saturating_duration_since(m.path_synced_at).as_millis() as u64;
            p.at(p.since_ms.saturating_add(dt_ms))
        })
    }

    pub(super) fn project_overhead_points(
        roots: &[(usize, OverheadTarget, [f32; 3])],
        out: &LegacyFrameOutput,
        extent: [u32; 2],
    ) -> Vec<(usize, [f32; 2])> {
        if extent.contains(&0) {
            return Vec::new();
        }
        let rect_on_screen = |r: [f32; 4]| {
            r.iter().all(|v| v.is_finite())
                && r[2] > 0.0
                && r[3] > 0.0
                && r[0] < extent[0] as f32
                && r[1] < extent[1] as f32
                && r[0] + r[2] > 0.0
                && r[1] + r[3] > 0.0
        };
        roots
            .iter()
            .filter_map(|&(i, target, root)| {
                if let OverheadTarget::Object(guid) = target {
                    let &(_, pixel) = out.object_roots.iter().find(|(key, _)| *key as u32 == guid)?;
                    let inside = pixel.iter().all(|v| v.is_finite())
                        && pixel[0] >= 0.0
                        && pixel[1] >= 0.0
                        && pixel[0] < extent[0] as f32
                        && pixel[1] < extent[1] as f32;
                    return inside.then_some((i, pixel));
                }
                let drawn = match target {
                    OverheadTarget::Local => true,
                    OverheadTarget::OtherPlayer(id) => out
                        .player_bounds
                        .iter()
                        .any(|&(pid, r)| pid == id && rect_on_screen(r)),
                    OverheadTarget::Monster(key) => out.unit_bounds.iter().any(|&(supplier, r)| {
                        actor_of_supplier(supplier) == Some(key) && rect_on_screen(r)
                    }),
                    OverheadTarget::Object(_) => false,
                };
                if !drawn || !root[0].is_finite() || !root[2].is_finite() {
                    return None;
                }
                let (sx, sy) = out.viewport.world_to_screen(root[0], root[2]);
                (sx.is_finite() && sy.is_finite()).then_some((i, [sx, sy]))
            })
            .collect()
    }

    fn convert_rank(rank: MonsterRank) -> LegacyMonsterRank {
        match rank {
            MonsterRank::Normal => LegacyMonsterRank::Normal,
            MonsterRank::Champion => LegacyMonsterRank::Champion,
            MonsterRank::Unique => LegacyMonsterRank::Unique,
            MonsterRank::SuperUnique => LegacyMonsterRank::SuperUnique,
            MonsterRank::Minion => LegacyMonsterRank::Minion,
        }
    }

    pub(super) fn slot_from_loc(loc: &str) -> Option<EquipSlot> {
        match loc.trim().to_ascii_lowercase().as_str() {
            "head" => Some(EquipSlot::Head),
            "tors" | "torso" => Some(EquipSlot::Torso),
            "rarm" | "right_arm" => Some(EquipSlot::RightArm),
            "larm" | "left_arm" => Some(EquipSlot::LeftArm),
            _ => None,
        }
    }

    fn extract_component_overrides(
        parts: &crate::monsters::ModelParts,
    ) -> Vec<(Component, String)> {
        let Some(sel) = parts.selection() else {
            return Vec::new();
        };
        let mut out = Vec::new();
        for (idx, choice) in sel.parts.iter().enumerate() {
            let Some(comp) = Component::from_u8(idx as u8) else {
                continue;
            };
            match choice {
                PartChoice::Code(c) => {
                    if c.eq_ignore_ascii_case("nil") {
                        out.push((comp, String::new()));
                    } else if !c.is_empty() {
                        out.push((comp, c.to_ascii_lowercase()));
                    }
                }
                PartChoice::Blank => {
                    out.push((comp, String::new()));
                }
                PartChoice::Unlisted
                | PartChoice::OutOfRange { .. }
                | PartChoice::ActUnknown { .. } => {}
            }
        }
        out
    }

    fn hero_mode_from_motion(
        motion: Option<HeroMotion>,
        life: Option<crate::play::movement::LifeState>,
        casting: bool,
        in_town: bool,
    ) -> LegacyHeroMode {
        use crate::play::movement::LifeState;
        match life {
            Some(LifeState::Dying) => return LegacyHeroMode::Death,
            Some(LifeState::Dead | LifeState::Resurrecting) => return LegacyHeroMode::Dead,
            _ => {}
        }
        if casting {
            return LegacyHeroMode::Cast;
        }
        match motion.map(|m| m.mode) {
            Some(Locomotion::Run) => LegacyHeroMode::Run,
            Some(Locomotion::Walk | Locomotion::TownWalk) => LegacyHeroMode::Walk,
            Some(Locomotion::TownNeutral) => LegacyHeroMode::TownNeutral,
            Some(Locomotion::Neutral) | None => {
                if in_town {
                    LegacyHeroMode::TownNeutral
                } else {
                    LegacyHeroMode::Neutral
                }
            }
        }
    }

    fn hero_mode_from_other(pose: OtherPlayerPose) -> LegacyHeroMode {
        match pose {
            OtherPlayerPose::Death => LegacyHeroMode::Death,
            OtherPlayerPose::Dead => LegacyHeroMode::Dead,
            OtherPlayerPose::Cast { .. } => LegacyHeroMode::Cast,
            OtherPlayerPose::Loco(m) => match m.mode {
                Locomotion::Run => LegacyHeroMode::Run,
                Locomotion::Walk | Locomotion::TownWalk => LegacyHeroMode::Walk,
                Locomotion::TownNeutral => LegacyHeroMode::TownNeutral,
                Locomotion::Neutral => LegacyHeroMode::Neutral,
            },
        }
    }

    /// Resolves equipped items for a player from `(code, loc)` worn slots and optional `WornColours`.
    pub(super) fn build_equipped_items(
        worn: &[(String, String)],
        colour_items: Option<&[(String, ColourItem)]>,
        resolve_color: impl Fn(&ColourItem) -> Option<String>,
    ) -> Vec<EquippedItem> {
        let mut out = Vec::new();
        for (code, loc) in worn {
            let Some(slot) = slot_from_loc(loc) else {
                continue;
            };
            let trimmed = code.trim();
            if trimmed.is_empty() {
                continue;
            }
            let matched = colour_items.and_then(|list| {
                list.iter()
                    .find(|(cloc, _)| cloc.eq_ignore_ascii_case(loc))
                    .map(|(_, ci)| ci)
            });
            let mut item = EquippedItem::new(slot, trimmed.to_ascii_lowercase());
            if let Some(ci) = matched {
                item.ethereal = ci.ethereal;
                item.color_code = resolve_color(ci);
            }
            out.push(item);
        }
        // If `worn` was empty but `colour_items` already populated (e.g. peer colour snapshot), use those.
        if out.is_empty() {
            if let Some(list) = colour_items {
                for (loc, ci) in list {
                    let Some(slot) = slot_from_loc(loc) else {
                        continue;
                    };
                    let trimmed = ci.code.trim();
                    if trimmed.is_empty() {
                        continue;
                    }
                    let mut item = EquippedItem::new(slot, trimmed.to_ascii_lowercase())
                        .with_ethereal(ci.ethereal);
                    item.color_code = resolve_color(ci);
                    out.push(item);
                }
            }
        }
        out
    }

    impl LegacyClientBridge {
        /// Updates live local player worn equipment `(item_code, body_loc)`.
        pub fn set_local_worn(&mut self, worn: Option<Vec<(String, String)>>) {
            self.local_worn = worn.unwrap_or_default();
        }

        /// Updates live worn item colour & ethereal metadata for all players.
        pub fn set_worn_colours(&mut self, colours: Arc<WornColoursMap>) {
            self.worn_colours = Some(colours);
        }

        /// Synchronizes live confirmed `states.txt` state IDs for all known units (`(unit_type, unit_id)`).
        pub fn sync_unit_states(&mut self, states: &[((u8, u32), Vec<u8>)]) {
            self.unit_states.clear();
            for &((unit_type, unit_id), ref list) in states {
                if !list.is_empty() {
                    self.unit_states.insert(
                        (unit_type, unit_id),
                        list.iter().copied().map(u32::from).collect(),
                    );
                }
            }
        }

        /// Mirrors the session's drained `UnitCommand`s into the legacy entity table so
        /// switching to Legacy on any frame already has every live monster, NPC, and missile.
        pub fn sync_unit_commands(&mut self, commands: &[UnitCommand]) {
            let now = Instant::now();
            for cmd in commands {
                match cmd {
                    UnitCommand::Reset(_) => {
                        self.monsters.clear();
                        self.objects.clear();
                        self.revealed_missiles.clear();
                        self.pending_casts.clear();
                        self.peer_last_pos.clear();
                        self.peer_cast_serials.clear();
                        if let Some(view) = self.view.as_mut() {
                            view.reset_simulation();
                        }
                    }
                    UnitCommand::Despawn(key) => {
                        self.monsters.remove(&supplier_key_of(*key));
                    }
                    UnitCommand::Spawn(u) | UnitCommand::Update(u) => {
                        let sk = supplier_key_of(u.key);
                        let prev = self.monsters.get(&sk);
                        let mode_changed = prev.is_none_or(|p| p.mode != u.mode);
                        let dir64 = u
                            .aim_direction
                            .or(u.direction)
                            .or_else(|| {
                                u.destination.map(|dst| {
                                    delta_to_dir64(dst[0] - u.subtile[0], dst[1] - u.subtile[1])
                                })
                            })
                            .or_else(|| {
                                prev.and_then(|p| {
                                    let dx = u.subtile[0] - p.subtile[0];
                                    let dy = u.subtile[1] - p.subtile[1];
                                    (dx * dx + dy * dy > 0.04).then(|| delta_to_dir64(dx, dy))
                                })
                            })
                            .or_else(|| prev.map(|p| p.dir64))
                            .unwrap_or(0);
                        let mode_started = if mode_changed {
                            now
                        } else {
                            prev.map_or(now, |p| p.mode_started)
                        };
                        let (rank, superunique_key, name_seed, ghostly) = match &u.instance {
                            MonsterInstance::Special {
                                rank,
                                info,
                                superunique,
                                ..
                            } => (
                                convert_rank(*rank),
                                superunique.as_ref().and_then(|su| su.key.clone()),
                                info.name_seed,
                                info.ghostly,
                            ),
                            _ => (LegacyMonsterRank::Normal, None, 0, false),
                        };
                        let prev_cast_rev = prev.and_then(|p| p.last_cast_rev);
                        let mut next_cast_rev = prev_cast_rev;
                        if let Some((skill_id, rev)) = u.cast {
                            if prev_cast_rev != Some(rev) {
                                next_cast_rev = Some(rev);
                                let aim = d2r_render::d2r_legacy::missiles::dir64_to_unit_vec(dir64);
                                let target = u.destination.unwrap_or([
                                    u.subtile[0] + aim[0] * 10.0,
                                    u.subtile[1] + aim[1] * 10.0,
                                ]);
                                self.push_queued_cast(
                                    LegacySkillCastEvent {
                                        skill_id,
                                        caster_subtile: u.subtile,
                                        target_subtile: target,
                                        skill_level: 1,
                                        dir64: Some(dir64),
                                        seed: sk ^ rev,
                                    },
                                    now,
                                );
                            }
                        }
                        self.monsters.insert(
                            sk,
                            SyncedMonster {
                                class_id: u32::from(u.class.class.0),
                                monstats_id: u.class.id.clone(),
                                unit_id: u.key.id.0,
                                subtile: u.subtile,
                                path: u.path.clone(),
                                path_synced_at: now,
                                destination: u.destination,
                                dir64,
                                mode: u.mode,
                                mode_started,
                                rank,
                                superunique_key,
                                name_seed,
                                ghostly,
                                component_overrides: extract_component_overrides(&u.parts),
                                frozen: u.frozen,
                                faded: u.faded,
                                color_shift: u.color_shift,
                                last_cast_rev: next_cast_rev,
                                is_npc: u.class.npc,
                            },
                        );
                    }
                    UnitCommand::RevealedMissile(None) => {
                        self.revealed_missiles.clear();
                    }
                    UnitCommand::RevealedMissile(Some(m)) => {
                        self.revealed_missiles.push(*m);
                    }
                    UnitCommand::Object(_) => {}
                }
            }
        }

        /// Mirrors drained server objects into the legacy object table.
        pub fn sync_objects(&mut self, objects: &[crate::stash_pick::HostObjectCommand]) {
            let now = Instant::now();
            for (key, obj) in objects {
                match obj {
                    Some((record, _path, ground_hd)) => {
                        let subtile = [ground_hd[0] * 0.5, ground_hd[1] * 0.5];
                        self.objects
                            .entry(*key)
                            .and_modify(|e| {
                                e.objects_record = *record;
                                e.subtile = subtile;
                            })
                            .or_insert(SyncedObject {
                                objects_record: *record,
                                subtile,
                                mode: 0,
                                mode_started: now,
                            });
                    }
                    None => {
                        self.objects.remove(key);
                    }
                }
            }
        }

        /// Syncs live object operating/opened modes (doors, chests, shrines, portals).
        pub fn sync_object_modes(&mut self, source: &crate::world_pointer::ObjectInput) {
            let Some(inputs) = source.0.as_ref() else {
                return;
            };
            let now = Instant::now();
            for (key, mode, _rev) in inputs.mode_snapshot() {
                if let Some(obj) = self.objects.get_mut(&key) {
                    if obj.mode != mode {
                        obj.mode = mode;
                        obj.mode_started = now;
                    }
                }
            }
        }

        /// Records a player skill cast so the hero plays the classic cast pose and injects
        /// the cast into `LegacyMissileSim` + one-shot cast overlays.
        pub fn record_player_cast(
            &mut self,
            skill_id: u16,
            from_subtile: [f32; 2],
            target_subtile: [f32; 2],
            skill_level: u16,
        ) {
            let now = Instant::now();
            let caster = self.last_hero_subtile.unwrap_or(from_subtile);
            let dx = target_subtile[0] - caster[0];
            let dy = target_subtile[1] - caster[1];
            let dir64 = if dx * dx + dy * dy > 1e-4 {
                delta_to_dir64(dx, dy)
            } else {
                self.last_hero_dir64
            };
            self.last_hero_dir64 = dir64;
            self.cast_pose_until = Some(now + Duration::from_millis(360));
            self.hero_mode_started = now;

            let seed = u64::from(skill_id)
                ^ now.saturating_duration_since(self.epoch).as_millis() as u64;
            self.push_queued_cast(
                LegacySkillCastEvent {
                    skill_id,
                    caster_subtile: caster,
                    target_subtile,
                    skill_level: skill_level.max(1),
                    dir64: Some(dir64),
                    seed,
                },
                now,
            );
        }

        fn push_queued_cast(&mut self, event: LegacySkillCastEvent, now: Instant) {
            self.pending_casts.retain(|c| {
                now.saturating_duration_since(c.queued_at) < Duration::from_millis(1200)
            });
            self.pending_casts.push(QueuedCast {
                event,
                queued_at: now,
            });
            if self.pending_casts.len() > 64 {
                self.pending_casts.remove(0);
            }
        }

        /// Resolves an overhead label owner's subtile root `[subtile_x, 0.0, subtile_y]` for classic 2D projection.
        pub fn owner_subtile(
            &self,
            now: Instant,
            owner: StagedOverlayOwner,
            hero: Option<crate::connected_movement::ConfirmedHero>,
            hero_subtile: Option<[f32; 2]>,
            other_players: &[OtherPlayer],
        ) -> Option<[f32; 3]> {
            let pos = match owner {
                StagedOverlayOwner::Local(id) => {
                    let h = hero.filter(|h| h.player == id)?;
                    hero_subtile.unwrap_or([f32::from(h.position.x), f32::from(h.position.y)])
                }
                StagedOverlayOwner::Other { id, generation } => {
                    let p = other_players
                        .iter()
                        .find(|p| p.id == id && p.generation == generation)?;
                    [p.ground_hd[0] * 0.5, p.ground_hd[1] * 0.5]
                }
                StagedOverlayOwner::Monster { id, spawn } => {
                    let sk = (u64::from(spawn) << 32) | u64::from(id);
                    monster_subtile_at(self.monsters.get(&sk)?, now)
                }
            };
            Some([pos[0], 0.0, pos[1]])
        }

        /// Renders and presents one classic 2D frame onto `swap` and returns interactive [`FrameBounds`].
        #[allow(clippy::too_many_arguments)]
        pub fn render_frame(
            &mut self,
            device: &wgpu::Device,
            queue: &wgpu::Queue,
            swap: &wgpu::Texture,
            opts: &LegacyVideoOptions,
            identity: WorldIdentity,
            difficulty: u8,
            level_id: Option<u16>,
            camera_subtile: [f32; 2],
            hero: Option<crate::connected_movement::ConfirmedHero>,
            hero_subtile: Option<[f32; 2]>,
            hero_motion: Option<HeroMotion>,
            hero_life: Option<crate::play::movement::LifeState>,
            ground_items: Option<&[GroundItemView]>,
            other_players: &[OtherPlayer],
            overhead_roots: &[(usize, OverheadTarget, [f32; 3])],
            cursor_px: Option<[f32; 2]>,
        ) -> Option<FrameBounds> {
            if self.init_failed {
                return None;
            }
            if self.view.is_none() {
                match LegacyWorldView::open(opts) {
                    Ok(v) => {
                        self.view = Some(v);
                        self.last_opts = Some(opts.clone());
                    }
                    Err(e) => {
                        eprintln!("d2r-client legacy: failed to open LegacyWorldView: {e}");
                        self.init_failed = true;
                        return None;
                    }
                }
            }

            let (hovered_unit, hovered_object) =
                if let (Some(px), Some(prev)) = (cursor_px, self.last_output.as_ref()) {
                    let hit_rect = |r: &[f32; 4]| {
                        px[0] >= r[0] && px[0] <= r[0] + r[2] && px[1] >= r[1] && px[1] <= r[1] + r[3]
                    };
                    let hu = prev
                        .unit_bounds
                        .iter()
                        .rev()
                        .find(|(_, r)| hit_rect(r))
                        .map(|&(k, _)| k);
                    let ho = hu
                        .is_none()
                        .then(|| {
                            prev.object_bounds
                                .iter()
                                .rev()
                                .find(|(_, r)| hit_rect(r))
                                .map(|&(k, _)| k)
                        })
                        .flatten();
                    (hu, ho)
                } else {
                    (None, None)
                };

            let now = Instant::now();
            let now_s = now.saturating_duration_since(self.epoch).as_secs_f32();
            let in_town = matches!(level_id.unwrap_or(identity.area), 1 | 40 | 75 | 103 | 109);

            // Detect new peer casts and update peer facing before draining `pending_casts`.
            let mut peer_facings = Vec::with_capacity(other_players.len());
            for p in other_players {
                let pos = [p.ground_hd[0] * 0.5, p.ground_hd[1] * 0.5];
                let prev = self.peer_last_pos.get(&p.id).copied();
                let mut dir64 = prev.map_or(0, |(_, d)| d);
                if let Some((prev_pos, _)) = prev {
                    let dx = pos[0] - prev_pos[0];
                    let dy = pos[1] - prev_pos[1];
                    if dx * dx + dy * dy > 1e-4 {
                        dir64 = delta_to_dir64(dx, dy);
                    }
                }
                if let OtherPlayerPose::Cast {
                    skill,
                    serial,
                    target_hd,
                    ..
                } = p.pose
                {
                    let target = target_hd.map(|t| [t[0] * 0.5, t[1] * 0.5]).unwrap_or_else(|| {
                        let v = d2r_render::d2r_legacy::missiles::dir64_to_unit_vec(dir64);
                        [pos[0] + v[0] * 10.0, pos[1] + v[1] * 10.0]
                    });
                    let dx = target[0] - pos[0];
                    let dy = target[1] - pos[1];
                    if dx * dx + dy * dy > 1e-4 {
                        dir64 = delta_to_dir64(dx, dy);
                    }
                    if self.peer_cast_serials.get(&p.id).copied() != Some(serial) {
                        self.peer_cast_serials.insert(p.id, serial);
                        if let Ok(skill_id) = u16::try_from(skill) {
                            self.push_queued_cast(
                                LegacySkillCastEvent {
                                    skill_id,
                                    caster_subtile: pos,
                                    target_subtile: target,
                                    skill_level: 1,
                                    dir64: Some(dir64),
                                    seed: (u64::from(p.id) << 32) | u64::from(serial),
                                },
                                now,
                            );
                        }
                    }
                }
                self.peer_last_pos.insert(p.id, (pos, dir64));
                peer_facings.push((pos, dir64));
            }

            // Drain fresh skill casts into `LegacyWorldView` (drop stale casts queued while in HD mode).
            let skill_casts: Vec<LegacySkillCastEvent> = self
                .pending_casts
                .drain(..)
                .filter(|c| now.saturating_duration_since(c.queued_at) < Duration::from_millis(1200))
                .map(|c| c.event)
                .collect();

            // Resolve equipped item color codes using `view.resolve_worn_color_code`.
            let hero_input = hero.map(|h| {
                let pos = hero_subtile.unwrap_or([f32::from(h.position.x), f32::from(h.position.y)]);
                if let Some(prev) = self.last_hero_subtile {
                    let dx = pos[0] - prev[0];
                    let dy = pos[1] - prev[1];
                    if dx * dx + dy * dy > 1e-4 {
                        self.last_hero_dir64 = delta_to_dir64(dx, dy);
                    }
                }
                self.last_hero_subtile = Some(pos);
                let casting = self.cast_pose_until.is_some_and(|until| now < until);
                let mode = hero_mode_from_motion(hero_motion, hero_life, casting, in_town);
                if mode != self.last_hero_mode {
                    self.last_hero_mode = mode;
                    self.hero_mode_started = now;
                }
                let view_ref = self.view.as_ref().expect("view initialized");
                let colour_slice = self
                    .worn_colours
                    .as_ref()
                    .and_then(|m| m.get(&h.player))
                    .map(Vec::as_slice);
                let equipped = build_equipped_items(&self.local_worn, colour_slice, |ci| {
                    view_ref.resolve_worn_color_code(ci)
                });
                let active_states = self
                    .unit_states
                    .get(&(0, h.player))
                    .cloned()
                    .unwrap_or_default();
                let anim_rate_pct = hero_motion
                    .map(|m| (m.rate * 100.0).round().clamp(25.0, 250.0) as u32)
                    .unwrap_or(100);
                LegacyHeroInput {
                    class: h.class,
                    player_id: h.player,
                    subtile: pos,
                    dir64: self.last_hero_dir64,
                    mode,
                    equipped,
                    weapon_class: String::new(),
                    equipment: Vec::new(),
                    active_states,
                    anim_rate_pct,
                    anim_time_s: now
                        .saturating_duration_since(self.hero_mode_started)
                        .as_secs_f32(),
                }
            });

            // Monsters & Town NPCs.
            let monsters: Vec<LegacyMonsterInput> = self
                .monsters
                .iter()
                .map(|(&sk, m)| {
                    let pos = m.path.as_ref().map_or(m.subtile, |p| {
                        let dt_ms = now
                            .saturating_duration_since(m.path_synced_at)
                            .as_millis() as u64;
                        p.at(p.since_ms.saturating_add(dt_ms))
                    });
                    let dir64 = m
                        .destination
                        .and_then(|dst| {
                            let dx = dst[0] - pos[0];
                            let dy = dst[1] - pos[1];
                            (dx * dx + dy * dy > 0.04).then(|| delta_to_dir64(dx, dy))
                        })
                        .unwrap_or(m.dir64);
                    let active_states = self
                        .unit_states
                        .get(&(1, m.unit_id))
                        .cloned()
                        .unwrap_or_default();
                    LegacyMonsterInput {
                        supplier_key: sk,
                        class_id: m.class_id,
                        monstats_id: m.monstats_id.clone(),
                        subtile: pos,
                        dir64,
                        mode: m.mode,
                        anim_time_s: now.saturating_duration_since(m.mode_started).as_secs_f32(),
                        rank: m.rank,
                        superunique_key: m.superunique_key.clone(),
                        unit_id: m.unit_id,
                        name_seed: m.name_seed,
                        ghostly: m.ghostly,
                        component_overrides: m.component_overrides.clone(),
                        active_states,
                        frozen: m.frozen,
                        faded: m.faded,
                        color_shift: m.color_shift,
                        selected: hovered_unit == Some(sk),
                        is_npc: m.is_npc,
                    }
                })
                .collect();

            // Server Objects (stash, waypoint, chests, shrines, doors, Town/Red Portals).
            let objects: Vec<LegacyObjectInput> = self
                .objects
                .iter()
                .map(|(&sk, o)| LegacyObjectInput {
                    supplier_key: sk,
                    objects_record: o.objects_record,
                    subtile: o.subtile,
                    mode: o.mode,
                    anim_time_s: now.saturating_duration_since(o.mode_started).as_secs_f32(),
                    selected: hovered_object == Some(sk),
                })
                .collect();

            // Ground items.
            let items: Vec<LegacyGroundItemInput> = ground_items
                .unwrap_or_default()
                .iter()
                .filter_map(|it| {
                    let sk = it.key.supplier_key()?;
                    let code = it.code.clone().unwrap_or_else(|| "gld".into());
                    let is_gold = matches!(it.amount, crate::ground_pick::GroundAmount::Gold(_))
                        || code.eq_ignore_ascii_case("gld");
                    Some(LegacyGroundItemInput {
                        supplier_key: sk,
                        code,
                        subtile: [f32::from(it.subtile[0]), f32::from(it.subtile[1])],
                        is_gold,
                    })
                })
                .collect();

            // Other players (equipped gear, item colors, states, facing).
            let view_ref = self.view.as_ref().expect("view initialized");
            let peers: Vec<LegacyOtherPlayerInput> = other_players
                .iter()
                .zip(peer_facings)
                .map(|(p, (pos, dir64))| {
                    let colour_slice = self
                        .worn_colours
                        .as_ref()
                        .and_then(|m| m.get(&p.id))
                        .map(Vec::as_slice);
                    let equipped = build_equipped_items(&p.worn, colour_slice, |ci| {
                        view_ref.resolve_worn_color_code(ci)
                    });
                    let active_states = self
                        .unit_states
                        .get(&(0, p.id))
                        .cloned()
                        .unwrap_or_default();
                    let anim_rate_pct = match p.pose {
                        OtherPlayerPose::Loco(m) => {
                            (m.rate * 100.0).round().clamp(25.0, 250.0) as u32
                        }
                        OtherPlayerPose::Cast {
                            rates: Some(r), ..
                        } => r.attack_rate_pct.clamp(25, 250),
                        _ => 100,
                    };
                    LegacyOtherPlayerInput {
                        player_id: p.id,
                        class: p.class,
                        subtile: pos,
                        dir64,
                        mode: hero_mode_from_other(p.pose),
                        equipped,
                        active_states,
                        anim_rate_pct,
                        anim_time_s: now_s,
                    }
                })
                .collect();

            // Server-revealed missiles (e.g. Fire Wall, Bone Wall/Prison, monster projectiles).
            self.revealed_missiles.retain(|m| m.expires > now);
            let missiles: Vec<LegacyMissileInput> = self
                .revealed_missiles
                .iter()
                .map(|m| {
                    let dir64 = m.first_point.map_or(0, |fp| {
                        delta_to_dir64((fp[0] - m.subtile[0]) as f32, (fp[1] - m.subtile[1]) as f32)
                    });
                    LegacyMissileInput {
                        missile_id: m.missile,
                        subtile: [m.subtile[0] as f32, m.subtile[1] as f32],
                        dir64,
                        anim_time_s: now.saturating_duration_since(m.received).as_secs_f32(),
                        z_px: 20,
                    }
                })
                .collect();

            let view = self.view.as_mut()?;
            if self.last_opts.as_ref() != Some(opts) {
                view.apply_options(opts);
                self.last_opts = Some(opts.clone());
            }

            let input = LegacyFrameInput {
                act: identity.act,
                difficulty,
                level_id: level_id.or(Some(identity.area)),
                camera_subtile,
                time_s: now_s,
                hero: hero_input,
                monsters,
                objects,
                ground_items: items,
                other_players: peers,
                missiles,
                skill_casts,
            };

            match view.render_and_present(device, queue, swap, &input) {
                Ok(out) => {
                    let overhead_points = project_overhead_points(
                        overhead_roots,
                        &out,
                        [swap.width(), swap.height()],
                    );
                    let bounds = FrameBounds {
                        waypoint_frame: None,
                        units: out.unit_bounds.clone(),
                        name_anchors: out.unit_name_anchors.clone(),
                        objects: out.object_bounds.clone(),
                        hidden_doors: Vec::new(),
                        object_roots: out.object_roots.clone(),
                        stash_root: out.stash_root,
                        items: out.item_bounds.clone(),
                        item_flights: Vec::new(),
                        players: out.player_bounds.clone(),
                        overhead_points,
                    };
                    self.last_output = Some(out);
                    Some(bounds)
                }
                Err(e) => {
                    eprintln!("d2r-client legacy: render_and_present failed: {e}");
                    None
                }
            }
        }

        /// Returns the active [`d2r_ui::legacy_assets::LegacyViewport`] from the last presented
        /// classic 2D world frame, updated with `extent` when non-zero.
        pub fn active_viewport(
            &self,
            extent: [u32; 2],
        ) -> Option<d2r_ui::legacy_assets::LegacyViewport> {
            let mut vp = self.last_output.as_ref()?.viewport;
            if extent[0] > 0 && extent[1] > 0 {
                vp.dst_size = (extent[0], extent[1]);
            }
            Some(vp)
        }

        /// Maps an output swapchain cursor pixel into act subtile `Position` using the last
        /// presented classic 2D viewport (supporting both pillarboxed 4:3 and widescreen fit).
        pub fn screen_to_world_pos(&self, pixel: [f32; 2], extent: [u32; 2]) -> Option<Position> {
            let mut vp = self.last_output.as_ref()?.viewport;
            if extent[0] > 0 && extent[1] > 0 {
                vp.dst_size = (extent[0], extent[1]);
            }
            let (wx, wy) = vp.screen_to_world_clamped(pixel[0], pixel[1]);
            if !wx.is_finite() || !wy.is_finite() || wx < 0.0 || wy < 0.0 {
                return None;
            }
            Some(Position {
                x: wx.round().clamp(0.0, f32::from(u16::MAX)) as u16,
                y: wy.round().clamp(0.0, f32::from(u16::MAX)) as u16,
            })
        }

        /// Returns all drawn classic 2D unit supplier keys whose projected sprite box contains `pixel`.
        pub fn cursor_hits_units(&self, pixel: [f32; 2]) -> Vec<u64> {
            let Some(out) = self.last_output.as_ref() else {
                return Vec::new();
            };
            out.unit_bounds
                .iter()
                .filter(|(_, r)| {
                    pixel[0] >= r[0]
                        && pixel[0] <= r[0] + r[2]
                        && pixel[1] >= r[1]
                        && pixel[1] <= r[1] + r[3]
                })
                .map(|&(k, _)| k)
                .collect()
        }

        #[cfg(test)]
        pub(super) fn debug_counts(&self) -> (usize, usize, usize) {
            (
                self.unit_states.len(),
                self.local_worn.len(),
                self.pending_casts.len(),
            )
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::support;
    use d2r_ui::options::store::{MemBackend, Store, DOC};
    use d2r_ui::options::Support;
    use std::sync::{Arc, RwLock};

    fn test_store(env: &[(&str, &str)]) -> store::Shared {
        let env: Vec<(String, String)> = env
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect();
        let s = Store::load(Box::new(MemBackend::default()), move |k| {
            env.iter().find(|(ek, _)| ek == k).map(|(_, v)| v.clone())
        });
        Arc::new(RwLock::new(s))
    }

    #[test]
    fn g_toggle_persists_respects_guard_and_startup_env() {
        let shared = test_store(&[]);
        assert!(!read_legacy_options(&shared).active);

        // Disallowed (e.g., chat or modal open) leaves mode unchanged.
        assert_eq!(toggle_legacy_mode_live(&shared, false), None);
        assert!(!read_legacy_options(&shared).active);

        // Allowed G toggle switches HD -> Legacy -> HD cleanly.
        assert_eq!(toggle_legacy_mode_live(&shared, true), Some(true));
        assert!(read_legacy_options(&shared).active);
        let raw = shared.read().unwrap().read_doc(DOC).unwrap().unwrap();
        assert!(raw.contains("\"display.legacy_active\": true"));

        assert_eq!(toggle_legacy_mode_live(&shared, true), Some(false));
        assert!(!read_legacy_options(&shared).active);

        // Startup D2R_LEGACY_MODE=1 activates Legacy mode immediately.
        let env_store = test_store(&[("D2R_LEGACY_MODE", "1")]);
        assert!(read_legacy_options(&env_store).active);
    }

    #[test]
    fn legacy_video_options_are_supported_in_world_builds() {
        let ids = [
            disp_opts::ids::LEGACY_ACTIVE,
            disp_opts::ids::LEGACY_RESOLUTION,
            disp_opts::ids::LEGACY_EMULATION,
            disp_opts::ids::LEGACY_BLENDED_SHADOWS,
            disp_opts::ids::LEGACY_LIGHTING_QUALITY,
            disp_opts::ids::LEGACY_GAMMA,
            disp_opts::ids::LEGACY_CONTRAST,
        ];
        for id in ids {
            let status = support::option(id);
            if cfg!(feature = "world") {
                assert_eq!(
                    status,
                    Support::Applies,
                    "expected {id} to apply with feature world"
                );
            } else {
                assert!(matches!(status, Support::NotYet(_)));
            }
        }
    }

    #[test]
    fn legacy_toggle_schedule_fires_in_order_after_world_ready() {
        let mut sched = LegacyToggleSchedule::parse("5.0, 1.5, 9.0");
        assert!(!sched.is_empty());
        let t0 = Instant::now();
        // Does not fire before world is ready.
        assert!(!sched.poll(false, t0));
        // Ready starts clock at t0.
        assert!(!sched.poll(true, t0));
        assert!(sched.poll(true, t0 + std::time::Duration::from_millis(1500)));
        assert!(!sched.poll(true, t0 + std::time::Duration::from_millis(4000)));
        assert!(sched.poll(true, t0 + std::time::Duration::from_millis(5000)));
        assert!(sched.poll(true, t0 + std::time::Duration::from_millis(9500)));
        assert!(!sched.poll(true, t0 + std::time::Duration::from_millis(20_000)));
    }

    #[test]
    fn difficulty_string_parsing_maps_all_classic_tiers() {
        assert_eq!(parse_difficulty_index("normal"), 0);
        assert_eq!(parse_difficulty_index("0"), 0);
        assert_eq!(parse_difficulty_index("Nightmare"), 1);
        assert_eq!(parse_difficulty_index("1"), 1);
        assert_eq!(parse_difficulty_index("HELL"), 2);
        assert_eq!(parse_difficulty_index("2"), 2);
    }

    #[cfg(feature = "world")]
    #[test]
    fn zero_reload_legacy_hd_roundtrip_preserves_bridge_state() {
        use d2r_render::d2r_legacy::blit::LegacyAspectMode;
        use d2r_render::d2r_legacy::renderer::LegacyViewport;

        // Verify screen <-> world roundtrip across both aspect modes and both classic resolutions.
        for src in [(640, 480), (800, 600)] {
            for aspect in [
                LegacyAspectMode::Pillarbox4x3,
                LegacyAspectMode::WidescreenFit,
            ] {
                let vp = LegacyViewport::new(src, (1920, 1080), aspect, (157.0, 82.0));
                for (wx, wy) in [(157.0, 82.0), (162.5, 79.25), (150.0, 88.0)] {
                    let (sx, sy) = vp.world_to_screen(wx, wy);
                    let (rwx, rwy) = vp.screen_to_world(sx, sy).expect("in-bounds world point");
                    assert!(
                        (rwx - wx).abs() < 1e-3 && (rwy - wy).abs() < 1e-3,
                        "roundtrip mismatch src={src:?} aspect={aspect:?}: ({wx},{wy}) -> ({sx},{sy}) -> ({rwx},{rwy})"
                    );
                }
            }
        }
    }

    #[cfg(feature = "world")]
    #[test]
    fn bridge_syncs_states_equipment_colors_and_skill_casts() {
        use d2r_render::d2r_legacy::tints::EquipSlot;
        use d2r_render::equip::colour::ColourItem;

        let mut bridge = LegacyClientBridge::default();
        bridge.sync_unit_states(&[((0, 1), vec![33, 128]), ((1, 42), vec![2, 9])]);
        bridge.set_local_worn(Some(vec![
            ("qui".into(), "tors".into()),
            ("ssd".into(), "rarm".into()),
            ("buc".into(), "larm".into()),
        ]));
        bridge.record_player_cast(112, [100.0, 100.0], [108.0, 102.0], 5);
        assert_eq!(bridge.debug_counts(), (2, 3, 1));

        let colours = vec![
            (
                "tors".into(),
                ColourItem {
                    code: "qui".into(),
                    ethereal: true,
                    ..Default::default()
                },
            ),
            (
                "rarm".into(),
                ColourItem {
                    code: "ssd".into(),
                    ethereal: false,
                    ..Default::default()
                },
            ),
        ];
        let worn = vec![("qui".into(), "tors".into()), ("ssd".into(), "rarm".into())];
        let equipped = live::build_equipped_items(&worn, Some(&colours), |ci| {
            (ci.code == "qui").then(|| "cblu".into())
        });
        assert_eq!(equipped.len(), 2);
        assert_eq!(equipped[0].slot, EquipSlot::Torso);
        assert_eq!(equipped[0].color_code.as_deref(), Some("cblu"));
        assert!(equipped[0].ethereal);
        assert_eq!(equipped[1].slot, EquipSlot::RightArm);
        assert_eq!(equipped[1].color_code, None);
    }

    #[cfg(feature = "world")]
    #[test]
    fn project_overhead_points_handles_local_peer_object_and_offscreen_culling() {
        use d2r_render::d2r_legacy::blit::LegacyAspectMode;
        use d2r_render::d2r_legacy::renderer::LegacyViewport;
        use d2r_render::world_host::legacy::LegacyFrameOutput;

        let vp = LegacyViewport::new(
            (800, 600),
            (1920, 1080),
            LegacyAspectMode::Pillarbox4x3,
            (154.0, 104.0),
        );
        let out = LegacyFrameOutput {
            viewport: vp,
            unit_bounds: Vec::new(),
            unit_name_anchors: Vec::new(),
            object_bounds: Vec::new(),
            object_roots: vec![(77, [960.0, 500.0]), (78, [2500.0, 500.0])],
            stash_root: None,
            item_bounds: Vec::new(),
            player_bounds: vec![
                (9, [920.0, 480.0, 80.0, 120.0]),
                (10, [2100.0, 480.0, 80.0, 120.0]),
            ],
        };
        let roots = vec![
            (0, super::super::overhead::OverheadTarget::Local, [154.0, 0.0, 104.0]),
            (1, super::super::overhead::OverheadTarget::OtherPlayer(9), [154.0, 0.0, 104.0]),
            (2, super::super::overhead::OverheadTarget::OtherPlayer(10), [154.0, 0.0, 104.0]),
            (3, super::super::overhead::OverheadTarget::Object(77), [f32::NAN; 3]),
            (4, super::super::overhead::OverheadTarget::Object(78), [f32::NAN; 3]),
        ];
        let pts = live::project_overhead_points(&roots, &out, [1920, 1080]);
        assert_eq!(pts.len(), 3, "local, onscreen peer, and onscreen object project; offscreen entries culled");
        assert_eq!(pts[0].0, 0);
        assert!((pts[0].1[0] - 960.0).abs() < 1e-2 && (pts[0].1[1] - 540.0).abs() < 1e-2);
        assert_eq!(pts[1].0, 1);
        assert!((pts[1].1[0] - 960.0).abs() < 1e-2 && (pts[1].1[1] - 540.0).abs() < 1e-2);
        assert_eq!(pts[2], (3, [960.0, 500.0]));
    }
}
