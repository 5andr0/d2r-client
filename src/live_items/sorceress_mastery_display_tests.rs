use super::tests::{F, bits, code, equip, owned};
use super::*;
use crate::presentation::skill_desc::{
    DescRank, SKILLDESC, SKILLS, SkillDescInputs, SkillDescTable, TipKind,
};
use crate::presentation::skill_hover_damage::{SkillHoverDamageTable, SkillHoverInputs};
use crate::skill_ui_feed::skills_view_inputs;
use crate::world::ClientWorld;
use d2r_game::skills::Tsv;
use d2r_ui::assets::{Files, GameReader};
use d2_gs::d2gs::{Position, WorldEvent};
use d2_items::item_stats::StatList;
use d2_items::items::BodyLoc;
use d2_gs::skill_packets::{SkillEntry, SkillPacket};

const PLAYER: u32 = 7;
const MASTERIES: [(u16, u8); 3] = [(61, 4), (63, 7), (65, 9)];

fn fixture() -> (ClientWorld, GameReader, SkillDescTable) {
    d2r_assets::gamefiles::require();
    let reader = GameReader::new().expect("installed English strings required");
    let table = SkillDescTable::load(&reader).unwrap();
    let mut world = ClientWorld::new("Sage");
    world.apply(&WorldEvent::PlayerAssigned {
        id: PLAYER,
        class: 1,
        name: b"Sage".to_vec(),
        position: Position { x: 180, y: 200 },
    });
    world.apply(&WorldEvent::Attribute { id: 12, raw: 99 });
    (world, reader, table)
}

fn list(world: &mut ClientWorld, entries: &[(u16, u8)]) {
    world.apply(&WorldEvent::Skill(SkillPacket::List {
        unit_id: PLAYER,
        entries: entries
            .iter()
            .map(|&(skill, hard)| SkillEntry { skill, hard })
            .collect(),
    }));
}

fn report(world: &mut ClientWorld, unit_id: u32, skill: u16, hard: u8, bonus: u8) {
    world.apply(&WorldEvent::Skill(SkillPacket::Update {
        unit_type: 0,
        unit_id,
        skill,
        hard,
        bonus,
        remove: false,
    }));
}

fn check_tree(
    table: &SkillDescTable,
    inputs: &SkillDescInputs,
    skill: u16,
    hard: Option<u8>,
    effective: Option<u16>,
    absent: bool,
    expected: &[&str],
) {
    let rank = inputs.ranks.get(&skill).copied();
    assert_eq!(
        rank,
        (!absent).then_some(DescRank { hard, effective }),
        "skill {skill}"
    );
    let rows = table.lines(inputs, skill, TipKind::Tree).unwrap();
    let heading: &[&str] = match skill {
        61 => &[
            "Fire Mastery",
            "passive - increases all damage caused by your fire spells",
        ],
        63 => &[
            "Lightning Mastery",
            "passive - increases all damage caused by your lightning spells",
        ],
        65 => &[
            "Cold Mastery",
            "passive - increases the damage of your cold spells",
            "by piercing enemies' resistances to cold",
        ],
        _ => unreachable!(),
    };
    let actual: Vec<_> = rows
        .iter()
        .map(|r| r.text.as_str())
        .filter(|s| !s.is_empty())
        .collect();
    assert_eq!(actual, [heading, expected].concat(), "skill {skill}");
}

#[test]
#[ignore = "requires installed skill tables and English strings"]
fn installed_mastery_tree_distinguishes_zero_unknown_and_maximum() {
    let (mut world, _, table) = fixture();
    assert!(skills_view_inputs(&world).0.is_none());
    list(&mut world, &[(61, 0), (63, 7), (63, 8)]);
    let inputs = skills_view_inputs(&world).0.unwrap();
    check_tree(
        &table,
        &inputs,
        61,
        Some(0),
        None,
        false,
        &["Required Level: 30"],
    );
    check_tree(&table, &inputs, 63, None, None, false, &[]);
    check_tree(
        &table,
        &inputs,
        65,
        None,
        None,
        true,
        &[
            "Required Level: 30",
            "Next Level",
            "-20% to Enemy Cold Resistance",
        ],
    );
    report(&mut world, PLAYER, 61, 0, 0);
    report(&mut world, PLAYER, 63, 7, 0);
    report(&mut world, PLAYER + 1, 63, 7, 9);
    report(&mut world, PLAYER, 65, 20, 2);
    let inputs = skills_view_inputs(&world).0.unwrap();
    check_tree(
        &table,
        &inputs,
        61,
        Some(0),
        Some(0),
        false,
        &["Required Level: 30", "Next Level", "Fire Damage: +30%"],
    );
    check_tree(
        &table,
        &inputs,
        63,
        Some(7),
        Some(7),
        false,
        &[
            "Current Skill Level: 7",
            "Lightning Damage: +122%",
            "Next Level",
            "Lightning Damage: +134%",
        ],
    );
    check_tree(
        &table,
        &inputs,
        65,
        Some(20),
        Some(22),
        false,
        &[
            "Maximum Level Reached",
            "Current Skill Level: 22 (Base: 20)",
            "-125% to Enemy Cold Resistance",
        ],
    );
    world.skills.mark_bonus_stale();
    let inputs = skills_view_inputs(&world).0.unwrap();
    check_tree(&table, &inputs, 63, Some(7), None, false, &[]);
}

fn item(world: &mut ClientWorld, id: u32, owner: u32, slot: BodyLoc, bonus: i64) {
    let placement = owned(
        ItemAction::Equip,
        id,
        (0, owner),
        bits(F, ItemMode::Equip, equip(slot), code(b"sst ")),
    );
    world.apply(&WorldEvent::Item(placement));
    // Seed the already-decoded and identified item instance, as in the ordinary torso item test.
    let item = world.items.items.get_mut(&id).unwrap();
    item.quality = Some(ItemQuality::Magic);
    let stats = [
        (107, 61, bonus),
        (107, 63, bonus),
        (107, 65, bonus),
        (329, 0, 51),
        (330, 0, 122),
        (335, 0, 60),
    ];
    item.tail = InstanceTail::Decoded {
        item_level: 30,
        sockets_filled: 0,
        tail: ItemTail {
            stat_lists: StatLists::Present,
            ..Default::default()
        },
        stats: ItemStats {
            lists: vec![StatList {
                kind: StatListKind::Base,
                complete: true,
                stats: stats
                    .map(|(id, param, value)| ItemStat {
                        id,
                        param,
                        value,
                        val_shift: 0,
                    })
                    .into(),
            }],
            stop: None,
            end_bit: Some(100),
            trailing_bits: Some(3),
        },
    };
    world.items.revision += 1;
}

#[test]
#[ignore = "requires installed stat, skill and English description tables"]
fn installed_mastery_tree_and_spell_rows_follow_active_item_placement() {
    let (mut world, reader, table) = fixture();
    let spells = SkillHoverDamageTable::parse(
        &Tsv::parse(&reader.read(SKILLS).unwrap()),
        &Tsv::parse(&reader.read(SKILLDESC).unwrap()),
    );
    list(
        &mut world,
        &[(61, 4), (63, 7), (65, 9), (36, 1), (49, 1), (39, 1)],
    );
    world.resistance.act_loaded();
    // Retained empty local state snapshot, used solely to initialize the confirmed presentation inputs.
    world
        .resistance
        .on_state_message(&[0xAA, 0, 7, 0, 0, 0, 8, 0xFF]);
    item(&mut world, 100, PLAYER + 1, BodyLoc::RightArm, 9);
    for active in [false, true, false] {
        let slot = if active {
            BodyLoc::RightArm
        } else {
            BodyLoc::SwitchRightArm
        };
        item(&mut world, 101, PLAYER, slot, 2);
        // Current spell levels are independent of the three item-granted passive levels.
        for skill in [36, 49, 39] {
            report(&mut world, PLAYER, skill, 1, 0);
        }
        let inputs = skills_view_inputs(&world).0.unwrap();
        let percentages = if active {
            [Some(51), Some(122), Some(0)]
        } else {
            [Some(0); 3]
        };
        assert_eq!(&inputs.mastery[..3], &percentages);
        let rows: [[&str; 4]; 3] = if active {
            [
                [
                    "Current Skill Level: 6 (Base: 4)",
                    "Fire Damage: +65%",
                    "Next Level",
                    "Fire Damage: +72%",
                ],
                [
                    "Current Skill Level: 9 (Base: 7)",
                    "Lightning Damage: +146%",
                    "Next Level",
                    "Lightning Damage: +158%",
                ],
                [
                    "Current Skill Level: 11 (Base: 9)",
                    "-70% to Enemy Cold Resistance",
                    "Next Level",
                    "-75% to Enemy Cold Resistance",
                ],
            ]
        } else {
            [
                [
                    "Current Skill Level: 4",
                    "Fire Damage: +51%",
                    "Next Level",
                    "Fire Damage: +58%",
                ],
                [
                    "Current Skill Level: 7",
                    "Lightning Damage: +122%",
                    "Next Level",
                    "Lightning Damage: +134%",
                ],
                [
                    "Current Skill Level: 9",
                    "-60% to Enemy Cold Resistance",
                    "Next Level",
                    "-65% to Enemy Cold Resistance",
                ],
            ]
        };
        for ((skill, hard), expected) in MASTERIES.into_iter().zip(&rows) {
            let effective = u16::from(hard) + if active { 2 } else { 0 };
            check_tree(
                &table,
                &inputs,
                skill,
                Some(hard),
                Some(effective),
                false,
                expected,
            );
        }
        let hover = SkillHoverInputs::confirmed(&world.skills, || {
            world.resistance.elemental_skill_damage_percent(
                &world.hud.attributes,
                &world.items,
                world.hud.class,
            )
        })
        .unwrap();
        let bounds = if active {
            [[4, 9], [2, 88], [3, 5]]
        } else {
            [[3, 6], [1, 40], [3, 5]]
        };
        for (skill, expected) in [36, 49, 39].into_iter().zip(bounds) {
            assert_eq!(
                spells.row(skill, &hover).unwrap().bounds,
                expected,
                "skill {skill}, active {active}"
            );
        }
    }
}
