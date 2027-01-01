//! Checks against the installed tables and real saves. They need game files, so they run only when asked for:
//! `D2R_GAME_FILES` names the installation and `THEORYCRAFTER_SAVES` a directory with copies of saves.

use std::collections::BTreeMap;
use std::sync::Arc;

use d2_save::character::{self, Character};
use d2r_ui::ui::Input;
use serde_json::{Value, json};

use super::*;
use crate::mods::theorycrafter::edits::{self, Builds};
use crate::mods::theorycrafter::hub::Hosted;

/// Builds in memory.
#[derive(Default)]
struct Shelf(Mutex<BTreeMap<String, Vec<u8>>>);

impl Builds for Shelf {
    fn store(&self, name: &str, save: &[u8]) -> Result<(), String> {
        self.0.lock().unwrap().insert(name.into(), save.to_vec());
        Ok(())
    }

    fn load(&self, name: &str) -> Result<Vec<u8>, String> {
        self.0.lock().unwrap().get(name).cloned().ok_or_else(|| "no such build".into())
    }
}

fn read(bytes: &[u8]) -> (Arc<Data>, Character) {
    let version = u32::from_le_bytes(bytes[4..8].try_into().unwrap());
    if version < 97 {
        let data = Data::for_edition(LEGACY).unwrap();
        let c = character::read(bytes, &data.save).unwrap();
        return (data, c);
    }
    let data = Data::for_edition(3).unwrap();
    let c = character::read(bytes, &data.save).unwrap();
    let data = Data::for_edition(c.d2r.as_ref().unwrap().game_version()).unwrap();
    let c = character::read(bytes, &data.save).unwrap();
    (data, c)
}

fn saves() -> Vec<(String, Vec<u8>)> {
    let dir = std::env::var_os("THEORYCRAFTER_SAVES").expect("THEORYCRAFTER_SAVES");
    let mut out: Vec<_> = std::fs::read_dir(dir).unwrap().flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|e| e == "d2s"))
        .map(|p| (p.file_stem().unwrap().to_string_lossy().into_owned(), std::fs::read(&p).unwrap())).collect();
    out.sort();
    // A character that was never in a game has only its header.
    out.retain(|(name, bytes)| {
        let fresh = bytes.len() == d2_save::save_header::HEADER_LEN;
        if fresh {
            let error = edits::apply(&Data::for_edition(LEGACY).unwrap(), bytes, &[], &Shelf::default()).unwrap_err();
            assert!(error.contains("play it once"), "{name}: {error}");
        }
        !fresh
    });
    assert!(!out.is_empty(), "no saves");
    // The same heroes as characters of the game without the expansion.
    let classic: Vec<_> = out.iter().filter(|(_, bytes)| bytes[4] == 96).filter_map(|(name, bytes)| {
        let (data, mut c) = read(bytes);
        if c.header.class > 4 || !c.header.expansion {
            return None;
        }
        c.header.expansion = false;
        c.header.merc = Default::default();
        (c.items.player, c.items.corpses, c.items.mercenary, c.items.golem) = Default::default();
        Some((format!("{name} without the expansion"), edits::write(&c, &data).unwrap()))
    }).take(1).collect();
    out.extend(classic);
    out
}

fn expansion(data: &Data, c: &Character) -> bool {
    if data.edition == LEGACY { c.header.expansion } else { data.edition != 1 }
}

/// Applies edits that all have to work.
fn applied(data: &Data, bytes: &[u8], edits: &[Edit]) -> Character {
    let (out, outcomes) = edits::apply(data, bytes, edits, &Shelf::default()).unwrap();
    for o in &outcomes {
        assert!(o.ok, "{}", o.text);
    }
    character::read(&out, &data.save).unwrap()
}

fn refused(data: &Data, bytes: &[u8], edit: Edit) -> String {
    let (out, outcomes) = edits::apply(data, bytes, &[edit], &Shelf::default()).unwrap();
    assert!(!outcomes[0].ok, "{} should be refused", outcomes[0].text);
    let (before, after) = (character::read(bytes, &data.save).unwrap(), character::read(&out, &data.save).unwrap());
    assert!(before.items == after.items && before.stats.stats == after.stats.stats, "a refused edit changes nothing");
    outcomes[0].text.clone()
}

/// An empty bag and stash, so that room is never the reason of a failure.
fn emptied(data: &Data, c: &Character) -> Vec<u8> {
    let mut c = c.clone();
    c.items.player.clear();
    edits::write(&c, data).unwrap()
}

#[test]
#[ignore = "needs the installed game and saves"]
fn installed_saves_keep_everything_without_edits() {
    for (name, bytes) in saves() {
        let (data, before) = read(&bytes);
        let after = applied(&data, &bytes, &[]);
        assert!(before.items == after.items && before.stats.stats == after.stats.stats && before.skills == after.skills, "{name}");
        eprintln!("{name}: edition {}, class {}, {} items", data.edition, before.header.class, before.items.player.len());
    }
}

#[test]
#[ignore = "needs the installed game and saves"]
fn installed_hero_values_stop_at_the_field_width() {
    for (name, bytes) in saves() {
        let (data, before) = read(&bytes);
        for (id, key) in [(0, "strength"), (2, "dexterity"), (3, "vitality"), (1, "energy"), (5, "skill_points"), (4, "stat_points")] {
            let top = data.hero_limit(id);
            let after = applied(&data, &bytes, &[Edit::Hero(json!({ key: top }))]);
            assert_eq!(edits::hero_stat(&after, id), top as u64, "{name} {key}");
            refused(&data, &bytes, Edit::Hero(json!({ key: top + 1 })));
            eprintln!("{name}: {key} up to {top}");
        }
        let after = applied(&data, &bytes, &[Edit::Hero(json!({ "level": 99, "gold": 990_000, "stash_gold": 2_500_000 }))]);
        assert_eq!((after.header.level, edits::hero_stat(&after, 12)), (99, 99), "{name}");
        // Points of attributes come back in full.
        let reset = applied(&data, &bytes, &[Edit::Hero(json!({ "reset_stats": true }))]);
        let sum = |c: &Character| [0, 1, 2, 3, 4].map(|id| edits::hero_stat(c, id)).iter().sum::<u64>();
        assert_eq!(sum(&before), sum(&reset), "{name}");
        let (spent, free) = (before.skills.iter().map(|s| i64::from(*s)).sum::<i64>(), edits::hero_stat(&before, 5) as i64);
        let reset = Edit::Hero(json!({ "reset_skills": true }));
        if spent + free > data.hero_limit(5) {
            // More points than the save can hold unspent are not thrown away.
            assert!(refused(&data, &bytes, reset).contains("at most"));
        } else {
            let after = applied(&data, &bytes, &[reset]);
            assert!(after.skills.iter().all(|s| *s == 0));
            assert_eq!(edits::hero_stat(&after, 5) as i64, spent + free, "{name}");
        }
    }
}

#[test]
#[ignore = "needs the installed game and saves"]
fn installed_item_stats_stop_at_the_field_width() {
    for (name, bytes) in saves() {
        let (data, c) = read(&bytes);
        let bytes = emptied(&data, &c);
        let ring = |stat: &str, value: i64| Edit::Create { spec: json!({ "code": "rin", "quality": "magic", "stats": [{ "stat": stat, "value": value }] }), place: Place::Auto };
        for stat in ["fireresist", "strength", "maxhp", "tohit", "item_magicbonus", "item_allskills", "item_fastercastrate", "maxdamage"] {
            let (_, top) = data.item_range(stat).unwrap();
            let id = data.stat_id(stat).unwrap();
            let after = applied(&data, &bytes, &[ring(stat, top)]);
            let stats = &after.items.player[0].item.ext.as_ref().unwrap().lists;
            assert!(format!("{stats:?}").contains(&top.to_string()), "{name} {stat} ({id}) {top}: {stats:?}");
            refused(&data, &bytes, ring(stat, top + 1));
            eprintln!("{name}: {stat} up to {top}");
        }
        let fire = data.item_range("fireresist").unwrap().1;
        assert_eq!(fire, if data.edition == LEGACY { 205 } else { 311 }, "{name}");
    }
}

/// Every base, unique, set item and runeword of the tables can be created, written and read back.
#[test]
#[ignore = "needs the installed game and saves"]
fn installed_items_can_all_be_created() {
    let mut done = std::collections::HashSet::new();
    let mut failures = Vec::new();
    for (name, bytes) in saves() {
        let (data, c) = read(&bytes);
        let full = expansion(&data, &c);
        if !done.insert((data.edition, full)) {
            continue;
        }
        let bytes = emptied(&data, &c);
        let mut specs: Vec<(bool, Value)> = Vec::new();
        for b in data.bases.values() {
            specs.push((b.expansion, json!({ "code": b.code })));
            if !b.compact {
                specs.push((b.expansion, json!({ "code": b.code, "quality": "superior", "ethereal": true })));
            }
        }
        for kind in [Kind::Unique, Kind::SetItem, Kind::Runeword] {
            for hit in kb::search(&data, "", Some(kind), usize::MAX) {
                let (key, hit) = (hit.key.clone(), hit);
                match kind {
                    Kind::Unique => specs.push((data.unique(&key).unwrap().expansion, json!({ "unique": hit.key }))),
                    Kind::SetItem => specs.push((false, json!({ "set": hit.key }))),
                    _ => {
                        let w = data.runeword(&key).unwrap();
                        let base = data.bases.values().find(|b| data.fits(&b.code, &w.include, &w.exclude) && data.max_sockets(b, 99) >= w.runes.len() as i64);
                        if let Some(base) = base {
                            specs.push((true, json!({ "code": base.code, "runeword": hit.key })));
                        }
                    }
                }
            }
        }
        let (mut made, mut kept_out) = (0, 0);
        for (needs_expansion, spec) in specs {
            let edit = Edit::Create { spec: spec.clone(), place: Place::Auto };
            let (_, outcomes) = edits::apply(&data, &bytes, &[edit], &Shelf::default()).unwrap();
            match (outcomes[0].ok, full || !needs_expansion) {
                (true, true) => made += 1,
                (false, false) => kept_out += 1,
                (false, true) if !full && outcomes[0].text.contains("expansion") => kept_out += 1,
                (ok, _) => failures.push(format!("{name}: edition {}: {spec}: ok {ok}: {}", data.edition, outcomes[0].text)),
            }
        }
        eprintln!("{name}: edition {}, expansion {full}: {made} kinds created, {kept_out} refused without the expansion", data.edition);
    }
    assert!(failures.is_empty(), "{} failures:\n{}", failures.len(), failures.join("\n"));
}

#[test]
#[ignore = "needs the installed game and saves"]
fn installed_items_can_be_changed_copied_and_deleted() {
    for (name, bytes) in saves() {
        let (data, c) = read(&bytes);
        let bytes = emptied(&data, &c);
        let (sword, at) = ("crs", Place::At { page: PAGE_INVENTORY, x: 0, y: 0 });
        let target = || edits::Target { place: at, code: sword.into() };
        let after = applied(&data, &bytes, &[
            Edit::Create { spec: json!({ "code": sword, "sockets": 3 }), place: Place::Auto },
            Edit::Modify { target: target(), spec: json!({ "ethereal": true, "max_durability": 33, "durability": 33 }) },
            Edit::Copy { target: target(), place: Place::Page(PAGE_STASH) },
            Edit::Create { spec: json!({ "unique": "The Stone of Jordan" }), place: Place::Worn(6) },
        ]);
        assert_eq!(after.items.player.len(), 3, "{name}");
        let bytes = edits::write(&after, &data).unwrap();
        let after = applied(&data, &bytes, &[Edit::Delete { target: target() }]);
        assert_eq!(after.items.player.len(), 2, "{name}");
        refused(&data, &bytes, Edit::Create { spec: json!({ "unique": "Harlequin Crest" }), place: Place::Worn(6) });
        let shelf = Shelf::default();
        edits::apply(&data, &bytes, &[Edit::SaveBuild("a".into())], &shelf).unwrap();
        let (back, o) = edits::apply(&data, &emptied(&data, &c), &[Edit::LoadBuild("a".into())], &shelf).unwrap();
        assert!(o[0].ok, "{}", o[0].text);
        assert_eq!(character::read(&back, &data.save).unwrap().items.player.len(), 3, "{name}");
    }
}

#[test]
#[ignore = "needs the installed game"]
fn installed_knowledge_answers() {
    let data = Data::for_edition(3).unwrap();
    for (query, kind, want) in [
        ("harlequin", Kind::Unique, "Harlequin Crest"), ("enigma", Kind::Runeword, "Enigma"), ("baal", Kind::Monster, "Baal"),
        ("blizzard", Kind::Skill, "Blizzard"), ("chaos sanctuary", Kind::Level, "Chaos Sanctuary"), ("archon plate", Kind::Base, "Archon Plate"),
    ] {
        let hits = kb::search(&data, query, Some(kind), 5);
        assert!(hits.iter().any(|h| h.name.contains(want)), "{query}: {:?}", hits.iter().map(|h| &h.name).collect::<Vec<_>>());
        let found = kb::lookup(&data, kind, want).unwrap_or_else(|e| panic!("{want}: {e}"));
        eprintln!("{want}: {found}");
        assert!(!found.to_string().contains("_perlevel"), "{want}");
    }
    // Typed or misheard names.
    for (query, want) in [("harlekin crest", "Harlequin Crest"), ("shaako", "Shako"), ("stone jordan", "The Stone of Jordan"), ("mefisto", "Mephisto")] {
        let hits = kb::search(&data, query, None, 3);
        assert!(hits.iter().any(|h| h.name == want), "{query}: {:?}", hits.iter().map(|h| &h.name).collect::<Vec<_>>());
    }
    assert!(kb::search(&data, "xqzzvw", None, 3).is_empty());
    for name in ["Baal", "Diablo", "Mephisto", "Andariel", "Duriel", "Zombie"] {
        let m = data.monster(name).unwrap();
        eprintln!("{name}: row {} {} killable {} level {:?} life {:?}", m.id, m.key, m.killable, m.level, m.life);
        assert!(m.level[0] < 70, "{name} is the one of the normal game");
    }
}

/// Draws every tab to `THEORYCRAFTER_SHOTS/<name>.rgba` (1920x1080, RGBA).
#[test]
#[ignore = "needs the installed game"]
fn installed_panel_pictures() {
    use d2r_ui::options::store::{MemBackend, Store};
    let dir = std::path::PathBuf::from(std::env::var_os("THEORYCRAFTER_SHOTS").expect("THEORYCRAFTER_SHOTS"));
    std::fs::create_dir_all(&dir).unwrap();
    let data = Data::for_edition(3).unwrap();
    let reader = d2r_ui::assets::GameReader::new().unwrap();
    let settings = Arc::new(std::sync::RwLock::new(Store::load(Box::new(MemBackend::default()), |_| None)));
    let mut overlay = crate::presentation::window::configured_overlay(Box::new(reader), settings).unwrap();
    let mut snapshot = Snapshot::default();
    snapshot.hud.class = Some(1);
    for (id, v) in [(0, 156), (1, 35), (2, 25), (3, 320), (4, 5), (5, 3), (12, 92)] {
        snapshot.hud.attributes.insert(id, v);
    }
    snapshot.gold = Some(412_000);
    hub().set_hosted(Some(Hosted { character: "Preview".into(), edition: 3 }));
    let (w, h) = (1920u32, 1080u32);
    let mut shoot = |panel: &mut Panel, name: &str| {
        // The second frame has the sizes the first one measured.
        for _ in 0..2 {
            let out = overlay.custom(&Input::default(), w, h, |u| {
                panel.draw(u, [w, h], &Input::default(), &snapshot);
            });
            let mut rgba = vec![0u8; (w * h * 4) as usize];
            d2r_ui::draw::raster(&out.list, overlay.glyphs(), &mut rgba, w, h);
            std::fs::write(dir.join(format!("{name}.rgba")), &rgba).unwrap();
            assert!(rgba.chunks(4).filter(|p| p[3] > 0).count() > 500_000, "{name} is empty");
        }
    };
    let mut panel = Panel::default();
    panel.show(Tab::Items);
    panel.source = Source::Of(Kind::Unique);
    panel.draft = Some(Draft::new(json!({ "unique": "Harlequin Crest" })));
    shoot(&mut panel, "items-unique");
    panel.source = Source::Of(Kind::Runeword);
    panel.draft = Some(Draft::new(json!({ "code": "uui", "runeword": "Enigma" })));
    shoot(&mut panel, "items-runeword");
    let affix = |prefix: bool, name: &str| {
        let list = if prefix { &data.prefixes } else { &data.suffixes };
        list.iter().filter(|a| a.name == name && data.fits("amu", &a.include, &a.exclude)).map(|a| a.id).next_back().unwrap_or_else(|| panic!("{name}"))
    };
    let mut rare = Draft::new(json!({ "code": "amu", "rare": { "prefixes": [affix(true, "Chromatic")], "suffixes": [affix(false, "of the Apprentice")] } }));
    rare.add_stat(data.stat_id("strength").unwrap() as u16, 0, 30);
    panel.draft = Some(rare);
    panel.picking = Some(Picking::Affix { prefix: true, slot: 1 });
    shoot(&mut panel, "items-affix");
    hub().queue(Edit::Create { spec: json!({ "unique": "Harlequin Crest" }), place: Place::Auto }).unwrap();
    for (tab, name) in [(Tab::Hero, "hero"), (Tab::Monsters, "monsters"), (Tab::Damage, "damage"), (Tab::Assistant, "assistant"), (Tab::Voice, "voice"), (Tab::Settings, "settings")] {
        panel.show(tab);
        if tab == Tab::Monsters {
            panel.monster = data.monster("Baal").map(|m| m.id);
        }
        if tab == Tab::Assistant {
            for (who, text) in [
                (Speaker::Player, "How much cast rate do I need for the next step?"), (Speaker::Tool, "breakpoints"),
                (Speaker::Assistant, "This is a sample answer to show the layout."),
            ] {
                hub().line(who, text);
            }
        }
        shoot(&mut panel, name);
    }
    hub().set_hosted(None);
}

/// Misheard names become names of the installed tables, and ordinary sentences stay as they are.
#[test]
#[ignore = "needs the installed game files"]
fn installed_names_are_put_right() {
    use crate::mods::theorycrafter::names::{Names, joined};
    for edition in [LEGACY, 3] {
        let names = Names::of(&Data::for_edition(edition).unwrap());
        let mut wrong = Vec::new();
        for (heard, want) in [
            ("give me a harlekin crest", "Harlequin Crest"),
            ("spawn mefisto here", "Mephisto"),
            ("an a racnid mesh please", "Arachnid Mesh"),
            ("make me tall russia's guardianship", "Tal Rasha's Guardianship"),
            ("compare it with stone of jordon", "Stone of Jordan"),
            ("travel to the arcane sanctuary", "Arcane Sanctuary"),
        ] {
            let got = joined(&names.correct(heard));
            if !got.to_lowercase().contains(&want.to_lowercase()) {
                wrong.push(format!("{edition}: {heard:?} -> {got:?}, wanted {want}"));
            }
        }
        for plain in [
            "how much damage do I do against a boss in hell",
            "please spawn ten monsters near me and then kill all of them",
            "what is the next step for faster cast rate",
            "give me more life and set my level to ninety nine",
            "add two hundred strength to my hero and make the item perfect",
            "can you show me the last hits in the damage log",
            "I would like to have better resistances, what should I change",
            "remove the third ring from my inventory and copy the other one",
            "why does this take so long, stop it now",
            "how many hits until he is dead when I use my strongest skill",
            "set all stats to the highest value this save can store",
            "which weapon is better for a sorceress, the staff or the orb",
        ] {
            let pieces = names.correct(plain);
            if pieces.iter().any(|p| p.heard.is_some()) {
                wrong.push(format!("{edition}: changed {plain:?} to {:?}", joined(&pieces)));
            }
        }
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    }
}

/// The downloads work, a stopped one leaves nothing behind, and the downloaded program understands a recording.
#[test]
#[ignore = "downloads 90 MB"]
fn whisper_is_downloaded_and_understands_speech() {
    use crate::mods::theorycrafter::settings::{Engine, Settings, Speech};
    use crate::mods::theorycrafter::{voice::Recording, whisper};
    use std::time::{Duration, Instant};
    let wait = |key: &str| {
        let begun = Instant::now();
        while let Some(t) = whisper::transfer(key) {
            if let Some(e) = t.failed {
                return Err(e);
            }
            assert!(begun.elapsed() < Duration::from_secs(90), "{key} takes too long: {} of {}", t.done, t.total);
            std::thread::sleep(Duration::from_millis(50));
        }
        Ok(())
    };
    let program = &whisper::PROGRAMS[0];
    program.download();
    wait(program.key()).unwrap();
    assert!(program.installed());
    let big = whisper::MODELS.iter().max_by_key(|m| m.size).unwrap();
    whisper::download_model(big);
    std::thread::sleep(Duration::from_millis(1500));
    whisper::cancel(big.file);
    wait(big.file).unwrap();
    assert!(whisper::model_path(big.file).is_none());
    // The same file through the search for other models.
    whisper::find("https://huggingface.co/ggerganov/whisper.cpp/blob/main/ggml-tiny.bin").unwrap();
    while whisper::transferring() {
        std::thread::sleep(Duration::from_millis(50));
    }
    let remote = whisper::found().unwrap().unwrap().remove(0);
    whisper::download_remote(&remote);
    wait(&remote.file()).unwrap();
    assert_eq!(whisper::other_models().len(), 1);

    let settings = Settings { speech: Speech::Whisper, engine: Engine::Processor, whisper_model: remote.file(), ..Default::default() };
    assert_eq!(whisper::missing(&settings), None);
    let recording = Recording::play(std::env::var_os("THEORYCRAFTER_SPOKEN").expect("THEORYCRAFTER_SPOKEN").into()).unwrap();
    let (mut server, mut live) = (None, Vec::new());
    let text = whisper::listen(&mut server, &settings, &recording.sound, "Diablo II.", &mut |t| live.push(t.to_string())).unwrap();
    println!("live: {live:#?}\nend: {text}");
    assert!(!live.is_empty() && text.to_lowercase().contains("monsters"), "{text}");
    drop(server);
    whisper::remove_model(&remote.file()).unwrap();
    program.remove().unwrap();
    let left: Vec<_> = std::fs::read_dir(whisper::home().unwrap()).unwrap().flatten().flat_map(|e| std::fs::read_dir(e.path()).into_iter().flatten().flatten().map(|f| f.path()).collect::<Vec<_>>()).collect();
    assert!(left.is_empty(), "{left:?}");
}
