//! Consumes owner receipts at the shared-device cutover. The standalone path does not use this gate.
use super::device_lease::{AppDevice, CertifiedClose, Owner, SceneUse};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct GameKey<W, G, K> {
    pub window: W,
    pub session: G,
    pub worker: K,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct SurfaceKey<W, G> {
    pub window: W,
    pub owner: Owner<G>,
    pub epoch: u64,
}

/// Held around the actual surface owner. Release consumes its surface or the Gfx that owns it.
pub(crate) struct SurfaceOwner<S, W, G> {
    key: SurfaceKey<W, G>,
    surface: S,
}

pub(crate) struct ReleasedSurface<W, G>(SurfaceKey<W, G>);

impl<S, W: Copy, G: Copy> SurfaceOwner<S, W, G> {
    pub(crate) fn new(surface: S, key: SurfaceKey<W, G>) -> Self { Self { surface, key } }
    pub(crate) fn key(&self) -> SurfaceKey<W, G> { self.key }
    pub(crate) fn inner(&self) -> &S { &self.surface }
    pub(crate) fn inner_mut(&mut self) -> &mut S { &mut self.surface }

    pub(crate) fn release(self) -> ReleasedSurface<W, G> {
        drop(self.surface);
        ReleasedSurface(self.key)
    }
}

/// Implement only for a receipt issued by the Stage closer after joining the actual live slot.
pub(super) trait StageClose<D, R, G>: CertifiedClose<D, R, G> {
    fn was_live_stage(&self) -> bool;
}

/// The world owner certifies final close, including any previous level closers, or proves no world opened.
pub(super) trait WorldClose<D, R, G>: CertifiedClose<D, R, G> {}

/// The gameplay presenter has joined its owned closer and carries its exact final world receipt.
/// A pending/previous level close and a raw Drained event cannot provide this authority.
pub(super) trait PresenterClose<D, R, W, G, K> {
    type World: WorldClose<D, R, G>;
    fn world(&self) -> &Self::World;
    fn game_key(&self) -> GameKey<W, G, K>;
    fn surface_key(&self) -> SurfaceKey<W, G>;
}

/// Issued by the network slot after join and checked cleanup, or a proved failure to spawn.
pub(super) trait NetworkClose<W, G, K> {
    fn game_key(&self) -> GameKey<W, G, K>;
}

/// Issued by the realm return fence after consuming the entire matching GameReturned batch.
pub(super) trait RealmReturned<K> {
    fn worker(&self) -> K;
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum Render<W, G> {
    ClosingStage(SurfaceKey<W, G>),
    StageClosed,
    Attaching,
    Attached(SurfaceKey<W, G>),
    Closed,
}

pub(super) struct Handoff<W, G, K> {
    key: GameKey<W, G, K>,
    render: Render<W, G>,
    last_surface_epoch: u64,
    network_closed: bool,
    notified: bool,
    returned: bool,
}

impl<W: Copy + Eq, G: Copy + Ord, K: Copy + Eq> Handoff<W, G, K> {
    pub(super) fn start<D, R>(
        lease: &mut AppDevice<D, R, G>,
        key: GameKey<W, G, K>,
        surface: SurfaceKey<W, G>,
    ) -> Result<Self, &'static str> {
        if key.window != surface.window || surface.epoch == 0 || lease.realm()?.owner != surface.owner {
            return Err("realm surface is outside the current window or scene");
        }
        lease.start_handoff(key.session)?;
        Ok(Self {
            key, render: Render::ClosingStage(surface), last_surface_epoch: surface.epoch,
            network_closed: false, notified: false, returned: false,
        })
    }

    pub(super) fn stage_closed<D, R>(
        &mut self, lease: &mut AppDevice<D, R, G>, surface: ReleasedSurface<W, G>,
        receipt: &impl StageClose<D, R, G>,
    ) -> Result<(), &'static str> {
        if self.render != Render::ClosingStage(surface.0) || !receipt.was_live_stage() {
            return Err("stage handoff requires the live Stage close and current surface release");
        }
        lease.realm_closed(self.key.session, receipt)?;
        self.render = Render::StageClosed;
        Ok(())
    }

    pub(super) fn begin_attach<D, R>(
        &mut self, lease: &mut AppDevice<D, R, G>,
    ) -> Result<SceneUse<D, R, G>, &'static str> {
        if self.render != Render::StageClosed || self.network_closed {
            return Err("game presentation requires the checked Stage close and live network slot");
        }
        let borrowed = lease.attach_game(self.key.session)?;
        self.render = Render::Attaching;
        Ok(borrowed)
    }

    pub(super) fn presenter_attached(&mut self, surface: SurfaceKey<W, G>) -> Result<(), &'static str> {
        if self.render != Render::Attaching || !self.is_current_game_surface(surface) {
            return Err("gameplay presentation has an incompatible surface owner or epoch");
        }
        self.render = Render::Attached(surface);
        self.last_surface_epoch = surface.epoch;
        Ok(())
    }

    pub(super) fn replace_game_surface(
        &mut self, retired: ReleasedSurface<W, G>, fresh: SurfaceKey<W, G>,
    ) -> Result<(), &'static str> {
        if self.render != Render::Attached(retired.0) || !self.is_current_game_surface(fresh) {
            return Err("gameplay replaced the wrong surface or reused its epoch");
        }
        self.last_surface_epoch = fresh.epoch;
        self.render = Render::Attached(fresh);
        Ok(())
    }

    pub(super) fn presenter_closed<D, R>(
        &mut self, lease: &mut AppDevice<D, R, G>, surface: ReleasedSurface<W, G>,
        receipt: &impl PresenterClose<D, R, W, G, K>,
    ) -> Result<(), &'static str> {
        if self.render != Render::Attached(surface.0) || receipt.surface_key() != surface.0
            || receipt.game_key() != self.key
        {
            return Err("presenter close is outside the current game or surface");
        }
        lease.game_closed(self.key.session, receipt.world())?;
        self.render = Render::Closed;
        Ok(())
    }

    pub(super) fn poll_never_attached<D, R>(
        &mut self, lease: &mut AppDevice<D, R, G>,
    ) -> Result<bool, &'static str> {
        if self.render != Render::StageClosed {
            return Err("never-attached return requires the Stage to finish before attach");
        }
        if !self.network_closed {
            return Ok(false);
        }
        lease.game_never_attached(self.key.session)?;
        self.render = Render::Closed;
        Ok(true)
    }

    pub(super) fn network_closed(&mut self, receipt: &impl NetworkClose<W, G, K>) -> Result<(), &'static str> {
        if self.network_closed || receipt.game_key() != self.key {
            return Err("network close is stale or already consumed");
        }
        self.network_closed = true;
        Ok(())
    }

    pub(super) fn can_notify_realm(&self) -> bool {
        self.render == Render::Closed && self.network_closed && !self.notified
    }

    pub(super) fn take_realm_return_request(&mut self) -> Option<GameKey<W, G, K>> {
        if !self.can_notify_realm() {
            return None;
        }
        self.notified = true;
        Some(self.key)
    }

    pub(super) fn return_to_realm<D, R>(
        &mut self, lease: &mut AppDevice<D, R, G>, receipt: &impl RealmReturned<K>,
    ) -> Result<SceneUse<D, R, G>, &'static str> {
        if !self.notified || self.returned || receipt.worker() != self.key.worker {
            return Err("realm return requires both checked drains and the exact realm acknowledgement");
        }
        let borrowed = lease.reopen_realm(self.key.session)?;
        self.returned = true;
        Ok(borrowed)
    }

    /// The realm closed after both checked drains, so no realm acknowledgement can come (a closed
    /// Battle.net session, or a realm step that failed after the game). The window takes the realm surface back for
    /// its recovery sign-in; the device lease still requires the certified game close (`reopen_realm`).
    pub(super) fn return_to_closed_realm<D, R>(&mut self, lease: &mut AppDevice<D, R, G>) -> Result<SceneUse<D, R, G>, &'static str> {
        if !self.notified || self.returned {
            return Err("closed realm return requires both checked drains");
        }
        let borrowed = lease.reopen_realm(self.key.session)?;
        self.returned = true;
        Ok(borrowed)
    }

    fn is_current_game_surface(&self, surface: SurfaceKey<W, G>) -> bool {
        surface.window == self.key.window && surface.owner == Owner::Game(self.key.session)
            && surface.epoch > self.last_surface_epoch
    }
}

/// A realm that closed while the game returned (PvPGN/MadWars close the MCP connection during a
/// game; z54b exited with "realm closed before the checked GameReturned acknowledgement") gives the window the realm
/// surface back exactly once, and only after both checked drains.
#[cfg(test)]
mod closed_return_tests {
    use std::sync::Arc;

    use super::*;

    type Key = GameKey<u8, u32, u8>;

    struct Retired {
        owner: Owner<u32>,
        device: Arc<()>,
        immutable: Arc<()>,
    }
    impl CertifiedClose<(), (), u32> for Retired {
        fn retired_owner(&self) -> Owner<u32> { self.owner }
        fn device(&self) -> &Arc<()> { &self.device }
        fn immutable(&self) -> &Arc<()> { &self.immutable }
    }
    impl StageClose<(), (), u32> for Retired {
        fn was_live_stage(&self) -> bool { true }
    }
    impl WorldClose<(), (), u32> for Retired {}

    struct Presenter {
        world: Retired,
        key: Key,
        surface: SurfaceKey<u8, u32>,
    }
    impl PresenterClose<(), (), u8, u32, u8> for Presenter {
        type World = Retired;
        fn world(&self) -> &Retired { &self.world }
        fn game_key(&self) -> Key { self.key }
        fn surface_key(&self) -> SurfaceKey<u8, u32> { self.surface }
    }

    struct Network(Key);
    impl NetworkClose<u8, u32, u8> for Network {
        fn game_key(&self) -> Key { self.0 }
    }

    #[test]
    fn a_realm_closed_during_the_game_return_reopens_the_realm_surface_once() {
        let (device, immutable) = (Arc::new(()), Arc::new(()));
        let mut lease: AppDevice<(), (), u32> = AppDevice::new(device.clone(), immutable.clone());
        let key = Key { window: 1, session: 7, worker: 3 };
        let realm = lease.realm().unwrap().owner;
        let stage = SurfaceKey { window: 1, owner: realm, epoch: 1 };
        let mut flow = Handoff::start(&mut lease, key, stage).unwrap();
        let retired = |owner| Retired { owner, device: device.clone(), immutable: immutable.clone() };
        flow.stage_closed(&mut lease, ReleasedSurface(stage), &retired(realm)).unwrap();
        flow.begin_attach(&mut lease).unwrap();
        let game = SurfaceKey { window: 1, owner: Owner::Game(7), epoch: 2 };
        flow.presenter_attached(game).unwrap();
        // the realm closes while the game is still drawn: no closed return before both drains
        assert!(flow.return_to_closed_realm(&mut lease).is_err());
        flow.presenter_closed(&mut lease, ReleasedSurface(game), &Presenter { world: retired(Owner::Game(7)), key, surface: game }).unwrap();
        flow.network_closed(&Network(key)).unwrap();
        assert!(flow.return_to_closed_realm(&mut lease).is_err(), "the realm return request comes first");
        assert_eq!(flow.take_realm_return_request(), Some(key));
        let back = flow.return_to_closed_realm(&mut lease).expect("the closed realm return recovers");
        assert_eq!(back.owner, Owner::Realm(2), "a fresh realm surface generation");
        assert!(flow.return_to_closed_realm(&mut lease).is_err(), "the closed return happens once");
        assert!(lease.realm().is_ok(), "the realm owns the device again");
    }
}
