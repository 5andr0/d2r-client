//! Read-only, process-local observations of Fury's displayed target at a physical press.
use std::sync::{
    Arc, Weak,
    atomic::{AtomicU64, Ordering},
};

use crate::{world::SkillOwner, world_pointer::ObjectInput};

fn ordinal(sequence: &AtomicU64) -> Option<u64> {
    sequence
        .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |n| n.checked_add(1))
        .ok()
}

#[derive(Default)]
pub struct ConfirmedForm {
    scope: Option<(SkillOwner, ObjectInput)>,
    armed: bool,
    active: Option<(u64, Arc<()>)>,
}

#[derive(Clone, Debug)]
pub struct Activation {
    pub ordinal: u64,
    owner: SkillOwner,
    source: ObjectInput,
    // Only the reducer owns a strong reference. A snapshot cannot keep an old activation live.
    lifetime: Weak<()>,
}

impl ConfirmedForm {
    pub fn configured() -> Option<Self> {
        (std::env::var("D2R_FURY_248_OBSERVER").as_deref() == Ok("1")).then(Self::default)
    }

    pub fn observe(
        &mut self,
        owner: Option<SkillOwner>,
        source: &ObjectInput,
        wolf: Option<bool>,
    ) {
        let Some(owner) = owner.filter(|_| source.identity() != 0 && source.live()) else {
            *self = Self::default();
            return;
        };
        if !self
            .scope
            .as_ref()
            .is_some_and(|(o, s)| *o == owner && s == source)
        {
            self.scope = Some((owner, source.clone()));
            self.active = None;
            // A replacement assignment can inherit a true bit for the same numeric player ID.
            self.armed = false;
        }
        if wolf != Some(true) {
            self.active = None;
            self.armed = true;
        } else if self.armed && self.active.is_none() {
            static NEXT: AtomicU64 = AtomicU64::new(1);
            self.active = ordinal(&NEXT).map(|id| (id, Arc::new(())));
        }
    }

    pub fn snapshot(&self) -> Option<Activation> {
        let (owner, source) = self.scope.as_ref()?;
        let (ordinal, lifetime) = self.active.as_ref()?;
        Some(Activation {
            ordinal: *ordinal,
            owner: *owner,
            source: source.clone(),
            lifetime: Arc::downgrade(lifetime),
        })
    }
}

#[cfg(feature = "world")]
pub struct Displayed {
    frame: u64,
    form: Activation,
    hands: [Option<u16>; 2],
    world: crate::world_feed::WorldIdentity,
    placement: u64,
    ground_assignment: u64,
    target: crate::monster_view::ActorKey,
    cursor: [f32; 2],
}

#[cfg(feature = "world")]
impl Displayed {
    pub fn presented(
        snapshot: &super::Snapshot,
        target: crate::monster_view::ActorKey,
        cursor: [f32; 2],
    ) -> Option<Self> {
        let form = snapshot.fury_form.as_ref()?;
        let hero = snapshot.world_hero?;
        let movement = snapshot.movement?;
        let world = snapshot.world_identity?;
        let hands = [snapshot.hud.left_skill, snapshot.hud.right_skill];
        if !hands.contains(&Some(248))
            || Some(form.owner) != snapshot.hud.skill_owner
            || form.owner.generation_for(hero.player).is_none()
            || hero.world != world
            || movement.session_start.is_none()
            || movement.life != crate::play::movement::LifeState::Alive
            || snapshot.object_input != form.source
            || !form.source.live()
            || form.lifetime.strong_count() == 0
            || !snapshot
                .wire
                .as_ref()?
                .unit_states
                .iter()
                .any(|(unit, states)| *unit == (0, hero.player) && states.contains(&139))
        {
            return None;
        }
        static NEXT: AtomicU64 = AtomicU64::new(1);
        Some(Self {
            frame: ordinal(&NEXT)?,
            form: form.clone(),
            hands,
            world,
            placement: movement.placement_epoch,
            ground_assignment: movement.ground_assignment,
            target,
            cursor,
        })
    }

    pub fn press(self, left: bool, edge: u64, cursor: [f32; 2]) {
        use std::io::Write;
        let hand = if left { 0 } else { 1 };
        if self.hands[hand] != Some(248)
            || cursor != self.cursor
            || !self.form.source.live()
            || self.form.lifetime.strong_count() == 0
        {
            return;
        }
        let (player, assignment) = self.form.owner.assignment();
        let button = if left { "left" } else { "right" };
        let _ = writeln!(
            std::io::stderr().lock(),
            "fury-248 displayed-press frame={} button={} edge={} pixel={:?} player={} assignment={} world={:?} placement={} ground_assignment={} activation={} displayed_target={} spawn={}",
            self.frame,
            button,
            edge,
            cursor,
            player,
            assignment,
            self.world,
            self.placement,
            self.ground_assignment,
            self.form.ordinal,
            self.target.id.0,
            self.target.spawn
        );
    }
}
