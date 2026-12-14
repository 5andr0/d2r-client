//! Event-loop access to the authorized game borrow and the same-window close projection.
use super::checked_handoff::{GameKey, Handoff, NetworkClose, PresenterClose, ReleasedSurface, SurfaceKey, WorldClose};
use super::device_lease::{CertifiedClose, Owner};
use super::leased_open::{self, Borrow, Lease, WorldOpen};
use super::return_fence::GameKey as WorkerKey;
use super::window_session::SessionId;
use crate::world_feed::WorldIdentity;
use crate::world_pointer::ObjectInput;
use d2r_render::world_host::app_device::{AppGpu, ImmutableRetention};
use std::cell::RefCell;
use std::rc::{Rc, Weak};
use std::sync::Arc;
use winit::window::WindowId;

type Key = GameKey<WindowId, SessionId, WorkerKey>;
pub(crate) type GameSurface = SurfaceKey<WindowId, SessionId>;
pub(crate) type ReleasedGameSurface = ReleasedSurface<WindowId, SessionId>;
pub(crate) type SurfaceReplacement = (ReleasedGameSurface, GameSurface);
pub(crate) type DrainEvidence = (GameLease, WorldScope, GameSurface, ReleasedGameSurface);
pub(crate) type WorldTicket = WorldOpen;

/// Keep the strong app lease in the outer event loop. Gameplay can only reserve for its own borrow.
pub(crate) struct GameLease {
    lease: Weak<RefCell<Lease>>,
    borrow: Borrow,
    key: Key,
}

impl GameLease {
    pub(super) fn new(lease: &Rc<RefCell<Lease>>, borrow: Borrow, key: Key) -> Result<Self, String> {
        if borrow.owner != Owner::Game(key.session) {
            return Err("presenter borrow belongs to another game".into());
        }
        Ok(Self { lease: Rc::downgrade(lease), borrow, key })
    }

    pub(crate) fn matches(&self, window: WindowId, session: SessionId) -> bool {
        self.key.window == window && self.key.session == session
    }

    pub(crate) fn gpu(&self) -> &AppGpu { &self.borrow.device }

    pub(crate) fn surface_key(&self, window: WindowId, epoch: u64) -> Result<GameSurface, String> {
        if self.key.window != window || epoch == 0 {
            return Err("presenter surface is outside the authorized game window".into());
        }
        Ok(GameSurface { window, owner: self.borrow.owner, epoch })
    }

    pub(crate) fn world(&self, source: &ObjectInput) -> Result<WorldOpen, String> {
        let lease = self.lease.upgrade().ok_or("outer app device retired")?;
        let mut lease = lease.try_borrow_mut().map_err(|_| "outer app device is already borrowed")?;
        leased_open::world(&mut lease, &self.borrow, self.key.session, source)
    }
}

pub(crate) struct WorldScope {
    pub(crate) identity: WorldIdentity,
    pub(crate) source: ObjectInput,
}

pub(crate) struct CheckedWorld {
    borrow: Borrow,
    scope: WorldScope,
}

impl CertifiedClose<AppGpu, ImmutableRetention, SessionId> for CheckedWorld {
    fn retired_owner(&self) -> Owner<SessionId> { self.borrow.owner }
    fn device(&self) -> &Arc<AppGpu> { &self.borrow.device }
    fn immutable(&self) -> &Arc<ImmutableRetention> { &self.borrow.immutable }
}
impl WorldClose<AppGpu, ImmutableRetention, SessionId> for CheckedWorld {}

pub(crate) struct CheckedPresenter {
    key: Key,
    world: CheckedWorld,
    surface_key: GameSurface,
}

impl PresenterClose<AppGpu, ImmutableRetention, WindowId, SessionId, WorkerKey> for CheckedPresenter {
    type World = CheckedWorld;
    fn world(&self) -> &Self::World { &self.world }
    fn game_key(&self) -> Key { self.key }
    fn surface_key(&self) -> GameSurface { self.surface_key }
}

/// The attach closer supplies this only after taking and dropping the real surface and joining the world owner.
/// A split presenter or an unopened/failed world carries no shared-device proof.
pub(crate) fn project_joined(
    joined: Result<(), String>,
    evidence: Result<Option<DrainEvidence>, String>,
) -> Result<Option<(CheckedPresenter, ReleasedGameSurface)>, String> {
    joined?;
    let Some((lease, scope, surface_key, release)) = evidence? else { return Ok(None) };
    if lease.surface_key(surface_key.window, surface_key.epoch)? != surface_key
        || scope.source.0.is_none()
    {
        return Err("joined gameplay evidence belongs to another scene or surface".into());
    }
    lease.gpu().check_health()?;
    Ok(Some((CheckedPresenter { key: lease.key, world: CheckedWorld { borrow: lease.borrow, scope }, surface_key }, release)))
}

impl CheckedPresenter {
    pub(crate) fn identity(&self) -> WorldIdentity { self.world.scope.identity }
}

/// Consume the network owner's move-only receipt. A wake or terminal outcome has no equivalent API.
pub(super) fn accept_network_close(
    handoff: &mut Handoff<WindowId, SessionId, WorkerKey>,
    receipt: crate::play::NetworkReceipt<SessionId, (WindowId, WorkerKey)>,
) -> Result<(), &'static str> {
    struct Joined(Key);
    impl NetworkClose<WindowId, SessionId, WorkerKey> for Joined {
        fn game_key(&self) -> Key { self.0 }
    }
    let (session, (window, worker)) = receipt.key();
    handoff.network_closed(&Joined(GameKey { window, session, worker }))
}
