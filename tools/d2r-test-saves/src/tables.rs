//! Minimal, exact [`SaveTables`] definitions for encoding deterministic test saves
//! without requiring installed game files.
//!
//! Classic 1.14d and D2R 3.4 differ on the save widths of resistances (stats 36, 37, 39,
//! 41, 43, 45), the Mosaic non-consume stat (200), Warlock grimoire bases (`waf `), and
//! D2R advanced-stash rune stackability. Each table set carries only the exact columns
//! consumed by the generated roster.

use d2_tables::{BaseColumns, SaveTables, StatColumns};

/// Minimal classic 1.14d save columns for v96 `.d2s` encoding and round-trip checks.
#[derive(Clone, Copy, Debug, Default)]
pub struct ClassicTables;

/// Minimal D2R 3.4 save columns for v105 `.d2s` encoding and round-trip checks.
#[derive(Clone, Copy, Debug, Default)]
pub struct D2rTables;

const fn stat(save_bits: u32, save_add: i64, save_param_bits: u32, csv_bits: u32, val_shift: u32) -> StatColumns {
    StatColumns {
        save_bits,
        save_add,
        save_param_bits,
        csv_bits,
        csv_param: 0,
        val_shift,
    }
}

const fn item_stat(save_bits: u32, save_add: i64, save_param_bits: u32) -> StatColumns {
    stat(save_bits, save_add, save_param_bits, 0, 0)
}

const fn base_armor() -> BaseColumns {
    BaseColumns {
        armor: true,
        weapon: false,
        gold: false,
        stackable: false,
        quest: false,
        quest_diff_check: false,
        charm: false,
        body_part: false,
        scroll_or_book: false,
        advanced_stash_stackable: false,
    }
}

const fn base_weapon(stackable: bool) -> BaseColumns {
    BaseColumns {
        armor: false,
        weapon: true,
        gold: false,
        stackable,
        quest: false,
        quest_diff_check: false,
        charm: false,
        body_part: false,
        scroll_or_book: false,
        advanced_stash_stackable: false,
    }
}

const fn base_misc(stackable: bool, quest: bool, scroll_or_book: bool, advanced_stash_stackable: bool) -> BaseColumns {
    BaseColumns {
        armor: false,
        weapon: false,
        gold: false,
        stackable,
        quest,
        quest_diff_check: false,
        charm: false,
        body_part: false,
        scroll_or_book,
        advanced_stash_stackable,
    }
}

fn shared_stat(id: u16) -> Option<StatColumns> {
    Some(match id {
        // Core character stats (0..15)
        0 => stat(8, 32, 0, 10, 0),   // strength
        1 => stat(7, 32, 0, 10, 0),   // energy
        2 => stat(7, 32, 0, 10, 0),   // dexterity
        3 => stat(7, 32, 0, 10, 0),   // vitality
        4 => stat(0, 0, 0, 10, 0),    // statpts
        5 => stat(0, 0, 0, 8, 0),     // newskills
        6 => stat(0, 0, 0, 21, 8),    // hitpoints
        7 => stat(9, 32, 0, 21, 8),   // maxhp
        8 => stat(0, 0, 0, 21, 8),    // mana
        9 => stat(8, 32, 0, 21, 8),   // maxmana
        10 => stat(0, 0, 0, 21, 8),   // stamina
        11 => stat(8, 32, 0, 21, 8),  // maxstamina
        12 => stat(0, 0, 0, 7, 0),    // level
        13 => stat(0, 0, 0, 32, 0),   // experience
        14 => stat(0, 0, 0, 25, 0),   // gold
        15 => stat(0, 0, 0, 25, 0),   // goldbank
        // Item stats shared across 1.14d and D2R 3.4
        16 => item_stat(9, 0, 0),     // item_armor_percent
        17 => item_stat(9, 0, 0),     // item_maxdamage_percent
        18 => item_stat(9, 0, 0),     // item_mindamage_percent
        21 => item_stat(6, 0, 0),     // mindamage
        22 => item_stat(7, 0, 0),     // maxdamage
        23 => item_stat(6, 0, 0),     // secondary_mindamage
        24 => item_stat(7, 0, 0),     // secondary_maxdamage
        31 => item_stat(11, 10, 0),   // armorclass
        60 => item_stat(7, 0, 0),     // lifedrainmindam
        62 => item_stat(7, 0, 0),     // manadrainmindam
        72 => item_stat(9, 0, 0),     // durability
        73 => item_stat(8, 0, 0),     // maxdurability
        83 => item_stat(3, 0, 3),     // item_addclassskills
        93 => item_stat(7, 20, 0),    // item_fasterattackrate
        96 => item_stat(7, 20, 0),    // item_fastermovevelocity
        99 => item_stat(7, 20, 0),    // item_fastergethitrate
        105 => item_stat(7, 20, 0),   // item_fastercastrate
        127 => item_stat(3, 0, 0),    // item_allskills
        188 => item_stat(3, 0, 16),   // item_addskill_tab
        194 => item_stat(4, 0, 0),    // item_numsockets
        329 => item_stat(9, 50, 0),   // passive_fire_mastery
        330 => item_stat(9, 50, 0),   // passive_ltng_mastery
        331 => item_stat(9, 50, 0),   // passive_cold_mastery
        356 => item_stat(2, 0, 0),    // questitemdifficulty
        _ => return None,
    })
}

fn shared_base(code: [u8; 4], d2r: bool) -> Option<BaseColumns> {
    Some(match &code {
        // Weapons
        b"fla " | b"8ls " | b"9tw " | b"7wa " | b"7bw " | b"7cr " | b"7dg " | b"oba " | b"am7 " => {
            base_weapon(false)
        }
        b"ama " => base_weapon(true),
        // Armor, helms, shields, gloves, belts, boots
        b"uap " | b"baa " | b"dra " | b"uui " | b"utp " | b"uit " | b"pa9 " | b"nea " | b"uhb " | b"uvg "
        | b"ulc " | b"umc " => base_armor(),
        // D2R 3.4 Warlock Grimoire offhand
        b"waf " if d2r => base_armor(),
        // Jewelry, potions, tomes, cube, arrows, runes
        b"amu " | b"rin " | b"hp5 " | b"mp5 " | b"rvl " => base_misc(false, false, false, false),
        b"aqv " => base_misc(true, false, false, false),
        b"tbk " | b"ibk " => base_misc(true, false, true, false),
        b"box " => base_misc(false, true, false, false),
        b"r11 " | b"r23 " | b"r25 " => base_misc(false, false, false, d2r),
        _ => return None,
    })
}

impl SaveTables for ClassicTables {
    fn base(&self, code: [u8; 4]) -> Option<BaseColumns> {
        shared_base(code, false)
    }

    fn stat(&self, id: u16) -> Option<StatColumns> {
        match id {
            36 | 37 => Some(item_stat(8, 0, 0)),      // damageresist, magicresist
            39 | 41 | 43 | 45 => Some(item_stat(8, 50, 0)), // elemental resists
            _ => shared_stat(id),
        }
    }
}

impl SaveTables for D2rTables {
    fn base(&self, code: [u8; 4]) -> Option<BaseColumns> {
        shared_base(code, true)
    }

    fn stat(&self, id: u16) -> Option<StatColumns> {
        match id {
            36 | 37 | 39 | 41 | 43 | 45 => Some(item_stat(9, 200, 0)),
            200 => Some(item_stat(7, 0, 0)), // Mosaic non-consume chance
            _ => shared_stat(id),
        }
    }
}
