//! Read-only CPU observations for the client's installed Knight integration tests.
//! Use the preview's own cast loader, seeded selection, particle clocks and draw stream.
use super::super::{CurseState, DECREPIFY, KNIGHT_STATES, MON_CURSE};
use super::*;
use crate::bestiary_view::skills::skull::PreviewTarget;
use crate::bestiary_view::{Loaded, load_preview_actor, preview_head_socket};
use d2r_render::map_particles::native_particles::NativeEffect;

/// Exercise the same cast and area selection as the preview without loading a rig.
pub fn curse_missile(read: Read<'_>, missile: &str, source: &str) -> Result<(String, [f32; 3]), String> {
    let map = super::super::json_of(read, super::super::MISSILES_JSON)?;
    let effect = super::super::missile_effect(read, &map, missile, source)?;
    Ok((effect.program, effect.offset))
}

#[derive(Debug, PartialEq)]
pub struct Binding {
    pub slot: u8,
    pub skill: u16,
    pub outcome: u16,
    pub clip: String,
    pub action: f64,
    pub ticks: u32,
    pub area: i32,
    pub waves: Vec<u32>,
    pub state: String,
    pub state_hard: bool,
    pub application: String,
    pub application_hard: bool,
}

fn outcome(cast: &CurseCast) -> u16 {
    match cast.state_modifier {
        CurseState::Knight { skill } => skill,
        _ => cast.id,
    }
}

impl Binding {
    fn read(cast: &CurseCast) -> Result<Self, String> {
        let hit = cast.application.as_ref().ok_or("missing Knight application")?;
        Ok(Self {
            slot: cast.slot,
            skill: cast.id,
            outcome: outcome(cast),
            clip: cast.clip.clone(),
            action: cast.action_s,
            ticks: cast.state_frames,
            area: cast.client.area.id,
            waves: cast.client.wave_ticks().collect(),
            state: cast.overlay.program.clone(),
            state_hard: cast.overlay.hard_kill,
            application: hit.program.clone(),
            application_hard: hit.hard_kill,
        })
    }
}

/// All four monstats aliases share the original doomknight3 rig and particle resources.
pub struct Fixture {
    caster: Loaded,
    fixed: (CurseCast, CurseResources),
    group: CurseGroup,
    skeleton: Loaded,
    head: usize,
    idle: String,
    period: f64,
    reference: Vec3,
}

fn read(path: &str) -> Result<Vec<u8>, String> {
    d2r_assets::gamefiles::require().read(path).map_err(|e| format!("{path}: {e}"))
}

impl Fixture {
    pub fn load(root: &Path) -> Result<Self, String> {
        d2r_assets::gamefiles::require();
        let limits = wgpu::Limits::default();
        let caster = load_preview_actor(root, "doomknight3", None, None, &limits)?;
        let fixed = CurseCast::load(&read, "doomknight3", DECREPIFY, &caster.entity_path, &caster.set)?;
        let resources = CurseResources::load(root, &fixed, &caster.set)?;
        let group = CurseGroup::load_knight(root, &read, "doomknight3", &caster.entity_path, &caster.set)?;
        let skeleton = load_preview_actor(root, "skeleton1", Some(("RH".into(), "scm".into())), None, &limits)?;
        if skeleton.weapon.is_none() || skeleton.shield.is_some() {
            return Err("expected the original scimitar Skeleton without a shield".into());
        }
        let idle = skeleton.clip_aliases.get("neutral").cloned().unwrap_or_else(|| "neutral".into());
        let head = preview_head_socket(&skeleton.set.bone_names()).ok_or("missing Skeleton head")?;
        let period = f64::from(skeleton.set.duration(&idle).map_err(|e| e.to_string())?);
        let pose = skeleton.set.pose_matrices(&idle, 0.).map_err(|e| e.to_string())?;
        let reference = Vec3::from_slice(&pose.world[head][12..15]);
        Ok(Self { caster, fixed: (fixed, resources), group, skeleton, head, idle, period, reference })
    }

    pub fn bindings(&self, monster: &str) -> Result<Vec<Binding>, String> {
        if monster == "doomknight3" {
            return std::iter::once(&self.fixed)
                .chain(&self.group.variants)
                .map(|(cast, _)| Binding::read(cast))
                .collect();
        }
        let entity = &self.caster.entity_path;
        let actor = &self.caster.set;
        let fixed = CurseCast::load(&read, monster, DECREPIFY, entity, actor)?;
        let mut rows = vec![Binding::read(&fixed)?];
        for skill in KNIGHT_STATES {
            let cast = CurseCast::load_variant(&read, monster, MON_CURSE, skill, entity, actor)?;
            rows.push(Binding::read(&cast)?);
        }
        Ok(rows)
    }

    pub fn start(&self, slot: u8, serial: u64) -> Result<Run<'_>, String> {
        let sources = match slot {
            4 => self.fixed.1.sources(),
            6 => self.group.sources(),
            _ => return Err(format!("invalid Knight curse slot {slot}")),
        };
        Ok(Run { fixture: self, slot, playback: Playback::new(sources, serial)? })
    }
}

#[derive(Clone, Copy, Debug)]
pub enum Receiver {
    Present,
    Dead,
    /// No receiver placement. The view falls back to a ground aim.
    Removed,
    /// Keep a living, posed receiver and vary only the admission flag.
    Invalid,
    Untargetable,
}

pub struct Run<'a> {
    fixture: &'a Fixture,
    slot: u8,
    playback: Playback,
}

pub struct Effect<'a> {
    pub role: &'static str,
    pub id: u64,
    pub cycle: u64,
    pub born: f64,
    pub ends: f64,
    pub anchor: [f32; 3],
    pub offset: [f32; 3],
    pub inst: &'a EffectInstance,
    pub original: &'a NativeEffect,
}

pub struct Frame<'a> {
    pub outcome: u16,
    pub anchor: [f32; 3],
    pub effects: Vec<Effect<'a>>,
    pub draws: Vec<ParticleDraw>,
    pub instances: &'a BTreeMap<u64, ParticleInstance>,
}

impl Run<'_> {
    pub fn advance(&mut self, elapsed: f64, shift: Vec3, yaw: f32, receiver: Receiver) -> Result<Frame<'_>, String> {
        let f = self.fixture;
        let position_hd = (Vec3::Z * 14. + shift).to_array();
        let target = if matches!(receiver, Receiver::Removed) {
            let ground = PreviewTarget::ground(position_hd);
            CurseTarget {
                position_hd: ground.position_hd,
                head_shift_hd: [0.; 3],
                yaw: 0.,
                hostile: ground.hostile,
                can_be_attacked: ground.attackable,
                alive: ground.alive,
                valid_target: false,
                targetable: false,
            }
        } else {
            let time = elapsed.rem_euclid(f.period) as f32;
            let pose = f.skeleton.set.pose_matrices(&f.idle, time).map_err(|e| e.to_string())?;
            let head = Vec3::from_slice(&pose.world[f.head][12..15]);
            CurseTarget {
                position_hd,
                head_shift_hd: (Quat::from_rotation_y(yaw) * (head - f.reference)).to_array(),
                yaw,
                hostile: true,
                can_be_attacked: true,
                alive: !matches!(receiver, Receiver::Dead),
                valid_target: !matches!(receiver, Receiver::Invalid),
                targetable: !matches!(receiver, Receiver::Untargetable),
            }
        };
        let world = Mat4::from_translation(shift).to_cols_array();
        let view = Mat4::look_at_rh(Vec3::new(9., 14., -24.) + shift, Vec3::Z * 7. + shift, Vec3::Y).to_cols_array();
        let projection = Mat4::perspective_rh(1., 16. / 9., 0.1, 120.).to_cols_array();
        let clock = (elapsed, 8.25);
        let fixed = self.slot == 4;
        let variant = |i: usize| {
            let (cast, res) = if fixed { &f.fixed } else { &f.group.variants[i] };
            (cast, res)
        };
        let p = &mut self.playback;
        let draws = if fixed {
            p.advance(&f.fixed.0, &f.fixed.1, &world, &[], target, clock, &view, &projection)?
        } else {
            let cycle = f.group.cycle(p.serial, elapsed)?;
            p.advance_cycle(variant, cycle, &world, &[], target, clock, &view, &projection)?
        };
        let effects = p
            .effects
            .iter()
            .map(|e| {
                let (cast, res) = variant(e.variant);
                let (program, original, role) = e.source(cast, res);
                Effect {
                    role,
                    id: e.serial,
                    cycle: e.cycle,
                    born: e.live.born,
                    ends: e.ends,
                    anchor: e.at,
                    offset: original.offset,
                    inst: &e.live.inst,
                    original: &program.effect,
                }
            })
            .collect();
        Ok(Frame {
            outcome: outcome(variant(p.variant).0),
            anchor: target.state_anchor(),
            effects,
            draws,
            instances: &p.stream.instances,
        })
    }
}
