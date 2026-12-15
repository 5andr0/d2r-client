//! Source animation events shared by the ordinary Bestiary views.
use super::fx::{PreparedEffects, fallen_decals::death};
use glam::{Mat4, Quat, Vec3};
use d2r_render::map_actor::ActorSet;
use d2r_render::map_particles::castapi::diabclip::{ClipFx, clip_fx};
use serde_json::Value;
use std::{collections::{BTreeMap, BTreeSet}, path::Path, sync::{Arc, LazyLock, Mutex, mpsc}};

use d2r_render::prepared::packaging::{SUICIDE_COLD as COLD, SUICIDE_CORPSE as CORPSE, SUICIDE_WARM as WARM};
pub(super) const FINGER_ATTACK: &str = "data/hd/vfx/particles/character/enemy/fingermage1/fingermage_attack1.particles";
pub(super) const DURIEL_GUSH: &str = "data/hd/vfx/particles/character/enemy/duriel/duriel_death_gush.particles";

#[path = "bestiary_jamella_runes.rs"]
pub(super) mod jamella_runes;

/// Assembly22 supplies the modifier event on the eleventh 25 Hz update.
/// This is the approved conditional preview clock, not a per-row gameplay eligibility rule.
const MODIFIER_TIME: f64 = 11. / 25.;

#[derive(Clone)]
pub(super) struct Connection {
    pub clip: String,
    pub target: String,
}

#[derive(Clone)]
pub(super) struct Placement {
    pub program: String,
    pub bone: String,
    pub connection: Option<Connection>,
    pub detached_clip: Option<String>,
    pub local: [f32; 16],
    /// SpawnVFX `translationOffset` in the frame of the socket: the attach bone, or the unit frame at the unit origin
    /// for a detached event (the engine's spawn transform, `spawn_offset`).
    pub offset: [f32; 3],
    pub time: f64,
    pub end: Option<f64>,
    pub hard_kill: bool,
}

impl Placement {
    pub(super) fn expired(&self, elapsed: f64) -> bool {
        self.hard_kill && self.end.is_some_and(|end| elapsed >= end)
    }

    pub(super) fn due(&self, elapsed: f64) -> Option<u64> {
        (elapsed >= self.time && !self.expired(elapsed)).then(|| ((elapsed - self.time) * 60.).floor() as u64 + 1)
    }
}
#[derive(Clone, Copy)]
pub(super) struct Draw<'a> {
    pub effects: &'a Arc<PreparedEffects>,
    pub context: &'a str,
    pub time: f64,
    pub cycle: u64,
    pub detonate: bool,
}

pub(super) fn report(actor: &str, mode: &str, reference: &str, time: Option<f64>, reason: &str) {
    static SEEN: LazyLock<Mutex<BTreeSet<String>>> = LazyLock::new(|| Mutex::new(BTreeSet::new()));
    let time = time.map_or_else(|| "n/a".into(), |t| format!("{t:.6}s"));
    let line = format!("actor={actor} mode={mode} time={time} reference={reference} reason={reason}");
    if SEEN.lock().is_ok_and(|mut seen| seen.insert(line.clone())) {
        eprintln!("906 Bestiary source withheld {line}");
    }
}

#[derive(Default)]
pub(super) struct Timelines {
    pub reference: String,
    clips: BTreeMap<String, Result<Vec<ClipFx>, String>>,
}

/// For a matching orientation and attachment socket the relative rotation
/// in spawn_offset is identity. The normal mount already follows that
/// socket and applies the translation in its frame. Admit only the reviewed
/// monster clips, leaving unrelated programs on the same timeline alone.
fn same_socket_spawn(reference: &str, event: &ClipFx) -> bool {
    if event.unported != ["orientationBoneName"] || !event.bone.eq_ignore_ascii_case(&event.orientation_bone) {
        return false;
    }
    let reference = reference.to_ascii_lowercase();
    let Some(owner) = reference.strip_prefix("data/hd/character/enemy/")
        .and_then(|path| path.strip_suffix("/animation/combined.timelines")) else { return false };
    let program = match (owner, event.clip.as_str()) {
        ("baalcrab", "death") => "baal_mouthfluids",
        ("baalcrab", "skill1") => "baal_handcast",
        ("baalthrone", "skill3") => "baalthrone_skill3",
        ("catapult1", "attack1") => "vfx_catapult1_attack_light",
        ("catapult1", "death") => "vfx_catapult1_death_debris",
        ("evilhut", "gethit") => "vfx_evilhut_gethit",
        ("minionspawner1", "attack1") => "vfx_minionspawner_attack1",
        ("scarab1", "death") => "death/vfx_scarab_bloodspray",
        ("siegebeast1", "death") => "vfx_siegebeast_death_dirtspray",
        ("vilemother1", "skill1") => "skill1/vfx_vilemother_skill1_blood",
        _ => return false,
    };
    event.program.eq_ignore_ascii_case(&format!("data/hd/vfx/particles/character/enemy/{owner}/{program}.particles"))
}

impl Timelines {
    pub fn load(path: String, read: &dyn Fn(&str) -> Result<Vec<u8>, String>) -> Result<Self, (String, String)> {
        let source = read(&path).and_then(|bytes| serde_json::from_slice::<Value>(&bytes).map_err(|e| e.to_string()))
            .and_then(|source| if source["timelines"].is_object() { Ok(source) } else { Err("missing source timelines object".into()) });
        match source {
            Ok(source) => Ok(Self::read(path, &source)),
            Err(reason) => Err((path, reason)),
        }
    }

    pub fn read(reference: String, source: &Value) -> Self {
        let clips = source["timelines"].as_object().into_iter().flatten().map(|(clip, _)| {
            let events = clip_fx(source, clip).map(|(effects, _)| effects);
            (clip.to_ascii_lowercase(), events)
        }).collect();
        Self { reference, clips }
    }

    pub(super) fn death_events(&self) -> &[ClipFx] {
        self.clips.get("death").and_then(|v| v.as_deref().ok()).unwrap_or_default()
    }

    pub fn placements(&self, actor: &str, mode: &str, clip: &str) -> Vec<Placement> {
        let Some(events) = self.clips.get(clip) else { return Vec::new() };
        let events = match events {
            Ok(events) => events,
            Err(reason) => {
                report(actor, mode, &format!("{}#{clip}", self.reference), None, reason);
                return Vec::new();
            }
        };
        let mut seen = BTreeSet::new();
        events.iter().filter_map(|event| {
            // Decal-only events run directly on the cinematic receiver.
            // Never send them through the geometry pack or the detonation overlay.
            if let Some(spec) = death::for_program(&event.program) {
                if death::for_timeline(&self.reference).is_none_or(|d| d.key != spec.key) || !spec.accepts(event) {
                    report(actor, mode, &event.program, Some(event.time.into()), "unsupported Death decal occurrence");
                } else if mode.starts_with("compact/") {
                    report(actor, mode, &event.program, Some(event.time.into()), "projected decal requires a resident terrain receiver");
                }
                return None;
            }
            let unit_origin = unit_origin_spawn(&self.reference, event);
            let detached = unit_origin || super::fallen_death::detached(&self.reference, event)
                || jamella_runes::detached(&self.reference, event);
            let why = match event.kind.as_str() {
                "SpawnVFX" if unit_origin => None,
                "SpawnVFXConnected" if event.program.eq_ignore_ascii_case(FINGER_ATTACK)
                    || (clip == "death" && event.program.eq_ignore_ascii_case(DURIEL_GUSH)) => {
                    if !event.time.is_finite() || event.time < 0. || !event.duration.is_finite()
                        || event.duration <= 0. || event.hard_kill != event.program.eq_ignore_ascii_case(FINGER_ATTACK)
                    {
                        Some("unsupported connected event interval".into())
                    } else { event.withheld() }
                }
                "SpawnVFX" if event.bone.is_empty() || event.program.is_empty() => Some("missing filename or source socket".into()),
                "SpawnVFX" if !event.unported.is_empty() && !detached && !same_socket_spawn(&self.reference, event) => {
                    Some(event.unported.join(", "))
                }
                "SpawnVFX" if !event.time.is_finite() || event.time < 0. => Some("invalid event timestamp".into()),
                "SpawnVFX" => None,
                _ => Some(format!("{} binding is unavailable for this preview", event.kind)),
            };
            if let Some(why) = why {
                let reference = format!("{}#{} {} bone={}", self.reference, clip, event.program, event.bone);
                report(actor, mode, &reference, Some(event.time as f64), &why);
                return None;
            }
            let time = f64::from(event.time);
            let program = event.program.to_ascii_lowercase();
            if !seen.insert((program.clone(), event.bone.to_ascii_lowercase(), event.target_bone.as_deref().map(str::to_ascii_lowercase), event.time.to_bits(),
                event.duration.to_bits(), event.hard_kill, detached, event.translation_offset.map(f32::to_bits)))
            {
                return None;
            }
            Some(Placement { program, bone: event.bone.clone(), detached_clip: detached.then(|| clip.to_owned()),
                connection: event.target_bone.clone().map(|target| Connection { clip: clip.to_owned(), target }),
                local: Mat4::IDENTITY.to_cols_array(), offset: event.translation_offset, time,
                end: (event.duration > 0.).then(|| time + f64::from(event.duration)),
                hard_kill: event.hard_kill })
        }).collect()
    }
}

/// Timed monster effects authored in the unit frame. These events have no
/// orientation override, so the declared bone does not move the emitter.
/// Keep the original program, translation and clock, including empty bone
/// names. The detached mount checks the actual clip duration on the actor.
fn unit_origin_spawn(reference: &str, event: &ClipFx) -> bool {
    if event.kind != "SpawnVFX" || event.unported != ["attachToEntity false"]
        || !event.time.is_finite() || event.time < 0. || event.duration != 0.
    {
        return false;
    }
    let reference = reference.to_ascii_lowercase();
    let Some(owner) = reference.strip_prefix("data/hd/character/enemy/")
        .and_then(|path| path.strip_suffix("/animation/combined.timelines")) else { return false };
    let (bone, program) = match (owner, event.clip.as_str()) {
        ("barricadetower", "death") => ("root", "barricadetower/barricadetower_death"),
        ("barricadetower", "gethit") => ("", "barricadetower/barricadetower_gethit"),
        ("darkelder", "death") => ("root", "darkwanderer/fx_darkwanderer_death"),
        ("fallen1", "skill1") => ("spine_03_bind_jnt", "fallen1/skill1/vfx_fallen_skill1"),
        ("mephisto", "death") => ("root", "mephisto/vfx_mephisto_death"),
        ("mephistospirit", "attack1") => ("", "mephistospirit/vfx_mephisto_spirit_attack_bottom"),
        ("nihlathakboss", "death") => {
            if !event.bone.eq_ignore_ascii_case("root") { return false; }
            return ["eruption_crack", "lightrays"].iter().any(|suffix| event.program.eq_ignore_ascii_case(
                &format!("data/hd/vfx/particles/character/enemy/nihlathakboss/vfx_nihlathakboss_death_{suffix}.particles")));
        }
        ("sandmaggot1", "skill1" | "skill2") => ("root", "sandmaggot1/vfx_sandmaggot_skill1"),
        _ => return false,
    };
    event.bone.eq_ignore_ascii_case(bone)
        && event.program.eq_ignore_ascii_case(&format!("data/hd/vfx/particles/character/enemy/{program}.particles"))
}

fn entity_placement(read: &dyn Fn(&str) -> Result<Vec<u8>, String>, path: &str,
    program: &str, time: f64) -> Result<Placement, String>
{
    let v: Value = serde_json::from_slice(&read(path)?).map_err(|e| format!("{path}: {e}"))?;
    let vector = |v: &Value, default: Vec3| -> Option<Vec3> {
        if v.is_null() { return Some(default) }
        let out = Vec3::new(v["x"].as_f64()? as f32, v["y"].as_f64()? as f32, v["z"].as_f64()? as f32);
        out.is_finite().then_some(out)
    };
    let mut entries = v["entities"].as_array().into_iter().flatten().filter_map(|entity| {
        let components = entity["components"].as_array()?;
        components.iter().any(|c| c["type"] == "VfxDefinitionComponent"
            && c["filename"].as_str().is_some_and(|s| s.eq_ignore_ascii_case(program))).then_some(components)
    });
    let components = entries.next().ok_or_else(|| format!("{path}: no VFX entity for {program}"))?;
    if entries.next().is_some() { return Err(format!("{path}: ambiguous VFX entity for {program}")); }
    let transform = components.iter().find(|c| c["type"] == "TransformDefinitionComponent").unwrap_or(&Value::Null);
    let translation = vector(&transform["position"], Vec3::ZERO).ok_or_else(|| format!("{path}: invalid source position"))?;
    let scale = vector(&transform["scale"], Vec3::ONE).ok_or_else(|| format!("{path}: invalid source scale"))?;
    let axis = vector(&transform["orientation"], Vec3::ZERO).ok_or_else(|| format!("{path}: invalid source orientation"))?;
    let rotation = Quat::from_xyzw(axis.x, axis.y, axis.z, transform["orientation"]["w"].as_f64().unwrap_or(1.) as f32);
    if !rotation.is_finite() || (rotation.length_squared() - 1.).abs() > 1e-4 || scale != Vec3::ONE
        || transform["inheritOnlyPosition"] == true
    {
        return Err(format!("{path}: unsupported source mount"));
    }
    Ok(Placement { program: program.into(), bone: "root".into(), connection: None, detached_clip: None,
        local: Mat4::from_rotation_translation(rotation, translation).to_cols_array(),
        offset: [0.; 3], time, end: None, hard_kill: false })
}

pub(super) fn detonation(read: &dyn Fn(&str) -> Result<Vec<u8>, String>, cold: bool)
    -> Vec<(&'static str, f64, Result<Placement, String>)>
{
    [("data/hd/overlays/common/suicide_death.json", WARM, 0.),
        ("data/hd/missiles/corpse_explode_guts.json", CORPSE, MODIFIER_TIME),
        ("data/hd/missiles/freeze_explode_center.json", COLD, MODIFIER_TIME)]
        .into_iter().take(if cold { 3 } else { 1 })
        .map(|(path, program, time)| (path, time, entity_placement(read, path, program, time))).collect()
}

pub(super) struct Visibility {
    neutral: u32,
    clips: BTreeMap<String, Vec<(f32, u32, bool)>>,
}

impl Visibility {
    pub fn load(source: &Value) -> Result<Self, String> {
        Self::with_base_mask(source, 1)
    }

    pub(super) fn with_base_mask(source: &Value, base: u32) -> Result<Self, String> {
        let mut clips = BTreeMap::new();
        for (clip, data) in source["timelines"].as_object().ok_or("missing actor timelines")? {
            let mut events = Vec::new();
            for event in data["animationEvents"].as_array().into_iter().flatten()
                .filter(|event| event["type"] == "SetSingleMeshLayerVisibility")
            {
                let params: BTreeMap<_, _> = event["eventParams"].as_array().into_iter().flatten()
                    .filter_map(|p| Some((p["parameterName"].as_str()?, &p["value"]))).collect();
                if params.get("applyToSelf").and_then(|v| v.as_bool()) != Some(true)
                    || params.get("applyToAttachments").and_then(|v| v.as_bool()) != Some(false)
                {
                    return Err(format!("{clip}: unsupported source visibility owner"));
                }
                let time = event["eventTimestamp"].as_f64().ok_or("missing visibility timestamp")? as f32;
                let layer = params.get("meshRenderLayer").and_then(|v| v.as_u64())
                    .and_then(|n| u32::try_from(n).ok()).filter(|n| n.is_power_of_two())
                    .ok_or("invalid visibility layer")?;
                let visible = params.get("visible").and_then(|v| v.as_bool()).ok_or("missing visibility state")?;
                events.push((time, layer, visible));
            }
            events.sort_by(|a, b| a.0.total_cmp(&b.0));
            clips.insert(clip.to_ascii_lowercase(), events);
        }
        let mut out = Self { neutral: base, clips };
        out.neutral = out.mask("neutral", 0.);
        Ok(out)
    }

    pub fn mask(&self, clip: &str, time: f32) -> u32 {
        self.clips.get(clip).into_iter().flatten().take_while(|event| event.0 <= time)
            .fold(self.neutral, |mask, &(_, layer, visible)| {
                if visible { mask | layer } else { mask & !layer }
            })
    }

    pub fn admitted_layers(&self) -> u32 {
        self.clips.values().flatten().filter(|(_, _, on)| *on).fold(0, |mask, (_, layer, _)| mask | layer)
    }
}

pub(super) enum Load {
    Pending(mpsc::Receiver<PreparedEffects>),
    Ready(Arc<PreparedEffects>),
    Unavailable,
}

impl Load {
    #[allow(clippy::too_many_arguments)]
    pub fn start(root: &Path, actor: Arc<ActorSet>, id: String, mode: String, mut events: Vec<Placement>,
        detonation_cold: Option<bool>, liquid_program: Arc<super::fx::ProgramCache>,
        device: wgpu::Device, queue: wgpu::Queue) -> Self
    {
        if events.is_empty() && detonation_cold.is_none() { return Self::Unavailable; }
        let root = root.to_owned();
        let (send, receive) = mpsc::channel();
        let spawned = std::thread::Builder::new().name("Bestiary animation effects".into()).spawn(move || {
            if let Some(cold) = detonation_cold {
                let legacy = root.join(".local/extracted");
                let read = |path: &str| d2r_assets::gamefiles::read_under(&legacy, path).map_err(|e| e.to_string());
                for (path, time, result) in detonation(&read, cold) {
                    match result {
                        Ok(event) if !events.iter().any(|e| e.program == event.program && e.time == event.time
                            && e.bone.eq_ignore_ascii_case(&event.bone)) => events.push(event),
                        Ok(_) => {}
                        Err(reason) => report(&id, &mode, path, Some(time), &reason),
                    }
                }
            }
            let mut prepared = PreparedEffects::timed(&root, &actor, &id, &mode, &events, &liquid_program);
            if !prepared.is_empty()
                && let Ok(depth) = d2r_render::map_terrain::depth_convention(&super::select_prep::PREVIEW_PROJECTION)
            {
                let _ = prepared.prepare_gpu(&device, &queue, &root, depth.compare());
            }
            let _ = send.send(prepared);
        });
        if spawned.is_ok() { Self::Pending(receive) } else { Self::Unavailable }
    }

    pub fn poll(&mut self) {
        if let Self::Pending(receive) = self {
            match receive.try_recv() {
                Ok(prepared) if !prepared.is_empty() => *self = Self::Ready(Arc::new(prepared)),
                Ok(_) | Err(mpsc::TryRecvError::Disconnected) => *self = Self::Unavailable,
                Err(mpsc::TryRecvError::Empty) => {}
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn timed_effects_connected_identity_keeps_each_distinct_target() {
        let event = |target: &str| json!({
            "type": "SpawnVFXConnected", "eventTimestamp": 0.3, "duration": 0.1,
            "eventParams": [
                {"parameterName":"filename","value":FINGER_ATTACK},
                {"parameterName":"sourceBoneName","value":"wrist"},
                {"parameterName":"targetBoneName","value":target},
                {"parameterName":"attachToEntity","value":true},
                {"parameterName":"hardKillOnTimeout","value":true}
            ]
        });
        let mut unknown = event("upper");
        unknown["eventParams"][0]["value"] = json!("untested.particles");
        let timeline = Timelines::read("unit.timelines".into(), &json!({"timelines":{"attack1":{
            "duration":1, "animationEvents":[event("upper"), event("UPPER"), event("mid"), event(""), unknown]
        }}}));
        let placements = timeline.placements("unit", "A1", "attack1");
        let targets: Vec<_> = placements.iter().map(|e| e.connection.as_ref().unwrap().target.as_str()).collect();
        assert_eq!(targets, ["upper", "mid"]);
    }

    #[test]
    fn timed_effects_preserve_native_timestamp_and_deduplicate_identical_dispatch() {
        let event = |time: f32, bone: &str| json!({
            "type": "SpawnVFX", "eventTimestamp": time, "duration": 0.25,
            "eventParams": [
                {"parameterName": "filename", "value": "data/hd/test.particles"},
                {"parameterName": "boneName", "value": bone},
                {"parameterName": "attachToEntity", "value": true},
                {"parameterName": "hardKillOnTimeout", "value": true}
            ]
        });
        let source = json!({"timelines":{"death":{"duration":2, "animationEvents":[
            event(0.25, "Root"), event(0.25, "root"), event(0.25, "head"), event(0.75, "Root"),
            {"type":"SpawnObjectEffect", "eventTimestamp":1.5, "eventParams":[
                {"parameterName":"filename", "value":"data/hd/test-unbound.particles"},
                {"parameterName":"unitPart", "value":"torso"}
            ]}
        ]}}});
        let timeline = Timelines::read("test.timelines".into(), &source);
        let events = timeline.placements("test-row", "compact/DT", "death");
        assert_eq!(events.iter().map(|e| (e.time, e.bone.as_str())).collect::<Vec<_>>(),
            [(0.25, "Root"), (0.25, "head"), (0.75, "Root")]);
        assert_eq!(events.last().unwrap().end, Some(1.));
        assert!(events.iter().all(|e| e.hard_kill));
        assert!(timeline.placements("test-row", "compact/DT", "neutral").is_empty());
        let repeated = timeline.placements("test-row", "compact/DT", "death");
        assert_eq!(repeated.len(), 3);
    }
}
