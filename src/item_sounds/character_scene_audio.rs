//! Audio for the confirmed Acts I-V character-select stages and the class picker.
//!
//! Reads the installed `mainmenupanelhd.json` (`PlayerMoverWidget`), `frontendact2.json`
//! (`SFX_act{1..5}_audio_environment` and `AudioEmitterComponent`s), `soundenviron.txt`,
//! `sounds.txt` and `soundsettings.json` directly from original D2R assets.
//! `D2R_CHARSEL_ALL_ACTS_AUDIO=0`: restrict to Act I only (previous behavior).

use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock, mpsc};

use d2r_audio::{
    items::play::ItemPlayer,
    mix::{COUNTER_HZ, Clip, PRIORITY_EMITTER_POOL, Source, Stream, VoiceSpec},
    spatial::{Rounding, emitter_plane, relative},
    tables::{self, AmbientSchedule, Bank, Falloffs, Selector, Tsv},
};
use serde_json::Value;

use super::ItemSounds;

const LAYOUT: &str = "data/global/ui/layouts/mainmenupanelhd.json";
const PRESET: &str = "data/hd/env/preset/ui/frontendact2.json";
/// Reject emitters beyond 3.5 times the row's falloff minimum.
const EMITTER_REJECT_FACTOR: f32 = 3.5;
/// HOST POLICY: seed of the periodic emitter deadline draw (same as `audio::EMITTER_SEED`).
const EMITTER_SEED: u32 = 0x1258_0001;
/// Setting this to `0` restricts character-select stage
/// audio to Act I only (previous behavior).
pub const ALL_ACTS_ENV: &str = "D2R_CHARSEL_ALL_ACTS_AUDIO";

fn all_acts_on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var(ALL_ACTS_ENV).map_or(true, |v| v.trim() != "0"))
}

fn point(value: &Value) -> Option<[f32; 3]> {
    let fields = if value.is_array() {
        [&value[0], &value[1], &value[2]]
    } else {
        [&value["x"], &value["y"], &value["z"]]
    };
    let [x, y, z] = fields.map(Value::as_f64);
    let xyz = [x? as f32, y? as f32, z? as f32];
    xyz.iter().all(|v| v.is_finite()).then_some(xyz)
}

fn quat(value: &Value) -> Option<[f32; 4]> {
    let [x, y, z, w] = [&value["x"], &value["y"], &value["z"], &value["w"]].map(Value::as_f64);
    let q = [x? as f32, y? as f32, z? as f32, w? as f32];
    q.iter().all(|v| v.is_finite()).then_some(q)
}

/// Transform world point `p` into the local space of a `TransformDefinitionComponent` (T * R * S).
fn world_to_local(p: [f32; 3], pos: [f32; 3], rot: [f32; 4], scale: [f32; 3]) -> Option<[f32; 3]> {
    if scale.iter().any(|&s| s.abs() < 1e-6 || !s.is_finite()) {
        return None;
    }
    let norm = (rot[0] * rot[0] + rot[1] * rot[1] + rot[2] * rot[2] + rot[3] * rot[3]).sqrt();
    if norm < 1e-6 || !norm.is_finite() {
        return None;
    }
    // Inverse of unit quaternion (x, y, z, w) is (-x, -y, -z, w).
    let [qx, qy, qz, qw] = [-rot[0] / norm, -rot[1] / norm, -rot[2] / norm, rot[3] / norm];
    let [dx, dy, dz] = [p[0] - pos[0], p[1] - pos[1], p[2] - pos[2]];
    // v' = v + 2 * q.xyz x (q.xyz x v + q.w * v)
    let tx = 2.0 * (qy * dz - qz * dy);
    let ty = 2.0 * (qz * dx - qx * dz);
    let tz = 2.0 * (qx * dy - qy * dx);
    let rx = dx + qw * tx + (qy * tz - qz * ty);
    let ry = dy + qw * ty + (qz * tx - qx * tz);
    let rz = dz + qw * tz + (qx * ty - qy * tx);
    Some([rx / scale[0], ry / scale[1], rz / scale[2]])
}

// Same signed PlayerMover projection as the Bestiary cinematic sound route.
fn emitter_relative(position: [f32; 3], listener: [f32; 3]) -> Result<[f32; 3], String> {
    let a = (listener[0] * 16.0).floor() as i32;
    let b = (listener[2] * 16.0).floor() as i32;
    let p = emitter_plane([position[0].to_bits(), position[2].to_bits()])
        .map_err(|e| format!("{e:?}"))?;
    relative(p, [(a - b) >> 1, (a + b) >> 2], Rounding::NearestEven).map_err(|e| format!("{e:?}"))
}

#[derive(Clone, Debug)]
struct EmitterSpec {
    #[allow(dead_code)]
    key: String,
    audio_id: String,
    position: [f32; 3],
    delay: [f32; 2],
}

#[derive(Clone, Debug)]
struct ActSceneSpec {
    listener: [f32; 3],
    #[allow(dead_code)]
    environment: String,
    bed: String,
    event: String,
    event_delay: i64,
    emitters: Vec<EmitterSpec>,
}

struct AudioCatalog {
    scenes: [ActSceneSpec; 5],
    bank: Bank,
    falloffs: Falloffs,
}

impl AudioCatalog {
    fn parse(read: &dyn Fn(&str) -> Result<Vec<u8>, String>) -> Result<Self, String> {
        let layout = read(LAYOUT)?;
        let text = std::str::from_utf8(layout.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(&layout))
            .map_err(|e| e.to_string())?;
        let layout = d2r_ui::jsonc::parse(text)?;
        let widgets = layout["children"]
            .as_array()
            .ok_or("character-select layout widgets missing")?;

        let bytes = read(PRESET)?;
        let preset: Value =
            serde_json::from_slice(bytes.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(&bytes))
                .map_err(|e| e.to_string())?;
        let entities = preset["entities"]
            .as_array()
            .ok_or("character-select preset entities missing")?;

        let envs = Tsv::parse(&read(tables::SOUNDENVIRON_TXT)?);
        let mut scenes = Vec::with_capacity(5);
        for act in 1u8..=5 {
            let msg = format!("CharacterSelect:SelectAct:Act{act}");
            let listener = widgets
                .iter()
                .find(|node| {
                    node["type"] == "PlayerMoverWidget" && node["fields"]["activateOnMessage"] == msg
                })
                .and_then(|n| point(&n["fields"]["position"]))
                .ok_or_else(|| format!("Act {act} listener missing"))?;

            let env_name = format!("SFX_act{act}_audio_environment");
            let env_entity = entities
                .iter()
                .find(|e| e["name"] == env_name)
                .ok_or_else(|| format!("Act {act} audio environment entity missing"))?;
            let comps = env_entity["components"]
                .as_array()
                .ok_or_else(|| format!("Act {act} audio environment components missing"))?;
            let xform = comps
                .iter()
                .find(|c| c["type"] == "TransformDefinitionComponent")
                .ok_or_else(|| format!("Act {act} environment transform missing"))?;
            let volume = comps
                .iter()
                .find(|c| c["type"] == "AudioEnvironmentOverrideComponent")
                .ok_or_else(|| format!("Act {act} environment override missing"))?;

            let origin = point(&xform["position"]).ok_or("environment origin missing")?;
            let rot = quat(&xform["orientation"]).ok_or("environment orientation missing")?;
            let scale = point(&xform["scale"]).ok_or("environment scale missing")?;
            let low = point(&volume["min"]).ok_or("environment minimum missing")?;
            let high = point(&volume["max"]).ok_or("environment maximum missing")?;
            let local = world_to_local(listener, origin, rot, scale)
                .ok_or("invalid environment transform")?;
            if (0..3).any(|i| !(low[i]..=high[i]).contains(&local[i])) {
                return Err(format!("Act {act} listener outside {env_name}"));
            }

            let environment = volume["overrideEnvironment"]
                .as_str()
                .ok_or("audio override handle missing")?;
            let row = envs
                .rows
                .iter()
                .find(|r| envs.get(r, "Handle") == environment)
                .ok_or_else(|| format!("soundenviron.txt row {environment} missing"))?;
            let bed = envs.get(row, "HD Day Ambience");
            let event = envs.get(row, "HD Day Event");
            let event_delay = envs.int(row, "HD Event Delay");
            if bed.is_empty()
                || event.is_empty()
                || event_delay <= 0
                || bed != envs.get(row, "HD Night Ambience")
                || event != envs.get(row, "HD Night Event")
            {
                return Err(format!("unqualified front-end row {environment}"));
            }

            scenes.push(ActSceneSpec {
                listener,
                environment: environment.to_owned(),
                bed: bed.to_owned(),
                event: event.to_owned(),
                event_delay,
                emitters: Vec::new(),
            });
        }

        // Assign each AudioEmitterComponent in frontendact2.json to its nearest act island along Z.
        for entity in entities {
            let Some(comps) = entity["components"].as_array() else {
                continue;
            };
            let Some(position) = comps
                .iter()
                .find(|c| c["type"] == "TransformDefinitionComponent")
                .and_then(|c| point(&c["position"]))
            else {
                continue;
            };
            let scene = scenes
                .iter_mut()
                .min_by(|a, b| {
                    (a.listener[2] - position[2])
                        .abs()
                        .total_cmp(&(b.listener[2] - position[2]).abs())
                })
                .expect("five act scenes");
            let entity_name = entity["name"].as_str().unwrap_or("emitter");
            for (index, comp) in comps
                .iter()
                .enumerate()
                .filter(|(_, c)| c["type"] == "AudioEmitterComponent")
            {
                let Some(audio_id) = comp["audioId"].as_str().filter(|id| !id.is_empty()) else {
                    continue;
                };
                let d = &comp["randomDelay"];
                let a = d["x"].as_f64().unwrap_or(0.0).max(0.0) as f32;
                let b = d["y"].as_f64().unwrap_or(0.0).max(0.0) as f32;
                scene.emitters.push(EmitterSpec {
                    key: format!("{entity_name}:{index}"),
                    audio_id: audio_id.to_owned(),
                    position,
                    delay: [a.min(b), a.max(b)],
                });
            }
        }

        let bank = Bank::load(&read)?;
        let setting: Value = serde_json::from_slice(&read(tables::SOUNDSETTINGS_HD)?)
            .map_err(|e| e.to_string())?;
        let falloffs = Falloffs::from_settings(&setting)?;
        let scenes: [ActSceneSpec; 5] = scenes
            .try_into()
            .map_err(|_| "expected five character-select scenes".to_string())?;
        Ok(Self {
            scenes,
            bank,
            falloffs,
        })
    }
}

fn shared_catalog(files: &'static d2r_assets::gamefiles::GameFiles) -> Result<Arc<AudioCatalog>, String> {
    static CATALOG: OnceLock<Result<Arc<AudioCatalog>, String>> = OnceLock::new();
    CATALOG
        .get_or_init(|| {
            let read = |file: &str| files.read(file).map_err(|e| e.0);
            AudioCatalog::parse(&read).map(Arc::new)
        })
        .clone()
}

fn cached_clip(
    files: &'static d2r_assets::gamefiles::GameFiles,
    path: &str,
) -> Result<Arc<Clip>, String> {
    static CLIPS: OnceLock<Mutex<HashMap<String, Arc<Clip>>>> = OnceLock::new();
    let cache = CLIPS.get_or_init(|| Mutex::new(HashMap::new()));
    if let Some(clip) = cache.lock().unwrap_or_else(|e| e.into_inner()).get(path).cloned() {
        return Ok(clip);
    }
    let clip = Clip::decode(path, files.read(path).map_err(|e| e.0)?)?;
    cache
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert(path.to_owned(), clip.clone());
    Ok(clip)
}

/// Pre-decoded clips for every sound variant in a sound group (so playback on the UI thread
/// never blocks on disk I/O or FLAC decoding).
fn preload_group_clips(
    files: &'static d2r_assets::gamefiles::GameFiles,
    bank: &Bank,
    name: &str,
) {
    let Ok(resolved) = bank.resolve(name) else {
        return;
    };
    let end = (resolved.base + resolved.count).min(bank.rows.len());
    for row in &bank.rows[resolved.base..end] {
        if !row.stream
            && let Some(path) = row.paths().into_iter().next()
        {
            let _ = cached_clip(files, &path);
        }
    }
}

struct PreparedCue {
    source: Source,
    spec: VoiceSpec,
    channel: String,
    matrix: Option<[f32; 4]>,
    priority: i64,
    looped: bool,
    /// duration: the row's sounds.txt `Duration` (ticks; 0: none). Not applied to map emitter cues.
    duration: i64,
}

impl PreparedCue {
    fn open_row(
        files: &'static d2r_assets::gamefiles::GameFiles,
        bank: &Bank,
        choice: tables::Choice,
        spatial: Option<([f32; 3], &Falloffs)>,
        force_loop: bool,
        emitter_priority: bool,
    ) -> Result<Self, String> {
        let row = &bank.rows[choice.row];
        let (gain, _) = bank.channel_gain(&row.channel)?;
        let path = row.paths().into_iter().next().ok_or("sound path missing")?;
        let looped = force_loop || row.looped;
        let (source, matrix) = if row.stream {
            let bytes = files
                .read(&path)
                .map_err(|e| format!("stream missing ({path}): {e}"))?;
            (
                Source::Stream(Box::new(Stream::open(&path, bytes, looped)?)),
                None,
            )
        } else {
            let clip = cached_clip(files, &path)?;
            let matrix = if !row.is_2d {
                if let Some((at, falloffs)) = spatial {
                    Some(
                        tables::voice_matrix_relative(
                            at,
                            falloffs,
                            row.falloff,
                            row.spread,
                            clip.source_channels,
                        )?
                        .0,
                    )
                } else {
                    None
                }
            } else {
                None
            };
            (Source::Clip(clip), matrix)
        };
        Ok(Self {
            source,
            matrix,
            channel: row.channel.clone(),
            priority: if emitter_priority {
                PRIORITY_EMITTER_POOL
            } else {
                row.priority
            },
            looped,
            // HOST POLICY: a host-forced loop (the bed) and map emitter cues keep their own lifetime.
            duration: if emitter_priority || (force_loop && !row.looped) { 0 } else { row.duration },
            spec: VoiceSpec {
                gain: (gain * f64::from(choice.volume) / 255.0) as f32,
                pitch_percent: choice.pitch_percent,
                fade_in_ticks: row.fade_in,
                fade_out_ticks: row.fade_out,
                looped,
                loop_start: 0,
                is_2d: row.is_2d,
                bus: None,
            },
        })
    }

    fn start(
        mut self,
        player: &mut ItemPlayer,
        mixer: &d2r_audio::mix::Shared,
    ) -> Option<u64> {
        self.spec.bus = player.bus_for(&self.channel);
        let mut m = mixer.lock().ok()?;
        let id = m.start_at_prio(self.source, self.spec, self.matrix, self.priority)?;
        // duration: a scheduled event row's `Duration` ends its voice (a looping event row included).
        m.set_duration(id, self.duration);
        Some(id)
    }
}

struct LiveEmitter {
    audio_id: String,
    rel: [f32; 3],
    delay: [f32; 2],
    voice: Option<u64>,
    deadline: Option<f64>,
}

struct PreparedStage {
    act: u8,
    files: &'static d2r_assets::gamefiles::GameFiles,
    catalog: Arc<AudioCatalog>,
    bed: Option<PreparedCue>,
    emitters: Vec<LiveEmitter>,
    selector: Selector,
    emitter_rng: u32,
}

impl PreparedStage {
    fn load(act: u8) -> Result<Self, String> {
        if !(1..=5).contains(&act) {
            return Err(format!("invalid character-select act {act}"));
        }
        let files = d2r_assets::gamefiles::active().ok_or("no installed files")?;
        let catalog = shared_catalog(files)?;
        let spec = &catalog.scenes[usize::from(act - 1)];
        let mut selector = Selector::new(1141, 0);

        // Pre-open the act's 2D streamed bed.
        let bed = selector
            .select(&catalog.bank, &spec.bed)
            .and_then(|choice| PreparedCue::open_row(files, &catalog.bank, choice, None, true, false))
            .map_err(|e| eprintln!("character stage Act {act}: {} withheld ({e})", spec.bed))
            .ok();

        // Pre-decode all event variants and in-range emitter variants off the UI thread.
        preload_group_clips(files, &catalog.bank, &spec.event);
        let mut emitters = Vec::new();
        for em in &spec.emitters {
            let Ok(rel) = emitter_relative(em.position, spec.listener) else {
                continue;
            };
            let dist = (rel[0] * rel[0] + rel[1] * rel[1] + rel[2] * rel[2]).sqrt();
            let Ok(resolved) = catalog.bank.resolve(&em.audio_id) else {
                continue;
            };
            let falloff = catalog.bank.rows[resolved.base].falloff;
            let Some(min) = catalog.falloffs.min_for(falloff) else {
                continue;
            };
            if dist > EMITTER_REJECT_FACTOR * min {
                continue;
            }
            preload_group_clips(files, &catalog.bank, &em.audio_id);
            emitters.push(LiveEmitter {
                audio_id: em.audio_id.clone(),
                rel,
                delay: em.delay,
                voice: None,
                deadline: None,
            });
        }

        Ok(Self {
            act,
            files,
            catalog,
            bed,
            emitters,
            selector,
            emitter_rng: EMITTER_SEED ^ u32::from(act),
        })
    }

    fn next_delay(&mut self, low: f32, high: f32) -> f64 {
        self.emitter_rng ^= self.emitter_rng << 13;
        self.emitter_rng ^= self.emitter_rng >> 17;
        self.emitter_rng ^= self.emitter_rng << 5;
        let u = (self.emitter_rng & 0x7f_ffff) as f32 * 1.192_092_9e-7;
        f64::from(u * (high - low) + low)
    }
}

#[derive(Default)]
pub struct CharacterSceneAudio {
    active_act: Option<u8>,
    age: f64,
    load: Option<mpsc::Receiver<Result<PreparedStage, String>>>,
    scene: Option<PreparedStage>,
    schedule: AmbientSchedule,
    bed_voice: Option<u64>,
    event_loop_voice: Option<u64>,
    one_shot_voices: Vec<u64>,
}

impl CharacterSceneAudio {
    /// Once per successfully shown frame, with the act (1..=5) of the actual stage shot.
    pub fn update(&mut self, act: Option<u8>, dt: f64, sounds: &mut ItemSounds) {
        let target = act.filter(|&a| (1..=5).contains(&a) && (a == 1 || all_acts_on()));
        if target != self.active_act {
            self.retire(sounds);
        }
        let Some(act) = target else {
            return;
        };
        let (Some(player), Some(mixer)) = (&mut sounds.player, &sounds.mixer) else {
            return;
        };
        if self.active_act.is_none() {
            self.active_act = Some(act);
            let (send, receive) = mpsc::channel();
            if std::thread::Builder::new()
                .name(format!("character stage audio act {act}"))
                .spawn(move || {
                    let _ = send.send(PreparedStage::load(act));
                })
                .is_ok()
            {
                self.load = Some(receive);
            }
        }
        if let Some(load) = &self.load {
            match load.try_recv() {
                Ok(Ok(scene)) if scene.act == act => {
                    self.scene = Some(scene);
                    self.load = None;
                }
                Ok(Ok(_)) => {
                    self.load = None;
                }
                Ok(Err(e)) => {
                    eprintln!("character stage Act {act} audio withheld ({e})");
                    self.load = None;
                }
                Err(mpsc::TryRecvError::Disconnected) => self.load = None,
                Err(mpsc::TryRecvError::Empty) => {}
            }
        }
        if let Some(scene) = &mut self.scene {
            if let Some(bed) = scene.bed.take() {
                self.bed_voice = bed.start(player, mixer);
            }

            let (event_loop_alive, live_emitters) = mixer
                .lock()
                .map(|m| {
                    let ev = self.event_loop_voice.is_some_and(|id| m.playing(id));
                    let ems: Vec<bool> = scene
                        .emitters
                        .iter()
                        .map(|e| e.voice.is_some_and(|id| m.playing(id)))
                        .collect();
                    (ev, ems)
                })
                .unwrap_or_else(|_| (false, vec![false; scene.emitters.len()]));

            if !event_loop_alive {
                self.event_loop_voice = None;
            }

            // Scheduled environment event (Act 1 wind loop; Acts 2-5 3D birds/rockfall/drums).
            let spec = &scene.catalog.scenes[usize::from(scene.act - 1)];
            let counter = (self.age * COUNTER_HZ) as u32;
            if !event_loop_alive
                && self.schedule.due(
                    counter,
                    Some(&spec.event),
                    spec.event_delay,
                    &mut scene.selector.lcg,
                )
            {
                let mut next_sched = self.schedule.clone();
                let mut next_rng = scene.selector.lcg;
                let pos = next_sched.accepted(counter, spec.event_delay, &mut next_rng);
                let spatial = Some(([pos[0] as f32, pos[1] as f32, 0.0], &scene.catalog.falloffs));
                if let Ok(choice) = scene.selector.select(&scene.catalog.bank, &spec.event)
                    && let Ok(cue) = PreparedCue::open_row(
                        scene.files,
                        &scene.catalog.bank,
                        choice,
                        spatial,
                        false,
                        false,
                    )
                {
                    let looped = cue.looped;
                    if let Some(id) = cue.start(player, mixer) {
                        if looped {
                            self.event_loop_voice = Some(id);
                        } else {
                            self.one_shot_voices.push(id);
                        }
                        self.schedule = next_sched;
                        scene.selector.lcg = next_rng;
                    }
                }
            }

            // Placed 3D AudioEmitterComponents (continuous loops + periodic one-shots).
            let age = self.age;
            let n_emitters = scene.emitters.len();
            for i in 0..n_emitters {
                if live_emitters[i] {
                    continue;
                }
                scene.emitters[i].voice = None;
                let [low, high] = scene.emitters[i].delay;
                let continuous = high <= 0.0;
                if !continuous {
                    match scene.emitters[i].deadline {
                        None => {
                            let wait = scene.next_delay(low, high);
                            scene.emitters[i].deadline = Some(age + wait);
                            continue;
                        }
                        Some(d) if age < d => continue,
                        Some(_) => {}
                    }
                } else if let Some(d) = scene.emitters[i].deadline
                    && age < d
                {
                    continue;
                }
                let audio_id = scene.emitters[i].audio_id.clone();
                let rel = scene.emitters[i].rel;
                let started = scene
                    .selector
                    .select(&scene.catalog.bank, &audio_id)
                    .and_then(|choice| {
                        PreparedCue::open_row(
                            scene.files,
                            &scene.catalog.bank,
                            choice,
                            Some((rel, &scene.catalog.falloffs)),
                            continuous,
                            true,
                        )
                    })
                    .ok()
                    .and_then(|cue| cue.start(player, mixer));
                if let Some(id) = started {
                    scene.emitters[i].voice = Some(id);
                    scene.emitters[i].deadline = None;
                } else {
                    scene.emitters[i].deadline = Some(age + 1.0);
                }
            }

            if let Ok(m) = mixer.lock() {
                self.one_shot_voices.retain(|&id| m.playing(id));
            }
        }
        self.age += dt.clamp(0.0, 0.1);
        if self.scene.is_some() {
            let _ = mixer.lock().map(|mut m| m.pump());
        }
    }

    pub fn retire(&mut self, sounds: &mut ItemSounds) {
        if self.active_act.is_some() {
            let mut ids = Vec::new();
            ids.push(self.bed_voice);
            ids.push(self.event_loop_voice);
            for &id in &self.one_shot_voices {
                ids.push(Some(id));
            }
            if let Some(scene) = &self.scene {
                for em in &scene.emitters {
                    ids.push(em.voice);
                }
            }
            cancel(sounds, ids);
            *self = Self::default();
        }
    }
}

fn cancel(sounds: &ItemSounds, ids: impl IntoIterator<Item = Option<u64>>) {
    if let Some(mut mixer) = sounds.mixer.as_ref().and_then(|m| m.lock().ok()) {
        for id in ids.into_iter().flatten() {
            mixer.cancel(id);
        }
    }
}

#[derive(Default)]
pub struct ClassSelectAudio {
    class: Option<u8>,
    voices: [Option<u64>; 3],
}

fn class_cue(row: &str) -> Option<(u8, bool)> {
    let name = row.strip_prefix("cursor_")?.strip_suffix("_hd")?;
    let (class, edge) = name.rsplit_once('_')?;
    let select = match edge {
        "select" => true,
        "deselect" => false,
        _ => return None,
    };
    let class = d2r_ui::frontend::CLASS_KEYS
        .iter()
        .position(|k| k.eq_ignore_ascii_case(class))?;
    Some((class as u8, select))
}

impl ClassSelectAudio {
    /// Process the actual post-input Create selection before generic layout dispatch.
    pub fn frame(
        &mut self,
        selected: Option<u8>,
        loop_row: Option<&str>,
        rows: impl IntoIterator<Item = String>,
        sounds: &mut ItemSounds,
    ) {
        let old = self.class;
        let changed = old != selected;
        if changed {
            self.retire(sounds);
            self.class = selected;
        }
        for row in rows {
            match class_cue(&row) {
                Some((class, select)) => {
                    let owner = if select { selected } else { old };
                    let slot = usize::from(select);
                    if changed
                        && selected.is_some()
                        && owner == Some(class)
                        && self.voices[slot].is_none()
                    {
                        self.voices[slot] = sounds.play_resolved_voice(&row);
                    }
                }
                None => sounds.play_resolved(&row),
            }
        }
        if changed && selected.is_some() {
            self.voices[2] = loop_row.and_then(|row| sounds.play_loop(row));
        }
    }

    pub fn retire(&mut self, sounds: &mut ItemSounds) {
        if self.class.is_some() {
            cancel(sounds, self.voices);
            *self = Self::default();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn world_to_local_handles_identity_and_act2_rotation() {
        // Act I identity environment box
        let loc1 = world_to_local([36.0, 0.5, 483.0], [0.0, 0.0, 490.0], [0.0, 0.0, 0.0, 1.0], [1.0; 3]).unwrap();
        assert!((loc1[0] - 36.0).abs() < 1e-4 && (loc1[2] - (-7.0)).abs() < 1e-4);
        // Act II Y-rotated environment box (SFX_act2_audio_environment)
        let loc2 = world_to_local(
            [66.0, 0.5, 110.0],
            [2.895062, 0.59482, 126.1603],
            [0.0, 0.190809, 0.0, 0.981627166],
            [1.0; 3],
        )
        .unwrap();
        assert!(
            (-150.0..=150.0).contains(&loc2[0])
                && (-50.0..=50.0).contains(&loc2[1])
                && (-150.0..=150.0).contains(&loc2[2]),
            "Act II listener must lie inside rotated box: {loc2:?}"
        );
    }

    #[test]
    fn all_five_character_select_acts_parse_and_load_from_installed_assets() {
        let files = d2r_assets::gamefiles::require();
        let catalog = shared_catalog(files).expect("all 5 front-end act scenes parse cleanly");
        let expected = [
            (1, "act1_scene_front_end", "event_fe_act_1_windloop_hd", 1000i64, 2usize),
            (2, "act2_scene_hd_front_end", "event_fe_act_2_birds_hd1", 500, 9),
            (3, "act3_scene_hd_front_end", "event_fe_act_3_birds_hd1", 500, 18),
            (4, "act4_scene_hd_front_end", "event_fe_act_4_hd1", 900, 1),
            (5, "act5_scene_hd_front_end", "event_fe_act_5_hd1", 900, 4),
        ];
        for (act, bed, event, delay, raw_emitters) in expected {
            let spec = &catalog.scenes[usize::from(act - 1)];
            assert_eq!(spec.bed, bed, "Act {act} bed");
            assert_eq!(spec.event, event, "Act {act} event");
            assert_eq!(spec.event_delay, delay, "Act {act} delay");
            assert_eq!(spec.emitters.len(), raw_emitters, "Act {act} raw emitters");
            let mut stage = PreparedStage::load(act).unwrap_or_else(|e| panic!("Act {act} load failed: {e}"));
            assert!(stage.bed.is_some(), "Act {act} bed stream must open");
            assert!(!stage.emitters.is_empty(), "Act {act} must have at least one in-range emitter");
            // Verify the bed stream and first in-range emitter open and start cleanly on a device-free mixer.
            let mut mixer = d2r_audio::mix::Mixer::new(48_000, [16, 32]);
            let bed = stage.bed.take().unwrap();
            let id = mixer
                .start_at_prio(bed.source, bed.spec, bed.matrix, bed.priority)
                .unwrap_or_else(|| panic!("Act {act} bed voice refused by mixer"));
            assert!(mixer.playing(id), "Act {act} bed must play");
            let em = &stage.emitters[0];
            let choice = stage.selector.select(&stage.catalog.bank, &em.audio_id).unwrap();
            let em_cue = PreparedCue::open_row(
                stage.files,
                &stage.catalog.bank,
                choice,
                Some((em.rel, &stage.catalog.falloffs)),
                em.delay[1] <= 0.0,
                true,
            )
            .unwrap_or_else(|e| panic!("Act {act} emitter {} open failed: {e}", em.audio_id));
            let em_id = mixer
                .start_at_prio(em_cue.source, em_cue.spec, em_cue.matrix, em_cue.priority)
                .unwrap_or_else(|| panic!("Act {act} emitter {} refused by mixer", em.audio_id));
            assert!(mixer.playing(em_id), "Act {act} emitter must play");
            let mut buf = vec![0.0f32; 48_000];
            mixer.pump();
            mixer.render(&mut buf, 2);
            let peak = buf.iter().fold(0.0f32, |a, &b| a.max(b.abs()));
            assert!(peak > 0.0, "Act {act} mixed silence (peak=0)");
            assert!(mixer.cancel(id), "Act {act} bed must cancel cleanly");
            assert!(mixer.cancel(em_id), "Act {act} emitter must cancel cleanly");
        }
    }

    /// For every class, an immediate switch to the
    /// next class and an exit of the Create menu (no class) retire the outgoing class's select voice and its
    /// `CharSel_Selected` loop (Necromancer, Sorceress) before the next frame mixes, the looped Warlock select voice
    /// included, while an unrelated menu loop keeps playing. Installed sounds.txt rows, CPU mixer only.
    #[cfg(all(windows, feature = "world"))]
    #[test]
    #[ignore = "installed sounds.txt and class-select voices (D2R_GAME_FILES)"]
    fn class_switch_and_menu_exit_retire_every_class_voice() {
        let (mut sounds, mixer) = crate::item_sounds::whirlwind_fixture::memory_audio();
        let fire = sounds.play_loop("char_select_fe_fire_loop_hd").expect("an unrelated menu loop starts");
        let keys = d2r_ui::frontend::CLASS_KEYS;
        let edge = |class: u8, edge: &str| format!("cursor_{}_{edge}_hd", keys[usize::from(class)].to_ascii_lowercase());
        let looped = |class: u8| {
            let mut create = d2r_ui::frontend::character_create::CharacterCreate::default();
            create.class = Some(class);
            create.selected_loop()
        };
        let live = |voices: [Option<u64>; 3]| {
            let m = mixer.lock().unwrap();
            voices.into_iter().flatten().filter(|&v| m.playing(v)).count()
        };
        let mut audio = ClassSelectAudio::default();
        let n = keys.len() as u8;
        for class in 0..n {
            // Select `class` from the menu without a class.
            audio.frame(Some(class), looped(class), [edge(class, "select")], &mut sounds);
            let first = audio.voices;
            assert!(first[1].is_some(), "{}: select voice", keys[usize::from(class)]);
            assert_eq!(first[2].is_some(), looped(class).is_some(), "{}: selected loop", keys[usize::from(class)]);
            assert_eq!(live(first), first.iter().flatten().count(), "{}: class voices play", keys[usize::from(class)]);
            // Immediate switch to the next class: the outgoing voices stop now, the incoming ones start.
            let next = (class + 1) % n;
            audio.frame(Some(next), looped(next), [edge(class, "deselect"), edge(next, "select")], &mut sounds);
            assert_eq!(live([first[1], first[2], None]), 0, "{} -> {}: outgoing select voice and loop retired", keys[usize::from(class)], keys[usize::from(next)]);
            assert!(audio.voices[1].is_some_and(|v| mixer.lock().unwrap().playing(v)), "{}: incoming select voice", keys[usize::from(next)]);
            // Exit the Create menu: no class.
            let second = audio.voices;
            audio.frame(None, None, std::iter::empty::<String>(), &mut sounds);
            assert_eq!(live(second), 0, "{}: menu exit retires every class voice", keys[usize::from(next)]);
            assert_eq!(audio.voices, [None; 3]);
            assert!(mixer.lock().unwrap().playing(fire), "the unrelated menu loop keeps playing");
        }
        let mut m = mixer.lock().unwrap();
        m.pull(4_800).unwrap();
        assert!(m.playing(fire), "the menu loop still plays after a mixed block");
    }
}
