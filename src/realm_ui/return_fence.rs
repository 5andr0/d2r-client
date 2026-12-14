//! Readiness for the realm route is independent of the window and renderer.
use super::worker::{AcceptedReturn, CommittedReturn, GameGeneration, JoinedGame, ReturnTo, ReturnedGame};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct GameKey {
    pub generation: GameGeneration,
    pub destination: ReturnTo,
}

impl GameKey {
    pub(super) fn of(game: &JoinedGame) -> Self {
        Self { generation: game.generation, destination: game.destination }
    }
}

#[derive(Default)]
pub(super) enum ReturnFence {
    #[default]
    Idle,
    Active(GameKey),
    Returning { key: GameKey, acknowledgement: Option<AcceptedReturn> },
}

impl ReturnFence {
    pub(super) fn in_use(&self) -> bool {
        !matches!(self, Self::Idle)
    }

    pub(super) fn returning(&self) -> bool {
        matches!(self, Self::Returning { .. })
    }

    pub(super) fn active(&self) -> Option<GameKey> {
        match self { Self::Active(key) => Some(*key), _ => None }
    }

    pub(super) fn accept(&mut self, key: GameKey) -> bool {
        if self.in_use() { return false; }
        *self = Self::Active(key);
        true
    }

    pub(super) fn end(&mut self, generation: GameGeneration) -> Option<GameKey> {
        let key = self.active().filter(|key| key.generation == generation)?;
        *self = Self::Returning { key, acknowledgement: None };
        Some(key)
    }

    pub(super) fn observe(&mut self, returned: ReturnedGame) {
        if let Self::Returning { key, acknowledgement } = self
            && acknowledgement.is_none()
        {
            *acknowledgement = returned.accept((key.generation, key.destination));
        }
    }

    pub(super) fn take_acknowledgement(&mut self) -> Option<AcceptedReturn> {
        match self {
            Self::Returning { acknowledgement, .. } => acknowledgement.take(),
            _ => None,
        }
    }

    pub(super) fn finish(&mut self, committed: &CommittedReturn) -> bool {
        let (generation, destination) = committed.key();
        if !matches!(self, Self::Returning { key, .. } if *key == (GameKey { generation, destination })) {
            return false;
        }
        *self = Self::Idle;
        true
    }
}
