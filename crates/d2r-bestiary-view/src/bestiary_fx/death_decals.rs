//! Original decal-only SpawnVFX declarations with a dedicated DT receiver.
//! Keep these out of the generic timed pack, which requires geometry.
use super::{ActorSet, Arc, EffectProgram, M4, MODE_DT, Source, capture};
use d2r_render::map_particles::castapi::{
    diabclip::ClipFx,
    spawn_offset::{Orient, spawn_matrix},
};

#[derive(Clone, Copy)]
enum Mount {
    Unit,
    Socket { orientation: &'static str, offset: [f32; 3] },
}

pub(crate) struct Death {
    pub actor: &'static str,
    timeline: &'static str,
    pub key: &'static str,
    bone: &'static str,
    mount: Mount,
    monster_state: Option<i32>,
}

macro_rules! decal {
    ($actor:literal, $program:literal, $bone:literal, $mount:expr, $state:expr) => {
        Death {
            actor: $actor,
            timeline: concat!("data/hd/character/enemy/", $actor, "/animation/combined.timelines"),
            key: concat!("data/hd/vfx/particles/character/enemy/", $actor, "/", $program, ".particles"),
            bone: $bone, mount: $mount, monster_state: $state,
        }
    };
}

const ROOT_ORIENTED: Mount = Mount::Socket { orientation: "root", offset: [0.; 3] };
const DEATHS: &[Death] = &[
    decal!("act5pow", "death/vfx_act5_barb_death", "chest", Mount::Socket { orientation: "root", offset: [0.75, 0., 1.] }, None),
    decal!("arach1", "vfx_arach1_death_slime_pool", "", Mount::Unit, Some(MODE_DT)),
    decal!("baboon1", "death/vfx_baboon_death_blood_pool", "neck_01_bind_jnt", ROOT_ORIENTED, Some(MODE_DT)),
    decal!("boneprison1", "boneprison_death_decal", "root", Mount::Unit, None),
    decal!("clawviper1", "death/vfx_clawviper_bloodpool", "root", ROOT_ORIENTED, Some(MODE_DT)),
    decal!("quillrat1", "death/vfx_quillrat_death", "head_attach", Mount::Unit, None),
    decal!("scarab1", "death/vfx_scarab_bloodpool", "tail", Mount::Unit, Some(MODE_DT)),
    decal!("suicideminion1", "death/vfx_suicideminion_death", "root", Mount::Socket { orientation: "", offset: [0.; 3] }, Some(MODE_DT)),
    decal!("vilechild1", "death/vfx_vilechild_death_bloodpool", "root", ROOT_ORIENTED, Some(MODE_DT)),
];

pub(crate) fn for_timeline(reference: &str) -> Option<&'static Death> {
    DEATHS.iter().find(|d| d.timeline.eq_ignore_ascii_case(reference))
}

pub(crate) fn for_program(key: &str) -> Option<&'static Death> {
    DEATHS.iter().find(|d| d.key.eq_ignore_ascii_case(key))
}

impl Death {
    pub(crate) fn accepts(&self, e: &ClipFx) -> bool {
        let (orientation, offset, allowed) = match self.mount {
            Mount::Unit => ("", [0.; 3], e.unported == ["attachToEntity false"]),
            Mount::Socket { orientation, offset } => (orientation, offset,
                if orientation.is_empty() { e.unported.is_empty() } else { e.unported == ["orientationBoneName"] }),
        };
        allowed && e.kind == "SpawnVFX" && e.clip == "death" && e.program.eq_ignore_ascii_case(self.key)
            && e.bone.eq_ignore_ascii_case(self.bone) && e.orientation_bone.eq_ignore_ascii_case(orientation)
            && e.time.is_finite() && e.time >= 0. && e.duration == 0. && !e.hard_kill
            && e.translation_offset == offset && e.rotation_offset == [0.; 3]
    }

    fn sockets(&self, actor: &ActorSet, event: &ClipFx, duration: f64) -> Result<Vec<M4>, String> {
        let identity = glam::Mat4::IDENTITY.to_cols_array();
        let Mount::Socket { .. } = self.mount else {
            // No orientation or offset on these declarations. Even a named
            // bone does not move a detached emitter away from the unit origin.
            return Ok(vec![identity]);
        };
        let index = |name: &str| actor.bone_index(name).ok_or_else(|| format!("unbound decal socket {name}"));
        let first = f64::from(event.time);
        let bone = index(&event.bone)?;
        let orientation = event.orientation_bone.as_str();
        let orientation = if orientation.is_empty() || orientation == self.bone {
            None
        } else {
            Some(index(orientation)?)
        };
        // As in monfx::event_local, fix the relative rotation and
        // translation at birth, then follow the animated attachment socket.
        let mut local = identity;
        let ticks = ((duration - first) * 60.).floor() as usize + 1;
        let mut track = Vec::with_capacity(ticks);
        for tick in 0..ticks {
            let time = ((first + tick as f64 / 60.) as f32).min((duration as f32).next_down());
            let pose = actor.pose_matrices("death", time).map_err(|e| e.to_string())?;
            let socket = pose.world.get(bone).ok_or("missing posed decal socket")?;
            if tick == 0 {
                let orient = match orientation {
                    Some(i) => Some(Orient { attach: Some(socket), orient: pose.world.get(i).ok_or("missing decal orientation")? }),
                    None => None,
                };
                local = spawn_matrix(&identity, orient, event.translation_offset, event.rotation_offset);
            }
            track.push(d2r_animation::multiply(&local, socket));
        }
        Ok(track)
    }

    pub(super) fn bind(&self, actor: &ActorSet, event: &ClipFx, bytes: &[u8]) -> Result<Source, String> {
        let duration = f64::from(actor.duration("death").map_err(|e| e.to_string())?);
        let first = f64::from(event.time);
        if !self.accepts(event) || first >= duration {
            return Err("unsupported Death decal occurrence".into());
        }
        let sockets = self.sockets(actor, event, duration)?;
        let program = Arc::new(EffectProgram::bind(bytes).map_err(|e| e.to_string())?);
        let plans = capture::plan(&program).map_err(|e| e.to_string())?;
        let renderers = d2r_render::map_particle_decals::decal_renderers(&program, &plans)?;
        if renderers.is_empty() || renderers.len() != program.layers.iter().map(|l| l.renderers.len()).sum::<usize>() {
            return Err("expected a decal-only Death program".into());
        }
        Ok(Source { program, plans, key: self.key.to_owned(), first, duration,
            monster_state: self.monster_state, sockets })
    }
}
