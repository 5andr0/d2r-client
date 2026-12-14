//! Timed terrain decals for Vile Mother S1 and the reviewed monster Death clips.
#[path = "bestiary_fx/death_decals.rs"]
pub(crate) mod death;
#[doc(hidden)]
#[path = "bestiary_fx/death_decal_seam.rs"]
pub mod death_decal_seam;

use super::{ActorSet, EffectInstance, EffectProgram, InstanceConfig, M4, MountPose, advance_mounted};
use d2r_particles::pvm::capture::{self, LayerPlan};
use std::sync::Arc;

pub(crate) const SPRAY: &str = "data/hd/vfx/particles/character/enemy/fallen1/death/vfx_fallen_bloodspray.particles";
pub(crate) const ARC: &str = "data/hd/vfx/particles/character/enemy/fallen1/death/vfx_fallen_bloodarc.particles";
pub(crate) const DURIEL_DEATH: &str = "data/hd/vfx/particles/character/enemy/duriel/duriel_death.particles";
pub(crate) const VILE_BLOOD: &str = "data/hd/vfx/particles/character/enemy/vilemother1/skill1/vfx_vilemother_skill1_blood.particles";
const VILE_TIMELINES: &str = "data/hd/character/enemy/vilemother1/animation/combined.timelines";
const NECK: &str = "neck_bind_jnt";
const ROOT: &str = "root";
const FALLEN_TIMELINES: &str = "data/hd/character/enemy/fallen1/animation/combined.timelines";
const DURIEL_TIMELINES: &str = "data/hd/character/enemy/duriel/animation/combined.timelines";
/// Set HD MonsterState to the unit mode. Duriel's Death VM uses DT (0 in monmode.txt)
/// to distinguish `__e_DeathDecal` from the corpse decal `__e_DeadDecal`.
const MONSTER_STATE: &str = "__a_MonsterState";
const MODE_DT: i32 = 0;

/// The timeline owner (preview actor id) and its projected decal programs.
pub(crate) fn owner(timelines: &str) -> Option<(&'static str, &'static [&'static str])> {
    if timelines.eq_ignore_ascii_case(FALLEN_TIMELINES) {
        Some(("fallen1", &[ARC, SPRAY]))
    } else if timelines.eq_ignore_ascii_case(DURIEL_TIMELINES) {
        Some(("duriel", &[DURIEL_DEATH]))
    } else if timelines.eq_ignore_ascii_case(VILE_TIMELINES) {
        Some(("vilemother1", &[VILE_BLOOD]))
    } else {
        None
    }
}

pub(crate) fn activity(timelines: &str) -> Option<(&'static str, &'static str)> {
    if death::for_timeline(timelines).is_some() { return Some(("DT", "death")); }
    owner(timelines).map(|(id, _)| if id == "vilemother1" { ("S1", "skill1") } else { ("DT", "death") })
}

/// Programs routed to the terrain receiver outside the generic particle pack.
pub(crate) fn projected(program: &str) -> bool {
    matches!(program, ARC | SPRAY | DURIEL_DEATH | VILE_BLOOD) || death::for_program(program).is_some()
}

pub(crate) struct Source {
    pub program: Arc<EffectProgram>,
    pub plans: Vec<LayerPlan>,
    pub key: String,
    pub(super) first: f64,
    pub(super) duration: f64,
    pub(super) monster_state: Option<i32>,
    // Fixed placements store just the original birth transform. Following placements
    // retain each original pose at the particle VM's exact 60 Hz clock.
    pub(super) sockets: Vec<M4>,
}

impl Source {
    pub(super) fn bind(actor: &ActorSet, key: &str, clip: &str, socket: &str, first: f64, fixed: bool, bytes: &[u8]) -> Result<Self, String> {
        let monster_state = match (key, fixed) {
            (SPRAY, false) | (ARC, true) if socket.eq_ignore_ascii_case(NECK) => None,
            (DURIEL_DEATH, false) if socket.eq_ignore_ascii_case(ROOT) => Some(MODE_DT),
            // The S1 chest event signals its pool directly. Its liquid splash
            // requires a separate renderer and a collision, never a fake hit.
            (VILE_BLOOD, false) if socket.eq_ignore_ascii_case("chest") => None,
            _ => return Err(format!("{clip}/{socket}/{key}: unsupported projected decal occurrence")),
        };
        if clip != (if key == VILE_BLOOD { "skill1" } else { "death" }) {
            return Err(format!("{clip}/{socket}/{key}: unsupported projected decal occurrence"));
        }
        let duration = f64::from(actor.duration(clip).map_err(|e| e.to_string())?);
        if !first.is_finite() || first < 0. || first >= duration {
            return Err(format!("{key}: invalid projected event time {first}"));
        }
        let index = actor.bone_index(socket).ok_or_else(|| format!("{key}: unbound {socket}"))?;
        let count = if fixed { 1 } else { ((duration - first) * 60.).floor() as usize + 1 };
        let mut sockets = Vec::with_capacity(count);
        for tick in 0..count {
            let t = ((first + tick as f64 / 60.) as f32).min((duration as f32).next_down());
            let pose = actor.pose_matrices(clip, t).map_err(|e| e.to_string())?;
            let matrix = pose.world.get(index).ok_or("missing posed decal socket")?;
            sockets.push(*matrix);
        }
        let program = Arc::new(EffectProgram::bind(bytes).map_err(|e| e.to_string())?);
        let plans = capture::plan(&program).map_err(|e| e.to_string())?;
        Ok(Self { program, plans, key: key.into(), first, duration, monster_state, sockets })
    }
}

#[derive(Default)]
pub(super) struct Playback {
    active: Option<Running>,
}

struct Running {
    replay: (u64, u64),
    instance: EffectInstance,
    previous: Option<MountPose>,
}

pub(crate) struct Frame<'a> {
    pub source: &'a Source,
    pub instance: &'a EffectInstance,
    pub world: M4,
}

impl Playback {
    /// Call on each frame for the selected projected clip. The caller discards the
    /// playback when the activity changes. Seek and loop restart from event birth.
    pub(super) fn frame<'a>(&'a mut self, source: &'a Source, replay: (u64, u64), seconds: f64, world: &M4, view: &M4)
        -> Result<Option<Frame<'a>>, String>
    {
        if !seconds.is_finite() || seconds < source.first || seconds > source.duration {
            self.active = None;
            return Ok(None);
        }
        let due = ((seconds - source.first) * 60.).floor() as u64 + 1;
        if self.active.as_ref().is_none_or(|r| r.replay != replay || r.instance.frame > due || !Arc::ptr_eq(&r.instance.program, &source.program)) {
            // No original physics body is bound at the character-select stage. A
            // zero distance would manufacture contacts in the spray program.
            let config = InstanceConfig { native_axes: true, no_scene_hit: true, ..InstanceConfig::default() };
            let mut instance = EffectInstance::new(source.program.clone(), config).map_err(|e| e.0)?;
            if let Some(state) = source.monster_state {
                instance.set_host_int(MONSTER_STATE, state).map_err(|e| e.0)?;
            }
            self.active = Some(Running { replay, instance, previous: None });
        }
        let running = self.active.as_mut().ok_or("missing Death decal instance")?;
        // Advance one original socket pose per tick, even after a large forward
        // seek. Refresh the transform for an unchanged tick after a camera move.
        let mut next = (running.instance.frame + 1).min(due);
        loop {
            let index = if source.sockets.len() == 1 { 0 } else { (next - 1) as usize };
            let socket = *source.sockets.get(index).ok_or("projected decal clock exceeded its source pose track")?;
            let emitter = advance_mounted(&mut running.instance, socket, world, view, next, &mut running.previous)?;
            if next == due {
                return Ok(Some(Frame { source, instance: &running.instance, world: emitter }));
            }
            next += 1;
        }
    }
}

#[derive(Default)]
pub(crate) struct FallenDecals {
    pub(super) entries: Vec<(Arc<Source>, Playback)>,
}

impl FallenDecals {
    pub(crate) fn load(actor: &ActorSet, timeline: &super::super::timed_fx::Timelines,
        read: &dyn Fn(&str) -> Result<Vec<u8>, String>) -> Self
    {
        use super::super::timed_fx::report;
        let mut out = Self::default();
        if let Some(spec) = death::for_timeline(&timeline.reference) {
            let mut seen = std::collections::BTreeSet::new();
            for event in timeline.death_events().iter().filter(|e| spec.accepts(e)) {
                if !seen.insert(event.time.to_bits()) { continue; }
                match read(spec.key).and_then(|bytes| spec.bind(actor, event, &bytes)) {
                    Ok(source) => out.entries.push((Arc::new(source), Playback::default())),
                    Err(reason) => report(spec.actor, "DT", spec.key, Some(event.time.into()), &reason),
                }
            }
            return out;
        }
        let Some((id, programs)) = owner(&timeline.reference) else { return out };
        let Some((mode, clip)) = activity(&timeline.reference) else { return out };
        for e in timeline.placements(id, mode, clip) {
            if !programs.contains(&e.program.as_str()) { continue; }
            if e.end.is_some() || e.hard_kill || e.connection.is_some() || e.local != glam::Mat4::IDENTITY.to_cols_array() || e.offset != [0.; 3] {
                report(id, mode, &e.program, Some(e.time), "unsupported projected decal lifetime or transform");
                continue;
            }
            let result = read(&e.program).and_then(|bytes| Source::bind(actor, &e.program, clip, &e.bone,
                e.time, e.detached_clip.is_some(), &bytes));
            match result {
                Ok(source) => out.entries.push((Arc::new(source), Playback::default())),
                Err(reason) => report(id, mode, &e.program, Some(e.time), &reason),
            }
        }
        out
    }

    pub(crate) fn frames(&mut self, clock: Option<((u64, u64), f64)>, world: &M4, view: &M4)
        -> Result<Vec<Frame<'_>>, String>
    {
        let Some((replay, seconds)) = clock else {
            for (_, playback) in &mut self.entries { playback.active = None; }
            return Ok(Vec::new());
        };
        let mut frames = Vec::with_capacity(self.entries.len());
        for (source, playback) in &mut self.entries {
            if let Some(frame) = playback.frame(source, replay, seconds, world, view)? { frames.push(frame); }
        }
        Ok(frames)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::super::super::{load_for, timed_fx::DURIEL_GUSH};
    use d2r_render::map_particle_decals as pd;
    use std::{collections::BTreeMap, path::PathBuf};

    /// Live decal samples per renderer layer of one Death decal frame.
    fn layer_samples(frame: &Frame<'_>, renderers: &[pd::DecalRenderer]) -> BTreeMap<usize, usize> {
        let mut out = BTreeMap::new();
        for sample in pd::decal_samples(frame.instance, &frame.source.plans, renderers) {
            *out.entry(sample.layer).or_insert(0) += 1;
        }
        out
    }

    /// Duriel use 282 (death/animationEvents/8, time-zero root SpawnVFX of duriel_death.particles) on the projected
    /// terrain-decal receiver, with neutral, replay, continuous-socket, gush (276-281) and Fallen controls.
    #[test]
    #[ignore = "reads installed Duriel and Fallen actors, timelines and death programs"]
    fn installed_duriel_time_zero_death_decal() {
        let root = PathBuf::from(std::env::var_os("D2R_BESTIARY_CENSUS_REPO").unwrap());
        let _ = d2r_assets::gamefiles::require();
        let limits = wgpu::Limits::default();
        let unit = load_for(&root, "duriel", None, None, None, &limits).unwrap();
        let timeline = unit.timeline.as_ref().unwrap();
        assert_eq!(owner(&timeline.reference).map(|(id, _)| id), Some("duriel"));
        // Neutral control: no Death decal and no gush outside Death.
        assert!(timeline.placements("duriel", "cpu/NU", "neutral").iter().all(|e| !projected(&e.program) && e.program != DURIEL_GUSH));
        let death = timeline.placements("duriel", "cpu/DT", "death");
        let zero: Vec<_> = death.iter().filter(|e| e.program == DURIEL_DEATH).collect();
        assert_eq!(zero.len(), 1);
        let e = zero[0];
        assert_eq!((e.bone.as_str(), e.time, e.end, e.hard_kill, e.connection.is_none(), e.detached_clip.is_none()),
            ("root", 0.0, None, false, true, true));
        // Uses 276-281 stay on the connected liquid route, untouched by the decal receiver.
        let gush: Vec<_> = death.iter().filter(|e| e.program == DURIEL_GUSH).collect();
        assert_eq!(gush.len(), 6);
        assert!(gush.iter().all(|e| e.connection.is_some() && !projected(&e.program)));

        let mut decals = unit.fallen_decals;
        assert_eq!(decals.entries.len(), 1, "Duriel time-zero decal did not bind");
        let duration = f64::from(unit.set.duration("death").unwrap());
        {
            let source = &decals.entries[0].0;
            assert_eq!((source.key.as_str(), source.monster_state, source.first), (DURIEL_DEATH, Some(MODE_DT), 0.0));
            // Continuous socket: one root pose per 60 Hz tick over the whole Death clip.
            assert_eq!(source.sockets.len(), (duration * 60.).floor() as usize + 1);
        }
        let renderers = pd::decal_renderers(&decals.entries[0].0.program, &decals.entries[0].0.plans).unwrap();
        let bound: Vec<_> = renderers.iter().map(|r| (r.layer, r.renderer)).collect();
        assert_eq!(bound, [(3, 0), (5, 0)], "Duriel death decal renderers");
        let world = unit.world0;
        let view = glam::Mat4::IDENTITY.to_cols_array();
        let ticks = (duration * 60.).floor() as u64;
        let run = |decals: &mut FallenDecals, replay: (u64, u64)| {
            let mut first = None;
            let mut peak: BTreeMap<usize, usize> = BTreeMap::new();
            let mut handles = 0;
            for tick in 0..=ticks {
                let seconds = tick as f64 / 60.;
                let frames = decals.frames(Some((replay, seconds)), &world, &view).unwrap();
                assert_eq!(frames.len(), 1);
                assert_eq!(frames[0].instance.frame, tick + 1);
                handles = handles.max(frames[0].instance.decals().live().filter(|(_, _, enabled)| *enabled).count());
                let layers = layer_samples(&frames[0], &renderers);
                if first.is_none() && !layers.is_empty() { first = Some(tick + 1); }
                for (layer, n) in layers { let p = peak.entry(layer).or_insert(0); *p = (*p).max(n); }
            }
            (first, peak, handles)
        };
        let (first, peak, handles) = run(&mut decals, (1, 0));
        println!("DURIEL_DEATH_DECAL state=DT ticks={} first_sample_vm_frame={first:?} peak_samples_by_layer={peak:?} peak_enabled_handles={handles}", ticks + 1);
        assert!(peak.get(&3).is_some_and(|&n| n > 0), "no live DeathDecal (layer 3) sample under DT");
        // Replay control: a new replay serial restarts the VM at event birth.
        let restarted = decals.frames(Some(((2, 0), 0.1)), &world, &view).unwrap();
        assert_eq!(restarted[0].instance.frame, 7);
        // Before the clip, after the clip and without a clock nothing plays.
        assert!(decals.frames(Some(((2, 0), duration + 0.01)), &world, &view).unwrap().is_empty());
        assert!(decals.frames(None, &world, &view).unwrap().is_empty());
        // Informational state probe: the corpse state (DD, 12) under the same clock.
        let dd = Arc::new(Source { monster_state: Some(12), program: decals.entries[0].0.program.clone(),
            plans: decals.entries[0].0.plans.clone(), key: DURIEL_DEATH.into(), first: 0., duration,
            sockets: decals.entries[0].0.sockets.clone() });
        let mut probe = FallenDecals { entries: vec![(dd, Playback::default())] };
        let (dd_first, dd_peak, dd_handles) = run(&mut probe, (1, 0));
        println!("DURIEL_DEATH_DECAL state=DD(12) probe first_sample_vm_frame={dd_first:?} peak_samples_by_layer={dd_peak:?} peak_enabled_handles={dd_handles}");

        // Fallen control: the existing spray and arc sources still bind unchanged.
        let fallen = load_for(&root, "fallen1", None, None, None, &limits).unwrap();
        let mut keys: Vec<_> = fallen.fallen_decals.entries.iter().map(|(s, _)| (s.key.as_str(), s.monster_state, s.sockets.len() == 1)).collect();
        keys.sort();
        assert_eq!(keys, [(ARC, None, true), (SPRAY, None, false)]);
    }
}
