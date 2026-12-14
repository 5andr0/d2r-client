//! Andariel's death effects in the connected client.
//!
//! Installed missiles.txt row 307 (`andycontrol0`, pCltDoFunc 29) is client-only.
//! For class 156 entering death mode 0, start the control at her position. Arm camera shake
//! at client frame 90 (3600 ms at 40 ms per frame) for CltParam2 = 7 seconds.
//!
//! The game server owns her death: this observes the confirmed monster mode the server sent (the first DEATH of a
//! unit spawn whose monstats row is `andariel`) and arms the client-only presentation once per spawn.
//!
//! The same hook pushes the death to `d2r_render::map_particles::castapi::andariel` (the control's column fire,
//! ground fire bases, firewall makers and falling ceiling debris, `D2R_ANDARIEL_FX=0` off) and plays the
//! control's sounds here from the same schedule: `andariel_fire_end` (ProgSound at frame 315), `andariel_rock_1` per
//! debris hit (TravelSound of the two explosion rows), the columns' `andariel_fire_loop` (HOST POLICY: one voice at the
//! control from the first to the last column instead of one TravelSound per column) and the quake loop of the shake.
//!
//! Update quake volume every 40 ms from envelope magnitude m. Target volume is
//! `clamp(m * 255 / 20, 0, 255)` (102 for m = 8). Without a held voice
//! and v > 0 it starts sounds.txt 452 `andariel_quake_loop` 2D and sets the voice volume to 0; each call moves the
//! volume toward v by at most 6; at 0 the voice stops. HYPOTHESIS: the voice volume field replaces the row volume
//! (180), so the gain is the started gain x volume / 180. The envelope: build 2 s, hold 3 s, fade 2 s (CltParam2 7 s,
//! build = fade = 7 / 3 s truncated), from 3600 ms after the death.
//!
//! `D2R_ANDARIEL_DEATH=0` turns it off.

use std::collections::HashSet;

use d2_gs::d2gs::{Position, WorldEvent};
use d2_gs::monsters::{MonsterPacket, ServerUnitId, mode};

use crate::monsters::MonsterRegistry;

pub fn on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("D2R_ANDARIEL_DEATH").map_or(true, |v| v.trim() != "0"))
}

/// The monstats row whose death mode launches `andycontrol0` (class 156).
pub const ANDARIEL: &str = "andariel";
/// Unique modifier 33 `suicideminion_explode` (monumod.txt).
pub(crate) const SUICIDE_UMOD: u8 = 33;

pub fn suicide_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("D2R_SUICIDE_FX").map_or(true, |v| v.trim() != "0"))
}

#[derive(Default)]
pub struct AndarielDeath {
    armed: HashSet<(ServerUnitId, u32)>,
    suicide_armed: HashSet<(ServerUnitId, u32)>,
    runs: Vec<Run>,
}

/// Client frame of the control (ms).
const FRAME_MS: u64 = 40;
/// The shake starts at the control's frame 90.
const SHAKE_START_MS: u64 = 90 * FRAME_MS;
const SHAKE_MAGNITUDE: i64 = 8;
const SHAKE_BUILD_MS: i64 = 2000;
const SHAKE_HOLD_MS: i64 = 3000;
const SHAKE_FADE_MS: i64 = 2000;
const QUAKE_ROW_VOLUME: f32 = 180.0;
/// `andycolumnfire` Range (frames): the fire loop lasts until the last column ends.
const COLUMN_RANGE_FRAMES: u32 = 15;

/// Envelope magnitude of the death shake `t` ms after the death (None: no shake yet or any more).
fn shake_magnitude(t_ms: u64) -> Option<i64> {
    let t = t_ms.checked_sub(SHAKE_START_MS)? as i64;
    if t < SHAKE_BUILD_MS {
        Some(SHAKE_MAGNITUDE * t / SHAKE_BUILD_MS)
    } else if t < SHAKE_BUILD_MS + SHAKE_HOLD_MS {
        Some(SHAKE_MAGNITUDE)
    } else if t < SHAKE_BUILD_MS + SHAKE_HOLD_MS + SHAKE_FADE_MS {
        Some(SHAKE_MAGNITUDE * (SHAKE_BUILD_MS + SHAKE_HOLD_MS + SHAKE_FADE_MS - t) / SHAKE_FADE_MS)
    } else {
        None
    }
}

/// The quake loop voice and its current volume during the camera shake.
#[derive(Default)]
struct Quake {
    voice: Option<(u64, f32)>,
    level: i64,
}

impl Quake {
    /// One 40 ms update with magnitude `m`; returns false once silent and stopped.
    fn update(&mut self, sounds: &mut crate::item_sounds::ItemSounds, m: i64) -> bool {
        let v = (m * 255 / 20).clamp(0, 255);
        if self.voice.is_none() {
            if v == 0 {
                return false;
            }
            let Some(voice) = sounds.play_loop("andariel_quake_loop") else { return false };
            let Some(gain) = sounds.voice_gain(voice) else { return false };
            sounds.set_voice_gain(voice, 0.0);
            self.voice = Some((voice, gain));
            self.level = 0;
        }
        let Some((voice, gain)) = self.voice else { return false };
        self.level = if v > self.level { v.min(self.level + 6) } else { v.max(self.level - 6) };
        if self.level == 0 {
            sounds.stop_voice(voice);
            self.voice = None;
            return false;
        }
        sounds.set_voice_gain(voice, gain * self.level as f32 / QUAKE_ROW_VOLUME)
    }
}

/// One running control's sounds.
struct Run {
    start_ms: u64,
    pos: [f32; 2],
    /// (due ms, sounds.txt row, offset in subtiles), sorted.
    cues: Vec<(u64, &'static str, [f32; 2])>,
    next: usize,
    fire_loop: Option<(u64, String, String)>,
    fire_from_ms: u64,
    fire_until_ms: u64,
    fire_done: bool,
    quake: Quake,
    quake_steps: u64,
    quake_done: bool,
}

impl AndarielDeath {
    /// The `(unit, spawn)` whose death this event confirms for the first time, when that unit is Andariel.
    /// An already-dead corpse on assign (re-entering the level) does not count: the server sends it as an assign in
    /// DEAD / DEATH, not a mode change.
    pub fn died(&mut self, monsters: &MonsterRegistry, event: &WorldEvent) -> Option<(ServerUnitId, u32)> {
        if let WorldEvent::ActLoaded { .. } = event {
            self.armed.clear();
            self.suicide_armed.clear();
            return None;
        }
        let WorldEvent::Monster(packet) = event else { return None };
        if matches!(packet, MonsterPacket::Assign(_) | MonsterPacket::Removed { .. }) {
            return None;
        }
        if packet.modes().first() != Some(&mode::DEATH) {
            return None;
        }
        let id = packet.unit_id();
        let unit = monsters.get(id)?;
        if !unit.class.id.as_deref().is_some_and(|m| m.eq_ignore_ascii_case(ANDARIEL)) {
            return None;
        }
        self.armed.insert((id, unit.spawn)).then_some((id, unit.spawn))
    }
}

impl AndarielDeath {
    /// The `(unit, spawn, monstats, modifier 33)` of a suicide minion whose death this event
    /// confirms for the first time (the first DEATH mode change of the spawn; an assign in DEATH / DEAD does not count).
    /// The explosion itself is `d2r_render::map_particles::castapi::suicide`.
    pub fn suicide_died(&mut self, monsters: &MonsterRegistry, event: &WorldEvent) -> Option<(ServerUnitId, u32, String, bool)> {
        let WorldEvent::Monster(packet) = event else { return None };
        if matches!(packet, MonsterPacket::Assign(_) | MonsterPacket::Removed { .. }) {
            return None;
        }
        if packet.modes().first() != Some(&mode::DEATH) {
            return None;
        }
        let id = packet.unit_id();
        let unit = monsters.get(id)?;
        let mid = unit.class.id.as_deref()?;
        if !mid.to_ascii_lowercase().starts_with("suicideminion") {
            return None;
        }
        if self.suicide_armed.len() > 4096 {
            self.suicide_armed.clear();
        }
        let mod33 = unit.instance.umods().contains(&SUICIDE_UMOD);
        self.suicide_armed.insert((id, unit.spawn)).then(|| (id, unit.spawn, mid.to_owned(), mod33))
    }

    /// The confirmed death starts the control's sounds (and, with the renderer, its effects).
    pub fn start(&mut self, monsters: &MonsterRegistry, id: ServerUnitId, now_ms: u64) {
        let Some(unit) = monsters.get(id) else { return };
        let pos = [f32::from(unit.position.x), f32::from(unit.position.y)];
        #[cfg(feature = "world")]
        {
            use d2r_render::map_particles::castapi::andariel as fx;
            let seed = fx::seed_of(id.0);
            fx::push_death(fx::Death { monster: id.0, seed });
            let (spawns, mut cues) = fx::schedule(seed);
            cues.extend(fx::debris_cues(&spawns));
            let mut cues: Vec<(u64, &'static str, [f32; 2])> =
                cues.into_iter().map(|c| (now_ms + u64::from(c.frame) * FRAME_MS, c.sound, c.offset)).collect();
            cues.sort_by_key(|c| c.0);
            let columns = spawns.iter().filter(|s| s.kind == fx::Kind::ColumnFire);
            let first = columns.clone().map(|s| s.frame).min().unwrap_or(0);
            let last = columns.map(|s| s.frame).max().unwrap_or(0) + COLUMN_RANGE_FRAMES;
            eprintln!("andy andariel control sounds: {} cues, fire loop frames {first}..{last}", cues.len());
            self.runs.push(Run {
                start_ms: now_ms,
                pos,
                cues,
                next: 0,
                fire_loop: None,
                fire_from_ms: now_ms + u64::from(first) * FRAME_MS,
                fire_until_ms: now_ms + u64::from(last) * FRAME_MS,
                fire_done: false,
                quake: Quake::default(),
                quake_steps: 0,
                quake_done: false,
            });
        }
        #[cfg(not(feature = "world"))]
        let _ = (pos, now_ms);
    }

    /// Every frame: due cues, the fire loop and the quake loop's 40 ms updates.
    pub fn tick(&mut self, sounds: &mut crate::item_sounds::ItemSounds, listener: Option<Position>, now_ms: u64) {
        if self.runs.is_empty() {
            return;
        }
        let listener = listener.map(|p| [f32::from(p.x), f32::from(p.y)]);
        for run in &mut self.runs {
            let at = |o: [f32; 2]| [run.pos[0] + o[0], run.pos[1] + o[1]];
            while run.next < run.cues.len() && run.cues[run.next].0 <= now_ms {
                let (_, sound, offset) = run.cues[run.next];
                run.next += 1;
                if let Some(l) = listener {
                    sounds.play_at(sound, at(offset), l);
                }
            }
            if !run.fire_done && now_ms >= run.fire_from_ms {
                if now_ms >= run.fire_until_ms {
                    if let Some((voice, ..)) = run.fire_loop.take() {
                        sounds.stop_voice(voice);
                    }
                    run.fire_done = true;
                } else if let Some(l) = listener {
                    match &run.fire_loop {
                        None => run.fire_loop = sounds.play_loop_at("andariel_fire_loop", run.pos, l),
                        Some((voice, member, path)) => {
                            if !sounds.place_voice(*voice, member, path, run.pos, l) {
                                run.fire_loop = None;
                            }
                        }
                    }
                }
            }
            if !run.quake_done {
                let elapsed = now_ms.saturating_sub(run.start_ms);
                while !run.quake_done && run.quake_steps * FRAME_MS <= elapsed {
                    let t = run.quake_steps * FRAME_MS;
                    run.quake_steps += 1;
                    match shake_magnitude(t) {
                        Some(m) => {
                            run.quake.update(sounds, m);
                        }
                        None if t >= SHAKE_START_MS => {
                            // the shake ended: keep calling with 0 until the voice is down and stopped
                            if !run.quake.update(sounds, 0) {
                                run.quake_done = true;
                            }
                        }
                        None => {}
                    }
                }
            }
        }
        self.runs.retain(|r| r.next < r.cues.len() || !r.fire_done || !r.quake_done);
    }
}

#[cfg(test)]
mod behavior_tests {
    use super::*;

    #[test]
    fn shake_envelope_builds_holds_and_fades() {
        assert_eq!(shake_magnitude(0), None);
        assert_eq!(shake_magnitude(3600), Some(0));
        assert_eq!(shake_magnitude(3600 + 1000), Some(4));
        assert_eq!(shake_magnitude(3600 + 2000), Some(8));
        assert_eq!(shake_magnitude(3600 + 4999), Some(8));
        assert_eq!(shake_magnitude(3600 + 6000), Some(4));
        assert_eq!(shake_magnitude(3600 + 7000), None);
        // Andariel's held magnitude 8 targets volume 102.
        assert_eq!((8i64 * 255 / 20).clamp(0, 255), 102);
    }

    /// Verify death effects for every suicide minion row of
    /// the installed monstats (`BaseId` suicideminion1 or `AI` SuicideMinion, derived from the table by
    /// `suicide::table_rows`, not a hard-coded list) arms the explosion exactly once per spawn on the first
    /// confirmed DEATH, with modifier 33 when the server sent it. Re-sent DEATH, DEAD, a removal and a corpse re-assign
    /// in DEAD (re-entering the area) never arm it again, so the explosion is not replayed and the corpse does not
    /// "reappear" as a new death; a new spawn of the same id arms once more. A non-suicide row never arms.
    #[cfg(feature = "world")]
    #[test]
    fn installed_every_suicide_row_arms_once_per_spawn() {
        use std::sync::{Arc, Mutex};

        use d2r_assets::casc::CascSource;
        use d2r_assets::monster_catalog::{self as cat, MonsterCatalog, MonsterFiles};
        use d2r_render::map_particles::cast::tsv_rows;
        use d2r_render::map_particles::castapi::suicide::table_rows;
        use d2_gs::monsters::{Life128, MonsterAssign, MonsterClassId};

        let game = CascSource::locate().unwrap_or_else(|e| panic!("the installed game: {}", e.0));
        struct Casc(Mutex<CascSource>);
        impl MonsterFiles for Casc {
            fn read(&self, rel: &str) -> Result<Vec<u8>, String> {
                self.0.lock().unwrap().read_raw(rel).map_err(|e| e.0)
            }
            fn contains(&self, rel: &str) -> bool {
                self.0.lock().unwrap().read_raw(rel).is_ok()
            }
        }
        let files = Casc(Mutex::new(game));
        let monstats = tsv_rows(&files.read("data/global/excel/monstats.txt").expect("monstats.txt"));
        let suicide = table_rows(&monstats);
        assert!(suicide.len() >= 6, "installed suicide rows: {suicide:?}");
        let class_of = |id: &str| -> u16 {
            let row = monstats
                .iter()
                .find(|r| r.get("Id").is_some_and(|i| i.trim().eq_ignore_ascii_case(id)))
                .unwrap_or_else(|| panic!("monstats row {id}"));
            let hc = row.get("*hcIdx").or_else(|| row.get("hcIdx")).unwrap_or_else(|| panic!("{id}: no hcIdx"));
            hc.trim().parse().unwrap_or_else(|e| panic!("{id}: hcIdx {hc:?}: {e}"))
        };
        let catalog = Arc::new(MonsterCatalog::load(&files, cat::DEFAULT_LANGUAGE));
        let mut reg = MonsterRegistry::new(Some(catalog));
        let mut hook = AndarielDeath::default();
        let at = Position { x: 5000, y: 5000 };
        let assign = |id: u32, class: u16, m: u8| MonsterPacket::Assign(MonsterAssign {
            id: ServerUnitId(id),
            class: MonsterClassId(class),
            position: at,
            life: Life128(if m == mode::NEUTRAL { 128 } else { 0 }),
            bits: vec![m],
        });
        let action = |id: u32, action: u8| MonsterPacket::Action {
            id: ServerUnitId(id),
            action,
            position: at,
            mode_data: 0,
            hit_class: 0,
        };
        let removed = |id: u32| MonsterPacket::Removed {
            unit: d2_gs::monsters::UnitRef { unit_type: d2_gs::monsters::UNIT_MONSTER, id: ServerUnitId(id) },
        };
        fn step(
            reg: &mut MonsterRegistry,
            hook: &mut AndarielDeath,
            packet: MonsterPacket,
        ) -> Option<(ServerUnitId, u32, String, bool)> {
            reg.apply(&packet);
            hook.suicide_died(reg, &WorldEvent::Monster(packet))
        }
        let mut failures = Vec::new();
        for (k, row) in suicide.iter().enumerate() {
            let class = class_of(row);
            for mod33 in [true, false] {
                let id = 1000 + 2 * k as u32 + u32::from(!mod33);
                let mut fail = |what: String| failures.push(format!("{row} (class {class}, mod33 {mod33}): {what}"));
                step(&mut reg, &mut hook, assign(id, class, mode::NEUTRAL));
                let Some(unit) = reg.get(ServerUnitId(id)) else {
                    fail("assign not registered".into());
                    continue;
                };
                if !unit.class.id.as_deref().is_some_and(|m| m.eq_ignore_ascii_case(row)) {
                    fail(format!("catalog class id {:?}", unit.class.id));
                    continue;
                }
                let first = unit.spawn;
                if mod33 {
                    reg.apply_kind(ServerUnitId(id), 0, [SUICIDE_UMOD, 0, 0], false);
                }
                // The first confirmed DEATH (action 8) arms once, with the row and modifier 33 as sent.
                let got = step(&mut reg, &mut hook, action(id, 8));
                let want = Some((ServerUnitId(id), first, unit_id_of(&reg, id), mod33));
                if got != want {
                    fail(format!("first DEATH {got:?}, want {want:?}"));
                }
                if reg.get(ServerUnitId(id)).map(|u| u.mode) != Some(mode::DEATH) {
                    fail("mode after DEATH".into());
                }
                // A re-sent DEATH and the DEAD mode never arm again.
                for (what, a) in [("repeated DEATH", 8), ("DEAD", 9)] {
                    if let Some(again) = step(&mut reg, &mut hook, action(id, a)) {
                        fail(format!("{what} re-armed {again:?}"));
                    }
                }
                if reg.get(ServerUnitId(id)).map(|u| u.mode) != Some(mode::DEAD) {
                    fail("mode after DEAD".into());
                }
                // Removal leaves no stale unit; a corpse re-assign (DEAD) is not a new death.
                if step(&mut reg, &mut hook, removed(id)).is_some() || reg.get(ServerUnitId(id)).is_some() {
                    fail("removal armed or kept the unit".into());
                }
                for m in [mode::DEAD, mode::DEATH] {
                    if let Some(again) = step(&mut reg, &mut hook, assign(id, class, m)) {
                        fail(format!("corpse assign in mode {m} armed {again:?}"));
                    }
                    if let Some(again) = step(&mut reg, &mut hook, action(id, 9)) {
                        fail(format!("DEAD after corpse assign in mode {m} armed {again:?}"));
                    }
                    step(&mut reg, &mut hook, removed(id));
                }
                // A new living spawn of the same id explodes once more.
                step(&mut reg, &mut hook, assign(id, class, mode::NEUTRAL));
                let spawn = reg.get(ServerUnitId(id)).map_or(0, |u| u.spawn);
                if mod33 {
                    reg.apply_kind(ServerUnitId(id), 0, [SUICIDE_UMOD, 0, 0], false);
                }
                let got = step(&mut reg, &mut hook, action(id, 8));
                if got.as_ref().map(|g| (g.0, g.1, g.3)) != Some((ServerUnitId(id), spawn, mod33)) || spawn <= first {
                    fail(format!("new spawn {spawn} DEATH {got:?}"));
                }
                step(&mut reg, &mut hook, removed(id));
            }
        }
        fn unit_id_of(reg: &MonsterRegistry, id: u32) -> String {
            reg.get(ServerUnitId(id)).and_then(|u| u.class.id.clone()).unwrap_or_default()
        }
        // A non-suicide row (the Act 5 minion of destruction) never takes the suicide path.
        let other = class_of("minion1");
        step(&mut reg, &mut hook, assign(9000, other, mode::NEUTRAL));
        reg.apply_kind(ServerUnitId(9000), 0, [SUICIDE_UMOD, 0, 0], false);
        if let Some(got) = step(&mut reg, &mut hook, action(9000, 8)) {
            failures.push(format!("minion1 armed the suicide path: {got:?}"));
        }
        eprintln!("SUICIDE client rows {} armed once per spawn: {suicide:?}", suicide.len());
        assert!(failures.is_empty(), "{} failures:\n{}", failures.len(), failures.join("\n"));
    }
}
