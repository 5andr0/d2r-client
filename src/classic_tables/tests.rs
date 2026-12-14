//! AUTHORED tables in the installed column layout with the installed (D2R) cells of the rows the
//! 1.14d rules name (d2-compat `LATER_BUILD`, the pinned d2-proto revision), plus installed controls for both views.

use std::collections::HashMap;

use d2r_assets::item_catalog::{ARMOR, CatalogFiles, ItemCatalog, ItemCode, MISC, WEAPONS};
use d2r_ui::merchant_prices::{ITEMTYPES, NPC};

use super::*;

struct Mem<'a>(HashMap<&'static str, &'a str>);

impl CatalogFiles for Mem<'_> {
    fn read(&self, rel: &str) -> Result<Vec<u8>, String> {
        self.0.get(rel).map(|s| s.as_bytes().to_vec()).ok_or_else(|| format!("{rel}: not found"))
    }
    fn contains(&self, rel: &str) -> bool {
        self.0.contains_key(rel)
    }
}

/// Installed (D2R) cells: weapons.txt `tkf` 60 / 240 / 120, `jav` 45 / 90 / 90 (CRLF); misc.txt `aqv` and `cqv`
/// 150 / 500 / 250, `bks` useable 1 (LF); npc.txt `jamella` without quest A, `malah` quest A 35 / sell 512.
const WEAPONS_TXT: &str = "name\ttype\tcode\tnamestr\tinvwidth\tinvheight\tinvfile\tstackable\tminstack\tmaxstack\tspawnstack\r\n\
    Throwing Knife\ttkni\ttkf\ttkf\t1\t2\tinvtkf\t1\t60\t240\t120\r\n\
    Javelin\tjave\tjav\tjav\t1\t3\tinvjav\t1\t45\t90\t90\r\n\
    Hand Axe\taxe\thax\thax\t1\t3\tinvhax\t0\t0\t0\t0\r\n";
const MISC_TXT: &str = "name\ttype\tcode\tnamestr\tinvwidth\tinvheight\tinvfile\tstackable\tminstack\tmaxstack\tspawnstack\tuseable\tquest\n\
    Arrows\tbowq\taqv\taqv\t1\t3\tinvqvr\t1\t150\t500\t250\t0\t\n\
    Bolts\txboq\tcqv\tcqv\t1\t3\tinvcqv\t1\t150\t500\t250\t0\t\n\
    Scroll of Inifuss\tquest\tbks\tbks\t2\t2\tinvscb\t0\t0\t0\t0\t1\t4\n\
    Minor Healing Potion\thpot\thp1\thp1\t1\t1\tinvhp1\t0\t0\t0\t0\t1\t\n";
const ARMOR_TXT: &str = "name\ttype\tcode\nCap\thelm\tcap\nBreast Plate\ttors\tbrs\n";
const NPC_TXT: &str = "npc\tbuy mult\tsell mult\trep mult\tquestflag A\tquestbuymult A\tquestsellmult A\tquestrepmult A\tquestflag B\tquestbuymult B\tquestsellmult B\tquestrepmult B\r\n\
    akara\t1024\t512\t1024\t\t\t\t\t\t\t\t\r\n\
    jamella\t1024\t512\t1024\t\t\t\t\t\t\t\t\r\n\
    malah\t1024\t512\t1024\t35\t1024\t512\t1024\t\t\t\t\r\n";

fn text(path: &str, body: &str) -> (String, Option<String>) {
    let (bytes, note) = classic_table(path, body.as_bytes().to_vec());
    (String::from_utf8(bytes).unwrap(), note)
}

#[test]
fn classic_stacks_the_view_gives_the_1_14d_cells() {
    let (weapons, note) = text(WEAPONS, WEAPONS_TXT);
    assert!(weapons.contains("Throwing Knife\ttkni\ttkf\ttkf\t1\t2\tinvtkf\t1\t40\t160\t75\r\n"), "{weapons}");
    assert!(weapons.contains("Javelin\tjave\tjav\tjav\t1\t3\tinvjav\t1\t30\t60\t60\r\n"), "{weapons}");
    assert!(weapons.contains("Hand Axe\taxe\thax\thax\t1\t3\tinvhax\t0\t0\t0\t0\r\n"), "a row the rules do not name");
    assert_eq!(weapons.matches("\r\n").count(), 4, "every line keeps its CRLF");
    assert!(note.as_deref().is_some_and(|n| n.starts_with("weapons 6 cells (installed values kept: row tax #1")), "{note:?}");

    let (misc, note) = text(MISC, MISC_TXT);
    assert!(misc.contains("Arrows\tbowq\taqv\taqv\t1\t3\tinvqvr\t1\t100\t350\t200\t0\t\n"), "{misc}");
    assert!(misc.contains("Bolts\txboq\tcqv\tcqv\t1\t3\tinvcqv\t1\t60\t250\t150\t0\t\n"), "{misc}");
    assert!(misc.contains("Scroll of Inifuss\tquest\tbks\tbks\t2\t2\tinvscb\t0\t0\t0\t0\t0\t4\n"), "useable 0: {misc}");
    assert!(misc.contains("Minor Healing Potion\thpot\thp1\thp1\t1\t1\tinvhp1\t0\t0\t0\t0\t1\t\n"));
    // the meaning cells come first (bks useable), then the balance rows (aqv, cqv: 3 cells each)
    let note = note.unwrap();
    assert!(note.starts_with("misc 7 cells (installed values kept: row hpo #1"), "{note}");

    let (npc, note) = text(NPC, NPC_TXT);
    assert!(npc.contains("akara\t1024\t512\t1024\t\t\t\t\t\t\t\t\r\n"), "{npc}");
    assert!(npc.contains("jamella\t1024\t512\t1024\t41\t1024\t922\t1024\t\t\t\t\r\n"), "{npc}");
    assert!(npc.contains("malah\t1024\t512\t1024\t41\t1024\t922\t1024\t35\t1024\t512\t1024\r\n"), "{npc}");
    assert!(note.as_deref().is_some_and(|n| n.starts_with("npc 10 cells (installed values kept: row halbu #1")), "{note:?}");

    // armor: the only 1.14d cells are `absorbs`, a column the installed table lacks
    let (armor, note) = text(ARMOR, ARMOR_TXT);
    assert_eq!(armor, ARMOR_TXT);
    assert!(note.as_deref().is_some_and(|n| n.starts_with("armor 0 cells (installed values kept: brs column absorbs")), "{note:?}");

    // other tables pass through unchanged, with no note
    let types = b"ItemType\tCode\tEquiv1\r\nSword\tswor\tblde\r\n".to_vec();
    assert_eq!(classic_table(ITEMTYPES, types.clone()), (types, None), "itemtypes Equiv1 stays installed (module note)");
    let bytes = b"not utf-8 \xff".to_vec();
    assert_eq!(classic_table(WEAPONS, bytes.clone()), (bytes, Some("weapons: not UTF-8, installed values kept".to_owned())));
}

#[test]
fn classic_stacks_the_catalog_reads_the_1_14d_stacks_and_useable() {
    let files = Mem(HashMap::from([(WEAPONS, WEAPONS_TXT), (MISC, MISC_TXT), (ARMOR, ARMOR_TXT)]));
    let installed = ItemCatalog::load(&files, "enUS");
    let view = ClassicFiles::new(&files);
    let classic = ItemCatalog::load(&view, "enUS");
    let entry = |c: &ItemCatalog, code: &str| {
        let e = c.resolve(&ItemCode::new(code).unwrap()).unwrap_or_else(|| panic!("{code}"));
        (e.max_stack, e.useable)
    };
    for (code, d2r, classic_max) in [("tkf", 240, 160), ("jav", 90, 60), ("aqv", 500, 350), ("cqv", 500, 250)] {
        assert_eq!(entry(&installed, code).0, Some(d2r), "{code} installed");
        assert_eq!(entry(&classic, code).0, Some(classic_max), "{code} 1.14d");
    }
    assert_eq!((entry(&installed, "bks").1, entry(&classic, "bks").1), (Some(true), Some(false)), "Scroll of Inifuss: no right-click use on 1.14d");
    assert_eq!(entry(&classic, "hp1").1, Some(true));
    let notes = view.notes();
    assert!(notes.iter().any(|n| n.starts_with("weapons 6 cells")) && notes.iter().any(|n| n.starts_with("misc 7 cells")), "{notes:?}");
}

/// On the installed tables (fails without the game archives): the catalog the world loads gives the 1.14d stack
/// maxima, every weapons / misc / npc rule finds its row and column, and armor keeps only its missing `absorbs`
/// column. These values follow the same 1.14d rules as the server (`d2-compat`).
#[test]
fn classic_stacks_installed_tables_give_the_1_14d_stacks() {
    let files = d2r_assets::gamefiles::init_from_env().unwrap().expect("set D2R_GAME_FILES to the installed game");
    let installed = ItemCatalog::load(files, "enUS");
    let view = ClassicFiles::new(files);
    let classic = ItemCatalog::load(&view, "enUS");
    let max = |c: &ItemCatalog, code: &str| c.resolve(&ItemCode::new(code).unwrap()).and_then(|e| e.max_stack);
    let useable = |c: &ItemCatalog, code: &str| c.resolve(&ItemCode::new(code).unwrap()).and_then(|e| e.useable);
    for (code, d2r, classic_max) in [
        ("tkf", 240, 160),
        ("bkf", 240, 160),
        ("jav", 90, 60),
        ("glv", 60, 40),
        ("7gl", 120, 75),
        ("aqv", 500, 350),
        ("cqv", 500, 250),
    ] {
        assert_eq!((max(&installed, code), max(&classic, code)), (Some(d2r), Some(classic_max)), "{code}: installed, 1.14d");
    }
    assert_eq!((useable(&installed, "bks"), useable(&classic, "bks")), (Some(true), Some(false)), "bks useable");
    let notes = view.notes();
    eprintln!("classic notes: {notes:?}");
    assert!(notes.iter().any(|n| n.starts_with("weapons ") && !n.contains("kept")), "every throwing row found: {notes:?}");
    let misc = notes.iter().find(|n| n.starts_with("misc ")).expect("misc note");
    for row in ["bks", "aqv", "cqv"] {
        assert!(!misc.contains(&format!("row {row} ")) && !misc.contains(&format!("{row} column")), "{misc}");
    }
    assert!(notes.iter().any(|n| n.starts_with("armor 0 cells (installed values kept: brs column absorbs")), "{notes:?}");
    let npc = d2r_assets::item_catalog::CatalogFiles::read(files, NPC).unwrap();
    let (_, note) = classic_table(NPC, npc);
    assert!(note.as_deref().is_some_and(|n| n.starts_with("npc ") && !n.contains("row ")), "every vendor row found: {note:?}");
}

#[test]
fn native_catalog_keeps_installed_cells_and_uses_compiled_stat_ids() {
    // An authored comment ID differs from the compiled record. Save and op columns must survive unchanged.
    let compiled = "Stat\t*ID\tSave Bits\tSave Add\tSave Param Bits\tValShift\top stat1\top stat2\top stat3\r\n\
        sample\t0\t7\t-2\t3\t8\tmaxdurability\t\t\r\n";
    let raw = compiled.replace("sample\t0", "sample\t9");
    let files = Mem(HashMap::from([
        (WEAPONS, WEAPONS_TXT), (MISC, MISC_TXT), (ARMOR, ARMOR_TXT), (NPC, NPC_TXT),
        (ITEMTYPES, "ItemType\tCode\tEquiv1\nSword\tswor\tblde\n"),
        (ITEMSTATCOST, raw.as_str()),
    ]));
    let view = TableView::D2r(Ok(compiled));
    let native = ClassicFiles::with_view(&files, view);
    for path in [WEAPONS, MISC, ARMOR, NPC, ITEMTYPES] {
        assert_eq!(native.read(path), files.read(path), "{path}");
        assert!(native.contains(path));
    }
    assert_eq!(native.read(ITEMSTATCOST).unwrap(), compiled.as_bytes());
    assert_eq!(native.read("absent"), files.read("absent"));
    assert!(!native.contains("absent"));
    let catalog = ItemCatalog::load(&native, "enUS");
    let entry = |code: &str| catalog.resolve(&ItemCode::new(code).unwrap()).unwrap();
    assert_eq!((entry("tkf").max_stack, entry("aqv").max_stack, entry("bks").useable), (Some(240), Some(500), Some(true)));
    let [stat] = catalog.stat_defs() else { panic!("expected one native stat") };
    assert_eq!((stat.id, stat.save_bits, stat.save_add, stat.param_bits, stat.val_shift), (0, 7, -2, 3, 8));
    assert_eq!(catalog.stats_with_op_target("maxdurability"), Some(vec![0]));
    assert!(native.notes().is_empty());

    let classic = ClassicFiles::with_view(&files, TableView::Classic);
    assert_eq!(classic.read(ITEMSTATCOST).unwrap(), raw.as_bytes());
    assert_eq!(ItemCatalog::load(&classic, "enUS").stat_defs()[0].id, 9);

    // Both tooltip loaders require the original item cells, even on a classic connection.
    let tooltip = |reader: &dyn CatalogFiles| {
        assert_eq!(reader.read(WEAPONS).unwrap(), WEAPONS_TXT.as_bytes());
        reader.read(ITEMSTATCOST).unwrap()
    };
    assert_eq!(TableView::Classic.load_tooltip_tables(&files, tooltip), raw.as_bytes());
    assert_eq!(view.load_tooltip_tables(&files, tooltip), compiled.as_bytes());
}

#[test]
fn native_catalog_missing_columns_never_restore_comment_ids_or_classic_cells() {
    let files = Mem(HashMap::from([(ITEMSTATCOST, "Stat\t*ID\nsample\t9\n"), (WEAPONS, WEAPONS_TXT)]));
    let missing = ServerColumns::Missing("invalid native columns".into());
    let view = ClassicFiles::with_view(&files, TableView::native(&missing));
    assert_eq!(view.read(ITEMSTATCOST).unwrap_err(), "invalid native columns");
    let catalog = ItemCatalog::load(&view, "enUS");
    assert!(catalog.missing().iter().any(|(path, why)| path == ITEMSTATCOST && why == "invalid native columns"));
    assert_eq!(view.read(WEAPONS).unwrap(), WEAPONS_TXT.as_bytes());
    assert!(view.notes().is_empty());
}

/// Exercise the actual columns initializer without changing the process-wide ruleset for other tests.
#[test]
fn native_catalog_installed_catalog_and_prices_share_the_native_view() {
    use d2r_ui::merchant_prices::PriceFeed;

    let files = d2r_assets::gamefiles::require();
    let columns = ServerColumns::read_d2r(files).unwrap();
    let view = ClassicFiles::with_view(files, TableView::native(&columns));
    let catalog = ItemCatalog::load(&view, "enUS");
    let defs = catalog.stat_defs();
    assert_eq!(defs.len(), 368);
    for (index, row) in defs.iter().enumerate() {
        assert_eq!(usize::from(row.id), index, "{}", row.name);
    }
    assert_eq!(defs[212].name, "passive_mastery_gethit_rate");
    assert_eq!(defs[213].name, "passive_mastery_attack_speed");
    assert_eq!(catalog.resolve(&ItemCode::new("tkf").unwrap()).unwrap().max_stack, Some(240));
    assert_eq!(PriceFeed::load(|path| view.read(path)).error(), None);
    assert!(view.notes().is_empty());
}
