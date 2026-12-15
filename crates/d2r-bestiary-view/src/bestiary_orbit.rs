//! Demand-driven transport between the Bestiary preview and its warm Chaos scene.
use crate::bestiary_stage::{self as stage, LevelGpu, LevelMeta, LevelPixels};
use crate::source::Any;
use std::io::{self, Read, Write};
use std::net::{Ipv4Addr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::{Duration, Instant};

pub const ORBIT_ENV: &str = "D2R_BESTIARY_ORBIT";
pub const EXTENT: [u32; 2] = [1920, 1080];
const MAX_YAW_STEP: f64 = std::f64::consts::TAU / 12.;
const YAW_EPSILON: f64 = 0.003;
const HALF_EPSILON: f32 = 0.001;
const MAX_TILT_STEP_DEG: f32 = 6.;
const TILT_EPSILON: f32 = 0.025;

#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct OrbitRequest {
    pub generation: u64,
    #[serde(flatten)]
    pub camera: OrbitCamera,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct OrbitCamera {
    pub yaw: f32,
    pub half: f32,
    pub tilt_deg: f32,
    pub focus: [f32; 3],
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct OrbitMeta {
    pub request: OrbitRequest,
    pub level: LevelMeta,
}

pub struct OrbitFrame {
    pub meta: OrbitMeta,
    pub pixels: LevelPixels,
}

enum TransferEvent {
    Connected(mpsc::Sender<OrbitRequest>),
    Frame(OrbitFrame),
}

type Reply = Result<TransferEvent, String>;

/// The scene process has just one outstanding request, and can replace it only after publishing a tuple.
pub struct ChildOrbit {
    pub requests: mpsc::Receiver<OrbitRequest>,
    pub frames: mpsc::SyncSender<OrbitFrame>,
}

impl ChildOrbit {
    pub fn connect() -> Result<Option<Self>, Any> {
        let Ok(address) = std::env::var(ORBIT_ENV) else { return Ok(None) };
        let stream = TcpStream::connect(address)?;
        let (request_tx, requests) = mpsc::sync_channel(1);
        let (frames, frame_rx) = mpsc::sync_channel::<OrbitFrame>(1);
        std::thread::Builder::new().name("Bestiary orbit scene transfer".into()).spawn(move || {
            let mut stream = stream;
            while let Ok(request) = read_header::<OrbitRequest>(&mut stream) {
                if request_tx.send(request).is_err() { break; }
                // Resolve parent death even while the scene is settling an outstanding angle.
                let Ok(frame) = frame_rx.recv_timeout(Duration::from_secs(45)) else { break };
                if send_frame(&mut stream, &frame).is_err() { break; }
            }
        })?;
        Ok(Some(Self { requests, frames }))
    }
}

pub struct Orbit {
    commands: Option<mpsc::Sender<OrbitRequest>>,
    frames: mpsc::Receiver<Reply>,
    stop: PathBuf,
    motion: OrbitMotion,
    pub shown: Option<(OrbitMeta, LevelGpu)>,
    pub failure: Option<String>,
}

#[derive(Default)]
pub struct OrbitMotion {
    target: f64,
    applied: Option<(f64, OrbitCamera)>,
    in_flight: Option<(OrbitRequest, f64)>,
    generation: u64,
}

impl OrbitMotion {
    pub fn aim(&mut self, yaw: f32) {
        if !yaw.is_finite() {
            return;
        }
        let delta = f64::from(yaw) - self.target;
        // Recover the continuous drag across 0° so delayed replies cannot reverse its direction.
        self.target += (delta + std::f64::consts::PI).rem_euclid(std::f64::consts::TAU) - std::f64::consts::PI;
    }

    pub fn request(&mut self, mut camera: OrbitCamera, limit_tilt: &impl Fn(OrbitCamera) -> f32) -> Option<OrbitRequest> {
        if self.in_flight.is_some() { return None; }
        let mut next = self.target;
        if let Some((applied, _)) = self.applied {
            // Move the real scene in bounded steps after a long stream or readback stall.
            next = applied + (self.target - applied).clamp(-MAX_YAW_STEP, MAX_YAW_STEP);
        }
        camera.yaw = next.rem_euclid(std::f64::consts::TAU) as f32;
        let [min_tilt, max_tilt] = d2r_ui::bestiary::PREVIEW_TILT_DEG;
        let applied_tilt = self.applied.map_or(0., |(_, c)| c.tilt_deg);
        let requested_tilt = if camera.tilt_deg.is_finite() { camera.tilt_deg.clamp(min_tilt, max_tilt) } else { applied_tilt };
        let unchanged_heading = |yaw: f64, c: OrbitCamera| (next - yaw).abs() < YAW_EPSILON
            && (camera.half - c.half).abs() < HALF_EPSILON && camera.focus == c.focus;
        if self.applied.is_some_and(|(yaw, c)| unchanged_heading(yaw, c) && c.tilt_deg == requested_tilt) {
            return None;
        }
        camera.tilt_deg = requested_tilt.clamp(applied_tilt - MAX_TILT_STEP_DEG, applied_tilt + MAX_TILT_STEP_DEG);
        let limited = limit_tilt(camera);
        camera.tilt_deg = if limited.is_finite() { limited.clamp(min_tilt, max_tilt) } else { applied_tilt.clamp(min_tilt, max_tilt) };
        if self.applied.is_some_and(|(yaw, c)| unchanged_heading(yaw, c) && (camera.tilt_deg - c.tilt_deg).abs() < TILT_EPSILON)
        {
            return None;
        }
        self.generation += 1;
        let request = OrbitRequest { generation: self.generation, camera };
        self.in_flight = Some((request, next));
        Some(request)
    }

    pub fn accept(&mut self, request: OrbitRequest, camera: OrbitCamera) -> Result<bool, &'static str> {
        let Some((expected, applied)) = self.in_flight else { return Err("unsolicited orbit response") };
        if expected != request { return Err("orbit response camera mismatch"); }
        self.in_flight = None;
        // Start on a frame near the latest heading, then keep displaying
        // complete, matched actor and backdrop frames as the orbit catches up.
        if (camera.half - request.camera.half).abs() >= HALF_EPSILON
            || camera.focus != request.camera.focus
            || (self.applied.is_none() && (self.target - applied).abs() > MAX_YAW_STEP)
        {
            return Ok(false);
        }
        self.applied = Some((applied, request.camera));
        Ok(true)
    }
}

impl Orbit {
    pub fn start(root: &Path) -> Result<Self, Any> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
        let address = listener.local_addr()?;
        listener.set_nonblocking(true)?;
        let namespace = format!("orbit-{}-{}", std::process::id(), address.port());
        let (mut process, dir) = stage::spawn_child(&stage::cache_root().join(&namespace), &namespace, [0.; 3], &[stage::stage_h0()], "chaos-sanctuary", root, Some(address))?;
        let stop = dir.join("stop");
        let log = dir.join("child.log");
        println!("906 Bestiary orbit scene pid {} log {}", process.id(), log.display());
        let (commands, requests) = mpsc::channel::<OrbitRequest>();
        let stop_signal = stop.clone();
        let (tx, frames) = mpsc::channel();
        std::thread::Builder::new().name("Bestiary orbit preview transfer".into()).spawn(move || {
            let outcome = (|| -> Result<(), Any> {
                let start = Instant::now();
                let mut stream = loop {
                    if stop_signal.exists() { return Ok(()); }
                    match listener.accept() {
                        Ok((s, _)) => break s,
                        Err(e) if e.kind() == io::ErrorKind::WouldBlock => {}
                        Err(e) => return Err(e.into()),
                    }
                    if let Some(s) = process.try_wait()? { return Err(format!("orbit scene exited {s} before connecting").into()); }
                    if start.elapsed() > Duration::from_secs(45) { return Err("orbit scene connection timed out".into()); }
                    std::thread::sleep(Duration::from_millis(8));
                };
                stream.set_nonblocking(false)?;
                stream.set_nodelay(true)?;
                stream.set_read_timeout(Some(Duration::from_secs(45)))?;
                stream.set_write_timeout(Some(Duration::from_secs(5)))?;
                // The scene connects after setup. Let the next preview update send the current
                // camera so a drag during setup does not queue an obsolete neutral render.
                if tx.send(Ok(TransferEvent::Connected(commands))).is_err() { return Ok(()); }
                while !stop_signal.exists() {
                    let request = match requests.recv_timeout(Duration::from_millis(250)) {
                        Ok(request) => request,
                        Err(mpsc::RecvTimeoutError::Disconnected) => return Ok(()),
                        Err(mpsc::RecvTimeoutError::Timeout) => {
                            if let Some(status) = process.try_wait()? { return Err(format!("orbit scene exited {status} between requests").into()); }
                            continue;
                        }
                    };
                    let started = Instant::now();
                    send_header(&mut stream, &request).map_err(|e| format!("send orbit request {request:?}: {e}"))?;
                    let frame = read_frame(&mut stream, request).map_err(|e| format!("read orbit response {request:?} after {:.2}s: {e}", started.elapsed().as_secs_f64()))?;
                    if tx.send(Ok(TransferEvent::Frame(frame))).is_err() { return Ok(()); }
                }
                Ok(())
            })();
            if let Err(e) = outcome && !stop_signal.exists() {
                let status = process.try_wait().ok().flatten();
                let reason = format!("{e}; child exit {status:?}; {}", log.display());
                eprintln!("906 Bestiary orbit transfer: {reason}");
                let _ = tx.send(Err(reason));
            }
            let _ = std::fs::write(&stop_signal, b"stop\n");
            let _ = process.wait();
        })?;
        Ok(Self { commands: None, frames, stop, motion: OrbitMotion::default(), shown: None, failure: None })
    }

    pub fn update(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, camera: OrbitCamera, limit_tilt: impl Fn(OrbitCamera) -> f32) {
        self.motion.aim(camera.yaw);
        if let Ok(reply) = self.frames.try_recv() {
            match reply {
                Ok(TransferEvent::Connected(commands)) => self.commands = Some(commands),
                Ok(TransferEvent::Frame(frame)) => match self.motion.accept(frame.meta.request, camera) {
                    Ok(true) => {
                        let gpu = stage::upload_level(device, queue, usize::MAX, &frame.pixels);
                        self.shown = Some((frame.meta, gpu));
                    }
                    Ok(false) => {}
                    Err(e) => self.failure = Some(e.into()),
                },
                Err(e) => self.failure = Some(e),
            }
        }
        if self.failure.is_none()
            && let Some(commands) = &self.commands
            && let Some(request) = self.motion.request(camera, &limit_tilt)
            && commands.send(request).is_err()
        {
            self.failure = Some("orbit scene disconnected".into());
        }
    }
}

impl Drop for Orbit {
    fn drop(&mut self) {
        let _ = std::fs::write(&self.stop, b"stop\n");
    }
}

fn send_header(stream: &mut TcpStream, header: &impl serde::Serialize) -> Result<(), Any> {
    let bytes = serde_json::to_vec(header)?;
    stream.write_all(&(bytes.len() as u32).to_le_bytes())?;
    stream.write_all(&bytes)?;
    Ok(())
}

fn read_header<T: serde::de::DeserializeOwned>(stream: &mut TcpStream) -> Result<T, Any> {
    let mut length = [0; 4];
    stream.read_exact(&mut length)?;
    let n = u32::from_le_bytes(length) as usize;
    if n > 16384 { return Err("invalid orbit header length".into()); }
    let mut header = vec![0u8; n];
    stream.read_exact(&mut header)?;
    Ok(serde_json::from_slice(&header)?)
}

fn send_frame(stream: &mut TcpStream, frame: &OrbitFrame) -> Result<(), Any> {
    send_header(stream, &frame.meta)?;
    stream.write_all(&frame.pixels.colour)?;
    stream.write_all(&frame.pixels.depth)?;
    if let Some(key_off) = &frame.pixels.key_off { stream.write_all(key_off)?; }
    Ok(())
}

fn read_frame(stream: &mut TcpStream, request: OrbitRequest) -> Result<OrbitFrame, Any> {
    let meta: OrbitMeta = read_header(stream)?;
    let level = &meta.level;
    if meta.request != request || level.half != request.camera.half { return Err(format!("orbit response camera mismatch: {:?}", meta.request).into()); }
    if [level.width, level.height] != EXTENT || !level.settled || level.key.is_none()
        || !level.view.iter().chain(&level.projection).all(|v| v.is_finite())
    {
        return Err("invalid orbit frame metadata".into());
    }
    let count = (level.width * level.height) as usize;
    let mut plane = |name, bytes| -> Result<Vec<u8>, Any> {
        let mut data = vec![0; bytes];
        stream.read_exact(&mut data).map_err(|e| format!("{name} plane: {e}"))?;
        Ok(data)
    };
    let pixels = LevelPixels { colour: plane("colour", count * 4)?, depth: plane("depth", count * 2)?, key_off: Some(plane("key-off", count * 4)?), extent: (level.width, level.height) };
    Ok(OrbitFrame { meta, pixels })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn orbit_spin_limits_delayed_steps_across_a_full_turn_and_reversal() {
        let mut motion = OrbitMotion::default();
        let camera = OrbitCamera { half: 9.4, ..Default::default() };
        let neutral = |_: OrbitCamera| 0.;
        let start = motion.request(camera, &neutral).unwrap();
        assert_eq!(motion.accept(start, camera), Ok(true));

        motion.aim(40f32.to_radians());
        let first = motion.request(camera, &neutral).unwrap();
        assert!((first.camera.yaw.to_degrees() - 30.).abs() < 1e-4);
        for degrees in (70..=430).step_by(30) {
            motion.aim((degrees % 360) as f32 * std::f32::consts::PI / 180.);
            assert!(motion.request(camera, &neutral).is_none());
        }
        assert_eq!(motion.accept(first, camera), Ok(true));
        for degrees in (60..=420).step_by(30) {
            let step = motion.request(camera, &neutral).unwrap();
            assert!((step.camera.yaw.to_degrees() - (degrees % 360) as f32).abs() < 1e-4);
            assert_eq!(motion.accept(step, camera), Ok(true));
        }
        for degrees in [400, 370, 340, 310] {
            motion.aim((degrees % 360) as f32 * std::f32::consts::PI / 180.);
        }
        for degrees in [390, 360, 330, 310] {
            let step = motion.request(camera, &neutral).unwrap();
            let error = (step.camera.yaw.to_degrees() - (degrees % 360) as f32 + 180.).rem_euclid(360.) - 180.;
            assert!(error.abs() < 1e-4);
            assert_eq!(motion.accept(step, camera), Ok(true));
        }
        assert!(motion.request(camera, &neutral).is_none());
    }

    #[test]
    fn orbit_spin_rejects_stale_camera_on_handoff_or_crop_change() {
        let mut motion = OrbitMotion::default();
        let camera = OrbitCamera { half: 9.4, ..Default::default() };
        let neutral = |_: OrbitCamera| 0.;
        let old = motion.request(camera, &neutral).unwrap();
        let wrong = OrbitRequest { camera: OrbitCamera { yaw: 0.1, ..old.camera }, ..old };
        assert_eq!(motion.accept(wrong, camera), Err("orbit response camera mismatch"));
        motion.aim(90f32.to_radians());
        assert_eq!(motion.accept(old, camera), Ok(false));
        let second = motion.request(camera, &neutral).unwrap();
        let camera = OrbitCamera { half: 6.6, ..camera };
        assert_eq!(motion.accept(second, camera), Ok(false));
        let third = motion.request(camera, &neutral).unwrap();
        assert_eq!(motion.accept(third, camera), Ok(true));
        assert!(motion.request(camera, &neutral).is_none());
    }

    #[test]
    fn tilt_steps_are_bounded_across_the_full_range() {
        let mut motion = OrbitMotion::default();
        let [low, high] = d2r_ui::bestiary::PREVIEW_TILT_DEG;
        let camera = OrbitCamera { half: 6.6, tilt_deg: high, focus: [0., 4., 0.], ..Default::default() };
        let fit = |p: OrbitCamera| p.tilt_deg;
        let mut last = 0.;
        for target in [high, low] {
            let camera = OrbitCamera { tilt_deg: target, ..camera };
            while let Some(request) = motion.request(camera, &fit) {
                let tilt = request.camera.tilt_deg;
                assert!((tilt - last).abs() <= MAX_TILT_STEP_DEG);
                last = tilt;
                assert_eq!(motion.accept(request, camera), Ok(true));
            }
            assert_eq!(last, target);
        }
    }
}
