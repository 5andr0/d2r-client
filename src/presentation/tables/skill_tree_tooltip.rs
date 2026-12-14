//! Skill Tree UI strings, composed from installed keys and already-qualified display facts.

use std::collections::HashMap;
use std::borrow::Cow;

use d2r_game::skills::Tsv;
use super::super::skill_hover_damage::SkillHoverDamageRow;
use d2r_ui::draw::Rect;
use d2r_ui::item_tooltip::{self, Line, Look, Tint};
use d2r_ui::skill_tree_panel::SkillHover;
use d2r_ui::text::Style;
use d2r_ui::ui::Ui;

#[derive(Debug)]
struct SkillKeys {
    title: String,
    description: String,
}

#[derive(Debug, Default)]
pub struct SkillTooltipText {
    by_skill: HashMap<u16, SkillKeys>,
    strings: HashMap<String, String>,
}

impl SkillTooltipText {
    pub(super) fn read_keys(&mut self, skills: &Tsv, desc: &Tsv) {
        let by_name: HashMap<_, _> = desc.rows.iter()
            .filter_map(|row| {
                let key = desc.get(row, "skilldesc");
                (!key.is_empty()).then_some((key, row))
            })
            .collect();
        self.by_skill = skills.rows.iter()
            .filter_map(|row| {
                let id = skills.get(row, "*Id").parse::<u16>().ok()?;
                let desc_row = by_name.get(skills.get(row, "skilldesc"))?;
                let title = desc.get(desc_row, "str name");
                if title.is_empty() {
                    return None;
                }
                Some((id, SkillKeys { title: title.to_owned(), description: desc.get(desc_row, "str long").to_owned() }))
            })
            .collect();
    }

    pub(super) fn set_strings(&mut self, strings: HashMap<String, String>) {
        self.strings = strings;
    }

    fn text(&self, key: &str) -> Option<&str> {
        self.strings.get(key.trim_start_matches('@')).map(String::as_str).filter(|s| !s.trim().is_empty())
    }

    fn lines(&self, skill: u16, damage: Option<SkillHoverDamageRow<'_>>) -> Option<Vec<Cow<'_, str>>> {
        let keys = self.by_skill.get(&skill)?;
        let mut result = vec![Cow::Borrowed(self.text(&keys.title)?)];
        if let Some(text) = self.text(&keys.description) {
            result.push(Cow::Borrowed(text));
        }
        if let Some(damage) = damage
            && let Some(template) = self.text(damage.key)
            && let Some(line) = range_text(template, damage.bounds)
        {
            result.push(Cow::Owned(line));
        }
        Some(result)
    }

    pub fn draw(
        &self,
        ui: &mut Ui<'_>,
        target: SkillHover,
        damage: Option<SkillHoverDamageRow<'_>>,
    ) -> Option<Rect> {
        let text = self.lines(target.skill_id, damage)?;
        let mut look = Look::from_assets(ui.assets);
        let width = ui.w - ui.px(look.padding[0] + look.padding[2]);
        let height = ui.h - ui.px(look.padding[1] + look.padding[3]);
        if width <= 0. || height <= 0. {
            return None;
        }
        let paragraphs = text.iter().flat_map(|t| t.split('\n'));
        let longest_word = paragraphs.clone().flat_map(str::split_whitespace)
            .map(|w| ui.text_width(w, &look.font)).fold(0f32, f32::max);
        if longest_word > width {
            look.font.size *= width / longest_word;
        }
        // Keep complete authored lines and their order. Pass each row separately to the
        // standard box painter, whose multiline input convention is for bottom-up builders.
        let mut rows = fit_rows(ui, &look.font, width, paragraphs.clone());
        let text_height = ui.line_h(&look.font) * rows.len() as f32;
        if text_height > height {
            look.font.size *= height / text_height;
            rows = fit_rows(ui, &look.font, width, paragraphs);
        }
        item_tooltip::draw(ui, &look, target.icon, &rows)
    }
}

fn range_text(template: &str, [min, max]: [u32; 2]) -> Option<String> {
    if min > max {
        return None;
    }
    // The supported installed range rows have two signed integer slots and a literal separator.
    let mut pieces = template.split("%d");
    let [left, between, right] = [pieces.next()?, pieces.next()?, pieces.next()?];
    if pieces.next().is_some() || [left, between, right].iter().any(|piece| piece.contains('%')) {
        return None;
    }
    Some(item_tooltip::fill(template, &[i64::from(min), i64::from(max)]))
}

fn fit_rows<'a>(ui: &Ui<'_>, style: &Style, width: f32, paragraphs: impl Iterator<Item = &'a str>) -> Vec<Line<'a>> {
    let mut rows = Vec::new();
    for line in paragraphs {
        if ui.text_width(line, style) <= width {
            rows.push(Line::new(line, Tint::Default));
            continue;
        }
        let mut pending = String::new();
        for word in line.split_whitespace() {
            let joined = if pending.is_empty() { word.to_owned() } else { format!("{pending} {word}") };
            if !pending.is_empty() && ui.text_width(&joined, style) > width {
                rows.push(Line::new(std::mem::replace(&mut pending, word.to_owned()), Tint::Default));
            } else {
                pending = joined;
            }
        }
        if !pending.is_empty() {
            rows.push(Line::new(pending, Tint::Default));
        }
    }
    rows
}

#[cfg(test)]
mod tests;
