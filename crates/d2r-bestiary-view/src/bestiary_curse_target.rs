//! Installed scimitar Skeleton receiver for stationary cast previews.

use std::{collections::BTreeMap, path::Path};
use d2r_game::skills::Tsv;
use d2r_render::map_actor::{
    ActorGpu, ActorSet, MODEL_FORWARD, TerrainWindows, actor_source_bank, actor_world,
    donor, donor_inputs, facing_yaw, upload_textures,
};
use d2r_render::map_standard::{StandardPipeline, StandardWindow, standard_directional_set_guards};
use d2r_render::map_terrain::BankRing;
use d2r_render::standard_rock_component::AuthoredFrame;

use crate::bestiary_shadow::{CasterInputs, KeyCaster};
use super::{Loaded, cinematic::{CinematicScene, Receiver as LightReceiver}, light::PointGrid, load_preview_actor, preview_head_socket,
    radial_bounds, sample_mount, transform_point, translate};

/// Seven classic subtiles inside the stationary skill showcases.
const DISTANCE_HD: f32 = 14.;

const SOURCE: (&str, &str, &str) = ("skeleton1", "RH", "scm");

pub(super) struct Receiver {
    model: Loaded,
    head: usize,
    neutral_head: [f32; 3],
    local_feet: [f32; 3],
    sole: Vec<[f32; 3]>,
    idle: String,
    idle_duration: f64,
    hit: String,
    pub(super) hit_duration: f64,
    size: u8,
    size_y: u8,
    height: u8,
    bounds: Vec<[f32; 3]>,
    gpu: Option<Bound>,
}

/// The last accepted contact belongs to the preview activity. Ignored contacts have no pending state.
#[derive(Clone, Copy, Default, Debug, PartialEq)]
pub(super) struct HitReaction {
    started: Option<f64>,
}

impl HitReaction {
    pub(super) fn contact(&mut self, at: f64, duration: f64) {
        if self.started.is_none_or(|start| at >= start + duration) {
            self.started = Some(at);
        }
    }

    pub(super) fn age(self, now: f64, duration: f64) -> Option<f32> {
        self.started.filter(|&start| now >= start && now < start + duration)
            .map(|start| (now - start) as f32)
    }
}

#[cfg(test)]
#[test]
fn receiver_reaction_finishes_before_accepting_mixed_contacts() {
    let duration = 0.375;
    let mut reaction = HitReaction::default();
    assert_eq!(reaction.age(0., duration), None);
    reaction.contact(1., duration);
    for at in [1., 1.04, 1.08, 1.16, 1.36] {
        reaction.contact(at, duration);
        assert_eq!(reaction.age(at, duration), Some((at - 1.) as f32));
    }
    // A frame arriving after recovery must not replay any ignored contact.
    assert_eq!(reaction.age(1.375, duration), None);
    assert_eq!(reaction.age(2., duration), None);
    reaction.contact(2., duration);
    assert_eq!(reaction.age(2., duration), Some(0.));
    reaction.contact(2.375, duration);
    assert_eq!(reaction.age(2.375, duration), Some(0.));
}

struct Bound {
    tinted: bool,
    actor: ActorGpu,
    light: PointGrid,
    donor: String,
    views: Vec<(String, wgpu::TextureView)>,
    sample: (bool, u32),
    offset: u32,
    caster: Option<Result<KeyCaster, String>>,
    shadow: Option<TargetShadow>,
}

struct TargetShadow {
    skin: Vec<[f32; 16]>,
    bank: Vec<u8>,
    item: [f32; 16],
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Placement {
    pub position: [f32; 3],
    pub world: [f32; 16],
    pub size: u8,
    pub size_y: u8,
    pub height: u8,
}

impl Placement {
    fn shifted(mut self, delta: [f32; 3]) -> Self {
        for (i, d) in delta.into_iter().enumerate() {
            self.position[i] += d;
            self.world[12 + i] += d;
        }
        self
    }

    pub(super) fn on_floor(self, feet: &[[f32; 3]], mut height: impl FnMut([f32; 2]) -> Option<f32>, max_gap: Option<f32>) -> Option<Self> {
        let [x, y, z] = self.position;
        let mut low = f32::INFINITY;
        let mut high = f32::NEG_INFINITY;
        for &[dx, dy, dz] in feet {
            let contact = height([x + dx, z + dz])? - dy;
            low = low.min(contact);
            high = high.max(contact);
        }
        (high.is_finite() && max_gap.is_none_or(|gap| high - low <= gap))
            .then(|| self.shifted([0., high - y, 0.]))
    }

    pub(super) fn heading_yaw(self) -> f32 { self.world[8].atan2(self.world[10]) }
}

#[cfg(test)]
#[test]
fn target_stands_on_its_soles_across_a_step_and_keeps_the_hit_anchor() {
    let pose = Placement { position: [4., 9., 2.], world: d2r_animation::identity(), size: 2, size_y: 2, height: 3 };
    let feet = [[-0.5, 0., 0.], [0.5, 0.125, 0.]];
    let floor = |[x, _]: [f32; 2]| Some(if x < 4. { 2. } else { 2.125 });
    let grounded = pose.on_floor(&feet, floor, Some(0.25)).unwrap();
    assert_eq!(grounded.position, [4., 2., 2.]);
    assert_eq!(grounded.world[13] - pose.world[13], grounded.position[1] - pose.position[1]);
    assert!(pose.on_floor(&feet, |[x, _]| (x < 4.).then_some(2.), None).is_none());
}

impl Receiver {
    pub(super) fn load(repo: &Path, limits: &wgpu::Limits) -> Result<Self, String> {
        let (id, hand, weapon) = SOURCE;
        let folder = repo.join(".local/extracted");
        let read = |name: &str| d2r_assets::gamefiles::read_under(&folder, name).map_err(|err| format!("{name}: {err}"));
        let monsters = Tsv::parse(&read("data/global/excel/monstats.txt")?);
        let monster = monsters.rows.iter().find(|row| monsters.get(row, "Id") == id)
            .ok_or_else(|| format!("missing installed {id} monstats row"))?;
        let extended = Tsv::parse(&read("data/global/excel/monstats2.txt")?);
        let source = extended.rows.iter().find(|row| extended.get(row, "Id") == monsters.get(monster, "MonStatsEx"))
            .ok_or("missing installed Skeleton component row")?;
        let has_part = |column, wanted| extended.get(source, column).trim_matches('"')
            .split(',').any(|part| part.trim() == wanted);
        let empty_shield = extended.get(source, "SHv").trim_matches('"').is_empty() || has_part("SHv", "nil");
        if !has_part("RHv", weapon) || !empty_shield {
            return Err(format!("installed {id} has no {weapon}/no-shield combination"));
        }
        let dimension = |name| extended.get(source, name).parse::<u8>().map_err(|e| format!("{id} {name}: {e}"));
        let (size, size_y, height) = (dimension("SizeX")?, dimension("SizeY")?, dimension("Height")?);
        let model = load_preview_actor(repo, id, Some((hand.into(), weapon.into())), None, limits)?;
        if model.weapon.is_none() || model.shield.is_some() {
            return Err(format!("Skeleton equipment unavailable ({})", model.note));
        }
        let clip = |name: &str| model.clip_aliases.get(name).map_or_else(|| name.to_owned(), Clone::clone);
        let (idle, hit) = (clip("neutral"), clip("gethit"));
        let idle_duration = f64::from(model.set.duration(&idle).map_err(err)?);
        let hit_duration = f64::from(model.set.duration(&hit).map_err(err)?);
        if !hit_duration.is_finite() || hit_duration <= 0. {
            return Err("Skeleton gethit animation has no positive duration".into());
        }
        if !idle_duration.is_finite() || idle_duration <= 0. {
            return Err("Skeleton neutral animation has no positive duration".into());
        }
        let head = preview_head_socket(&model.set.bone_names()).ok_or("Skeleton has no original posed head joint")?;
        let neutral = model.set.pose_matrices(&idle, 0.).map_err(err)?;
        let neutral_head = joint_position(neutral.world.get(head).ok_or("Skeleton neutral head")?);
        let inverse = d2r_render::map_shadows::inverse(&model.world0).ok_or("degenerate Skeleton model basis")?;
        let local_feet = transform_point(model.stance, &inverse);
        // Plant the neutral body. The weapon and the hit animation can reach
        // beyond the feet and onto another step.
        let (raw, _) = model.set.skin(&idle, 0.).map_err(err)?;
        let body: Vec<_> = raw.iter().flat_map(|mesh| mesh.chunks_exact(20))
            .map(|row| transform_point(super::raw20_position(row), &model.world0)).collect();
        let bottom = body.iter().min_by(|a,b| a[1].total_cmp(&b[1])).ok_or("Skeleton neutral pose has no feet")?;
        let sole = super::foot_contacts(&body, model.stance).chain(std::iter::once(*bottom))
            .map(|point| transform_point(point, &inverse)).collect();
        let mut bounds = Vec::new();
        for clip in [&idle, &hit] {
            let pose = model.clouds.get(clip).ok_or_else(|| format!("missing Skeleton {clip} framing"))?;
            bounds.extend(pose.envelope.iter().map(|&point| transform_point(point, &inverse)));
        }
        Ok(Self { model, head, neutral_head, local_feet, sole, idle, idle_duration, hit, hit_duration, size, size_y, height, bounds, gpu: None })
    }

    pub(super) fn place_for_skill(&self, caster_feet: [f32; 3], direction: [f32; 2], caster_world: &[f32;16], skill: &super::PreparedSkill) -> Result<Placement, String> {
        let distance = match skill {
            super::PreparedSkill::DurielJab(cast, _) => cast.distance(),
            super::PreparedSkill::Duriel(cast, _) => cast.distance(),
            super::PreparedSkill::Inferno(source, _) => source.cast.receiver_distance(),
            super::PreparedSkill::Mephisto(cast,..) => cast.nova_reach().map_or(DISTANCE_HD, |reach| {
                // Keep the fixed footprint inside the outer bank on the stage's fitted bearing.
                let offset = (caster_world[12]-caster_feet[0])*direction[0] + (caster_world[14]-caster_feet[2])*direction[1];
                (offset+reach-f32::from(self.size)).clamp(1.,DISTANCE_HD)
            }),
            super::PreparedSkill::Diablo(d) => {
                if let Some(hand) = d.cast.touch_socket(caster_world) {
                    let (x, z) = (hand[0] - caster_feet[0], hand[2] - caster_feet[2]);
                    let length = x.hypot(z);
                    if length > f32::EPSILON {
                        return self.place(caster_feet, [x/length, z/length], length);
                    }
                }
                let origin = [caster_world[12], caster_world[13], caster_world[14]];
                d.cast.receiver_distance(origin, caster_feet, direction, self.size, DISTANCE_HD)
            }
            _ => DISTANCE_HD,
        };
        self.place(caster_feet, direction, distance)
    }

    pub(super) fn place(&self, caster_feet: [f32; 3], [x, z]: [f32; 2], distance: f32) -> Result<Placement, String> {
        let position = [caster_feet[0] + x * distance, caster_feet[1], caster_feet[2] + z * distance];
        let root = self.model.set.root_rotation;
        let yaw = facing_yaw(root, MODEL_FORWARD, [-x, 0., -z]).map_err(err)?;
        let [sx, sy, sz] = self.model.scale;
        let scale = [sx, 0., 0., 0., 0., sy, 0., 0., 0., 0., sz, 0., 0., 0., 0., 1.];
        let original = actor_world(root, yaw, [0.; 3]).map_err(err)?;
        let world = d2r_animation::multiply(&scale, &original);
        let offset = transform_point(self.local_feet, &world);
        let world = translate(&world, std::array::from_fn(|axis| position[axis] - offset[axis]));
        Ok(Placement { position, world, size: self.size, size_y: self.size_y, height: self.height })
    }

    pub(super) fn planted_offsets(&self, pose: Placement) -> Vec<[f32; 3]> {
        self.sole.iter().map(|&p| {
            let world = transform_point(p, &pose.world);
            std::array::from_fn(|i| world[i] - pose.position[i])
        }).collect()
    }

    pub(super) fn reference_head(&self, placement: Placement) -> [f32; 3] {
        transform_point(self.neutral_head, &placement.world)
    }

    pub(super) fn points(&self, placement: Placement) -> impl Iterator<Item = [f32; 3]> + '_ {
        self.bounds.iter().map(move |&point| transform_point(point, &placement.world))
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn stage(&mut self, placement: Placement, elapsed: f64, tint: Option<&super::skills::duriel::freeze::Tint>, hit_time: Option<f32>, ordinal: u64, device: &wgpu::Device,
        queue: &wgpu::Queue, pipeline: &StandardPipeline, bank: &dyn Fn(&[u8]) -> d2r_render::Result<Vec<u8>>,
        view: &[f32; 16], [brightness, distance]: [i32; 2], windows: &BTreeMap<String, StandardWindow>,
        terrain: &TerrainWindows, cinema: Option<&CinematicScene>,
    ) -> Result<[f32; 3], String> {
        let hit = hit_time;
        let time = hit.unwrap_or_else(|| elapsed.rem_euclid(self.idle_duration) as f32);
        let clip = if hit.is_some() { &self.hit } else { &self.idle };
        let sample = (hit.is_some(), time.to_bits());
        let matrices = self.model.set.pose_matrices(clip, time).map_err(err)?;
        let head = transform_point(joint_position(matrices.world.get(self.head).ok_or("missing Skeleton posed head")?), &placement.world);
        let neutral_head = self.reference_head(placement);
        let weapon = self.model.weapon.as_mut().ok_or("missing receiver weapon")?;
        if self.model.ring.is_none() {
            self.model.ring = Some(BankRing::new(device, 3, 1 + 2 * weapon.model_count as u32).map_err(err)?);
        }
        let ring = self.model.ring.as_mut().ok_or("Skeleton render bank unavailable")?;
        ring.begin_frame(ordinal);
        let donor = donor(placement.position, self.gpu.as_ref().map(|gpu| gpu.donor.as_str()), windows, terrain)
            .ok_or("no Skeleton lighting donor")?;
        if self.gpu.as_ref().is_none_or(|gpu| gpu.donor != donor || gpu.tinted != tint.is_some()) {
            let (source, images) = donor_inputs(&donor, windows, terrain).map_err(err)?;
            let views = match self.gpu.take() {
                Some(gpu) => gpu.views,
                None => upload_textures(device, queue, self.model.set.textures.snapshot().map_err(err)?.as_slice()).map_err(err)?,
            };
            let source = actor_source_bank(&source, &placement.world).map_err(err)?;
            let mut initial = bank(&source).map_err(err)?;
            let tinted_pipeline;
            let pipeline=if let Some(tint)=tint {
                d2r_render::map_cold::apply_root16(&mut initial,&tint.channels)?;
                tinted_pipeline=d2r_render::map_cold::variant_body_pipeline(device,&tint.shader,pipeline)?;
                &tinted_pipeline
            } else {pipeline};
            let pose = self.model.set.pose(clip, time).map_err(err)?;
            let light = PointGrid::new(device);
            let actor = ActorGpu::bind_views_with_lights(device, pipeline, ring, &pose, source, &initial, &images, &views, &light.buffers).map_err(err)?;
            self.gpu = Some(Bound { tinted:tint.is_some(),actor, light, views, donor, sample, offset: 0, caster: None, shadow: None });
        }
        let gpu = self.gpu.as_mut().ok_or("Skeleton render binding unavailable")?;
        if gpu.sample != sample {
            let raw = self.model.set.skin(clip, time).map_err(err)?.0;
            gpu.actor.write_vertices(queue, &raw).map_err(err)?;
            gpu.sample = sample;
        }
        let mut source = bank(&actor_source_bank(gpu.actor.source_bank(), &placement.world).map_err(err)?).map_err(err)?;
        if let Some(tint)=tint {d2r_render::map_cold::apply_root16(&mut source,&tint.channels)?;}
        let light = if cinema.is_some() {
            gpu.light.set_head(view, head, brightness, distance)?
        } else {
            gpu.light.stage_head(queue, view, head, brightness, distance)?
        };
        if ordinal % 8 == 0 && super::native_drag_trace() {
            println!("906 bestiary receiver key frame={ordinal} head={head:?} brightness={brightness} distance={distance} point={light:?}");
        }
        let directional_count = cinema.map_or(1, |scene| scene.actor_directional_count(LightReceiver::PreviewActor));
        standard_directional_set_guards(&source, directional_count).map_err(err)?;
        gpu.actor.write_root16(queue, &source).map_err(err)?;
        gpu.offset = ring.stage(&source).map_err(err)?;

        let joint = matrices.world.get(weapon.socket).ok_or("missing receiver weapon joint")?;
        let item = d2r_animation::multiply(&d2r_animation::multiply(&weapon.local, joint), &placement.world);
        let draws: Vec<_> = (0..weapon.model_count).map(|index| (index, item)).collect();
        weapon.models.stage_terrain_with_directional_count(device, queue, pipeline, ring, bank, windows, terrain, &draws, directional_count).map_err(err)?;
        if weapon.models.drawn_last_frame == 0 { return Err("original receiver weapon did not stage".into()); }
        ring.flush(queue);
        gpu.shadow = Some(TargetShadow { skin: matrices.skin, bank: source, item });
        Ok(std::array::from_fn(|axis| head[axis] - neutral_head[axis]))
    }

    pub(super) fn stage_cast_lights(&mut self, queue: &wgpu::Queue, view: &[f32; 16], points: &[d2r_render::map_lights::WorldPointLight]) -> Result<(), String> {
        self.gpu.as_mut().ok_or("missing Skeleton light grid")?.light.with_cast_points(queue, view, points)
    }

    pub(super) fn stage_cinematic_lights(&self, queue: &wgpu::Queue, scene: &CinematicScene, frame: &AuthoredFrame,
        points: &[d2r_render::map_lights::WorldPointLight]) -> Result<(), String> {
        let gpu = self.gpu.as_ref().ok_or("missing Skeleton light grid")?;
        scene.actor_lights(LightReceiver::PreviewActor, queue, &gpu.light.buffers, frame, gpu.light.head.clone(), points)
    }

    pub(super) fn shadow(&mut self, casting: CasterInputs<'_>, root: &Path, queue: &wgpu::Queue,
        enc: &mut wgpu::CommandEncoder, clip: &[f32; 16], depth: &wgpu::TextureView,
    ) -> Result<(usize, usize), String> {
        let gpu = self.gpu.as_mut().ok_or("Skeleton shadow draw before the actor")?;
        let shadow = gpu.shadow.as_ref().ok_or("missing Skeleton shadow pose")?;
        let weapon = self.model.weapon.as_ref().filter(|weapon| !weapon.caster_rules.is_empty());
        if self.model.caster_programs.is_none() && weapon.is_none() { return Ok((0, 0)); }
        let caster = gpu.caster.get_or_insert_with(|| KeyCaster::new(casting, root, &self.model.set,
            self.model.caster_programs.as_ref(), &gpu.views, Some(depth))).as_mut().map_err(|error| error.clone())?;
        let item = weapon.map(|weapon| (&weapon.models, &weapon.caster_rules, shadow.item));
        caster.draw_on(casting, queue, enc, clip, &shadow.skin, &shadow.bank, item.into_iter(), Some(depth), true)
    }

    pub(super) fn record(&self, pass: &mut wgpu::RenderPass<'_>) {
        if let Some(gpu) = &self.gpu {
            gpu.actor.record(pass, gpu.offset);
            if let Some(weapon) = &self.model.weapon { weapon.models.record(pass); }
        }
    }
}

fn err(error: d2r_render::Error) -> String { error.to_string() }

fn joint_position(matrix: &[f32; 16]) -> [f32; 3] { [matrix[12], matrix[13], matrix[14]] }

pub(super) fn necklace_mounts(caster: &ActorSet, clip: &str, mount: Option<(usize, [f32; 3])>) -> Result<Vec<[f32; 3]>, String> {
    let Some((joint, offset)) = mount else { return Ok(Vec::new()); };
    let duration = caster.duration(clip).map_err(err)?;
    sample_mount(caster, clip, duration, joint, offset)
}

pub(super) fn curse_points(
    placement: Placement, world: &[f32; 16],
    (caster, receiver, necklace): ([f32; 3], [f32; 3], Option<[f32; 3]>),
    mounts: &[[f32; 3]], floor: f32,
) -> Vec<[f32; 3]> {
    let mut points = Vec::new();
    radial_bounds(&mut points, [world[12], world[13], world[14]], caster, floor);
    radial_bounds(&mut points, placement.position, receiver, floor);
    if let Some(extent) = necklace {
        for &mount in mounts {
            radial_bounds(&mut points, transform_point(mount, world), extent, floor);
        }
    }
    points
}

#[test]
#[ignore = "requires the installed Skeleton rig and its original equipment"]
fn installed_bestiary_cast_skeleton() {
    let _game = d2r_assets::gamefiles::require();
    let root = std::env::var_os("D2R_ROOT").expect("repository root");
    let (id, hand, weapon) = SOURCE;
    let fixture = Receiver::load(Path::new(&root), &wgpu::Limits::default()).unwrap();
    assert_eq!(fixture.model.selected_weapon, Some((hand.into(), weapon.into())));
    assert!(fixture.model.shield.is_none());
    let item = fixture.model.weapon.as_ref().unwrap();
    let names = fixture.model.set.bone_names();
    let socket = "R_weapon_attach";
    assert_eq!(names[item.socket], socket);
    for heading in [[0., 1.], [1., 0.], [0.5, -0.866_025_4]] {
        let placement = fixture.place([6., 2., 8.], heading, DISTANCE_HD).unwrap();
        assert_eq!([placement.size, placement.size_y, placement.height], [2, 2, 3]);
        assert_eq!(placement.position, [6. + heading[0] * DISTANCE_HD, 2., 8. + heading[1] * DISTANCE_HD]);
        let forward = super::actor_forward(&placement.world).unwrap();
        assert!(forward.iter().zip(heading).all(|(f, to)| (*f + to).abs() < 1e-5));
        let head = fixture.reference_head(placement);
        assert!(head[1] > placement.position[1]);
        assert!(fixture.points(placement).flatten().all(f32::is_finite));
        println!("stationary cast {id}: head {} at {head:?}, feet {:?}, {weapon} socket {socket}, size 2×2×3",
            names[fixture.head], placement.position);
    }
}
