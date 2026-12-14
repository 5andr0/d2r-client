//! Disposable, initialized level-one native character. No creation UI or game connection.
use super::{Bank, Case, EDITION, Result, bank, digest, fixture, require, upload, validate_native_for_qa};
use d2_gs::d2r;
use d2_items::d2r_item_codec::{D2rItemData, d2r_from_item, item_from_d2r};
use d2_items::item_codec::{
    Extended, F_COMPACT, F_IDENTIFIED, F_JUSTSAVED, F_NEW, F_STARTER, Item, MODE_BELT, MODE_EQUIP, MODE_STORED,
    NormalData, Quality, Stat,
};
use d2_save::d2r::{D2rSave, game_version};
use d2_save::layout::{char_stats::CharStat, d2r_head::SkillSelection, d2r_item_lists::Record};
use d2_tables::{SaveTables, table::Table};
use d2r_assets::{gamefiles, pool::md5};

const HERO: Case = Case {
    name: "QaFirst",
    class: 7,
    sunder: false,
};
const BUILD: u32 = 93847;

fn excel(name: &str) -> Result<Table> {
    let files = gamefiles::active().ok_or("missing authenticated game files")?;
    let path = format!("data/global/excel/{name}.txt");
    let bytes = files.read(&path)?;
    require(
        files.content_key_bytes(&path) == Some(md5(&bytes)),
        &format!("{name} content key mismatch"),
    )?;
    Ok(Table::parse(
        name,
        bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&bytes),
    ))
}

fn row<'a>(table: &'a Table, column: &str, value: &str) -> Result<&'a [String]> {
    table
        .records()
        .into_iter()
        .find(|r| table.get(r, column) == value)
        .map(Vec::as_slice)
        .ok_or_else(|| format!("missing {column}={value}").into())
}

struct Starter {
    stats: [u64; 16],
    skill: u16,
    kit: Vec<Item>,
}

fn starter(bank: &Bank) -> Result<Starter> {
    let classes = &bank.classes;
    let war = *classes
        .records()
        .get(usize::from(HERO.class))
        .ok_or("missing class seven")?;
    let field = |key: &str| classes.get(war, key);
    let value = |key: &str| field(key).parse::<u64>();
    require(
        field("class") == "Warlock" && bank.build == BUILD,
        "wrong class or build",
    )?;
    let life = (value("vit")? + value("hpadd")?) << 8;
    let mana = value("int")? << 8;
    let stamina = value("stamina")? << 8;
    let xp = bank.xp.get(row(&bank.xp, "Level", "0")?, "Warlock").parse::<u64>()?;
    let stats = [
        value("str")?,
        value("int")?,
        value("dex")?,
        value("vit")?,
        0,
        0,
        life,
        life,
        mana,
        mana,
        stamina,
        stamina,
        1,
        xp,
        0,
        0,
    ];
    require(
        stats
            == [
                15,
                20,
                20,
                25,
                0,
                0,
                55 << 8,
                55 << 8,
                20 << 8,
                20 << 8,
                86 << 8,
                86 << 8,
                1,
                0,
                0,
                0,
            ],
        "unexpected level-one Warlock attributes",
    )?;

    // Fail on a different starter layout instead of approximating an unknown loadout.
    for (i, (code, location, count)) in [
        ("dgr", "rarm", "1"),
        ("hp1", "", "4"),
        ("tsc", "", "1"),
        ("isc", "", "1"),
    ]
    .into_iter()
    .enumerate()
    {
        let key = format!("item{}", i + 1);
        require(
            (
                field(&key),
                field(&format!("{key}loc")),
                field(&format!("{key}count")),
                field(&format!("{key}quality")),
            ) == (code, location, count, "2"),
            "starter entry mismatch",
        )?;
    }
    require(
        (5..=10).all(|i| matches!(field(&format!("item{i}")), "" | "0")),
        "unexpected additional starter",
    )?;

    let skills = excel("skills")?;
    let first = row(&skills, "skill", field("StartSkill"))?;
    let skill = skills.get(first, "*Id").parse::<u16>()?;
    require(
        field("StartSkill") == "Miasma Bolt"
            && skill == 395
            && skills.get(first, "charclass") == "war"
            && skills.get(first, "reqlevel") == "1"
            && skills.get(row(&skills, "skill", "Attack")?, "*Id") == "0",
        "unexpected starter skill",
    )?;
    let costs = excel("itemstatcost")?;
    let grant = costs
        .get(row(&costs, "Stat", "item_singleskill")?, "*ID")
        .parse::<u16>()?;
    require(
        grant == 107
            && bank
                .tables
                .stat(grant)
                .is_some_and(|s| s.save_param_bits == 9 && s.save_bits == 3 && s.save_add == 0),
        "starter skill does not fit the item schema",
    )?;
    let bodies = excel("bodylocs")?;
    let arm = bodies
        .records()
        .iter()
        .position(|r| bodies.get(r, "Code") == field("item1loc"))
        .ok_or("no right hand")?;
    let weapons = excel("weapons")?;
    let base = row(&weapons, "code", field("item1"))?;
    let durability = weapons.get(base, "durability").parse::<i64>()?;
    let types = excel("itemtypes")?;
    let kind = row(&types, "Code", weapons.get(base, "type"))?;
    require(
        arm == 4
            && types.get(kind, "BodyLoc1") == field("item1loc")
            && durability == 16
            && bank.tables.base(*b"dgr ").is_some_and(|b| b.weapon && !b.stackable),
        "invalid equipped starter",
    )?;
    let misc = excel("misc")?;
    for code in ["hp1", "tsc", "isc"] {
        let r = row(&misc, "code", code)?;
        let ty = row(&types, "Code", misc.get(r, "type"))?;
        require(
            misc.int(r, "compactsave") == 1
                && misc.int(r, "invwidth") == 1
                && misc.int(r, "invheight") == 1
                && (code != "hp1" || (types.int(ty, "Beltable") == 1 && misc.int(r, "autobelt") == 1)),
            "unexpected consumable layout",
        )?;
    }
    let belts = excel("belts")?;
    let grids = excel("inventory")?;
    let backpack = row(&grids, "class", "Warlock")?;
    require(
        belts.int(row(&belts, "name", "default")?, "numboxes") == 4
            && grids.int(backpack, "gridX") >= 2
            && grids.int(backpack, "gridY") >= 1,
        "missing inventory space",
    )?;

    // Model the starting skill as a single skill bonus on the first equipped item.
    // The permanent class ranks and the unspent point balances stay at zero.
    let bonus = Extended {
        n_socketed: 0,
        seed: 0x9384_7001,
        ilvl: 1,
        quality: Quality::Normal(NormalData::default()),
        gfx: None,
        auto_affix: None,
        runeword: None,
        defense: None,
        max_dur: Some(durability),
        cur_dur: Some(durability),
        gold: None,
        quantity: None,
        sockets: None,
        set_mask: None,
        lists: vec![vec![Stat {
            id: u32::from(grant),
            param: u32::from(skill),
            value: 1,
        }]],
    };
    let item = |code, mode, body_loc, x, page, ext: Option<Extended>| Item {
        flags: F_IDENTIFIED | F_STARTER | F_NEW | F_JUSTSAVED | if ext.is_none() { F_COMPACT } else { 0 },
        format: 101,
        mode,
        ground: None,
        body_loc,
        x,
        y: 0,
        page,
        code,
        ear: None,
        gold: None,
        quest_diff: None,
        name: None,
        realm: None,
        socketed: Vec::new(),
        ext,
    };
    let mut kit = vec![item(*b"dgr ", MODE_EQUIP, arm as u32, arm as u32, 0, Some(bonus))];
    for slot in 0..4 {
        kit.push(item(*b"hp1 ", MODE_BELT, 0, slot, 0, None));
    }
    kit.push(item(*b"tsc ", MODE_STORED, 0, 0, 1, None));
    kit.push(item(*b"isc ", MODE_STORED, 0, 1, 1, None));
    Ok(Starter { stats, skill, kit })
}

fn generate(bank: &Bank, start: &Starter) -> Result<Vec<u8>> {
    // Reuse the complete QA section layout. Replace every level-dependent field.
    let mut save = D2rSave::parse_native(&fixture(HERO, bank)?, &bank.tables)?;
    let h = &mut save.head.header;
    h.level = 1;
    // A native upload must already be initialized. A fresh-header request (bit 0) is refused.
    h.status = 0;
    h.selected_skills = [0, start.skill, 0, 0]
        .map(|skill| SkillSelection { skill, item_index: 0 })
        .to_vec();
    save.stats.stats = start
        .stats
        .iter()
        .enumerate()
        .map(|(id, &value)| CharStat {
            id: id as u16,
            param: Some(0),
            value: Some(value),
        })
        .collect();
    save.stats.stats.push(CharStat {
        id: 511,
        ..Default::default()
    });
    save.skills.ranks.fill(0);
    save.items.player.items.clear();
    for model in &start.kit {
        let item = d2r_from_item(model, &D2rItemData::default(), 0, d2r::SAVE_VERSION, &bank.tables)?;
        save.items.player.items.push(Record {
            item,
            socketed: Vec::new(),
        });
    }
    save.items.player.count = u16::try_from(save.items.player.items.len())?;
    Ok(save.encode_native(&bank.tables)?)
}

fn check(bytes: &[u8], bank: &Bank, start: &Starter) -> Result<()> {
    validate_native_for_qa(bytes, HERO.name, HERO.class, EDITION)?;
    let save = D2rSave::parse_native(bytes, &bank.tables)?;
    let head = &save.head;
    let h = &head.header;
    require(
        save.version() == 105
            && save.game_version() == game_version::WARLOCK
            && save.class() == 7
            && h.status == 0
            && h.level == 1
            && h.progression == 0
            && h.town == [0x80, 0, 0]
            && h.create_time == HERO.created()
            && save.name() == HERO.name
            && h.weapon_switch == 0,
        "expected initialized normal Act I Warlock",
    )?;
    require(
        head.quests.records.iter().all(|r| r.words == [0; 48])
            && head
                .waypoints
                .records
                .iter()
                .all(|r| r.history == [0x102, 1, 0, 0, 0, 0, 0, 0])
            && head
                .intro
                .quest_intro
                .iter()
                .chain(&head.intro.npc_intro)
                .all(|r| r == &[0; 8])
            && !save.has_mercenary()
            && save.items.corpses.count == 0
            && save.items.tail.as_ref().is_some_and(|tail| {
                tail.golem.present == 0
                    && tail
                        .demon
                        .as_ref()
                        .is_some_and(|d| d.section_version == 1 && d.present == 0)
            })
            && save.items.trailing.is_empty(),
        "unexpected starting progress or companion",
    )?;
    let stats = &save.stats.stats;
    require(
        stats.len() == 17
            && stats[16].id == 511
            && stats[..16]
                .iter()
                .enumerate()
                .all(|(i, w)| w.id as usize == i && w.param == Some(0) && w.value == Some(start.stats[i])),
        "unexpected starter stats",
    )?;
    require(
        save.skills.ranks == [0; 30]
            && h.skill_keys.iter().all(|k| k.skill == u16::MAX && k.key == 0)
            && h.selected_skills.iter().map(|s| (s.skill, s.item_index)).eq([
                (0, 0),
                (start.skill, 0),
                (0, 0),
                (0, 0),
            ]),
        "unexpected ranks or hand bindings",
    )?;
    require(
        save.records().len() == 7 && save.items.player.count == 7 && save.items.player.items.len() == start.kit.len(),
        "unexpected item count",
    )?;
    for (record, expected) in save.items.player.items.iter().zip(&start.kit) {
        let (actual, extra) = item_from_d2r(&record.item, &bank.tables)?;
        require(
            &actual == expected
                && record.socketed.is_empty()
                && extra == D2rItemData::default()
                && d2r_from_item(&actual, &extra, record.item.pad_bits, save.version(), &bank.tables)? == record.item,
            "lossy starter item or placement",
        )?;
    }
    require(save.encode_native(&bank.tables)? == bytes, "lossy starter save")?;
    Ok(())
}

fn checked_starter() -> Result<Vec<u8>> {
    let bank = bank(BUILD)?;
    let start = starter(&bank)?;
    let bytes = generate(&bank, &start)?;
    check(&bytes, &bank, &start)?;
    upload(HERO, &bytes)?;
    require(
        validate_native_for_qa(&bytes, HERO.name, 7, Some(game_version::EXPANSION)).is_err(),
        "starter accepted under a different edition",
    )?;
    let mut bad = D2rSave::parse_native(&bytes, &bank.tables)?;
    bad.head.header.status |= 1;
    let uninitialized = bad.encode_native(&bank.tables)?;
    require(
        check(&uninitialized, &bank, &start).is_err(),
        "fresh-header flag accepted",
    )?;
    bad.head.header.status = 0;
    bad.stats.stats[12].value = Some(0);
    require(
        check(&bad.encode_native(&bank.tables)?, &bank, &start).is_err(),
        "zero level stat accepted",
    )?;
    println!(
        "synthetic {} build={BUILD} level=1 bytes={} md5={}",
        HERO.name,
        bytes.len(),
        digest(&bytes)
    );
    Ok(bytes)
}

#[test]
#[ignore = "requires installed 93847 data through D2R_GAME_FILES"]
fn level_one_93847_round_trip() -> Result<()> {
    checked_starter()?;
    Ok(())
}

#[cfg(d2r_private_overlay)]
include!(concat!(env!("CARGO_MANIFEST_DIR"), "/.workspace/private/src/realm_ui/offline_roster/native_save_qa/_hook_warlock_starter.rs"));
