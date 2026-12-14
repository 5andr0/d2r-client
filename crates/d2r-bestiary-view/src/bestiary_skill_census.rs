//! Installed-source BE5 census and skill playback tests. Run the full batch in one test process.

use d2r_game::missile_collision::{End, EndKind, mask};
use d2r_render::map_monster_missile::{MISSILES, SkillRoute, Tables, skill_route};
use d2r_render::map_particles::cast::{MISSILES_JSON, MISSILES_TXT, hd_missile, int};
use d2r_render::map_particles::castapi::{admitted_ids, diabskills::{ANIMDATA, read_animdata}};
use serde_json::{Value, json};

use super::skull::{ShowcaseWall, SkullCast, SkullFlight, SkullPlayback, SkullSpawn};
use super::*;

const MONSTATS: &str = "data/global/excel/monstats.txt";
const SUPERUNIQUES: &str = "data/global/excel/superuniques.txt";
const MONSTERS: &str = "data/hd/character/monsters.json";
const MONMODE: &str = "data/global/excel/monmode.txt";
const ARROW_PREVIEW: &str = "Quick Strike preview with original bow, arrow and wall contact";
const SHAMAN_PREVIEW: &str = "Shaman preview with original flash, fireball and wall impact";
const GLACIAL_PREVIEW: &str = "Glacial Spike preview with original flash, flight and wall centre";
const SUCCUBUS_PREVIEW: &str = "Succubus Bolt preview with original flight and teeth wall impact";
const FROST_NOVA_PREVIEW: &str = "Frost Nova preview with original mounted flash and 64-ray ring";
const DEFENSE_CURSE_PREVIEW: &str = "Defense Curse preview with original cast, ground waves and target state";
const BLOOD_MANA_PREVIEW: &str = "Blood Mana preview with original cast, ground waves and target state";

const ZAKARUM_PREVIEW: &str = "Zakarum priest ZakarumLightning on the PrimeLightning projectile and target overlay preview";
const AMPLIFY_CURSE_PREVIEW: &str = "Amplify Damage preview with original cast, ground waves and target state";
const WEAKEN_CURSE_PREVIEW: &str = "Weaken preview with original cast, ground waves and target state";
const DECREPIFY_CURSE_PREVIEW: &str = "Decrepify preview with original cast, ground waves and target state";

fn installed() -> Read<'static> {
    &|path| {
        let game = d2r_assets::gamefiles::init_from_env().map_err(|e| e.to_string())?
            .ok_or("set D2R_GAME_FILES to the installed GameFiles cache")?;
        game.read(path).map_err(|e| format!("{path}: {e}"))
    }
}

fn skill_catalogue(read: Read<'_>) -> Result<Vec<Value>, String> {
    let monstats_bytes = read(MONSTATS)?;
    let skills_bytes = read(SKILLS_TXT)?;
    let missiles_bytes = read(MISSILES_TXT)?;
    let monsters = tsv_rows(&monstats_bytes);
    let superuniques = tsv_rows(&read(SUPERUNIQUES)?);
    let skills = tsv_rows(&skills_bytes);
    let missiles = tsv_rows(&missiles_bytes);
    let missile_tables = Tables::parse(&missiles_bytes, &monstats_bytes,
        &read("data/global/excel/monlvl.txt")?, &read("data/global/excel/difficultylevels.txt")?, MISSILES)?
        .with_skills(&skills_bytes);
    let hd_missiles = json_of(read, MISSILES_JSON)?;
    let monmode = tsv_rows(&read(MONMODE)?);
    let monseq = tsv_rows(&read(MONSEQ_TXT)?);
    let monstats2 = tsv_rows(&read(MONSTATS2_TXT)?);
    let animdata = read(ANIMDATA)?;
    let hd = json_of(read, MONSTERS)?;
    let admitted = admitted_ids();

    let mut output = Vec::new();
    let mut timelines = BTreeMap::new();
    for monster in &monsters {
        let id = cell(monster, "Id");
        if id.is_empty() || id.eq_ignore_ascii_case("Expansion") {
            continue;
        }
        let uniques: Vec<_> = superuniques.iter().filter(|row| cell(row, "Class").eq_ignore_ascii_case(id))
            .map(|row| cell(row, "Superunique")).collect();
        let hd_path = hd.get(id).and_then(Value::as_str);
        let parts = find(&monstats2, "Id", cell(monster, "MonStatsEx"));
        for slot in 1..=8 {
            let name = cell(monster, &format!("Skill{slot}"));
            if name.is_empty() {
                continue;
            }
            let mode = cell(monster, &format!("Sk{slot}mode"));
            let level = int(monster, &format!("Sk{slot}lvl"));
            let Some(skill) = find(&skills, "skill", name) else {
                output.push(json!({"monster":id,"uniques":uniques,"slot":slot,"skill":name,"mode":mode,"level":level,"preview":"skills.txt row absent"}));
                continue;
            };
            let skill_id = int(skill, "*Id");
            let srv = int(skill, "srvdofunc").unwrap_or_default();
            let refs: BTreeMap<_, _> = skill.iter().filter(|(k, v)| !v.is_empty() && (k.starts_with("srvmissile") || k.starts_with("cltmissile")))
                .map(|(column, name)| (column.as_str(), json!({"name":name,"entity":hd_missile(&hd_missiles,name),"id":find(&missiles,"Missile",name).and_then(|r| int(r,"*ID"))}))).collect();
            let has_missile_route = missile_tables.skills.get(cell(skill, "skill"))
                .is_some_and(|row| !matches!(skill_route(row), SkillRoute::Other(_)));
            let routed_missile = has_missile_route.then(|| missile_tables.skill_missile(id, cell(skill, "skill")));
            let gameplay_missile = routed_missile.as_ref().map(|result| match result {
                Ok(name) => json!({"name":name,"id":find(&missiles,"Missile",name).and_then(|r|int(r,"*ID")),"entity":hd_missile(&hd_missiles,name)}),
                Err(reason) => json!({"reason":reason}),
            });
            let target_flags: BTreeMap<_, _> = skill.iter().filter(|(k,v)| k.starts_with("Target") && !v.is_empty() && *v != "0").collect();
            // Keep inferred target requirements separate from installed table flags and the preview's target fixture.
            let target = match srv {
                81 if skill_id==Some(365) && duriel::freeze::supports(id,365,slot as u8) => "living hostile susceptible target in aura radius and clear line",
                150 => "live melee target in range; monster A2 to-hit roll (classic Smite)",
                95 if skill_id == Some(317) && diablo::slot(id,317) == Some(slot as u8) => "aimed missile stream with hostile unit contact",
                22 if skill_id == Some(316) && diablo::slot(id,316) == Some(slot as u8) => "caster-centred nova with missile-unit contact",
                83 | 88 | 92 | 96 | 103 | 109 | 148 | 149 => "unit required",
                97 => "dead visible unit on a clear revival cell",
                98 => "first path point for a valid destination room",
                99 => "caster-centred ring",
                100 => "unit needed to apply damage",
                101 => "target unit or first path point",
                _ if routed_missile.is_some() => "aim point or unit (existing monster missile route)",
                _ if cell(skill, "TargetCorpse") == "1" => "corpse allowed by target flag",
                _ if cell(skill, "TargetAlly") == "1" => "ally allowed by target flag",
                _ => "handler requirements unresolved",
            };
            let mode_events = if mode.starts_with("seq_") {
                let sequence: Vec<_> = monseq.iter().filter(|row| cell(row,"sequence").eq_ignore_ascii_case(mode))
                    .filter_map(|row| Some(json!({"mode":cell(row,"mode"),"frame":int(row,"frame")?,"event":int(row,"event").filter(|e| *e != 0)?}))).collect();
                json!({"source":"monseq.txt","events":sequence})
            } else {
                let cof = format!("{}{mode}HTH", cell(monster, "Code"));
                match read_animdata(&animdata, &cof) {
                    Ok(anim) => json!({"source":"animdata.d2","cof":cof,"frames":anim.frames,"speed":anim.speed,"events":anim.events}),
                    Err(reason) => json!({"reason":reason}),
                }
            };
            let is_arrow = skill_id == Some(168) && arrow::supports(id, name, mode);
            let is_shaman = matches!(skill_id, Some(160 | 355)) && shaman::supports(id, name, mode);
            let glacial_clip = skill_id.and_then(|skill| u16::try_from(skill).ok())
                .and_then(|skill| glacial::source_clip(id, skill));
            let andariel_slot = skill_id.and_then(|skill| andariel::slot(id, skill as u16));
            let baal_inferno = skill_id == Some(317) && diablo::slot(id, 317) == Some(slot as u8);
            let hd_clip = if baal_inferno {
                Some("skill1")
            } else if andariel_slot == Some(slot as u8) {
                Some(if slot == 1 { "cast" } else { "attack1" })
            } else if skill_id == Some(365) && duriel::freeze::supports(id,365,slot as u8) {
                Some("neutral")
            } else if skill_id == Some(107) && duriel::charge::supports(id,107,slot as u8) {
                Some("walk")
            } else if skill_id == Some(10) && duriel::jab::supports(id,10,slot as u8) {
                Some("jab")
            } else if skill_id == Some(97) && duriel::supports(id,97,slot as u8) {
                Some("attack2")
            } else if is_arrow {
                Some("attack1")
            } else if is_shaman {
                Some("attack2")
            } else {
                glacial_clip.or_else(|| find(&monmode, "token", mode).map(|row| cell(row, "name")))
            };
            let hd_events = match (hd_path, hd_clip) {
                (None, _) => json!({"reason":"no HD entity mapping"}),
                (Some(_), None) => json!({"reason":"classic sequence needs an actor-specific HD clip mapping"}),
                (Some(folder), Some(clip)) => {
                    use d2r_render::map_particles::castapi::monfx::timelines_path;
                    let path = timelines_path(if baal_inferno { "baalcrab" } else { folder });
                    match timelines.entry(path.clone()).or_insert_with(|| json_of(read, &path)) {
                        Ok(source) => match source["timelines"].get(clip) {
                            Some(timeline) => json!({"source":path,"clip":clip,"duration":timeline["duration"],"events":timeline["animationEvents"]}),
                            None => json!({"source":path,"clip":clip,"reason":"monmode clip key absent from this timeline"}),
                        },
                        Err(reason) => json!({"source":path,"clip":clip,"reason":reason}),
                    }
                }
            };
            let variants = if skill_id == Some(335) {
                let base = refs.get("srvmissilea").and_then(|r| r["id"].as_i64());
                parts.zip(base).map(|(parts, base)| {
                    cell(parts, "S3v").trim_matches('"').split(',').map(str::trim).filter(|p| !p.is_empty())
                        .enumerate().map(|(index, part)| {
                            let id = base + index as i64;
                            let name = find(&missiles, "*ID", &id.to_string()).map(|m| cell(m, "Missile"));
                            json!({"part":part,"id":id,"name":name,"entity":name.and_then(|n|hd_missile(&hd_missiles,n))})
                        }).collect::<Vec<_>>()
                }).unwrap_or_default()
            } else {
                Vec::new()
            };
            let supported = supports(id, name, mode);
            let runtime = if skill_id == Some(198) && supported {
                "gameplay DiabRun sequence and charge"
            } else if skill_id.and_then(|n| u32::try_from(n).ok()).is_some_and(|n| admitted.contains(&n)) {
                "gameplay cast dispatcher admitted; actor and source preparation can withhold it"
            } else {
                match routed_missile {
                    Some(Ok(missile)) if missile_tables.missiles.contains_key(&missile) => "gameplay resolved monster missile is packed",
                    Some(Ok(_)) => "gameplay handler known; resolved missile outside packed monster set",
                    Some(Err(_)) => "gameplay handler known; missile row unresolved",
                    None => "no matched generic gameplay cast route",
                }
            };
            let preview = match (skill_id, hd_path) {
                (_, None) => "no HD entity mapping",
                (Some(365), _) if duriel::freeze::supports(id,365,slot as u8) => "Duriel equipped Holy Freeze aura and hostile recipient state",
                (Some(317), _) if diablo::slot(id,317) == Some(slot as u8) => "Baal Inferno sequence and aimed missile contact",
                (Some(316), _) if diablo::slot(id,316) == Some(slot as u8) => "Baal Nova ring and contact explosion",
                (Some(107), _) if duriel::charge::supports(id,107,slot as u8) => "Duriel targeted Charge approach and Bash contact",
                (Some(10), _) if duriel::jab::supports(id, 10, slot as u8) => "Duriel Jab sequence melee contacts",
                (Some(97), _) if duriel::supports(id, 97, slot as u8) => "Duriel Smite A2 melee contact and stunned receiver preview",
                (Some(59), _) if mephisto::slot(id, 59) == Some(slot as u8) => "Mephisto Blizzard shards, impacts and receiver contact preview",
                (Some(346), _) if mephisto::slot(id, 346) == Some(slot as u8) => "MephFrostNova ring and ice contact overlay preview",
                (Some(192), _) if mephisto::slot(id, 192) == Some(slot as u8) => "Mephisto PrimePoisonNova clouds and smoke puff preview",
                (Some(186), _) if mephisto::slot(id, 186) == Some(slot as u8) => "Mephisto PrimeBolt charged paths and target overlay preview",
                (Some(334), _) if mephisto::slot(id, 334) == Some(slot as u8) => "MephistoMissile orb and contact explosion preview",
                (Some(185), _) if mephisto::slot(id, 185) == Some(slot as u8) => "Mephisto PrimeLightning projectile and target overlay preview",
                (Some(332), _) if mephisto::slot(id, 332) == Some(slot as u8) => ZAKARUM_PREVIEW,
                (Some(skill @ (164 | 201)), _) if andariel::slot(id, skill as u16) == Some(slot as u8) => "Andariel stationary poison projectile preview",
                (Some(198), _) if supported => "DiabRun preview sequence adapter",
                (Some(335), _) if supported => "Doom Knight preview with original skull flight and wall contact",
                (_, _) if is_arrow => ARROW_PREVIEW,
                (_, _) if is_shaman => SHAMAN_PREVIEW,
                (_, _) if glacial_clip.is_some() => GLACIAL_PREVIEW,
                (Some(345), _) if slot == 5 && mode == "S2" && succubus::slot(id, 345) == Some(5) => SUCCUBUS_PREVIEW,
                (Some(44), _) if mode == "SC" && frost_nova::slot(id) == Some(slot as u8) => FROST_NOVA_PREVIEW,
                (Some(skill @ (309 | 310)), _) if matches!(mode, "S2" | "S3") && curse::slot(id, skill as u16) == Some(slot as u8) => {
                    if skill == 309 { DEFENSE_CURSE_PREVIEW } else { BLOOD_MANA_PREVIEW }
                }
                (Some(skill @ (66 | 72 | 87)), _) if curse::slot(id, skill as u16) == Some(slot as u8) => match skill {
                    66 => AMPLIFY_CURSE_PREVIEW,
                    72 => WEAKEN_CURSE_PREVIEW,
                    _ => DECREPIFY_CURSE_PREVIEW,
                },
                _ => "preview handler absent",
            };
            output.push(json!({
                "monster":id,"uniques":uniques,"enabled":cell(monster,"enabled"),"entity":hd_path,
                "slot":slot,"skill":name,"id":skill_id,"mode":mode,"level":level,"events":mode_events,"hdEvents":hd_events,
                "srvStart":int(skill,"srvstfunc"),"srvDo":int(skill,"srvdofunc"),"cltStart":int(skill,"cltstfunc"),"cltDo":int(skill,"cltdofunc"),
                "target":target,"targetFlags":target_flags,"missiles":refs,"summon":cell(skill,"summon"),
                "states":[cell(skill,"aurastate"),cell(skill,"auratargetstate"),cell(skill,"passivestate")],
                "sounds":[cell(skill,"stsound"),cell(skill,"dosound")],
                "components":parts.map(|r| [cell(r,"S3v"),cell(r,"S4v")]),"variants":variants,
                "gameplay":runtime,"gameplayMissile":gameplay_missile,"preview":preview,
            }));
        }
    }
    Ok(output)
}

#[test]
#[ignore = "requires the installed source GameFiles"]
fn installed_skill_census_and_playback() {
    let read = installed();
    let catalogue = skill_catalogue(read).unwrap();
    if let Some(path) = std::env::var_os("D2R_BESTIARY_SKILL_CENSUS") {
        let mut out = std::io::BufWriter::new(std::fs::File::create(path).unwrap());
        for row in &catalogue {
            use std::io::Write;
            writeln!(out, "{row}").unwrap();
        }
        std::io::Write::flush(&mut out).unwrap();
    }
    let distinct: std::collections::BTreeSet<_> = catalogue.iter().filter_map(|row| row["id"].as_u64()).collect();
    let unresolved = catalogue.iter().filter(|row| row["id"].is_null()).count();
    eprintln!("BE5 census rows={} unique skills={} missing IDs={unresolved}", catalogue.len(), distinct.len());
    let hd_modes = catalogue.iter().filter(|row| row["hdEvents"]["source"].is_string() && row["hdEvents"]["reason"].is_null()).count();
    eprintln!("BE5 census slot timelines with exact monmode key={hd_modes}");
    let de_seis = catalogue.iter().find(|row| row["monster"] == "doomknight3" && row["id"] == 335).unwrap();
    assert!(de_seis["uniques"].as_array().unwrap().contains(&json!("Lord De Seis")));
    assert_eq!(de_seis["hdEvents"]["clip"], "skill1");
    assert!(de_seis["hdEvents"]["events"].as_array().unwrap().iter().any(|event| event["type"] == "AnimationReleasePoint"));
    assert_eq!(de_seis["variants"][3], json!({"part":"unh","id":326,"name":"undeadmissile4","entity":"skull_unholy"}));
    let shaman = catalogue.iter().find(|row| row["monster"] == "fallenshaman2" && row["id"] == 160).unwrap();
    assert_eq!(shaman["gameplayMissile"]["name"], "shafire2");
    assert_eq!(shaman["hdEvents"]["clip"], "attack2");
    assert_eq!(shaman["gameplay"], "gameplay handler known; resolved missile outside packed monster set");
    let raven = catalogue.iter().find(|row| row["monster"] == "bloodraven" && row["id"] == 168).unwrap();
    assert_eq!(raven["gameplayMissile"]["name"], "raven1");
    assert_eq!(raven["hdEvents"]["clip"], "attack1");
    assert!(catalogue.iter().any(|row| row["monster"] == "diablo" && row["id"] == 198 && row["mode"] == DIAB_RUN_MODE));

    assert_eq!(catalogue.iter().filter(|row| row["preview"] == ARROW_PREVIEW).count(), 1);
    assert_eq!(catalogue.iter().filter(|row| row["preview"] == SHAMAN_PREVIEW).count(), 7);
    let glacial: Vec<_> = catalogue.iter().filter(|row| row["preview"] == GLACIAL_PREVIEW).collect();
    assert_eq!(glacial.len(), 2);
    for (monster, slot, skill, clip) in [("summoner", 1, 55, "cast"), ("fallenshaman6", 2, 348, "attack2")] {
        let row = glacial.iter().find(|row| row["monster"] == monster).unwrap();
        assert_eq!((&row["slot"], &row["id"], &row["hdEvents"]["clip"]), (&json!(slot), &json!(skill), &json!(clip)));
        assert_eq!(row["gameplayMissile"]["name"], "glacialspike");
    }
    let succubus: Vec<_> = catalogue.iter().filter(|row| row["preview"] == SUCCUBUS_PREVIEW).collect();
    assert_eq!(succubus.len(), 17);
    for row in succubus {
        assert_eq!((&row["slot"], &row["id"], &row["mode"]), (&json!(5), &json!(345), &json!("S2")));
        assert_eq!(row["events"]["events"], json!([[5, 2]]));
        assert_eq!(row["gameplayMissile"]["name"], "succubusmiss");
    }
    let nova: Vec<_> = catalogue.iter().filter(|row| row["preview"] == FROST_NOVA_PREVIEW).collect();
    assert_eq!(nova.len(), 3);
    for (monster, slot, action) in [("summoner", 2, [8, 2]), ("izual", 1, [10, 1]), ("uberizual", 1, [10, 1])] {
        let row = nova.iter().find(|row| row["monster"] == monster).unwrap();
        assert_eq!((&row["slot"], &row["mode"], &row["hdEvents"]["clip"]), (&json!(slot), &json!("SC"), &json!("cast")));
        assert_eq!(row["events"]["events"], json!([action]));
    }
    for (skill, preview) in [(309, DEFENSE_CURSE_PREVIEW), (310, BLOOD_MANA_PREVIEW)] {
        let rows: Vec<_> = catalogue.iter().filter(|row| row["preview"] == preview).collect();
        assert_eq!(rows.len(), 21);
        for row in rows {
            assert_eq!(row["id"], skill);
            let slot = curse::slot(row["monster"].as_str().unwrap(), skill as u16).unwrap();
            assert_eq!(row["slot"], slot);
            assert!(matches!(row["hdEvents"]["clip"].as_str(), Some("skill2" | "skill3")));
        }
    }
    // Cantor1-6 Skill2 ZakarumLightning (S1) reuses the PrimeLightning monsterlight path;
    // lightningsentry/deathsentry 332 stay unrouted (trap sequences).
    let zakarum: Vec<_> = catalogue.iter().filter(|row| row["preview"] == ZAKARUM_PREVIEW).collect();
    assert_eq!(zakarum.len(), 6);
    for row in zakarum {
        assert!(row["monster"].as_str().is_some_and(|m| m.starts_with("cantor")));
        assert_eq!((&row["slot"], &row["id"], &row["mode"]), (&json!(2), &json!(332), &json!("S1")));
        assert_eq!(row["events"]["events"], json!([[7, 2]]));
    }
    // Every installed Amplify Damage / Weaken / Decrepify picker row is routed: succubuswitch1-9
    // Skill1/Skill2 (S2), baalthrone Skill1 (S3), plus the existing Summoner Weaken (SC) and Knight Decrepify (S2).
    for (preview, skill, expected) in [
        (AMPLIFY_CURSE_PREVIEW, 66, (1..=9).map(|n| (format!("succubuswitch{n}"), 1, "S2")).collect::<Vec<_>>()),
        (WEAKEN_CURSE_PREVIEW, 72, std::iter::once(("summoner".to_string(), 5, "SC"))
            .chain((1..=9).map(|n| (format!("succubuswitch{n}"), 2, "S2"))).collect()),
        (DECREPIFY_CURSE_PREVIEW, 87, std::iter::once(("baalthrone".to_string(), 1, "S3"))
            .chain(["doomknight3", "dkmag1", "dkmag2", "dkmag3"].map(|m| (m.to_string(), 4, "S2"))).collect()),
    ] {
        let mut rows: Vec<_> = catalogue.iter().filter(|row| row["preview"] == preview)
            .map(|row| (row["monster"].as_str().unwrap().to_string(), row["slot"].as_u64().unwrap(), row["mode"].as_str().unwrap()))
            .collect();
        assert!(catalogue.iter().filter(|row| row["preview"] == preview).all(|row| row["id"] == skill));
        let mut expected: Vec<_> = expected.into_iter().map(|(m, s, mode)| (m, s as u64, mode)).collect();
        rows.sort();
        expected.sort();
        assert_eq!(rows, expected);
    }

    let cases = [
        ("doomknight2", "doomknight2", 1), ("doomknight3", "doomknight3", 2),
        ("dkmag1", "doomknight3", 2), ("dkmag2", "doomknight3", 2), ("dkmag3", "doomknight3", 2),
    ];
    let mut failures = Vec::new();
    for (monster, folder, hand_count) in cases {
        match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| check_skulls(read, monster, folder, hand_count))) {
            Ok(Ok(())) => eprintln!("BE5 {monster}: source + 4 wall contacts passed"),
            Ok(Err(e)) => failures.push(format!("{monster}: {e}")),
            Err(_) => failures.push(format!("{monster}: assertion failed (see preceding trace)")),
        }
    }
    for monster in ["diablo", "diabloclone", "uberdiablo"] {
        match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| check_diab_run(read, monster))) {
            Ok(Ok(())) => (),
            Ok(Err(e)) => failures.push(format!("{monster} DiabRun: {e}")),
            Err(_) => failures.push(format!("{monster} DiabRun: assertion failed (see preceding trace)")),
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

fn check_diab_run(read: Read<'_>, monster: &str) -> Result<(), String> {
    let archive = read("data/hd/character/enemy/diablo/animation/combined.animations")?;
    let duration = |clip: &str| {
        let mut reader = d2r_assets::gr2::Reader::new(&archive).map_err(|e| format!("{e:?}"))?;
        let anim = d2r_animation::decode::read_animation(&mut reader, clip).map_err(|e| format!("{e:?}"))?;
        Ok(anim.duration)
    };
    let run = DiabRun::from_source(read, monster, duration)?;
    assert_eq!(run.first_clip(), "runstart");
    assert_eq!(run.speed, 62.5);
    assert_eq!(run.strike.unwrap().event_frame, 18);
    assert_eq!(run.start_sound.as_deref(), Some("diablo_run"));
    let start = run.steps[0].span_s;
    for (distance, heading) in [(30., [1., 0.]), (240., [0.6, -0.8])] {
        let cycle_s = run.cycle_s(distance);
        assert_eq!(run.sample(0., distance).clip, "runstart");
        let moving = run.sample(start + (distance / run.speed) * 0.5, distance);
        assert_eq!(moving.clip, "run");
        assert!((moving.distance - distance * 0.5).abs() < 0.001);
        let strike = run.strike_s(distance).unwrap();
        let striking = run.sample(strike, distance);
        assert_eq!(striking.clip, "runattack1");
        assert_eq!(striking.distance, distance);
        assert_eq!(run.events(None, 0., distance), vec![RunEvent::Start { sound: Some("diablo_run") }]);
        assert_eq!(run.events(Some(strike - 0.04), strike + 0.04, distance), vec![RunEvent::Strike { sequence_frame: 18 }]);
        assert!(run.events(Some(strike), strike + 0.04, distance).is_empty());
        let looped = run.sample(cycle_s + 0.01, distance);
        assert_eq!(looped.clip, "runstart");
        assert_eq!(looped.displacement_hd(heading, distance), striking.displacement_hd(heading, distance));
        assert_eq!(run.events(Some(strike), cycle_s + 0.04, distance), vec![RunEvent::Start { sound: Some("diablo_run") }]);
        eprintln!("BE5 {monster} DiabRun {distance} HD heading={heading:?} sequence {} -> {} -> {} speed={} strike_s={strike} cycle_s={cycle_s}", run.first_clip(), moving.clip, striking.clip, run.speed);
    }
    Ok(())
}

fn check_skulls(read: Read<'_>, monster: &str, folder: &str, hand_count: usize) -> Result<(), String> {
    let cast = SkullCast::load(read, monster, &format!("data/hd/character/enemy/{folder}.json"))?;
    assert_eq!((&*cast.mode, &*cast.clip), ("S1", "skill1"));
    assert!((cast.release.time - 0.666_666_75).abs() < 0.000_001, "{:?}", cast.release);
    assert_eq!(cast.release.bone, "R_weapon_attach");
    let wall = ShowcaseWall::new([0.0, 0.0], [DEFAULT_TARGET_HD, 0.0], 100.0)?;
    for (index, var) in cast.variants.iter().enumerate() {
        assert_eq!(var.row.id, 323 + index as i32);
        assert!(var.hard_kill);
        assert_eq!(var.hands.len(), hand_count);
        assert!(var.hands.iter().all(|h| h.hard_kill && h.model.ends_with(".model") && h.program.ends_with(".particles")));
        let flight = SkullFlight::trace(&var.row, [0., 0., 0.], &wall)?;
        assert_eq!(flight.contact.end.kind(), EndKind::Barrier);
        assert!(matches!(flight.contact.end, End::Barrier(block) if block.mask & mask::MISSILE_BARRIER != 0));
        assert!(flight.position(flight.contact.time_s() * 0.5).is_some());
        assert!(flight.position(flight.contact.time_s()).is_none());
        eprintln!("BE5 {monster}/{} {} {} {} release={} contact={} @ {:?} offset={:?} track={:?} travel={:?} impactSound={:?} hands={:?}",
            var.part, var.row.id, var.entity, var.program, cast.release_source, flight.contact.tick, flight.impact, var.offset, var.track_transition,
            var.row.travel_sound, var.row.hit_sound, var.hands.iter().map(|h| &h.bone).collect::<Vec<_>>());
        assert_eq!(var.row.hit_sound.is_empty(), matches!(index, 0 | 3));
        assert_eq!(flight.hit.hit_sound.as_deref(), (!var.row.hit_sound.is_empty()).then_some(var.row.hit_sound.as_str()));
        assert!(flight.hit.removed && flight.hit.explosion.is_none() && flight.hit.client_hit_sub_missiles.is_empty());

        let mut playback = SkullPlayback::new(22, [0., 0.], [0., -DEFAULT_TARGET_HD], &var.row)?;
        let release = f64::from(cast.release.time);
        let clip = cast.release.time + 0.05;
        assert!(!playback.update(release - 0.01, cast.release.time, clip, &var.row, || panic!("early launch"))?.started);
        let cast_at = [1., 1., -2.]; // moving caster's sampled release, separate from the fixed wall
        let from_hand = [2., 8., -7.];
        let spawn = || Ok(SkullSpawn { origin: cast_at, release: Some(from_hand) });
        let frame = playback.update(release + 0.02, cast.release.time, clip, &var.row, spawn)?;
        assert!(frame.started && !frame.ended);
        let current = frame.flight.unwrap();
        let contact_s = current.contact.time_s();
        assert_eq!(current.emitter_at(var, 0.0), from_hand);
        let after_track = current.position(0.5).unwrap();
        assert_eq!(current.emitter_at(var, 0.5), [after_track[0], after_track[1] + 4.5, after_track[2]]);
        assert!(!playback.update(release + contact_s * 0.5, cast.release.time, clip, &var.row, || panic!("duplicate launch"))?.started);
        assert!(playback.update(release + contact_s + 0.001, cast.release.time, clip, &var.row, || unreachable!())?.ended);
        assert!(!playback.update(release + contact_s + 0.002, cast.release.time, clip, &var.row, || unreachable!())?.ended);
        let loop_s = SkullPlayback::cycle_s(cast.release.time, clip, var);
        assert!(playback.update(loop_s + release + 0.02, cast.release.time, clip, &var.row, spawn)?.started);
        let mut replacement = SkullPlayback::new(23, [0., 0.], [0., -DEFAULT_TARGET_HD], &var.row)?;
        assert_eq!(replacement.serial(), 23);
        assert!(!replacement.update(release - 0.01, cast.release.time, clip, &var.row, || panic!("stale launch"))?.ended);
    }
    assert_eq!(cast.variants.len(), 4);
    if monster == folder {
        check_knight_bones(read, folder, &cast)?;
    }
    if monster == folder && let Some(repo) = std::env::var_os("D2R_BESTIARY_SKILL_PREP") {
        let prepared = super::skull::fx::LoadedSkulls::load(std::path::Path::new(&repo), &cast)?;
        assert_eq!(cast.variants[prepared.default_variant()].part, "unh");
        for (index, variant) in cast.variants.iter().enumerate() {
            for target in [[-21., -21.], [9., 28.]] {
                let mut playback = SkullPlayback::new(30, [0., 0.], target, &variant.row)?;
                let frame = playback.update(f64::from(cast.release.time) + 0.02, cast.release.time, 1.1, &variant.row, || {
                    Ok(SkullSpawn { origin: [0., 0., 0.], release: Some([1., 6., 2.]) })
                })?;
                let flight = frame.flight.ok_or("installed oblique flight did not launch")?;
                assert_eq!(flight.contact.end.kind(), EndKind::Barrier);
                prepared.verify_flight(index, variant, flight)?;
            }
        }
        eprintln!("BE5 {monster}: original live missile renderer frames and Standard cores qualified on both oblique headings");
    }
    Ok(())
}

fn check_knight_bones(read: Read<'_>, folder: &str, cast: &SkullCast) -> Result<(), String> {
    let base = format!("data/hd/character/enemy/{folder}");
    let skeleton_bytes = read(&format!("{base}/skeleton/{folder}.skeleton"))?;
    let animation_bytes = read(&format!("{base}/animation/combined.animations"))?;
    let mut skeleton_reader = d2r_assets::gr2::Reader::new(&skeleton_bytes).map_err(|e| e.to_string())?;
    let mut animation_reader = d2r_assets::gr2::Reader::new(&animation_bytes).map_err(|e| e.to_string())?;
    let skeleton = d2r_assets::skeleton::read_skeleton(&mut skeleton_reader).map_err(|e| e.to_string())?;
    let animation = d2r_animation::decode::read_animation(&mut animation_reader, &cast.clip).map_err(|e| e.to_string())?;
    assert!(animation.duration > cast.release.time);
    let first = d2r_animation::pose_original(&skeleton, &animation, 0.0).map_err(|e| e.to_string())?;
    let release = d2r_animation::pose_original(&skeleton, &animation, cast.release.time).map_err(|e| e.to_string())?;
    for hand in &cast.variants[0].hands {
        let bone = skeleton.bones.iter().position(|bone| bone.name == hand.bone).ok_or_else(|| format!("{folder}: missing posed hand {}", hand.bone))?;
        let start = &first.world[bone][12..15];
        let end = &release.world[bone][12..15];
        assert!(end.iter().all(|v| v.is_finite()) && start != end, "{folder} {} {start:?} {end:?}", hand.bone);
        eprintln!("BE5 {folder} {} source pose from {start:?} to {end:?} at {} s", hand.bone, cast.release.time);
    }
    Ok(())
}
