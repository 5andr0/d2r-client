//! music: level music in the map viewer (a child of `audio`: it uses that module's `Audio`).
//!
//! Per audio tick: the options sliders and the pause flag go to the mixer (live); the level under the
//! player (or the test script) picks its environment's song ([`d2r_audio::music`]); a new song
//! cross-fades (old `Fade Out`, new `Fade In`, 5.0 s each, HYPOTHESIS overlap), the same song keeps
//! playing. The song streams from the installed file on disk (the engine's media cache, or the GameFiles
//! mirror path when the mirror is on; no in-memory copy of the file, about one second decoded ahead);
//! when neither serves it, the compressed file is read into memory instead (logged WARNING).
//!
//! Director rules ([`music::Director::tick`], `D2R_MUSIC_RULES=0` off) start a new
//! song 75 ticks (3 s) after the level change, no fade-in from silence, a returning song resumes at
//! its stored `Block` offset, quest stingers stop the music and the song returns at their block.
//!
//! For [`music::TerrorZone`], the host's Terror Zone switch
//! ([`music::set_terror_zone`], set from the viewer's Terror Zone look, key T) stands for "the player's
//! level is terrorized": entering plays `desecrated_enter` once and lays environment 75 over the level
//! (song `music_desecrated`), leaving removes it (the level's song returns at its stored offset).
//!
//! Switches: `D2R_MUSIC=0` no level music. Test hooks `D2R_MUSIC_SCRIPT=<s>:<level>,...`
//! (sim seconds : levels.txt Id, e.g. `0:1,15:40` = Rogue Encampment, at 15 s Lut Gholein) replaces
//! the level under the player for the music only; `D2R_MUSIC_STINGER=<s>:<event>,...` (e.g.
//! `5:den`, events of [`music::STINGERS`]) requests a quest stinger (the viewer has no quest events).
use super::*;
use d2r_audio::music as music;
use std::path::PathBuf;
use std::sync::mpsc::Receiver;

enum MusicSource {
    File(PathBuf),
    Bytes(Vec<u8>),
}

/// A song or stinger whose file is being made ready.
struct Fetch {
    song: String,
    track: music::Track,
    rx: Receiver<Option<MusicSource>>,
    asked: f64,
    /// File frame to start at (Block resume).
    offset: u64,
    fade_in: bool,
    stinger: bool,
}

enum DiabloIntro {
    Queued(f64),
    Voice(u64),
}

pub(super) struct Music {
    on: bool,
    /// Original director rules (`D2R_MUSIC_RULES`, default on).
    rules: bool,
    dir: music::Director,
    fetch: Option<Fetch>,
    sting: Option<Fetch>,
    script: Vec<(f64, i64)>,
    /// Test hook: (sim s, stinger) requests, in time order; fired ones are removed.
    stingers: Vec<(f64, &'static music::StingerSpec)>,
    tracks: HashMap<String, Result<music::Track, String>>,
    level: Option<i64>,
    /// Terror Zone flag (original edge rule).
    terror: music::TerrorZone,
    /// (sound, music, paused) last applied to the mixer.
    applied: Option<(u8, u8, bool)>,
    /// vocal: per registry unit, its started voices of the death stop group (column, voice).
    vocals: HashMap<u64, Vec<(&'static str, u64)>>,
    avatar: AvatarId,
    /// Only the avatar entrance owns this deadline or mixer reservation.
    diablo_intro: Option<DiabloIntro>,
}

impl Music {
    pub(super) fn new() -> Self {
        let on = music::music_enabled();
        let rules = music::rules_enabled();
        let script = std::env::var("D2R_MUSIC_SCRIPT").ok().map(|s| parse_script(&s)).unwrap_or_default();
        let stingers = std::env::var("D2R_MUSIC_STINGER").ok().map(|s| parse_stingers(&s)).unwrap_or_default();
        if !on {
            println!("906 music off ({}=0): no level music; Sound / Music sliders and pause still apply", music::ENV_SWITCH);
        } else {
            println!(
                "906 music on: levels.txt SoundEnv -> soundenviron.txt Song -> sounds.txt Redirect (HD), streamed from the installed file; song change = cross-fade Fade Out / Fade In {:.1} s (ticks / 25 Hz; linear curve HYPOTHESIS); same song kept; {}; Terror Zone: switch -> env 75 overlay + desecrated_enter; {}=0 off",
                music::fade_seconds(125),
                if rules {
                    "music transitions enabled: new song 75 ticks after the level change, no fade-in from silence, Block resume every 125 ticks, quest stingers (D2R_MUSIC_RULES=0 off)"
                } else {
                    "original director rules OFF (D2R_MUSIC_RULES=0): immediate change, every song from its start with Fade In"
                },
                music::ENV_SWITCH
            );
        }
        if !script.is_empty() {
            println!("906 music test script (D2R_MUSIC_SCRIPT): {script:?} (sim s, level id) replaces the player's level for the music");
        }
        if !stingers.is_empty() {
            println!("906 music stinger script (D2R_MUSIC_STINGER): {:?} (sim s, event)", stingers.iter().map(|(t, s)| (*t, s.event)).collect::<Vec<_>>());
        }
        Music { on, rules, dir: music::Director::default(), fetch: None, sting: None, script, stingers, tracks: HashMap::new(), level: None, terror: Default::default(), applied: None, vocals: HashMap::new(), avatar: AvatarId::Sorceress, diablo_intro: None }
    }
    #[cfg(test)]
    pub(super) fn set_script(&mut self, script: Vec<(f64, i64)>) {
        self.script = script;
    }
    #[cfg(test)]
    pub(super) fn set_stingers(&mut self, s: &str) {
        self.stingers = parse_stingers(s);
    }
}

/// `0:1,15:40` -> [(0, 1), (15, 40)], sorted by time; bad entries are skipped (logged).
fn parse_script(s: &str) -> Vec<(f64, i64)> {
    let mut out = Vec::new();
    for part in s.split(',').map(str::trim).filter(|p| !p.is_empty()) {
        match part.split_once(':').and_then(|(t, l)| Some((t.trim().parse::<f64>().ok()?, l.trim().parse::<i64>().ok()?))) {
            Some(e) => out.push(e),
            None => println!("906 music script entry {part:?} is not <seconds>:<level id> (skipped)"),
        }
    }
    out.sort_by(|a, b| a.0.total_cmp(&b.0));
    out
}

/// `5:den,40:baal` -> [(5, den), (40, baal)], sorted by time; unknown events are skipped (logged).
fn parse_stingers(s: &str) -> Vec<(f64, &'static music::StingerSpec)> {
    let mut out = Vec::new();
    for part in s.split(',').map(str::trim).filter(|p| !p.is_empty()) {
        match part.split_once(':').and_then(|(t, e)| Some((t.trim().parse::<f64>().ok()?, music::stinger(e.trim())?))) {
            Some(e) => out.push(e),
            None => println!(
                "906 music stinger entry {part:?} is not <seconds>:<event> with event one of {:?} (skipped)",
                music::STINGERS.iter().map(|s| s.event).collect::<Vec<_>>()
            ),
        }
    }
    out.sort_by(|a, b| a.0.total_cmp(&b.0));
    out
}

/// The Options sliders and the pause onto the mixer, unless
/// another program hosts this sound (`host`: the class gains and the pause hold stay the host's). ZIP 6: the
/// client's Bestiary page runs this sound paused, and the hold it wrote on the client's own mixer stayed set after the
/// page closed. Every gameplay sound (items, objects, units) then stopped for the session; only the menu clicks (Ui
/// class, not held) played. Off switch `D2R_HOSTED_HOLD=0` (the hosted sound writes them, as in ZIP 6).
/// `false`: the mixer was left to the host.
fn mixer_settings(m: &mut Mixer, now: (u8, u8, bool), hosted: bool) -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    let on = *ON.get_or_init(|| std::env::var("D2R_HOSTED_HOLD").map(|v| v.trim() != "0").unwrap_or(true));
    if hosted && on {
        return false;
    }
    let (sound, music) = music::class_gains(now.0, now.1);
    m.set_class_gains(sound, music);
    m.hold_sound = now.2;
    true
}

#[cfg(test)]
mod hosted_hold_tests {
    use super::*;

    /// ZIP 6: the client's Bestiary page ticks this sound paused on the client's mixer. The hosted settings leave
    /// the client's hold and gains alone, so the client's gameplay sounds play on after the page; the viewer's own
    /// (unhosted) pause still holds them.
    #[test]
    fn a_hosted_paused_sound_does_not_hold_the_hosts_mixer() {
        let mut m = Mixer::new(48_000, [8, 40]);
        assert!(!mixer_settings(&mut m, (100, 100, true), true), "hosted: the mixer is the host's");
        assert!(!m.hold_sound, "the client's gameplay sounds stay audible after the Bestiary page");
        assert!(mixer_settings(&mut m, (100, 100, true), false));
        assert!(m.hold_sound, "the viewer's own pause menu still holds Sound-class voices");
        assert!(mixer_settings(&mut m, (100, 100, false), false));
        assert!(!m.hold_sound);
    }
}

impl Music {
    /// bug 3 tests: the level whose song is selected.
    #[cfg(test)]
    pub(super) fn level(&self) -> Option<i64> {
        self.level
    }

    /// town-music-cut test hook: the song's mixer voice.
    #[cfg(test)]
    pub(super) fn voice(&self) -> Option<u64> {
        self.dir.voice()
    }
}

/// The mixer as the director sees it.
struct MixVoices<'a>(&'a Mixer);
impl music::Voices for MixVoices<'_> {
    fn playing(&self, v: u64) -> bool {
        self.0.playing(v)
    }
    fn position(&self, v: u64) -> Option<u64> {
        self.0.file_position(v)
    }
}

impl Audio {
    /// music per tick (after the level ambience).
    pub(super) fn music_tick(&mut self, at: [f32; 3]) {
        self.music_mixer_settings();
        // Live on / off (Options Viewer tab "Music", `music::set_music_enabled`).
        let on = music::music_enabled();
        if on != self.music.on {
            self.music.on = on;
            self.music.fetch = None;
            self.music.sting = None;
            self.music.level = None;
            if let Some((event, Some(voice))) = self.music.dir.stinger_active() {
                if let Ok(mut m) = self.mixer.lock() {
                    m.stop(voice);
                }
                println!("906 music live off: stinger {event} voice {voice} fades out");
            }
            match self.music.dir.clear() {
                Some((song, voice)) if !on => {
                    if let Ok(mut m) = self.mixer.lock() {
                        m.stop(voice);
                    }
                    println!("906 music live off frame {} t {:.3}s: {song} voice {voice} fades out (Fade Out)", self.ticks, self.time);
                }
                _ => println!("906 music live {} frame {} t {:.3}s", if on { "on: the area's song starts" } else { "off" }, self.ticks, self.time),
            }
        }
        // On Terror Zone entry, play the cue once and apply environment 75.
        match self.music.terror.step(music::terror_zone()) {
            Some(music::TerrorEdge::Entered) => {
                println!(
                    "906 music frame {} t {:.3}s Terror Zone entered: {} once (2D, no unit), soundenviron {} laid over the level (the viewer uses the Terror Zone switch for a terrorized level)",
                    self.ticks,
                    self.time,
                    music::TERROR_ENTER_SOUND,
                    music::TERROR_ENV
                );
                self.play("terror", music::TERROR_ENTER_SOUND);
                self.music.level = None;
            }
            Some(music::TerrorEdge::Left) => {
                println!("906 music frame {} t {:.3}s Terror Zone left: overlay removed, the level's own song returns", self.ticks, self.time);
                self.music.level = None;
            }
            None => {}
        }
        // Game requests can arrive between the last area tick and disconnect,
        // including while music is disabled. They belong to the departing game.
        if matches!(self.host_area, Some(None)) {
            let _ = music::take_stinger_requests();
            self.music.stingers.clear();
        }
        if !on {
            return;
        }
        // when the connected client leaves the world (`host_area_tick(_, _, None)`), immediately
        // fade out any playing level music / stinger and drop pending fetches so lobby / disconnect never leaks
        // stale area music (`bestiary::area_sound` single-tick contract).
        if matches!(self.host_area, Some(None)) {
            self.music.fetch = None;
            self.music.sting = None;
            self.music.level = None;
            if let Some((event, Some(voice))) = self.music.dir.stinger_active() {
                if let Ok(mut m) = self.mixer.lock() {
                    m.stop(voice);
                }
                println!("906 music host leave: stinger {event} voice {voice} fades out");
            }
            if let Some((song, voice)) = self.music.dir.clear() {
                if let Ok(mut m) = self.mixer.lock() {
                    m.stop(voice);
                }
                println!("906 music host leave frame {} t {:.3}s: {song} voice {voice} fades out (Fade Out)", self.ticks, self.time);
            }
            return;
        }
        let level = match self.music.script.iter().rev().find(|(t, _)| *t <= self.time) {
            Some(&(_, l)) => Some(l),
            None if !self.music.script.is_empty() => None,
            None => self.area_for(at),
        };
        let want = match level {
            None => None,
            Some(l) => match music::level_song(&self.levels, &self.envs, l, self.music.terror.overlay()) {
                Ok(s) => {
                    if self.music.level != Some(l) {
                        println!(
                            "906 music frame {} t {:.3}s level {} {:?} act {} (levels.txt line {}) SoundEnv {} {} (soundenviron.txt line {}){} Song {:?}",
                            self.ticks,
                            self.time,
                            s.level,
                            s.level_name,
                            s.act,
                            s.levels_line,
                            s.env,
                            s.env_handle,
                            s.soundenviron_line,
                            s.inherited.map(|o| format!(" + Terror Zone overlay {o}")).unwrap_or_default(),
                            s.song
                        );
                    }
                    Some(s.song)
                }
                Err(e) => {
                    if self.music.level != Some(l) {
                        println!("906 music level {l}: {e} (song kept)");
                    }
                    None
                }
            },
        };
        if level.is_some() {
            self.music.level = level;
        }
        let want = want.as_ref().map(|s| s.as_deref());
        let mut changes = Vec::new();
        if self.music.rules {
            // 25 Hz director counter from the sim clock (the original's sound tick, HYPOTHESIS rate).
            let now = (self.time * COUNTER_HZ).floor().max(0.0) as u64;
            let Ok(m) = self.mixer.lock() else { return };
            // Game-side requests (kill seams, `music::request_stinger`) join the test script now.
            for spec in music::take_stinger_requests() {
                println!("906 music stinger {} requested by the game side (music::request_stinger)", spec.event);
                let at = self.music.stingers.partition_point(|(t, _)| *t <= self.time);
                self.music.stingers.insert(at, (self.time, spec));
            }
            while self.music.stingers.first().is_some_and(|(t, _)| *t <= self.time) {
                let (_, spec) = self.music.stingers.remove(0);
                println!(
                    "906 music stinger {} requested frame {} t {:.3}s tick {now}: sound {:?} delay {} duration {} ticks, level song returns at Block {}; hero voice line not played (viewer)",
                    spec.event, self.ticks, self.time, spec.sound, spec.delay, spec.duration, spec.block
                );
                self.music.fetch = None;
                self.music.sting = None;
                changes.push(self.music.dir.request_stinger(spec, now, &MixVoices(&m)));
            }
            changes.push(self.music.dir.tick(now, level, want, &MixVoices(&m)));
        } else {
            changes.push(self.music.dir.want(want));
        }
        for change in changes {
            if change.start.is_some() {
                // A fetch for an older song is dropped (its thread ends on its own).
                self.music.fetch = None;
                if self.music.dir.stinger_active().is_none() {
                    self.music.sting = None;
                }
            }
            for (song, voice) in change.stop {
                if let Ok(mut m) = self.mixer.lock() {
                    m.stop(voice);
                }
                println!("906 music stop frame {} t {:.3}s {song} voice {voice} (Fade Out)", self.ticks, self.time);
            }
            if let Some(song) = change.start {
                self.music_fetch(song, change.offset, change.fade_in, false);
            }
            if let Some(sound) = change.stinger {
                self.music_fetch(sound, 0, true, true);
            }
        }
        self.music_ready(false);
        self.music_ready(true);
    }

    /// Options sliders and pause to the mixer when they changed (live for playing voices).
    fn music_mixer_settings(&mut self) {
        let now = (music::sound_volume(), music::music_volume(), music::paused());
        if self.music.applied == Some(now) {
            return;
        }
        if let Ok(mut m) = self.mixer.lock() {
            mixer_settings(&mut m, now, super::hosted());
        }
        if self.music.applied.is_some() || now != (music::DEFAULT_VOLUME, music::DEFAULT_VOLUME, false) {
            println!(
                "906 music frame {} options Sound {} Music {} paused {} -> gains sound {:.2} music {:.4}, other voices {} (Sound = master over every voice, Music under it: SOURCE slider tooltips; linear value/100 HYPOTHESIS; pause holds non-music voices HYPOTHESIS)",
                self.ticks,
                now.0,
                now.1,
                now.2,
                music::class_gains(now.0, now.1).0,
                music::class_gains(now.0, now.1).1,
                if now.2 { "held" } else { "playing" }
            );
        }
        self.music.applied = Some(now);
    }

    /// Resolve the song and make its file ready (GameFiles mirror on a helper thread: a first use
    /// extracts it from the storage without stalling the frame).
    fn music_fetch(&mut self, song: String, offset: u64, fade_in: bool, stinger: bool) {
        let t = self.music.tracks.entry(song.clone()).or_insert_with(|| music::track(&self.bank, &song)).clone();
        let t = match t {
            Ok(t) => t,
            Err(e) => {
                println!("906 music {song}: {e} (silent)");
                self.music_started(stinger, None, [-1; 3]);
                return;
            }
        };
        let rel = t.row.paths()[0].clone();
        let (tx, rx) = std::sync::mpsc::channel();
        // audio-followups 2026-12-11: the GameFiles disk mirror is off by default (in-memory storage reads), which
        // read each whole song (about 43 MB of FLAC) into memory: 86 MB resident during a cross-fade. A FLAC song now
        // streams from the engine's media cache instead (`d2r_cinema::source::locate`: extracted once in
        // pieces, checked, then read from disk as it plays; the jukebox and the movies use the same cache). The
        // mirror path is kept when the mirror is on.
        let mirror = d2r_assets::gamefiles::active().filter(|_| d2r_assets::gamefiles::mirror_enabled());
        match (mirror, d2r_assets::gamefiles::active()) {
            (Some(gf), _) => {
                std::thread::spawn(move || {
                    let _ = tx.send(gf.ensure(&rel).map(MusicSource::File));
                });
            }
            (None, _) if d2r_cinema::source::is_media(&rel) => {
                std::thread::spawn(move || {
                    let out = match d2r_cinema::source::locate(&rel) {
                        Ok(d2r_cinema::source::Bytes::File(p)) => Some(MusicSource::File(p)),
                        Ok(d2r_cinema::source::Bytes::Memory(b)) => Some(MusicSource::Bytes(b.to_vec())),
                        Err(e) => {
                            println!("906 music {rel}: media cache: {e} (read into memory instead)");
                            d2r_assets::gamefiles::active().and_then(|gf| gf.read(&rel).ok()).map(MusicSource::Bytes)
                        }
                    };
                    let _ = tx.send(out);
                });
            }
            (None, Some(gf)) => {
                std::thread::spawn(move || {
                    let _ = tx.send(gf.read(&rel).ok().map(MusicSource::Bytes));
                });
            }
            (None, None) => {
                let _ = tx.send(None);
            }
        }
        let f = Fetch { song, track: t, rx, asked: self.time, offset, fade_in, stinger };
        if stinger {
            self.music.sting = Some(f);
        } else {
            self.music.fetch = Some(f);
        }
    }

    fn music_started(&mut self, stinger: bool, voice: Option<u64>, blocks: [i64; 3]) {
        if stinger {
            self.music.dir.stinger_started(voice);
        } else {
            self.music.dir.started(voice, blocks);
        }
    }

    /// Start the fetched song (or stinger) once its file is ready.
    fn music_ready(&mut self, stinger: bool) {
        let slot = if stinger { &self.music.sting } else { &self.music.fetch };
        let Some(Fetch { rx, .. }) = slot else { return };
        // Sim-time output (capture WAV, OFFLINE recorder): sim time does not follow the wall clock, so
        // the song waits for its file here and starts on the change tick (deterministic renders).
        // Live output: polled, the frame never waits for a first extraction.
        let sim_time = matches!(self.sink, Sink::Capture(..)) || rec::audio_wanted() == Some(true);
        let file = if sim_time {
            rx.recv().ok().flatten()
        } else {
            match rx.try_recv() {
                Ok(f) => f,
                Err(std::sync::mpsc::TryRecvError::Empty) => return,
                Err(std::sync::mpsc::TryRecvError::Disconnected) => None,
            }
        };
        let Fetch { song, track: t, asked, offset, fade_in, .. } = if stinger { self.music.sting.take() } else { self.music.fetch.take() }.expect("fetch present");
        if stinger && self.music.dir.stinger_active().is_none() {
            // The stinger window already ended while its file was loading; never play it over returning music.
            return;
        }
        let row = &t.row;
        let [hd, _] = row.paths();
        let open = |offset: u64| match &file {
            Some(MusicSource::File(p)) => Stream::open_file_at(&hd, p, row.looped, offset).map(|s| (s, format!("streamed from {}", p.display()))),
            Some(MusicSource::Bytes(b)) => {
                let mb = b.len() as f64 / 1048576.0;
                Stream::open_at(&hd, b.clone(), row.looped, offset).map(|s| (s, format!("streamed from native CASC in memory ({mb:.1} MB)")))
            }
            None => {
                let mut found = Err(format!("no installed file {:?}", row.paths()));
                for p in row.paths() {
                    if let Ok(b) = (self.read)(&p) {
                        let mb = b.len() as f64 / 1048576.0;
                        found = Stream::open_at(&p, b, row.looped, offset).map(|s| (s, format!("WARNING no GameFiles mirror: compressed file {mb:.1} MB read into memory")));
                        break;
                    }
                }
                found
            }
        };
        let (stream, offset) = match open(offset) {
            Err(e) if offset > 0 => {
                println!("906 music WARNING {song}: start at Block offset {offset} failed ({e}); starting at frame 0");
                (open(0), 0)
            }
            r => (r, offset),
        };
        let (s, how) = match stream {
            Ok(x) => x,
            Err(e) => {
                println!("906 music {song} -> {}: {e} (silent)", row.sound);
                self.music_started(stinger, None, [-1; 3]);
                return;
            }
        };
        let (chain_gain, chain) = match self.bank.channel_gain(&row.channel) {
            Ok(g) => g,
            Err(e) => {
                println!("906 music {song} -> {}: {e} (silent)", row.sound);
                self.music_started(stinger, None, [-1; 3]);
                return;
            }
        };
        let gain = chain_gain * t.volume as f64 / 255.0;
        let bus = self.bus_for(&row.channel);
        let (rate, channels) = (s.rate, s.source_channels);
        let spec = VoiceSpec {
            gain: gain as f32,
            pitch_percent: t.pitch_percent,
            fade_in_ticks: if fade_in { row.fade_in } else { 0 },
            fade_out_ticks: row.fade_out,
            looped: row.looped,
            loop_start: 0,
            is_2d: row.is_2d,
            bus,
        };
        let id = self.mixer.lock().ok().and_then(|mut m| m.start(Source::Stream(Box::new(s)), spec));
        self.music_started(stinger, id, row.blocks);
        println!(
            "906 music {} frame {} t {:.3}s {} file {hd} ({rate} Hz {channels} ch, {how}{}) at frame {offset} (Block {:?}) sounds.txt line {} channel {} ({}) vol {} gain {gain:.4} loop {} fade in {} / out {} ticks = {:.1} / {:.1} s voice {id:?}",
            if stinger { "stinger start" } else { "start" },
            self.ticks,
            self.time,
            t.chain.join(" -> "),
            if self.time - asked > 0.05 { format!(", ready {:.2} s after the change", self.time - asked) } else { String::new() },
            row.blocks,
            row.line,
            row.channel,
            chain.join(" > "),
            t.volume,
            row.looped,
            if fade_in { row.fade_in } else { 0 },
            row.fade_out,
            music::fade_seconds(if fade_in { row.fade_in } else { 0 }),
            music::fade_seconds(row.fade_out)
        );
    }
}

// ---------------------------------------------------------------------------------------------------------------
// Monster vocals on spawn, death and Diablo's entrance.
// ---------------------------------------------------------------------------------------------------------------

/// `D2R_AUDIO_INIT=0`: no monsounds `Init` when a unit is added.
fn init_switch() -> bool {
    !std::env::var("D2R_AUDIO_INIT").is_ok_and(|v| v == "0")
}

/// `D2R_AUDIO_DEATH_STOP=0`: a dying monster's vocal voices play out.
fn death_stop_switch() -> bool {
    !std::env::var("D2R_AUDIO_DEATH_STOP").is_ok_and(|v| v == "0")
}

/// `D2R_AUDIO_NEUTRAL=0`: sound's earlier neutral pass (modes neutral and walk only; any unit's playing
/// neutral voice ends the pass; a unit's stamps start at its first event).
fn neutral_switch() -> bool {
    !std::env::var("D2R_AUDIO_NEUTRAL").is_ok_and(|v| v == "0")
}

/// Allow `Neutral` in neutral, walk and run modes (1, 2, 15), plus Skill1 for vulture1
/// and Skill4 for batdemon1. See MonSounds.txt in the [D2R Data Guide](https://d2r-gimli.github.io/D2R_DataGuide/).
/// Using monstats `BaseId` for the two exceptions is an assumption. The viewer currently
/// spawns neither monster and has no Skill4 clip.
pub(super) fn neutral_mode(clip: &str, base: impl FnOnce() -> Option<String>) -> bool {
    if !neutral_switch() {
        return matches!(clip, "neutral" | "walk");
    }
    match clip {
        "neutral" | "walk" | "run" => true,
        "skill1" => base().as_deref() == Some("vulture1"),
        "skill4" => base().as_deref() == Some("batdemon1"),
        _ => false,
    }
}

/// What the neutral pass does with a unit whose neutral voice may still play.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum NeutralBusy {
    /// No voice in the way.
    Free,
    /// Skip only the unit already playing its neutral voice.
    Unit,
    /// End the pass (`D2R_AUDIO_NEUTRAL=0`: sound's earlier rule, any unit's neutral voice).
    Pass,
}

/// `D2R_DIABLO_VOICE=0`: no "Diablo appears" voice at the avatar switch.
fn diablo_voice_switch() -> bool {
    !std::env::var("D2R_DIABLO_VOICE").is_ok_and(|v| v == "0")
}

/// At death, stop voices started from these eleven monsounds columns. Leave Attack2,
/// Weapon2, DeathSound and footsteps alone. The viewer tracks the column at playback
/// start. Whether the game matches the starting row instead remains uncertain.
pub(super) const DEATH_STOP_COLUMNS: [&str; 11] = ["Attack1", "Weapon1", "HitSound", "Skill1", "Skill2", "Skill3", "Skill4", "Neutral", "Init", "Taunt", "Flee"];

/// The event text sound gives each monsounds start (`play_with`), and the column it stands for. The CPU test
/// `vocal_markers_follow_audio` checks that audio.rs still writes these texts.
const VOCAL_MARKERS: [(&str, &str); 11] = [
    (" attack voice (cat 3, Att1Prb ", "Attack1"),
    (" weapon (cat 2, Wea1Vol ", "Weapon1"),
    (" HitSound (HitDelay ", "HitSound"),
    (" Skill1 (mode entry)", "Skill1"),
    (" Skill2 (mode entry)", "Skill2"),
    (" Skill3 (mode entry)", "Skill3"),
    (" Skill4 (mode entry)", "Skill4"),
    (" neutral (NeuTime ", "Neutral"),
    (" Init (unit added)", "Init"),
    (" Taunt (AI pre-action)", "Taunt"),
    (" Flee (flee decision", "Flee"),
];

/// The death stop group column of a sound start, from its event text (None: not in the group).
pub(super) fn vocal_column(event: &str) -> Option<&'static str> {
    VOCAL_MARKERS.iter().find(|(m, _)| event.contains(m)).map(|(_, c)| *c)
}

/// For `diablo appears` (missiles.txt row 372), play `monster_diablo_taunt_1` without
/// a position at missile frame 50 and start the screen shake at frame 150.
pub(super) const DIABLO_APPEARS_VOICE: &str = "monster_diablo_taunt_1";
pub(super) const DIABLO_APPEARS_VOICE_FRAME: u32 = 50;
pub(super) const DIABLO_APPEARS_SHAKE_FRAME: u32 = 150;
/// Milliseconds per missile frame (25 Hz game frames: HYPOTHESIS, the same one camera's 6000 ms lead-in uses).
const MISSILE_FRAME_MS: u32 = 40;

/// The voice's delay after the switch, given the shake's: the source keeps the voice 100 frames (4000 ms) before
/// the shake. With the source lead-in (6000 ms) that is the source frame 50 (2000 ms). With the shake in the switch
/// frame, the host starts the voice in that same frame because the voice cannot precede the switch.
/// The delay therefore clamps to zero when the shake occurs less than 100 frames after the switch.
pub(super) fn diablo_voice_delay_ms(shake_ms: u32) -> u32 {
    shake_ms.saturating_sub((DIABLO_APPEARS_SHAKE_FRAME - DIABLO_APPEARS_VOICE_FRAME) * MISSILE_FRAME_MS)
}

impl Audio {
    /// The busy test of the neutral pass for unit `id` ([`NeutralBusy`]).
    pub(super) fn neutral_busy(&self, id: u64) -> NeutralBusy {
        let Ok(m) = self.mixer.lock() else { return NeutralBusy::Pass };
        if !neutral_switch() {
            return if self.units.values().filter_map(|u| u.neutral_voice).any(|v| m.playing(v)) { NeutralBusy::Pass } else { NeutralBusy::Free };
        }
        match self.units.get(&id).and_then(|u| u.neutral_voice) {
            Some(v) if m.playing(v) || m.pending(v) => NeutralBusy::Unit,
            _ => NeutralBusy::Free,
        }
    }

    /// A unit's monstats `BaseId` (the neutral mode exceptions).
    pub(super) fn neutral_base(&self, monstats: &str) -> Option<String> {
        let (ms, _) = self.mon_tables.as_ref()?.as_ref()?;
        ms.rows.iter().find(|r| ms.get(r, "Id").eq_ignore_ascii_case(monstats)).map(|r| ms.get(r, "BaseId").to_owned())
    }

    /// Remember a started voice of a registry unit that belongs to the death
    /// stop group (finished voices of the unit leave the list).
    pub(super) fn vocal(&mut self, event: &str, unit: Option<u64>, voice: Option<u64>) {
        let (Some(id), Some(v)) = (unit, voice) else { return };
        let Some(column) = vocal_column(event) else { return };
        let list = self.music.vocals.entry(id).or_default();
        if let Ok(m) = self.mixer.lock() {
            list.retain(|(_, x)| m.playing(*x) || m.pending(*x));
        }
        if !list.iter().any(|(_, x)| *x == v) {
            list.push((column, v));
        }
    }

    /// The unit left the registry; its voices play out.
    pub(super) fn removed(&mut self, id: u64) {
        self.music.vocals.remove(&id);
    }

    /// `Spawned` fires once for a live unit before its first vocal. Play the effective monsounds
    /// `Init` at the unit if present, then update its vocal time and the global neutral delay
    /// (`random(61) + 30`). Looping rows such as `mephisto_loop` last until death.
    /// Additional eligibility flags and whether both spawn and entry into view trigger `Init`
    /// remain uncertain. None of the enabled monster kinds currently has an `Init` cue.
    ///
    /// Assume both last-action and last-vocal times start unset, so a new unit can vocalize
    /// as soon as the other gates pass. With `D2R_AUDIO_NEUTRAL=0` the first event sets
    /// the timestamps and the unit waits for `NeuTime`.
    pub(super) fn init(&mut self, id: u64, monstats: &str, row: Option<&t::MonSounds>, world: [f32; 3], counter: u32) -> Option<u64> {
        if neutral_switch() {
            let unit = self.units.entry(id).or_default();
            unit.last_action = 0;
            unit.last_neutral = 0;
        }
        let name = row.and_then(|r| r.unwired.iter().find(|(c, _)| c == "Init").map(|(_, v)| v.clone()))?;
        if !init_switch() {
            self.say_once("init off", "906 music monsounds Init OFF (D2R_AUDIO_INIT=0)".into());
            return None;
        }
        let v = self.play_with(&format!("unit {id} {monstats} Init (unit added)"), &name, None, Some(Emit::Unit(id, world)), 1.0);
        let unit = self.units.entry(id).or_insert_with(|| MonUnit { last_action: counter, last_neutral: counter, ..Default::default() });
        unit.last_neutral = counter;
        self.neutral_next = counter + self.sel.lcg.bounded(61) as u32 + 30;
        v
    }

    /// Stop the unit's live voices of the death stop group
    /// ([`DEATH_STOP_COLUMNS`]); its DeathSound (pending) is not touched. Returns the stopped columns.
    pub(super) fn death_stop(&mut self, id: u64, monstats: &str) -> Vec<&'static str> {
        if !death_stop_switch() {
            self.say_once("death stop off", "906 music death stop of monster vocals OFF (D2R_AUDIO_DEATH_STOP=0): they play out".into());
            return Vec::new();
        }
        let mut list = self.music.vocals.remove(&id).unwrap_or_default();
        if let Some(v) = self.units.get_mut(&id).and_then(|u| u.neutral_voice.take()) {
            if !list.iter().any(|(_, x)| *x == v) {
                list.push(("Neutral", v));
            }
        }
        let mut stopped = Vec::new();
        if let Ok(mut m) = self.mixer.lock() {
            for (column, v) in list {
                if m.playing(v) || m.pending(v) {
                    m.stop(v);
                    stopped.push(column);
                }
            }
        }
        if !stopped.is_empty() {
            println!(
                "906 music frame {} t {:.3}s unit {id} {monstats} dies: stopped {stopped:?} (monster voices stopped on death; D2R_AUDIO_DEATH_STOP=0 off)",
                self.ticks, self.time
            );
        }
        stopped
    }

    /// Receive an accepted avatar change. The animation hook also reports the current avatar
    /// when audio first becomes available. Repeated observations of the same avatar are inert.
    pub(super) fn diablo_appears(&mut self, avatar: AvatarId, shake_ms: u32) -> Option<u32> {
        if std::mem::replace(&mut self.music.avatar, avatar) == avatar {
            return None;
        }
        self.cancel_diablo_intro();
        if avatar != AvatarId::Diablo {
            return None;
        }
        if !diablo_voice_switch() {
            self.say_once("diablo voice off", "906 music Diablo appears voice OFF (D2R_DIABLO_VOICE=0)".into());
            return None;
        }
        let delay = diablo_voice_delay_ms(shake_ms);
        self.music.diablo_intro = Some(DiabloIntro::Queued(self.time + f64::from(delay) / 1000.0));
        println!(
            "906 music frame {} t {:.3}s switch to Diablo: {DIABLO_APPEARS_VOICE} in {delay} ms, non-positional; shake in {shake_ms} ms",
            self.ticks, self.time
        );
        Some(delay)
    }

    pub(super) fn diablo_intro_tick(&mut self) {
        if matches!(self.music.diablo_intro, Some(DiabloIntro::Queued(at)) if at <= self.time) {
            self.music.diablo_intro = self.play("Diablo appears voice", DIABLO_APPEARS_VOICE).map(DiabloIntro::Voice);
        }
    }

    pub(super) fn cancel_diablo_intro(&mut self) {
        match self.music.diablo_intro.take() {
            Some(DiabloIntro::Queued(_)) => {
                println!("906 music frame {} t {:.3}s Diablo appears voice canceled before start", self.ticks, self.time);
            }
            Some(DiabloIntro::Voice(id)) => {
                if let Some(loader) = &mut self.load {
                    // Keep the in-flight load key available for another request for the same file.
                    for waiters in loader.waiting.values_mut() {
                        waiters.retain(|w| w.id != id);
                    }
                }
                if self.mixer.lock().is_ok_and(|mut m| m.cancel(id)) {
                    println!("906 music frame {} t {:.3}s Diablo appears voice canceled voice {id}", self.ticks, self.time);
                }
            }
            None => {}
        }
    }
}

/// vocal CPU tests (no installed game needed).
#[cfg(test)]
mod tests_vocal {
    use super::*;

    /// The event texts the death stop group reads are the ones audio.rs writes.
    #[test]
    fn vocal_markers_follow_audio() {
        let src = include_str!("audio.rs");
        for pat in [
            "attack voice (cat 3, Att{}Prb {})",
            "weapon (cat 2, Wea{}Vol {vol})",
            "HitSound (HitDelay {})",
            "Skill{n} (mode entry)",
            "neutral (NeuTime {})",
            "Taunt (AI pre-action)",
            "Flee (flee decision, sound17)",
        ] {
            assert!(src.contains(pat), "audio.rs no longer writes {pat:?}: update VOCAL_MARKERS");
        }
        assert_eq!(vocal_column("unit 3 hellbovine attack voice (cat 3, Att1Prb 100)"), Some("Attack1"));
        assert_eq!(vocal_column("unit 3 hellbovine attack voice (cat 3, Att2Prb 100)"), None, "Attack2 is not in the group");
        assert_eq!(vocal_column("unit 3 hellbovine weapon (cat 2, Wea1Vol 0)"), Some("Weapon1"));
        assert_eq!(vocal_column("unit 3 hellbovine weapon (cat 2, Wea2Vol 0)"), None);
        assert_eq!(vocal_column("unit 3 hellbovine HitSound (HitDelay 4)"), Some("HitSound"));
        assert_eq!(vocal_column("unit 3 hellbovine DeathSound (DeaDelay 8)"), None, "DeathSound is not in the group");
        assert_eq!(vocal_column("unit 3 fallenshaman1 mode S1 monsounds fallenshaman Skill1 (mode entry)"), Some("Skill1"));
        assert_eq!(vocal_column("unit 3 hellbovine neutral (NeuTime 150)"), Some("Neutral"));
        assert_eq!(vocal_column("unit 3 mephisto Init (unit added)"), Some("Init"));
        assert_eq!(vocal_column("unit 3 andariel Taunt (AI pre-action)"), Some("Taunt"));
        assert_eq!(vocal_column("unit 3 fallen1 Flee (flee decision, sound17)"), Some("Flee"));
        assert_eq!(vocal_column("Fire Bolt fire_bolt HitSound (unit)"), None, "a missile HitSound is not a monsounds column");
        assert_eq!(DEATH_STOP_COLUMNS.len(), VOCAL_MARKERS.len());
        assert!(VOCAL_MARKERS.iter().all(|(_, c)| DEATH_STOP_COLUMNS.contains(c)));
    }

    /// Neutral modes: NU / WL / RN, the two class exceptions in S1 / S4, nothing else.
    #[test]
    fn neutral_modes() {
        if std::env::var("D2R_AUDIO_NEUTRAL").is_ok_and(|v| v == "0") {
            return;
        }
        for c in ["neutral", "walk", "run"] {
            assert!(neutral_mode(c, || None), "{c}");
        }
        for c in ["attack1", "attack2", "gethit", "knockback", "cast", "death", "dead", "skill1", "skill4"] {
            assert!(!neutral_mode(c, || Some("fallen1".into())), "{c}");
        }
        assert!(neutral_mode("skill1", || Some("vulture1".into())));
        assert!(!neutral_mode("skill4", || Some("vulture1".into())));
        assert!(neutral_mode("skill4", || Some("batdemon1".into())));
    }

    /// Source frames 50 / 150 at 40 ms; the voice keeps its 4000 ms lead over a source shake and starts with a
    /// shake in the switch frame.
    #[test]
    fn diablo_voice_follows_the_shake_switch() {
        assert_eq!(diablo_voice_delay_ms(6000), 2000);
        assert_eq!(diablo_voice_delay_ms(0), 0);
        assert_eq!(diablo_voice_delay_ms(3000), 0);
        assert_eq!(DIABLO_APPEARS_SHAKE_FRAME * MISSILE_FRAME_MS, 6000, "camera's source lead-in");
    }

    #[test]
    fn diablo_intro_cancels_pending_loading_and_active_audio() {
        let _serial = super::super::monster_tests::serial();
        d2r_assets::casc::CascSource::locate().unwrap_or_else(|e| panic!("no installed game: {}", e.0));
        let _ = d2r_assets::gamefiles::init_from_env();
        let wav = std::env::temp_dir().join("music-diablo-intro-exit.wav");
        let mut audio = Audio::open(Kind::Capture(wav.display().to_string())).unwrap();

        // The delayed first entrance cannot start at its old deadline after a fast return.
        assert_eq!(audio.diablo_appears(AvatarId::Diablo, 6000), Some(2000));
        audio.time = 0.125;
        audio.diablo_appears(AvatarId::Sorceress, 6000);
        assert!(audio.music.diablo_intro.is_none());
        audio.time = 0.25;
        assert_eq!(audio.diablo_appears(AvatarId::Diablo, 6000), Some(2000));
        audio.time = 2.0;
        audio.diablo_intro_tick();
        assert!(matches!(audio.music.diablo_intro, Some(DiabloIntro::Queued(2.25))));

        // Leave with an actual mixer reservation still waiting on a held loader response.
        let (tx, jobs) = std::sync::mpsc::channel();
        let (pre, _pre_jobs) = std::sync::mpsc::channel();
        let (done, rx) = std::sync::mpsc::channel();
        audio.load = Some(Loader { tx, pre, rx, waiting: HashMap::new() });
        audio.async_load = true;
        audio.time = 2.25;
        audio.diablo_intro_tick();
        let Some(DiabloIntro::Voice(old)) = audio.music.diablo_intro else {
            panic!("the intro did not reserve a voice");
        };
        // audio-followups 2026-12-11: the installed sounds.txt rows monster_diablo_taunt_1 and its redirect
        // monster_diablo_taunt_1_hd have Stream=1, so every voice of the row opens its own stream (load key
        // `<voice>#stream`), unlike a decoded clip, which voices of one file share. The viewer's copy of this test
        // expected a clip job (`!job.stream`) and one shared load; that does not hold for the installed table.
        let job = jobs.try_recv().expect("one intro file load");
        assert!(job.stream, "installed sounds.txt: monster_diablo_taunt_1 Stream=1");
        assert!(audio.mixer.lock().unwrap().pending(old));
        let unrelated = audio.play("independent request for the same row", DIABLO_APPEARS_VOICE).unwrap();
        let unrelated_job = jobs.try_recv().expect("a streamed row loads per voice");
        assert!(unrelated_job.stream && unrelated_job.key != job.key);
        audio.diablo_appears(AvatarId::Sorceress, 0);
        assert!(!audio.mixer.lock().unwrap().pending(old));
        assert!(audio.mixer.lock().unwrap().pending(unrelated));
        assert_eq!(audio.diablo_appears(AvatarId::Diablo, 0), Some(0));
        audio.diablo_intro_tick();
        let Some(DiabloIntro::Voice(fresh)) = audio.music.diablo_intro else {
            panic!("the new intro did not reserve a voice");
        };
        assert_ne!(old, fresh);
        let fresh_job = jobs.try_recv().expect("the new voice opens its own stream");
        assert!(fresh_job.stream && fresh_job.key != job.key && fresh_job.key != unrelated_job.key);
        assert!(jobs.try_recv().is_err(), "one load per voice");

        let (path, bytes) = job.paths.iter()
            .find_map(|path| (audio.read)(path).ok().map(|b| (path.clone(), b)))
            .expect("installed Diablo taunt");
        let clip = Clip::decode(&path, bytes.clone()).expect("decodable Diablo taunt");
        let clip_seconds = clip.frames.len() as f64 / f64::from(clip.rate);
        let answer = |key: &str, looped: bool| {
            let s = d2r_audio::mix::Stream::open(&path, bytes.clone(), looped).expect("stream");
            assert!(done.send(LoadDone { key: key.to_owned(), got: Ok((path.clone(), Loaded::Stream(Box::new(s)))), ms: 0.0 }).is_ok());
        };
        for j in [&job, &unrelated_job, &fresh_job] {
            answer(&j.key, j.looped);
        }
        audio.poll_loads();
        {
            let mixer = audio.mixer.lock().unwrap();
            assert!(!mixer.playing(old));
            assert!(mixer.playing(fresh) && mixer.playing(unrelated));
        }

        // Exit while playing. A same-frame return starts afresh and the original row plays
        // through to its natural end. The unrelated voice keeps playing past the exit.
        audio.diablo_appears(AvatarId::Sorceress, 0);
        {
            let mut mixer = audio.mixer.lock().unwrap();
            assert!(!mixer.playing(fresh) && mixer.playing(unrelated));
            assert!(mixer.cancel(unrelated));
        }
        assert_eq!(audio.diablo_appears(AvatarId::Diablo, 0), Some(0));
        audio.diablo_intro_tick();
        let Some(DiabloIntro::Voice(full)) = audio.music.diablo_intro else {
            panic!("the uninterrupted intro did not start");
        };
        assert_ne!(full, fresh);
        assert_eq!(audio.diablo_appears(AvatarId::Diablo, 0), None);
        let full_job = jobs.try_recv().expect("the uninterrupted intro opens its own stream");
        assert!(full_job.stream && jobs.try_recv().is_err());
        answer(&full_job.key, full_job.looped);
        audio.poll_loads();
        let mut mixer = audio.mixer.lock().unwrap();
        let rate = mixer.rate as f64;
        // A streamed voice decodes ahead only in `Mixer::pump` (the client pumps every frame); render in
        // 50 ms blocks with a pump before each, as the frame loop does, so the stream reaches its end.
        let run = |mixer: &mut d2r_audio::mix::Mixer, seconds: f64| {
            let block = (rate * 0.05) as usize;
            let mut left = (rate * seconds).ceil() as usize;
            while left > 0 {
                let n = left.min(block);
                mixer.pump().expect("stream pump");
                mixer.render(&mut vec![0.0; n * 2], 2);
                left -= n;
            }
        };
        run(&mut *mixer, clip_seconds * 0.5);
        assert!(mixer.playing(full));
        run(&mut *mixer, clip_seconds * 1.5);
        assert!(!mixer.playing(full));
    }

    /// Installed game: a Hell Bovine (unit 7) given a test `Init` (its own neutral moo), a neutral, an Attack2 voice
    /// and a taunt; at its death the Init, Neutral and Taunt voices stop, the Attack2 voice plays on. Then the switch
    /// to the Diablo avatar queues the voice once (switch frame, the shake at the switch by default).
    #[test]
    fn init_death_stop_and_diablo_voice() {
        let _serial = super::super::monster_tests::serial();
        d2r_assets::casc::CascSource::locate().unwrap_or_else(|e| panic!("no installed game: {}", e.0));
        let _ = d2r_assets::gamefiles::init_from_env();
        let wav = std::env::temp_dir().join("music-vocal.wav").display().to_string();
        let mut a = Audio::open(Kind::Capture(wav)).unwrap_or_else(|e| panic!("open: {e}"));
        let mut row = a.mon_row("hellbovine").expect("hellbovine monsounds row");
        let moo = row.neutral.clone().expect("hellbovine Neutral");
        row.unwired.retain(|(c, _)| c != "Init");
        row.unwired.push(("Init".into(), moo.clone()));
        let counter = a.counter();
        let at = [0.0f32; 3];
        let init = a.init(7, "hellbovine", Some(&row), at, counter).expect("Init voice");
        a.vocal("unit 7 hellbovine Init (unit added)", Some(7), Some(init));
        assert!((counter + 30..=counter + 90).contains(&a.neutral_next), "Init sets the neutral gap: {} at {counter}", a.neutral_next);
        assert_eq!(a.units.get(&7).map(|u| u.last_action), Some(0), "unset last-action stamp (neutral)");
        assert_eq!(a.units.get(&7).map(|u| u.last_neutral), Some(counter));
        assert_eq!(a.neutral_busy(7), NeutralBusy::Free);
        let ev = "unit 7 hellbovine neutral (NeuTime 150)";
        let n = a.play_with(ev, &moo, None, Some(Emit::Unit(7, at)), 1.0);
        a.vocal(ev, Some(7), n);
        a.units.get_mut(&7).expect("unit 7").neutral_voice = n;
        a.units.entry(8).or_default();
        assert_eq!(a.neutral_busy(7), NeutralBusy::Unit, "its own moo still plays");
        assert_eq!(a.neutral_busy(8), NeutralBusy::Free, "another unit's moo does not hold unit 8");
        assert_eq!(a.neutral_base("vulture2").as_deref(), Some("vulture1"));
        let ev = "unit 7 hellbovine attack voice (cat 3, Att2Prb 100)";
        let x = a.play_with(ev, &moo, None, Some(Emit::Unit(7, at)), 1.0);
        a.vocal(ev, Some(7), x);
        let ev = "unit 7 andariel Taunt (AI pre-action)";
        let tv = a.play_with(ev, "monster_andariel_taunt_1", None, Some(Emit::Unit(7, at)), 1.0);
        assert!(tv.is_some(), "the IsLocal taunt row resolves");
        a.vocal(ev, Some(7), tv);
        let mut stopped = a.death_stop(7, "hellbovine");
        stopped.sort();
        assert_eq!(stopped, ["Init", "Neutral", "Taunt"]);
        let x = x.expect("Attack2 voice");
        assert!(a.mixer.lock().map(|m| m.playing(x) || m.pending(x)).unwrap_or(false), "Attack2 is not in the stop group");
        assert!(a.death_stop(7, "hellbovine").is_empty(), "the list is gone after the death");

        let shake_ms = d2r_render::camera::shake::diablo_appears_delay_ms();
        assert_eq!(a.diablo_appears(AvatarId::Sorceress, shake_ms), None);
        let want = diablo_voice_delay_ms(shake_ms);
        assert_eq!(a.diablo_appears(AvatarId::Diablo, shake_ms), Some(want));
        assert_eq!(a.diablo_appears(AvatarId::Diablo, shake_ms), None, "once per switch");
        assert!(matches!(a.music.diablo_intro, Some(DiabloIntro::Queued(_))));
        assert!(a.bank.resolve(DIABLO_APPEARS_VOICE).is_ok(), "monster_diablo_taunt_1 resolves");
        drop(a);
    }
}

/// Offline Act 1 -> Act 2 render driven by the test script: Rogue Encampment 0..15 s, Lut Gholein
/// from 15 s (a song change with the 5 s cross-fade), to 35 s. WAV to `D2R_MUSIC_TEST_WAV`
/// (default: the system temp dir). Fails without an installed game.
#[cfg(test)]
mod tests {
    use super::*;

    include!("hosted_expiry.rs");

    #[test]
    fn act1_to_act2_capture() {
        let _serial = super::super::monster_tests::serial();
        d2r_assets::casc::CascSource::locate().unwrap_or_else(|e| panic!("no installed game: {}", e.0));
        // The song streams from a file on disk (the engine's media cache for FLAC, audio-followups 2026-12-11; or
        // the GameFiles mirror when it is on); the viewer's copy streamed only with the mirror and read the song
        // into memory otherwise (85.9 MB peak in the client's first run with the mirror off).
        match d2r_assets::gamefiles::init_from_env() {
            Ok(Some(_)) => {}
            Ok(None) => eprintln!("music capture: D2R_GAME_FILES not set (song read into memory)"),
            Err(e) => eprintln!("music capture: GameFiles: {e:?} (song read into memory)"),
        }
        let wav = std::env::var("D2R_MUSIC_TEST_WAV").unwrap_or_else(|_| std::env::temp_dir().join("music-act1-to-act2.wav").display().to_string());
        let mut a = Audio::open(Kind::Capture(wav.clone())).unwrap_or_else(|e| panic!("open: {e}"));
        a.music.set_script(vec![(0.0, 1), (15.0, 40)]);
        let dt = 1.0f32 / 60.0;
        let mut voices = Vec::new();
        let mut resident = 0usize;
        for frame in 0..(35 * 60) {
            a.tick([1000.0, 0.0, 1000.0], dt);
            let v = (a.music.dir.song().map(str::to_owned), a.music.dir.voice());
            if voices.last() != Some(&v) {
                eprintln!("frame {frame} t {:.3} song {:?}", a.time, v);
                voices.push(v);
            }
            resident = resident.max(a.mixer.lock().unwrap().resident_bytes());
        }
        drop(a);
        let songs: Vec<_> = voices.iter().filter(|(_, v)| v.is_some()).map(|(s, _)| s.clone().unwrap()).collect();
        assert_eq!(songs, ["music_town_1", "music_town_2"], "{voices:?}");
        eprintln!("music capture {wav}; peak resident stream bytes {resident}");
        // Two songs during the fade, each about one second decoded ahead; no compressed file.
        assert!(resident < 8 << 20, "resident {resident}");
        // Loudness per second around the change: town 1 alone, the cross-fade, town 2 alone.
        let bytes = std::fs::read(&wav).unwrap();
        let pcm: Vec<i16> = bytes[44..].chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]])).collect();
        let rms = |s: f64| {
            let r = CAPTURE_RATE as f64;
            let w = &pcm[(s * r) as usize * 2..((s + 1.0) * r) as usize * 2];
            (w.iter().map(|&x| (x as f64 / 32768.0).powi(2)).sum::<f64>() / w.len() as f64).sqrt()
        };
        let per: Vec<f64> = (0..34).map(|s| rms(s as f64)).collect();
        eprintln!("music rms per second {per:.4?}");
        assert!(per[3] > 1e-3 && per[25] > 1e-3, "silent song: {per:?}");
    }

    /// Quest stinger (original rules): Cold Plains, the Den of Evil stinger requested at 4 s: the
    /// wilderness song stops (Fade Out), the stinger plays, at 4 + 12 s it fades out and the wilderness
    /// song returns at its Block 1 with a fade-in; to 24 s.
    #[test]
    fn stinger_capture() {
        let _serial = super::super::monster_tests::serial();
        d2r_assets::casc::CascSource::locate().unwrap_or_else(|e| panic!("no installed game: {}", e.0));
        let _ = d2r_assets::gamefiles::init_from_env();
        music::set_music_enabled(true);
        let wav = std::env::temp_dir().join("music-stinger-den.wav").display().to_string();
        let mut a = Audio::open(Kind::Capture(wav.clone())).unwrap_or_else(|e| panic!("open: {e}"));
        if !a.music.rules {
            eprintln!("SKIP music stinger: D2R_MUSIC_RULES=0");
            return;
        }
        a.music.set_script(vec![(0.0, 3)]);
        a.music.set_stingers("4:den");
        let dt = 1.0f32 / 60.0;
        let mut seen = Vec::new();
        let mut sting_voice = None;
        for frame in 0..(24 * 60) {
            a.tick([1000.0, 0.0, 1000.0], dt);
            if let Some((_, Some(v))) = a.music.dir.stinger_active() {
                sting_voice = Some((frame, v));
            }
            let v = (a.music.dir.song().map(str::to_owned), a.music.dir.voice());
            if seen.last() != Some(&v) {
                eprintln!("frame {frame} t {:.3} song {:?}", a.time, v);
                seen.push(v);
            }
        }
        let resume = a.music.dir.resume("music_wilderness");
        drop(a);
        let (last, _) = sting_voice.expect("no stinger voice");
        // Ends 300 ticks = 12 s after the request (frame 240): the last frame with the stinger active.
        assert!((954..=962).contains(&last), "stinger end frame {last}");
        let wild: Vec<u64> = seen.iter().filter(|v| v.0.as_deref() == Some("music_wilderness")).filter_map(|v| v.1).collect();
        assert_eq!(wild.len(), 2, "the song did not return: {seen:?}");
        assert_eq!(resume, 13510656, "wild resumed at Block 1, so the next block after its position is Block 2");
        let bytes = std::fs::read(&wav).unwrap();
        let pcm: Vec<i16> = bytes[44..].chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]])).collect();
        let rms = |s: f64| {
            let r = CAPTURE_RATE as f64;
            let w = &pcm[(s * r) as usize * 2..((s + 1.0) * r) as usize * 2];
            (w.iter().map(|&x| (x as f64 / 32768.0).powi(2)).sum::<f64>() / w.len() as f64).sqrt()
        };
        let per: Vec<f64> = (0..23).map(|s| rms(s as f64)).collect();
        eprintln!("music stinger rms per second {per:.4?}");
        assert!(per[2] > 1e-3 && per[10] > 1e-3 && per[22] > 1e-3, "{per:?}");
    }

    /// Terror Zone switch: Cold Plains, on at 8 s (`desecrated_enter` once, the wilderness song
    /// cross-fades to `music_desecrated`), off at 20 s (the wilderness returns at its Block 1), to 28 s.
    #[test]
    fn terror_zone_capture() {
        let _serial = super::super::monster_tests::serial();
        d2r_assets::casc::CascSource::locate().unwrap_or_else(|e| panic!("no installed game: {}", e.0));
        let _ = d2r_assets::gamefiles::init_from_env();
        music::set_music_enabled(true);
        music::set_terror_zone(false);
        let wav = std::env::temp_dir().join("music-terror-zone.wav").display().to_string();
        let mut a = Audio::open(Kind::Capture(wav.clone())).unwrap_or_else(|e| panic!("open: {e}"));
        if !a.music.rules {
            eprintln!("SKIP music terror zone: D2R_MUSIC_RULES=0");
            return;
        }
        a.music.set_script(vec![(0.0, 3)]);
        let dt = 1.0f32 / 60.0;
        let mut seen = Vec::new();
        let mut enter = 0;
        for frame in 0..(28 * 60) {
            match frame {
                480 => music::set_terror_zone(true),
                1200 => music::set_terror_zone(false),
                _ => {}
            }
            a.tick([1000.0, 0.0, 1000.0], dt);
            if frame == 480 || frame == 1200 {
                enter += a.recent.iter().filter(|(n, t)| n == music::TERROR_ENTER_SOUND && *t >= a.time - 0.1).count();
            }
            let v = (a.music.dir.song().map(str::to_owned), a.music.dir.voice());
            if seen.last() != Some(&v) {
                eprintln!("frame {frame} t {:.3} song {:?}", a.time, v);
                seen.push(v);
            }
        }
        music::set_terror_zone(false);
        let resume = a.music.dir.resume("music_wilderness");
        drop(a);
        assert_eq!(enter, 1, "desecrated_enter once on entry only");
        let songs: Vec<_> = seen.iter().filter(|v| v.1.is_some()).map(|v| v.0.clone().unwrap()).collect();
        assert_eq!(songs, ["music_wilderness", "music_desecrated", "music_wilderness"], "{seen:?}");
        assert_eq!(resume, 13510656, "wild returned at Block 1, so the next block after its position is Block 2");
        let bytes = std::fs::read(&wav).unwrap();
        let pcm: Vec<i16> = bytes[44..].chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]])).collect();
        let rms = |s: f64| {
            let r = CAPTURE_RATE as f64;
            let w = &pcm[(s * r) as usize * 2..((s + 1.0) * r) as usize * 2];
            (w.iter().map(|&x| (x as f64 / 32768.0).powi(2)).sum::<f64>() / w.len() as f64).sqrt()
        };
        let per: Vec<f64> = (0..27).map(|s| rms(s as f64)).collect();
        eprintln!("music terror zone rms per second {per:.4?}");
        assert!(per[4] > 1e-3 && per[16] > 1e-3 && per[26] > 1e-3, "{per:?}");
    }

    /// Listening samples rendered by the director on the CPU, 40 s each,
    /// into `D2R_MUSIC_SAMPLES` (directory; default the temp dir):
    /// 1. `music-sample-camp-to-blood-moor.wav`: Rogue Encampment, at 15 s Blood Moor (town -> wilderness).
    /// 2. `music-sample-andariel-death.wav`: Blood Moor, at 8 s the kill seam `monster_died("andariel")`
    ///    (HOST POLICY: her death placed in Blood Moor; in the game she dies in the Catacombs).
    /// 3. `music-sample-terror-zone.wav`: Blood Moor, Terror Zone on at 8 s, off at 25 s.
    #[test]
    fn morning_samples_capture() {
        let _serial = super::super::monster_tests::serial();
        d2r_assets::casc::CascSource::locate().unwrap_or_else(|e| panic!("no installed game: {}", e.0));
        let _ = d2r_assets::gamefiles::init_from_env();
        music::set_music_enabled(true);
        music::set_terror_zone(false);
        let _ = music::take_stinger_requests();
        let dir = std::env::var("D2R_MUSIC_SAMPLES").map(PathBuf::from).unwrap_or_else(|_| std::env::temp_dir());
        let run = |name: &str, script: Vec<(f64, i64)>, at: &dyn Fn(u32)| -> Vec<String> {
            let wav = dir.join(name).display().to_string();
            let mut a = Audio::open(Kind::Capture(wav.clone())).unwrap_or_else(|e| panic!("open: {e}"));
            assert!(a.music.rules, "D2R_MUSIC_RULES=0");
            a.music.set_script(script);
            let mut seen: Vec<String> = Vec::new();
            for frame in 0..(40 * 60) {
                at(frame);
                a.tick([1000.0, 0.0, 1000.0], 1.0 / 60.0);
                let now = match (a.music.dir.stinger_active(), a.music.dir.song()) {
                    (Some((e, Some(_))), _) => format!("stinger {e}"),
                    (_, Some(s)) if a.music.dir.voice().is_some() => s.to_owned(),
                    _ => "silence".to_owned(),
                };
                if seen.last() != Some(&now) {
                    eprintln!("music sample {name} t {:.2} {now}", frame as f64 / 60.0);
                    seen.push(now);
                }
            }
            drop(a);
            eprintln!("music sample written {wav}");
            seen
        };
        let a = run("music-sample-camp-to-blood-moor.wav", vec![(0.0, 1), (15.0, 2)], &|_| {});
        assert_eq!(a, ["music_town_1", "music_wilderness"], "{a:?}");
        let b = run("music-sample-andariel-death.wav", vec![(0.0, 2)], &|f| {
            if f == 8 * 60 {
                assert_eq!(music::monster_died("andariel"), Some("andariel"));
            }
        });
        assert_eq!(b, ["music_wilderness", "stinger andariel", "music_wilderness"], "{b:?}");
        let c = run("music-sample-terror-zone.wav", vec![(0.0, 2)], &|f| match f {
            480 => music::set_terror_zone(true),
            1500 => music::set_terror_zone(false),
            _ => {}
        });
        music::set_terror_zone(false);
        assert_eq!(c, ["music_wilderness", "music_desecrated", "music_wilderness"], "{c:?}");
    }

    /// One listening sample per act beyond Act 1 (written to
    /// `D2R_MUSIC_SAMPLES`, 40 s each, the whole mix: music director + sound ambience).
    /// Town 0-15 s, the act's first wilderness level 15-28 s, then the Terror Zone switch on (the one
    /// level-enter sound the director knows is `desecrated_enter`) to 40 s. The listener's level
    /// follows the script so the ambience layer (soundenviron `Day Ambience`) changes with the song.
    /// Songs are the installed levels.txt `SoundEnv` -> soundenviron.txt `Song` rows (no table in the test).
    #[test]
    fn act_samples_capture() {
        let _serial = super::super::monster_tests::serial();
        d2r_assets::casc::CascSource::locate().unwrap_or_else(|e| panic!("no installed game: {}", e.0));
        let _ = d2r_assets::gamefiles::init_from_env();
        music::set_music_enabled(true);
        music::set_terror_zone(false);
        let _ = music::take_stinger_requests();
        let dir = std::env::var("D2R_MUSIC_SAMPLES").map(PathBuf::from).unwrap_or_else(|_| std::env::temp_dir());
        for (act, town, wild) in [(2, 40, 41), (3, 75, 76), (4, 103, 104), (5, 109, 110)] {
            let name = format!("music-sample-act{act}-town-to-wilderness-terror.wav");
            let wav = dir.join(&name).display().to_string();
            let mut a = Audio::open(Kind::Capture(wav.clone())).unwrap_or_else(|e| panic!("open: {e}"));
            assert!(a.music.rules, "D2R_MUSIC_RULES=0");
            let song = |l: i64, o: Option<i64>| music::level_song(&a.levels, &a.envs, l, o).unwrap_or_else(|e| panic!("{e}")).song.unwrap_or_default();
            let want = vec![song(town, None), song(wild, None), song(wild, Some(music::TERROR_ENV))];
            a.music.set_script(vec![(0.0, town), (15.0, wild)]);
            let mut seen: Vec<String> = Vec::new();
            for frame in 0..(40 * 60) {
                a.test_level = Some(if frame < 15 * 60 { town } else { wild });
                if frame == 28 * 60 {
                    music::set_terror_zone(true);
                }
                a.tick([1000.0, 0.0, 1000.0], 1.0 / 60.0);
                let now = match (a.music.dir.stinger_active(), a.music.dir.song()) {
                    (Some((e, Some(_))), _) => format!("stinger {e}"),
                    (_, Some(s)) if a.music.dir.voice().is_some() => s.to_owned(),
                    _ => "silence".to_owned(),
                };
                if seen.last() != Some(&now) {
                    eprintln!("music sample {name} t {:.2} {now}", frame as f64 / 60.0);
                    seen.push(now);
                }
            }
            music::set_terror_zone(false);
            drop(a);
            eprintln!("music sample written {wav} (want {want:?})");
            assert_eq!(seen, want, "act {act}");
        }
    }

    /// Bishibosh's camp over the wilderness song, 30 s, the whole CPU mix (music director +
    /// sound ambience + the monster sounds of the unit registry), to `D2R_MUSIC_SAMPLES`
    /// (`music-sample-bishibosh-camp.wav`). Cold Plains (levels.txt 3, Bishibosh's level), whose song is the
    /// Blood Moor song (asserted). SOURCE: monstats / monstats2 / superuniques rows (kinds), the HD timelines
    /// (clip lengths and sound cues), the monsounds rows (sound). HOST POLICY (the choreography, no AI): the
    /// camp idles, five Fallen walk in at 4 s and attack in turn, the player kills them one by one; at the first
    /// death the others start fleeing (one flee decision drawn as a cry, `sound17`; the 1 in 20 draw is forced here),
    /// Bishibosh raises the first corpse at 13 s, the shamans and Bishibosh attack (A2), then all die by 27 s.
    /// A walker that arrives stands in neutral; a fleeing Fallen does not attack (an attack start in the flee frame
    /// would move the global sound action stamp and the game's gap rule would drop the cry).
    /// Clip lengths the timelines do not carry (neutral 1.0 s, gethit 0.4 s, dead one frame) are HOST POLICY.
    /// Bishibosh's taunt is silent by data (row `fallenshaman` has no `Taunt`, boss audit), so no taunt call.
    /// Flee plays only with sound's FleeStarted arm (hook8-audio.diff); without it the cry is silent.
    #[test]
    fn bishibosh_camp_capture() {
        bishibosh_camp("music-sample-bishibosh-camp.wav", 30.0, None);
    }

    /// Compare Steam Audio by ear. Play the same Bishibosh camp scene for 20 s twice using the viewer's
    /// mixer pan matrix (`D2R_AUDIO_STEAM=0`, `music-sample-camp-steam-off.wav`) and the Steam Audio path as the
    /// viewer attaches it (phonon.dll 4.8.1 from `D2R_STEAM_PHONON`, headphones / HRTF = the viewer's default
    /// output, HOST POLICY; `music-sample-camp-steam-on.wav`). Positioned voices (the monsters) differ; the
    /// music and centred voices take the mixer's path in both. phonon.dll is bound through its header only.
    #[test]
    fn bishibosh_camp_steam_ab_capture() {
        let Some(dll) = std::env::var("D2R_STEAM_PHONON").ok().filter(|p| std::path::Path::new(p).is_file()) else {
            eprintln!("SKIP music steam A/B: D2R_STEAM_PHONON not set");
            return;
        };
        bishibosh_camp("music-sample-camp-steam-off.wav", 20.0, None);
        bishibosh_camp("music-sample-camp-steam-on.wav", 20.0, Some(std::path::Path::new(&dll)));
    }

    /// The Bishibosh camp scene for `secs` seconds to `D2R_MUSIC_SAMPLES/<name>`; `steam` = phonon.dll to attach
    /// Steam Audio (headphones), None = the mixer only.
    fn bishibosh_camp(name: &str, secs: f32, steam: Option<&std::path::Path>) {
        use d2r_render::map_units::{with_units, UnitClass, UnitKind, UnitMode, UnitRegistry};
        let _serial = super::super::monster_tests::serial();
        d2r_assets::casc::CascSource::locate().unwrap_or_else(|e| panic!("no installed game: {}", e.0));
        let _ = d2r_assets::gamefiles::init_from_env();
        music::set_music_enabled(true);
        music::set_terror_zone(false);
        let _ = music::take_stinger_requests();
        let dir = std::env::var("D2R_MUSIC_SAMPLES").map(PathBuf::from).unwrap_or_else(|_| std::env::temp_dir());
        let wav = dir.join(name).display().to_string();
        let mut a = Audio::open(Kind::Capture(wav.clone())).unwrap_or_else(|e| panic!("open: {e}"));
        assert!(a.music.rules, "D2R_MUSIC_RULES=0");
        if let Some(dll) = steam {
            let rate = a.mixer.lock().unwrap().rate;
            let st = d2r_audio::steam_mixer::Steam::open(dll, rate, d2r_audio::steam_mixer::Output::Headphones).unwrap_or_else(|e| panic!("Steam Audio: {e}"));
            a.mixer.lock().unwrap().attach_steam(st);
            a.steam_mixer = true;
        }
        let song = |a: &Audio, l: i64| music::level_song(&a.levels, &a.envs, l, None).unwrap_or_else(|e| panic!("{e}")).song.unwrap_or_default();
        let wild = song(&a, 3);
        assert_eq!(wild, song(&a, 2), "Cold Plains plays the Blood Moor song");
        let text = |a: &Audio, p: &str| String::from_utf8_lossy(&(a.read)(p).unwrap_or_else(|e| panic!("{p}: {e}"))).into_owned();
        let (ms, ms2) = (text(&a, "data/global/excel/monstats.txt"), text(&a, "data/global/excel/monstats2.txt"));
        let su = Tsv::parse(text(&a, "data/global/excel/superuniques.txt").as_bytes());
        let bishi_row = su.rows.iter().position(|r| su.get(r, "Superunique") == "Bishibosh").expect("Bishibosh") as u32;
        let kind = |a: &Audio, id: &str| {
            let (mut k, notes) = d2r_render::map_monsters::kind_from_tables(UnitKind::blank(id, id), &ms, &ms2);
            let path = format!("data/hd/character/enemy/{id}/animation/combined.timelines");
            let tl: serde_json::Value = serde_json::from_slice(&(a.read)(&path).unwrap_or_else(|e| panic!("{path}: {e}"))).expect("timelines json");
            let mut clips: Vec<(String, f32)> = tl["timelines"].as_object().expect("timelines").iter().map(|(c, v)| (c.clone(), v["duration"].as_f64().unwrap_or(1.0) as f32)).collect();
            for (c, s) in [("neutral", 1.0f32), ("gethit", 0.4), ("dead", 1.0 / 30.0)] {
                if !clips.iter().any(|(n, _)| n == c) {
                    clips.push((c.into(), s));
                }
            }
            k.clip_seconds = clips;
            eprintln!("music bishibosh sample kind {id}: clips {:?} notes {notes:?}", k.clip_seconds);
            k
        };
        let (kf, ks) = (kind(&a, "fallen1"), kind(&a, "fallenshaman1"));
        let player = [1000.0f32, 0.0, 1000.0];
        let (fallen, shamans, bishi) = with_units(|r| {
            let (f, s) = (r.add_kind(kf), r.add_kind(ks));
            let fallen: Vec<_> = (0..5).map(|i| r.spawn(f, [1022.0 + 1.5 * i as f32, 0.0, 990.0 + 2.5 * i as f32], 0.0)).collect();
            let shamans: Vec<_> = (0..2).map(|i| r.spawn(s, [1030.0, 0.0, 994.0 + 6.0 * i as f32], 0.0)).collect();
            let bishi = r.spawn_class(s, [1032.0, 0.0, 998.0], 0.0, UnitClass::SuperUnique(bishi_row));
            for &id in fallen.iter().chain(&shamans).chain([&bishi]) {
                r.set_mode(id, UnitMode::Neutral);
                r.unit_mut(id).unwrap().hp = 2;
            }
            (fallen, shamans, bishi)
        });
        a.music.set_script(vec![(0.0, 3)]);
        a.test_level = Some(3);
        let dt = 1.0f32 / 60.0;
        let s = |sec: f32| (sec * 60.0).round() as u32;
        let walk_to = |r: &mut UnitRegistry, id, to: [f32; 2]| {
            if let Some(u) = r.unit_mut(id) {
                let d = [to[0] - u.pos[0], to[1] - u.pos[2]];
                let len = (d[0] * d[0] + d[1] * d[1]).sqrt();
                if u.mode != UnitMode::Walk {
                    return;
                }
                if len > 0.2 {
                    u.pos[0] += d[0] / len * 4.0 * dt;
                    u.pos[2] += d[1] / len * 4.0 * dt;
                    return;
                }
            } else {
                return;
            }
            // Arrived: the walker stands (no footsteps in place).
            r.set_mode(id, UnitMode::Neutral);
        };
        let mut seen: Vec<String> = Vec::new();
        for frame in 0..s(secs) {
            with_units(|r| {
                if frame == s(4.0) {
                    for &f in &fallen {
                        r.set_mode(f, UnitMode::Walk);
                    }
                }
                // The pack walks to the player (4 sub-tiles to the right) from 4 s, the fleeing ones back to the camp.
                let flee = (s(10.2)..s(12.5)).contains(&frame);
                for (i, &f) in fallen.iter().enumerate() {
                    let home = [1024.0 + 1.5 * i as f32, 990.0 + 2.5 * i as f32];
                    let near = [1004.0 + 0.8 * i as f32, 996.0 + 2.0 * i as f32];
                    walk_to(r, f, if flee { home } else { near });
                    if frame == s(12.5) && r.unit(f).is_some_and(|u| u.live()) {
                        r.set_mode(f, UnitMode::Walk);
                    }
                }
                for (i, &f) in fallen.iter().enumerate() {
                    for t in [8.0 + 1.1 * i as f32, 15.0 + 1.3 * i as f32] {
                        // A fleeing Fallen does not attack.
                        if frame == s(t) && !flee && r.unit(f).is_some_and(|u| u.live()) {
                            r.set_mode(f, UnitMode::Attack1);
                        }
                    }
                }
                // The player's strikes: a hit, then the kill, one Fallen after the other.
                for (i, t) in [(0usize, 9.6f32), (1, 16.0), (2, 17.5), (0, 19.0), (3, 20.5), (4, 22.0)] {
                    if frame == s(t) || frame == s(t + 0.6) {
                        r.damage(fallen[i], 1, "Fire Bolt", Some("firebolt"));
                    }
                }
                if frame == s(10.2) {
                    for (i, &f) in fallen.iter().enumerate().skip(1) {
                        r.flee_started(f, fallen[0], i == 1);
                        r.set_mode(f, UnitMode::Walk);
                    }
                }
                if frame == s(13.0) {
                    r.set_mode(bishi, UnitMode::Skill1);
                    match r.resurrect(bishi, fallen[0]) {
                        Ok(m) => eprintln!("music bishibosh sample: Bishibosh raises fallen {:?} ({m:?})", fallen[0]),
                        Err(e) => eprintln!("music bishibosh sample: resurrect refused: {e}"),
                    }
                }
                for (j, &u) in shamans.iter().chain([&bishi]).enumerate() {
                    for t in [14.5 + 0.7 * j as f32, 18.0 + 0.9 * j as f32, 21.5 + 0.6 * j as f32] {
                        if frame == s(t) && r.unit(u).is_some_and(|u| u.live()) {
                            r.set_mode(u, UnitMode::Attack2);
                        }
                    }
                }
                for (u, t) in [(shamans[0], 23.5f32), (shamans[1], 24.8), (bishi, 26.5)] {
                    if frame == s(t) || frame == s(t + 0.5) {
                        r.damage(u, 1, "Fire Bolt", Some("firebolt"));
                    }
                }
                r.advance(dt);
            });
            a.tick(player, dt);
            let now = match (a.music.dir.stinger_active(), a.music.dir.song()) {
                (Some((e, Some(_))), _) => format!("stinger {e}"),
                (_, Some(s)) if a.music.dir.voice().is_some() => s.to_owned(),
                _ => "silence".to_owned(),
            };
            if seen.last() != Some(&now) {
                eprintln!("music sample {name} t {:.2} {now}", frame as f64 / 60.0);
                seen.push(now);
            }
        }
        let (steam_blocks, steam_failed) = {
            let m = a.mixer.lock().unwrap();
            (m.stats.steam_blocks, m.steam_failed.clone())
        };
        eprintln!("music sample {name}: Steam Audio {} ({steam_blocks} Steam blocks, failed {steam_failed:?})", if steam.is_some() { "on" } else { "off" });
        assert_eq!(steam_blocks > 0, steam.is_some(), "Steam blocks only with Steam Audio attached");
        assert!(steam_failed.is_none(), "{steam_failed:?}");
        drop(a);
        let h = super::super::monster_tests::HISTORY.lock().unwrap_or_else(|e| e.into_inner()).clone();
        for (t, e, snd, _) in &h {
            eprintln!("music bishibosh sample start {t:.2}s {e} -> {snd}");
        }
        let alive = with_units(|r| fallen.iter().chain(&shamans).chain([&bishi]).filter(|&&id| r.unit(id).is_some_and(|u| u.live())).count());
        eprintln!("music sample written {wav} ({} sound starts, {alive} units alive at 30 s)", h.len());
        assert_eq!(seen, [wild], "no song change, no stinger (Bishibosh is no stinger boss)");
        assert!(h.iter().any(|(_, _, snd, _)| snd.starts_with("fallen_")), "Fallen sounds");
        assert!(h.iter().any(|(_, _, snd, _)| snd.starts_with("fallenshaman_")), "Fallen Shaman sounds");
    }

    /// Andariel through the viewer's own monster frame (monster `MonsterSim::tick` with
    /// path's AI from her installed monstats row, her kind built like monster's start: monstats / monstats2,
    /// monlvl hp, resistances, AnimData action frames, her skills AndrialSpray / AndyPoisonBolt opted in as the viewer
    /// does). She starts 28 sub-tiles from the character, walks in, and the AI pre-action taunts once below 20
    /// (CPU assertion: exactly one `Taunted` event in the whole run). The run is also the second listening sample
    /// (`music-sample-andariel.wav` in `D2R_MUSIC_SAMPLES`, 30 s, the whole CPU mix over the Catacombs song,
    /// levels.txt 37 Catacombs Level 4, her level): her walk, taunt, Poison Spray casts and attacks as her AI decides
    /// them, then her death at 24 s (HOST POLICY: one lethal Fire Bolt) with her stinger and hero line.
    /// HOST POLICY: the scene (no other units, the character stands still, the lethal hit); clip lengths her HD
    /// timelines do not carry (neutral 1.0 s, gethit 0.4 s); an open 400 x 400 collision grid. The AI's missile
    /// tables are the installed rows (missiles / monstats / monlvl / difficultylevels / skills, her missiles
    /// `andarielspray` and `andypoisonbolt`), so her skills are ready and cast as the viewer casts them.
    /// The `Taunt` voice plays only with sound's Taunt arm (not on int12-next54 at the time of writing).
    #[test]
    fn andariel_taunt_spray_death_capture() {
        use d2r_game::path::{centre_of, PathGrid};
        use d2r_render::map_monsters as mm;
        use d2r_render::map_units::{with_units, UnitEventKind, UnitKind};
        struct Open;
        impl PathGrid for Open {
            fn mask(&self, c: [i32; 2]) -> u16 {
                if c[0] < 0 || c[1] < 0 || c[0] >= 400 || c[1] >= 400 {
                    d2r_game::path::mask::BLANK | d2r_game::path::mask::WALL
                } else {
                    0
                }
            }
        }
        let _serial = super::super::monster_tests::serial();
        d2r_assets::casc::CascSource::locate().unwrap_or_else(|e| panic!("no installed game: {}", e.0));
        let _ = d2r_assets::gamefiles::init_from_env();
        music::set_music_enabled(true);
        music::set_terror_zone(false);
        let _ = music::take_stinger_requests();
        let dir = std::env::var("D2R_MUSIC_SAMPLES").map(PathBuf::from).unwrap_or_else(|_| std::env::temp_dir());
        let name = "music-sample-andariel.wav";
        let wav = dir.join(name).display().to_string();
        let mut a = Audio::open(Kind::Capture(wav.clone())).unwrap_or_else(|e| panic!("open: {e}"));
        assert!(a.music.rules, "D2R_MUSIC_RULES=0");
        let text = |a: &Audio, p: &str| String::from_utf8_lossy(&(a.read)(p).unwrap_or_else(|e| panic!("{p}: {e}"))).into_owned();
        let (ms, ms2, monlvl) = (text(&a, "data/global/excel/monstats.txt"), text(&a, "data/global/excel/monstats2.txt"), text(&a, "data/global/excel/monlvl.txt"));
        let (skills, monseq, missiles) = (text(&a, "data/global/excel/skills.txt"), text(&a, "data/global/excel/monseq.txt"), text(&a, "data/global/excel/missiles.txt"));
        let id = d2r_render::andariel::ANDARIEL_ID;
        let (mut kind, mut notes) = mm::kind_from_tables(UnitKind::blank(id, id), &ms, &ms2);
        notes.extend(mm::apply_hp_tables(&mut kind, &ms, &monlvl));
        notes.extend(mm::apply_resist_tables(&mut kind, &ms));
        let records = d2r_render::map_units::animdata_records(&(a.read)("data/global/animdata.d2").expect("animdata.d2")).expect("animdata records");
        let (hits, missing) = d2r_render::map_units::hit_frames_from_animdata(&kind, &records);
        if !hits.is_empty() {
            kind.hit_frames = hits;
        }
        notes.extend(mm::kind_skills(&mut kind, &ms, &skills, &monseq, &missiles));
        let path = format!("data/hd/character/enemy/{id}/animation/combined.timelines");
        let tl: serde_json::Value = serde_json::from_slice(&(a.read)(&path).unwrap_or_else(|e| panic!("{path}: {e}"))).expect("timelines json");
        let mut clips: Vec<(String, f32)> = tl["timelines"].as_object().expect("timelines").iter().map(|(c, v)| (c.clone(), v["duration"].as_f64().unwrap_or(1.0) as f32)).collect();
        for (c, s) in [("neutral", 1.0f32), ("gethit", 0.4)] {
            if !clips.iter().any(|(n, _)| n == c) {
                clips.push((c.into(), s));
            }
        }
        kind.clip_seconds = clips;
        eprintln!("music andariel sample kind: boss {} hp {:?} skills {:?} clips {:?} animdata missing {missing:?} notes {notes:?}", kind.boss, kind.hp_range, kind.skills.iter().map(|s| (&s.skill, s.mode)).collect::<Vec<_>>(), kind.clip_seconds);
        let mut sim = mm::MonsterSim::new(kind.clone(), 3101, mm::SpawnRules { max_alive: 0, ..Default::default() });
        let (mut ai, lines) = d2r_render::map_monster_ai::MonsterAi::from_tables(&ms, &ms2, &[id], 0, 3101);
        eprintln!("music andariel sample ai: {lines:?}");
        for s in kind.skills.iter().filter(|s| s.mode.is_some() && mm::skill_ported(id, s)) {
            ai.skill_played(id, &s.skill);
        }
        let (missiles_txt, diff) = (text(&a, "data/global/excel/missiles.txt"), text(&a, "data/global/excel/difficultylevels.txt"));
        let tables = d2r_render::map_monster_missile::Tables::parse(missiles_txt.as_bytes(), ms.as_bytes(), monlvl.as_bytes(), diff.as_bytes(), &["andarielspray", "andypoisonbolt"])
            .unwrap_or_else(|e| panic!("missile tables: {e}"))
            .with_skills(skills.as_bytes());
        let mut mis = d2r_render::map_monster_missile::MonsterMissiles::new(3101).with_tables(tables);
        mis.on = true;
        mis.grid = Some(std::sync::Arc::new(d2r_game::walkability::CollisionGrid { width: 400, height: 400, flags: vec![0; 400 * 400], known: vec![1; 400 * 400], sha256: String::new() }));
        ai.missiles = mis;
        sim.ai = Some(ai);
        let pc = centre_of([100, 100]);
        let player = [pc[0], 0.0, pc[1]];
        let start = centre_of([128, 100]);
        let andy = with_units(|r| r.spawn(sim.fallback_kind(), [start[0], 0.0, start[1]], std::f32::consts::PI));
        a.music.set_script(vec![(0.0, 37)]);
        a.test_level = Some(37);
        let floor = |_: f32, _: f32| Some(0.0);
        let hidden = |_: [f32; 3]| false;
        let dt = 1.0f32 / 60.0;
        let mut cur = 0;
        let mut events: Vec<(f64, String)> = Vec::new();
        let mut seen: Vec<String> = Vec::new();
        for frame in 0..(30 * 60) {
            if frame == 24 * 60 {
                with_units(|r| r.damage(andy, 100_000, "Fire Bolt", Some("firebolt")));
            }
            sim.tick(&Open, &mm::Frame { player, walking: false, dt, floor: &floor, hidden: &hidden });
            let t = frame as f64 / 60.0;
            for e in with_units(|r| r.events_since(&mut cur)) {
                if e.id == andy {
                    let k = format!("{:?}", e.kind);
                    if events.last().map(|l| &l.1) != Some(&k) || matches!(e.kind, UnitEventKind::Taunted) {
                        events.push((t, k));
                    }
                    if matches!(e.kind, UnitEventKind::Died { .. }) {
                        let _ = music::monster_died(&e.monstats);
                    }
                }
            }
            a.tick(player, dt);
            let now = match (a.music.dir.stinger_active(), a.music.dir.song()) {
                (Some((e, Some(_))), _) => format!("stinger {e}"),
                (_, Some(s)) if a.music.dir.voice().is_some() => s.to_owned(),
                _ => "silence".to_owned(),
            };
            if seen.last() != Some(&now) {
                eprintln!("music sample {name} t {:.2} {now}", t);
                seen.push(now);
            }
        }
        drop(a);
        for (t, e) in &events {
            eprintln!("music andariel sample event {t:.2}s {e}");
        }
        let h = super::super::monster_tests::HISTORY.lock().unwrap_or_else(|e| e.into_inner()).clone();
        for (t, e, snd, _) in &h {
            eprintln!("music andariel sample start {t:.2}s {e} -> {snd}");
        }
        eprintln!("music sample written {wav} ({} sound starts)", h.len());
        let taunts: Vec<f64> = events.iter().filter(|e| e.1 == "Taunted").map(|e| e.0).collect();
        assert_eq!(taunts.len(), 1, "exactly one taunt: {events:?}");
        assert!(events.iter().any(|e| e.1.starts_with("Died")), "she dies at 24 s: {events:?}");
        assert!(seen.iter().any(|s| s == "stinger andariel"), "her stinger: {seen:?}");
        assert!(events.iter().any(|e| e.1.contains("AndrialSpray")), "a Poison Spray cast: {events:?}");
    }

    /// The viewer's check through its `monsters` module, which the client does not have (its original runs in
    /// d2r-es-viewer).
    #[test]
    #[ignore = "needs the viewer's monsters module: runs in d2r-es-viewer"]
    fn superunique_death_tick_queues_stingers_once() {}

    /// The unit registry's kill path (monster's death event loop, the music HOOK in
    /// monsters::tick): a registry unit with monstats `andariel` dies -> its Died event ->
    /// `music::monster_died(monstats)` -> the andariel stinger request; a Hell Bovine's death requests
    /// nothing. The filter below is the hook's line.
    #[test]
    fn registry_death_requests_the_boss_stinger() {
        use d2r_render::map_units::{UnitEventKind, UnitKind, UnitRegistry};
        let _serial = super::super::monster_tests::serial();
        let _ = music::take_stinger_requests();
        let mut reg = UnitRegistry::new();
        let mut boss = UnitKind::hell_bovine();
        boss.monstats = "andariel".into();
        let (b, c) = (reg.add_kind(boss), reg.add_kind(UnitKind::hell_bovine()));
        let (ib, ic) = (reg.spawn(b, [10.0, 0.0, 10.0], 0.0), reg.spawn(c, [20.0, 0.0, 10.0], 0.0));
        reg.damage(ic, 1 << 20, "Fire Bolt", None);
        reg.damage(ib, 1 << 20, "Fire Bolt", None);
        let mut cur = 0;
        let events = reg.events_since(&mut cur);
        assert_eq!(events.iter().filter(|e| matches!(e.kind, UnitEventKind::Died { .. })).count(), 2, "{events:?}");
        let got: Vec<_> = events.iter().filter(|e| matches!(e.kind, UnitEventKind::Died { .. })).filter_map(|e| music::monster_died(&e.monstats)).collect();
        assert_eq!(got, ["andariel"]);
        assert_eq!(music::take_stinger_requests().iter().map(|s| s.event).collect::<Vec<_>>(), ["andariel"]);
    }

    /// Kill seam: Andariel killed at 2 s (`music::monster_killed(156)`) requests her stinger through the
    /// game-side queue; the stinger voice starts on the next audio tick; to 6 s.
    #[test]
    fn kill_seam_starts_the_stinger() {
        let _serial = super::super::monster_tests::serial();
        d2r_assets::casc::CascSource::locate().unwrap_or_else(|e| panic!("no installed game: {}", e.0));
        let _ = d2r_assets::gamefiles::init_from_env();
        music::set_music_enabled(true);
        let _ = music::take_stinger_requests();
        let wav = std::env::temp_dir().join("music-kill-seam.wav").display().to_string();
        let mut a = Audio::open(Kind::Capture(wav)).unwrap_or_else(|e| panic!("open: {e}"));
        if !a.music.rules {
            eprintln!("SKIP music kill seam: D2R_MUSIC_RULES=0");
            return;
        }
        a.music.set_script(vec![(0.0, 37)]);
        let dt = 1.0f32 / 60.0;
        let mut started = None;
        for frame in 0..(6 * 60) {
            if frame == 120 {
                assert_eq!(music::monster_killed(156), Some("andariel"));
            }
            a.tick([1000.0, 0.0, 1000.0], dt);
            if started.is_none() && matches!(a.music.dir.stinger_active(), Some(("andariel", Some(_)))) {
                started = Some(frame);
            }
        }
        drop(a);
        let f = started.expect("andariel stinger did not start");
        assert!((120..=150).contains(&f), "stinger voice frame {f}");
    }

    #[test]
    fn host_leave_discards_queued_stingers_even_with_music_disabled() {
        let _serial = super::super::monster_tests::serial();
        struct Restore(bool);
        impl Drop for Restore {
            fn drop(&mut self) {
                music::set_music_enabled(self.0);
                let _ = music::take_stinger_requests();
            }
        }
        let _restore = Restore(music::music_enabled());
        let mixer: Shared = Arc::new(Mutex::new(Mixer::new(48_000, [4, 40])));
        let mut a = Audio::open(Kind::Host(mixer)).unwrap();
        for enabled in [false, true] {
            music::set_music_enabled(enabled);
            a.host_area_tick([0.0; 3], 0.016, Some(2));
            assert!(music::request_stinger("den"));
            a.host_area_tick([0.0; 3], 0.016, None);
            assert!(music::take_stinger_requests().is_empty());
        }
    }

    /// Live Music switch (Options Viewer tab): Rogue Encampment, off at 4 s (the song fades out over
    /// its Fade Out), on at 12 s (the area's song starts again with a new voice), to 20 s.
    #[test]
    fn live_music_switch_capture() {
        let _serial = super::super::monster_tests::serial();
        d2r_assets::casc::CascSource::locate().unwrap_or_else(|e| panic!("no installed game: {}", e.0));
        let _ = d2r_assets::gamefiles::init_from_env();
        let wav = std::env::temp_dir().join("music-live-switch.wav").display().to_string();
        music::set_music_enabled(true);
        let mut a = Audio::open(Kind::Capture(wav.clone())).unwrap_or_else(|e| panic!("open: {e}"));
        a.music.set_script(vec![(0.0, 1)]);
        let dt = 1.0f32 / 60.0;
        let mut seen = Vec::new();
        let mut first_voice = None;
        let mut first_alive_at_10s = true;
        for frame in 0..(20 * 60) {
            match frame {
                240 => music::set_music_enabled(false),
                720 => music::set_music_enabled(true),
                _ => {}
            }
            a.tick([1000.0, 0.0, 1000.0], dt);
            if frame == 200 {
                first_voice = a.music.dir.voice();
            }
            if frame == 600 {
                // 6 s after off: the 5 s fade is over, the first song voice is gone.
                first_alive_at_10s = first_voice.is_some_and(|v| a.mixer.lock().unwrap().playing(v));
            }
            let v = (a.music.dir.song().map(str::to_owned), a.music.dir.voice());
            if seen.last() != Some(&v) {
                eprintln!("frame {frame} t {:.3} song {:?}", a.time, v);
                seen.push(v);
            }
        }
        music::set_music_enabled(true);
        drop(a);
        let town = Some("music_town_1".to_owned());
        assert_eq!(seen.first().map(|v| v.0.clone()), Some(town.clone()), "{seen:?}");
        assert!(seen.contains(&(None, None)), "off did not clear the song: {seen:?}");
        let voices: Vec<u64> = seen.iter().filter(|v| v.0 == town).filter_map(|v| v.1).collect();
        assert_eq!(voices.len(), 2, "on did not start the song again: {seen:?}");
        assert_ne!(voices[0], voices[1]);
        assert_eq!(first_voice, Some(voices[0]));
        assert!(!first_alive_at_10s, "song still playing 6 s after off");
        let bytes = std::fs::read(&wav).unwrap();
        let pcm: Vec<i16> = bytes[44..].chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]])).collect();
        let rms = |s: f64| {
            let r = CAPTURE_RATE as f64;
            let w = &pcm[(s * r) as usize * 2..((s + 1.0) * r) as usize * 2];
            (w.iter().map(|&x| (x as f64 / 32768.0).powi(2)).sum::<f64>() / w.len() as f64).sqrt()
        };
        let per: Vec<f64> = (0..19).map(|s| rms(s as f64)).collect();
        eprintln!("music live switch rms per second {per:.4?}");
        assert!(per[10] < 1e-4, "silence expected while off: {per:?}");
        assert!(per[3] > 1e-3 && per[18] > 1e-3, "song expected while on: {per:?}");
    }
}
