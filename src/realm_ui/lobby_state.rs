//! The lobby screens' host state: the channel members the worker reads from the chat statstrings,
//! the window's right click, and the lobby events that become realm messages. The layouts' `sound` fields (the
//! ChatGem's `cursor_lobby_gem_hd`) play through the realm window's own UI sound path.

use d2r_ui::frontend::lobby::members::LobbyMember;
use d2r_ui::frontend::lobby::LobbyEvent;

use super::worker::{LobbyCmd, LobbyReply};
use super::{Cmd, Frontend, Reply};

#[derive(Default)]
pub struct LobbyExt {
    /// the channel's other members, in the server's order
    pub members: Vec<LobbyMember>,
    /// the right click since the last frame, in pixels
    pub right_click: Option<[f32; 2]>,
}

impl LobbyExt {
    pub fn reply(&mut self, r: LobbyReply) {
        match r {
            LobbyReply::Members(m) => self.members = m,
        }
    }
}

/// The lobby events of lane lobby.
pub fn on_lobby(f: &mut Frontend, e: LobbyEvent) {
    match e {
        // the client's own history line: kept like a server line
        LobbyEvent::Note(line) => f.reply(Reply::Chat(vec![line])),
        LobbyEvent::Rank { member, by_class } => f.send(Cmd::Lobby(LobbyCmd::Rank { member, by_class })),
        LobbyEvent::Filter { difficulty, search } => f.send(Cmd::Lobby(LobbyCmd::Filter { difficulty, search })),
        // the own status (friends panel): `/dnd` and `/away` in order
        LobbyEvent::Commands(commands) => {
            for c in commands {
                f.send(Cmd::Chat(c));
            }
        }
        _ => {}
    }
}

/// A game process started: it learns the account and the friends list the realm window holds.
pub fn link_started(link: &mut crate::realm_link::RealmLink, f: &Frontend) {
    use crate::realm_link::ToGame;
    link.send(&ToGame::Account(f.account.clone()));
    link.send(&ToGame::Friends(f.friends.clone()));
}

/// The worker's replies the game shows: BNCS history lines (whispers, info lines while in a game) and the friends list.
pub fn to_game(link: &mut crate::realm_link::RealmLink, r: &Reply) {
    use crate::realm_link::ToGame;
    match r {
        Reply::Chat(lines) => link.send(&ToGame::Chat(lines.clone())),
        Reply::Friends(list) => link.send(&ToGame::Friends(list.clone())),
        Reply::Account(name) => link.send(&ToGame::Account(name.clone())),
        _ => {}
    }
}

/// The game's requests become realm commands.
pub fn from_game(link: &mut crate::realm_link::RealmLink, f: &mut Frontend) {
    use crate::realm_link::ToRealm;
    while let Ok(m) = link.requests.try_recv() {
        match m {
            ToRealm::Friends => f.send(Cmd::Friends),
            ToRealm::AddFriend(a) => f.send(Cmd::AddFriend(a)),
            ToRealm::RemoveFriend(a) => f.send(Cmd::RemoveFriend(a)),
            ToRealm::Chat(text) => f.send(Cmd::Chat(text)),
        }
    }
}
