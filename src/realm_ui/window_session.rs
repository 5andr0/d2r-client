//! Session transitions for an attached gameplay presenter on the realm window.
//!
//! The outer event loop supplies the window once. A confirmed realm ticket gives
//! the network worker exclusive ownership of that ticket. The realm may accept
//! another ticket only after the network, presenter and realm workers finish
//! the previous game's return. These transitions do not create or present a window.

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct SessionId(u64);

impl SessionId {
    pub(super) fn witness_value(self) -> u64 {
        self.0
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Origin {
    Lobby,
    PrivatePlay,
}

/// The only ticket to start this session. Keep the ticket out of diagnostics.
pub(crate) struct Start<T> {
    pub id: SessionId,
    pub ticket: T,
}

#[derive(Clone, Copy)]
struct Game {
    id: SessionId,
    origin: Origin,
    connected: bool,
}

#[derive(Clone, Copy)]
struct Draining {
    game: Game,
    network_done: bool,
    presenter_done: bool,
    quit: bool,
}

#[derive(Clone, Copy)]
enum State {
    Realm,
    Loading(Game),
    Playing(Game),
    Draining(Draining),
    Returning(SessionId),
    Closed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Phase {
    Realm,
    Loading,
    Playing,
    Draining,
    Returning,
    Closed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Event {
    LogonConfirmed,
    FirstWorldPresented,
    SaveAndExit,
    PresenterFailed,
    NetworkDrained,
    PresenterDrained,
    RealmReady,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Completion {
    Return { id: SessionId, origin: Origin, connected: bool },
    Quit,
}

/// Requests for the owning event loop to apply once.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Effects {
    pub stop_network: Option<SessionId>,
    pub release_presenter: Option<SessionId>,
    pub complete: Option<Completion>,
}

pub(crate) struct WindowSession<W> {
    window: W,
    state: State,
    next_id: u64,
}

impl<W> WindowSession<W> {
    pub(crate) fn new(window: W) -> Self {
        Self { window, state: State::Realm, next_id: 0 }
    }

    pub(crate) fn window(&self) -> &W {
        &self.window
    }

    /// The caller takes a confirmed Joined ticket from the realm frontend.
    pub(crate) fn accept<T>(&mut self, ticket: T, origin: Origin) -> Result<Start<T>, T> {
        if !matches!(self.state, State::Realm) {
            return Err(ticket);
        }
        self.next_id += 1;
        let id = SessionId(self.next_id);
        self.state = State::Loading(Game { id, origin, connected: false });
        Ok(Start { id, ticket })
    }

    /// The event loop routes input, drawing, and return according to this phase.
    pub(crate) fn phase(&self) -> Phase {
        match self.state {
            State::Realm => Phase::Realm,
            State::Loading(_) => Phase::Loading,
            State::Playing(_) => Phase::Playing,
            State::Draining(_) => Phase::Draining,
            State::Returning(_) => Phase::Returning,
            State::Closed => Phase::Closed,
        }
    }

    pub(crate) fn event(&mut self, id: SessionId, event: Event) -> Effects {
        match (self.state, event) {
            (State::Loading(mut game), Event::LogonConfirmed) if game.id == id => {
                game.connected = true;
                self.state = State::Loading(game);
            }
            (State::Loading(game), Event::FirstWorldPresented) if game.id == id && game.connected => {
                self.state = State::Playing(game);
            }
            (State::Loading(game) | State::Playing(game), Event::SaveAndExit | Event::PresenterFailed)
                if game.id == id =>
            {
                return self.drain(game, false, false);
            }
            (State::Loading(game) | State::Playing(game), Event::NetworkDrained) if game.id == id => {
                return self.drain(game, true, false);
            }
            (State::Draining(mut pending), Event::NetworkDrained | Event::PresenterDrained)
                if pending.game.id == id =>
            {
                match event {
                    Event::NetworkDrained => pending.network_done = true,
                    _ => pending.presenter_done = true,
                }
                return self.complete(pending);
            }
            (State::Returning(returning), Event::RealmReady) if returning == id => {
                self.state = State::Realm;
            }
            _ => {}
        }
        Effects::default()
    }

    /// Closed invalidated this return. Recover sign-in without reusing the session ID.
    pub(crate) fn abandon_return(&mut self) -> bool {
        if !matches!(self.state, State::Returning(_)) { return false; }
        self.state = State::Realm;
        true
    }

    /// Native CloseRequested is terminal. Save and Exit goes through event().
    pub(crate) fn close_window(&mut self) -> Effects {
        match self.state {
            State::Loading(game) | State::Playing(game) => self.drain(game, false, true),
            State::Draining(mut pending) => {
                pending.quit = true;
                self.complete(pending)
            }
            State::Realm | State::Returning(_) => {
                self.state = State::Closed;
                Effects { complete: Some(Completion::Quit), ..Effects::default() }
            }
            State::Closed => Effects::default(),
        }
    }

    fn drain(&mut self, game: Game, network_done: bool, quit: bool) -> Effects {
        self.state = State::Draining(Draining { game, network_done, presenter_done: false, quit });
        Effects {
            stop_network: (!network_done).then_some(game.id),
            release_presenter: Some(game.id),
            complete: None,
        }
    }

    fn complete(&mut self, pending: Draining) -> Effects {
        if !pending.network_done || !pending.presenter_done {
            self.state = State::Draining(pending);
            return Effects::default();
        }
        let game = pending.game;
        let complete = if pending.quit {
            self.state = State::Closed;
            Completion::Quit
        } else {
            self.state = State::Returning(game.id);
            Completion::Return { id: game.id, origin: game.origin, connected: game.connected }
        };
        Effects { complete: Some(complete), ..Effects::default() }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A unique window token and a non-cloneable payload stand in for the OS window and ticket.
    struct Token(u32);
    struct Ticket(u32);

    fn accept(host: &mut WindowSession<Box<Token>>, origin: Origin, serial: u32) -> SessionId {
        let start = host.accept(Ticket(serial), origin).ok().expect("one ticket accepted");
        assert_eq!(start.ticket.0, serial);
        start.id
    }

    #[test]
    fn held_window_accepts_lobby_then_private_play_after_save_and_exit() {
        let mut host = WindowSession::new(Box::new(Token(19)));
        let original = std::ptr::from_ref(host.window().as_ref());
        for (i, origin) in [Origin::Lobby, Origin::PrivatePlay, Origin::Lobby].into_iter().enumerate() {
            let id = accept(&mut host, origin, i as u32);
            assert!(host.accept(Ticket(100), origin).is_err());
            assert_eq!(host.event(id, Event::FirstWorldPresented), Effects::default());
            assert_ne!(host.phase(), Phase::Playing);
            host.event(id, Event::LogonConfirmed);
            assert_ne!(host.phase(), Phase::Playing);
            host.event(id, Event::FirstWorldPresented);
            assert_eq!(host.phase(), Phase::Playing);
            let stop = host.event(id, Event::SaveAndExit);
            assert_eq!((stop.stop_network, stop.release_presenter), (Some(id), Some(id)));
            assert_ne!(host.phase(), Phase::Playing);
            assert_eq!(host.event(id, Event::SaveAndExit), Effects::default());
            assert_eq!(host.event(id, Event::PresenterDrained), Effects::default());
            assert!(host.accept(Ticket(101), origin).is_err());
            assert_eq!(host.event(id, Event::NetworkDrained).complete,
                Some(Completion::Return { id, origin, connected: true }));
            assert_eq!(host.phase(), Phase::Returning);
            assert!(host.accept(Ticket(102), origin).is_err());
            assert_eq!(host.event(id, Event::NetworkDrained), Effects::default());
            host.event(id, Event::RealmReady);
            assert_eq!(host.phase(), Phase::Realm);
            assert_eq!(std::ptr::from_ref(host.window().as_ref()), original);
            assert_eq!(host.window().0, 19);
        }
    }

    #[test]
    fn failed_logon_waits_until_return_and_old_events_cannot_activate_a_new_game() {
        let mut host = WindowSession::new(Box::new(Token(21)));
        let first = accept(&mut host, Origin::Lobby, 1);
        let done = host.event(first, Event::NetworkDrained);
        assert_eq!((done.stop_network, done.release_presenter), (None, Some(first)));
        assert_eq!(host.event(first, Event::PresenterDrained).complete,
            Some(Completion::Return { id: first, origin: Origin::Lobby, connected: false }));
        assert!(host.accept(Ticket(9), Origin::PrivatePlay).is_err());
        host.event(first, Event::RealmReady);
        let second = accept(&mut host, Origin::PrivatePlay, 2);
        assert_ne!(first, second);
        for event in [Event::LogonConfirmed, Event::FirstWorldPresented, Event::NetworkDrained, Event::RealmReady] {
            assert_eq!(host.event(first, event), Effects::default());
        }
        assert_ne!(host.phase(), Phase::Playing);
        host.event(second, Event::LogonConfirmed);
        host.event(second, Event::FirstWorldPresented);
        assert_eq!(host.phase(), Phase::Playing);
    }

    #[test]
    fn native_close_during_open_or_teardown_quits_once_after_both_resources_drain() {
        for started_draining in [false, true] {
            let mut host = WindowSession::new(Box::new(Token(29)));
            let id = accept(&mut host, Origin::PrivatePlay, 7);
            if started_draining {
                assert_eq!(host.event(id, Event::PresenterFailed).stop_network, Some(id));
            }
            let close = host.close_window();
            assert_eq!(close.stop_network, (!started_draining).then_some(id));
            assert_eq!(close.release_presenter, (!started_draining).then_some(id));
            assert_eq!(host.event(id, Event::LogonConfirmed), Effects::default());
            assert_eq!(host.event(id, Event::NetworkDrained), Effects::default());
            assert_eq!(host.event(id, Event::PresenterDrained).complete, Some(Completion::Quit));
            assert_eq!(host.close_window(), Effects::default());
            assert!(host.accept(Ticket(8), Origin::Lobby).is_err());
            assert_eq!(host.window().0, 29);
        }
    }
}
