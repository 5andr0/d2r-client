//! Draft editor. Visiting a tab or opening a branch must leave imported selectors intact.
use super::catalog::{self, Category, Group};
use crate::loot::native::Rule;
use d2r_assets::item_catalog::{ITEMTYPES, ItemTable};
use d2r_game::skills::Tsv;
use d2r_ui::{
    assets::{Face, Files, GameReader},
    draw::Rect,
    text::{HAlign, Style, VAlign},
    ui::{ScrollParts, Ui, id},
};
use std::collections::{BTreeSet, HashMap, HashSet};

pub(super) struct Editor {
    rule: Rule,
    groups: Option<Result<(Vec<Group>, Membership), String>>,
    selections: Option<[Selection; 2]>,
    open: HashSet<String>,
    equipment: bool,
    editing: bool,
    gold: u32,
    reset_scroll: bool,
    cancelled: bool,
    selection_rejected: bool,
}

impl Editor {
    pub(super) fn new(rule: Rule) -> Self {
        Self {
            gold: rule.gold_filter_value.unwrap_or(1),
            rule,
            groups: None,
            selections: None,
            open: HashSet::new(),
            equipment: true,
            editing: false,
            reset_scroll: true,
            cancelled: false,
            selection_rejected: false,
        }
    }

    pub(super) fn text(&mut self, text: &str) {
        if !self.editing {
            return;
        }
        for ch in text.chars() {
            match ch {
                '\n' | '\r' => {
                    self.editing = false;
                    break;
                }
                '\u{8}' => {
                    self.rule.name.pop();
                }
                c if !c.is_control() && self.rule.name.chars().count() < 32 => {
                    self.rule.name.push(c);
                }
                _ => {}
            }
        }
    }
}

fn codes(category: &Category) -> impl Iterator<Item = &str> {
    category.rows.iter().flatten().flatten().map(|cell| cell.code.as_str())
}

#[derive(PartialEq, Debug, Clone, Copy)]
enum Check {
    Empty,
    Partial,
    Full,
}

impl From<bool> for Check {
    fn from(on: bool) -> Self {
        if on { Self::Full } else { Self::Empty }
    }
}

// Imported categories also cover bases omitted by the editable catalog.
// Read their membership separately. Never add these codes to the tree's
// iterators: selecting a branch in a fresh Hide rule must stay row-only.
#[derive(Default)]
struct Membership(HashMap<String, BTreeSet<String>>);

impl Membership {
    fn load(rule: &Rule) -> Result<Self, String> {
        if rule.equipment_category.is_empty() && rule.item_category.is_empty() {
            return Ok(Self::default());
        }
        let files = GameReader::new()?;
        Self::read(|path| files.read(path).map(|bytes| Tsv::parse(&bytes)))
    }

    fn read(table: impl Fn(&str) -> Result<Tsv, String>) -> Result<Self, String> {
        let categories = table("data/global/excel/itemuicategories.txt")?;
        let types = table(ITEMTYPES)?;
        if !categories.has("Name") || !categories.has("ParentCategory")
            || !types.has("Code") || !types.has("UICategory")
        {
            return Err("Missing item category columns".into());
        }
        let parents: HashMap<_, _> = categories.rows.iter()
            .map(|r| (categories.get(r, "Name"), categories.get(r, "ParentCategory")))
            .collect();
        let inherited: HashMap<_, _> = types.rows.iter()
            .map(|r| (types.get(r, "Code"), types.get(r, "UICategory")))
            .collect();
        let mut membership = Self::default();
        for source in [ItemTable::Armor, ItemTable::Weapons, ItemTable::Misc] {
            let bases = table(source.path())?;
            if !bases.has("code") || !bases.has("type") || !bases.has("UICatOverride") {
                return Err("Missing item category columns".into());
            }
            for row in &bases.rows {
                let code = bases.get(row, "code");
                if code.is_empty() {
                    continue;
                }
                let mut key = match bases.get(row, "UICatOverride") {
                    "" => inherited.get(bases.get(row, "type")).copied().unwrap_or_default(),
                    value => value,
                };
                while !matches!(key, "" | "Null") {
                    let Some(&parent) = parents.get(key) else { break };
                    if !membership.0.entry(key.to_owned()).or_default().insert(code.to_owned()) {
                        break;
                    }
                    key = parent;
                }
            }
        }
        Ok(membership)
    }
}

#[derive(Default)]
struct Selection {
    leaves: BTreeSet<String>,
    unknown: Vec<String>,
    // Members of each tree branch that the editable rows omit. Clearing the
    // branch must also clear them, or an imported category leaves bases the
    // tree can no longer show or remove.
    hidden: HashMap<String, BTreeSet<String>>,
}

impl Selection {
    fn read(rule: &Rule, groups: &[Group], equipment: bool, membership: &Membership) -> Self {
        let (categories, items) = if equipment {
            (&rule.equipment_category, &rule.equipment_item_code)
        } else {
            (&rule.item_category, &rule.item_code)
        };
        let mut leaves = BTreeSet::new();
        let mut unknown = categories.clone();
        for group in groups.iter().filter(|g| g.equipment == equipment) {
            let all = categories.contains(&group.code);
            if all {
                unknown.retain(|c| c != &group.code);
            }
            for child in &group.children {
                if all || categories.contains(&child.code) {
                    unknown.retain(|c| c != &child.code);
                    leaves.extend(codes(child).map(str::to_owned));
                }
            }
        }
        // Expand only selectors already present in the imported rule.
        // Unknown selectors stay symbolic and explicit codes remain intact.
        for key in categories {
            if !unknown.contains(key) && let Some(members) = membership.0.get(key) {
                leaves.extend(members.iter().cloned());
            }
        }
        // Mixed selectors require agreement. The tree edits the explicit
        // codes, even when every category is known to the catalog.
        if !items.is_empty() {
            leaves.clear();
            leaves.extend(items.iter().cloned());
        }
        let tab = || groups.iter().filter(|g| g.equipment == equipment);
        let visible: HashSet<&str> = tab().flat_map(|g| g.children.iter().flat_map(codes)).collect();
        let mut hidden = HashMap::new();
        for group in tab() {
            for key in std::iter::once(&group.code).chain(group.children.iter().map(|c| &c.code)) {
                let rest: BTreeSet<String> = membership.0.get(key).into_iter().flatten()
                    .filter(|code| !visible.contains(code.as_str()))
                    .cloned()
                    .collect();
                if !rest.is_empty() {
                    hidden.insert(key.clone(), rest);
                }
            }
        }
        Self { leaves, unknown, hidden }
    }

    fn apply(self, rule: &mut Rule, equipment: bool) -> bool {
        let (categories, items) = if equipment {
            (&mut rule.equipment_category, &mut rule.equipment_item_code)
        } else {
            (&mut rule.item_category, &mut rule.item_code)
        };
        let mixed = !categories.is_empty() && !items.is_empty();
        // A disabled Hide can be saved and enabled later without another edit.
        if self.leaves.is_empty() && !rule.show {
            // Removing the final base would leave every otherwise qualifying
            // equipment item matched. A retained category still limits the
            // base, but losing explicit codes from a mixed Hide widens it.
            let constrained = equipment && (rule.filter_ethereal_socketed
                || !rule.equipment_rarity.is_empty() || !rule.equipment_quality.is_empty());
            let loses_base = self.unknown.is_empty() && (!categories.is_empty() || !items.is_empty());
            if (loses_base && constrained) || (mixed && !self.unknown.is_empty()) {
                return false;
            }
        }
        if self.leaves.is_empty() || (!mixed && self.unknown.is_empty()) {
            *categories = self.unknown;
        }
        *items = self.leaves.into_iter().collect();
        true
    }

    fn state<'a>(&self, codes: impl Iterator<Item = &'a str>) -> Check {
        let mut found = false;
        let mut missing = false;
        for code in codes {
            if self.leaves.contains(code) {
                found = true;
            } else {
                missing = true;
            }
            if found && missing {
                return Check::Partial;
            }
        }
        found.into()
    }

    fn toggle<'a>(&mut self, state: Check, codes: impl Iterator<Item = &'a str>) {
        for code in codes {
            if state == Check::Full {
                self.leaves.remove(code);
            } else {
                self.leaves.insert(code.to_owned());
            }
        }
    }

    /// A branch checkbox. Selecting adds only editable rows; clearing also
    /// removes the branch's imported members that the tree does not list.
    fn toggle_branch<'a>(
        &mut self,
        state: Check,
        branches: impl Iterator<Item = &'a str>,
        codes: impl Iterator<Item = &'a str>,
    ) {
        if state == Check::Full {
            for branch in branches {
                for code in self.hidden.get(branch).into_iter().flatten() {
                    self.leaves.remove(code);
                }
            }
        }
        self.toggle(state, codes);
    }
}

fn toggle_value(list: &mut Vec<String>, value: &str) {
    if list.iter().any(|v| v == value) {
        list.retain(|v| v != value);
    } else {
        list.push(value.to_owned());
    }
}

enum Row<'a> {
    Group(&'a Group),
    Category(&'a Category),
    Items(&'a [Option<catalog::Cell>; 3]),
}

fn rows<'a>(groups: &'a [Group], equipment: bool, open: &HashSet<String>) -> Vec<Row<'a>> {
    let mut list = Vec::new();
    for group in groups.iter().filter(|g| g.equipment == equipment) {
        list.push(Row::Group(group));
        if open.contains(&group.code) {
            for child in &group.children {
                list.push(Row::Category(child));
                if open.contains(&child.code) {
                    list.extend(child.rows.iter().map(Row::Items));
                }
            }
        }
    }
    list
}

fn art(ui: &mut Ui<'_>, file: &str, frame: u32, area: Rect) {
    if let Some(sheet) = ui.sheet(file) {
        ui.image_in(&sheet, frame, area, [1.; 4]);
    }
}

fn label(ui: &mut Ui<'_>, text: &str, style: &Style, area: Rect) {
    if ui.text_width(text, style) <= area.w {
        ui.text(text, style, area);
        return;
    }
    let mut short = String::new();
    let budget = area.w - ui.text_width("...", style);
    for c in text.chars() {
        short.push(c);
        if ui.text_width(&short, style) > budget {
            short.pop();
            break;
        }
    }
    short.push_str("...");
    ui.text(&short, style, area);
}

fn tree(
    ui: &mut Ui<'_>,
    view: Rect,
    top: f32,
    list: &[Row<'_>],
    open: &mut HashSet<String>,
    selection: &mut Selection,
) -> bool {
    let style = d2r_ui::style::named(ui.assets, "StyleItemListButtonText");
    let branch_style = d2r_ui::style::named(ui.assets, "StyleRuleSummaryButtonText");
    let mut changed = false;
    let h = ui.px(ROW);
    for (index, row) in list.iter().enumerate() {
        let y = top + index as f32 * h;
        if y >= view.bottom() {
            break;
        }
        if y + h <= view.y {
            continue;
        }
        let area = Rect::new(view.x, y, ui.px(TREE_WIDTH), h);
        match row {
            Row::Group(group) => {
                let all = || group.children.iter().flat_map(codes);
                let state = selection.state(all());
                if entry(ui, area, &group.code, &group.name, state, Some(open), &branch_style) {
                    let branches = std::iter::once(group.code.as_str())
                        .chain(group.children.iter().map(|c| c.code.as_str()));
                    selection.toggle_branch(state, branches, all());
                    changed = true;
                }
            }
            Row::Category(category) => {
                let area = Rect::new(area.x + ui.px(INDENT), y, area.w - ui.px(INDENT), h);
                let state = selection.state(codes(category));
                if entry(
                    ui,
                    area,
                    &category.code,
                    &category.name,
                    state,
                    Some(open),
                    &branch_style,
                ) {
                    selection.toggle_branch(state, std::iter::once(category.code.as_str()), codes(category));
                    changed = true;
                }
            }
            Row::Items(items) => {
                let gap = ui.px(GAP);
                let start = area.x + ui.px(177.);
                let width = (area.right() - start - 2. * gap) / 3.;
                for (column, item) in items.iter().enumerate() {
                    let Some(cell) = item else { continue };
                    let r = Rect::new(start + column as f32 * (width + gap), y, width, h);
                    let state = selection.leaves.contains(&cell.code).into();
                    if entry(ui, r, &cell.code, &cell.name, state, None, &style) {
                        selection.toggle(state, std::iter::once(cell.code.as_str()));
                        changed = true;
                    }
                }
            }
        }
    }
    changed
}

#[derive(Clone, Copy)]
struct Origin {
    x: f32,
    y: f32,
    scale: f32,
}
impl Origin {
    fn r(self, x: f32, y: f32, w: f32, h: f32) -> Rect {
        Rect::new(
            self.x + x * self.scale,
            self.y + y * self.scale,
            w * self.scale,
            h * self.scale,
        )
    }
}

fn heading(ui: &mut Ui<'_>, area: Rect, key: &str) {
    let style = d2r_ui::style::named(ui.assets, "StyleSettingsTitle");
    label(ui, &ui.assets.text(key), &style, area);
}

fn equipment_controls(ui: &mut Ui<'_>, origin: Origin, rule: &mut Rule) {
    heading(ui, origin.r(0., 0., 800., 60.), "@LootFilterRarityTitle");
    heading(ui, origin.r(0., 419., 800., 65.), "@LootFilterQualityTitle");
    let style = d2r_ui::style::named(ui.assets, "StyleLFButtonText");
    for (i, (key, code)) in [
        ("@LootFilterNormalRarity", "normal"),
        ("@LootFilterInferiorRarity", "lowQuality"),
        ("@LootFilterSuperiorRarity", "hiQuality"),
        ("@LootFilterEtherealSocketed", ""),
        ("@LootFilterMagicRarity", "magic"),
        ("@LootFilterRareRarity", "rare"),
        ("@LootFilterUniqueRarity", "unique"),
        ("@LootFilterSetRarity", "set"),
        ("@LootFilterNormalQuality", "normal"),
        ("@LootFilterExceptionalQuality", "exceptional"),
        ("@LootFilterEliteQuality", "elite"),
    ]
    .into_iter()
    .enumerate()
    {
        let (x, y, w) = if i < 8 {
            ((i / 4) as f32 * 800., 68. + (i % 4) as f32 * 84., 790.)
        } else {
            ([0., 400., 900.][i - 8], 487., [390., 490., 500.][i - 8])
        };
        let values = if i < 8 {
            &mut rule.equipment_rarity
        } else {
            &mut rule.equipment_quality
        };
        let checked = if code.is_empty() {
            rule.filter_ethereal_socketed
        } else {
            values.iter().any(|v| v == code)
        };
        if option(ui, origin.r(x, y, w, 66.), key, checked, &style) {
            if code.is_empty() {
                rule.filter_ethereal_socketed = !checked;
            } else {
                toggle_value(values, code);
            }
        }
    }
}

fn option(ui: &mut Ui<'_>, r: Rect, key: &str, checked: bool, style: &Style) -> bool {
    let text = ui.assets.text(key);
    let offset = ui.px(81.);
    let width = (ui.text_width(&text, style) + offset).min(r.w);
    let resp = ui.interact(id(&["loot-option", key]), Rect::new(r.x, r.y, width, r.h), true);
    checkbox(ui, [r.x, r.y], checked.into(), resp);
    label(ui, &text, style, Rect::new(r.x + offset, r.y, r.w - offset, r.h));
    resp.clicked
}

// The recycling template is 106 units tall, but consecutive visible slot tops
// advance by 100. Use the same pitch for drawing, hit testing and scrolling.
const ROW: f32 = 100.;
fn content_height(start: f32, row_count: usize) -> f32 {
    start + row_count as f32 * ROW
}

const TREE_WIDTH: f32 = 1687.;
const INDENT: f32 = 94.;
const GAP: f32 = 15.;

fn frame(resp: d2r_ui::ui::Resp) -> u32 {
    if resp.held { 2 } else { u32::from(resp.hovered) }
}

fn checkbox(ui: &mut Ui<'_>, at: [f32; 2], state: Check, resp: d2r_ui::ui::Resp) {
    let base = match state {
        Check::Empty => 0,
        Check::Full => 4,
        Check::Partial => 8,
    };
    let sheet = r"PANEL\Loot_Filter\LootFilter_Large_List_Btn_Checkbox";
    let [w, h] = ui.sheet_px(sheet);
    art(ui, sheet, base + frame(resp), Rect::new(at[0], at[1], w * 1.1, h * 1.1));
}

fn entry(
    ui: &mut Ui<'_>,
    r: Rect,
    code: &str,
    name: &str,
    state: Check,
    open: Option<&mut HashSet<String>>,
    style: &Style,
) -> bool {
    let branch = open.is_some();
    let file = if !branch {
        r"PANEL\Loot_Filter\Slot_Colap_3"
    } else if r.w < ui.px(TREE_WIDTH - 1.) {
        r"PANEL\Loot_Filter\Slot_Colap_0"
    } else {
        r"PANEL\Loot_Filter\Slot_Colap_4"
    };
    let arrow = ui.px(if branch { 96. } else { 0. });
    let resp = ui.interact(
        id(&[if branch { "loot-branch" } else { "loot-leaf" }, code]),
        Rect::new(r.x, r.y, r.w - arrow, r.h),
        true,
    );
    let alpha = if state == Check::Empty && !resp.hovered {
        0.5
    } else {
        1.
    };
    ui.image(file, 0, [r.x, r.y], [1., 1., 1., alpha]);
    let pos = Origin {
        x: r.x,
        y: r.y,
        scale: ui.scale,
    };
    let at = [r.x + ui.px(35.), r.y + ui.px(15.)];
    checkbox(ui, at, state, resp);
    let name_rect = if branch {
        pos.r(125., 0., if r.w < ui.px(TREE_WIDTH - 1.) { 600. } else { 1000. }, 96.)
    } else {
        pos.r(119., 3., 365., 90.)
    };
    label(ui, name, style, name_rect);
    if let Some(open) = open {
        let button = Rect::new(r.right() - arrow, r.y, arrow, arrow);
        let click = ui.interact(id(&["loot-open", code]), button, true);
        if click.clicked && !open.remove(code) {
            open.insert(code.into());
        }
        art(
            ui,
            r"PANEL\Chronicle\Btn_collapse",
            4 * u32::from(open.contains(code)) + frame(click),
            button,
        );
    }
    resp.clicked
}

fn toggle_gold(rule: &mut Rule, value: u32) {
    rule.gold_filter_value = rule.gold_filter_value.is_none().then_some(value);
}

fn gold_controls(ui: &mut Ui<'_>, origin: Origin, rule: &mut Rule, gold: &mut u32) {
    heading(ui, origin.r(0., 0., 600., 65.), "@LootFilterGoldTitle");
    let style = d2r_ui::style::named(ui.assets, "StyleLFButtonText");
    let key = if rule.show {
        "@LootFilterShowGoldDesc"
    } else {
        "@LootFilterHideGoldDesc"
    };
    let width = (ui.text_width(&ui.assets.text(key), &style) / ui.scale + 90.).min(820.);
    if option(
        ui,
        origin.r(0., 68., width, 66.),
        key,
        rule.gold_filter_value.is_some(),
        &style,
    ) {
        toggle_gold(rule, *gold);
    }
    let parts = d2r_ui::options::slider_parts(ui);
    let x = width + 90.;
    let area = origin.r(x, 68., 480., 72.);
    if let Some(value) = &mut rule.gold_filter_value {
        // The layout specifies no range. Keep imported values untouched until slider input.
        const LIMIT: i32 = 50_000;
        let mut current = (*value).min(LIMIT as u32) as i32;
        if ui.slider_shown("loot-gold", &parts, area, &mut current, [0, LIMIT], 1, true, |_| {
            String::new()
        }) {
            *value = current as u32;
            *gold = *value;
        }
        label(ui, &value.to_string(), &style, origin.r(x + 571., 83., 185., 57.));
    } else {
        // The inactive slider keeps the colored arrows under the unchecked
        // treatment. It has neither a value nor an interactive indicator.
        for (file, alpha, dx, dy) in [
            (
                &parts.background,
                1.,
                240. + parts.background_off[0],
                36. + parts.background_off[1],
            ),
            (&parts.left, 0.5, parts.left_off[0], parts.left_off[1]),
            (&parts.right, 0.5, parts.right_off[0], parts.right_off[1]),
        ] {
            ui.image(file, 0, [area.x + ui.px(dx), area.y + ui.px(dy)], [1., 1., 1., alpha]);
        }
    }
}

// The controller rect describes the thumb travel lane. Ui::scroll expects
// the outer bounds including both arrow buttons.
fn scroll_bounds(track: Rect, up: f32, down: f32) -> Rect {
    Rect::new(track.x, track.y - up, track.w, track.h + up + down)
}

fn scroll(ui: &mut Ui<'_>, view: Rect, height: f32, equipment: bool) -> f32 {
    let parts = ScrollParts {
        background: r"PANEL\Loot_Filter\LootFilter_Scrollbar".into(),
        wheel_amount: ROW,
        button_amount: ROW,
        ..super::scroll_parts()
    };
    let [x, y] = ui.anchored([0.5, 0.], [-880., 670.]);
    let panel = Origin { x, y, scale: ui.scale };
    ui.image(&parts.background, 0, [x + ui.px(1710.), y + ui.px(110.)], [1.; 4]);
    let key = if equipment { "loot-equipment" } else { "loot-items" };
    let track = panel.r(1713., 141., 34., 762.);
    let bar = scroll_bounds(track, ui.sheet_px(&parts.up)[1], ui.sheet_px(&parts.down)[1]);
    if height <= view.h {
        ui.st.scroll.remove(&id(&[key]));
        // Ui::scroll draws a thumb even for a zero-length range.
        for (arrow, y) in [(&parts.up, bar.y), (&parts.down, track.bottom())] {
            ui.image(arrow, 0, [bar.x, y], [1., 1., 1., 0.5]);
        }
        return 0.;
    }
    ui.scroll(key, &parts, view, height, bar)
}

impl Editor {
    pub(super) fn cancelled(&self) -> bool {
        self.cancelled
    }

    pub(super) fn draw(&mut self, ui: &mut Ui<'_>) -> Option<Rule> {
        let scale = ui.scale;
        let [x, y] = ui.anchored([0.5, 0.5], [-975., -953.]);
        let frame_origin = Origin { x, y, scale };
        ui.fill(Rect::new(0., 0., ui.w, ui.h), [0., 0., 0., 0.7]);
        ui.window([x, y]);
        let title = d2r_ui::style::named(ui.assets, "StyleTitleBlock");
        label(
            ui,
            &ui.assets.text("@LootFilter"),
            &title,
            frame_origin.r(0., 45., 1950., 103.),
        );
        self.cancelled = super::close_button(ui, [x + ui.px(1868.), y + ui.px(8.)]);
        let [x, y] = ui.anchored([0.5, 0.], [-865., 279.]);
        let panel = Origin { x, y, scale };
        ui.image(
            "Controller/Panel/Options/Panel_Options_BG",
            0,
            [x - ui.px(30.), y - ui.px(10.)],
            [1.; 4],
        );
        let back = super::button(
            ui,
            "editor-back",
            "Btn_Back",
            [x + ui.px(10.), y + ui.px(14.)],
            "",
            true,
        );
        if ui.input.pressed { self.selection_rejected = false; }
        self.header(ui, panel);
        if back && !self.rule.name.trim().is_empty() {
            return Some(self.rule.clone());
        }
        let loaded = self.groups.get_or_insert_with(|| {
            Ok((catalog::load(ui.assets)?, Membership::load(&self.rule)?))
        });
        let (groups, membership) = match loaded {
            Ok((groups, membership)) => (groups.as_slice(), &*membership),
            Err(message) => {
                label(ui, message, &title, panel.r(0., 410., 1680., 90.));
                return None;
            }
        };
        let [equipment, misc] = self.selections.get_or_insert_with(|| {
            [
                Selection::read(&self.rule, groups, true, membership),
                Selection::read(&self.rule, groups, false, membership),
            ]
        });
        let counts = [
            equipment.leaves.len()
                + self.rule.equipment_rarity.len()
                + self.rule.equipment_quality.len()
                + usize::from(self.rule.filter_ethereal_socketed),
            misc.leaves.len() + usize::from(self.rule.gold_filter_value.is_some()),
        ];
        tabs(ui, panel, &mut self.equipment, counts);
        if self.reset_scroll {
            for key in ["loot-equipment", "loot-items"] {
                ui.st.scroll.remove(&id(&[key]));
            }
            self.reset_scroll = false;
        }
        let list = rows(groups, self.equipment, &self.open);
        let [x, y] = ui.anchored([0.5, 0.], [-875., 680.]);
        let view = Rect::new(x, y, ui.px(TREE_WIDTH), ui.px(970.));
        let start = if self.equipment { 650. } else { 253. };
        let height = ui.px(content_height(start, list.len()));
        let offset = scroll(ui, view, height, self.equipment);
        let origin = Origin {
            x,
            y: y - offset,
            scale,
        };
        ui.push_clip(view);
        let selection = if self.equipment {
            equipment_controls(ui, origin, &mut self.rule);
            heading(ui, origin.r(0., 585., 800., 65.), "@LootFilterEquipment");
            equipment
        } else {
            gold_controls(ui, origin, &mut self.rule, &mut self.gold);
            heading(ui, origin.r(0., 185., 800., 65.), "@LootFilterMiscItems");
            misc
        };
        if tree(ui, view, origin.y + ui.px(start), &list, &mut self.open, selection) {
            self.selection_rejected = !std::mem::take(selection).apply(&mut self.rule, self.equipment);
            self.selections = None;
        }
        ui.pop_clip();
        None
    }

    fn header(&mut self, ui: &mut Ui<'_>, p: Origin) {
        heading(ui, p.r(195., 0., 350., 100.), "@LootFilterRuleName");
        let input = p.r(551., -4., 1190., 102.);
        let resp = ui.interact(id(&["loot-name"]), input, true);
        if ui.input.pressed && !ui.pointer_blocked() {
            self.editing = resp.hovered;
        }
        art(
            ui,
            r"PANEL\Loot_Filter\LootFilter_RuleNameInput",
            u32::from(resp.hovered || self.editing),
            input,
        );
        let area = p.r(583., -4., 1140., 102.);
        let mut name = Style::new(Face::BlizzardGlobal, 32., d2r_ui::style::WHITE).align(HAlign::Left, VAlign::Center);
        if self.rule.name.trim().is_empty() && !self.editing {
            label(ui, &ui.assets.text("@LootFilterEmptyRuleNameWarning"), &name, area);
        } else {
            ui.push_clip(area);
            let caret = if self.editing && ui.st.time.fract() < 0.5 {
                "|"
            } else {
                ""
            };
            let text = format!("{}{caret}", self.rule.name);
            if ui.text_width(&text, &name) > area.w && self.editing {
                name = name.align(HAlign::Right, VAlign::Center);
            }
            ui.text(&text, &name, area);
            ui.pop_clip();
        }
        let [w, h] = ui.sheet_px(r"PauseMenu\Divider");
        art(
            ui,
            r"PauseMenu\Divider",
            0,
            Rect::new(p.x, p.y + ui.px(100.), w * 1.05, h * 1.05),
        );
        let kind = ui.assets.text("@LootFilterRuleType");
        let style = d2r_ui::style::named(ui.assets, "StyleSettingsTitle");
        // The rule-type stack has 15 units of padding on each side of its spacers.
        let mut x = 10. + ui.text_width(&kind, &style) / ui.scale + 15. + 5. + 15.;
        label(ui, &kind, &style, p.r(10., 130., x, 100.));
        let style = d2r_ui::style::named(ui.assets, "StyleRuleSummaryButtonText");
        for (show, key) in [(true, "@ShowRule"), (false, "@HideRule")] {
            let text = ui.assets.text(key);
            let width = ui.text_width(&text, &style) / ui.scale + 85.;
            let resp = ui.interact(id(&["loot-type", key]), p.r(x, 144., width, 76.), true);
            if resp.clicked {
                self.rule.show = show;
            }
            art(
                ui,
                r"PANEL\Loot_Filter\Select_Slot_Circle",
                4 * u32::from(self.rule.show == show) + frame(resp),
                p.r(x, 146., 70., 70.),
            );
            ui.text(&text, &style, p.r(x + 85., 134., width - 85., 100.));
            x += width + 15. + 20. + 15.;
        }
        if self.selection_rejected {
            let warning = ui.assets.strings.get("LootFilterKeepLastCode")
                .map(String::as_str)
                .unwrap_or("Keep one item selected to avoid hiding more items.");
            super::label(ui, p.r(x, 134., 1720. - x, 100.), warning, style);
        }
    }
}

fn tabs(ui: &mut Ui<'_>, p: Origin, equipment: &mut bool, counts: [usize; 2]) {
    let size = d2r_ui::jsonc::num(Some(&ui.assets.var("MediumFontSize"))).unwrap_or(26.);
    for (i, key) in ["@LootFilterEquipment", "@LootFilterMiscItems"].into_iter().enumerate() {
        let r = p.r(-12. + 877. * i as f32, 259., 877., 92.);
        let resp = ui.interact(id(&["loot-tab", key]), r, true);
        if resp.clicked {
            *equipment = i == 0;
        }
        let active = *equipment == (i == 0);
        ui.image(r"PANEL\Loot_Filter\Tab_main_2", u32::from(active), [r.x, r.y], [1.; 4]);
        let color = if active || resp.hovered {
            "TabsActiveTextColor"
        } else {
            "TabsInactiveTextColor"
        };
        let mut style = Style::new(Face::Exocet, size, d2r_ui::style::color(ui.assets, color))
            .align(HAlign::Center, VAlign::Center);
        style.kerning = 0.95;
        let count = ui
            .assets
            .text("@LootFilterItemCount")
            .replace("%i", &counts[i].to_string());
        label(ui, &(ui.assets.text(key) + &count), &style, r);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "requires installed 95032 scrollbar sprites and fonts for CPU input"]
    fn installed_editor_thumb_drags_to_both_track_endpoints() {
        use d2r_ui::{assets::Assets, draw::Tex, text::Fonts, ui::{Input, UiState}};
        d2r_assets::gamefiles::require();
        let assets = Assets::load(Box::new(GameReader::new().unwrap())).unwrap();
        let mut fonts = Fonts::new(&assets).unwrap();
        let thumb = assets.sheet(&super::super::scroll_parts().thumb).unwrap();
        let view = Rect::new(522.5, 340., 843.5, 485.);
        // At 1080p the controller's 762-unit travel lane excludes both arrows.
        let track = Rect::new(1376.5, 405.5, 17., 381.);
        let h = thumb.h as f32 * 0.5;
        let x = track.center()[0];
        let grip = h * 0.25;
        for (equipment, key, start) in [(true, "loot-equipment", 650.), (false, "loot-items", 253.)] {
            let mut state = UiState::default();
            let height = content_height(start, 18) * 0.5;
            let mut frame = |y, pressed, down, released, expected: f32, top: f32| {
                let input = Input { cursor: [x, y], pressed, down, released, ..Input::default() };
                let mut ui = Ui::new(&assets, &mut fonts, &input, &mut state, 1920, 1080);
                assert_eq!(scroll(&mut ui, view, height, equipment), expected);
                let list = ui.finish().0;
                assert_eq!(state.active, down.then_some(id(&[key, "thumb"])));
                let q = list.quads.iter().find(|q| matches!(&q.tex, Tex::Sheet(s)
                    if std::sync::Arc::ptr_eq(s, &thumb))).unwrap();
                assert_eq!((q.dst[1], q.dst[3]), (top, h));
            };
            let first = track.y;
            let last = track.bottom() - h;
            let max = height - view.h;
            frame(first + grip, true, true, false, 0., first);
            frame(last + grip, false, true, false, max, last);
            frame(last + grip, false, false, true, max, last);
            frame(last + grip, true, true, false, max, last);
            frame(first + grip, false, true, false, 0., first);
            frame(first + grip, false, false, true, 0., first);
        }
    }

    #[test]
    fn scroll_arrows_surround_the_full_track() {
        let track = Rect::new(0., 70.5, 17., 381.);
        let bar = scroll_bounds(track, 15., 16.);
        assert_eq!(bar.y + 15., track.y);
        assert_eq!(bar.bottom() - 16., track.bottom());
    }

    #[test]
    fn bottom_aligned_amazon_rows_leave_the_preceding_row_partly_visible() {
        // Two branches below, five item rows, the expanded branch and one sibling.
        let visible = 970. - content_height(0., 9);
        assert_eq!(visible, 70.);
        assert!(content_height(650., 3) <= 970.);
        assert!(content_height(650., 4) > 970.);
    }

    fn sample() -> Vec<Group> {
        let cell = |code: &str| {
            Some(catalog::Cell {
                code: code.into(),
                name: code.into(),
            })
        };
        vec![Group {
            code: "misc".into(),
            name: "Misc".into(),
            equipment: false,
            children: vec![Category {
                code: "pots".into(),
                name: "Potions".into(),
                rows: vec![[cell("hp1"), None, cell("mp1")], [cell("hp2"), None, None]],
            }],
        }]
    }

    fn memberships() -> Membership {
        Membership::read(|path| {
            let text = if path == ITEMTYPES {
                "Code\tUICategory\npot\tpots\n"
            } else if path == "data/global/excel/itemuicategories.txt" {
                "Name\tParentCategory\nmisc\tNull\npots\tmisc\nhidden\tmisc\n"
            } else if path == ItemTable::Misc.path() {
                "code\ttype\tUICatOverride\tquest\nq1\tpot\t\t1\nq2\tother\tpots\t2\nq3\tpot\thidden\t3\n"
            } else {
                "code\ttype\tUICatOverride\tquest\n"
            };
            Ok(Tsv::parse(text.as_bytes()))
        }).unwrap()
    }

    #[test]
    fn imported_membership_survives_unrelated_edits_and_reopening() {
        let mut groups = sample();
        groups[0].equipment = true;
        groups.push(Group {
            code: "other".into(),
            name: "Other".into(),
            equipment: true,
            children: vec![Category {
                code: "extra".into(),
                name: "Extra".into(),
                rows: vec![[Some(catalog::Cell { code: "x".into(), name: "X".into() }), None, None]],
            }],
        });
        let membership = memberships();
        for (category, expected) in [
            ("misc", &["hp1", "hp2", "mp1", "q1", "q2", "q3", "x"][..]),
            ("pots", &["hp1", "hp2", "mp1", "q1", "q2", "x"][..]),
        ] {
            let mut rule = Rule {
                equipment_category: vec![category.into()],
                item_code: vec!["other".into()],
                ..Rule::default()
            };
            let mut selection = Selection::read(&rule, &groups, true, &membership);
            selection.toggle(Check::Empty, codes(&groups[1].children[0]));
            selection.apply(&mut rule, true);
            assert_eq!(rule.equipment_item_code, expected);
            assert!(rule.equipment_category.is_empty());
            assert_eq!(rule.item_code, ["other"]);
            let mut selection = Selection::read(&rule, &groups, true, &membership);
            selection.toggle(Check::Full, codes(&groups[1].children[0]));
            selection.apply(&mut rule, true);
            assert_eq!(rule.equipment_item_code, &expected[..expected.len() - 1]);
        }
    }

    #[test]
    fn clearing_an_imported_branch_also_clears_bases_the_tree_omits() {
        let groups = sample();
        let membership = memberships();
        let imported = Rule { enabled: true, show: true, item_category: vec!["misc".into()], ..Rule::default() };
        let all = || groups[0].children.iter().flat_map(codes);
        let branches = || ["misc", "pots"].into_iter();

        // The whole group: no invisible quest base may stay selected.
        let mut rule = imported.clone();
        let mut selection = Selection::read(&rule, &groups, false, &membership);
        assert_eq!(selection.state(all()), Check::Full);
        assert_eq!(selection.leaves.len(), 6);
        selection.toggle_branch(Check::Full, branches(), all());
        assert!(selection.leaves.is_empty());
        assert!(selection.apply(&mut rule, false));
        assert!(rule.item_code.is_empty() && rule.item_category.is_empty());

        // One category clears its own omitted members only.
        let mut rule = imported.clone();
        let mut selection = Selection::read(&rule, &groups, false, &membership);
        let pots = &groups[0].children[0];
        selection.toggle_branch(Check::Full, std::iter::once("pots"), codes(pots));
        assert!(selection.apply(&mut rule, false));
        assert_eq!(rule.item_code, ["q3"]);

        // A single row and selecting a branch never touch omitted members.
        let mut rule = imported;
        let mut selection = Selection::read(&rule, &groups, false, &membership);
        selection.toggle(Check::Full, std::iter::once("hp1"));
        selection.toggle_branch(Check::Partial, branches(), all());
        assert!(selection.apply(&mut rule, false));
        assert_eq!(rule.item_code, ["hp1", "hp2", "mp1", "q1", "q2", "q3"]);
    }

    #[test]
    fn bulk_hide_only_adds_editable_rows() {
        let groups = sample();
        let membership = memberships();
        let mut rule = Rule { enabled: true, show: false, ..Rule::default() };
        let mut selection = Selection::read(&rule, &groups, false, &membership);
        selection.toggle(Check::Empty, groups[0].children.iter().flat_map(codes));
        selection.apply(&mut rule, false);
        assert_eq!(rule.item_code, ["hp1", "hp2", "mp1"]);
        assert!(rule.item_category.is_empty());
    }

    #[test]
    fn expanding_keeps_column_holes_and_does_not_change_rule() {
        let groups = sample();
        let mut open = HashSet::new();
        assert_eq!(rows(&groups, false, &open).len(), 1);
        open.insert("misc".into());
        assert_eq!(rows(&groups, false, &open).len(), 2);
        open.insert("pots".into());
        let list = rows(&groups, false, &open);
        assert_eq!(list.len(), 4);
        assert!(matches!(&list[2], Row::Items([Some(_), None, Some(_)])));
        assert!(rows(&groups, true, &open).is_empty());
        open.remove("misc");
        assert_eq!(rows(&groups, false, &open).len(), 1);
    }

    #[test]
    fn edit_one_leaf_of_imported_group_and_reselect_partial_branch() {
        let groups = sample();
        let mut rule = Rule {
            show: true, // Clearing all codes leaves the unknown category active.
            item_category: vec!["misc".into(), "future".into()],
            equipment_category: vec!["armor".into()],
            gold_filter_value: Some(4307),
            ..Rule::default()
        };
        let mut selection = Selection::read(&rule, &groups, false, &Membership::default());
        assert_eq!(rule.item_category, ["misc", "future"]);
        let items = || codes(&groups[0].children[0]);
        assert_eq!(selection.state(items()), Check::Full);
        selection.toggle(Check::Full, std::iter::once("hp1"));
        assert_eq!(selection.state(items()), Check::Partial);
        selection.apply(&mut rule, false);
        assert_eq!(rule.item_code, ["hp2", "mp1"]);
        assert_eq!(rule.item_category, ["misc", "future"]);
        assert_eq!(rule.equipment_category, ["armor"]);
        assert_eq!(rule.gold_filter_value, Some(4307));
        let mut selection = Selection::read(&rule, &groups, false, &Membership::default());
        assert_eq!(selection.state(items()), Check::Partial);
        selection.toggle(Check::Partial, items());
        assert_eq!(selection.state(items()), Check::Full);
        selection.toggle(Check::Full, items());
        assert_eq!(selection.state(items()), Check::Empty);
        selection.apply(&mut rule, false);
        assert!(rule.item_code.is_empty());
        assert_eq!(rule.item_category, ["future"]);
    }

    #[test]
    fn editing_one_leaf_preserves_other_hide_matches_with_an_unknown_category() {
        use crate::loot::{Facts, native::Profile};

        let groups = sample();
        let mut profile = Profile {
            name: "Supplies".into(),
            rules: vec![Rule {
                name: "Hide supplies".into(),
                enabled: true,
                show: false,
                item_category: vec!["misc".into(), "future".into()],
                ..Rule::default()
            }],
        };
        let potion = |code: &str| Facts {
            code: code.into(),
            equipment: Some(false),
            categories: vec!["pots".into(), "misc".into()],
            ..Facts::default()
        };
        assert!(!profile.visible(&potion("hp1")));
        assert!(!profile.visible(&potion("hp2")));

        let rule = &mut profile.rules[0];
        let mut selection = Selection::read(rule, &groups, false, &Membership::default());
        let leaf = || std::iter::once("hp1");
        selection.toggle(selection.state(leaf()), leaf());
        selection.apply(rule, false);

        let saved = Profile::parse(&profile.encode().unwrap()).unwrap();
        assert!(saved.rules[0].item_category.iter().any(|key| key == "future"));
        assert!(saved.visible(&potion("hp1")));
        assert!(!saved.visible(&potion("hp2")), "untouched sibling lost its Hide match");
    }

    #[test]
    fn known_mixed_hide_edits_only_explicit_codes_on_both_tabs() {
        use crate::loot::{Facts, native::Profile};

        for equipment in [false, true] {
            let mut groups = sample();
            groups[0].equipment = equipment;
            let mut rule = Rule::for_code("Mixed", "hp2", equipment, false).unwrap();
            rule.gold_filter_value = Some(4307);
            let opposite = if equipment {
                rule.equipment_category.push("pots".into());
                rule.equipment_item_code.push("outside".into());
                &mut rule.item_code
            } else {
                rule.item_category.push("pots".into());
                rule.item_code.push("outside".into());
                &mut rule.equipment_item_code
            };
            opposite.push("other-tab".into());
            let mut profile = Profile { name: "Mixed".into(), rules: vec![rule] };
            let check = |profile: &Profile, hp2_visible| {
                for code in ["hp1", "hp2", "mp1", "outside"] {
                    let facts = Facts {
                        equipment: Some(equipment),
                        code: code.into(),
                        categories: if code == "outside" {
                            vec!["other".into()]
                        } else {
                            vec!["pots".into(), "misc".into()]
                        },
                        ..Facts::default()
                    };
                    assert_eq!(profile.visible(&facts), code != "hp2" || hp2_visible,
                        "equipment={equipment} code={code}");
                }
            };
            check(&profile, false);
            let read = |r: &Rule| Selection::read(r, &groups, equipment, &Membership::default());
            let branch = || codes(&groups[0].children[0]);
            let mut selection = read(&profile.rules[0]);
            assert_eq!(selection.state(branch()), Check::Partial);
            assert_eq!(selection.state(std::iter::once("hp2")), Check::Full);
            selection.toggle(Check::Full, std::iter::once("hp2"));
            assert!(selection.apply(&mut profile.rules[0], equipment));
            check(&profile, true);

            let mut saved = Profile::parse(&profile.encode().unwrap()).unwrap();
            check(&saved, true);
            let mut reopened = read(&saved.rules[0]);
            assert_eq!(reopened.state(branch()), Check::Empty);
            assert_eq!(reopened.state(std::iter::once("outside")), Check::Full);
            reopened.toggle(Check::Full, std::iter::once("outside"));
            assert!(reopened.apply(&mut saved.rules[0], equipment));
            check(&saved, true);
            let saved = Profile::parse(&saved.encode().unwrap()).unwrap();
            check(&saved, true);
            let mut expected = Rule::for_code("Mixed", "other-tab", !equipment, false).unwrap();
            expected.gold_filter_value = Some(4307);
            assert_eq!(saved.rules[0], expected);
        }
    }

    #[cfg(d2r_private_overlay)]
    include!(concat!(env!("CARGO_MANIFEST_DIR"), "/.workspace/private/src/presentation/window/loot_filter/_hook_editor_tests.rs"));

    #[test]
    fn mixed_hide_keeps_last_code_if_removal_would_widen_the_rule() {
        let mut groups = sample();
        groups[0].equipment = true;
        for kind in ["rarity", "tier", "special", "opaque"] {
            let mut rule = Rule::for_code("Mixed", "hp2", true, false).unwrap();
            rule.equipment_category.push("pots".into());
            match kind {
                "rarity" => rule.equipment_rarity.push("rare".into()),
                "tier" => rule.equipment_quality.push("elite".into()),
                "special" => rule.filter_ethereal_socketed = true,
                _ => rule.equipment_category.push("future".into()),
            }
            let original = rule.clone();
            let mut selection = Selection::read(&rule, &groups, true, &Membership::default());
            selection.toggle(Check::Full, std::iter::once("hp2"));
            assert!(!selection.apply(&mut rule, true), "{kind}");
            assert_eq!(rule, original);
        }
    }

    #[test]
    fn disabled_mixed_hide_cannot_widen_on_save_and_enable_all() {
        use crate::loot::{Facts, native::Profile};

        for (equipment, kind) in [
            (true, "rarity"), (true, "tier"), (true, "special"),
            (true, "opaque"), (false, "opaque"),
        ] {
            let mut groups = sample();
            groups[0].equipment = equipment;
            let mut rule = Rule::for_code("Mixed", "hp2", equipment, false).unwrap();
            rule.enabled = false;
            let categories = if equipment {
                &mut rule.equipment_category
            } else {
                &mut rule.item_category
            };
            categories.push("pots".into());
            if kind == "opaque" {
                categories.push("future".into());
            }
            match kind {
                "rarity" => rule.equipment_rarity.push("rare".into()),
                "tier" => rule.equipment_quality.push("elite".into()),
                "special" => rule.filter_ethereal_socketed = true,
                _ => {}
            }
            let original = rule.clone();
            let mut selection = Selection::read(&rule, &groups, equipment, &memberships());
            selection.toggle(Check::Full, std::iter::once("hp2"));
            assert!(!selection.apply(&mut rule, equipment), "{kind} equipment={equipment}");
            assert_eq!(rule, original);

            let profile = Profile { name: "Mixed".into(), rules: vec![rule] };
            let mut saved = Profile::parse(&profile.encode().unwrap()).unwrap();
            let mut facts = Facts {
                equipment: Some(equipment),
                code: "hp2".into(),
                categories: vec!["pots".into(), "misc".into()],
                rarity: Some("rare".into()),
                tier: Some("elite".into()),
                ethereal: Some(true),
                ..Facts::default()
            };
            assert!(saved.visible(&facts));
            assert!(super::super::set_all(&mut saved.rules, true));
            assert!(!saved.visible(&facts));
            facts.code = "hp1".into();
            if kind == "opaque" {
                facts.categories = vec!["future".into()];
            }
            assert!(saved.visible(&facts), "{kind} equipment={equipment}");
        }
    }

    #[test]
    fn empty_mixed_branch_keeps_only_explicit_unlisted_members() {
        use crate::loot::{Facts, native::Profile};

        let membership = memberships();
        for equipment in [false, true] {
            let mut groups = sample();
            groups[0].equipment = equipment;
            for keep_q1 in [false, true] {
                let mut rule = Rule::for_code("Mixed", "hp2", equipment, false).unwrap();
                let (categories, items) = if equipment {
                    (&mut rule.equipment_category, &mut rule.equipment_item_code)
                } else {
                    (&mut rule.item_category, &mut rule.item_code)
                };
                categories.push("pots".into());
                if keep_q1 {
                    items.push("q1".into());
                }
                let mut selection = Selection::read(&rule, &groups, equipment, &membership);
                selection.toggle(Check::Full, std::iter::once("hp2"));
                assert!(selection.apply(&mut rule, equipment));
                let profile = Profile { name: "Mixed".into(), rules: vec![rule] };
                let saved = Profile::parse(&profile.encode().unwrap()).unwrap();
                let rule = &saved.rules[0];
                let (categories, items) = if equipment {
                    (&rule.equipment_category, &rule.equipment_item_code)
                } else {
                    (&rule.item_category, &rule.item_code)
                };
                if keep_q1 {
                    assert_eq!(categories.as_slice(), ["pots"]);
                    assert_eq!(items.as_slice(), ["q1"]);
                } else {
                    assert!(categories.is_empty() && items.is_empty());
                }
                let reopened = Selection::read(rule, &groups, equipment, &membership);
                assert_eq!(reopened.state(codes(&groups[0].children[0])), Check::Empty);
                for code in ["hp1", "hp2", "mp1", "q1", "q2"] {
                    let facts = Facts {
                        equipment: Some(equipment),
                        code: code.into(),
                        categories: vec!["pots".into(), "misc".into()],
                        ..Facts::default()
                    };
                    assert_eq!(saved.visible(&facts), !(keep_q1 && code == "q1"),
                        "equipment={equipment} keep_q1={keep_q1} code={code}");
                }
            }
        }
    }

    #[test]
    fn mixed_equipment_edit_never_turns_a_category_mismatch_into_a_hide() {
        use crate::loot::{Facts, native::Profile};

        let mut groups = sample();
        groups[0].equipment = true;
        let mut profile = Profile {
            name: "Gear".into(),
            rules: vec![Rule {
                name: "Mixed".into(),
                enabled: true,
                show: false,
                equipment_category: vec!["future".into(), "pots".into()],
                equipment_item_code: vec!["hp2".into(), "outside".into()],
                ..Rule::default()
            }],
        };
        let outside = Facts {
            equipment: Some(true),
            code: "outside".into(),
            categories: vec!["other".into()],
            ..Facts::default()
        };
        assert!(profile.visible(&outside));
        let rule = &mut profile.rules[0];
        let mut selection = Selection::read(rule, &groups, true, &Membership::default());
        assert_eq!(selection.state(std::iter::once("hp1")), Check::Empty);
        selection.toggle(Check::Empty, std::iter::once("mp1"));
        selection.apply(rule, true);
        let saved = Profile::parse(&profile.encode().unwrap()).unwrap();
        assert_eq!(saved.rules[0].equipment_category, ["future", "pots"]);
        assert_eq!(saved.rules[0].equipment_item_code, ["hp2", "mp1", "outside"]);
        assert!(saved.visible(&outside));
        assert!(saved.visible(&Facts { categories: Vec::new(), ..outside }));
    }

    #[test]
    fn name_input_requires_focus_and_obeys_layout_character_limit() {
        let mut editor = Editor::new(Rule::default());
        editor.text("ignored");
        editor.editing = true;
        editor.text("\u{e9}\u{8}A\nignored");
        assert_eq!(editor.rule.name, "A");
        assert!(!editor.editing);
        editor.editing = true;
        editor.text(&"\u{e9}".repeat(128));
        assert_eq!(editor.rule.name.len(), 63);
    }

    #[test]
    fn disabled_gold_is_absent_and_reenable_recovers_threshold() {
        let mut editor = Editor::new(Rule {
            gold_filter_value: Some(4307),
            ..Rule::default()
        });
        toggle_gold(&mut editor.rule, editor.gold);
        assert_eq!(editor.rule.gold_filter_value, None);
        editor.rule.show = true;
        toggle_gold(&mut editor.rule, editor.gold);
        assert_eq!(editor.rule.gold_filter_value, Some(4307));
    }
}
