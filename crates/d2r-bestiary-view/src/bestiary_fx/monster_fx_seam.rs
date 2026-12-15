//! Client test seam of two timed Bestiary monster effects: Duriel's Death timeline (the six connected
//! `duriel_death_gush` liquid uses and the time-zero root `duriel_death` decal program) and Maggot Baby Attack 2
//! (`vfx_maggotbaby1_attack2`, FastLit spray on the head). Each report drives the same loaders and VMs as the
//! render view and returns plain data for the integration tests in `crates/d2r-bestiary-view/tests`, because the copied
//! viewer test modules do not build in this crate. Client only; not part of the viewer copy.
use std::collections::BTreeMap;
use std::path::Path;

use d2r_render::map_particle_decals as pd;
use d2r_render::map_particles::live_skull::enabled;
use d2r_ui::bestiary::Bestiary;
use glam::{Mat4, Vec3};

use super::super::{load_for, supported_skill};
use super::timed_fx::DURIEL_GUSH;
use super::{Placement, PreparedEffects, Socket, advance_mounted, fallen_decals, liquid, maggot_fastlit};

pub const DURIEL_DEATH: &str = fallen_decals::DURIEL_DEATH;
pub const DURIEL_GUSH_PROGRAM: &str = DURIEL_GUSH;
pub const MAGGOT_ATTACK2: &str = maggot_fastlit::PROGRAM;
pub const MAGGOT_DECAL_OMISSION: &str = maggot_fastlit::DECAL_OMISSION;

/// Parse an installed `.particles` program and confirm it has at least one renderer and no unresolved callbacks.
pub fn validate_program(path: &str, bytes: &[u8]) -> Result<(), String> {
    let program = d2r_particles::pvm::EffectProgram::bind(bytes)
        .map_err(|e| format!("failed to bind {path}: {e}"))?;
    if !program.unresolved_functions.is_empty() {
        return Err(format!("unresolved callbacks in {path}: {:?}", program.unresolved_functions));
    }
    if !program.layers.iter().any(|l| !l.renderers.is_empty()) {
        return Err(format!("no renderers in {path}"));
    }
    Ok(())
}

/// One timed SpawnVFX placement as the view schedules it.
#[derive(Clone, Debug, PartialEq)]
pub struct Event {
    pub program: String,
    pub bone: String,
    pub time: f64,
    pub end: Option<f64>,
    pub hard_kill: bool,
    /// The connected target socket (`SpawnVFXConnected`).
    pub target: Option<String>,
    pub detached: bool,
    pub identity_local: bool,
}

impl Event {
    fn of(p: &Placement) -> Self {
        Self {
            program: p.program.clone(), bone: p.bone.clone(), time: p.time, end: p.end, hard_kill: p.hard_kill,
            target: p.connection.as_ref().map(|c| c.target.clone()), detached: p.detached_clip.is_some(),
            identity_local: p.local == Mat4::IDENTITY.to_cols_array(),
        }
    }
}

/// The Bestiary picker with the view's skill filter, its catalogue loaded.
pub fn picker() -> Result<Bestiary, String> {
    let mut ui = Bestiary::default();
    ui.set_preview_skill_filter(supported_skill);
    ui.wait_loaded().map_err(|e| e.to_string())?;
    Ok(ui)
}

// The integration binary supplies a selection published by the ordinary UI draw. Keep the
// loader and playback types private to the view, including when built without the audio feature.
#[doc(hidden)]
pub use super::super::skills::{
    diablo::baal_checks::{inferno317, nova316},
    mephisto::mephisto_checks::poison_nova192,
};

pub(in crate::bestiary_view) fn prepared(
    root: &Path,
    selection: &d2r_ui::bestiary::View,
) -> (super::super::Loaded, super::super::PreparedSkill) {
    use super::super::{BestiaryView, SkillRead, activity_choice, load_preview_actor};
    let actor = load_preview_actor(root, &selection.hd_dir, None, None, &wgpu::Limits::default()).unwrap();
    let activity = activity_choice(&selection.monstats_id, &selection.mode, selection.selected_skill).unwrap();
    let mut renderer = BestiaryView { root: root.to_owned(), ..Default::default() };
    let SkillRead::Loading(result) = renderer.start_skill_source(selection, &actor, activity)
        else { panic!("expected the ordinary skill loader") };
    let prepared = result.recv().unwrap().unwrap();
    assert!(prepared.requires_receiver());
    (actor, prepared)
}

#[doc(hidden)]
#[path = "../../tests/monster_fx/npc_pose.rs"]
pub mod npc_pose;

/// One connected Duriel gush use (276..281) driven through the view's liquid producer at the 60 Hz VM clock.
#[derive(Clone, Debug)]
pub struct GushUse {
    pub event: Event,
    /// Ticks from birth to the clip end (the producer's sample count).
    pub ticks: u64,
    /// The most enabled liquid rows of one tick, and the ticks that had any.
    pub peak_rows: usize,
    pub ticks_with_rows: u64,
    /// Rows still enabled on the last tick of the clip (the soft timeout keeps born particles).
    pub rows_at_clip_end: usize,
    /// Rows on the ticks after the authored soft timeout.
    pub rows_after_timeout: usize,
    /// The emitter stays at the source socket's birth position (world space, max distance over the ticks).
    pub emitter_drift: f32,
    /// How far each socket moved during the use (world units): source, target.
    pub socket_travel: [f32; 2],
    /// Every packet chunk of every tick encoded as many quads as rows.
    pub packets_match_rows: bool,
}

/// Duriel's time-zero root decal program (use 282) driven through the projected terrain-decal producer.
#[derive(Clone, Debug)]
pub struct DeathDecal {
    pub key: String,
    pub monster_state: Option<i32>,
    pub first: f64,
    pub socket_samples: usize,
    /// (layer, renderer) of each class-5 decal renderer of the program.
    pub renderers: Vec<(usize, usize)>,
    /// VM frame of the first live decal sample, the most samples per renderer layer and the most enabled handles.
    pub first_sample_frame: Option<u64>,
    pub peak_by_layer: BTreeMap<usize, usize>,
    pub peak_handles: usize,
    /// Every tick advanced the VM to exactly `tick + 1`.
    pub clock_exact: bool,
    /// VM frame after a new replay serial at 0.1 s (a restart from event birth gives 7).
    pub replay_frame: u64,
    /// Frames returned after the clip end and without a clock.
    pub after_clip: usize,
    pub no_clock: usize,
    /// The same clock with the corpse state DD (12) instead of DT (0).
    pub dd_first_sample_frame: Option<u64>,
    pub dd_peak_by_layer: BTreeMap<usize, usize>,
    /// Every sixth VM frame of the DT run with live samples: (VM frame, instance world, the samples' decal inputs).
    pub sample_trace: Vec<(u64, [f32; 16], Vec<pd::DecalSample>)>,
}

#[derive(Clone, Debug)]
pub struct DurielDeath {
    pub clip_seconds: f64,
    pub neutral_events: Vec<Event>,
    pub death_events: Vec<Event>,
    /// Programs the actor's always-on effects name.
    pub ambient_programs: Vec<String>,
    pub gush: Vec<GushUse>,
    pub decals: Vec<DeathDecal>,
    /// The liquid program has no unresolved callbacks and one renderer, on layer 2.
    pub liquid_renderers_by_layer: Vec<usize>,
    pub liquid_sources_loaded: bool,
}

fn layer_samples(frame: &fallen_decals::Frame<'_>, renderers: &[pd::DecalRenderer]) -> BTreeMap<usize, usize> {
    let mut out = BTreeMap::new();
    for sample in pd::decal_samples(frame.instance, &frame.source.plans, renderers) {
        *out.entry(sample.layer).or_insert(0) += 1;
    }
    out
}

type DecalRun = (Option<u64>, BTreeMap<usize, usize>, usize, bool, Vec<(u64, [f32; 16], Vec<pd::DecalSample>)>);

/// Runs a projected Death decal source from birth to the clip end: (first sample frame, peak per layer,
/// peak enabled handles, clock exact, sample trace).
fn run_decal(decals: &mut fallen_decals::FallenDecals, at: usize, replay: (u64, u64), duration: f64, world: &[f32; 16],
    renderers: &[pd::DecalRenderer]) -> Result<DecalRun, String>
{
    let mut trace = Vec::new();
    let view = Mat4::IDENTITY.to_cols_array();
    let ticks = (duration * 60.).floor() as u64;
    let (mut first, mut peak, mut handles, mut exact) = (None, BTreeMap::<usize, usize>::new(), 0, true);
    for tick in 0..=ticks {
        let frames = decals.frames(Some((replay, tick as f64 / 60.)), world, &view)?;
        let frame = frames.get(at).ok_or("Death decal source returned no frame inside its clip")?;
        exact &= frame.instance.frame == tick + 1;
        handles = handles.max(frame.instance.decals().live().filter(|(_, _, enabled)| *enabled).count());
        let layers = layer_samples(frame, renderers);
        if !layers.is_empty() && (tick + 1) % 6 == 0 {
            trace.push((tick + 1, frame.world, pd::decal_samples(frame.instance, &frame.source.plans, renderers)));
        }
        if first.is_none() && !layers.is_empty() { first = Some(tick + 1); }
        for (layer, n) in layers {
            let p = peak.entry(layer).or_insert(0);
            *p = (*p).max(n);
        }
    }
    Ok((first, peak, handles, exact, trace))
}

/// Duriel's Death timeline in the ordinary Bestiary (`id` is the picker's HD actor, `duriel`).
pub fn duriel_death(root: &Path, id: &str) -> Result<DurielDeath, String> {
    let unit = load_for(root, id, None, None, None, &wgpu::Limits::default())?;
    let timeline = unit.timeline.as_ref().map_err(|(a, b)| format!("{a}: {b}"))?;
    let clip_seconds = f64::from(unit.set.duration("death").map_err(|e| e.to_string())?);
    let neutral_events = timeline.placements(id, "cpu/NU", "neutral").iter().map(Event::of).collect();
    let death = timeline.placements(id, "cpu/DT", "death");
    let death_events = death.iter().map(Event::of).collect();
    let ambient_programs = unit.effects.as_ref().into_iter().flat_map(|fx| fx.names()).map(str::to_string).collect();

    // Uses 276..281: the producer the view runs for the connected liquid billboards.
    let gush_events: Vec<Placement> = death.iter().filter(|e| e.program == DURIEL_GUSH).cloned().collect();
    let prepared = PreparedEffects::timed(root, &unit.set, id, "cpu/DT", &gush_events, &Default::default());
    let bank = prepared.liquid.as_ref().ok_or("the Duriel liquid bank did not load")?;
    let program = &bank.material.program;
    let liquid_renderers_by_layer = if program.unresolved_functions.is_empty() {
        program.layers.iter().map(|l| l.renderers.len()).collect()
    } else {
        Vec::new()
    };
    let liquid_sources_loaded = bank.material.sources.is_ok();
    let world = Mat4::from_translation(-Vec3::from_array(unit.stance)) * Mat4::from_cols_array(&unit.world0);
    let view = Mat4::IDENTITY.to_cols_array();
    let packet_camera = bank.material.sources.as_ref().ok().map(|sources| -> Result<_, String> {
        let material = sources.full_resolution_material(3).map_err(|e| e.to_string())?;
        let bounds = unit.clouds.get("death").ok_or("no Death clip bounds")?;
        let (packet_view, projection, _) = super::super::camera(&bounds.envelope, unit.stance.map(|v| -v), 1., 16. / 9.);
        Ok((material, packet_view, projection))
    }).transpose()?;
    let bones = unit.set.bone_names();
    let mut gush = Vec::new();
    for event in &bank.events {
        let schedule = &event.schedule;
        let target = schedule.connection.as_ref().ok_or("connected use without target")?;
        let index = |name: &str| bones.iter().position(|n| n.eq_ignore_ascii_case(name)).ok_or(format!("unbound {name}"));
        let pair = [index(&schedule.bone)?, index(&target.target)?];
        let mut inst = bank.material.instance()?;
        event.sockets.check_binding(&inst)?;
        let mut frame = liquid::LiquidFrame::default();
        let ticks = schedule.due(clip_seconds).ok_or("gush use not due at the clip end")?;
        let end = schedule.end.ok_or("gush use without a timeout")?;
        let mut out = GushUse {
            event: Event::of(schedule), ticks, peak_rows: 0, ticks_with_rows: 0, rows_at_clip_end: 0,
            rows_after_timeout: 0, emitter_drift: 0., socket_travel: [0.; 2], packets_match_rows: true,
        };
        let mut first_sockets = None;
        let mut birth = None;
        for tick in 0..ticks {
            let at = schedule.time + tick as f64 / 60.;
            let pose = unit.set.pose_matrices("death", at as f32).map_err(|e| e.to_string())?;
            let sockets = pair.map(|j| world.transform_point3(Mat4::from_cols_array(&pose.world[j]).w_axis.truncate()));
            let first = *first_sockets.get_or_insert(sockets);
            for j in 0..2 { out.socket_travel[j] = out.socket_travel[j].max(first[j].distance(sockets[j])); }
            let display = (at + 0.5 / 60.).min(clip_seconds);
            frame.sample(&bank.material, event, &mut inst, display, &world.to_cols_array(), &view)?;
            let emitter = Mat4::from_cols_array(&frame.world).w_axis.truncate();
            let birth = *birth.get_or_insert(emitter);
            out.emitter_drift = out.emitter_drift.max(birth.distance(emitter)).max(birth.distance(first[0]));
            let rows = frame.rows.len();
            if let Some((material, packet_view, projection)) = &packet_camera {
                let mut quads = 0;
                for packet in liquid::packets(&frame.rows, &frame.world, packet_view, projection, material) {
                    let packet = packet?;
                    quads += packet.material[32] as usize;
                    out.packets_match_rows &= packet.vertices.len() == packet.material[32] as usize * 4;
                }
                out.packets_match_rows &= quads == rows;
            }
            out.peak_rows = out.peak_rows.max(rows);
            out.ticks_with_rows += u64::from(rows > 0);
            if at >= end { out.rows_after_timeout = out.rows_after_timeout.max(rows); }
            if tick + 1 == ticks { out.rows_at_clip_end = rows; }
        }
        gush.push(out);
    }

    // Use 282: the view's projected terrain-decal producer.
    let mut decals_out = Vec::new();
    let mut decals = unit.fallen_decals;
    for at in 0..decals.entries.len() {
        let (key, monster_state, first, socket_samples, program, plans, duration, socket_track) = {
            let s = &decals.entries[at].0;
            (s.key.clone(), s.monster_state, s.first, s.sockets.len(), s.program.clone(), s.plans.clone(), s.duration, s.sockets.clone())
        };
        let renderers = pd::decal_renderers(&program, &plans)?;
        let world0 = unit.world0;
        let (first_sample_frame, peak_by_layer, peak_handles, clock_exact, sample_trace) = run_decal(&mut decals, at, (1, 0), duration, &world0, &renderers)?;
        let view = Mat4::IDENTITY.to_cols_array();
        let replay_frame = decals.frames(Some(((2, 0), 0.1)), &world0, &view)?.get(at).map_or(0, |f| f.instance.frame);
        let after_clip = decals.frames(Some(((2, 0), duration + 0.01)), &world0, &view)?.len();
        let no_clock = decals.frames(None, &world0, &view)?.len();
        let dd = std::sync::Arc::new(fallen_decals::Source {
            program, plans, key: key.clone(), first, duration, monster_state: Some(12), sockets: socket_track,
        });
        let mut probe = fallen_decals::FallenDecals { entries: vec![(dd, Default::default())] };
        let (dd_first_sample_frame, dd_peak_by_layer, _, _, _) = run_decal(&mut probe, 0, (1, 0), duration, &world0, &renderers)?;
        decals_out.push(DeathDecal {
            key, monster_state, first, socket_samples, renderers: renderers.iter().map(|r| (r.layer, r.renderer)).collect(),
            first_sample_frame, peak_by_layer, peak_handles, clock_exact, replay_frame, after_clip, no_clock,
            dd_first_sample_frame, dd_peak_by_layer, sample_trace,
        });
    }
    Ok(DurielDeath {
        clip_seconds, neutral_events, death_events, ambient_programs, gush, decals: decals_out,
        liquid_renderers_by_layer, liquid_sources_loaded,
    })
}

/// Installed DT root and the same playback state retained across view submissions.
/// The integration test supplies the view clock and checks the receiver bytes.
#[doc(hidden)]
pub struct DurielProjection {
    pub duration: f64,
    pub view: [f32; 16],
    pub renderers: Vec<pd::DecalRenderer>,
    world: [f32; 16],
    decals: fallen_decals::FallenDecals,
}

#[doc(hidden)]
pub struct DurielFrame {
    pub tick: u64,
    pub world: [f32; 16],
    pub enabled: Vec<(i32, i32)>,
    pub samples: Vec<pd::DecalSample>,
}

impl DurielProjection {
    pub fn load(root: &Path) -> Result<Self, String> {
        let unit = load_for(root, "duriel", None, None, None, &wgpu::Limits::default())?;
        let timeline = unit.timeline.as_ref().map_err(|(a, b)| format!("{a}: {b}"))?;
        let duration = f64::from(unit.set.duration("death").map_err(|e| e.to_string())?);
        let bounds = unit.clouds.get("death").ok_or("missing Death clip")?;
        let (view, _, _) = super::super::camera(&bounds.envelope, unit.stance.map(|v| -v), 1., 16. / 9.);
        let world = (Mat4::from_translation(-Vec3::from_array(unit.stance)) * Mat4::from_cols_array(&unit.world0)).to_cols_array();
        let decals = unit.fallen_decals;
        let [(source, _)] = decals.entries.as_slice() else { return Err("expected one Duriel projection".into()) };
        if fallen_decals::activity(&timeline.reference) != Some(("DT", "death"))
            || !fallen_decals::projected(DURIEL_DEATH) || fallen_decals::projected(DURIEL_GUSH)
            || source.key != DURIEL_DEATH || source.first != 0. || source.duration != duration || source.monster_state != Some(0)
        {
            return Err("unexpected Duriel projection route or clock".into());
        }
        let renderers = pd::decal_renderers(&source.program, &source.plans)?;
        Ok(Self { duration, view, renderers, world, decals })
    }

    pub fn frame(&mut self, clock: Option<((u64, u64), f64)>) -> Result<Option<DurielFrame>, String> {
        let frames = self.decals.frames(clock, &self.world, &self.view)?;
        let frame = match frames.as_slice() {
            [] => return Ok(None),
            [frame] => frame,
            _ => return Err("duplicate Duriel projections".into()),
        };
        let enabled = frame.instance.decals().live().filter_map(|(uid, slot, on)| on.then_some((uid, slot))).collect();
        let samples = pd::decal_samples(frame.instance, &frame.source.plans, &self.renderers);
        Ok(Some(DurielFrame { tick: frame.instance.frame, world: frame.world, enabled, samples }))
    }
}

/// One prepared FastLit record of the Attack 2 program: layer, renderer and its two original shader SHA-256.
#[derive(Clone, Debug, PartialEq)]
pub struct Record {
    pub layer: u64,
    pub renderer: u64,
    pub shaders: Vec<String>,
    /// File name of the original DXBC container the record draws with.
    pub container: String,
}

#[derive(Clone, Debug)]
pub struct MaggotAttack2 {
    pub clip_seconds: f32,
    pub events: Vec<Event>,
    /// Timed placements of the A1 and NU clips.
    pub other_clip_events: usize,
    /// Prepared timed sources, and whether the single one follows the moving `head` socket.
    pub sources: usize,
    pub follows: Option<String>,
    pub records: Vec<Record>,
    /// The program is bound directly from the `.particles` source (no prepared bundle on disk).
    pub direct: bool,
    /// Enabled (drawn) frames of the program at VM ticks 1..=16 after the event, twice from a fresh VM.
    pub visible: Vec<usize>,
    pub replay_visible: Vec<usize>,
    /// Live particles of the spray layer (2) at the same ticks.
    pub spray_alive: Vec<usize>,
    /// The head socket moved between ticks 1 and 16.
    pub head_moved: bool,
    /// The most live particles of layer 4 (the contact layer) over the sample.
    pub contact_layer_alive: usize,
}

/// Maggot Baby Attack 2 in the ordinary Bestiary (`id` is the HD actor, `maggotbaby1`).
pub fn maggot_attack2(root: &Path, id: &str) -> Result<MaggotAttack2, String> {
    let unit = load_for(root, id, None, None, None, &wgpu::Limits::default())?;
    let timeline = unit.timeline.as_ref().map_err(|(a, b)| format!("{a}: {b}"))?;
    let placements = timeline.placements(id, "cpu/A2", "attack2");
    let events = placements.iter().map(Event::of).collect();
    let other_clip_events = [("A1", "attack1"), ("NU", "neutral")].iter()
        .map(|(mode, clip)| timeline.placements(id, mode, clip).len()).sum();
    let clip_seconds = unit.set.duration("attack2").map_err(|e| e.to_string())?;
    let prepared = PreparedEffects::timed(root, &unit.set, id, "cpu/A2", &placements, &Default::default());
    let mut out = MaggotAttack2 {
        clip_seconds, events, other_clip_events, sources: prepared.sources.len(), follows: None, records: Vec::new(), direct: false,
        visible: Vec::new(), replay_visible: Vec::new(), spray_alive: Vec::new(), head_moved: false, contact_layer_alive: 0,
    };
    let (Some(effect), Some(event)) = (prepared.sources.first(), placements.first()) else { return Ok(out) };
    let mount = effect.mount.as_ref().ok_or("Attack 2 source without a mount")?;
    if let Socket::Following(index) = &mount.socket {
        out.follows = unit.set.bone_names().get(*index).map(|name| name.to_string());
    }
    let native = &effect.source;
    out.direct = native.direct_pvm;
    out.records = native.configs.iter().zip(&native.effect.records).map(|(config, record)| Record {
        layer: config.layer as u64, renderer: config.renderer,
        shaders: vec![record.vs.2.clone(), record.ps.2.clone()],
        container: record.container.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default(),
    }).collect();
    let sample = |out: &mut MaggotAttack2| -> Result<Vec<usize>, String> {
        let identity = Mat4::IDENTITY.to_cols_array();
        let mut vm = effect.instance(None)?;
        let mut previous = None;
        let mut first_head = None;
        let mut visible = Vec::new();
        out.spray_alive.clear();
        for tick in 1..=16u64 {
            let seconds = (event.time + (tick - 1) as f64 / 60.) as f32;
            let pose = unit.set.pose_matrices("attack2", seconds).map_err(|e| e.to_string())?;
            let head = mount.in_actor_space(&pose);
            let initial = *first_head.get_or_insert(head);
            if tick == 16 { out.head_moved = head != initial; }
            advance_mounted(&mut vm, head, &identity, &identity, tick, &mut previous)?;
            let frames = effect.source.frames(&vm).map_err(|e| e.to_string())?;
            visible.push(frames.iter().filter(|frame| enabled(frame)).count());
            out.spray_alive.push(vm.alive(2));
            out.contact_layer_alive = out.contact_layer_alive.max(vm.alive(4));
        }
        Ok(visible)
    };
    let visible = sample(&mut out)?;
    let replay_visible = sample(&mut out)?;
    out.visible = visible;
    out.replay_visible = replay_visible;
    Ok(out)
}

/// A traced end independent of the two live playback cycles.
#[derive(Clone, Debug)]
pub struct Contact {
    pub end: d2r_game::missile_collision::EndKind,
    pub tick: u32,
    pub impact: [f32; 3],
    pub spawns: Vec<(String, [f32; 3])>,
    /// Per preview seed, (offset from the terminating cell, RandStart) for empty disc requests.
    pub empty: [Vec<([i64; 2], u32)>; 2],
}

/// One reused missile cast (VampireFireball 169, VampireMissile 333, MonColdArrow 341) prepared
/// as the view prepares it, then played at 60 Hz with a receiver for its first cast and replay.
#[derive(Clone, Debug, Default)]
pub struct ReuseRun {
    pub slot: u8,
    pub name: String,
    pub duration: f32,
    pub launch_s: f32,
    /// (missile, entity, TrackReleasePoint transition) of the flight.
    pub flight: (String, String, Option<f32>),
    /// The flight start relative to the unit root at its launch (world), the first cast.
    pub flight_start: Option<[f32; 3]>,
    /// (bone, time, wrist track) of the cast flash.
    pub flash: Option<(String, f32, bool)>,
    pub children: Vec<String>,
    pub withheld: Vec<String>,
    /// (model, its TrackReleasePoint) of the flight's missile model.
    pub model: Option<(String, Option<f32>)>,
    pub omissions: Vec<String>,
    pub launches: Vec<f64>,
    pub contacts: Vec<u64>,
    pub ends: Vec<Contact>,
    pub model_frames: usize,
    pub receiver_hits: usize,
    pub start_sounds: usize,
    /// Peak enabled records [flash, overlay, flight, children].
    pub peaks: [usize; 4],
    /// Contact children spawned by missile name.
    pub spawned: BTreeMap<String, usize>,
    /// Frames with an admitted cast light and the most points of one frame.
    pub light_frames: usize,
    pub peak_lights: usize,
    /// Ticks the wrist VM ran in the first cast (one per 60 Hz frame).
    pub wrist_ticks: u64,
}

/// The caster rig of a reused cast row.
fn rig(monster: &str) -> &str {
    if monster.starts_with("vampire") { "vampire1" } else if monster.starts_with("cr_archer") { "cr_archer1" } else { monster }
}

pub fn reuse_run(root: &Path, monster: &str, id: u16) -> Result<ReuseRun, String> {
    use super::super::skills::reuse::{ReuseCast, fx::ReuseResources};
    let actor = load_for(root, rig(monster), Some(monster), None, None, &wgpu::Limits::default())?;
    let read = |path: &str| d2r_assets::gamefiles::require().read(path).map_err(|e| format!("{path}: {e}"));
    let cast = ReuseCast::load(&read, monster, id, &actor.entity_path, &actor.set)?;
    let res = ReuseResources::load(root, &cast)?;
    super::super::skills::reuse::fx::cpu_run(&cast, &res, &actor.set, &actor.world0)
}

/// VampireFirewall 170 on the wall route.
#[derive(Clone, Debug, Default)]
pub struct WallRun {
    pub label: String,
    pub clip: String,
    pub release_s: f32,
    pub programs: Vec<String>,
    pub flame_life_s: f32,
    pub pulse_peak: usize,
    /// (label, program, delay s, anchor) of every unit of one cast at a receiver 6 cells ahead.
    pub units: Vec<(String, String, f32, [f32; 3])>,
    pub policies: Vec<String>,
}

pub fn vampire_firewall(root: &Path, monster: &str) -> Result<WallRun, String> {
    use super::super::skills::diablo::{DiabloCast, DiabloResources};
    let actor = load_for(root, rig(monster), Some(monster), None, None, &wgpu::Limits::default())?;
    let read = |path: &str| d2r_assets::gamefiles::require().read(path).map_err(|e| format!("{path}: {e}"));
    let cast = DiabloCast::load(&read, monster, 170, &actor.entity_path, &actor.set)?;
    let resources = DiabloResources::load(root, &cast, &actor.set)?;
    cast.cpu_units(&actor.set, &actor.world0, &resources)
}

/// Installed socket paths whose generic timed package contains no geometry.
/// Runs the view's VM and packet writers, without constructing a GPU device.
#[derive(Debug)]
pub struct SocketRecords {
    pub event: Event,
    pub before: String,
    /// Per tick, admitted point records, liquid quads and packed terrain records.
    pub counts: Vec<[usize; 3]>,
    pub peaks: Vec<usize>,
}

pub fn socket_records(root: &Path, id: &str, mode: &str, clip: &str) -> Result<SocketRecords, String> {
    use super::socket_records::{CATAPULT, MOUTH, SCARAB};
    use d2r_particles::pvm::EffectInstance;
    use d2r_render::map_particles::liquid_billboard::{LightAbi, LiquidSources};

    let key = match (id, mode, clip) {
        ("baalcrab", "DT", "death") => MOUTH,
        ("catapult1", "A1", "attack1") => CATAPULT,
        ("scarab1", "DT", "death") => SCARAB,
        ("vilemother1", "S1", "skill1") => fallen_decals::VILE_BLOOD,
        _ => return Err(format!("unknown socket control {id} {mode} {clip}")),
    };
    let mut unit = load_for(root, id, None, None, None, &wgpu::Limits::default())?;
    let timeline = unit.timeline.as_ref().map_err(|(a, b)| format!("{a}: {b}"))?;
    let events = timeline.placements(id, mode, clip);
    let mut selected = events.iter().filter(|e| e.program == key);
    let event = selected.next().ok_or("missing socket placement")?;
    assert!(selected.next().is_none());
    assert!(timeline.placements(id, "NU", "neutral").iter().all(|e| e.program != key));
    let duration = f64::from(unit.set.duration(clip).map_err(|e| e.to_string())?);
    let ticks = ((duration - event.time) * 60.).ceil() as usize;
    let legacy = root.join(".local/extracted");
    let generic = super::Package { program: key, context: None, context_override: false, authored: true, timed: true };
    let before = generic.bind_direct(&legacy).err().ok_or("generic geometry now present, review routing")?;
    let bounds = unit.clouds.get(clip).ok_or("missing socket clip bounds")?;
    let (view, projection, _) = super::super::camera(&bounds.envelope, unit.stance.map(|v| -v), 1., 16. / 9.);
    let world = (Mat4::from_translation(-Vec3::from_array(unit.stance)) * Mat4::from_cols_array(&unit.world0)).to_cols_array();
    let mut result = SocketRecords { event: Event::of(event), before, counts: Vec::new(), peaks: Vec::new() };
    let times = || (0..ticks).map(|i| (event.time + i as f64 / 60., (event.time + (i as f64 + 0.5) / 60.).min(duration)));
    let before_time = event.time - 1. / 60.;
    let mut peak = |inst: &EffectInstance| {
        result.peaks.resize(inst.layer_count(), 0);
        for (i, n) in result.peaks.iter_mut().enumerate() { *n = (*n).max(inst.alive(i)); }
    };
    if key == fallen_decals::VILE_BLOOD {
        assert_eq!(fallen_decals::activity(&timeline.reference), Some((mode, clip)));
        assert!(fallen_decals::projected(key));
        let decals = &mut unit.fallen_decals;
        assert_eq!(decals.entries.len(), 1);
        let source = decals.entries[0].0.clone();
        assert_eq!(source.key, key);
        let renderers = pd::decal_renderers(&source.program, &source.plans)?;
        assert_eq!(renderers.iter().map(|r| (r.layer, r.renderer)).collect::<Vec<_>>(), [(2, 0)]);
        let mut packed = d2r_render::terrain_decals::FrameDecals::default();
        for serial in 1..=2 {
            let at = |seconds| Some(((serial, 0), seconds));
            assert!(decals.frames(at(before_time), &world, &view)?.is_empty());
            let mut counts = Vec::new();
            for (_, seconds) in times() {
                let frames = decals.frames(at(seconds), &world, &view)?;
                assert_eq!(frames.len(), 1);
                let frame = &frames[0];
                peak(frame.instance);
                let samples = pd::decal_samples(frame.instance, &source.plans, &renderers);
                packed.begin();
                packed.add(key, &renderers, &samples, &frame.world, &view);
                assert_eq!(packed.withheld, 0);
                assert_eq!(packed.records().len(), samples.len());
                counts.push([0, 0, packed.records().len()]);
            }
            assert!(decals.frames(None, &world, &view)?.is_empty());
            if serial == 1 { result.counts = counts; } else { assert_eq!(counts, result.counts); }
        }
        return Ok(result);
    }
    let prepared = PreparedEffects::timed(root, &unit.set, id, mode, std::slice::from_ref(event), &Default::default());
    assert!(prepared.catalogue.effects.is_empty() && prepared.sources.is_empty());
    if key == MOUTH {
        // The general renderer still refuses this request. Only the exact
        // installed program and its two screen layers opt into the new path.
        assert!(!prepared.is_empty());
        assert!(super::socket_records::Source::load(&legacy, &unit.set, id, "DD", event).is_err());
        let mut shifted = event.clone();
        shifted.offset[1] = 1.;
        assert!(super::socket_records::Source::load(&legacy, &unit.set, id, mode, &shifted).is_err());
        let mut assets = d2r_assets::source::ExtractedFolder::new(&legacy).map_err(|e| e.to_string())?;
        for layer in [3, 5] {
            let reason = LiquidSources::load_renderer(&mut assets, key, layer, 0, LightAbi::OneCell)
                .err().ok_or("review newly supported mouth spray")?;
            assert!(reason.to_string().contains("billboarding mode 0"), "{reason}");
        }
        assert!(LiquidSources::load_screen_color(&mut assets, key, 7).is_err());
        assert!(LiquidSources::load_screen_color(&mut assets, SCARAB, 3).is_err());
    }
    assert_eq!(prepared.names().collect::<Vec<_>>(), [key]);
    let source = prepared.socket_source.as_ref().ok_or("no socket producer")?;
    let mouth = source.mouth_materials();
    if let Some(pair) = mouth {
        assert_eq!(key, MOUTH);
        assert_eq!(pair.map(|m| m.at), [(3, 0), (5, 0)]);
        assert_ne!(pair[0].textures[1].0, pair[1].textures[1].0);
        assert_ne!(pair[0].textures[2].0, pair[1].textures[2].0);
        for m in pair {
            assert_eq!(m.registers, [10, 11, 12, 13, 14]);
            assert_eq!(m.mode, 0);
            assert!(m.ribbon.is_none());
            assert_eq!(m.shaders[0].dxbc_sha256, "67be05ce5bee6d7034f9486cc835e5e97cbf99692af9f050332fad987b265f7c");
            assert_eq!(m.shaders[1].dxbc_sha256, "a5dcf8568fa9c832b7a6cf9a0705306d8afcfc8ed04790c0cb2e627e21294046");
        }
    }
    let mut mouth_ticks = Vec::new();
    let material = source.material().map(|s| s.full_resolution_material(3).map_err(|e| e.to_string())).transpose()?;
    for replay in 0..2 {
        let mut playback = source.playback()?;
        let mut points = Vec::new();
        let initial = unit.set.pose_matrices(clip, 0.).map_err(|e| e.to_string())?;
        playback.sample(source, before_time, &initial, &world, &view, &mut points)?;
        assert!(points.is_empty() && playback.row_count() == 0 && playback.instance.frame == 0);
        let mut counts = Vec::new();
        for (time, seconds) in times() {
            points.clear();
            let pose = unit.set.pose_matrices(clip, time as f32).map_err(|e| e.to_string())?;
            playback.sample(source, seconds, &pose, &world, &view, &mut points)?;
            peak(&playback.instance);
            let mut quads = 0;
            if let Some(material) = &material {
                for packet in liquid::packets(&playback.frame.rows, &playback.frame.world, &view, &projection, material) {
                    let packet = packet?;
                    assert_eq!(packet.vertices.len(), packet.material[32] as usize * 4);
                    quads += packet.material[32] as usize;
                }
            }
            if let Some(pair) = mouth {
                let mut layer_counts = [0; 2];
                for (i, m) in pair.iter().enumerate() {
                    let material = m.full_resolution_material(3).map_err(|e| e.to_string())?;
                    let rows = &playback.mouth[i];
                    for packet in liquid::mouth_packets(rows, &playback.frame.world, &view, &projection, &material) {
                        let packet = packet?;
                        assert_eq!(packet.material[30], 0);
                        assert_ne!(packet.material[51], 0);
                        assert_eq!(packet.vertices.len(), packet.material[32] as usize * 4);
                        assert!(packet.vertices.iter().all(|v| v.position.iter().chain(&v.normal).chain(&v.tangent).all(|x| x.is_finite())));
                        layer_counts[i] += packet.material[32] as usize;
                    }
                    assert_eq!(layer_counts[i], rows.len());
                    quads += layer_counts[i];
                }
                if replay == 0 { mouth_ticks.push(layer_counts); } else { assert_eq!(mouth_ticks[counts.len()], layer_counts); }
            }
            assert_eq!(quads, playback.row_count());
            counts.push([points.len(), quads, 0]);
        }
        if replay == 0 { result.counts = counts; } else { assert_eq!(counts, result.counts); }
    }
    if key == MOUTH {
        for (i, layer) in [3, 5].into_iter().enumerate() {
            let first = mouth_ticks.iter().position(|row| row[i] > 0).map(|tick| tick + 1);
            let peak = mouth_ticks.iter().map(|row| row[i]).max().unwrap_or(0);
            println!("MOUTH layer={layer} first={first:?} peak_quads={peak}");
            assert!(peak > 0, "no enabled liquid rows on layer {layer}");
        }
    }
    Ok(result)
}
