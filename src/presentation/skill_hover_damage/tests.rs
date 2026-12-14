use super::*;
use crate::presentation::{Snapshot, SkillsView, model::skill_hover_damage, tables::Tables};
use d2r_ui::assets::{Files, GameReader};
use d2_gs::skill_packets::{SkillEntry, SkillPacket};
use std::sync::Arc;

fn list(skills: &mut LocalSkills, entries: &[(u16, u8)]) {
    skills.on_packet(&SkillPacket::List {
        unit_id: 7,
        entries: entries.iter().map(|&(skill, hard)| SkillEntry { skill, hard }).collect(),
    });
}

fn update(skills: &mut LocalSkills, skill: u16, hard: u8, bonus: u8) {
    skills.on_packet(&SkillPacket::Update { unit_type: 0, unit_id: 7, skill, hard, bonus, remove: false });
}

fn sorceress(entries: &[(u16, u8)]) -> LocalSkills {
    let mut skills = LocalSkills::new();
    skills.set_player(7, 1);
    list(&mut skills, entries);
    skills
}

#[test]
fn connected_elemental_hover_distinguishes_absent_ambiguous_and_stale_ranks() {
    let mut skills = LocalSkills::new();
    skills.set_player(7, 1);
    let confirmed = |skills: &LocalSkills| SkillHoverInputs::confirmed(skills, || [Some(0); 3]);
    update(&mut skills, 39, 1, 1);
    assert!(confirmed(&skills).is_none());
    list(&mut skills, &[(39, 1), (44, 3), (44, 2)]);
    assert!(confirmed(&skills).is_none());
    update(&mut skills, 39, 1, 1);
    let facts = confirmed(&skills).unwrap();
    assert_eq!(facts.ranks[&39].effective, Some(2));
    assert_eq!(facts.hard(44), None);
    assert_eq!(facts.hard(45), Some(0));
    update(&mut skills, 44, 3, 12);
    assert_eq!(confirmed(&skills).unwrap().hard(44), Some(3));
    skills.mark_bonus_stale();
    assert!(confirmed(&skills).is_none());
    update(&mut skills, 39, 1, 1);
    assert_eq!(confirmed(&skills).unwrap().hard(44), Some(3));
    skills.set_player(8, 1);
    assert!(confirmed(&skills).is_none());
}

#[test]
fn confirmed_inferno_rate_preserves_fractional_damage_and_whole_damage_rows() {
    let skills = Tsv::parse(concat!(
        "skill\t*Id\tcharclass\tskilldesc\tEType\tSrcDam\tMinDam\tMaxDam\tEDmgSymPerCalc\tParam8\tmaxlvl\tHitShift\tEMin\tEMax",
        "\tEMinLev1\tEMinLev2\tEMinLev3\tEMinLev4\tEMinLev5\tEMaxLev1\tEMaxLev2\tEMaxLev3\tEMaxLev4\tEMaxLev5\n",
        "Inferno\t41\tsor\tinferno\tfire\t\t\t\t(skill('Warmth'.blvl))*par8\t16\t20\t3\t36\t72\t24\t30\t34\t38\t42\t25\t31\t35\t39\t43\n",
        "Warmth\t37\tsor\t\t\t\t\t\t\t\t20\n",
        "ordinary fixture\t43\tsor\tordinary\tltng\t\t\t\t\t\t20\t8\t1\t2\t0\t0\t0\t0\t0\t0\t0\t0\t0\t0\n",
    ).as_bytes());
    let desc = concat!(
        "skilldesc\tdescline3\tdesctexta3\tdesctextb3\tdesccalca3\tdesccalcb3\n",
        "inferno\t75\tStrSkillFireDamageAveragePerSecond\t\tenms*12/256\texms*12/256\n",
        "ordinary\t75\tordinaryKey\t\tenma\texma\n",
    );
    let table = SkillHoverDamageTable::parse(&skills, &Tsv::parse(desc.as_bytes()));
    let mut hero = sorceress(&[(INFERNO, 1)]);
    let row = |hero: &LocalSkills, fire| {
        let inputs = SkillHoverInputs::confirmed(hero, || [fire, Some(0), None])?;
        table.row(INFERNO, &inputs)
    };
    assert_eq!(row(&hero, Some(0)), None);
    update(&mut hero, INFERNO, 1, 0);
    assert_eq!(row(&hero, Some(0)), Some(SkillHoverDamageRow {
        order: 3, key: "StrSkillFireDamageAveragePerSecond", bounds: [13, 27],
    }));
    assert_eq!(row(&hero, None), None);
    list(&mut hero, &[(INFERNO, 1), (37, 3), (37, 2), (43, 1)]);
    update(&mut hero, INFERNO, 1, 1);
    assert_eq!(row(&hero, Some(37)), None);
    for bonus in [6, 0] {
        update(&mut hero, 37, 3, bonus);
        assert_eq!(row(&hero, Some(37)).unwrap().bounds, [45, 73]);
    }
    update(&mut hero, 43, 1, 0);
    let inputs = SkillHoverInputs::confirmed(&hero, || [Some(37), Some(0), None]).unwrap();
    assert_eq!(table.row(43, &inputs).unwrap().bounds, [1, 2]);
    hero.mark_bonus_stale();
    assert_eq!(row(&hero, Some(37)), None);
    for operand in ["enms*12/256", "exms*12/256"] {
        let changed = desc.replace(operand, "enms*25/256");
        let changed = SkillHoverDamageTable::parse(&skills, &Tsv::parse(changed.as_bytes()));
        assert!(changed.row(INFERNO, &inputs).is_none());
        assert_eq!(changed.row(43, &inputs).unwrap().bounds, [1, 2]);
    }
}

fn installed() -> GameReader {
    d2r_assets::gamefiles::require();
    GameReader::new().expect("installed game files")
}

#[test]
#[ignore = "requires installed D2R tables and localization"]
fn installed_connected_elemental_hover_rows_keep_english_keys_order_and_ownership() {
    let files = installed();
    let tables = Tables::load(&files);
    let strings = files.read(d2r_ui::item_stat_lines::SKILL_STRINGS).unwrap();
    let strings: serde_json::Value = serde_json::from_slice(strings.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&strings)).unwrap();
    let lookup = |locale: &str, key: &str| strings.as_array()?.iter()
        .find(|row| row["Key"].as_str() == Some(key))?[locale].as_str().map(str::to_owned);
    let mut snapshot = Snapshot::default();
    snapshot.hud.class = Some(1);
    let cases = [
        (36, 1, "StrSkill5", [3, 6]),
        (38, 2, "StrSkill7", [2, 4]),
        (39, 2, "StrSkill6", [3, 5]),
        (INFERNO, 3, "StrSkillFireDamageAveragePerSecond", [13, 27]),
        (43, 1, "StrSkill7", [1, 2]),
        (44, 3, "StrSkill6", [2, 4]),
        (45, 3, "StrSkill6", [8, 12]),
        (47, 2, "StrSkill5", [6, 14]),
        (48, 2, "StrSkill7", [1, 20]),
        (49, 2, "StrSkill7", [1, 40]),
        (50, 3, "StrSkill6", [6, 8]),
        (FIRE_WALL, 3, "StrSkillFireDamageAveragePerSecond", [70, 93]),
        (52, 3, "StrSkill5", [8, 10]),
        (53, 2, "StrSkill7", [1, 40]),
        (55, 3, "StrSkill6", [16, 24]),
        (56, 3, "StrSkill5", [80, 100]),
        (57, 2, "StrSkill7", [1, 100]),
        (59, 2, "StrSkill6", [45, 75]),
        (60, 2, "StrSkill6", [8, 10]),
        (62, 2, "StrSkill113", [14, 19]),
        (64, 3, "StrSkill6", [40, 45]),
    ];
    assert_eq!(tables.skill_hover_damage().skills.len(), cases.len());
    for (id, order, key, bounds) in cases {
        let mut skills = sorceress(&[(id, 1)]);
        update(&mut skills, id, 1, 0);
        snapshot.skills = Some(Arc::new(SkillsView {
            skill_hover_inputs: SkillHoverInputs::confirmed(&skills, || [Some(0); 3]), ..Default::default()
        }));
        let row = skill_hover_damage(&snapshot, &tables, id, None).unwrap_or_else(|| panic!("skill {id} missing"));
        assert_eq!(row, SkillHoverDamageRow { order, key, bounds }, "skill {id}");
        let template = lookup("enUS", row.key).unwrap();
        assert_eq!(template.matches("%d").count(), 2, "skill {id}");
        let text = d2r_ui::item_tooltip::fill(&template, &row.bounds.map(i64::from));
        if matches!(id, INFERNO | FIRE_WALL) {
            assert_eq!(text, format!("Average Fire Damage: {}-{} per second", bounds[0], bounds[1]));
        } else {
            assert!(text.ends_with(&format!("{}-{}", bounds[0], bounds[1])), "{text:?}");
        }
        if id == 39 {
            let german = lookup("deDE", row.key).unwrap();
            assert_eq!(d2r_ui::item_tooltip::fill(&german, &row.bounds.map(i64::from)), "K\u{e4}lteschaden: 3-5");
        }
        assert!(skill_hover_damage(&snapshot, &tables, id, Some(52)).is_none());
    }
    let mut skills = sorceress(&[(46, 1), (64, 1)]);
    for id in [46, 64] {
        update(&mut skills, id, 1, 0);
    }
    snapshot.skills = Some(Arc::new(SkillsView {
        skill_hover_inputs: SkillHoverInputs::confirmed(&skills, || [Some(0); 3]), ..Default::default()
    }));
    assert!(skill_hover_damage(&snapshot, &tables, 46, None).is_none());
    snapshot.hud.class = Some(0);
    assert!(skill_hover_damage(&snapshot, &tables, 64, None).is_none());
}

#[test]
#[ignore = "requires installed damage and skill description tables"]
fn installed_connected_elemental_hover_uses_per_element_mastery_and_exact_ladder() {
    let files = installed();
    let skill_text = files.read(d2r_ui::item_stat_lines::SKILLS).unwrap();
    let desc_text = files.read(d2r_ui::item_stat_lines::SKILLDESC).unwrap();
    let table = SkillHoverDamageTable::parse(&Tsv::parse(&skill_text), &Tsv::parse(&desc_text));
    let row = |id, skills: &LocalSkills, mastery| {
        SkillHoverInputs::confirmed(skills, || mastery).and_then(|input| table.row(id, &input)).map(|row| row.bounds)
    };
    let mut skills = sorceress(&[(36, 1), (47, 2), (56, 1), (39, 1), (44, 3), (49, 1), (38, 2)]);
    for (id, hard, bonus) in [(36, 1, 2), (47, 2, 0), (39, 1, 1), (49, 1, 1)] {
        update(&mut skills, id, hard, bonus);
    }
    let mastery = [Some(30), Some(100), Some(20)];
    assert_eq!(row(36, &skills, mastery), Some([11, 17]));
    assert_eq!(row(47, &skills, mastery), Some([20, 35]));
    assert_eq!(row(39, &skills, mastery), Some([6, 11]));
    assert_eq!(row(49, &skills, mastery), Some([2, 111]), "base lightning minimum skips synergy before mastery");
    assert_eq!(row(36, &skills, [None, Some(100), Some(20)]), None);
    assert_eq!(row(39, &skills, [None, Some(100), Some(20)]), Some([6, 11]));

    list(&mut skills, &[(39, 1)]);
    for (level, bounds) in [(1, [3, 5]), (8, [10, 15]), (9, [12, 18]), (16, [26, 35]),
        (17, [29, 39]), (22, [44, 56]), (23, [48, 61]), (28, [68, 83]), (29, [73, 89])] {
        update(&mut skills, 39, 1, level - 1);
        assert_eq!(row(39, &skills, [Some(0); 3]), Some(bounds), "level {level}");
    }
    update(&mut skills, 44, 21, 0);
    assert_eq!(row(39, &skills, [Some(0); 3]), None, "over-cap hard synergy");
    let changed = String::from_utf8_lossy(&skill_text).replace("skill('Fire Ball'.blvl)", "skill('Fire Ball'.lvl)");
    let changed = SkillHoverDamageTable::parse(&Tsv::parse(changed.as_bytes()), &Tsv::parse(&desc_text));
    assert!(!changed.skills.contains_key(&36));
    assert!(changed.skills.contains_key(&39));
    let unsupported = String::from_utf8_lossy(&desc_text).replace("enma\texma", "edmn\tedmx");
    let table = SkillHoverDamageTable::parse(&Tsv::parse(&skill_text), &Tsv::parse(unsupported.as_bytes()));
    assert_eq!(table.skills.keys().copied().collect::<Vec<_>>(), [INFERNO, FIRE_WALL]);
}

#[test]
#[ignore = "requires installed stat and state tables"]
fn installed_connected_elemental_hover_stat_feed_separates_mastery_from_pierce_and_owner() {
    use crate::{live_items::LiveItems, resistance_feed::ResistanceFeed};
    use std::collections::BTreeMap;

    d2r_assets::gamefiles::require();
    let mut feed = ResistanceFeed::load();
    let items = LiveItems::new(None);
    let attributes = BTreeMap::new();
    assert_eq!(feed.elemental_skill_damage_percent(&attributes, &items, Some(1)), [None; 3]);
    feed.player_assigned(7);
    feed.act_loaded();
    feed.on_state_message(&[0xAA, 0, 7, 0, 0, 0, 8, 0xFF]);
    assert_eq!(feed.elemental_skill_damage_percent(&attributes, &items, Some(1)), [Some(0); 3]);

    let fields = [
        (71u32, 8), (1, 1), (329, 9), (37, 12), (0x1FF, 9),
        (72, 8), (1, 1), (330, 9), (62, 12), (0x1FF, 9),
        (73, 8), (1, 1), (335, 9), (15, 9), (0x1FF, 9),
        (0xFF, 8),
    ];
    let mut bits = Vec::new();
    for (value, count) in fields {
        bits.extend((0..count).map(|i| (value >> i & 1) as u8));
    }
    let mut state = vec![0xAA, 0, 7, 0, 0, 0, (7 + bits.len().div_ceil(8)) as u8];
    state.resize(usize::from(state[6]), 0);
    for (i, bit) in bits.into_iter().enumerate() {
        state[7 + i / 8] |= bit << (i % 8);
    }
    feed.on_state_message(&state);
    assert_eq!(feed.elemental_skill_damage_percent(&attributes, &items, Some(1)), [Some(37), Some(62), Some(0)]);
    feed.player_assigned(8);
    assert_eq!(feed.elemental_skill_damage_percent(&attributes, &items, Some(1)), [None; 3]);
}
