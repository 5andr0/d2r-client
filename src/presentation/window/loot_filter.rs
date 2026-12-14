//! Pause owns input. Only committed changes to the live settings invalidate ground labels.
mod catalog;
mod editor;
#[cfg(test)]
mod draw_tests;
#[cfg(d2r_private_overlay)]
include!(concat!(env!("CARGO_MANIFEST_DIR"), "/.workspace/private/src/presentation/window/loot_filter/_hook_loot_filter.rs"));

use crate::loot::{
    native::{Profile, Rule},
    store::{self, Settings},
};
use d2r_ui::{
    draw::Rect,
    style,
    text::{HAlign, Style, VAlign},
    ui::{id, Frames, Ui},
};

#[derive(Default)]
pub(super) struct Panel {
    open: bool,
    mode: Mode,
    status: String,
    dirty: bool,
}

#[derive(Default)]
enum Mode {
    #[default]
    List,
    Profiles {
        field: Rect,
    },
    Menu {
        rule: Option<usize>,
        at: [f32; 2],
    },
    CopyRule {
        source: usize,
        target: usize,
        expanded: bool,
    },
    Prompt {
        action: Action,
        name: String,
        submit: bool,
        error: String,
    },
    Edit {
        index: Option<usize>,
        editor: Box<editor::Editor>,
        error: String,
    },
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Action {
    NewProfile,
    RenameProfile,
    DeleteProfile,
    Rename(usize),
    Delete(usize),
    Import,
    Reload,
}

impl Action {
    fn takes_name(self) -> bool {
        matches!(self, Self::NewProfile | Self::RenameProfile | Self::Rename(_))
    }

    fn title(self) -> &'static str {
        match self {
            Self::NewProfile => "@NewProfileTitle",
            Self::RenameProfile => "@RenameProfileTitle",
            Self::DeleteProfile => "@DeleteProfileTitle",
            Self::Rename(_) => "@LootFilterRenameRuleTitle",
            Self::Delete(_) => "@LootFilterDeleteRuleTitle",
            Self::Import => "@ImportProfileTitle",
            Self::Reload => "Reload",
        }
    }
}

impl Panel {
    pub(super) fn is_open(&self) -> bool {
        self.open
    }

    pub(super) fn open(&mut self) {
        self.open = true;
        self.mode = Mode::List;
    }

    pub(super) fn close(&mut self) {
        // Escape backs out of a child without applying a partial edit.
        if matches!(self.mode, Mode::List) {
            self.open = false;
        }
        self.mode = Mode::List;
    }

    /// The pause menu went away: discard any child dialog and close in one step.
    pub(super) fn dismiss(&mut self) {
        self.mode = Mode::List;
        self.open = false;
    }

    pub(super) fn text(&mut self, text: &str) {
        if !self.open {
            return;
        }
        match &mut self.mode {
            Mode::Edit { editor, .. } => editor.text(text),
            Mode::Prompt { action, name, submit, error } if action.takes_name() => {
                let limit = if matches!(action, Action::Rename(_)) { 32 } else { 14 };
                for ch in text.chars() {
                    match ch {
                        '\u{8}' => {
                            if name.pop().is_some() {
                                error.clear();
                            }
                        }
                        '\n' | '\r' => {
                            *submit = true;
                            break;
                        }
                        _ if !ch.is_control() && name.chars().count() < limit => {
                            name.push(ch);
                            error.clear();
                        }
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    }

    fn prompt(&mut self, action: Action, profile: &Profile) {
        let name = match action {
            Action::RenameProfile | Action::DeleteProfile => profile.name.clone(),
            Action::Rename(i) | Action::Delete(i) => profile.rules[i].name.clone(),
            _ => String::new(),
        };
        self.mode = Mode::Prompt {
            action,
            name,
            submit: false,
            error: String::new(),
        };
    }

    // Validation belongs to the draft. Closing it must leave the last save result intact.
    fn reject(&mut self, message: String) -> bool {
        match &mut self.mode {
            Mode::Prompt { error, .. } | Mode::Edit { error, .. } => *error = message,
            _ => self.status = message,
        }
        false
    }

    fn saved(&mut self, result: Result<(), String>) {
        self.status = match result {
            Ok(()) => {
                self.dirty = false;
                "Saved".to_owned()
            }
            Err(error) => error,
        };
    }

    fn changed(&mut self, changed: bool) -> bool {
        if changed {
            self.dirty = true;
            self.status.clear();
        }
        changed
    }

    // Validate the entire candidate (including aggregate limits) before publishing it.
    fn replace(&mut self, settings: &mut Settings, candidate: Result<Profile, String>) -> bool {
        match candidate.and_then(|p| p.encode().map(|_| p)) {
            Ok(p) => {
                self.mode = Mode::List;
                let changed = settings.native != p;
                settings.native = p;
                self.changed(changed)
            }
            Err(error) => self.reject(error),
        }
    }

    fn reload(&mut self, settings: &mut Settings, loaded: Result<Settings, String>) -> bool {
        match loaded {
            Ok(next) => {
                let changed = next.native != settings.native
                    || next.enabled != settings.enabled
                    || next.advanced_enabled != settings.advanced_enabled
                    || next.advanced != settings.advanced
                    || next.plugin != settings.plugin;
                *settings = next;
                self.dirty = false;
                self.status = "Reloaded".into();
                changed
            }
            Err(error) => {
                self.status = error;
                false
            }
        }
    }

    fn switch(&mut self, settings: &mut Settings, i: usize) -> bool {
        let Some(other) = settings.profiles.get_mut(i) else {
            return false;
        };
        if *other == settings.native {
            return false;
        }
        std::mem::swap(other, &mut settings.native);
        self.changed(true)
    }

    fn add_profile(&mut self, s: &mut Settings, candidate: Result<Profile, String>) -> bool {
        let candidate = candidate.and_then(|mut p| {
            // Like the name prompts: a blank-looking import or "Gear " beside
            // "Gear" would show indistinguishable selector entries.
            if p.name.trim().len() != p.name.len() {
                p.name = p.name.trim().to_owned();
            }
            if p.name.is_empty() {
                p.name = "Imported".into();
            }
            if duplicate(s, &p.name) || s.native.name.eq_ignore_ascii_case(&p.name) {
                return Err("Profile name already exists".into());
            }
            Ok(p)
        });
        let previous = s.native.clone();
        let changed = self.replace(s, candidate);
        if changed && previous != Profile::default() {
            s.profiles.push(previous);
        }
        changed
    }

    fn apply(&mut self, settings: &mut Settings, action: Action, name: &str) -> bool {
        let name = name.trim();
        if action.takes_name() && name.is_empty() {
            return self.reject("Enter a name".into());
        }
        let mut p = settings.native.clone();
        match action {
            Action::NewProfile => {
                return self.add_profile(
                    settings,
                    Ok(Profile {
                        name: name.into(),
                        ..Default::default()
                    }),
                )
            }
            Action::RenameProfile if duplicate(settings, name) => {
                return self.reject("Profile name already exists".into());
            }
            Action::RenameProfile => p.name = name.into(),
            Action::DeleteProfile => {
                self.mode = Mode::List;
                let alternate = settings.profiles.pop();
                let removed = alternate.is_some();
                let next = alternate.unwrap_or_default();
                let changed = settings.native != next;
                settings.native = next;
                self.changed(removed || changed);
                return changed;
            }
            Action::Rename(i) => p.rules[i].name = name.into(),
            Action::Delete(i) => {
                p.rules.remove(i);
            }
            Action::Import => {
                self.mode = Mode::List;
                return self.add_profile(settings, store::paste_profile());
            }
            Action::Reload => {
                self.mode = Mode::List;
                return self.reload(settings, store::load());
            }
        }
        self.replace(settings, Ok(p))
    }

    fn put_rule(&mut self, settings: &mut Settings, index: Option<usize>, rule: Rule) -> bool {
        let mut p = settings.native.clone();
        if let Some(i) = index {
            p.rules[i] = rule;
        } else {
            p.rules.push(rule);
        }
        self.replace(settings, Ok(p))
    }

    fn edit(&mut self, index: Option<usize>, rule: Rule) {
        self.mode = Mode::Edit {
            index,
            editor: Box::new(editor::Editor::new(rule)),
            error: String::new(),
        };
    }

    pub(super) fn draw(&mut self, ui: &mut Ui<'_>, settings: &mut Settings) -> bool {
        if !self.open {
            return false;
        }
        if let Mode::Edit { index, editor, error } = &mut self.mode {
            let index = *index;
            let result = editor.draw(ui);
            if editor.cancelled() {
                self.mode = Mode::List;
                return false;
            }
            if let Some(rule) = result {
                // Only a validated replacement closes the editor.
                return self.put_rule(settings, index, rule);
            }
            if !error.is_empty() {
                // The tab art can extend below its 92-unit interaction rect.
                // Keep feedback between the tabs and the clipped tree at y=680.
                let [x, tabs] = ui.anchored([0.5, 0.], [-835., 279. + 259.]);
                let y = tabs + ui.sheet_px(r"PANEL\Loot_Filter\Tab_main_2")[1].max(ui.px(92.));
                let area = Rect::new(x, y, ui.px(1670.), ui.px(680.) - y);
                let font = style::named(ui.assets, "StyleLFButtonText").align(HAlign::Center, VAlign::Center);
                label(ui, area, error, font);
            }
            return false;
        }
        let modal = !matches!(self.mode, Mode::List);
        let mut changed = ui.with_pointer_blocked(modal, |ui| self.list(ui, settings));
        // A release which opened a menu cannot also select its first entry.
        if modal {
            match &mut self.mode {
                Mode::Profiles { field } => {
                    let field = *field;
                    if let Some(choice) = profile_list(ui, field, settings) {
                        self.mode = Mode::List;
                        if let Some(i) = choice.and_then(|row| row.checked_sub(1)) {
                            changed |= self.switch(settings, i);
                            ui.st.scroll.remove(&id(&["loot/rules"]));
                        }
                    }
                }
                Mode::CopyRule { source, target, expanded } => {
                    let source = *source;
                    match copy_dialog(ui, settings, source, target, expanded) {
                        Some(true) => {
                            let target = *target;
                            self.mode = Mode::List;
                            changed |= self.copy_rule(settings, source, target);
                        }
                        Some(false) => self.mode = Mode::List,
                        None => {}
                    }
                }
                Mode::Menu { rule, at } => {
                    let (rule, at) = (*rule, *at);
                    changed |= self.menu(ui, settings, rule, at);
                }
                Mode::Prompt { action, name, submit, error } => {
                    let action = *action;
                    let enter = std::mem::take(submit);
                    match dialog(ui, action, name, error) {
                        Some(false) => self.mode = Mode::List,
                        click if click == Some(true) || enter => {
                            let name = name.clone();
                            changed |= self.apply(settings, action, &name);
                        }
                        _ => {}
                    }
                }
                _ => {}
            }
        }
        changed
    }

    fn menu(&mut self, ui: &mut Ui<'_>, settings: &mut Settings, rule: Option<usize>, at: [f32; 2]) -> bool {
        let labels: &[&str] = if rule.is_some() {
            &["@EditRule", "@RenameRule", "@CopyRule", "@DeleteRule"]
        } else {
            &[
                "@RenameProfile",
                "@ImportProfileTitle",
                "@ExportProfileTitle",
                "@DeleteProfileTitle",
            ]
        };
        let Some(choice) = popup(ui, at, labels) else {
            return false;
        };
        self.mode = Mode::List;
        let p = &settings.native;
        match (rule, choice) {
            (Some(i), 0) => self.edit(Some(i), p.rules[i].clone()),
            (Some(i), 1) => self.prompt(Action::Rename(i), p),
            (Some(i), 2) => {
                self.mode = Mode::CopyRule {
                    source: i,
                    target: 0,
                    expanded: false,
                };
            }
            (Some(i), 3) => self.prompt(Action::Delete(i), p),
            (None, 0) => self.prompt(Action::RenameProfile, p),
            (None, 1) => self.prompt(Action::Import, p),
            (None, 2) => {
                self.status = store::copy_profile(p)
                    .map(|_| "Profile copied to clipboard".to_owned())
                    .unwrap_or_else(|e| e);
            }
            (None, 3) => self.prompt(Action::DeleteProfile, p),
            _ => {}
        }
        false
    }

    // Row zero is the active profile. An alternate-only edit needs saving
    // but does not invalidate current ground labels or change the selection.
    fn copy_rule(&mut self, s: &mut Settings, source: usize, target: usize) -> bool {
        let rule = s.native.rules[source].clone();
        if target == 0 {
            let mut profile = s.native.clone();
            profile.rules.insert(source + 1, rule);
            return self.replace(s, Ok(profile));
        }
        let mut profile = s.profiles[target - 1].clone();
        profile.rules.push(rule);
        match profile.encode() {
            Ok(_) => {
                s.profiles[target - 1] = profile;
                self.changed(true);
            }
            Err(error) => self.status = error,
        }
        false
    }

    fn rows(&mut self, ui: &mut Ui<'_>, p: &mut Profile, view: Rect, bar: Rect) -> bool {
        let step = ui.px(130.);
        let count = p.rules.len();
        let parts = scroll_parts();
        let content = step * count as f32;
        let offset = if content > view.h {
            ui.scroll("loot/rules", &parts, view, content, bar)
        } else {
            // The profile list keeps its end buttons but has no thumb without overflow.
            // Clear any old offset when a shorter profile replaces a scrolled list.
            ui.st.scroll.remove(&id(&["loot/rules"]));
            // A hidden thumb no longer receives releases. Do not resume its drag
            // if the list grows again while the same press is still held.
            if ui.st.active == Some(id(&["loot/rules", "thumb"])) {
                ui.st.active = None;
                ui.st.grab = 0.;
            }
            let disabled = Frames::default().disabled;
            ui.image(&parts.up, disabled, [bar.x, bar.y], [1.; 4]);
            let bottom = bar.bottom() - ui.sheet_px(&parts.down)[1];
            ui.image(&parts.down, disabled, [bar.x, bottom], [1.; 4]);
            0.
        };
        let first = (offset / step) as usize;
        let mut action = None;
        let mut changed = false;
        ui.push_clip(view);
        let font = style::named(ui.assets, "StyleRuleSummaryButtonText");
        if count == 0 {
            let empty = ui.assets.text("@ProfileNoRules");
            label(ui, view, &empty, font.align(HAlign::Center, VAlign::Center));
        }
        for (i, rule) in p.rules.iter_mut().enumerate().skip(first) {
            let y = view.y + i as f32 * step - offset;
            if y >= view.bottom() {
                break;
            }
            let row = Rect::new(view.x, y, view.w, step);
            let (toggle, click) = rule_row(ui, row, i, count, rule, font);
            changed |= toggle;
            if let Some(click) = click {
                action = Some((i, click));
            }
        }
        ui.pop_clip();
        match action {
            Some((i, RowClick::Menu(at))) => self.mode = Mode::Menu { rule: Some(i), at },
            Some((i, RowClick::Edit)) => self.edit(Some(i), p.rules[i].clone()),
            Some((i, RowClick::Move(to))) => {
                changed |= move_rule(&mut p.rules, i, to);
                let top = to as f32 * step;
                ui.st
                    .scroll
                    .insert(id(&["loot/rules"]), offset.min(top).max(top + step - view.h).max(0.));
            }
            None => {}
        }
        changed
    }

    fn list(&mut self, ui: &mut Ui<'_>, s: &mut Settings) -> bool {
        // lootfilteroptionspanelhd and lootfilterprofilepanelhd use different anchors.
        let anchor = ui.anchored([0.5, 0.5], [-975., -953.]);
        let origin = ui.anchored([0.5, 0.], [-865., 279.]);
        let scale = ui.scale;
        let at = |x: f32, y: f32| [origin[0] + x * scale, origin[1] + y * scale];
        let area = |x: f32, y: f32, w: f32, h: f32| Rect::new(at(x, y)[0], at(x, y)[1], w * scale, h * scale);
        ui.fill(Rect::new(0., 0., ui.w, ui.h), [0., 0., 0., 0.7]);
        ui.window(anchor);
        let title = ui.assets.text("@LootFilter");
        ui.text(
            &title,
            &style::named(ui.assets, "StyleTitleBlock"),
            Rect::new(anchor[0], anchor[1] + ui.px(45.), ui.px(1950.), ui.px(103.)),
        );
        let font = style::named(ui.assets, "StyleLFButtonText");
        if close_button(ui, [anchor[0] + ui.px(1868.), anchor[1] + ui.px(8.)]) {
            self.close();
            return false;
        }
        ui.image("Controller/Panel/Options/Panel_Options_BG", 0, at(-30., -10.), [1.; 4]);
        let heading = ui.assets.text("@LootFilterProfile");
        let heading_style = style::named(ui.assets, "StyleSettingsTitle").align(HAlign::Left, VAlign::Center);
        let width = ui.text_width(&heading, &heading_style).min(ui.px(235.));
        label(
            ui,
            Rect::new(origin[0], origin[1], width, ui.px(100.)),
            &heading,
            heading_style,
        );
        let field = Rect::new(origin[0] + width + ui.px(15.), at(0., 20.)[1], ui.px(627.), ui.px(56.));
        if profile_field(ui, "loot/profiles", field, &s.native) {
            ui.st.scroll.remove(&id(&["loot/profile-scroll"]));
            self.mode = Mode::Profiles { field };
        }
        let x = field.right() + ui.px(15.);
        if button(ui, "options", "Chronicle_Btn_Options", [x, at(0., 16.)[1]], "", true) {
            self.mode = Mode::Menu {
                rule: None,
                at: ui.input.cursor,
            };
        }
        if button(ui, "add", "Chronicle_Btn_Add", at(1010., 16.), "", true) {
            self.prompt(Action::NewProfile, &s.native);
        }
        if button(ui, "paste", "Chronicle_Btn_Download", at(1098., 16.), "", true) {
            self.prompt(Action::Import, &s.native);
        }
        let help = ui.button(
            "loot/help",
            r"PANEL\Loot_Filter\Chronicle_Btn_Info",
            Frames {
                pressed: 0,
                hovered: 1,
                ..Default::default()
            },
            at(1660., 16.),
            "",
            &font,
            true,
            false,
            None,
        );
        if help.hovered {
            let text = ui.assets.text("@LootFilterProfileHelpTooltip");
            ui.tooltip(
                id(&["loot/tip"]),
                area(1660., 16., 70., 60.),
                &text,
                &d2r_ui::ui::TipStyle {
                    font,
                    padding: [18.; 4],
                    background: [0., 0., 0., 0.95],
                    delay_s: 0.2,
                },
            );
        }
        if let Some(divider) = ui.sheet(r"PauseMenu\Divider") {
            ui.image_in(
                &divider,
                0,
                area(0., 100., divider.frame_w as f32 * 1.05, divider.h as f32 * 1.05),
                [1.; 4],
            );
        }
        if button(ui, "new", "Btn_New_Rule", at(30., 140.), "@NewRule", true) {
            let name = ui
                .assets
                .text("@DefaultRuleName")
                .replace("%d", &s.native.rules.len().to_string());
            self.edit(
                None,
                Rule {
                    name,
                    enabled: true,
                    show: true,
                    ..Default::default()
                },
            );
        }
        let mut changed = false;
        for (x, key, value) in [(1010., "@DisableAllRules", false), (1374., "@EnableAllRules", true)] {
            if button(ui, key, "Btn_Dis_Ennable", at(x, 140.), key, !s.native.rules.is_empty()) {
                changed |= set_all(&mut s.native.rules, value);
            }
        }
        ui.image(r"Lobby\FriendsList\FriendList_Scrollbar", 0, at(1710., 255.), [1.; 4]);
        let view = area(15., 270., 1671., 1035.);
        changed |= self.rows(ui, &mut s.native, view, area(1715., 284., 26., 1010.));
        // Client settings share the unused footer below the installed list.
        for (x, key, value) in [
            (30., "loot.fltr", &mut s.enabled),
            (480., "advanced.json", &mut s.advanced_enabled),
        ] {
            changed |= check(ui, key, at(x, 1325.), value);
            label(ui, area(x + 75., 1325., 350., 60.), key, font);
        }
        self.changed(changed);
        if button(ui, "reload", "Btn_Dis_Ennable", at(1010., 1310.), "Reload", true) {
            self.prompt(Action::Reload, &s.native);
        }
        if button(ui, "save", "Btn_Dis_Ennable", at(1374., 1310.), "Save", true) {
            self.saved(store::save(s));
        }
        let prefix = if self.dirty { "Unsaved   " } else { "" };
        let status = format!("{prefix}{}", self.status);
        if !status.is_empty() {
            // The lower frame starts immediately below Save. Use the existing
            // gap between the action sprites and the first visible rule instead.
            let height = ui.sheet_px(r"PANEL\Loot_Filter\Btn_New_Rule")[1]
                .max(ui.sheet_px(r"PANEL\Loot_Filter\Btn_Dis_Ennable")[1]);
            let [x, y] = at(30., 140.);
            let top = y + height;
            let band = Rect::new(x, top, ui.px(1670.), view.y - top);
            let font = font.align(HAlign::Center, VAlign::Center);
            // Keep the most detailed message that fits at the shared label's
            // minimum size, including the dirty marker in every measurement.
            let minimum = Style { size: 20., wrap: false, ..font };
            if ui.text_width(&status, &minimum) > band.w
                && let Some(short) = [abbreviated_status, double_restore_status]
                    .into_iter()
                    .filter_map(|format_status| format_status(&self.status))
                    .map(|s| format!("{prefix}{s}"))
                    .find(|s| ui.text_width(s, &minimum) <= band.w)
            {
                label(ui, band, &short, minimum);
            } else {
                label(ui, band, &status, font);
            }
        }
        changed
    }
}

fn set_all(rules: &mut [Rule], value: bool) -> bool {
    let mut changed = false;
    for rule in rules {
        changed |= rule.enabled != value;
        rule.enabled = value;
    }
    changed
}

fn move_rule(rules: &mut [Rule], i: usize, to: usize) -> bool {
    if to >= rules.len() || rules[i] == rules[to] {
        return false;
    }
    rules.swap(i, to);
    true
}

enum RowClick {
    Menu([f32; 2]),
    Edit,
    Move(usize),
}

fn rule_row(
    ui: &mut Ui<'_>,
    row: Rect,
    i: usize,
    count: usize,
    rule: &mut Rule,
    font: Style,
) -> (bool, Option<RowClick>) {
    let scale = ui.scale;
    let at = |x: f32, y: f32| [row.x + x * scale, row.y + y * scale];
    ui.image(r"PANEL\Loot_Filter\Slot_Large_List", 0, at(0., 0.), [1.; 4]);
    for x in [250., 1311.] {
        ui.image(
            r"PANEL\Loot_Filter\Slot_Large_List_Vertical_Divider",
            0,
            at(x, 7.),
            [1.; 4],
        );
    }
    let toggle = check(ui, &format!("rule/{i}"), at(30., 30.), &mut rule.enabled);
    let kind = ui.assets.text(if rule.show { "@ShowRule" } else { "@HideRule" });
    label(
        ui,
        Rect::new(at(110., 0.)[0], row.y, ui.px(125.), ui.px(120.)),
        &kind,
        font,
    );
    let name = Rect::new(at(290., 0.)[0], row.y, ui.px(994.), ui.px(120.));
    label(ui, name, &rule.name, font);
    let mut action = ui
        .interact(id(&["loot/edit", &i.to_string()]), name, true)
        .clicked
        .then_some(RowClick::Edit);
    if button(
        ui,
        &format!("up/{i}"),
        "Slot_Large_List_Btn_1",
        at(1361., 30.),
        "",
        i > 0,
    ) {
        action = Some(RowClick::Move(i.saturating_sub(1)));
    }
    if button(
        ui,
        &format!("down/{i}"),
        "Slot_Large_List_Btn_2",
        at(1451., 30.),
        "",
        i + 1 < count,
    ) {
        action = Some(RowClick::Move(i + 1));
    }
    if button(ui, &format!("menu/{i}"), "Btn_01_2", at(1571., 30.), "", true) {
        let [w, h] = ui.sheet_px(r"PANEL\Loot_Filter\Btn_01_2");
        let [x, y] = at(1571., 30.);
        action = Some(RowClick::Menu([x + w, y + h * 0.5]));
    }
    (toggle, action)
}

fn scroll_parts() -> d2r_ui::ui::ScrollParts {
    d2r_ui::ui::ScrollParts {
        background: String::new(),
        up: r"FrontEnd\HD\Final\FrontEnd_ScrollUpBtn".into(),
        down: r"FrontEnd\HD\Final\FrontEnd_ScrollDownBtn".into(),
        thumb: r"FrontEnd\HD\Final\FrontEnd_ScrollIndicator".into(),
        wheel_amount: 130.,
        button_amount: 130.,
        button_delay_s: 0.1,
        wheel_sound: None,
        button_sound: None,
    }
}

fn close_button(ui: &mut Ui<'_>, at: [f32; 2]) -> bool {
    close_control(ui, "loot/close", at)
}

fn close_control(ui: &mut Ui<'_>, key: &str, at: [f32; 2]) -> bool {
    ui.button(
        key,
        r"PANEL\closebtn_4x",
        Frames::default(),
        at,
        "",
        &style::named(ui.assets, "StyleLFButtonText"),
        true,
        false,
        Some("cursor_close_window_hd"),
    )
    .clicked
}

fn button(ui: &mut Ui<'_>, key: &str, sprite: &str, at: [f32; 2], text: &str, enabled: bool) -> bool {
    let sheet = format!(r"PANEL\Loot_Filter\{sprite}");
    let frames = Frames {
        normal: 0,
        hovered: 1,
        pressed: 2,
        disabled: 3,
    };
    let text = ui.assets.text(text);
    let mut font = style::named(ui.assets, "StyleLFButtonText");
    if ui.text_width(&text, &font) > ui.sheet_px(&sheet)[0] - ui.px(70.) {
        font = style::named(ui.assets, "StyleLFButtonTextSmall");
    }
    ui.button(
        &format!("loot/{key}"),
        &sheet,
        frames,
        at,
        &text,
        &font,
        enabled,
        false,
        Some("select"),
    )
    .clicked
}

// The filter checkbox swaps the usual menu hover/press frames.
fn check(ui: &mut Ui<'_>, key: &str, at: [f32; 2], enabled: &mut bool) -> bool {
    let sheet = r"PANEL\Loot_Filter\LootFilter_Large_List_Btn_Checkbox";
    let [w, h] = ui.sheet_px(sheet);
    let resp = ui.interact(id(&["loot/check", key]), Rect::new(at[0], at[1], w, h), true);
    if resp.clicked {
        *enabled = !*enabled;
    }
    let frame = if resp.held { 2 } else { u32::from(resp.hovered) };
    ui.image(sheet, frame + 4 * u32::from(*enabled), at, [1.; 4]);
    resp.clicked
}

fn duplicate(s: &Settings, name: &str) -> bool {
    s.profiles.iter().any(|p| p.name.eq_ignore_ascii_case(name))
}

fn profile_field(ui: &mut Ui<'_>, key: &str, r: Rect, p: &Profile) -> bool {
    let resp = ui.interact(id(&[key]), r, true);
    // ProfileDropdown omits field art. Reuse the New Profile dropdown's caps
    // and frame indices at the field height. DropdownTile is for list rows.
    let frame = if resp.held {
        3
    } else if resp.hovered {
        1
    } else {
        0
    };
    ui.growable(
        "PANEL/DropdownButton_Large_Left",
        "PANEL/DropdownButton_Large_Center",
        "PANEL/DropdownButton_Large_Right",
        frame,
        r,
        false,
    );
    profile_name(ui, r, p);
    resp.clicked
}

fn profile_name(ui: &mut Ui<'_>, r: Rect, p: &Profile) {
    let font = style::named(ui.assets, "StyleItemListButtonTextSmall").align(HAlign::Center, VAlign::Center);
    let text = if p.name.is_empty() {
        ui.assets.text("@SelectAProfile")
    } else {
        p.name.clone()
    };
    label(ui, Rect::new(r.x, r.y, r.w - ui.px(50.), r.h), &text, font);
}

fn profile_at(s: &Settings, row: usize) -> &Profile {
    if row == 0 {
        &s.native
    } else {
        &s.profiles[row - 1]
    }
}

// None while open, Some(None) on dismissal, Some(Some(row)) on a selection.
fn profile_list(ui: &mut Ui<'_>, field: Rect, s: &Settings) -> Option<Option<usize>> {
    let len = 1 + s.profiles.len();
    let view = Rect::new(field.x, field.bottom(), field.w, field.h * len.min(12) as f32);
    let bar = Rect::new(view.right(), view.y, ui.px(26.), view.h);
    if ui.input.pressed && !view.contains(ui.input.cursor) && !bar.contains(ui.input.cursor) {
        return Some(None);
    }
    let off = if len > 12 {
        ui.scroll("loot/profile-scroll", &scroll_parts(), view, field.h * len as f32, bar)
    } else {
        0.
    };
    let mut choice = None;
    ui.push_clip(view);
    for i in (off / field.h) as usize..len {
        let y = view.y + i as f32 * field.h - off;
        if y >= view.bottom() {
            break;
        }
        let r = Rect::new(view.x, y, field.w, field.h);
        let resp = ui.interact(id(&["loot/profile", &i.to_string()]), r, true);
        ui.growable(
            "PANEL/DropdownTile_Left",
            "PANEL/DropdownTile_Center",
            "PANEL/DropdownTile_Right",
            if resp.hovered { 3 } else { 0 },
            r,
            false,
        );
        profile_name(ui, r, profile_at(s, i));
        if resp.clicked {
            choice = Some(Some(i));
        }
    }
    ui.pop_clip();
    choice
}

// Only abbreviate paths in known store diagnostics. Keep the original status
// for retry and reporting, including any drive or verbatim path prefix.
fn abbreviated_status(status: &str) -> Option<String> {
    let path = [
        "Read-only loot file: ",
        "Interrupted first loot save. Review files before continuing: ",
        "Invalid or inaccessible loot recovery marker. Review files before continuing: ",
        "Review interrupted loot save before continuing: ",
    ].into_iter().find_map(|prefix| status.strip_prefix(prefix)).or_else(|| {
        let (reason, path) = status.rsplit_once(". Original at ")?;
        reason.contains(". Restore failed: ").then_some(path)
    })?;
    let (_, leaf) = path.rsplit_once(['\\', '/'])?;
    if !matches!(leaf, "loot.fltr" | "loot-settings.json" | "loot-settings.first-save"
        | "loot.fltr.previous" | "loot-settings.json.previous")
    {
        return None;
    }
    let reason = status.strip_suffix(path)?;
    Some(format!(r"{reason}...\{leaf}"))
}

// A failed flags rollback can be followed by a failed profile rollback.
// Only summarize that exact pair when shortening the last path was insufficient.
fn double_restore_status(status: &str) -> Option<String> {
    fn entry(text: &str) -> Option<(&str, &str, &str)> {
        let (reason, path) = text.rsplit_once(". Original at ")?;
        let (previous, _) = reason.rsplit_once(". Restore failed: ")?;
        let (dir, leaf) = path.rsplit_once(['\\', '/'])?;
        Some((previous, dir, leaf))
    }

    let (first, dir, profile) = entry(status)?;
    let (_, other_dir, flags) = entry(first)?;
    if dir != other_dir || flags != "loot-settings.json.previous" || profile != "loot.fltr.previous" {
        return None;
    }
    Some(format!("Restore failed: {flags}, {profile}"))
}

fn label(ui: &mut Ui<'_>, r: Rect, text: &str, mut font: Style) {
    font.wrap = false;
    let width = ui.text_width(text, &font);
    if width > r.w {
        font.size = (font.size * r.w / width).max(20.);
    }
    ui.push_clip(r);
    ui.text(text, &font, r);
    ui.pop_clip();
}

fn slot(ui: &mut Ui<'_>, at: [f32; 2], sheet: &str, text: &str, key: Option<&str>) -> bool {
    let area = ui.image(sheet, 0, at, [1.; 4]);
    let response = key.map(|key| ui.interact(id(&["loot/slot", key]), area, true));
    let mut font = style::named(ui.assets, "StyleLFButtonText").align(HAlign::Center, VAlign::Center);
    if !response.is_some_and(|r| r.hovered) {
        font.color = style::color(ui.assets, "FontColorGoldYellow");
    }
    label(ui, area, text, font);
    response.is_some_and(|r| r.clicked)
}

// An outside press dismisses the menu while the underlying controls are masked.
fn popup(ui: &mut Ui<'_>, at: [f32; 2], labels: &[&str]) -> Option<usize> {
    let sheet = r"Lobby\ContextMenuSlots";
    let [w, h] = ui.sheet_px(sheet);
    let height = h * labels.len() as f32;
    let x = at[0].min(ui.w - w).max(0.);
    let y = at[1].min(ui.h - height).max(0.);
    if ui.input.pressed && !Rect::new(x, y, w, height).contains(ui.input.cursor) {
        return Some(labels.len());
    }
    let mut choice = None;
    for (i, key) in labels.iter().enumerate() {
        let text = ui.assets.text(key);
        if slot(ui, [x, y + i as f32 * h], sheet, &text, Some(key)) {
            choice = Some(i);
        }
    }
    choice
}

fn copy_dialog(
    ui: &mut Ui<'_>,
    settings: &Settings,
    source: usize,
    target: &mut usize,
    expanded: &mut bool,
) -> Option<bool> {
    let [x, y] = ui.anchored([0.5, 0.5], [-627., -275.]);
    let scale = ui.scale;
    let at = |dx: f32, dy: f32| [x + dx * scale, y + dy * scale];
    let area = |dx: f32, dy: f32, w: f32, h: f32| Rect::new(x + dx * scale, y + dy * scale, w * scale, h * scale);
    ui.fill(Rect::new(0., 0., ui.w, ui.h), [0., 0., 0., 0.7]);
    ui.image("PANEL/Loot_Filter/LootFilter_Modal_Rule", 0, [x, y], [1.; 4]);
    let title = ui.assets.text("@LootFilterCopyRuleTitle");
    let font = style::named(ui.assets, "StyleLFButtonText").align(HAlign::Center, VAlign::Center);
    label(ui, area(72., 34., 1096., 60.), &title, font);
    let instruction = ui.assets.text("@LootFilterCopyRuleLabel").replace("%s", &settings.native.rules[source].name);
    let body = style::named(ui.assets, "StyleRuleSummaryButtonText");
    label(ui, area(72., 158., 1083., 80.), &instruction, body);
    let field = area(309., 290., 627., 56.);
    let was_open = *expanded;
    let result = ui.with_pointer_blocked(was_open, |ui| {
        if close_control(ui, "loot/copy-close", at(1157., 8.)) {
            return Some(false);
        }
        if profile_field(ui, "loot/copy-target", field, profile_at(settings, *target)) {
            ui.st.scroll.remove(&id(&["loot/profile-scroll"]));
            *expanded = true;
        }
        button(ui, "copy-confirm", "Chronicle_Btn_Confirm", at(421., 365.), "@Confirm", true).then_some(true)
    });
    // The dropdown covers Confirm. A selection must not also commit the copy.
    if was_open {
        if let Some(choice) = profile_list(ui, field, settings) {
            *expanded = false;
            if let Some(row) = choice {
                *target = row;
            }
        }
    }
    result
}

fn dialog(ui: &mut Ui<'_>, action: Action, name: &str, error: &str) -> Option<bool> {
    let [x, y] = ui.anchored([0.5, 0.5], [-627., -275.]);
    let scale = ui.scale;
    let at = |dx: f32, dy: f32| [x + dx * scale, y + dy * scale];
    ui.fill(Rect::new(0., 0., ui.w, ui.h), [0., 0., 0., 0.7]);
    ui.image("PANEL/Loot_Filter/LootFilter_Modal_Profile", 0, [x, y], [1.; 4]);
    let title = ui.assets.text(action.title());
    let font = style::named(ui.assets, "StyleLFButtonText").align(HAlign::Center, VAlign::Center);
    let line = |dy: f32| Rect::new(x + 72. * scale, y + dy * scale, 1096. * scale, 60. * scale);
    label(ui, line(34.), &title, font);
    if action.takes_name() {
        ui.image("PANEL/Loot_Filter/LootFilter_InputSlot", 0, at(72., 183.), [1.; 4]);
        let input = Rect::new(x + ui.px(104.), y + ui.px(205.), ui.px(1029.), ui.px(69.));
        let text = format!("{name}|");
        let align = if ui.text_width(&text, &font) > input.w {
            HAlign::Right
        } else {
            HAlign::Left
        };
        ui.push_clip(input);
        ui.text(&text, &font.align(align, VAlign::Center), input);
        ui.pop_clip();
    } else {
        let msg = match action {
            Action::Import => ui.assets.text("@ImportFromClipboard"),
            Action::Reload => "Reload files and discard unsaved changes?".into(),
            Action::Delete(_) => ui.assets.text("@LootFilterDeleteRuleWarning").replace("%s", name),
            _ => ui.assets.text("@DeleteProfileWarning").replace("%s", name),
        };
        let mut warning = font;
        warning.wrap = true;
        let area = Rect::new(x + ui.px(72.), y + ui.px(130.), ui.px(1096.), ui.px(205.));
        ui.push_clip(area);
        ui.text(&msg, &warning, area);
        ui.pop_clip();
    }
    label(ui, line(360.), error, font);
    if close_control(ui, "loot/dialog-close", at(1157., 8.)) {
        return Some(false);
    }
    button(ui, "confirm", "Chronicle_Btn_Confirm", at(421., 527.), "@Confirm", true).then_some(true)
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn creating_switching_and_deleting_profiles_preserves_alternates() {
        let (mut panel, mut s) = setup();
        let original = s.native.clone();
        assert!(panel.apply(&mut s, Action::NewProfile, "Second"));
        assert_eq!(s.profiles, [original.clone()]);
        assert!(!panel.apply(&mut s, Action::RenameProfile, "test"));
        assert!(!panel.add_profile(&mut s, Ok(original.clone())));
        assert_eq!(s.profiles.len(), 1);
        assert!(panel.switch(&mut s, 0));
        assert_eq!(s.native, original);
        assert_eq!(s.profiles[0].name, "Second");
        assert!(panel.apply(&mut s, Action::DeleteProfile, ""));
        assert_eq!(s.native.name, "Second");
        assert!(s.profiles.is_empty());
    }

    #[test]
    fn deleting_an_identical_profile_collision_marks_only_the_list_dirty() {
        let (mut panel, mut s) = setup();
        // Existing files may load an identical active and alternate profile.
        // Saving is refused until the duplicate name is resolved.
        let original = s.native.clone();
        s.profiles.push(original.clone());
        assert!(!panel.dirty);
        panel.prompt(Action::DeleteProfile, &s.native);
        assert!(!panel.apply(&mut s, Action::DeleteProfile, ""));
        assert_eq!(s.native, original);
        assert!(s.profiles.is_empty());
        assert!(panel.dirty, "the alternate list still needs saving");
    }

    #[test]
    fn failed_save_survives_cancel_and_corrected_rename_without_repeating_prompt_errors() {
        let (mut panel, mut s) = setup();
        s.profiles.push(Profile { name: "Test2".into(), ..Default::default() });
        assert!(panel.apply(&mut s, Action::Rename(0), "Draft"));
        let original = s.native.clone();
        panel.saved(Err("stale".into()));
        for cancel in [true, false] {
            panel.prompt(Action::RenameProfile, &s.native);
            panel.text("2");
            assert!(!panel.apply(&mut s, Action::RenameProfile, "Test2"));
            assert!(matches!(&panel.mode, Mode::Prompt { name, error, .. }
                if name == "Test2" && !error.is_empty()));
            if cancel {
                panel.close();
            } else {
                panel.text("\u{8}");
                assert!(matches!(&panel.mode, Mode::Prompt { name, error, .. }
                    if name == "Test" && error.is_empty()));
                assert!(!panel.apply(&mut s, Action::RenameProfile, "Test"));
            }
            assert!(matches!(panel.mode, Mode::List));
            assert_eq!(panel.status, "stale");
            assert_eq!(s.native, original);
            assert!(panel.dirty);
        }
        panel.prompt(Action::Reload, &s.native);
        panel.close();
        assert_eq!(panel.status, "stale");
        assert!(panel.dirty);
        panel.saved(Ok(()));
        assert!(!panel.dirty);
        assert_eq!(panel.status, "Saved");
    }

    #[test]
    fn leaving_pause_dismisses_child_dialogs_in_one_step_and_escape_backs_out() {
        let (mut panel, s) = setup();
        let original = s.native.clone();
        for dismiss in [false, true] {
            panel.open();
            panel.edit(Some(0), s.native.rules[0].clone());
            if dismiss {
                panel.dismiss();
            } else {
                panel.close();
                assert!(panel.is_open() && matches!(panel.mode, Mode::List));
                panel.close();
            }
            assert!(!panel.is_open() && matches!(panel.mode, Mode::List));
            panel.open();
            panel.prompt(Action::RenameProfile, &s.native);
            panel.dismiss();
            assert!(!panel.is_open() && matches!(panel.mode, Mode::List));
        }
        assert_eq!(s.native, original);
        assert!(!panel.dirty);
    }

    #[test]
    fn rejected_rule_keeps_the_editor_open_and_the_live_profile_untouched() {
        let (mut panel, mut s) = setup();
        s.native.rules.resize(1024, Rule::default());
        let original = s.native.clone();
        let draft = Rule::for_code("Draft", "cap", true, false).unwrap();
        panel.edit(None, draft.clone());
        assert!(!panel.put_rule(&mut s, None, draft));
        assert!(matches!(&panel.mode, Mode::Edit { index: None, error, .. } if !error.is_empty()));
        assert_eq!(s.native, original);
        assert!(!panel.dirty);
        panel.close();
        assert!(matches!(panel.mode, Mode::List));
        assert!(panel.status.is_empty());
    }

    #[test]
    fn bulk_toggles_and_moves_report_only_changes() {
        let (_, mut s) = setup();
        let rules = &mut s.native.rules;
        assert!(!set_all(rules, true));
        assert!(set_all(rules, false));
        assert!(rules.iter().all(|r| !r.enabled));
        assert!(!move_rule(rules, 1, 2));
        assert!(move_rule(rules, 1, 0));
        assert_eq!(rules[0].name, "Ring");
        assert!(rules[0].show);
        assert!(!rules[1].show);
    }

    #[test]
    fn installed_menu_clicks_and_modal_cancel_are_isolated() {
        use d2r_ui::{
            assets::GameReader,
            overlay::Overlay,
            ui::{Input, UiState},
        };
        d2r_assets::gamefiles::require();
        let mut overlay = Overlay::new(Box::new(GameReader::new().unwrap()), None).unwrap();
        let (mut panel, mut s) = setup();
        let mut widgets = UiState::default();
        let thumb = overlay.assets.sheet(&scroll_parts().thumb).expect("scroll indicator");
        for (count, expected) in [(12, true), (2, false)] {
            let mut profile = s.native.clone();
            profile.rules.resize(count, Rule::default());
            let input = Input::default();
            let mut ui = Ui::new(&overlay.assets, &mut overlay.fonts, &input, &mut widgets, 1920, 1080);
            let view = Rect::new(535., 275., 835.5, 517.5);
            let bar = Rect::new(1385., 281.5, 13., 505.);
            panel.rows(&mut ui, &mut profile, view, bar);
            let drawn = ui.finish().0.quads.iter().any(|q| {
                matches!(&q.tex, d2r_ui::draw::Tex::Sheet(sheet) if std::sync::Arc::ptr_eq(sheet, &thumb))
            });
            assert_eq!(drawn, expected, "scroll thumb with {count} rules");
        }
        let mut click = |panel: &mut Panel, s: &mut Settings, cursor| {
            let mut changed = false;
            for down in [true, false] {
                let input = Input {
                    cursor,
                    pressed: down,
                    down,
                    released: !down,
                    ..Default::default()
                };
                let mut ui = Ui::new(&overlay.assets, &mut overlay.fonts, &input, &mut widgets, 1920, 1080);
                changed |= panel.draw(&mut ui, s);
                let _ = ui.finish();
            }
            changed
        };
        // Center of the first row's checkbox at 1080p.
        assert!(click(&mut panel, &mut s, [565., 305.]));
        assert!(!s.native.rules[0].enabled);
        panel.prompt(Action::Delete(0), &s.native);
        assert!(!click(&mut panel, &mut s, [565., 305.]));
        assert!(!s.native.rules[0].enabled);
        assert!(!click(&mut panel, &mut s, [1244., 425.]));
        assert!(matches!(panel.mode, Mode::List));
        assert_eq!(s.native.rules.len(), 2);

        // Open the first row's menu off-center, then choose Copy.
        s.profiles.push(Profile { name: "Other".into(), ..Default::default() });
        assert!(!click(&mut panel, &mut s, [1326., 301.]));
        let Mode::Menu { at, .. } = &panel.mode else {
            panic!("missing rule menu")
        };
        assert!(at[0] > 1340. && (at[1] - 305.).abs() < 3.);
        assert!(!click(&mut panel, &mut s, [1400., 372.]));
        assert!(matches!(panel.mode, Mode::CopyRule { .. }));
        assert!(!click(&mut panel, &mut s, [960., 560.]));
        // The second dropdown entry overlaps Confirm.
        assert!(!click(&mut panel, &mut s, [960., 617.]));
        assert!(matches!(panel.mode, Mode::CopyRule { target: 1, expanded: false, .. }));
        assert!(s.profiles[0].rules.is_empty());
        assert!(!click(&mut panel, &mut s, [960., 606.]));
        assert_eq!(s.profiles[0].rules, [s.native.rules[0].clone()]);
        assert_eq!(s.native.rules.len(), 2);
        // Selecting that same second entry in the main dropdown switches profiles.
        assert!(!click(&mut panel, &mut s, [945., 163.]));
        assert!(click(&mut panel, &mut s, [800., 219.]));
        assert_eq!(s.native.name, "Other");
        assert_eq!(s.profiles[0].name, "Test");
    }

    #[test]
    fn copying_to_an_alternate_does_not_change_live_rules() {
        let (mut panel, mut s) = setup();
        let original = s.native.clone();
        s.profiles.push(Profile { name: "Other".into(), ..Default::default() });
        assert!(!panel.copy_rule(&mut s, 1, 1));
        assert!(panel.dirty);
        assert_eq!(s.native, original);
        assert_eq!(s.profiles[0].rules, [original.rules[1].clone()]);
        assert!(panel.copy_rule(&mut s, 0, 0));
        assert_eq!(s.native.rules.len(), 3);
        assert_eq!(s.native.rules[1], original.rules[0]);
    }

    #[test]
    fn invalid_copy_preserves_destination_and_dirty_state() {
        let (mut panel, mut s) = setup();
        s.profiles.push(Profile {
            name: "Full".into(),
            rules: vec![s.native.rules[0].clone(); 1024],
        });
        let before = s.profiles.clone();
        assert!(!panel.copy_rule(&mut s, 1, 1));
        assert_eq!(s.profiles, before);
        assert!(!panel.dirty);
        assert!(!panel.status.is_empty());
    }

    fn setup() -> (Panel, Settings) {
        let mut panel = Panel::default();
        panel.open();
        let mut settings = Settings::default();
        settings.native.name = "Test".into();
        settings.native.rules = vec![
            Rule::for_code("Cap", "cap", true, false).unwrap(),
            Rule::for_code("Ring", "rin", false, true).unwrap(),
        ];
        (panel, settings)
    }

    #[test]
    fn failed_import_reload_and_invalid_edit_preserve_live_settings() {
        let (mut panel, mut settings) = setup();
        settings.enabled = true;
        settings.advanced_enabled = true;
        let before = settings.native.clone();
        assert!(!panel.replace(&mut settings, Err("clipboard unavailable".into())));
        assert_eq!(panel.status, "clipboard unavailable");
        assert!(!panel.reload(&mut settings, Err("bad file".into())));
        assert_eq!(panel.status, "bad file");
        assert!(!panel.apply(&mut settings, Action::RenameProfile, "123456789012345"));
        let mut bad = before.rules[0].clone();
        bad.name = "x".repeat(257);
        assert!(!panel.put_rule(&mut settings, Some(0), bad));
        assert_eq!(settings.native, before);
        assert!(settings.enabled && settings.advanced_enabled);
        assert!(!panel.dirty);
    }

    #[test]
    fn escapes_cancel_children_and_enter_never_confirms_destructive_actions() {
        let (mut panel, settings) = setup();
        panel.prompt(Action::Rename(0), &settings.native);
        panel.text("\u{8}t\r");
        assert!(matches!(&panel.mode, Mode::Prompt { name, submit: true, .. } if name == "Cat"));
        panel.close();
        assert!(panel.is_open());
        panel.prompt(Action::Import, &settings.native);
        panel.text("\n");
        assert!(matches!(panel.mode, Mode::Prompt { submit: false, .. }));
        panel.close();
        panel.edit(Some(0), settings.native.rules[0].clone());
        panel.close();
        assert!(panel.is_open());
        assert_eq!(settings.native.rules[0].name, "Cap");
        panel.close();
        assert!(!panel.is_open());
    }

    #[test]
    fn only_mutations_invalidate_and_reload_clears_dirty_state() {
        let (mut panel, mut settings) = setup();
        let original = settings.clone();
        assert!(!panel.reload(&mut settings, Ok(original.clone())));
        let mut edited = settings.clone();
        edited.plugin = Some(crate::loot::store::Plugin::Plugy(crate::loot::plugy::Filter::parse(b"Hide").unwrap()));
        assert!(panel.reload(&mut settings, Ok(edited)));
        assert!(panel.reload(&mut settings, Ok(original.clone())));
        assert!(!panel.put_rule(&mut settings, Some(0), original.native.rules[0].clone()));
        assert!(panel.put_rule(&mut settings, None, original.native.rules[1].clone()));
        assert!(panel.apply(&mut settings, Action::Rename(2), "New"));
        assert_eq!(settings.native.rules[2].name, "New");
        assert!(panel.apply(&mut settings, Action::Delete(2), ""));
        assert!(panel.dirty);
        assert_eq!(settings.native, original.native);
        assert!(!panel.reload(&mut settings, Ok(original)));
        assert!(!panel.dirty);
    }
}
