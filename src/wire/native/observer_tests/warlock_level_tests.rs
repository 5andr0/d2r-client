//! Same numeric GUID, different unit namespaces. Keep the profile local to Observer.
use super::{ASSIGN, Event, ID, Observer, REMOVE, WorldEvent};
use crate::skill_requirements::SkillRequirementsTable;
use d2_gs::d2gs::{Position, decode_world};
use d2_gs::skill_packets::{Effective, SkillEntry, SkillPacket};
use d2r_assets::item_catalog::CatalogFiles;

#[test]
fn same_guid_e3_never_changes_a_pending_player_rank() {
    let files = d2r_assets::gamefiles::require();
    let rules = SkillRequirementsTable::load(|path| CatalogFiles::read(files, path)).unwrap();
    let mut observer = Observer::new("Sage", 95032);
    observer.world.apply(&WorldEvent::PlayerAssigned {
        id: ID,
        class: 7,
        name: b"Sage".to_vec(),
        position: Position { x: 180, y: 200 },
    });
    let skill = |obs: &mut Observer, packet: SkillPacket| {
        let bytes = packet.encode();
        let (event, used) = decode_world(&bytes).unwrap().unwrap();
        assert_eq!(used, bytes.len());
        obs.world.apply(&event);
    };
    observer.world.apply(&WorldEvent::Attribute { id: 12, raw: 1 });
    observer.world.apply(&WorldEvent::Attribute { id: 5, raw: 1 });
    skill(&mut observer, SkillPacket::List { unit_id: ID, entries: vec![SkillEntry { skill: 395, hard: 0 }] });
    let rank = |unit_type, unit_id, hard, bonus| SkillPacket::Update {
        unit_type,
        unit_id,
        skill: 395,
        hard,
        bonus,
        remove: false,
    };
    skill(&mut observer, rank(0, ID, 0, 2));
    let pending = observer.world.skills.request_skill_point(395, rules.get(395).unwrap(), 0).unwrap();
    let check = |obs: &Observer| {
        assert_eq!(obs.world.skills.pending(), Some(pending));
        assert_eq!(obs.world.skills.skill_points(), Some(1));
        assert_eq!(obs.world.skills.skill(395).unwrap().effective(), Effective::Exact(2));
    };
    observer.receive_frame(&ASSIGN);
    let spawn = observer.spawn();
    for (level, immunities) in [(0, 0), (255, 0x3f), (1, 0)] {
        let packet = Event::MonsterStatus { unit_id: ID, level, immunities }.encode().unwrap();
        observer.receive_frame(&packet);
        assert_eq!(observer.status(), Some((spawn, level, immunities)));
        check(&observer);
    }
    skill(&mut observer, rank(1, ID, 1, 2));
    skill(&mut observer, rank(0, ID - 1, 1, 2));
    check(&observer);
    observer.receive_frame(&REMOVE);
    assert_eq!(observer.status(), None);
    check(&observer);
    skill(&mut observer, rank(0, ID, 1, 2));
    assert_eq!(observer.world.skills.pending(), None);
    assert_eq!(observer.world.skills.skill(395).unwrap().effective(), Effective::Exact(3));
    assert_eq!(observer.world.skills.skill_points(), Some(1));
    observer.world.apply(&WorldEvent::Attribute { id: 5, raw: 0 });
    assert_eq!(observer.world.skills.skill_points(), Some(0));
}
