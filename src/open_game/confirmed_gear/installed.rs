//! Installed CPU gate. Use the same authenticated input for the classic projection
//! and the original graphics tables. The save writer below never sees those tables.

use super::{ClassicTables, SLOTS, SinkReport, confirm};
use d2_items::item_codec::{F_IDENTIFIED, F_JUSTSAVED, MODE_EQUIP, Q_NORMAL};
use d2_save::char_stats::Writer;
use d2_save::save_header::{HEADER_LEN, MAGIC, VERSION, checksum};
use d2_save::save_sections::{CharStat, SKILL_COUNT, initialize_empty_v96_save};
use d2_save::{SaveFormat, character};
use d2_tables::SaveTables;
use d2r_assets::gamefiles;
use d2r_assets::item_catalog::{ARMOR, ITEMS_JSON, ITEMSTATCOST, ITEMTYPES, MISC, WEAPONS};
use d2r_assets::pool::md5;
use d2r_render::frontend_hero::gfx::Items;

fn installed(expected_build: &[u8; 5]) -> (ClassicTables, Items) {
    let files = gamefiles::require();
    let read = |path: &str| {
        let key = files
            .content_key_bytes(path)
            .unwrap_or_else(|| panic!("no catalog key for {path}"));
        let data = files.read(path).unwrap_or_else(|e| panic!("{path}: {e}"));
        assert_eq!(md5(&data), key, "stale installed data for {path}");
        data
    };
    let marker = read("data/global/dataversionbuild.txt");
    let digits = marker.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&marker).trim_ascii();
    assert_eq!(digits, expected_build);
    let build = std::str::from_utf8(digits).unwrap().parse::<u32>().unwrap();
    let raw = [ITEMSTATCOST, ITEMTYPES, WEAPONS, ARMOR, MISC].map(read);
    let excel = raw.each_ref().map(Vec::as_slice);
    assert!(ClassicTables::project(0, excel).is_none());
    let tables = ClassicTables::project(build, excel).unwrap_or_else(|| panic!("{build} classic save projection"));
    let [isc, types, weapons, armor, misc] = excel;
    let original = d2_tables::table::Table::parse("itemstatcost", isc);
    let fire = original.records()[39];
    assert_eq!(original.get(fire, "Stat"), "fireresist");
    assert_eq!(
        (original.int(fire, "Save Bits"), original.int(fire, "Save Add")),
        (9, 200)
    );
    let fitted = tables.columns.stat(39).unwrap();
    assert_eq!((fitted.save_bits, fitted.save_add), (8, 50));
    assert!(tables.columns.stat(359).is_none());
    assert!(tables.columns.base(*b"wa1 ").is_none());

    let chars = read("data/global/excel/charstats.txt");
    let text = String::from_utf8_lossy;
    let items = Items::from_texts(
        &text(types),
        [&text(weapons), &text(armor), &text(misc)],
        &text(&chars),
        &read(ITEMS_JSON),
    )
    .unwrap();
    (tables, items)
}

fn seal(b: &mut [u8]) {
    let len = b.len() as u32;
    b[8..12].copy_from_slice(&len.to_le_bytes());
    let sum = checksum(b);
    b[12..16].copy_from_slice(&sum.to_le_bytes());
}

// Independent, fixed-width v96 normal record. A native resistance width
// consumes a bit of the sentinel and cannot reach the following JM record.
fn equipped(code: &str, body: u32) -> Vec<u8> {
    let mut w = Writer::default();
    w.bytes(b"JM");
    w.bits(u64::from(F_IDENTIFIED | F_JUSTSAVED), 32);
    w.bits(101, 10);
    w.bits(u64::from(MODE_EQUIP), 3);
    w.bits(u64::from(body), 4);
    w.bits(0, 4 + 4 + 3); // coordinates and page
    assert_eq!(code.len(), 3);
    let mut padded = *b"    ";
    padded[..3].copy_from_slice(code.as_bytes());
    w.bits(u64::from(u32::from_le_bytes(padded)), 32);
    w.bits(0, 3); // no socket children
    w.bits(u64::from(100 + body), 32);
    w.bits(90, 7);
    w.bits(u64::from(Q_NORMAL), 4);
    w.bits(0, 3); // no alternate graphic, automod or realm data
    let (defense, durability) = match code {
        "uap" => (Some(110), 12),
        "utp" => (Some(450), 60),
        "dra" => (Some(80), 20),
        "uit" => (Some(140), 86),
        "pa9" => (Some(150), 50),
        "nea" => (Some(60), 20),
        "ne2" => (Some(6), 20),
        "oba" => (None, 50),
        "9bw" => (None, 15),
        "7cr" => (None, 0),
        "fla" => (None, 30),
        _ => panic!("missing fixture for {code}"),
    };
    if let Some(ac) = defense {
        w.bits(ac + 10, 11);
    }
    w.bits(durability, 8);
    if durability != 0 {
        w.bits(durability, 9);
    }
    w.bits(39, 9);
    w.bits(25 + 50, 8);
    w.bits(511, 9);
    w.finish()
}

fn images(class: u8, codes: [&str; 4], gfx: [u8; 11]) -> (Vec<u8>, Vec<u8>) {
    let mut h = [0; HEADER_LEN];
    h[..4].copy_from_slice(&MAGIC);
    h[4..8].copy_from_slice(&VERSION.to_le_bytes());
    h[20..25].copy_from_slice(b"Trial");
    h[36] = 0x21;
    h[40] = class;
    h[43] = 1;
    h[44] = 37;
    h[136..168].fill(0xff);
    seal(&mut h);
    let mut upload = initialize_empty_v96_save(
        &h,
        &[CharStat {
            id: 12,
            param: 0,
            value: 99,
        }],
        &[0; SKILL_COUNT],
        |id| (id == 12).then_some((7, 0)),
    )
    .unwrap();
    upload[43] = 99;
    seal(&mut upload);
    let mut b = upload.clone();
    b[136..147].copy_from_slice(&gfx);
    if codes[0] == "uap" {
        b[152] = 0x4d;
    }
    let tail = b.split_off(b.len() - 13);
    assert_eq!(tail.as_slice(), b"JM\0\0JM\0\0jfkf\0");
    b.extend_from_slice(b"JM\x04\0");
    for i in [3, 0, 2, 1] {
        b.extend(equipped(codes[i], SLOTS[i].0));
    }
    b.extend_from_slice(&tail[4..]);
    seal(&mut b);
    (upload, b)
}

#[test]
#[ignore = "requires authenticated installed build 93847 through D2R_GAME_FILES"]
fn installed_v96_returns_keep_exact_worn_codes_93847() {
    check_v96_returns(b"93847");
}

#[test]
#[ignore = "requires authenticated installed build 95032 through D2R_GAME_FILES"]
fn installed_v96_returns_keep_exact_worn_codes_95032() {
    check_v96_returns(b"95032");
}

fn check_v96_returns(expected_build: &[u8; 5]) {
    let (tables, items) = installed(expected_build);
    let report = SinkReport {
        ended: true,
        written: 2,
        after_leave: 1,
        ..Default::default()
    };
    let trophy = [0x39, 2, 2, 3, 1, 0x0b, 0xff, 0xff, 3, 3, 0x60];
    // Class, worn codes in body order, original component bytes, body index
    // of the aliased item, original component slot and decoded graphics code.
    for (class, codes, gfx, index, slot, alias) in [
        (
            1,
            ["uap", "utp", "oba", "uit"],
            [0x39, 2, 2, 3, 1, 0x35, 0xff, 0x51, 3, 3, 0xff],
            2,
            5,
            "ob4",
        ),
        (
            3,
            ["uap", "utp", "7cr", "pa9"],
            [0x39, 2, 2, 3, 1, 0x14, 0xff, 0x5d, 3, 3, 0xff],
            3,
            7,
            "pa3",
        ),
        (
            5,
            ["dra", "utp", "fla", "uit"],
            [0x56, 2, 2, 3, 1, 0x0f, 0xff, 0x51, 3, 3, 0xff],
            0,
            0,
            "dr1",
        ),
        (2, ["uap", "utp", "9bw", "nea"], trophy, 3, 10, "ne2"),
    ] {
        let (upload, b) = images(class, codes, gfx);
        let parsed = character::read(&b, &tables.columns).unwrap();
        assert!(parsed.d2r.is_none() && parsed.trailing.is_empty());
        assert_eq!((parsed.header.class, parsed.header.level), (class, 99));
        assert_eq!(parsed.header.comp_color[0], if codes[0] == "uap" { 0x4d } else { 0xff });
        assert_eq!(&parsed.header.component[..11], &gfx);
        assert_eq!(parsed.items.player.len(), 4);
        for record in &parsed.items.player {
            let stat = &record.item.ext.as_ref().unwrap().lists[0][0];
            assert_eq!((stat.id, stat.value), (39, 25));
        }
        assert_eq!(
            character::write(&parsed, SaveFormat::Classic, &tables.columns).unwrap(),
            b
        );
        let worn = confirm(&upload, &b, &report, &b, &tables).expect("confirmed local equipment");
        let expected = codes
            .into_iter()
            .zip(SLOTS)
            .map(|(code, (_, loc))| (code.to_owned(), loc.to_owned()))
            .collect::<Vec<_>>();
        assert_eq!(worn, expected);
        let code = codes[index];
        let row = items.row(code).unwrap();
        assert_eq!(row.component, Some(slot as u8));
        assert_eq!(row.gfx.as_str(), alias);
        assert_eq!(items.component_index(code).unwrap(), gfx[slot]);
        assert_eq!(items.component_code(gfx[slot]).unwrap(), Some(alias));
        assert_ne!(items.unit_path(code).unwrap(), items.unit_path(alias).unwrap());
        if slot == 10 {
            // The original save uses the item's component 10. A generic shield
            // placement in slot 7 would lose the evidence from this hand.
            assert_eq!(&gfx[6..8], &[0xff, 0xff]);
            assert_eq!(worn[3], ("nea".to_owned(), "larm".to_owned()));
            let (_, swapped) = images(class, ["uap", "utp", "9bw", "ne2"], gfx);
            assert_eq!(items.component_index("ne2").unwrap(), gfx[10]);
            assert!(confirm(&upload, &b, &report, &swapped, &tables).is_none());
            let replacement = confirm(&upload, &swapped, &report, &swapped, &tables).unwrap();
            assert_eq!(replacement[3], ("ne2".to_owned(), "larm".to_owned()));
            assert_eq!(replacement[..3], worn[..3]);
        } else {
            assert_eq!(items.worn_components(&worn).unwrap(), gfx);
        }
    }
}
