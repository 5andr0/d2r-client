use super::*;
use crate::presentation::skill_hover_damage::{SkillHoverDamageTable, SkillHoverInputs};
use d2r_ui::assets::GameReader;
use d2_gs::skill_packets::{LocalSkills, SkillEntry, SkillPacket};

fn installed() -> (GameReader, SkillDescTable) {
    d2r_assets::gamefiles::require();
    let reader = GameReader::new().unwrap_or_else(|e| panic!("the installed game files: {e}"));
    let table = SkillDescTable::load(&reader).expect("installed skill description tables");
    (reader, table)
}

/// Sorceress with Blizzard base 20 (+2), Ice Bolt 20, Ice Blast 20 and Glacial Spike 19.
fn ref_sorceress() -> LocalSkills {
    let mut skills = LocalSkills::new();
    skills.set_player(7, 1);
    let hard = [(59u16, 20u8), (39, 20), (45, 20), (55, 19), (40, 1), (50, 1), (65, 1)];
    skills.on_packet(&SkillPacket::List {
        unit_id: 7,
        entries: hard.iter().map(|&(skill, hard)| SkillEntry { skill, hard }).collect(),
    });
    for (skill, hard) in hard {
        skills.on_packet(&SkillPacket::Update { unit_type: 0, unit_id: 7, skill, hard, bonus: 2, remove: false });
    }
    skills
}

fn texts(lines: &[TipLine]) -> Vec<&str> {
    lines.iter().map(|l| l.text.as_str()).collect()
}

#[test]
fn fill_formats_like_the_captures() {
    assert_eq!(fill("Casting Delay: %d seconds", &[Arg::Num(45.0 / 25.0)]), "Casting Delay: 1.8 seconds");
    assert_eq!(fill("Mana Cost: %d", &[Arg::Num(44.0)]), "Mana Cost: 44");
    assert_eq!(fill("%s: %+d%% Cold Damage per Level", &[Arg::Text("Ice Bolt"), Arg::Num(5.0)]), "Ice Bolt: +5% Cold Damage per Level");
    assert_eq!(fill("Cold Damage: %d-%d", &[Arg::Num(2607.0), Arg::Num(2808.0)]), "Cold Damage: 2607-2808");
    assert_eq!(fill("%d", &[Arg::Num(-2.0)]), "-2");
    assert_eq!(fill("%d", &[Arg::Num(3.0 / 9.0)]), "0.3");
}

#[test]
fn level_bands_apply_each_increment_at_its_threshold() {
    let lev = [1, 2, 3, 4, 5];
    assert_eq!(bonus_by_level(1, &lev), 0);
    assert_eq!(bonus_by_level(8, &lev), 7);
    assert_eq!(bonus_by_level(16, &lev), 7 + 16);
    assert_eq!(bonus_by_level(22, &lev), 7 + 16 + 18);
    assert_eq!(bonus_by_level(28, &lev), 7 + 16 + 18 + 24);
    assert_eq!(bonus_by_level(30, &lev), 7 + 16 + 6 * 7 + 10);
    assert_eq!(diminishing(1, 10, 80), 10 + 70 * (110 / 7) / 100);
    assert_eq!(diminishing(200, 10, 80), 80);
}

#[test]
fn blizzard_tree_tooltip_matches_ref_26() {
    let (_, table) = installed();
    let inputs = SkillDescInputs::confirmed(&ref_sorceress(), [Some(0); 4], Some(99)).unwrap();
    assert_eq!(inputs.ranks[&59], DescRank { hard: Some(20), effective: Some(22) });
    let lines = table.lines(&inputs, 59, TipKind::Tree).unwrap();
    assert_eq!(texts(&lines), [
        "Blizzard",
        "summons massive shards of ice to destroy your enemies",
        "Maximum Level Reached",
        "",
        "Casting Delay: 1.8 seconds",
        "Duration: 4 seconds",
        "",
        "Current Skill Level: 22 (Base: 20)",
        "Cold Damage: 2607-2808",
        "Mana Cost: 44",
        "",
        "Blizzard Receives Bonuses From:",
        "Ice Bolt: +5% Cold Damage per Level",
        "Ice Blast: +5% Cold Damage per Level",
        "Glacial Spike: +5% Cold Damage per Level",
    ]);
    assert_eq!(lines[0].tint, Tint::Set);
    assert_eq!(lines[1].tint, Tint::Red);
    assert_eq!(lines[11].tint, Tint::Set, "function 40 colour 2 (green)");
    assert_eq!(lines[12].tint, Tint::Red);
}

/// The server reports a skill's effective rank (0x21) only after it changes, so the
/// synergy skills often have a hard rank only. `skill('X'.blvl)` reads the hard rank and still resolves.
#[test]
fn synergies_need_only_the_hard_rank() {
    let (_, table) = installed();
    let mut inputs = SkillDescInputs::confirmed(&ref_sorceress(), [Some(0); 4], Some(99)).unwrap();
    for id in [39u16, 45, 55] {
        inputs.ranks.get_mut(&id).unwrap().effective = None;
    }
    let lines = table.lines(&inputs, 59, TipKind::Tree).unwrap();
    assert!(texts(&lines).contains(&"Cold Damage: 2607-2808"), "{:?}", texts(&lines));
}

#[test]
fn blizzard_bar_tooltip_matches_ref_27() {
    let (_, table) = installed();
    let inputs = SkillDescInputs::confirmed(&ref_sorceress(), [Some(0); 4], Some(99)).unwrap();
    let lines = table.lines(&inputs, 59, TipKind::Bar).unwrap();
    assert_eq!(texts(&lines), [
        "Blizzard",
        "",
        "summons massive shards of ice to destroy your enemies",
        "",
        "Current Skill Level: 22",
        "Casting Delay: 1.8 seconds",
        "Duration: 4 seconds",
        "Cold Damage: 2607-2808",
        "Mana Cost: 44",
    ]);
    assert!(lines.iter().all(|l| l.tint == Tint::Default));
}

#[test]
fn tome_of_identify_matches_ref_28() {
    let (_, table) = installed();
    let inputs = SkillDescInputs::default();
    let lines = table.lines(&inputs, 218, TipKind::Item { rank: None, quantity: Some(2) }).unwrap();
    assert_eq!(texts(&lines), [
        "Tome of Identify",
        "",
        "identify a magic item's properties",
        "",
        "Quantity: 2 of 20",
    ]);
}

#[test]
fn unlearned_skill_shows_required_level_and_next_level() {
    let (_, table) = installed();
    let inputs = SkillDescInputs::confirmed(&ref_sorceress(), [Some(0); 4], Some(99)).unwrap();
    // Frozen Orb (64): absent from the complete list = rank 0.
    let lines = table.lines(&inputs, 64, TipKind::Tree).unwrap();
    let text = texts(&lines);
    assert!(text.contains(&"Required Level: 30"), "{text:?}");
    assert!(!text.iter().any(|t| t.starts_with("Current Skill Level")), "{text:?}");
    let next = text.iter().position(|t| *t == "Next Level").expect("next level block");
    assert!(text[next + 1..].iter().any(|t| t.starts_with("Cold Damage: ")), "{text:?}");
    assert!(lines.iter().skip(1).all(|l| l.tint != Tint::Red), "learnable at level 99: white body");
}

#[test]
fn fire_wall_uses_hard_synergies_before_mastery_and_dps_conversion() {
    let (reader, table) = installed();
    let skills = Tsv::parse(&reader.read(SKILLS).unwrap());
    let desc = Tsv::parse(&reader.read(SKILLDESC).unwrap());
    let fallback = SkillHoverDamageTable::parse(&skills, &desc);
    let mut hero = LocalSkills::new();
    hero.set_player(7, 1);
    hero.on_packet(&SkillPacket::List {
        unit_id: 7,
        entries: [(FIRE_WALL, 1), (37, 5), (41, 7)].map(|(skill, hard)| SkillEntry { skill, hard }).to_vec(),
    });
    hero.on_packet(&SkillPacket::Update { unit_type: 0, unit_id: 7, skill: FIRE_WALL, hard: 1, bonus: 0, remove: false });
    for (mastery, bounds, next) in [(0, [89, 118], [142, 172]), (37, [121, 162], [195, 236])] {
        let inputs = SkillDescInputs::confirmed(&hero, [Some(mastery); 4], None).unwrap();
        let hover = SkillHoverInputs::confirmed(&hero, || [Some(mastery); 3]).unwrap();
        assert_eq!(fallback.row(FIRE_WALL, &hover).unwrap().bounds, bounds);
        let rate = |[min, max]: [u32; 2]| format!("Average Fire Damage: {min}-{max} per second");
        for (kind, expected) in [(TipKind::Tree, vec![rate(bounds), rate(next)]), (TipKind::Bar, vec![rate(bounds)])] {
            let lines = table.lines(&inputs, FIRE_WALL, kind).unwrap();
            let actual: Vec<_> = texts(&lines).into_iter().filter(|s| s.starts_with("Average Fire Damage:")).collect();
            assert_eq!(actual, expected);
        }
    }
}

#[test]
fn installed_channel_bar_requires_a_positive_effective_rank() {
    let (_, table) = installed();
    let template = table.text("StrSkillManaCostPerSecond").unwrap();
    let pattern = fill(template, &[Arg::Text("{cost}")]);
    let (prefix, suffix) = pattern.split_once("{cost}").expect("per-second cost placeholder");
    let is_cost = |line: &str| line.starts_with(prefix) && line.ends_with(suffix);
    for (id, above_cap) in [(41, 10), (230, 10), (382, 16)] {
        let mut inputs = SkillDescInputs::default();
        // One trained point with bonuses beyond the training cap of twenty.
        inputs.ranks.insert(id, DescRank { hard: Some(1), effective: Some(33) });
        let ranked = table.lines(&inputs, id, TipKind::Bar).unwrap();
        let expected = fill(template, &[Arg::Num(f64::from(above_cap))]);
        let costs: Vec<_> = texts(&ranked).into_iter().filter(|s| is_cost(s)).collect();
        assert_eq!(costs, [expected.as_str()], "skill {id}: {ranked:?}");
        let title = &ranked[0].text;
        assert!(!title.is_empty());

        for rank in [
            None,
            Some(DescRank { hard: Some(1), effective: None }),
            Some(DescRank { hard: Some(0), effective: Some(0) }),
        ] {
            let mut state = SkillDescInputs::default();
            if let Some(r) = rank {
                state.ranks.insert(id, r);
            }
            let lines = table.lines(&state, id, TipKind::Bar).unwrap();
            assert_eq!(&lines[0].text, title);
            assert!(!texts(&lines).into_iter().any(is_cost), "skill {id} {rank:?}: {lines:?}");
        }
    }
}

#[test]
fn installed_channel_costs_scale_with_effective_rank() {
    let (_, table) = installed();
    let template = table.text("StrSkillManaCostPerSecond").unwrap();
    // Inferno, Arctic Blast and Bind Demon first increase at effective rank 3.
    for (id, initial, at_twenty) in [(41, 4, 8), (230, 4, 8), (382, 9, 13)] {
        let mut inputs = SkillDescInputs::default();
        assert_eq!(table.eval_text(&inputs, id, 0, "mps").unwrap(), 0);
        for (rank, cost) in [(1, initial), (2, initial), (3, initial + 1), (20, at_twenty)] {
            inputs.ranks.insert(id, DescRank { hard: Some(1), effective: Some(rank) });
            let expected = fill(template, &[Arg::Num(f64::from(cost))]);
            let lines = table.lines(&inputs, id, TipKind::Bar).unwrap();
            assert!(texts(&lines).contains(&expected.as_str()), "skill {id} rank {rank}: {lines:?}");
        }
    }
}

#[test]
fn elemental_ranges_agree_with_the_sorceress_hover_table() {
    let (reader, table) = installed();
    let skills_txt = reader.read(SKILLS).unwrap();
    let desc_txt = reader.read(SKILLDESC).unwrap();
    let hover = SkillHoverDamageTable::parse(&Tsv::parse(&skills_txt), &Tsv::parse(&desc_txt));
    let mut skills = LocalSkills::new();
    skills.set_player(7, 1);
    let ids: Vec<u16> = (36..=65).collect();
    skills.on_packet(&SkillPacket::List {
        unit_id: 7,
        entries: ids.iter().map(|&skill| SkillEntry { skill, hard: (skill % 20 + 1) as u8 }).collect(),
    });
    for &skill in &ids {
        skills.on_packet(&SkillPacket::Update { unit_type: 0, unit_id: 7, skill, hard: (skill % 20 + 1) as u8, bonus: 3, remove: false });
    }
    let mastery = [Some(25), Some(40), Some(15)];
    let hover_inputs = SkillHoverInputs::confirmed(&skills, || mastery).unwrap();
    let inputs = SkillDescInputs::confirmed(&skills, [mastery[0], mastery[1], mastery[2], Some(0)], Some(99)).unwrap();
    let mut compared = 0;
    let mut rate_skills = Vec::new();
    for id in ids {
        let Some(row) = hover.row(id, &hover_inputs) else { continue };
        let level = i64::from(inputs.ranks[&id].effective.unwrap());
        let expected = if matches!(id, 41 | FIRE_WALL) {
            let skill = table.by_id[&id];
            let description = &table.descs[table.skills[skill].desc.unwrap()];
            let line = description.desc.iter().find(|line| {
                line.func == 75 && line.texta.eq_ignore_ascii_case(row.key)
            }).expect("installed per-second description row");
            let eval = Eval { t: &table, inputs: &inputs, depth: 0 };
            rate_skills.push(id);
            [line.calca.as_ref().unwrap(), line.calcb.as_ref().unwrap()]
                .map(|operand| eval.expr(operand, skill, level).unwrap())
        } else {
            ["enma", "exma"].map(|operand| table.eval_text(&inputs, id, level, operand).unwrap())
        };
        assert_eq!(expected, row.bounds.map(i64::from), "skill {id}");
        compared += 1;
    }
    assert_eq!(rate_skills, [41, FIRE_WALL]);
    assert!(compared >= 15, "{compared}");
}

#[test]
fn every_installed_description_line_resolves_or_is_listed() {
    let (_, table) = installed();
    // A level 30 character with every skill at 10: count the lines each function drops.
    let inputs = SkillDescInputs {
        ranks: table.skills.iter().map(|s| (s.id, DescRank { hard: Some(10), effective: Some(10) })).collect(),
        mastery: [Some(0); 4],
        level: Some(30),
    };
    let eval = Eval { t: &table, inputs: &inputs, depth: 0 };
    let (mut shown, mut hidden, mut dropped) = (0, 0, Vec::new());
    for (i, skill) in table.skills.iter().enumerate() {
        let Some(d) = skill.desc else { continue };
        let desc = &table.descs[d];
        for line in desc.desc.iter().chain(&desc.dsc2).chain(&desc.dsc3) {
            if line.func == 56 {
                continue;
            }
            match table.line_outcome(&eval, i, 10, line, Tint::Default) {
                LineOutcome::Shown(_) => shown += 1,
                LineOutcome::Hidden => hidden += 1,
                LineOutcome::Unresolved => dropped.push((skill.id, line.func)),
            }
        }
    }
    let unexpected: Vec<_> = dropped.iter().filter(|(_, f)| [18, 36, 40, 41, 74, 75, 76, 77, 78, 79].contains(f)).collect();
    let mut by_func = std::collections::BTreeMap::new();
    for (_, f) in &dropped {
        *by_func.entry(*f).or_insert(0) += 1;
    }
    eprintln!("coverage: {shown} shown, {hidden} hidden, {} dropped by function {by_func:?}, unexpected {unexpected:?}", dropped.len());
    // Supported functions may still drop a line on an UNRESOLVED input: the fractional literal `-6.25`
    // (Inferno Sentry) and the two unbalanced formulas on Summon Defiler.
    assert!(shown >= 1497, "{shown}");
    assert!(hidden >= 2, "threshold-gated lines hidden at rank 10: {hidden}");
    assert!(unexpected.len() <= 3, "{} of {shown} supported lines unresolved: {unexpected:?}", unexpected.len());
}

#[test]
fn installed_warlock_tooltips_resolve_damage_radius_and_synergies() {
    let (_, table) = installed();
    let mut skills = LocalSkills::new();
    skills.set_player(7, 7);
    let ids: Vec<u16> = (373..=402).collect();
    skills.on_packet(&SkillPacket::List {
        unit_id: 7,
        entries: ids.iter().map(|&skill| SkillEntry { skill, hard: 10 }).collect(),
    });
    for &skill in &ids {
        skills.on_packet(&SkillPacket::Update {
            unit_type: 0,
            unit_id: 7,
            skill,
            hard: 10,
            bonus: 0,
            remove: false,
        });
    }
    let inputs = SkillDescInputs::confirmed(&skills, [Some(0); 4], Some(50)).unwrap();
    for &id in &ids {
        let lines = table.lines(&inputs, id, TipKind::Tree).unwrap_or_else(|| panic!("warlock skill {id} missing tooltip"));
        assert!(!lines.is_empty(), "warlock skill {id} empty tooltip");
    }
    // 382 Bind Demon: ln43 damage bonus and func 79 Death Mark synergy.
    let bind_lines = table.lines(&inputs, 382, TipKind::Tree).unwrap();
    let bind = texts(&bind_lines);
    assert!(bind.iter().any(|l| l.contains("275") && l.contains("Damage")), "382 missing ln43 damage: {bind:?}");
    assert!(bind.iter().any(|l| l.contains("Death Mark") && l.contains("+1%") && l.contains("Chance to Bind")), "382 missing func 79 synergy: {bind:?}");

    // 385/386/389 Hexes: func 79 Eldritch Blast duration synergy (+0.2 seconds per level).
    for id in [385u16, 386, 389] {
        let hex_lines = table.lines(&inputs, id, TipKind::Tree).unwrap();
        let hex = texts(&hex_lines);
        assert!(hex.iter().any(|l| l.contains("Eldritch Blast") && l.contains("+0.2")), "{id} missing func 79 synergy: {hex:?}");
    }

    // 395 Miasma Bolt & 399 Miasma Chains: m1nm/m1xm average magic DPS and Enhanced Entropy radius.
    for id in [395u16, 399] {
        let tip_lines = table.lines(&inputs, id, TipKind::Tree).unwrap();
        let tip = texts(&tip_lines);
        assert!(tip.iter().any(|l| l.starts_with("Average Magic Damage:") && l.ends_with("per second")), "{id} missing m1nm/m1xm DPS: {tip:?}");
        assert!(tip.iter().any(|l| l.contains("Miasma Radius: 4 Yards")), "{id} missing miss.rad: {tip:?}");
    }

    // 402 Abyss: (m1nm*25)/par1 DPS and sksrc('Enhanced Entropy'.lvl) radius (7 + 10/5 = 9 yards).
    let abyss_lines = table.lines(&inputs, 402, TipKind::Tree).unwrap();
    let abyss = texts(&abyss_lines);
    assert!(abyss.iter().any(|l| l.starts_with("Average Magic Damage:") && l.ends_with("per second")), "402 missing m1nm/m1xm DPS: {abyss:?}");
    assert!(abyss.iter().any(|l| l.contains("Radius: 9 yards")), "402 missing sksrc miss.rad: {abyss:?}");
}



/// sorc-skills2 (CL1.skill-37 / 61 / 63 / 65): the Sorceress passives' tree tooltips resolve from the installed
/// tables. Their one skilldesc line (descline 74, desccalca `ln12`) is the skills.txt passive value
/// `Param1 + (lvl - 1) * Param2` (installed rows: Warmth `manarecoverybonus` 30/12, Fire Mastery
/// `passive_fire_mastery` 30/7, Lightning Mastery `passive_ltng_mastery` 50/12, Cold Mastery `passive_cold_pierce`
/// 20/5), at the current rank (19) and at the next one (20). Nothing to draw in the world: these skills have no cast.
#[test]
fn sorceress_passive_tooltips_use_the_installed_ln12_values() {
    let (_, table) = installed();
    let mut skills = LocalSkills::new();
    skills.set_player(7, 1);
    // At hard rank 20, "Maximum Level Reached" replaces the Next Level block. Use rank 19 here.
    let hard = [(36u16, 20u8), (37, 19), (61, 19), (63, 19), (65, 19)];
    skills.on_packet(&SkillPacket::List { unit_id: 7, entries: hard.iter().map(|&(skill, hard)| SkillEntry { skill, hard }).collect() });
    for (skill, hard) in hard {
        skills.on_packet(&SkillPacket::Update { unit_type: 0, unit_id: 7, skill, hard, bonus: 0, remove: false });
    }
    let inputs = SkillDescInputs::confirmed(&skills, [Some(0); 4], Some(99)).unwrap();
    // (skill, Param1, Param2) from the installed skills.txt rows named above.
    for (skill, p1, p2) in [(37u16, 30, 12), (61, 30, 7), (63, 50, 12), (65, 20, 5)] {
        let lines = table.lines(&inputs, skill, TipKind::Tree).unwrap_or_else(|| panic!("skill {skill}: no tooltip"));
        let text = texts(&lines);
        eprintln!("passive {skill} tree tooltip: {text:?}");
        assert!(text.contains(&"Current Skill Level: 19"), "{skill}: {text:?}");
        let (now, next) = (p1 + 18 * p2, p1 + 19 * p2);
        let at = text.iter().position(|t| *t == "Current Skill Level: 19").unwrap();
        let has = |from: usize, v: i32| text[from..].iter().any(|t| t.contains(&v.to_string()));
        assert!(has(at + 1, now), "{skill}: rank 19 value {now} missing: {text:?}");
        let n = text.iter().position(|t| *t == "Next Level").unwrap_or_else(|| panic!("{skill}: no Next Level: {text:?}"));
        assert!(has(n + 1, next), "{skill}: rank 20 value {next} missing: {text:?}");
    }
}

/// Druid Lycanthropy (224) passive tooltip and Werewolf (223) / Werebear (228) duration & life bonus scaling
/// across learned ranks and item-granted (hard = 0, effective > 0) ranks from installed skills.txt / skilldesc.txt.
#[test]
fn lycanthropy_and_shapeshift_tooltips_resolve_duration_and_life_bonuses() {
    let (_, table) = installed();
    let druid_inputs = |lycan_hard: u8, lycan_eff: u16| -> SkillDescInputs {
        let mut ranks = BTreeMap::new();
        ranks.insert(223, DescRank { hard: Some(1), effective: Some(1) });
        ranks.insert(228, DescRank { hard: Some(1), effective: Some(1) });
        if lycan_hard > 0 || lycan_eff > 0 {
            ranks.insert(224, DescRank { hard: Some(lycan_hard), effective: Some(lycan_eff) });
        }
        SkillDescInputs { ranks, mastery: [Some(0); 4], level: Some(30) }
    };

    // Rank 0 Lycanthropy: Werewolf 40 s / +25% life, Werebear 40 s / +75% life.
    let r0 = druid_inputs(0, 0);
    let wolf0 = table.lines(&r0, 223, TipKind::Tree).unwrap();
    let wolf0_t = texts(&wolf0);
    assert!(wolf0_t.contains(&"Duration: 40 seconds"), "{wolf0_t:?}");
    assert!(wolf0_t.contains(&"Max Life: +25%"), "{wolf0_t:?}");
    let bear0 = table.lines(&r0, 228, TipKind::Tree).unwrap();
    let bear0_t = texts(&bear0);
    assert!(bear0_t.contains(&"Duration: 40 seconds"), "{bear0_t:?}");
    assert!(bear0_t.contains(&"Max Life: +75%"), "{bear0_t:?}");

    // Rank 1 Lycanthropy: Lycanthropy shows +20% life / +40 s (Next: +25% / +60 s);
    // Werewolf 80 s / +45% life; Werebear 80 s / +95% life.
    let r1 = druid_inputs(1, 1);
    let lyc1 = table.lines(&r1, 224, TipKind::Tree).unwrap();
    let lyc1_t = texts(&lyc1);
    assert!(lyc1_t.contains(&"Max Life: +20%"), "{lyc1_t:?}");
    assert!(lyc1_t.contains(&"Duration: +40 seconds"), "{lyc1_t:?}");
    assert!(lyc1_t.contains(&"Max Life: +25%"), "{lyc1_t:?}");
    assert!(lyc1_t.contains(&"Duration: +60 seconds"), "{lyc1_t:?}");
    let wolf1 = table.lines(&r1, 223, TipKind::Tree).unwrap();
    assert!(texts(&wolf1).contains(&"Duration: 80 seconds"), "{:?}", texts(&wolf1));
    assert!(texts(&wolf1).contains(&"Max Life: +45%"), "{:?}", texts(&wolf1));
    let bear1 = table.lines(&r1, 228, TipKind::Tree).unwrap();
    assert!(texts(&bear1).contains(&"Duration: 80 seconds"), "{:?}", texts(&bear1));
    assert!(texts(&bear1).contains(&"Max Life: +95%"), "{:?}", texts(&bear1));

    // Rank 5 Lycanthropy (e.g. hard 0 + item-granted 5): Werewolf 160 s / +65% life, Werebear 160 s / +115% life.
    let r5_item = druid_inputs(0, 5);
    let lyc5 = table.lines(&r5_item, 224, TipKind::Tree).unwrap();
    let lyc5_t = texts(&lyc5);
    assert!(lyc5_t.contains(&"Current Skill Level: 5 (Base: 0)"), "{lyc5_t:?}");
    assert!(lyc5_t.contains(&"Max Life: +40%"), "{lyc5_t:?}");
    assert!(lyc5_t.contains(&"Duration: +120 seconds"), "{lyc5_t:?}");
    let wolf5 = table.lines(&r5_item, 223, TipKind::Tree).unwrap();
    assert!(texts(&wolf5).contains(&"Duration: 160 seconds"), "{:?}", texts(&wolf5));
    assert!(texts(&wolf5).contains(&"Max Life: +65%"), "{:?}", texts(&wolf5));
    let bear5 = table.lines(&r5_item, 228, TipKind::Tree).unwrap();
    assert!(texts(&bear5).contains(&"Duration: 160 seconds"), "{:?}", texts(&bear5));
    assert!(texts(&bear5).contains(&"Max Life: +115%"), "{:?}", texts(&bear5));
}

#[test]
fn installed_conditional_affixes_dm78_zero_fire_golem_and_consume_resolve() {
    let (_, table) = installed();

    // dm78 returns 0 at rank 0 (consistent with all other dmXY codes), avoiding stale p(6) on unlearned Blood Oath.
    let zero_inputs = SkillDescInputs { ranks: BTreeMap::new(), mastery: [Some(0); 4], level: Some(30) };
    assert_eq!(table.eval_text(&zero_inputs, 378, 0, "dm78").unwrap(), 0);
    assert!(table.eval_text(&zero_inputs, 378, 1, "dm78").unwrap() > 0);

    // Warlock Bind Demon (382) threshold-gated affixes (lvl/5, lvl/10, lvl/15, lvl/20) appear only once unlocked.
    let bind_at = |lvl: u16| -> Vec<String> {
        let mut ranks = BTreeMap::new();
        ranks.insert(382, DescRank { hard: Some(lvl.min(20) as u8), effective: Some(lvl) });
        let inputs = SkillDescInputs { ranks, mastery: [Some(0); 4], level: Some(50) };
        table.lines(&inputs, 382, TipKind::Tree).unwrap().into_iter().map(|l| l.text).collect()
    };
    let b1 = bind_at(1);
    assert!(!b1.iter().any(|l| l.contains("Extra Strong") || l.contains("Extra Fast")), "rank 1 must hide lvl 5+ affixes: {b1:?}");
    let b10 = bind_at(10);
    assert!(b10.iter().any(|l| l.contains("Extra Strong")), "rank 10 shows lvl 5 affix: {b10:?}");
    assert!(b10.iter().any(|l| l.contains("Extra Fast")), "rank 10 shows lvl 10 affix: {b10:?}");
    assert!(!b10.iter().any(|l| l.contains("Spectral Hit")), "rank 10 hides lvl 15 affix: {b10:?}");
    let b20 = bind_at(20);
    assert!(b20.iter().any(|l| l.contains("Spectral Hit")), "rank 20 shows lvl 15 affix: {b20:?}");

    // Necromancer Skeleton Mastery (69): Magi missile damage line (StrSkill43) is hidden at rank 1 and shown at rank 2,
    // while Magi life (StrSkill96) is shown from rank 1.
    let sm_at = |lvl: u16| -> Vec<String> {
        let mut ranks = BTreeMap::new();
        ranks.insert(69, DescRank { hard: Some(lvl as u8), effective: Some(lvl) });
        let inputs = SkillDescInputs { ranks, mastery: [Some(0); 4], level: Some(50) };
        table.lines(&inputs, 69, TipKind::Bar).unwrap().into_iter().map(|l| l.text).collect()
    };
    let magi_missile = table.text("StrSkill43").expect("StrSkill43");
    let sm1 = sm_at(1);
    let sm2 = sm_at(2);
    assert!(!sm1.iter().any(|l| l == magi_missile), "rank 1 must hide {magi_missile:?}: {sm1:?}");
    assert!(sm2.iter().any(|l| l == magi_missile), "rank 2 must show {magi_missile:?}: {sm2:?}");

    // Necromancer Fire Golem (94): descfunc 41 renders Fire Damage range.
    let mut fg_ranks = BTreeMap::new();
    fg_ranks.insert(94, DescRank { hard: Some(10), effective: Some(10) });
    let fg_inputs = SkillDescInputs { ranks: fg_ranks, mastery: [Some(0); 4], level: Some(50) };
    let fg = table.lines(&fg_inputs, 94, TipKind::Bar).unwrap();
    assert!(texts(&fg).iter().any(|l| l.starts_with("Fire Damage:")), "{:?}", texts(&fg));

    // Warlock Consume (381): descfunc 78 renders the unconsumed demon hint line.
    let mut consume_ranks = BTreeMap::new();
    consume_ranks.insert(381, DescRank { hard: Some(10), effective: Some(10) });
    let consume_inputs = SkillDescInputs { ranks: consume_ranks, mastery: [Some(0); 4], level: Some(50) };
    let consume = table.lines(&consume_inputs, 381, TipKind::Tree).unwrap();
    assert!(texts(&consume).iter().any(|l| l.contains("Summon or Bind a demon")), "{:?}", texts(&consume));
}
