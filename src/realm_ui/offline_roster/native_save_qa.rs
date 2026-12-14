//! Synthetic v105 save and wire round trips using installed tables.
//! This module never starts a process, opens a socket or searches for player saves.

use crate::open_game::{self, validate_native_for_qa};
use d2_gs::d2gs_messages::{ClientMessage, FrameLen, ServerMessage, s2c_frame_len};
use d2_gs::d2r::{self, Profile};
use d2_gs::open_game::{self as wire_open_game, ReturnAssembler, UploadAssembler};
use d2_items::d2r_item_codec::{D2rItemData, d2r_from_item, item_from_d2r};
use d2_items::item_codec::{Extended, F_IDENTIFIED, Item, MODE_STORED, Quality, Stat};
use d2_save::d2r::{D2rSave, game_version};
use d2_save::layout::char_stats::CharStat;
use d2_save::layout::d2r_head::{HeaderLadder, LadderV104, QuestRecord, SkillKey, SkillSelection, WaypointRecord};
use d2_save::layout::d2r_item_lists::{DemonSection, Record};
use d2_tables::{SaveTables, TxtSaveTables, table::Table};
use d2r_assets::{gamefiles, pool::md5};
use d2r_client_core::native_profile;

// Keep the test adapter and the public edition-aware validator on the exact roster contract.
const _: fn(&[u8], &str, u8, Option<u8>) -> std::result::Result<(), String> = open_game::validate_upload;
const EDITION: Option<u8> = Some(game_version::WARLOCK);

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
const LEVEL: u8 = 75;
const CASES: [Case; 4] = [
    Case {
        name: "QaAmazon",
        class: 0,
        sunder: false,
    },
    Case {
        name: "QaAmazonCold",
        class: 0,
        sunder: true,
    },
    Case {
        name: "QaWarlock",
        class: 7,
        sunder: false,
    },
    Case {
        name: "QaWarlockCold",
        class: 7,
        sunder: true,
    },
];

#[derive(Clone, Copy)]
struct Case {
    name: &'static str,
    class: u8,
    sunder: bool,
}

impl Case {
    fn created(self) -> u32 {
        946_684_800 + 2 * u32::from(self.class) + u32::from(self.sunder)
    }
    fn class_name(self) -> &'static str {
        if self.class == 7 { "Warlock" } else { "Amazon" }
    }
}

fn require(ok: bool, message: &str) -> Result<()> {
    if !ok {
        return Err(message.to_owned().into());
    }
    Ok(())
}

fn digest(bytes: &[u8]) -> String {
    md5(bytes).iter().map(|b| format!("{b:02x}")).collect()
}

struct Bank {
    tables: TxtSaveTables,
    classes: Table,
    xp: Table,
    build: u32,
}

fn bank(build: u32) -> Result<Bank> {
    let files = gamefiles::init_from_env()?.ok_or("set D2R_GAME_FILES to an authenticated game store")?;
    let profile = native_profile::installed_profile()?;
    profile.validate()?;
    require(
        profile == Profile::new(build, d2r::ALL_CAPABILITIES),
        "installed build or capabilities mismatch",
    )?;
    let hello = profile.hello()?;
    let selected = profile.select(&hello)?;
    let (answer, agreed) = profile.answer(&selected)?;
    require(agreed, "matching native profile refused")?;
    profile.accepted(&answer)?;
    for wrong in [
        Profile::new(if build == 93847 { 95032 } else { 93847 }, profile.capabilities),
        Profile::new(build, profile.capabilities & !d2r::CAP_MONSTER_STATUS),
    ] {
        let (reply, ok) = wrong.answer(&selected)?;
        require(
            profile.select(&wrong.hello()?).is_err() && !ok && profile.accepted(&reply).is_err(),
            "a different build or capability set was accepted",
        )?;
    }
    let read = |name: &str| -> Result<Table> {
        let path = format!("data/global/excel/{name}.txt");
        let raw = files.read(&path)?;
        require(
            files.content_key_bytes(&path) == Some(md5(&raw)),
            &format!("content key mismatch for {name}"),
        )?;
        Ok(Table::parse(name, raw.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&raw)))
    };
    let stats = read("itemstatcost")?;
    let types = read("itemtypes")?;
    let bases = [read("weapons")?, read("armor")?, read("misc")?];
    let tables = TxtSaveTables::from_d2r(&stats, &types, bases.each_ref())?;
    let unique = read("uniqueitems")?;
    let cold = *unique.records().get(401).ok_or("missing unique 401")?;
    require(
        unique.get(cold, "index") == "Cold Rupture"
            && unique.get(cold, "code") == "cm3"
            && unique.int(cold, "lvl req") == i64::from(LEVEL)
            && tables.base(*b"cm3 ").is_some_and(|b| b.charm),
        "Cold Rupture base or level mismatch",
    )?;
    let props = read("properties")?;
    for (slot, id, amount) in [(1, 187, 300), (2, 43, -80)] {
        let prop = unique.get(cold, &format!("prop{slot}"));
        require(!prop.trim().is_empty(), "missing Sunder property code")?;
        // A missing bound parsed as zero can still admit 300 or -80.
        let bound = |prefix: &str| {
            let column = format!("{prefix}{slot}");
            unique
                .get(cold, &column)
                .trim()
                .parse::<i64>()
                .map_err(|_| format!("invalid Cold Rupture {column}"))
        };
        let (min, max) = (bound("min")?, bound("max")?);
        let row = props
            .records()
            .into_iter()
            .find(|r| props.get(r, "code") == prop)
            .ok_or("missing Sunder property")?;
        let stat = *stats.records().get(id).ok_or("missing Sunder stat")?;
        require(
            props.get(row, "stat1") == stats.get(stat, "Stat") && (min..=max).contains(&amount),
            "Sunder property or roll mismatch",
        )?;
    }
    println!(
        "verified local profile build={build} v{} capabilities={:#x}",
        profile.save_version, profile.capabilities
    );
    Ok(Bank {
        tables,
        classes: read("charstats")?,
        xp: read("experience")?,
        build,
    })
}

fn charm(t: &TxtSaveTables) -> Result<Record> {
    let model = Item {
        flags: F_IDENTIFIED,
        format: 101,
        mode: MODE_STORED,
        ground: None,
        body_loc: 0,
        x: 0,
        y: 0,
        page: 1,
        code: *b"cm3 ",
        ear: None,
        gold: None,
        quest_diff: None,
        name: None,
        realm: None,
        socketed: Vec::new(),
        ext: Some(Extended {
            n_socketed: 0,
            seed: 0x1254_85c2,
            ilvl: 85,
            quality: Quality::Unique(401),
            gfx: Some(0),
            auto_affix: None,
            runeword: None,
            defense: None,
            max_dur: None,
            cur_dur: None,
            gold: None,
            quantity: None,
            sockets: None,
            set_mask: None,
            lists: vec![vec![
                Stat {
                    id: 43,
                    param: 0,
                    value: -80,
                },
                Stat {
                    id: 187,
                    param: 0,
                    value: 300,
                },
            ]],
        }),
    };
    let item = d2r_from_item(&model, &D2rItemData::default(), 0, d2r::SAVE_VERSION, t)?;
    require(item_from_d2r(&item, t)?.0 == model, "Sunder model round-trip failed")?;
    Ok(Record {
        item,
        socketed: Vec::new(),
    })
}

fn fixture(c: Case, bank: &Bank) -> Result<Vec<u8>> {
    let mut save = D2rSave::default();
    let head = &mut save.head;
    let h = &mut head.header;
    h.version = d2r::SAVE_VERSION;
    h.class = c.class;
    h.level = LEVEL;
    h.stats = 16;
    h.skills = 30;
    h.create_time = c.created();
    h.last_time = h.create_time;
    h.skill_keys = vec![
        SkillKey {
            skill: u16::MAX,
            key: 0
        };
        16
    ];
    h.selected_skills = vec![
        SkillSelection {
            skill: u16::MAX,
            item_index: 0
        };
        4
    ];
    h.component = vec![0xff; 16];
    h.comp_color = vec![0xff; 16];
    h.town = vec![0x80, 0, 0];
    h.preview_name = vec![0; 96];
    h.preview_name[..c.name.len()].copy_from_slice(c.name.as_bytes());
    h.preview_items.resize(4, Default::default());
    // An edition-three game requires edition three even for classes zero through six.
    h.ladder = HeaderLadder::LadderV104(LadderV104 {
        game_version: game_version::WARLOCK,
        save_times: vec![0; 6],
        experiences: vec![0; 6],
        ..Default::default()
    });
    head.quests.version = 6;
    head.quests.size = 298;
    head.quests.records = vec![QuestRecord { words: vec![0; 48] }; 3];
    head.waypoints.unk_02 = 1;
    head.waypoints.size = 80;
    head.waypoints.records = vec![
        WaypointRecord {
            history: vec![0x102, 1, 0, 0, 0, 0, 0, 0],
            ..Default::default()
        };
        3
    ];
    head.intro.size = 52;
    head.intro.quest_intro = vec![vec![0; 8]; 3];
    head.intro.npc_intro = vec![vec![0; 8]; 3];

    let row = *bank
        .classes
        .records()
        .get(usize::from(c.class))
        .ok_or("missing class")?;
    require(
        bank.classes.get(row, "class") == c.class_name(),
        "class ordinal mismatch",
    )?;
    let read = |field: &str| bank.classes.get(row, field).parse::<u64>();
    let gains = u64::from(LEVEL - 1);
    let xp_row = bank
        .xp
        .records()
        .into_iter()
        .find(|r| bank.xp.get(r, "Level") == gains.to_string())
        .ok_or("missing XP row")?;
    let xp = bank.xp.get(xp_row, c.class_name()).parse::<u64>()?;
    let life = (read("vit")? + read("hpadd")?) * 256 + gains * read("LifePerLevel")? * 64;
    let mana = read("int")? * 256 + gains * read("ManaPerLevel")? * 64;
    let stamina = read("stamina")? * 256 + gains * read("StaminaPerLevel")? * 64;
    // Unspent points and partially depleted mana give the server a real state to persist.
    let values = [
        read("str")?,
        read("int")?,
        read("dex")?,
        read("vit")?,
        gains * read("StatPerLevel")?,
        gains * read("SkillsPerLevel")?,
        life,
        life,
        mana / 2,
        mana,
        stamina,
        stamina,
        u64::from(LEVEL),
        xp,
        123,
        0,
    ];
    for (id, value) in values.into_iter().enumerate() {
        save.stats.stats.push(CharStat {
            id: id as u16,
            param: Some(0),
            value: Some(value),
        });
    }
    save.stats.stats.push(CharStat {
        id: 511,
        ..Default::default()
    });
    save.skills.ranks = vec![0; 30];
    save.items.tail.get_or_insert_default().demon = Some(DemonSection {
        section_version: 1,
        ..Default::default()
    });
    if c.sunder {
        save.items.player.items.push(charm(&bank.tables)?);
        save.items.player.count = 1;
    }
    Ok(save.encode_native(&bank.tables)?)
}

fn validate(c: Case, bank: &Bank, bytes: &[u8]) -> Result<()> {
    validate_native_for_qa(bytes, c.name, c.class, EDITION)?;
    let save = D2rSave::parse_native(bytes, &bank.tables)?;
    require(
        save.encode_native(&bank.tables)? == bytes,
        "lossy native codec round-trip",
    )?;
    let h = &save.head.header;
    require(
        save.records().len() == usize::from(c.sunder)
            && save.game_version() == game_version::WARLOCK
            && h.create_time == c.created()
            && h.status & 0x4d == 0
            && h.level == LEVEL
            && save
                .stats
                .stats
                .iter()
                .any(|r| r.id == 12 && r.value == Some(u64::from(LEVEL)))
            && save
                .items
                .tail
                .as_ref()
                .and_then(|tail| tail.demon.as_ref())
                .is_some_and(|d| d.present == 0),
        "edition, character, level, mode or demon state changed",
    )?;
    let items = &save.items.player.items;
    require(
        items.len() == usize::from(c.sunder),
        "unexpected inventory or missing Sunder",
    )?;
    if c.sunder {
        let (item, _) = item_from_d2r(&items[0].item, &bank.tables)?;
        let ext = item.ext.ok_or("incomplete charm")?;
        require(
            item.code == *b"cm3 "
                && item.flags & F_IDENTIFIED != 0
                && item.mode == MODE_STORED
                && (item.page, item.x, item.y) == (1, 0, 0)
                && ext.quality == Quality::Unique(401)
                && ext.seed == 0x1254_85c2
                && ext.lists.len() == 1,
            "wrong Cold Rupture identity or location",
        )?;
        let mut signed: Vec<_> = ext.lists[0].iter().map(|s| (s.id, s.param, s.value)).collect();
        signed.sort_unstable();
        require(
            signed == [(43, 0, -80), (187, 0, 300)],
            "wrong signed Cold Rupture modifiers",
        )?;
    }
    Ok(())
}

fn upload(c: Case, bytes: &[u8]) -> Result<Vec<u8>> {
    // All four names are ASCII. Both profile encoders produce the same 37 bytes for them.
    let mut out = d2_gs::d2gs::GameLogon {
        game_hash: 0,
        game_token: wire_open_game::OPEN_GAME_ID,
        character_class: c.class,
        locale: 0,
        character_name: c.name,
    }
    .encode()?
    .to_vec();
    let mut assembled = UploadAssembler::new_d2r();
    for part in wire_open_game::upload_parts_d2r(bytes)? {
        let wire = ClientMessage::SaveUpload(part).encode();
        let ClientMessage::SaveUpload(decoded) = ClientMessage::decode(&wire)? else {
            return Err("wrong upload opcode".into());
        };
        assembled.push(&decoded)?;
        out.extend_from_slice(&wire);
    }
    require(
        assembled.save() == Some(bytes),
        "native upload did not reassemble exactly",
    )?;
    out.push(0x6b);
    Ok(out)
}

fn returned(raw: &[u8]) -> Result<Vec<Vec<u8>>> {
    require(
        raw.starts_with(&[0xaf, 0]) || raw.starts_with(&[0xaf, 1]),
        "missing native game greeting",
    )?;
    let inflated = d2_gs::d2gs_compression::inflate_server_stream(raw)?;
    let mut rest = if let Some(stream) = &inflated {
        require(
            stream.rest == 0 && stream.dropped == 0,
            "partial or dropped compressed frame",
        )?;
        stream.bytes.as_slice()
    } else {
        raw
    };
    let mut assembler = ReturnAssembler::new_d2r();
    let mut images = Vec::new();
    let mut exited = false;
    while !rest.is_empty() {
        let size = match rest[0] {
            d2r::TERROR_ZONE | d2r::WARLOCK_STATE | d2r::WARLOCK_SKILL_SUCCESS | d2r::MONSTER_STATUS => {
                d2r::frame_len(rest)?.ok_or("truncated native event")?
            }
            _ => match s2c_frame_len(rest) {
                FrameLen::Complete(n) => n,
                _ => return Err(format!("unframed server opcode {:02x}", rest[0]).into()),
            },
        };
        require(
            size > 0 && size <= rest.len() && !exited,
            "bad server frame or data after exit",
        )?;
        let (frame, tail) = rest.split_at(size);
        rest = tail;
        match frame[0] {
            open_game::SAVE_PART => {
                let ServerMessage::SavePart(part) = ServerMessage::decode(frame)? else {
                    return Err("bad return opcode".into());
                };
                require(
                    !assembler.in_progress() || part.first_part == 0,
                    "interrupted checkpoint",
                )?;
                if let Some(bytes) = assembler.push(&part)? {
                    images.push(bytes);
                }
            }
            open_game::GAME_EXIT => exited = true,
            0xb4 => return Err("server refused character".into()),
            _ => {}
        }
    }
    require(
        exited && !assembler.in_progress() && !images.is_empty(),
        "missing complete leave save or exit",
    )?;
    Ok(images)
}

fn selfcheck(c: Case, bank: &Bank) -> Result<Vec<u8>> {
    let bytes = fixture(c, bank)?;
    validate(c, bank, &bytes)?;
    require(
        validate_native_for_qa(&bytes, c.name, c.class, None).is_err()
            && validate_native_for_qa(&bytes, c.name, c.class, Some(game_version::EXPANSION)).is_err(),
        "native image accepted with a missing or substituted roster edition",
    )?;
    if c.class == 0 {
        // The same Amazon can be structurally valid in editions two and three.
        // Both preview as expansion. A selected edition-three slot must reject the other file.
        let mut other = D2rSave::parse_native(&bytes, &bank.tables)?;
        let HeaderLadder::LadderV104(ladder) = &mut other.head.header.ladder else {
            return Err("missing native edition".into());
        };
        ladder.game_version = game_version::EXPANSION;
        other.items.tail.as_mut().ok_or("missing expansion tail")?.demon = None;
        let replacement = other.encode_native(&bank.tables)?;
        validate_native_for_qa(&replacement, c.name, c.class, Some(game_version::EXPANSION))?;
        require(
            validate_native_for_qa(&replacement, c.name, c.class, EDITION).is_err(),
            "edition-two replacement accepted for a selected edition-three Amazon",
        )?;
    }
    upload(c, &bytes)?;
    let mut raw = vec![0xaf, 0];
    for part in wire_open_game::return_parts(&bytes) {
        raw.extend(ServerMessage::SavePart(part).encode());
    }
    require(
        returned(&raw[..raw.len() - 1]).is_err(),
        "truncated final frame accepted",
    )?;
    let mut repeated = raw.clone();
    repeated.extend_from_slice(&raw[2..]);
    repeated.push(open_game::GAME_EXIT);
    require(
        returned(&repeated)? == [bytes.clone(), bytes.clone()],
        "duplicate checkpoint not preserved",
    )?;
    raw.push(open_game::GAME_EXIT);
    require(returned(&raw)? == [bytes.clone()], "synthetic return mismatch")?;
    let mut compressed = vec![0xaf, 1];
    let book = d2_gs::d2gs_compression::Codebook::default();
    for chunk in raw[2..].chunks(173) {
        compressed.extend(book.deflate_frame(chunk)?);
    }
    require(returned(&compressed)? == [bytes.clone()], "compressed return mismatch")?;
    compressed.pop();
    require(returned(&compressed).is_err(), "partial compressed return accepted")?;
    let mut cut = bytes[..bytes.len() - 1].to_vec();
    let size = cut.len() as u32;
    cut[8..12].copy_from_slice(&size.to_le_bytes());
    let sum = d2_save::save_header::checksum(&cut);
    cut[12..16].copy_from_slice(&sum.to_le_bytes());
    require(
        validate_native_for_qa(&cut, c.name, c.class, EDITION).is_err(),
        "resealed missing demon byte accepted",
    )?;
    require(
        validate_native_for_qa(&bytes, "Different", c.class, EDITION).is_err(),
        "wrong roster alias accepted",
    )?;
    println!(
        "selfcheck {} level={LEVEL} sunder={} bytes={} md5={}",
        c.name,
        c.sunder,
        bytes.len(),
        digest(&bytes)
    );
    Ok(bytes)
}

fn matrix(bank: &Bank) -> Result<Vec<(Case, Vec<u8>)>> {
    let mut cases = Vec::new();
    let mut errors = Vec::new();
    for c in CASES {
        match selfcheck(c, bank) {
            Ok(bytes) => cases.push((c, bytes)),
            Err(e) => errors.push(format!("{}: {e}", c.name)),
        }
    }
    if !errors.is_empty() {
        return Err(errors.join("\n").into());
    }
    Ok(cases)
}

#[test]
#[ignore = "requires installed build 93847 via D2R_GAME_FILES"]
fn matrix_93847() -> Result<()> {
    matrix(&bank(93847)?)?;
    Ok(())
}

#[test]
#[ignore = "requires installed build 95032 via D2R_GAME_FILES"]
fn matrix_95032() -> Result<()> {
    matrix(&bank(95032)?)?;
    Ok(())
}

fn valid_run(label: &str) -> bool {
    label.len() == 32 && label.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

#[test]
fn anonymous_run_and_slot_names() {
    assert!(valid_run("0123456789abcdef0123456789abcdef"));
    for label in [
        "",
        "..",
        "a/b",
        "0123456789abcdef0123456789abcde.",
        "0123456789abcdef0123456789abcdef0",
    ] {
        assert!(!valid_run(label));
    }
    for (i, c) in CASES.iter().enumerate() {
        assert!(c.name.len() <= 15 && c.name.bytes().all(|b| b.is_ascii_alphabetic()));
        assert!(
            CASES[..i]
                .iter()
                .all(|other| !c.name.eq_ignore_ascii_case(other.name) && c.created() != other.created())
        );
    }
}

#[cfg(d2r_private_overlay)]
include!(concat!(env!("CARGO_MANIFEST_DIR"), "/.workspace/private/src/realm_ui/offline_roster/_hook_native_save_qa.rs"));

mod warlock_starter;
