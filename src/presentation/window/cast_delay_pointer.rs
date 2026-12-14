//! Authored Winit edges and terrain, real overlay, cast handler and loopback command bytes.
//! The peer supplies state 121 explicitly. A write proves only client dispatch.
use super::{
    CURSOR, PointerCast, PointerHoldGesture, PointerHoldKind, Position, WindowFixture,
    fire_ball47_right_button as right_button,
};
use crate::play::StarterNetwork;
use crate::presentation::window::hand::with_right_button;
use d2_gs::skill_casts::{CastCommand, CastHand, CastRepeat, CastTarget};
use winit::dpi::PhysicalPosition;
use winit::event::{DeviceId, WindowEvent};

const ORB: u16 = 64;
const FIRST: Position = Position { x: 183, y: 204 };
const NEXT: Position = Position { x: 186, y: 201 };

struct PointerSession {
    window: WindowFixture,
    net: StarterNetwork,
}

impl PointerSession {
    fn frame(&mut self, point: Position) -> Vec<PointerCast> {
        self.window.app.ui.as_mut().unwrap().snapshot = self.net.cast_snapshot();
        self.window.frame(true, true, point)
    }

    fn step(
        &mut self,
        press: Option<PointerCast>,
        expected: Option<(CastRepeat, Position)>,
        armed: Option<PointerHoldGesture>,
    ) {
        let command = expected.map(|(repeat, p)| CastCommand {
            hand: CastHand::Right,
            repeat,
            target: CastTarget::Point { x: p.x, y: p.y },
            stand: false,
        });
        let down = self.window.app.ui.as_ref().unwrap().sorc.right_down;
        let actual = with_right_button(down, || self.net.pointer_step(press, command));
        assert_eq!(actual, armed);
        let casts = self.window.feed.take().1;
        if let Some((repeat, p)) = expected {
            let [cast] = casts.as_slice() else { panic!("expected one presentation, got {casts:?}") };
            assert_eq!(cast.skill, u32::from(ORB));
            assert_eq!(cast.held_fire_bolt, repeat == CastRepeat::Held);
            assert_eq!(cast.target_subtile, [f32::from(p.x), f32::from(p.y)]);
        } else {
            assert!(casts.is_empty(), "suppressed input restarted presentation: {casts:?}");
        }
        assert_eq!(self.net.world().hud.mana, Some(100), "only the peer can change mana");
    }

    fn press(&mut self, accepted: bool) -> PointerHoldGesture {
        right_button(&mut self.window, true);
        let presses = self.frame(FIRST);
        let [press] = presses.as_slice() else { panic!("expected one right press, got {presses:?}") };
        let gesture = press.fire_bolt_gesture.expect("physical right edge");
        assert_eq!(gesture.kind, PointerHoldKind::RightGeneric { skill: ORB });
        assert_eq!(gesture.quick_vk, None);
        assert_eq!(self.window.feed.fire_bolt_gesture(), Some(gesture));
        assert!(!self.window.feed.has_fire_bolt_aim(gesture));
        self.step(Some(*press), accepted.then_some((CastRepeat::Press, FIRST)), accepted.then_some(gesture));
        gesture
    }

    fn sample(&mut self, gesture: PointerHoldGesture, point: Position) {
        assert!(self.frame(point).is_empty(), "a held frame emitted another press");
        assert!(self.window.feed.has_fire_bolt_aim(gesture));
    }

    fn cancel_during_delay(&mut self, gesture: PointerHoldGesture, leave: bool) {
        // Cancel with an unconsumed pick. The next network tick can see the clear
        // before any further draw, even while the button stays down outside.
        self.sample(gesture, NEXT);
        let device_id = DeviceId::dummy();
        if leave {
            self.window.app.dispatch_window_event(WindowEvent::CursorLeft { device_id });
        } else {
            right_button(&mut self.window, false);
        }
        assert_eq!(self.window.app.ui.as_ref().unwrap().sorc.right_down, leave);
        assert_eq!(self.window.feed.fire_bolt_gesture(), None);
        assert!(!self.window.feed.has_fire_bolt_aim(gesture));
        self.net.receive_skill_delay(false);
        self.step(None, None, None);
        if leave {
            self.window.app.dispatch_window_event(WindowEvent::CursorEntered { device_id });
            self.window.app.dispatch_window_event(WindowEvent::CursorMoved {
                device_id,
                position: PhysicalPosition::new(CURSOR[0].into(), CURSOR[1].into()),
            });
        }
        assert!(self.frame(NEXT).is_empty());
        assert_eq!(self.window.feed.fire_bolt_gesture(), None);
        self.step(None, None, None);
        if leave {
            right_button(&mut self.window, false);
        }
    }
}

#[test]
#[ignore = "requires installed English UI, classic 1.14d tables and authored mouse state"]
fn right_orb_hold_obeys_confirmed_delay_and_cancel() {
    let window = WindowFixture::new();
    let net = StarterNetwork::caster(window.feed.clone(), ORB);
    let mut session = PointerSession { window, net };
    let mut armed = session.press(true);
    session.net.receive_skill_delay(true);
    session.net.advance_past_cast_timers();
    for point in [FIRST, NEXT] {
        session.sample(armed, point);
        session.step(None, None, Some(armed));
        assert!(!session.window.feed.has_fire_bolt_aim(armed), "a due tick must consume the blocked pick");
    }
    session.net.receive_skill_delay(false);
    session.step(None, None, Some(armed)); // No stale pick on clear.
    session.sample(armed, NEXT);
    session.step(None, Some((CastRepeat::Held, NEXT)), Some(armed));
    assert!(!session.window.feed.has_fire_bolt_aim(armed));

    for leave in [false, true] {
        session.net.receive_skill_delay(true);
        session.net.advance_past_cast_timers();
        session.cancel_during_delay(armed, leave);

        // A new edge refused outside the animation lock never armed a network
        // hold. Its window gesture must also disappear on release or leave.
        let accepted = session.press(true);
        assert_ne!(accepted.edge, armed.edge);
        session.net.receive_skill_delay(true);
        right_button(&mut session.window, false);
        session.net.advance_past_cast_timers();
        session.step(None, None, None);
        let refused = session.press(false);
        assert_ne!(refused.edge, accepted.edge);
        session.cancel_during_delay(refused, leave);
        armed = session.press(true);
        assert_ne!(armed.edge, refused.edge);
    }
}
