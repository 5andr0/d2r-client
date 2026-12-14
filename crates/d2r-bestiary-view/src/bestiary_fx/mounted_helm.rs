//! Rigid head attachments. Keep their VM lifetime separate from actor effects, but submit
//! both through the same stream so ambient lighting and transparency still resolve together.
use super::super::{Weapon, skills::reuse::attach::helm_host};
use super::*;
use d2r_animation::{Bone, Transform, compose, identity, multiply};
use d2r_assets::{gr2::Reader, model::Mesh};
use d2r_render::map_cows::{attachment, item_models};

// read_model also reports rigid_bone=None for multiple bindings or one empty name.
// Only an absent or empty binding array is genuinely unbound.
fn helm_binding(reader: &mut Reader) -> d2r_assets::Result<Option<(Bone, Transform)>> {
    let meshes = reader.find(reader.root(), "Meshes")?;
    let [mesh] = reader.array(meshes)?[..] else {
        return Err(d2r_assets::Error("expected one rigid helm mesh".into()));
    };
    if !reader.has(mesh, "BoneBindings")? {
        return Ok(None);
    }
    let bindings = reader.find(mesh, "BoneBindings")?;
    match reader.array(bindings)?.len() {
        0 => Ok(None),
        1 => d2r_assets::model::embedded_rigid_binding(reader, 0).map(Some),
        _ => Err(d2r_assets::Error("ambiguous helm bone bindings".into())),
    }
}

pub fn validate_helm_mesh(mesh: &Mesh, visible_layers: u32, rig: Option<&(Bone, Transform)>) -> Result<(), String> {
    if mesh.skinned
        || !mesh.bone_names.is_empty()
        || mesh.render_layer & visible_layers == 0
        || mesh.vertices.is_empty()
    {
        return Err(format!(
            "{}: expected visible rigid geometry, skinned={} bones={:?} layer={:#x} visible={visible_layers:#x} vertices={}",
            mesh.name,
            mesh.skinned,
            mesh.bone_names,
            mesh.render_layer,
            mesh.vertices.len()
        ));
    }
    let (bone, placement) = match (mesh.rigid_bone.as_deref(), rig) {
        (None, None) => return Ok(()),
        (Some(name), Some((bone, placement))) if bone.parent == -1 && bone.name == name => (bone, placement),
        _ => {
            return Err(format!(
                "{}: embedded rig does not match {:?}",
                mesh.name, mesh.rigid_bone
            ));
        }
    };
    // As in embedded_preview_bone, the inverse bind includes the model placement.
    // The static attachment pass uses item-space vertices, so only an identity skin
    // matrix can share them unchanged. The helmet socket supplies the world once.
    let local = compose(&bone.local).map_err(|e| e.to_string())?;
    let placement = compose(placement).map_err(|e| e.to_string())?;
    let skin = multiply(&bone.inverse, &multiply(&local, &placement));
    if !skin.iter().zip(identity()).all(|(&x, y)| (x - y).abs() < 1e-4) {
        return Err(format!("{}: embedded rig would move the mounted mesh", mesh.name));
    }
    Ok(())
}

pub(super) struct Prepared {
    source: NativeEffect,
    entity: String,
    mesh: String,
    vertices: Vec<([f32; 3], [f32; 3])>,
    socket: usize,
    local: M4,
}

fn vm_state(inst: &EffectInstance) -> String {
    let models = inst.models();
    let alive: Vec<_> = (0..inst.layer_count()).map(|layer| inst.alive(layer)).collect();
    format!(
        "tick={} live={:?} refused={} spawned={:?} alive={alive:?}",
        inst.frame, models.live, models.refused, inst.spawned_totals
    )
}

impl Prepared {
    pub(super) fn program(&self) -> &str {
        &self.source.effect.key
    }

    fn load(
        root: &Path,
        read: &dyn Fn(&str) -> Result<Vec<u8>, String>,
        hd: &str,
        unit: &[u8],
        actor: &ActorSet,
    ) -> Result<Self, String> {
        let (path, bone, local) = attachment(unit, "head", "lit")?;
        if !bone.eq_ignore_ascii_case("helmet") {
            return Err(format!("unexpected mount {hd}/{bone} for {path}"));
        }
        let socket = actor.bone_index(&bone).ok_or("no helmet bone")?;
        let bytes = read(&path)?;
        let item: Value = serde_json::from_slice(&bytes).map_err(|e| e.to_string())?;
        let definition = d2r_assets::actor::read_actor_definition(&bytes, "lit").map_err(|e| e.to_string())?;
        let bindings = direct_bindings(&item, &definition, None);
        let [binding] = bindings.as_slice() else {
            return Err("expected one item ObjectFX".into());
        };
        let [model] = definition.models.as_slice() else {
            return Err("ambiguous item model".into());
        };
        if binding.position_only
            || binding.mount.is_some()
            || binding.model.as_ref() != Some(&model.logical_filename)
            || binding.entity != model.entity
            || helm_host(&path, &binding.program) != Some(hd)
        {
            return Err(format!("unexpected ObjectFX binding on {path}"));
        }

        // Match mount_attachment's static LOD, independent of the dropped-item animation.
        let context = diagnostic_lod_path(&model.logical_filename, 0).map_err(|e| e.to_string())?;
        if item_models(&bytes)?.as_slice() != std::slice::from_ref(&context) {
            return Err("item model selection differs from the mounted geometry".into());
        }
        let model_bytes = read(&context)?;
        let mut reader = d2r_assets::gr2::Reader::new(&model_bytes).map_err(|e| e.to_string())?;
        let geometry = d2r_assets::model::read_model(&mut reader).map_err(|e| e.to_string())?;
        let [mesh] = geometry.meshes.as_slice() else {
            return Err("expected one rigid helm mesh".into());
        };
        let rig = helm_binding(&mut reader).map_err(|e| format!("{}: {e}", mesh.name))?;
        validate_helm_mesh(mesh, model.visible_layers, rig.as_ref())?;

        let legacy = root.join(".local/extracted");
        let package = Package {
            program: &binding.program,
            context: Some(&context),
            context_override: false,
            authored: true,
            timed: false,
        };
        let effect = if packaging::direct::bestiary_direct_pvm_on() {
            package.bind_direct(&legacy)?
        } else {
            let cache = prepared::Cache::open(&prepared::default_dir(), prepared::mode()).map_err(|e| e.to_string())?;
            let inputs = prepared::source_or(vec![legacy.clone()]);
            let entry = cache.ensure(&package, inputs.as_ref()).map_err(|e| e.to_string())?;
            ParticleEffect::load(&binding.program, &entry.path("bundles/fx-ambient"), &entry.dir)
                .map_err(|e| e.to_string())?
        };
        let source = NativeEffect::load(&legacy, effect).map_err(|e| e.to_string())?;
        let parts = context_parts(&source, &[(0, &mesh.name, mesh.vertices.len())])?;
        if parts.is_empty()
            || parts.iter().any(|part| *part != Some(0))
            || !light_renderers(&source.program, &source.plans)?.is_empty()
        {
            return Err("expected only the item's own context mesh records".into());
        }
        // Both helm roots generate their time-zero event over [previous age, current age).
        // Tick one samples age zero. Only tick two spans the event. Advance the disposable
        // probe through that interval without pre-rolling the mounted playback clock.
        let key = &source.effect.key;
        let mut probe = instance_with_axes(&source, true, true, None, false)?;
        advance(&mut probe, &identity(), &identity(), 2)
            .map_err(|e| format!("{key}: helm probe failed ({}) {e}", vm_state(&probe)))?;
        if !matches!(probe.models().live.as_slice(), [(_, true)]) || probe.models().refused != 0 {
            return Err(format!(
                "{key}: expected one helm context on {} ({})",
                mesh.name,
                vm_state(&probe)
            ));
        }
        Ok(Self {
            source,
            entity: binding.entity.clone(),
            mesh: mesh.name.clone(),
            vertices: mesh.vertices.iter().map(|v| (v.position, v.normal)).collect(),
            socket,
            local,
        })
    }

    fn world(&self, extras: &[(String, String, Weapon)], worlds: &[Option<M4>]) -> Option<M4> {
        // Slots 0 and 1 belong to the weapon and Block shield. An unselected resident
        // item or one that failed to stage has no world, even if its assets are ready.
        let index = extras.iter().position(|(part, code, item)| {
            part == "head"
                && code == "lit"
                && item.socket == self.socket
                && item.local == self.local
                && item.model_count == 1
                && !item.source_rest_pose
        })?;
        worlds.get(2 + index).copied().flatten()
    }
}

impl PreparedEffects {
    pub(in crate::bestiary_view) fn load_with_helm(
        root: &Path,
        bindings: &[Binding],
        actor: &ActorSet,
        hd: &str,
        unit: &[u8],
        read: &dyn Fn(&str) -> Result<Vec<u8>, String>,
    ) -> Result<Option<Self>, String> {
        // Prepare even with Head None: a resident selection can equip lit without reloading.
        let helm = if matches!(hd, "colbarbthrow" | "colbarbfrenzy") {
            Prepared::load(root, read, hd, unit, actor)
                .map_err(|e| {
                    eprintln!("906 Bestiary {hd} helm effect withheld: {e}");
                })
                .ok()
        } else {
            None
        };
        if helm.is_none() && bindings.is_empty() {
            return Ok(None);
        }
        let mut bank = Self::load(root, bindings, actor)?;
        if let Some(helm) = helm {
            let effect = &helm.source.effect;
            let catalogue = Arc::get_mut(&mut bank.catalogue).ok_or("already shared actor catalogue")?;
            if catalogue.effects.contains_key(&effect.key) {
                eprintln!(
                    "906 Bestiary {hd} helm effect withheld: actor already owns {}",
                    effect.key
                );
            } else {
                catalogue.effects.insert(effect.key.clone(), effect.clone());
                bank.helm = Some(Box::new(helm));
            }
        }
        Ok((!bank.is_empty()).then_some(bank))
    }

    pub(in crate::bestiary_view) fn helm_world(
        &self,
        extras: &[(String, String, Weapon)],
        worlds: &[Option<M4>],
    ) -> Option<M4> {
        self.helm.as_ref()?.world(extras, worlds)
    }
}

impl EffectsGpu {
    pub(in crate::bestiary_view) fn retire_helm(&mut self) {
        if self.helm.live.is_some() {
            self.stream.instances.remove(&(self.instances.len() as u64));
        }
        self.helm = Playback::default();
    }
}

#[derive(Default)]
pub(super) struct Playback {
    live: Option<(InstanceClock, Box<EffectInstance>)>,
    withheld: bool,
}

impl Playback {
    pub(super) fn withhold(&mut self, reason: String) {
        eprintln!("906 Bestiary mounted helm withheld: {reason}");
        self.live = None;
        self.withheld = true;
    }

    pub(super) fn stage(
        &mut self,
        bank: &PreparedEffects,
        world: Option<M4>,
        view: &M4,
        serial: u64,
        elapsed: f64,
        stream: &mut ParticleStreamer,
        draws: &mut Vec<ParticleDraw>,
    ) -> Result<(), String> {
        let Some(helm) = &bank.helm else {
            return Ok(());
        };
        let id = bank.sources.len() as u64;
        let Some(world) = world else {
            stream.instances.remove(&id);
            *self = Self::default();
            return Ok(());
        };
        if self.withheld {
            return Ok(());
        }
        // No stale entry survives if VM advancement or frame extraction fails.
        stream.instances.remove(&id);
        if self.live.is_none() {
            let mut clock = InstanceClock::default();
            clock.restart(elapsed);
            self.live = Some((
                clock,
                Box::new(instance_with_axes(&helm.source, true, true, None, false)?),
            ));
        }
        let (clock, inst) = self.live.as_mut().ok_or("missing helm instance")?;
        let due = (clock.age(elapsed) * 60.).floor() as u64 + 1;
        let key = &helm.source.effect.key;
        advance(inst, &world, view, due)
            .map_err(|e| format!("{key}: helm advance due={due} ({}) {e}", vm_state(inst)))?;
        let start = draws.len();
        let frames = helm
            .source
            .frames_indexed(inst)
            .map_err(|e| format!("{key}: helm frame extraction ({}) {e}", vm_state(inst)))?;
        for (record, mut frame) in frames {
            if !enabled(&frame) {
                continue;
            }
            // Keep the sidecar in item space. The instance supplies the entire mounted world once.
            let side = objfx_side(std::slice::from_ref(&helm.vertices), &frame.sample, [0.; 3]);
            frame.side.insert(OBJFX_SIDE, side);
            draws.push(ParticleDraw {
                instance: id,
                record,
                frame: inst.frame as usize,
                data: Some(frame),
            });
        }
        if super::super::native_drag_trace() {
            println!(
                "906 Bestiary mounted helm serial={serial} tick={} program={key} mesh={} records={} origin={:?}",
                inst.frame,
                helm.mesh,
                draws.len() - start,
                &world[12..15]
            );
        }
        stream.instances.insert(
            id,
            ParticleInstance {
                serial: id,
                window: (0, 0),
                key: key.clone(),
                world,
                spawned: clock.origin,
                entity_id: serial,
                source: helm.entity.clone(),
                owner: None,
                world_bounds: [0.; 6],
            },
        );
        Ok(())
    }
}

/// Installed CPU seam for the client integration target. Simulate only the item pass's
/// staging verdict; load the same body, equipment, Walk pose, package and stream as the view.
#[doc(hidden)]
pub mod controls {
    pub use super::validate_helm_mesh;
    use super::*;
    use crate::bestiary_view::{Loaded, PartRequest, load_parts};

    pub struct Preview {
        unit: Loaded,
        parts: PartRequest,
        playback: Playback,
        stream: Option<ParticleStreamer>,
    }

    pub struct Frame {
        pub staged: Option<M4>,
        pub emitter: Option<M4>,
        pub tick: Option<u64>,
        pub live: Vec<(i32, bool)>,
        pub refusals: u32,
        pub draws: Vec<ParticleDraw>,
        pub status: String,
    }

    impl Preview {
        pub fn load(root: &Path, hd: &str, head: Option<&str>) -> Result<Self, String> {
            Self::load_with_cleared_parts(root, hd, head, &[])
        }

        pub fn load_with_cleared_parts(
            root: &Path,
            hd: &str,
            head: Option<&str>,
            cleared: &[&str],
        ) -> Result<Self, String> {
            let mut parts = PartRequest::default();
            for &part in cleared {
                parts.overrides.insert(part.into(), String::new());
            }
            if let Some(head) = head {
                parts.overrides.insert("head".into(), head.into());
            }
            let unit = load_parts(root, hd, None, None, None, &parts, &wgpu::Limits::default())?;
            let stream = unit
                .effects
                .as_ref()
                .map(|bank| ParticleStreamer::new(bank.catalogue.clone(), BTreeMap::new()))
                .transpose()
                .map_err(|e| e.to_string())?;
            Ok(Self {
                unit,
                parts,
                playback: Playback::default(),
                stream,
            })
        }

        pub fn resident_hidden_meshes(&self) -> Option<&[bool]> {
            Some(&self.unit.resident.as_ref()?.hidden.meshes)
        }

        pub fn body_effect_count(&self) -> usize {
            self.unit.effects.as_ref().map_or(0, |bank| bank.sources.len())
        }

        pub fn stream(&mut self) -> &mut ParticleStreamer {
            self.stream.as_mut().expect("expected an effect stream")
        }

        pub fn head(&self) -> Option<&str> {
            self.unit
                .extras
                .iter()
                .find(|(part, _, _)| part == "head")
                .map(|(_, code, _)| code.as_str())
        }

        pub fn select(&mut self, head: &str) -> Result<(), String> {
            let mut resident = self.unit.resident.take().ok_or("no resident equipment pool")?;
            // A head pick keeps the body selection that admitted this resident pool.
            self.parts.overrides.insert("head".into(), head.into());
            resident.apply(&mut self.unit, None, None, &self.parts);
            self.unit.resident = Some(resident);
            Ok(())
        }

        pub fn binding(&self) -> Option<(&str, &str, M4, &Arc<ParticleEffect>)> {
            let helm = self.unit.effects.as_ref()?.helm.as_ref()?;
            Some((&helm.entity, &helm.mesh, helm.local, &helm.source.effect))
        }

        pub fn walk(&mut self, phase: f32, elapsed: f64, staged: bool) -> Result<Frame, String> {
            let bank = self.unit.effects.as_ref().ok_or("no effect bank")?;
            let stream = self.stream.as_mut().ok_or("no stream")?;
            let clip = self.unit.clip_aliases.get("walk").map_or("walk", String::as_str);
            let duration = self.unit.set.duration(clip).map_err(|e| e.to_string())?;
            let pose = self
                .unit
                .set
                .pose_matrices(clip, duration * phase)
                .map_err(|e| e.to_string())?;
            let mut worlds = vec![None; 2 + self.unit.extras.len()];
            let mut head_world = None;
            if staged {
                for (i, (part, _, item)) in self.unit.extras.iter().enumerate() {
                    let socket = pose.world.get(item.socket).ok_or("missing item socket")?;
                    let world = mat(&mat(&item.local, socket), &self.unit.world0);
                    worlds[2 + i] = Some(world);
                    if part == "head" {
                        head_world = Some(world);
                    }
                }
            }
            let mut draws = Vec::new();
            self.playback.stage(
                bank,
                bank.helm_world(&self.unit.extras, &worlds),
                &d2r_animation::identity(),
                1,
                elapsed,
                stream,
                &mut draws,
            )?;
            let inst = self.playback.live.as_ref().map(|(_, inst)| inst);
            let emitter = stream
                .instances
                .get(&(bank.sources.len() as u64))
                .map(|item| item.world);
            let mut status = format!(
                "{} head={:?} phase={phase} elapsed={elapsed} staged={staged} mount={} emitter={} program={:?} {} draws(record,tick)={:?}",
                self.unit.entity_path,
                self.head(),
                head_world.is_some(),
                emitter.is_some(),
                bank.helm.as_ref().map(|helm| helm.program()),
                inst.map_or_else(|| "inactive".into(), |i| vm_state(i)),
                draws.iter().map(|d| (d.record, d.frame)).collect::<Vec<_>>(),
            );
            // If a live model produces no draw, include the renderer's input resolution
            // and enable words. Limit the capture to one particle per layer.
            if let (Some(helm), Some(i)) = (&bank.helm, inst)
                && !i.models().live.is_empty()
                && draws.is_empty()
            {
                status.push_str(" inputs=");
                status.push_str(&i.frame_json(&helm.source.plans, i.frame, 1));
            }
            Ok(Frame {
                staged: head_world,
                emitter,
                tick: inst.map(|i| i.frame),
                live: inst.map_or_else(Vec::new, |i| i.models().live.clone()),
                refusals: inst.map_or(0, |i| i.models().refused),
                draws,
                status,
            })
        }
    }
}
