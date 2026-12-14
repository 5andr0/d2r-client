//! UI button sounds of the graphical client: the installed layouts' button `sound` keys and the stash gold dialog's
//! accepted transfer. The window thread queues them and the network thread plays them on the item sound player's
//! existing mixer (`ItemSounds::play_resolved`, 2D), because the audio output stays on the thread that opened it.
//!
//! Thread ownership
//! - [`channel`] once in `play::run`. The [`UiSoundSender`] goes to the window (`presentation::Config::ui_sounds`),
//!   and the [`UiSoundReceiver`] moves into the network thread.
//! - The window, once per drawn frame:
//!   - [`UiSoundSender::frame`] with the ui frame's `FrameOut::sounds` (the layout `sound` of each clicked
//!     button);
//!   - [`UiSoundSender::stash_gold_accepted`] when the gold dialog confirms a stash withdraw or deposit.
//! - The network loop, once per pass: every name from [`UiSoundReceiver::drain`] goes to
//!   `ItemSounds::play_resolved`.
//!
//! - Installed layouts in `data/global/ui/layouts/` (3.3.93847)
//!   - `playerinventoryoriginallayouthd.json`: `close` has `sound` `cursor_close_window_hd`. `gold_button` and the
//!     Expansion layout's additions have no `sound` key.
//!   - `bankoriginallayouthd.json`: `close` has `sound` `cursor_close_window_hd`. `gold_withdraw` has none, and the
//!     Expansion bank layout adds no `sound` key.
//!   - `dropgoldmodalhd.json`: no `sound` key. `Confirm` / `Cancel` / the scroll arrows are silent from the layout.
//!   - `waypointspaneloriginalhd.json`: only `CloseButton` has `sound` `cursor_close_window_hd` (with
//!     `Waypoints:CloseWaypointPanel`). The `TabBarWidget` `Tabs` (`Waypoints:SelectTab`) and the destination
//!     `ButtonWidget` templates (`Waypoints:SelectWaypoint`) declare no `sound`. `waypointspanelexpansionhd.json`
//!     (`basedOn` the original, only `Tabs` changed) and the two controller waypoint layouts add none. Of the 329
//!     installed layouts, no `TabBarWidget` declares a sound field.
//!   - So the ui waypoints panel plays `cursor_close_window_hd` once on its close button click (pushed by
//!     `Ui::button` into the frame list, like the quest log and the stash) and nothing for selecting a tab or a
//!     destination.
//!   - `vendorpanellayouthd.json` (the only PC HD merchant layout): `button_repair` and `button_repair_all` `pass`,
//!     `button_refresh` (gamble) `cursor_gamble_refresh_hd`, `close` `cursor_close_window_hd`. HD has no buy or sell
//!     button (right click buys, Ctrl + left click sells); the legacy SD `vendorpanellayout.json` buy / sell / close
//!     buttons (`pass`) are not drawn. The merchant trade answers play through `item_sounds` (`trade_request` /
//!     `trade_completed`), not from here.
//! - Short layout names ([`LAYOUT_ALIASES`]) map to the corresponding sounds.txt `cursor_*` rows
//!   (`cursor_pass` 1 through `cursor_hostile` 16). The names and indices agree, but this mapping
//!   remains a hypothesis. `none` is silent. Other keys name rows directly, e.g. `cursor_close_window_hd`.
//!   - The ui widgets push exactly these keys on a click (inventory and stash buttons; the gold dialog passes
//!     none). The other panels' layout sounds (character, skill tree, quest log, options) reach the same frame list
//!     and play the same way.
//! - The personal stash dialog clamps deposits to available stash space and withdrawals to
//!   remaining carried-gold capacity. Zero sends nothing and stays silent. A positive confirmation
//!   sends the transfer and plays [`STASH_GOLD_SOUND`] (sounds.txt `item_gold`, row 221) in 2D
//!   immediately, before the server replies.
//!
//! UNRESOLVED (silent):
//! - Whether confirming a gold drop uses a sound. Assume the transfer cue applies only to stash modes.
//! - Shared stash refusal sounds. This client has no shared stash.
//! - Vendor and manual gold pickup cues outside the routes above.
//! - Whether waypoint tab switches or destination clicks have cues beyond the layout.
//!   Keyboard dismissal (Esc / Clear Screen, itself a hypothesis) plays nothing here, since only the
//!   close button carries the layout sound. Travel and the world waypoint's `object_waypoint_open` are server and
//!   world object events, not panel sounds.
//!
//! Layouts cannot play `item_*` rows. Stash transfers, auto-gold and explicit loot alerts have separate cues.
//! Ordinary item pickup, placement and use sounds stay with `item_sounds`.
//!
//! Once per event: a click pushes its layout sound into one frame's list (ui takes the press / release per draw),
//! and a panel's request (`WaypointsAction::Close`, a stash or quest log close) adds no second cue; the button's push
//! is the cue. A name repeated within one frame list plays once (HOST POLICY guard: one release clicks one widget).
//!
//! Off switch: `D2R_CLIENT_UI_SOUNDS=0`. The item sounds' own switch also silences these, since they share its
//! player.
use std::collections::HashSet;
use std::sync::mpsc::{self, Receiver, Sender};

#[cfg(test)]
mod vendor_cue_tests;
#[cfg(d2r_private_overlay)]
include!(concat!(env!("CARGO_MANIFEST_DIR"), "/.workspace/private/src/ui_sounds/_hook_ui_sounds.rs"));

/// Off switch (features ship on).
pub const OFF_ENV: &str = "D2R_CLIENT_UI_SOUNDS";
/// The D2R Auto-Gold pickup sounds by pile size, from the
/// installed `data/hd/global/excel/gameplay_translation_settings.json` (`goldPickupAudioSmall` / `Medium` / `Large` /
/// `XLarge`); each is a sounds.txt row (6602..6605, `item\Item_auto_gold_{tiny,small,medium,large}_pile.flac`).
/// The size tier of a pile is HYPOTHESIS: the gold pile size selector (100 / 500 / 5000, `d2r_render::gold_ground`),
/// whose four sizes carry the same Small .. XLarge names. The playing site in the original is UNRESOLVED; here it plays
/// 2D when the server confirms the pickup (the pile left the ground and the gold on hand rose).
pub const AUTO_GOLD_PICKUP_SOUNDS: [&str; 4] = [
    "item_auto_gold_tiny_pickup_hd",
    "item_auto_gold_small_pickup_hd",
    "item_auto_gold_med_pickup_hd",
    "item_auto_gold_large_pickup_hd",
];

/// sounds.txt row of an accepted stash gold transfer (2D, at the dialog's accept).
pub const STASH_GOLD_SOUND: &str = "item_gold";

/// Character stat buttons declare `"sound": "none"` in `characterstatspanelhd.json`.
/// Choose the HD sounds.txt cue by the number of points spent. Starting it when the accepted
/// 0x3A request is written, before the server's stat answer, is a hypothesis.
pub const STAT_POINT_ONE_SOUND: &str = "cursor_stat_point_one_hd";
/// Five-point variant of [`STAT_POINT_ONE_SOUND`].
pub const STAT_POINT_FIVE_SOUND: &str = "cursor_stat_point_five_hd";
/// Variant of [`STAT_POINT_ONE_SOUND`] for all remaining points.
pub const STAT_POINT_ALL_SOUND: &str = "cursor_stat_point_all_hd";

/// Number of points spent by one accepted stat button click.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[allow(dead_code)] // Five / All arrive with the modifier spend of the window lane
pub enum StatSpend {
    One,
    Five,
    All,
}

/// Spend sound for an accepted stat point request ([`STAT_POINT_ONE_SOUND`]).
pub fn stat_point_sound(spend: StatSpend) -> &'static str {
    match spend {
        StatSpend::One => STAT_POINT_ONE_SOUND,
        StatSpend::Five => STAT_POINT_FIVE_SOUND,
        StatSpend::All => STAT_POINT_ALL_SOUND,
    }
}

/// Whether the UI sound route is enabled ([`OFF_ENV`]).
pub fn ui_sounds_on() -> bool {
    std::env::var(OFF_ENV).map_or(true, |v| v != "0")
}

/// The original layout short sound names and the sounds.txt rows they stand for (module note); `none` is silent.
pub const LAYOUT_ALIASES: [(&str, &str); 16] = [
    ("pass", "cursor_pass"),
    ("select", "cursor_select"),
    ("error", "cursor_error"),
    ("click", "cursor_button_click"),
    ("drop", "cursor_point_drop"),
    ("switch", "cursor_switch"),
    ("level_up", "cursor_level_up"),
    ("level_up_hireling", "cursor_level_up_hireling"),
    ("durability_break", "cursor_durability_break"),
    ("convert_ready", "cursor_convert_ready"),
    ("convert_item", "cursor_convert_item"),
    ("identify_ready", "cursor_identify_ready"),
    ("identify_item", "cursor_identify_item"),
    ("quest_done", "cursor_questdone"),
    ("repair_item", "cursor_repair_item"),
    ("hostile", "cursor_hostile"),
];

/// Only short, one-shot rows. Arbitrary installed keys can start loops with no stop event.
const LOOT_ALERT_ROWS: &[&str] = &[
    "item_gold", "item_rune", "item_gem", "item_ring", "item_amulet", "item_charm",
    "item_potion", "item_scroll", "cursor_select", "cursor_identify_item", "cursor_questdone",
];

/// The installed alert row for a loot filter key, ignoring ASCII case.
pub(crate) fn loot_alert_row(key: &str) -> Option<&'static str> {
    LOOT_ALERT_ROWS.iter().copied().find(|row| row.eq_ignore_ascii_case(key))
}

/// Validated sound target in a loot filter rule (`advanced.json`, PlugY or BH `item.filter`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum LootSoundSpec<'a> {
    /// Installed `sounds.txt` row identifier (1..=128 ASCII letters, digits or underscores).
    Installed(&'a str),
    /// Plain audio filename (`.wav` or `.flac`) resolved directly in the loot config folder.
    CustomFile(&'a str),
}

/// Validate a loot filter sound identifier: either an installed `sounds.txt` key or a plain
/// `.wav`/`.flac` filename without directory components, traversal or reserved Windows names.
pub(crate) fn validate_loot_sound_spec(value: &str) -> Result<LootSoundSpec<'_>, String> {
    if value.is_empty() || value.len() > 128 {
        return Err(
            "expected an installed sound key or a .wav/.flac filename (1-128 ASCII characters)"
                .into(),
        );
    }
    if value.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') {
        return Ok(LootSoundSpec::Installed(value));
    }
    if is_custom_loot_sound(value) {
        return Ok(LootSoundSpec::CustomFile(value));
    }
    Err(
        "expected an installed sound key or a plain .wav/.flac filename in the loot config folder"
            .into(),
    )
}

/// Whether `value` is a safe plain custom audio filename (`.wav` or `.flac`, no paths or traversal).
pub(crate) fn is_custom_loot_sound(value: &str) -> bool {
    if value.is_empty()
        || value.len() > 128
        || value.starts_with('.')
        || value.contains("..")
        || !value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
    {
        return false;
    }
    let Some((stem, ext)) = value.rsplit_once('.') else {
        return false;
    };
    if stem.is_empty() || !(ext.eq_ignore_ascii_case("wav") || ext.eq_ignore_ascii_case("flac")) {
        return false;
    }
    let base = stem.split('.').next().unwrap_or_default();
    !is_windows_reserved_name(base)
}

fn is_windows_reserved_name(stem: &str) -> bool {
    matches!(
        stem.to_ascii_uppercase().as_str(),
        "CON"
            | "PRN"
            | "AUX"
            | "NUL"
            | "COM1"
            | "COM2"
            | "COM3"
            | "COM4"
            | "COM5"
            | "COM6"
            | "COM7"
            | "COM8"
            | "COM9"
            | "LPT1"
            | "LPT2"
            | "LPT3"
            | "LPT4"
            | "LPT5"
            | "LPT6"
            | "LPT7"
            | "LPT8"
            | "LPT9"
    )
}

/// One queued UI sound.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UiCue {
    /// A clicked button's installed layout `sound` (ui `FrameOut::sounds`).
    Layout(String),
    /// A fresh drop matched an explicit loot filter installed sound key.
    LootAlert(&'static str),
    /// A fresh drop matched an explicit loot filter custom audio filename in the settings folder.
    LootCustom(String),
    /// The gold dialog's confirm of a stash withdraw or deposit (amount above 0, clamped to the published maximum).
    StashGoldAccepted,
    /// items: the inventory panel's local carry of this item began (`back` false) or ended with a click on its
    /// own place (`back` true). It plays through the item route ([`UiSoundReceiver::take_carries`]).
    ItemCarry { item: u32, back: bool },
    /// A server-confirmed Auto-Gold pickup of the pile size
    /// tier 0..3 ([`AUTO_GOLD_PICKUP_SOUNDS`]).
    AutoGoldPickup(usize),
}

/// The window side (cheap to clone; sending never blocks, and a closed network side drops the cue).
#[derive(Clone, Debug)]
pub struct UiSoundSender(Sender<UiCue>);

impl UiSoundSender {
    /// The frame's layout click sounds (`FrameOut::sounds`), in click order; a name repeated within the frame is sent
    /// once.
    pub fn frame(&self, sounds: &[String]) {
        for (i, s) in sounds.iter().enumerate() {
            if !sounds[..i].contains(s) {
                let _ = self.0.send(UiCue::Layout(s.clone()));
            }
        }
    }

    /// Queue distinct alert rows or custom audio filenames in first-drop order. No layout aliases or paths.
    /// The caller supplies only fresh drops, so a later batch may play the same cue again.
    pub fn loot_alerts(&self, keys: Vec<String>) {
        let mut sent_rows = Vec::new();
        let mut sent_custom = Vec::new();
        for key in keys {
            if let Some(row) = loot_alert_row(&key) {
                if !sent_rows.contains(&row) {
                    sent_rows.push(row);
                    let _ = self.0.send(UiCue::LootAlert(row));
                }
            } else if is_custom_loot_sound(&key) {
                let lower = key.to_ascii_lowercase();
                if !sent_custom.contains(&lower) {
                    sent_custom.push(lower);
                    let _ = self.0.send(UiCue::LootCustom(key));
                }
            }
        }
    }

    /// The gold dialog confirmed a stash withdraw or deposit.
    pub fn stash_gold_accepted(&self) {
        let _ = self.0.send(UiCue::StashGoldAccepted);
    }

    /// items: the inventory panel's local carry changed (ui `InventoryPanel::take_carry`).
    pub fn item_carry(&self, item: u32, back: bool) {
        let _ = self.0.send(UiCue::ItemCarry { item, back });
    }

    /// A confirmed Auto-Gold pickup of pile size `tier` (0 small.. 3 xlarge).
    pub fn auto_gold_picked(&self, tier: usize) {
        let _ = self.0.send(UiCue::AutoGoldPickup(tier.min(3)));
    }
}

/// The network side: turns queued cues into sounds.txt row names for the item sound player.
#[derive(Debug)]
pub struct UiSoundReceiver {
    rx: Receiver<UiCue>,
    off: bool,
    said: HashSet<String>,
    /// items: the carry changes of the last drains (item, back), until the item route takes them
    carries: Vec<(u32, bool)>,
    /// Custom loot filter sound filenames queued during the last drains.
    custom_loot: Vec<String>,
}

/// A connected sender / receiver pair; the receiver honours [`OFF_ENV`].
pub fn channel() -> (UiSoundSender, UiSoundReceiver) {
    channel_with(std::env::var(OFF_ENV).is_ok_and(|v| v == "0"))
}

fn channel_with(off: bool) -> (UiSoundSender, UiSoundReceiver) {
    let (tx, rx) = mpsc::channel();
    (UiSoundSender(tx), UiSoundReceiver { rx, off, said: HashSet::new(), carries: Vec::new(), custom_loot: Vec::new() })
}

impl UiSoundReceiver {
    /// The sounds.txt rows to start now (2D), in queue order. Every queued cue is taken. Off: none. A layout name the
    /// item route owns (`item_*`) is dropped, with its reason said once.
    pub fn drain(&mut self) -> Vec<String> {
        let mut out = Vec::new();
        while let Ok(cue) = self.rx.try_recv() {
            if self.off {
                continue;
            }
            if let UiCue::ItemCarry { item, back } = cue {
                self.carries.push((item, back));
                continue;
            }
            if let UiCue::LootCustom(filename) = cue {
                self.custom_loot.push(filename);
                continue;
            }
            match sound_of(&cue) {
                Ok(name) => out.push(name.to_owned()),
                Err(why) => {
                    if self.said.insert(why.clone()) {
                        eprintln!("{why}");
                    }
                }
            }
        }
        out
    }

    /// items: the carry changes [`Self::drain`] met (item, back), in queue order, for
    /// `ItemSounds::panel_carry`. Off: none.
    pub fn take_carries(&mut self) -> Vec<(u32, bool)> {
        std::mem::take(&mut self.carries)
    }

    /// Custom loot filter audio filenames [`Self::drain`] met, in queue order. Off: none.
    pub fn take_custom_loot(&mut self) -> Vec<String> {
        std::mem::take(&mut self.custom_loot)
    }
}

/// The sounds.txt row of one cue, or why it does not play from the UI route. A short layout name plays its
/// [`LAYOUT_ALIASES`] row.
pub fn sound_of(cue: &UiCue) -> Result<&str, String> {
    match cue {
        UiCue::Layout(name) if name.starts_with("item_") => Err(format!("ui sounds: layout sound {name} belongs to the item route: not played here")),
        UiCue::Layout(name) if name.is_empty() => Err("ui sounds: empty layout sound".to_owned()),
        UiCue::Layout(name) if name == "none" => Err("ui sounds: layout sound none: silent".to_owned()),
        UiCue::Layout(name) => Ok(LAYOUT_ALIASES.iter().find(|(short, _)| *short == name.as_str()).map_or(name.as_str(), |&(_, row)| row)),
        UiCue::LootAlert(row) if LOOT_ALERT_ROWS.contains(row) => Ok(*row),
        UiCue::LootAlert(_) => Err("ui sounds: unsupported loot alert".to_owned()),
        UiCue::LootCustom(_) => Err("ui sounds: custom loot sound plays through the loot sound player".to_owned()),
        UiCue::StashGoldAccepted => Ok(STASH_GOLD_SOUND),
        UiCue::ItemCarry { .. } => Err("ui sounds: an item carry plays through the item route".to_owned()),
        UiCue::AutoGoldPickup(tier) => Ok(AUTO_GOLD_PICKUP_SOUNDS[(*tier).min(3)]),
    }
}

/// Shared fixture: the installed Horadric Cube close button (sound; needs the ui cube series).
#[cfg(test)]
mod cube_close_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use d2r_audio::items::play::{ItemPlayer, Played, Reader};
    use d2r_audio::items::{CueAt, ItemTables};
    use d2r_audio::mix::{Mixer, Shared};
    use d2r_audio::tables::{Bank, Tsv};

    /// Routing: layout sounds and the stash gold accept come out in order; item-route names and the off switch
    /// play nothing; a dropped receiver never blocks the window.
    #[test]
    fn ui_sounds_route() {
        let (tx, mut rx) = channel_with(false);
        tx.frame(&["cursor_close_window_hd".to_owned()]);
        tx.stash_gold_accepted();
        tx.frame(&["item_pickup".to_owned(), String::new()]);
        tx.frame(&[]);
        assert_eq!(rx.drain(), vec!["cursor_close_window_hd".to_owned(), STASH_GOLD_SOUND.to_owned()]);
        assert!(rx.drain().is_empty());
        // one frame naming the same close sound twice plays it once; the next frame's click plays again
        let close = "cursor_close_window_hd".to_owned();
        tx.frame(&[close.clone(), "cursor_select".to_owned(), close.clone()]);
        tx.frame(&[close.clone()]);
        assert_eq!(rx.drain(), vec![close.clone(), "cursor_select".to_owned(), close.clone()]);
        // short layout names play their original rows; `none` is silent; full row names pass unchanged
        tx.frame(&["pass".to_owned(), "none".to_owned(), "repair_item".to_owned(), "cursor_gamble_refresh_hd".to_owned()]);
        assert_eq!(rx.drain(), vec!["cursor_pass".to_owned(), "cursor_repair_item".to_owned(), "cursor_gamble_refresh_hd".to_owned()]);
        // items: a carry change is no row of its own; the drain hands it to the item route once
        tx.item_carry(7, false);
        tx.frame(&[close.clone()]);
        tx.item_carry(7, true);
        assert_eq!(rx.drain(), vec![close.clone()]);
        assert_eq!((rx.take_carries(), rx.take_carries()), (vec![(7, false), (7, true)], vec![]));
        let (tx, mut rx) = channel_with(true);
        tx.stash_gold_accepted();
        tx.item_carry(7, false);
        tx.loot_alerts(vec!["item_rune".into(), "ding.wav".into()]);
        assert!(rx.drain().is_empty(), "off");
        assert!(rx.take_carries().is_empty(), "off");
        assert!(rx.take_custom_loot().is_empty(), "off");
        drop(rx);
        tx.frame(&["cursor_close_window_hd".to_owned()]);
    }

    #[test]
    fn loot_alerts_route_installed_rows_and_custom_files_separately() {
        let (tx, mut rx) = channel_with(false);
        tx.loot_alerts(vec![
            "item_rune".into(),
            "ITEM_RUNE".into(),
            "ding.wav".into(),
            "DING.WAV".into(),
            "../evil.wav".into(),
            "drop.mp3".into(),
            "high-rune.flac".into(),
            "unlisted_row".into(),
        ]);
        assert_eq!(rx.drain(), vec!["item_rune".to_owned()]);
        assert_eq!(rx.take_custom_loot(), vec!["ding.wav".to_owned(), "high-rune.flac".to_owned()]);
        assert!(rx.take_custom_loot().is_empty());
    }

    /// Mixer fixture (authored WAVE and rows, not game data): the drained names start one 2D voice each on the item
    /// player's mixer (the `play_resolved` path) and render.
    #[test]
    fn ui_sounds_mixer() {
        let tsv = |t: &str| Tsv::parse(t.replace('|', "\t").as_bytes());
        let m = tsv("name|code|dropsound|dropsfxframe|usesound|useable\nHealing Potion|hp1|item_potion|14|item_potion|1");
        let empty = tsv("name|code|dropsound|dropsfxframe|usesound|useable");
        let u = tsv("index|*ID|code|dropsound|dropsfxframe|usesound");
        let tables = ItemTables::from_tables(&empty, &empty, &m, &u, &u).unwrap();
        let head = "Sound|*Index|Redirect|Channel|FileName|IsMusic|Volume Min|Volume Max|Pitch Min|Pitch Max|Group Size|Group Weight|Loop|Fade In|Fade Out|Stream|Is2D|Priority";
        let rows = [
            "item_potion|0||sfx/ui|item\\potion.wav|0|255|255|0|0|0|0|0|0|0|0|1|10",
            "item_gold|1||sfx/ui|item\\gold.wav|0|255|255|0|0|0|0|0|0|0|0|1|10",
            "cursor_close_window_hd|2||sfx/ui|cursor\\close.wav|0|255|255|0|0|0|0|0|0|0|0|1|10",
        ];
        let channels = serde_json::json!({"channels": [{"id": "sfx", "volume": 1.0, "parentid": ""}, {"id": "sfx/ui", "volume": 0.5, "parentid": "sfx", "nodes": [{"type": "compressor", "parameters": {"threshold": -10.0}}]}]});
        let bank = Bank::from_tables(&tsv(&format!("{head}\n{}", rows.join("\n"))), &channels).unwrap();
        // authored stereo 16-bit 44.1 kHz PCM WAVE, 2000 frames
        let wave = || {
            let frames = 2000u32;
            let mut out = Vec::new();
            out.extend_from_slice(b"RIFF");
            out.extend_from_slice(&(36 + frames * 4).to_le_bytes());
            out.extend_from_slice(b"WAVEfmt ");
            for v in [16u32, 0x0002_0001, 44100, 176400, 0x0010_0004] {
                out.extend_from_slice(&v.to_le_bytes()); // size, PCM / 2 ch, rate, byte rate, align 4 / 16 bit
            }
            out.extend_from_slice(b"data");
            out.extend_from_slice(&(frames * 4).to_le_bytes());
            for i in 0..frames {
                let v = ((i % 64) as i16 - 32) * 512;
                out.extend_from_slice(&v.to_le_bytes());
                out.extend_from_slice(&v.to_le_bytes());
            }
            out
        };
        let read: Reader = Box::new(move |p: &str| if p.starts_with("data/hd/global/sfx/") { Ok(wave()) } else { Err(format!("{p} not installed")) });
        let mixer: Shared = std::sync::Arc::new(std::sync::Mutex::new(Mixer::new(48000, [8, 8])));
        let mut player = ItemPlayer::from_parts(tables, bank, read, Some(mixer.clone()));
        let (tx, mut rx) = channel_with(false);
        tx.frame(&["cursor_close_window_hd".to_owned()]);
        tx.stash_gold_accepted();
        tx.loot_alerts(vec!["item_potion".into()]);
        for name in rx.drain() {
            let played = player.play(&name, CueAt::Ui);
            assert!(matches!(played, Played::Started { at: CueAt::Ui, .. }), "{name}: {played:?}");
        }
        assert_eq!(mixer.lock().unwrap().active(), 3);
        let pcm = mixer.lock().unwrap().pull(256).unwrap();
        assert!(pcm.iter().any(|x| x.abs() > 1e-4));
    }

    /// Installed check (prints SKIP without an installed game): the inventory, stash, drop gold and waypoints layouts'
    /// `sound` keys are exactly `cursor_close_window_hd` on the close buttons (the waypoints one on `CloseButton`;
    /// its `Tabs` and destination templates have none); the HD vendor layout has `pass` on both repair buttons,
    /// `cursor_gamble_refresh_hd` on refresh and the close sound. Each resolves (short names through
    /// [`LAYOUT_ALIASES`]) in the installed sounds.txt together with `item_gold` and every alias row, and none is an
    /// item-route row.
    #[test]
    fn ui_sounds_installed_layouts() {
        let c = d2r_assets::casc::CascSource::locate().unwrap_or_else(|e| panic!("the installed game: {}", e.0));
        let c = std::cell::RefCell::new(c);
        let read = |rel: &str| c.borrow_mut().read_raw(rel).map_err(|e| e.0);
        /// Every `sound` key with the name of the nearest enclosing widget.
        fn sounds(v: &serde_json::Value, widget: &str, out: &mut Vec<(String, String)>) {
            match v {
                serde_json::Value::Object(m) => {
                    let widget = m.get("name").and_then(|n| n.as_str()).unwrap_or(widget);
                    for (k, x) in m {
                        match (k.as_str(), x.as_str()) {
                            ("sound", Some(s)) => out.push((widget.to_owned(), s.to_owned())),
                            _ => sounds(x, widget, out),
                        }
                    }
                }
                serde_json::Value::Array(a) => a.iter().for_each(|x| sounds(x, widget, out)),
                _ => {}
            }
        }
        let mut all = Vec::new();
        for (file, want) in [
            ("playerinventoryoriginallayouthd.json", 1),
            ("playerinventoryexpansionlayouthd.json", 0),
            ("bankoriginallayouthd.json", 1),
            ("bankexpansionlayouthd.json", 0),
            ("dropgoldmodalhd.json", 0),
            ("waypointspaneloriginalhd.json", 1),
            ("waypointspanelexpansionhd.json", 0),
            ("controller/waypointspaneloriginalhd.json", 0),
            ("controller/waypointspanelexpansionhd.json", 0),
            ("vendorpanellayouthd.json", 4),
        ] {
            let bytes = read(&format!("data/global/ui/layouts/{file}")).unwrap();
            // the installed layouts are JSON with comments and trailing commas: the ui reader
            let v = d2r_ui::jsonc::parse(&String::from_utf8_lossy(&bytes)).unwrap_or_else(|e| panic!("{file}: {e}"));
            let mut found = Vec::new();
            sounds(&v, "", &mut found);
            assert_eq!(found.len(), want, "{file}: {found:?}");
            if file.starts_with("waypoints") && want == 1 {
                assert_eq!(found[0].0, "CloseButton", "{file}: tabs and destination templates are silent");
            }
            if file.starts_with("vendor") {
                let mut got: Vec<(&str, &str)> = found.iter().map(|(w, s)| (w.as_str(), s.as_str())).collect();
                got.sort();
                let want = [("button_refresh", "cursor_gamble_refresh_hd"), ("button_repair", "pass"), ("button_repair_all", "pass"), ("close", "cursor_close_window_hd")];
                assert_eq!(got, want, "{file}");
                continue;
            }
            all.extend(found.into_iter().map(|(_, s)| s));
        }
        assert!(all.iter().all(|s| s == "cursor_close_window_hd"), "{all:?}");
        let bank = Bank::load(&read).expect("sounds bank");
        for name in ["cursor_close_window_hd", "cursor_gamble_refresh_hd", STASH_GOLD_SOUND] {
            assert!(bank.resolve(name).is_ok(), "{name}");
            assert!(sound_of(&UiCue::Layout(name.to_owned())).is_ok() || name.starts_with("item_"));
        }
        for (short, row) in LAYOUT_ALIASES {
            assert_eq!(sound_of(&UiCue::Layout(short.to_owned())), Ok(row));
            assert!(bank.resolve(row).is_ok(), "{short} -> {row}");
        }
    }

    /// Installed binding fixture (prints SKIP without an installed game): the real ui waypoints panel with the
    /// installed layout (both variants), levels.txt and names, clicked through `Ui` frames at 1920x1080 as the window
    /// draws it, each frame's `FrameOut::sounds` sent through the shared sender (window.rs `tx.frame`) and drained as
    /// the network side does. Show, a tab switch, the Current entry, an eligible destination and the list kept open
    /// after that choice (a refused travel leaves it as it is) queue nothing; the close button queues
    /// `cursor_close_window_hd` once; a local dismiss (Esc, Clear Screen, another left panel:
    /// `WaypointsPanel::set_open(false)` in the presenter) queues nothing and leaves no clickable close button.
    #[test]
    fn ui_sounds_installed_waypoint_panel() {
        use d2r_ui::assets::{Assets, GameReader};
        use d2r_ui::text::Fonts;
        use d2r_ui::ui::{Input, Ui, UiState};
        use d2r_ui::waypoints_panel::{
            Destinations, Variant, WaypointNames, WaypointState, WaypointsAction, WaypointsLayout, WaypointsPanel, WaypointsView, DEFAULT_LANGUAGE,
        };
        let reader = GameReader::new().expect("the installed game files");
        let c = d2r_assets::casc::CascSource::locate().unwrap_or_else(|e| panic!("the installed game: {}", e.0));
        let c = std::cell::RefCell::new(c);
        let read = |rel: &str| c.borrow_mut().read_raw(rel).map_err(|e| e.0);
        let assets = Assets::load(Box::new(reader)).unwrap();
        let mut fonts = Fonts::new(&assets).unwrap();
        let destinations = Destinations::load(read).expect("installed levels.txt");
        let names = WaypointNames::load(read, DEFAULT_LANGUAGE).expect("installed waypoint names");
        // waypoint 0 (the Act 1 town) is Current, every other one Unlocked
        let mut states = vec![WaypointState::Unlocked; 64];
        states[0] = WaypointState::Current;
        let view = WaypointsView { states: &states, terror: &[] };
        let (w, h) = (1920, 1080);
        let hover = |cursor: [f32; 2]| vec![Input { cursor, ..Default::default() }];
        let click = |cursor: [f32; 2]| {
            vec![
                Input { cursor, ..Default::default() },
                Input { cursor, down: true, pressed: true, ..Default::default() },
                Input { cursor, released: true, ..Default::default() },
            ]
        };
        for variant in [Variant::Original, Variant::Expansion] {
            let layout = WaypointsLayout::load(&assets, variant).expect("installed waypoints layout");
            let close_button = layout.close.as_ref().expect("installed CloseButton");
            assert_eq!(close_button.sound.as_deref(), Some("cursor_close_window_hd"), "{variant:?}");
            let mut st = UiState::default();
            // the centres of tab 1, tab 0, destination 1 (Unlocked), destination 0 (Current) and the close button
            let (tab1, tab0, dest1, current, close) = {
                let input = Input::default();
                let ui = Ui::new(&assets, &mut fonts, &input, &mut st, w, h);
                let o = WaypointsPanel::origin(&ui, &layout);
                let s = ui.scale;
                let centre = |at: [f32; 2], file: &str| {
                    let z = ui.sheet_px(file);
                    assert!(z[0] > 0. && z[1] > 0., "{variant:?}: sheet {file}");
                    [o[0] + at[0] * s + z[0] / 2., o[1] + at[1] * s + z[1] / 2.]
                };
                let tab = |i: usize| {
                    let r = layout.tabs.rect(i);
                    [o[0] + (r.x + r.w / 2.) * s, o[1] + (r.y + r.h / 2.) * s]
                };
                let on = layout.selectable_file.as_deref().unwrap_or(&layout.unselectable_file);
                let here = layout.current_file.as_deref().unwrap_or(&layout.unselectable_file);
                (tab(1), tab(0), centre(layout.button_pos(1), on), centre(layout.button_pos(0), here), centre(close_button.at, &close_button.file))
            };
            let (tx, mut rx) = channel_with(false);
            let mut panel = WaypointsPanel::default();
            // frames as the window draws them: the panel's actions and the frame sounds, sent through `tx.frame`
            let mut run = |panel: &mut WaypointsPanel, inputs: Vec<Input>| {
                let (mut actions, mut sounds) = (Vec::new(), Vec::new());
                for input in inputs {
                    let mut ui = Ui::new(&assets, &mut fonts, &input, &mut st, w, h);
                    actions.extend(panel.draw(&mut ui, &layout, &destinations, &names, &view));
                    let (_, frame_sounds, _) = ui.finish();
                    tx.frame(&frame_sounds);
                    sounds.extend(frame_sounds);
                }
                (actions, sounds)
            };
            let none: Vec<String> = Vec::new();
            // show (the server open; the presenter's `open_at`): silent
            panel.open_at(&destinations, &view);
            assert!(panel.is_open());
            assert_eq!(run(&mut panel, hover(current)), (vec![], none.clone()), "{variant:?}: show");
            // tab switch: silent
            assert_eq!(run(&mut panel, click(tab1)), (vec![WaypointsAction::SelectTab(1)], none.clone()), "{variant:?}: tab");
            assert_eq!(run(&mut panel, click(tab0)), (vec![WaypointsAction::SelectTab(0)], none.clone()), "{variant:?}: tab back");
            // the Current entry is not clickable: no action, silent
            assert_eq!(run(&mut panel, click(current)), (vec![], none.clone()), "{variant:?}: current");
            // an eligible destination: travel is asked, silent; the list stays open (a refused travel keeps it so)
            let (actions, sounds) = run(&mut panel, click(dest1));
            assert!(matches!(actions.as_slice(), [WaypointsAction::Choose { waypoint: 1, .. }]), "{variant:?}: {actions:?}");
            assert_eq!(sounds, none, "{variant:?}: choose");
            assert!(panel.is_open(), "{variant:?}: the list stays open until the snapshot drops the menu");
            assert_eq!(rx.drain(), none, "{variant:?}: nothing queued before the close");
            // the close button: its layout sound once
            assert_eq!(run(&mut panel, click(close)), (vec![WaypointsAction::Close], vec!["cursor_close_window_hd".to_owned()]), "{variant:?}: close");
            assert!(!panel.is_open());
            assert_eq!(rx.drain(), vec!["cursor_close_window_hd".to_owned()], "{variant:?}: one queued close sound");
            // a local dismiss: no sound, and a closed list has no close button to click
            panel.open_at(&destinations, &view);
            panel.set_open(false);
            assert_eq!(run(&mut panel, click(close)), (vec![], none.clone()), "{variant:?}: dismissed");
            assert_eq!(rx.drain(), none, "{variant:?}: nothing queued after a dismiss");
        }
    }
}
