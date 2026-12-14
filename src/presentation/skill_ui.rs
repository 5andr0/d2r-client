//! Draws the skill tooltips (Skill Tree node, skill bar picker tile), the weapon swap tab hover text and
//! picks the weapon swap cue. The lines come from `super::skill_desc`; this module only lays them out.
//!
//! Host (window, skillui HOOK lines):
//! - [`tree_tip`] for the tree's painted hover target (falls back to the older title / description tooltip only
//!   while the snapshot has no confirmed inputs, e.g. the offline preview);
//! - [`picker_tip`] after the skill picker draw (its `PickResult::hovered_tile`);
//! - [`swap_tip`] for `InventoryPanel::hovered_swap_tab`;
//! - [`SwapCue::frame`] once per frame with the snapshot's confirmed weapon set: its sound name joins the frame's UI
//!   sounds (`crate::ui_sounds`).
//!
//! Unusable skills have red tooltips ([`tip_rows`]). HUD buttons check town restrictions and requirements
//! (`crate::ui::skill_use::Rule::unusable`). The picker checks only requirements
//! (`Rule::requirements_only`). It is unclear whether D2R counts missing mana in the picker.
//!
//! - Centre the shared item description box above the hovered swap tab or picker tile, inside the screen.
//!   Centre the tree tooltip on the hovered icon and extend it downward. Its top is assumed to follow the pointer.
//! - Compose the swap text from keybinds.json `Cfgswapweapons` ("Swap Weapons") and ui.json `minipanelspecial`
//!   (" (%s)") with the bound key name. These keys are tentative because the tabs have no tooltip field.
//! - Swap cue: installed sounds.txt row `cursor_swap_weapon_hd` (`sfx/cursor-ui_hd`,
//!   `cursor\cursor_swap_weapon_hd.flac`); played once when the server-confirmed weapon set changes (never on the
//!   join's first set). The cue and timing are tentative. There is no swap animation mode in plrmode.txt.

use d2r_ui::draw::Rect;
use d2r_ui::inventory::WeaponSet;
use d2r_ui::item_tooltip::{self, Line, Look, Tint};
use d2r_ui::playtest_hud::PickResult;
use d2r_ui::skill_tree_panel::SkillHover;
use d2r_ui::text::Style;
use d2r_ui::ui::Ui;

use super::skill_desc::{SkillDescTable, TipKind, TipLine};
use super::{SkillsView, Snapshot};

pub(super) const SWAP_SOUND: &str = "cursor_swap_weapon_hd";

/// Skill Tree node tooltip. Requires confirmed inputs and an installed description.
pub fn tree_tip(ui: &mut Ui<'_>, table: &SkillDescTable, snapshot: &Snapshot, target: SkillHover) -> Option<Rect> {
    let inputs = snapshot.skills.as_deref()?.desc_inputs.as_ref()?;
    let lines = table.lines(inputs, target.skill_id, TipKind::Tree)?;
    // Extend the box down over the panel and HUD. Assume its top follows the pointer inside the icon
    // and falls back to the icon centre outside it.
    let icon = target.icon;
    let [cx, cy] = ui.input.cursor;
    let inside = cx >= icon.x && cx <= icon.x + icon.w && cy >= icon.y && cy <= icon.y + icon.h;
    let top = if inside { cy } else { icon.y + icon.h * 0.5 };
    draw_lines(ui, icon, Some(top), &lines, false)
}

/// The tooltip kind of a picker tile: an item-owned (charged) skill or a book / scroll quantity skill is an item
/// tooltip, the character's own skill the skill bar tooltip.
pub(super) fn picker_kind(view: &SkillsView, id: u16, source: Option<u32>) -> TipKind {
    match view.selectable.iter().find(|s| s.id == id && s.source == source) {
        Some(s) if s.source.is_some() || s.quantity.is_some() => TipKind::Item { rank: s.charge_rank, quantity: s.quantity },
        _ => TipKind::Bar,
    }
}

/// Picker tile tooltip. A true `red` means the skill cannot be used.
pub fn picker_tip(ui: &mut Ui<'_>, table: &SkillDescTable, snapshot: &Snapshot, pick: &PickResult, red: bool) -> Option<Rect> {
    let ((id, source), anchor) = (pick.hovered?, pick.hovered_tile?);
    let view = snapshot.skills.as_deref()?;
    let kind = picker_kind(view, id, source);
    let fallback = Default::default();
    let inputs = match (view.desc_inputs.as_ref(), kind) {
        (Some(inputs), _) => inputs,
        (None, TipKind::Item { .. }) => &fallback,
        (None, _) => return None,
    };
    let lines = table.lines(inputs, id, kind)?;
    draw_lines(ui, anchor, None, &lines, red)
}

/// Hovering either skill button shows the confirmed skill for that hand (`id` and item source).
/// The tooltip uses the picker tile's lines and sits just above the button. Placement is tentative.
/// A true `red` means the skill cannot be used here.
pub fn button_tip(ui: &mut Ui<'_>, table: &SkillDescTable, snapshot: &Snapshot, id: u16, source: Option<u32>, anchor: Rect, red: bool) -> Option<Rect> {
    let pick = PickResult { hovered: Some((id, source)), hovered_tile: Some(anchor), ..Default::default() };
    picker_tip(ui, table, snapshot, &pick, red)
}

/// Weapon swap tab tooltip. Omit the binding when `key` is absent.
pub fn swap_tip(ui: &mut Ui<'_>, anchor: Rect, key: Option<&str>) -> Option<Rect> {
    let text = swap_text(&|k| ui.assets.strings.get(k).cloned(), key)?;
    let look = Look::from_assets(ui.assets);
    item_tooltip::draw(ui, &look, anchor, &[Line::new(text, Tint::Default)])
}

pub(super) fn swap_text(strings: &dyn Fn(&str) -> Option<String>, key: Option<&str>) -> Option<String> {
    let name = strings("Cfgswapweapons")?;
    Some(match (key.filter(|k| !k.trim().is_empty()), strings("minipanelspecial")) {
        (Some(key), Some(suffix)) => format!("{name}{}", suffix.replacen("%s", key, 1)),
        _ => name,
    })
}

/// The confirmed weapon set of the previous frame, for the swap cue.
#[derive(Debug, Default)]
pub struct SwapCue {
    last: Option<WeaponSet>,
}

impl SwapCue {
    /// The cue of this frame: the sounds.txt name when the confirmed set changed from one known set to the other.
    pub fn frame(&mut self, now: Option<WeaponSet>) -> Option<&'static str> {
        let changed = matches!((self.last, now), (Some(a), Some(b)) if a != b);
        self.last = now;
        changed.then_some(SWAP_SOUND)
    }

    /// The set of the previous frame.
    pub(crate) fn last(&self) -> Option<WeaponSet> {
        self.last
    }
}

/// The rows' text colours: every row red for an unusable skill (module note), else each row's own.
pub(crate) fn tip_rows(lines: &[TipLine], red: bool) -> Vec<TipLine> {
    lines.iter().map(|l| TipLine { tint: if red { Tint::Red } else { l.tint }, ..l.clone() }).collect()
}

/// Lays out tooltip rows: wraps over-wide rows at spaces, shrinks the font only when one word or the whole box does
/// not fit the screen, and paints the shared description box centred on `anchor`: above it, or with its top at `top`.
fn draw_lines(ui: &mut Ui<'_>, anchor: Rect, top: Option<f32>, lines: &[TipLine], red: bool) -> Option<Rect> {
    let lines = &tip_rows(lines, red)[..];
    let mut look = Look::from_assets(ui.assets);
    let width = ui.w - ui.px(look.padding[0] + look.padding[2]);
    let height = ui.h - ui.px(look.padding[1] + look.padding[3]);
    if width <= 0. || height <= 0. || lines.is_empty() {
        return None;
    }
    let longest_word = lines.iter().flat_map(|l| l.text.split_whitespace())
        .map(|w| ui.text_width(w, &look.font)).fold(0f32, f32::max);
    if longest_word > width {
        look.font.size *= width / longest_word;
    }
    let mut rows = fit_rows(ui, &look.font, width, lines);
    // The box's line pitch (cinema font rule): FreeType's face height at the integer output em.
    let text_height = ui.line_h(&look.font) * rows.len() as f32;
    if text_height > height {
        look.font.size *= height / text_height;
        rows = fit_rows(ui, &look.font, width, lines);
    }
    let anchor = match top {
        // `item_tooltip::place` puts the box bottom on the anchor top: an anchor one box height below `top`.
        Some(top) => {
            let box_h = ui.line_h(&look.font) * rows.len() as f32 + ui.px(look.padding[1]) + ui.px(look.padding[3]);
            Rect::new(anchor.x, top + box_h, anchor.w, 0.)
        }
        None => anchor,
    };
    item_tooltip::draw(ui, &look, anchor, &rows)
}

fn fit_rows(ui: &Ui<'_>, style: &Style, width: f32, lines: &[TipLine]) -> Vec<Line<'static>> {
    let mut rows = Vec::new();
    for line in lines {
        if ui.text_width(&line.text, style) <= width {
            rows.push(Line::new(line.text.clone(), line.tint));
            continue;
        }
        let mut pending = String::new();
        for word in line.text.split_whitespace() {
            let joined = if pending.is_empty() { word.to_owned() } else { format!("{pending} {word}") };
            if !pending.is_empty() && ui.text_width(&joined, style) > width {
                rows.push(Line::new(std::mem::replace(&mut pending, word.to_owned()), line.tint));
            } else {
                pending = joined;
            }
        }
        if !pending.is_empty() {
            rows.push(Line::new(pending, line.tint));
        }
    }
    rows
}

#[cfg(test)]
mod gpu_dump;

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    #[test]
    fn swap_text_matches_ref_24() {
        let strings: HashMap<&str, &str> = [("Cfgswapweapons", "Swap Weapons"), ("minipanelspecial", " (%s)")].into();
        let get = |k: &str| strings.get(k).map(|s| s.to_string());
        assert_eq!(swap_text(&get, Some("Q")).as_deref(), Some("Swap Weapons (Q)"));
        assert_eq!(swap_text(&get, None).as_deref(), Some("Swap Weapons"));
        assert_eq!(swap_text(&|_| None, Some("Q")), None);
    }

    #[test]
    fn swap_cue_plays_on_confirmed_changes_only() {
        let mut cue = SwapCue::default();
        assert_eq!(cue.frame(None), None);
        assert_eq!(cue.frame(Some(WeaponSet::One)), None, "the join's first set is silent");
        assert_eq!(cue.frame(Some(WeaponSet::One)), None);
        assert_eq!(cue.frame(Some(WeaponSet::Two)), Some(SWAP_SOUND));
        assert_eq!(cue.frame(None), None);
        assert_eq!(cue.frame(Some(WeaponSet::One)), None, "a snapshot gap does not count as a change");
    }

    #[test]
    fn picker_kind_by_owner_and_quantity() {
        use super::super::SelectableSkill;
        let view = SkillsView {
            selectable: vec![
                SelectableSkill { id: 59, quantity: None, source: None, charge_rank: None },
                SelectableSkill { id: 218, quantity: Some(2), source: None, charge_rank: None },
                SelectableSkill { id: 54, quantity: Some(30), source: Some(0x44), charge_rank: Some(7) },
            ],
            ..Default::default()
        };
        assert_eq!(picker_kind(&view, 59, None), TipKind::Bar);
        assert_eq!(picker_kind(&view, 218, None), TipKind::Item { rank: None, quantity: Some(2) });
        assert_eq!(picker_kind(&view, 54, Some(0x44)), TipKind::Item { rank: Some(7), quantity: Some(30) });
    }
}
