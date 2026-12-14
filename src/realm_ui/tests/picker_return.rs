//! Drive the named-game return fence with synthetic worker replies and no transport.
use super::*;

pub(crate) fn picker_lobby_visits(mut visit: impl FnMut(&str, bool)) {
    let mut front = Frontend::default();
    front.reply(Reply::Characters(vec![row("Willow"), row("Other")]));
    front.on_select(SelectEvent::Lobby(0));
    assert!(matches!(front.outbox.as_slice(), [Cmd::ChooseCharacter(name)] if name == "Willow"));
    front.outbox.clear();
    front.reply(Reply::CharacterChosen);

    for (index, interrupted) in [(0usize, true), (1, false)] {
        assert_eq!((front.screen, front.chosen, front.busy), (Screen::Lobby, Some(index), false));
        assert!(matches!(front.outbox.as_slice(), [Cmd::ListGames]));
        front.outbox.clear();
        let hero = front.name(index).unwrap();
        assert_eq!(hero, "Willow");
        assert_eq!(front.rows[index].0.class, 1);
        let game = if interrupted { "first" } else { "next" };
        front.on_lobby(LobbyEvent::Join { name: game.into(), password: String::new() });
        assert!(matches!(front.outbox.as_slice(), [Cmd::JoinGame { name, .. }] if name == game));
        front.outbox.clear();
        let generation = GameGeneration::fixture(if interrupted { 1 } else { 2 });
        let Reply::Joined(mut joined) = joined_fixture(GameTicket {
            address: std::net::Ipv4Addr::LOCALHOST, port: 4000, game_hash: 1, game_token: 2,
            game_name: game.into(), character: Some((hero.clone(), 1)),
        }) else { unreachable!() };
        joined.generation = generation;
        front.reply(Reply::Joined(joined));
        assert_eq!(front.screen, Screen::InGame);
        let active = front.joined.take().unwrap();
        assert_eq!(active.generation, generation);
        let (name, class) = active.ticket.character.unwrap();
        assert_eq!((name.as_str(), class), (hero.as_str(), 1));
        visit(&name, interrupted);

        front.game_ended(generation, true);
        assert!(front.busy);
        front.on_lobby(LobbyEvent::Refresh);
        assert!(matches!(front.outbox.as_slice(), [Cmd::GameEnded { generation: g, .. }] if *g == generation));
        front.outbox.clear();
        front.reply(Reply::GameReturned(worker::ReturnedGame::fixture_with_rows(
            generation, ReturnTo::Lobby, vec![], Some(vec![row("Other"), row("Willow")]),
        )));
        assert!(front.busy && front.outbox.is_empty());
        let committed = front.finish_worker_batch().expect("matching named return");
        assert_eq!(committed.key(), (generation, ReturnTo::Lobby));
        assert_eq!((front.screen, front.lobby.tab, front.busy), (Screen::Lobby, TAB_JOIN, false));
        assert_eq!((front.chosen, front.select.selected), (Some(1), Some(1)));
        assert_eq!(front.name(1).as_deref(), Some("Willow"));
        assert!(matches!(front.outbox.as_slice(), [Cmd::ListGames]));
    }
}
