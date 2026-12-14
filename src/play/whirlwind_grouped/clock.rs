// CPU fixture for the fitted actor's exact adoption, clock and retirement methods.
// Only the loaded slot, competing layers, ground state and fade endpoint are modeled.
#[path = "../../../../d2r-engine/crates/d2r-render-actor/src/map_actor/owner_pose.rs"]
pub(super) mod owner_pose;
use owner_pose::{ActiveSpin, Channel, Resident};

pub(super) const CLIP: &str = "1hs_whirlwind";
pub(super) const DURATION: f32 = 1.0; // Same fixture slot as the accepted actor-clock controls.

struct Slot;
impl Slot {
    fn duration(&self, clip: &str) -> Result<f32, ()> {
        (clip == CLIP).then_some(DURATION).ok_or(())
    }
}
#[derive(Clone, Copy)]
struct Spell;
impl Spell { fn sample_after(self, _: f32) -> Result<f32, f32> { unreachable!() } }
struct Layer;
impl Layer { fn active(&self) -> bool { false } }
struct Graph { run: u8, idle: u8 }
struct Loco { rate: f32 }

pub(super) struct Actor {
    action: Option<(String, f32)>,
    pub(super) action_serial: u64,
    owner_spin: Option<ActiveSpin>,
    classic_spell_pose: Option<Spell>,
    runcast: Layer,
    set: Slot,
    action_rate: f32,
    clip_t: f32,
    running: bool,
    graph: Graph,
    fade: Option<u8>,
    ground_loop: Option<u64>,
    loco: Loco,
}
impl Actor {
    pub(super) fn ordinary(serial: u64) -> Self {
        Self { action: Some((CLIP.into(), 0.75)), action_serial: serial, owner_spin: None,
            classic_spell_pose: None, runcast: Layer, set: Slot, action_rate: 1.0,
            clip_t: 0.125, running: false, graph: Graph { run: 1, idle: 0 }, fade: None,
            ground_loop: Some(11), loco: Loco { rate: 1.0 } }
    }
    fn action(&self) -> Option<&str> { self.action.as_ref().map(|(clip, _)| clip.as_str()) }
    fn clock(&self) -> f32 { self.action.as_ref().unwrap().1 }
    fn segment(&self, clock: &f32) -> Result<f32, ()> { Ok(*clock) }
    fn fade_between(&self, _: &f32, state: u8, _: f32) -> Option<u8> { Some(state) }
    fn held_time(&self, _: &str, _: f32, next: f32) -> f32 { next }
    fn action_duration(&self, clip: &str) -> Result<f32, ()> { self.set.duration(clip) }
    pub(super) fn assert_held(&mut self, local: Resident) {
        assert_eq!(self.owner_spin.as_ref().unwrap().channel, Channel { resident: local, action_serial: self.action_serial });
        assert!(self.ground_loop.is_none());
        let before = self.action.as_ref().unwrap().1;
        let (action, ground) = self.step_clips(self.action.clone(), self.clip_t, 0.5, false);
        assert_eq!(action.as_ref().unwrap().1, (before + 0.5) % DURATION);
        assert_eq!(ground, 0.125);
        self.action = action;
    }
    pub(super) fn assert_cut(&self) {
        assert!(self.owner_spin.is_none() && self.action.is_none());
        assert_eq!(self.fade, Some(self.graph.idle));
    }
    pub(super) fn assert_ordinary(&self) {
        assert!(self.owner_spin.is_none());
        assert_eq!(self.action.as_ref().unwrap().1, 0.75);
        assert_eq!(self.ground_loop, Some(11));
    }
    pub(crate) fn adopt_owner_spin(&mut self, pose: &owner_pose::OwnerPose, local: owner_pose::Resident) -> bool {
        let Some((clip, t)) = &self.action else { return false };
        let current = owner_pose::Channel { resident: local, action_serial: self.action_serial };
        let Some(spin) = pose.select(current, clip) else { return false };
        if self.classic_spell_pose.is_some() || self.runcast.active()
            || self.set.duration(clip).ok() != Some(spin.duration) || spin.sample(*t).is_none()
        {
            return false;
        }
        if let Some(active) = &self.owner_spin {
            return active.channel == current;
        }
        self.owner_spin = Some(spin.clone());
        self.clear_ground_loop();
        true
    }
    fn owner_spin_for(&self, clip: &str) -> Option<&owner_pose::ActiveSpin> {
        self.owner_spin.as_ref().filter(|spin| spin.matches(self.action_serial, clip))
    }
    pub(crate) fn retire_owner_spin(&mut self, channel: owner_pose::Channel) -> bool {
        let Some(spin) = self.action().and_then(|clip| self.owner_spin_for(clip)) else { return false };
        if spin.channel != channel {
            return false;
        }
        let before = self.segment(&self.clock()).ok();
        self.owner_spin = None;
        self.action = None;
        self.action_rate = 1.;
        self.clip_t = 0.;
        let state = if self.running { self.graph.run } else { self.graph.idle };
        self.fade = before.and_then(|out| self.fade_between(&out, state, 0.));
        true
    }
    pub(crate) fn clear_ground_loop(&mut self) {
        self.ground_loop = None;
    }
    fn step_clips(&self, action: Option<(String, f32)>, clip_t: f32, dt: f32, restart: bool) -> (Option<(String, f32)>, f32) {
        let dt = dt.max(0.);
        match action {
            Some((c, t)) => {
                if let Some(pose) = self.classic_spell_pose {
                    return match pose.sample_after(dt) {
                        Ok(sample) => (Some((c, sample)), clip_t),
                        Err(after) => (None, if restart { 0.0 } else { after }),
                    };
                }
                if let Some(sample) = self.owner_spin_for(&c).and_then(|spin| spin.sample(t + dt)) {
                    return (Some((c, sample)), clip_t);
                }
                let n = self.held_time(&c, t, t + dt);
                let d = self.action_duration(&c).unwrap_or(0.);
                if n < d {
                    (Some((c, n)), clip_t)
                } else if restart {
                    (None, 0.)
                } else {
                    (None, n - d)
                }
            }
            None if restart => (None, 0.),
            None => (None, clip_t + dt * self.loco.rate), // The locomotion rate (1.0 outside the client)
        }
    }
}
