//! Quest hero events of the own player (S2C 0x2C, unit type 0).
//!
//! Translate classic quest events to D2R stingers and class lines by adding seven.
//! The pairs are Andariel 33/0x28, Blood Raven 34/0x29, Den of Evil 35/0x2a, Radament 50/0x39,
//! Diablo 75/0x52 and Baal 83/0x5a. Andariel's event requires quest completion for that player
//! with the reward pending. The shift is tentative for intervening codes. `D2R_HERO_EVENTS=0` disables it.

/// First and last D2R quest hero event code.
pub const HERO_CODE_FIRST: u32 = 0x28;
pub const HERO_CODE_LAST: u32 = 0x5a;
/// D2R code - classic code.
pub const HERO_CODE_SHIFT: u32 = 7;

fn on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("D2R_HERO_EVENTS").map_or(true, |v| v.trim() != "0"))
}

/// The D2R hero code of a classic player 0x2C `event` (`33..=83`), or None (also when switched off).
pub fn hero_code(event: u16) -> Option<u32> {
    if !on() {
        return None;
    }
    shift(event)
}

fn shift(event: u16) -> Option<u32> {
    let code = u32::from(event) + HERO_CODE_SHIFT;
    (HERO_CODE_FIRST..=HERO_CODE_LAST).contains(&code).then_some(code)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classic_quest_codes_map_to_the_d2r_handler_codes() {
        // (classic event, D2R event)
        for (classic, d2r) in [(33, 0x28), (34, 0x29), (35, 0x2a), (50, 0x39), (75, 0x52), (83, 0x5a)] {
            assert_eq!(shift(classic), Some(d2r), "classic {classic}");
        }
        // Refusal lines and emotes (19..=32) and anything past Baal stay on the player table.
        for e in [1u16, 19, 24, 25, 32, 84, 100] {
            assert_eq!(shift(e), None, "event {e}");
        }
    }
}
