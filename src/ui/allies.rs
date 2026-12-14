//! The party's other players in the top-left party frame (class icon, life bar, gold name) and the hireling portrait
//! tooltip and presses. All three are enabled by default. `D2R_CLIENT_ALLY_PORTRAITS=0` drops the player
//! entries ([`ENV`]), `D2R_CLIENT_HIRELING_TIP=0` the tooltip ([`TIP_ENV`]), `D2R_CLIENT_HIRELING_PRESS=0` the
//! portrait presses ([`PRESS_ENV`]).
//!
//! These portrait rules may differ from retail.
//! - Show other roster players with the same party id as the local player. 0xFFFF means no party.
//!   Omit their hirelings and summons.
//! - Class ids 0 through 6 select Amazon, Sorceress, Necromancer, Paladin, Barbarian, Druid and Assassin
//!   from `data/hd/global/ui/hireables/<class>icon.sprite` (120 x 120). Class 7 as `warlockicon` is tentative.
//!   An unknown class leaves no gap.
//! - Packet 0x7F with the player flag set carries a party member’s life percentage (capped at 0xFFFF).
//!   [`AllyLife`] keeps the latest value per player. Hide the bar at zero or before the first update.
//!   The bar shares the hireling colours and geometry (`pets::draw_bar`).
//! - Draw the roster name under the icon in the `Name` style with `allyPlayerFontColor`
//!   (`$FontColorGold` in `hireablespanelhd.json`).
//! - **Place.** D2R first set (installed layout): entry `i` at the panel `rect` + `i` x `nextIconOffset`, from y 266
//!   down the left edge. The own hireling and its summons take the top row (the second set,
//!   `d2r_ui::hireables_panel` note); retail captures of 2026-12-10 show the players starting at the second row
//!   whether or not the hireling lives.
//!
//! Hireling tooltip
//! - The pointer over the hireling icon starts a timer; leaving the icon resets it. With nothing in the hand and a
//!   hireling (pet type 7), the tooltip shows once 700 ms passed (D2R: `mercenaryIconTooltipMouseoverDelay` 700).
//!   With an item in the hand no tooltip is drawn.
//! - Text: `hireiconinfo2` "Right Click to Open Inventory (%s)" with the key of command 0x36 (the Mercenary Screen,
//!   key file id 54), then string 3998 (installed `keybinds.json` key `newline`: "\n"), then `hireiconinfo1` "Drop
//!   Potion on Portrait to Heal". D2R's `TooltipStyle` draws the parts of a "\n" text in reverse
//!   (`newlineHandling` "reversed", `item_tooltip::rows`), so "Drop Potion on Portrait to Heal" is the top line.
//! - Where: D2R `tooltipOffset` (160, 115) from the hireling entry's origin is the box's bottom-left (retail capture
//!   of 2026-12-10 at 4K: the box spans x 205..1169, y 42..173 for the entry at (46, 60)). The box is the installed
//!   `TooltipStyle`.
//! - Retail hover highlighting is unconfirmed and omitted.
//!
//! Hireling portrait input is tentative and requires a confirmed Expansion game.
//! - Left-clicking with an item sends 0x61 with body location 0 through `wire::commands::merc_slot`.
//!   Block this during trades because the server can drop the connection. The server checks identification,
//!   durability, equipment requirements and allowed types (healing, antidote or thawing potions, armor,
//!   helms and class-specific weapons). It consumes a valid potion or equips the item.
//!   The client omits the item precheck and hireling speech (0x54 accept, 0x55 wrong type, 0x56 unidentified
//!   or broken). A refused click cannot drop the item into the world.
//! - Hovering for 700 ms enables right-click to open the hireling inventory if closed. Hover time counts
//!   even with an item in hand. Every right press resets the timer and consumes the click.
//!
//! UNRESOLVED: the line order and the box look until a retail capture; the D2R bar of a party member at low life.
use std::cell::Cell;
use std::collections::HashMap;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use d2r_ui::assets::Assets;
use d2r_ui::bindings::Input;
use d2r_ui::draw::Rect;
use d2r_ui::hireables_panel::{icon_sheet, HireablesLayout, LAYOUT};
use d2r_ui::item_tooltip::{Look, Tint};
use d2r_ui::jsonc::{self, Profile};
use d2r_ui::layout::WidgetNode;
use d2r_ui::text::{HAlign, Style, VAlign};
use d2r_ui::ui::Ui;
use d2_gs::hirelings::PetPacket;
use d2_gs::party_roster::PartyRoster;
use serde_json::Value;

/// Off switch of the player entries.
pub const ENV: &str = "D2R_CLIENT_ALLY_PORTRAITS";
/// Off switch of the hireling portrait tooltip.
pub const TIP_ENV: &str = "D2R_CLIENT_HIRELING_TIP";
/// Off switch of the hireling portrait presses (module note).
pub const PRESS_ENV: &str = "D2R_CLIENT_HIRELING_PRESS";
/// Required hover time before a right press can open the inventory.
pub const PRESS_HOLD_MS: u64 = 700;
/// The Mercenary Screen command (classic 0x36, D2R key file id 54).
pub const HIRELING_COMMAND: u32 = 54;
/// The classic hover delay; the installed layout's `mercenaryIconTooltipMouseoverDelay` wins.
pub const TIP_DELAY_MS: f32 = 700.;
/// Players whose life is kept (a game has at most 8; bounded against a stray stream).
pub const MAX_PLAYERS: usize = 64;

/// The class icons by roster class (module note; 7 is a HYPOTHESIS).
pub const CLASS_ICONS: [&str; 8] =
    ["amazonicon", "sorceressicon", "necromancericon", "paladinicon", "barbarianicon", "druidicon", "assassinicon", "warlockicon"];

/// The party frame icon of a roster class, None for a class without one.
pub fn class_icon(class: u8) -> Option<&'static str> {
    CLASS_ICONS.get(usize::from(class)).copied()
}

/// Latest 0x7F player life percentage and area id for each player this session.
#[derive(Clone, Debug, Default)]
pub struct AllyLife {
    life: HashMap<u32, u16>,
    /// Confirmed area id from 0x7F for the Party panel.
    levels: HashMap<u32, u16>,
    area_revision: u64,
}

impl AllyLife {
    pub fn apply(&mut self, packet: &PetPacket) {
        if let PetPacket::UnitLife { is_player: true, percent, unit, level } = *packet {
            if self.life.len() < MAX_PLAYERS || self.life.contains_key(&unit) {
                self.life.insert(unit, percent);
            }
            if level > 0 && (self.levels.len() < MAX_PLAYERS || self.levels.contains_key(&unit)) {
                if self.levels.insert(unit, level) != Some(level) {
                    self.area_revision = self.area_revision.wrapping_add(1);
                }
            }
        }
    }

    pub fn remove(&mut self, player: u32) {
        self.life.remove(&player);
        if self.levels.remove(&player).is_some() {
            self.area_revision = self.area_revision.wrapping_add(1);
        }
    }

    pub fn percent(&self, player: u32) -> Option<u16> {
        self.life.get(&player).copied()
    }

    pub fn level(&self, player: u32) -> Option<u16> {
        self.levels.get(&player).copied()
    }

    pub fn area_revision(&self) -> u64 {
        self.area_revision
    }
}

/// One drawn player entry.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AllyEntry {
    pub player: u32,
    /// The class icon (`hireables/<icon>`).
    pub icon: String,
    pub name: String,
    /// The bar's life percentage (0..=100); None: no bar.
    pub life_percent: Option<u16>,
}

/// The party's other players in roster (0x5B) order (module note); empty without a local player or a party.
pub fn entries(roster: &PartyRoster, local: Option<u32>, life: impl Fn(u32) -> Option<u16>) -> Vec<AllyEntry> {
    let Some(local) = local else { return Vec::new() };
    let Some(party) = roster.member(local).and_then(|m| m.party()) else { return Vec::new() };
    roster
        .members()
        .into_iter()
        .filter(|m| m.player != local && m.party() == Some(party))
        .filter_map(|m| {
            let icon = class_icon(m.class)?;
            Some(AllyEntry { player: m.player, icon: icon.to_string(), name: m.name, life_percent: life(m.player).map(|p| p.min(100)).filter(|&p| p > 0) })
        })
        .collect()
}

pub fn enabled() -> bool {
    super::switch_on(ENV)
}

/// The entries the snapshot carries (play loop, clientui HOOK): empty when switched off.
pub fn inputs(roster: &PartyRoster, local: Option<u32>, life: &AllyLife) -> Vec<AllyEntry> {
    if !enabled() {
        return Vec::new();
    }
    entries(roster, local, |p| life.percent(p))
}

/// The installed panel values the player entries and the tooltip use.
#[derive(Clone, Debug)]
pub struct AllyLayout {
    pub frame: HireablesLayout,
    /// The `Name` style in `allyPlayerFontColor`.
    pub name_style: Option<Style>,
    /// `tooltipOffset` (layout units).
    pub tooltip_offset: [f32; 2],
}

impl AllyLayout {
    pub fn load(assets: &Assets) -> Result<Self, String> {
        Self::from_tree(&assets.layout(LAYOUT), &assets.profile, HireablesLayout::load(assets)?)
    }

    pub fn from_tree(tree: &Value, profile: &Profile, frame: HireablesLayout) -> Result<Self, String> {
        let root = WidgetNode::from_value(tree).map_err(|e| format!("{LAYOUT}: {e}"))?;
        let f = root.resolved_fields(profile).unwrap_or(Value::Null);
        let gold = jsonc::color_of(f.get("allyPlayerFontColor"));
        let name_style = frame.name.as_ref().map(|n| Style { color: gold.unwrap_or(n.style.color), ..n.style });
        Ok(Self { tooltip_offset: jsonc::xy_of(f.get("tooltipOffset")), name_style, frame })
    }
}

/// The hireling tooltip's text as the classic client builds it (module note): `hireiconinfo2` with the key, the
/// `newline` string, `hireiconinfo1`.
pub fn tip_text(strings: &dyn Fn(&str) -> Option<String>, key: &str) -> Option<String> {
    let open = strings("hireiconinfo2")?.replacen("%s", key, 1);
    let heal = strings("hireiconinfo1")?;
    Some(format!("{open}\n{heal}"))
}

/// The label of the Mercenary Screen key: the first bound input, else the second, else `KeyNone`.
pub fn key_label(bound: [Option<Input>; 2], strings: &dyn Fn(&str) -> Option<String>) -> String {
    match bound[0].or(bound[1]) {
        Some(i) => i.name_key().resolve(strings),
        None => strings("KeyNone").unwrap_or_else(|| "None".into()),
    }
}

/// The hover timer's verdict for this frame (module note): Some(start) while over the portrait, and whether the
/// tooltip shows.
pub fn hover_step(since: Option<Instant>, over: bool, now: Instant, delay_ms: f32) -> (Option<Instant>, bool) {
    if !over {
        return (None, false);
    }
    let start = since.unwrap_or(now);
    (Some(start), now.duration_since(start) >= Duration::from_secs_f32(delay_ms.max(0.) / 1000.))
}

/// What a press on the hireling portrait does (module note).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PortraitPress {
    /// The item in the hand to the hireling: 0x61 0.
    Give,
    /// Open the Mercenary Screen.
    OpenInventory,
}

/// The classic portrait press rule (module note) for a pointer over the icon since `since`: `left` / `right` the
/// buttons pressed this frame, `hand` an item on the server's cursor, `panel_open` the Mercenary Screen.
pub fn press_rule(since: Instant, now: Instant, left: bool, right: bool, hand: bool, expansion: bool, panel_open: bool) -> Option<PortraitPress> {
    if !expansion {
        return None;
    }
    if left && hand {
        return Some(PortraitPress::Give);
    }
    (right && !panel_open && now.duration_since(since) >= Duration::from_millis(PRESS_HOLD_MS)).then_some(PortraitPress::OpenInventory)
}

/// One frame of the press timer (module note): `since` the last frame's start, `over` the pointer over the icon this
/// frame. Returns the next start (none off the icon, restarted by a right press) and the press.
#[allow(clippy::too_many_arguments)]
pub fn press_frame(since: Option<Instant>, over: bool, now: Instant, left: bool, right: bool, hand: bool, expansion: bool, panel_open: bool) -> (Option<Instant>, Option<PortraitPress>) {
    if !over {
        return (None, None);
    }
    let start = since.unwrap_or(now);
    (Some(if right { now } else { start }), press_rule(start, now, left, right, hand, expansion, panel_open))
}

/// The window's state: the layout (first frame) and the hover timers.
#[derive(Default)]
pub struct Allies {
    layout: OnceLock<Option<AllyLayout>>,
    hover_since: Cell<Option<Instant>>,
    /// Since when the pointer is over the hireling icon, whatever the hand holds (the press timer).
    press_since: Cell<Option<Instant>>,
}

impl Allies {
    fn layout(&self, assets: &Assets) -> Option<&AllyLayout> {
        self.layout
            .get_or_init(|| AllyLayout::load(assets).map_err(|e| eprintln!("d2r-client: ally portraits: layout not read ({e})")).ok())
            .as_ref()
    }

    /// Draws the player entries (presentation window, clientui HOOK, beside the hireling frame). Returns the drawn
    /// rectangles and the number of entries drawn.
    pub fn draw(&self, u: &mut Ui<'_>, allies: &[AllyEntry]) -> (Vec<Rect>, usize) {
        if allies.is_empty() {
            return (Vec::new(), 0);
        }
        let Some(l) = self.layout(u.assets) else { return (Vec::new(), 0) };
        draw_allies(u, l, allies)
    }

    /// The hireling portrait tooltip (presentation window, clientui HOOK, after the frame's occlusion): `portrait`
    /// is the drawn hireling icon, `bound` the Mercenary Screen keys, `covered` the panels drawn above, `blocked` an
    /// item in the hand or a blocked pointer. Returns the drawn box.
    pub fn hireling_tip(&self, u: &mut Ui<'_>, portrait: Option<Rect>, bound: [Option<Input>; 2], covered: &[Rect], blocked: bool, now: Instant) -> Option<Rect> {
        let cursor = u.input.cursor;
        let over = super::switch_on(TIP_ENV)
            && !blocked
            && !u.pointer_blocked()
            && portrait.is_some_and(|r| r.contains(cursor))
            && !covered.iter().any(|r| r.contains(cursor));
        let l = self.layout(u.assets)?;
        let delay = l.frame.tooltip_delay_ms.unwrap_or(TIP_DELAY_MS);
        let (since, show) = hover_step(self.hover_since.get(), over, now, delay);
        self.hover_since.set(since);
        if !show {
            return None;
        }
        let strings = |k: &str| super::pets::name_of(&u.assets.strings, k);
        let text = tip_text(&strings, &key_label(bound, &strings))?;
        let p = portrait?;
        let bottom_left = [p.x + u.px(l.tooltip_offset[0]), p.y + u.px(l.tooltip_offset[1])];
        let look = Look::from_assets(u.assets);
        Some(draw_tip(u, &look, bottom_left, &text))
    }

    /// The hireling portrait presses (presentation window, clientui HOOK, beside the tooltip): `portrait` the drawn
    /// hireling icon, `covered` the panels drawn above, `blocked` a modal, `right` this frame's right press, `hand` an
    /// item on the server's cursor, `expansion` the confirmed Expansion flag, `panel_open` the Mercenary Screen.
    #[allow(clippy::too_many_arguments)]
    pub fn portrait_press(&self, u: &Ui<'_>, portrait: Option<Rect>, covered: &[Rect], blocked: bool, right: bool, hand: bool, expansion: bool, panel_open: bool, now: Instant) -> Option<PortraitPress> {
        let cursor = u.input.cursor;
        let over = super::switch_on(PRESS_ENV)
            && !blocked
            && !u.pointer_blocked()
            && portrait.is_some_and(|r| r.contains(cursor))
            && !covered.iter().any(|r| r.contains(cursor));
        let (next, press) = press_frame(self.press_since.get(), over, now, u.input.pressed, right, hand, expansion, panel_open);
        self.press_since.set(next);
        press
    }
}

/// Draws the player entries with layout `l` at first-set indices 0.. (module note). Missing art leaves no gap.
pub fn draw_allies(u: &mut Ui<'_>, l: &AllyLayout, allies: &[AllyEntry]) -> (Vec<Rect>, usize) {
    let mut drawn = Vec::new();
    let portrait_a = l.frame.opacities()[0];
    let scale = u.scale;
    let mut index = 0;
    for a in allies {
        let Some(sheet) = u.sheet(&icon_sheet(&a.icon)) else { continue };
        let o = l.frame.entry_origin(index, |off| u.anchored([0., 0.], off));
        index += 1;
        let size = [sheet.frame_w as f32 * scale, sheet.h as f32 * scale];
        let portrait = Rect::new(o[0], o[1], size[0], size[1]);
        u.image_in(&sheet, 0, portrait, [1., 1., 1., portrait_a]);
        drawn.push(portrait);
        drawn.extend(a.life_percent.and_then(|p| super::pets::draw_bar(u, &l.frame, o, p)));
        if let (Some(n), Some(style), false) = (l.frame.name.as_ref(), l.name_style.as_ref(), a.name.is_empty()) {
            let at = [o[0] + n.anchor[0] * size[0], o[1] + n.anchor[1] * size[1]];
            drawn.extend(u.text_bounds(&a.name, style, Rect::new(at[0], at[1], 0., 0.)));
        }
    }
    (drawn, index)
}

/// The box of `size` with its bottom-left at `bottom_left`, kept inside an output of `screen` (all output pixels).
pub fn tip_box(bottom_left: [f32; 2], size: [f32; 2], screen: [f32; 2]) -> Rect {
    let [bw, bh] = size;
    let x = bottom_left[0].clamp(0., (screen[0] - bw).max(0.));
    let y = (bottom_left[1] - bh).clamp(0., (screen[1] - bh).max(0.));
    Rect::new(x, y, bw, bh)
}

/// The tooltip box with its bottom-left at `bottom_left` (module note), the installed `TooltipStyle`, rows reversed
/// as the style's `newlineHandling` does; kept inside the output.
pub fn draw_tip(u: &mut Ui<'_>, look: &Look, bottom_left: [f32; 2], text: &str) -> Rect {
    let rows: Vec<&str> = text.split('\n').rev().collect();
    let st = look.font.align(HAlign::Left, VAlign::Center);
    let widths: Vec<f32> = rows.iter().map(|r| u.text_width(r, &st)).collect();
    let text_w = widths.iter().copied().fold(0f32, f32::max);
    let line_h = u.line_h(&look.font);
    let [pl, pt, pr, pb] = look.padding.map(|p| u.px(p));
    let (bw, bh) = (text_w + pl + pr, line_h * rows.len() as f32 + pt + pb);
    let b = tip_box(bottom_left, [bw, bh], [u.w, u.h]);
    u.top.rect(b, look.background);
    let color = look.color(Tint::Default);
    let s = u.scale;
    for (i, (row, w)) in rows.iter().zip(&widths).enumerate() {
        let x = b.x + pl + (text_w - w) * 0.5;
        let y = b.y + pt + line_h * i as f32;
        u.fonts.draw(&mut u.top, row, &Style { color, ..st }, Rect::new(x, y, w + 1., line_h), s);
    }
    b
}

/// AUTHORED players for the offline preview and the GPU dump (not game data): a Paladin at full life, a Sorceress at
/// 40 % and a Barbarian without a 0x7F percentage yet (no bar).
pub fn ref_allies() -> Vec<AllyEntry> {
    [(3u8, "Lumen", Some(100u16)), (1, "Vexa", Some(40)), (4, "Grommash", None)]
        .into_iter()
        .enumerate()
        .map(|(i, (class, name, life))| AllyEntry { player: 700 + i as u32, icon: class_icon(class).unwrap_or_default().to_string(), name: name.into(), life_percent: life })
        .collect()
}

/// The offline preview's players: [`ref_allies`] with `D2R_CLIENT_OFFLINE_PETS=1`, else none.
pub fn offline_sample() -> Vec<AllyEntry> {
    let on = std::env::var(super::pets::OFFLINE_ENV).is_ok_and(|v| !v.is_empty() && v != "0");
    if on && enabled() {
        ref_allies()
    } else {
        Vec::new()
    }
}
