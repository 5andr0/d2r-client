//! Opt-in app ledger for the independent native window observer.
use super::{GameGeneration, ReturnTo, Screen};
use super::window_session::SessionId;
use serde_json::{Value, json};
use std::fs::{File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};
use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
use winit::window::Window;

const FAULT: &str = "named_attempt_2_before_d2gs";
static ENABLED: AtomicBool = AtomicBool::new(false);

pub(super) fn enabled() -> bool {
    ENABLED.load(Ordering::Acquire)
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct Game {
    pub session: SessionId,
    pub worker: GameGeneration,
    pub route: ReturnTo,
}

#[derive(Clone, Copy)]
pub(super) enum Request {
    NamedJoin,
    CreateGame,
    PrivatePlay,
}

#[derive(Clone, Copy)]
pub(super) enum Closing {
    Awaiting { seq: u64, deadline: Instant },
    Draining,
    Complete,
}

pub(super) struct Trace {
    file: File,
    ack: PathBuf,
    run: String,
    seq: u64,
    identity: Option<(usize, String)>,
    valid: bool,
    last_scene: Option<Screen>,
    named_target: Option<String>,
    fault_pending: bool,
    certified_stage: Option<Game>,
    pub closing: Option<Closing>,
}

fn invalid_input() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, "native lifecycle intake is invalid")
}

fn read_small(path: impl AsRef<std::path::Path>) -> io::Result<Value> {
    let mut bytes = Vec::new();
    File::open(path)?.take(8193).read_to_end(&mut bytes)?;
    if bytes.len() > 8192 {
        return Err(invalid_input());
    }
    serde_json::from_slice(&bytes).map_err(|_| invalid_input())
}

fn pin<'a>(pins: &'a Value, key: &str, len: usize) -> io::Result<&'a str> {
    let value = pins.get(key).and_then(Value::as_str).ok_or_else(invalid_input)?;
    if value.len() != len || !value.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)) {
        return Err(invalid_input());
    }
    Ok(value)
}

impl Trace {
    pub(super) fn open() -> io::Result<Option<Self>> {
        let Some(path) = std::env::var_os("D2R_NATIVE_LIFECYCLE") else { return Ok(None) };
        let intake = std::env::var_os("D2R_NATIVE_LIFECYCLE_INTAKE").ok_or_else(invalid_input)?;
        let pins = read_small(intake)?;
        if pins["schema"].as_str() != Some("d2rvs-native-lifecycle-intake-v1")
            || pins["kind"].as_str() != Some("native") || pins["fault"].as_str() != Some(FAULT)
        {
            return Err(invalid_input());
        }
        let fault_pending = match std::env::var_os("D2R_NATIVE_LIFECYCLE_FAULT") {
            None => false,
            Some(request) if request == std::ffi::OsStr::new(FAULT) => true,
            Some(_) => return Err(invalid_input()),
        };
        let run = pin(&pins, "run", 32)?.to_owned();
        let header = json!({
            "type": "header", "schema": "d2rvs-native-lifecycle-v1", "mode": "native", "stream": "app",
            "pid": std::process::id(), "run": run, "tree": pin(&pins, "tree", 40)?,
            "exe_sha256": pin(&pins, "exe_sha256", 64)?, "observer_sha256": pin(&pins, "observer_sha256", 64)?,
            "renderer_sha256": pin(&pins, "renderer_sha256", 64)?,
        });
        let mut ack = path.clone();
        ack.push(".close-ack.json");
        let ack = PathBuf::from(ack);
        if ack.try_exists()? {
            return Err(invalid_input());
        }
        let mut file = OpenOptions::new().write(true).create_new(true).open(path)?;
        writeln!(file, "{header}")?;
        ENABLED.store(true, Ordering::Release);
        Ok(Some(Self { file, ack, run, seq: 0, identity: None, valid: true, last_scene: None,
            named_target: None, fault_pending, certified_stage: None, closing: None }))
    }

    pub(super) fn mark(&mut self, window: &Window, game: Option<Game>, kind: &'static str, mut fields: Value) -> Option<u64> {
        if !self.valid { return None; }
        let identity = window.window_handle().ok().and_then(|handle| match handle.as_raw() {
            RawWindowHandle::Win32(win32) => Some((win32.hwnd.get() as usize, format!("{:?}", window.id()))),
            _ => None,
        });
        if identity.is_none() || self.identity.as_ref().is_some_and(|known| Some(known) != identity.as_ref()) {
            self.valid = false;
            return None;
        }
        self.identity = identity;
        if let Some(game) = game {
            fields["session"] = json!(game.session.witness_value());
            fields["worker_generation"] = json!(game.worker.witness_value());
            fields["route"] = json!(match game.route { ReturnTo::Lobby => "lobby", ReturnTo::CharacterSelect => "private" });
        }
        self.write(kind, fields)
    }

    fn write(&mut self, kind: &'static str, mut fields: Value) -> Option<u64> {
        if !self.valid { return None; }
        let (hwnd, window_id) = self.identity.as_ref()?;
        fields["type"] = json!(kind);
        fields["seq"] = json!(self.seq + 1);
        fields["pid"] = json!(std::process::id());
        fields["hwnd"] = json!(format!("{hwnd:#x}"));
        fields["window_id"] = json!(window_id);
        if writeln!(self.file, "{fields}").is_err() {
            self.valid = false;
            return None;
        }
        self.seq += 1;
        Some(self.seq)
    }

    pub(super) fn scene(&mut self, window: &Window, screen: Screen) {
        let name = match screen { Screen::Select => "select", Screen::Lobby => "lobby", _ => return };
        if self.last_scene != Some(screen) {
            self.mark(window, None, "realm_present", json!({"screen": name, "scene_submitted": true}));
            self.last_scene = Some(screen);
        }
    }

    /// Returns permission for the separate one-shot fault. The retained name is used only for equality.
    pub(super) fn ticket(&mut self, window: &Window, game: Game, request: Request, requested_name: &str) -> bool {
        let (request, target) = match request {
            Request::NamedJoin => {
                let first = self.named_target.get_or_insert_with(|| requested_name.to_owned());
                ("named_join", if first.eq_ignore_ascii_case(requested_name) { 1 } else { 2 })
            }
            Request::CreateGame => ("create_game", 0),
            Request::PrivatePlay => ("private_play", 0),
        };
        self.last_scene = None;
        let recorded = self.mark(window, Some(game), "ticket_accepted", json!({"request": request, "named_target": target}));
        let fault = recorded.is_some() && self.fault_pending && request == "named_join" && target == 1
            && game.route == ReturnTo::Lobby && game.session.witness_value() == 2;
        if fault { self.fault_pending = false; }
        fault
    }

    // The renderer owner's typed live-stage retirement receipt is the only permitted call site.
    // This donor deliberately leaves it unconnected while StageState still returns Unverified.
    #[allow(dead_code)]
    pub(super) fn certify_stage(&mut self, window: &Window, game: Game, realm_surface_released: bool) {
        if !realm_surface_released { return; }
        if self.mark(window, Some(game), "stage_detached",
            json!({"certified": true, "stage_was_live": true, "realm_surface_released": true})).is_some()
        {
            self.certified_stage = Some(game);
        }
    }

    pub(super) fn stage_certified(&self, game: Game) -> bool {
        self.certified_stage == Some(game)
    }

    pub(super) fn close_requested(&mut self, window: &Window) -> bool {
        let Some(seq) = self.mark(window, None, "native_close_requested", json!({})) else { return false };
        self.closing = Some(Closing::Awaiting { seq, deadline: Instant::now() + Duration::from_secs(5) });
        true
    }

    pub(super) fn close_acknowledged(&self, seq: u64) -> bool {
        read_small(&self.ack).is_ok_and(|ack| ack == json!({"run": self.run, "at_app_seq": seq}))
    }

    pub(super) fn app_exit(&mut self) {
        if matches!(self.closing, Some(Closing::Complete)) {
            // The final census has already verified this identity while the HWND was live.
            self.write("app_exit", json!({"exit_code": 0}));
        }
    }
}
