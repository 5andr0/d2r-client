//! The editor window: items, hero, monsters, damage, assistant and settings.
//!
//! It only fills in what the tools and edits take; `tools` and `edits` check every value.

use std::sync::{Arc, Mutex};

use d2r_ui::draw::Rect;
use d2r_ui::text::HAlign;
use d2r_ui::ui::{Input, Ui, UiState};
use serde_json::{Value, json};

use super::ai::{Ask, assistant};
use super::calc::{DIFFICULTIES, monster_life, time_to_kill};
use super::damage::{ELEMENTS, Fight, Message, UNIT_MONSTER};
use super::data::{Data, LEGACY};
use super::describe::property_text;
use super::draft::{Draft, Preview};
use super::edits::{Edit, PAGE_CUBE, PAGE_INVENTORY, PAGE_STASH, Place, class_skills};
use super::hub::{Speaker, hub};
use super::kb::{self, Hit, Kind};
use super::kit::*;
use super::settings::{Engine, Hotkey, Provider, Speech};
use super::speech::{Phase, voice};
use super::{names, secret, tools, view, whisper};
use crate::presentation::Snapshot;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    Escape,
    Enter,
    Backspace { word: bool },
}

/// What the window has to do for the panel.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Wish {
    /// Save and leave the game, so that the queued changes are applied.
    LeaveGame,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Tab {
    #[default]
    Items,
    Hero,
    Monsters,
    Damage,
    Assistant,
    Voice,
    Settings,
}

pub const TABS: [(Tab, &str); 7] = [
    (Tab::Items, "Items"), (Tab::Hero, "Hero"), (Tab::Monsters, "Monsters"), (Tab::Damage, "Damage"),
    (Tab::Assistant, "Assistant"), (Tab::Voice, "Voice"), (Tab::Settings, "Settings"),
];

/// Item classes as groups of item types.
const CLASSES: [(&str, &[&str]); 25] = [
    ("All", &[]), ("Helms", &["helm"]), ("Armor", &["tors"]), ("Shields", &["shld"]), ("Gloves", &["glov"]), ("Belts", &["belt"]),
    ("Boots", &["boot"]), ("Rings", &["ring"]), ("Amulets", &["amul"]), ("Charms", &["char"]), ("Jewels", &["jewl"]),
    ("Runes", &["rune"]), ("Gems", &["gem"]), ("Swords", &["swor"]), ("Axes", &["axe"]), ("Maces", &["mace", "club", "hamm"]),
    ("Daggers", &["knif"]), ("Polearms", &["pole"]), ("Spears", &["spea"]), ("Staves", &["staf"]), ("Wands, orbs", &["wand", "orb", "scep"]),
    ("Bows", &["bow", "xbow"]), ("Claws", &["h2h"]), ("Throwing", &["thro", "jave", "tkni", "taxe"]), ("Potions", &["poti"]),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Source {
    Carried,
    Of(Kind),
}

const SOURCES: [(Source, &str); 5] = [
    (Source::Carried, "My items"), (Source::Of(Kind::Base), "Bases"), (Source::Of(Kind::Unique), "Uniques"),
    (Source::Of(Kind::SetItem), "Sets"), (Source::Of(Kind::Runeword), "Runewords"),
];

/// What a click in the left list chooses while the editor waits for it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Picking {
    Affix { prefix: bool, slot: usize },
    Runeword,
    Socket,
    Stat,
    /// The skill, class or monster of a stat.
    Parameter { stat: u16, kind: Kind },
}

const QUALITIES: [&str; 5] = ["normal", "superior", "magic", "rare", "crafted"];
const ROLLS: [&str; 4] = ["max", "average", "min", "random"];
const PLACES: [&str; 5] = ["auto", "inventory", "stash", "cube", "wear"];

#[derive(Default)]
struct Found {
    key: String,
    hits: Vec<Hit>,
}

#[derive(Default)]
struct HeroForm {
    /// The values the form started from, by field name.
    start: Vec<(&'static str, i64)>,
    values: Vec<(&'static str, i64)>,
    skills: Vec<(u32, i64, i64)>,
    character: String,
}

pub struct Panel {
    open: bool,
    tab: Tab,
    widgets: Widgets,
    state: UiState,
    source: Source,
    class: usize,
    found: Found,
    picking: Option<Picking>,
    draft: Option<Draft>,
    preview: (String, Result<Preview, String>),
    place: usize,
    hero: HeroForm,
    monster: Option<u32>,
    level: Option<u32>,
    count: i64,
    distance: i64,
    players: i64,
    areas: bool,
    builds: Vec<String>,
    /// Waits for a key for the open (true) or talk (false) hotkey.
    binding: Option<bool>,
    status: Arc<Mutex<Option<(bool, String)>>>,
    seen_lines: usize,
    /// The chosen row of the model list.
    model: String,
}

impl Default for Panel {
    fn default() -> Self {
        Self {
            open: false, tab: Tab::Items, widgets: Widgets::default(), state: UiState::default(), source: Source::Carried, class: 0,
            found: Found::default(), picking: None, draft: None, preview: (String::new(), Ok(Preview::default())), place: 0, hero: HeroForm::default(),
            monster: None, level: None, count: 5, distance: 6, players: 1, areas: false, builds: Vec::new(), binding: None,
            status: Arc::default(), seen_lines: 0, model: String::new(),
        }
    }
}

fn quality_color(quality: &str) -> Color {
    match quality {
        "magic" => [0.43, 0.43, 1.0, 1.0],
        "rare" => [1.0, 1.0, 0.39, 1.0],
        "set" => [0.0, 0.9, 0.2, 1.0],
        "unique" => [0.78, 0.70, 0.47, 1.0],
        "crafted" => [1.0, 0.66, 0.0, 1.0],
        _ => TEXT,
    }
}

pub fn element_color(element: usize) -> Color {
    [[0.92, 0.90, 0.86, 1.0], [0.62, 0.62, 1.0, 1.0], [1.0, 0.45, 0.2, 1.0], [1.0, 0.95, 0.35, 1.0], [0.45, 0.72, 1.0, 1.0], [0.4, 0.9, 0.35, 1.0]][element.min(5)]
}

pub fn thousands(n: i64) -> String {
    let digits = n.unsigned_abs().to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i) % 3 == 0 {
            out.push(' ');
        }
        out.push(c);
    }
    if n < 0 { format!("-{out}") } else { out }
}

impl Panel {
    pub fn is_open(&self) -> bool {
        self.open
    }

    pub fn tab(&self) -> Tab {
        self.tab
    }

    pub fn toggle(&mut self) {
        if self.open { self.close() } else { self.open = true }
    }

    pub fn show(&mut self, tab: Tab) {
        (self.open, self.tab) = (true, tab);
    }

    pub fn close(&mut self) {
        self.open = false;
        self.binding = None;
        self.picking = None;
        self.widgets.focus = None;
        self.state.clear_overlay_interaction();
    }

    /// A game ended or started: nothing of the old hero stays.
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    pub fn open_item(&mut self, item: &view::Item) {
        self.show(Tab::Items);
        self.source = Source::Carried;
        self.picking = None;
        self.draft = Some(Draft::of(item));
    }

    pub fn typed(&mut self, text: &str) {
        self.widgets.typed(text);
    }

    pub fn key(&mut self, key: Key) {
        match key {
            Key::Escape if self.binding.take().is_some() => {}
            Key::Escape if self.widgets.focus.take().is_some() => {}
            Key::Escape if self.picking.take().is_some() => {}
            Key::Escape => self.close(),
            Key::Enter => self.widgets.submitted = self.widgets.focus.clone(),
            Key::Backspace { word } => self.widgets.backspace(word),
        }
    }

    /// Takes the next key as a hotkey while the settings wait for one.
    pub fn bind(&mut self, hotkey: Hotkey) -> bool {
        if self.binding.is_none() {
            return false;
        }
        if !Hotkey::is_modifier(hotkey.key) {
            let open = self.binding.take() == Some(true);
            hub().change_settings(|s| if open { s.open = hotkey } else { s.talk = hotkey });
        }
        true
    }

    fn say(&self, result: Result<String, String>) {
        let (ok, text) = match result {
            Ok(t) => (true, t),
            Err(e) => (false, e),
        };
        *self.status.lock().unwrap_or_else(|e| e.into_inner()) = Some((ok, text));
    }

    /// Runs a tool on its own thread: it waits for the game server, the window must not.
    fn run(&self, tool: &'static str, arguments: Value, done: &'static str) {
        let status = self.status.clone();
        let _ = std::thread::Builder::new().name("theorycrafter action".into()).spawn(move || {
            let result = match tools::call(hub(), tool, &arguments) {
                Ok(v) => (true, v.get("queued").and_then(Value::as_str).map_or_else(|| done.to_string(), |q| format!("Waiting for the next game: {q}"))),
                Err(e) => (false, e),
            };
            *status.lock().unwrap_or_else(|e| e.into_inner()) = Some(result);
        });
    }

    fn queue(&self, edit: Edit) {
        self.say(tools::queued(hub(), edit).map(|v| format!("Waiting for the next game: {}", v["queued"].as_str().unwrap_or(""))));
    }

    pub fn draw(&mut self, ui: &mut Ui<'_>, size: [u32; 2], input: &Input, snapshot: &Snapshot) -> Option<Wish> {
        let scale = ui.px(1.0);
        let screen = [size[0] as f32 / scale, size[1] as f32 / scale];
        let (w, h) = ((screen[0] - 60.0).min(3500.0), (screen[1] - 60.0).min(2040.0));
        let origin = [(screen[0] - w) * 0.5 * scale, (screen[1] - h) * 0.5 * scale];
        let mut widgets = std::mem::take(&mut self.widgets);
        let mut k = Kit { ui, w: &mut widgets, origin, scale, pressed: input.pressed };
        let mut wish = None;
        k.frame(rect(0.0, 0.0, w, h), PANE, BORDER);
        k.fill(rect(3.0, 3.0, w - 6.0, 84.0), HEADER);
        k.title(rect(36.0, 3.0, 520.0, 84.0), "THEORYCRAFTER");
        let mut x = 600.0;
        for (tab, label) in TABS {
            let width = k.width(label, SIZE) + 60.0;
            if k.chip(&format!("tab/{label}"), rect(x, 16.0, width, 58.0), label, self.tab == tab, true) {
                self.tab = tab;
                self.picking = None;
            }
            x += width + 10.0;
        }
        if k.button("close", rect(w - 76.0, 16.0, 58.0, 58.0), "X", true) {
            self.close();
        }
        let body = rect(24.0, 104.0, w - 48.0, h - 104.0 - 96.0);
        match hub().data() {
            Err(e) => {
                k.label(body, &format!("The game tables cannot be read: {e}"), BAD);
            }
            Ok(data) => match self.tab {
                Tab::Items => self.items(&mut k, body, &data, snapshot),
                Tab::Hero => self.hero(&mut k, body, &data, snapshot),
                Tab::Monsters => self.monsters(&mut k, body, &data, snapshot),
                Tab::Damage => self.damage(&mut k, body, &data),
                Tab::Assistant => self.assistant(&mut k, body),
                Tab::Voice => self.voice(&mut k, body, &data, snapshot),
                Tab::Settings => self.settings(&mut k, body),
            },
        }
        if self.footer(&mut k, rect(24.0, h - 84.0, w - 48.0, 66.0)) {
            wish = Some(Wish::LeaveGame);
        }
        // Enter belongs to the field that was drawn in this frame.
        k.w.submitted = None;
        self.widgets = widgets;
        wish
    }

    fn footer(&mut self, k: &mut Kit, r: Rect) -> bool {
        let waiting = hub().queued();
        let (mut right, mut leave) = (r.right(), false);
        let mut button = |k: &mut Kit, name: &str, label: &str| {
            let w = k.width(label, SIZE) + 50.0;
            right -= w + 10.0;
            k.button(name, rect(right + 10.0, r.y, w, r.h), label, true)
        };
        if !waiting.is_empty() {
            leave = button(k, "apply", "Apply: save and leave");
            if button(k, "clear", "Drop all") {
                self.say(Ok(format!("{} changes dropped", hub().cancel_all())));
            }
            if button(k, "undo", "Undo last") && let Some(q) = hub().cancel(None) {
                self.say(hub().data().map(|d| format!("Taken back: {}", q.edit.describe(&d))));
            }
            let text = format!("{} waiting", waiting.len());
            let w = k.width(&text, SIZE) + 20.0;
            right -= w + 10.0;
            k.label(rect(right, r.y, w, r.h), &text, GOLD);
        }
        let status = self.status.lock().unwrap_or_else(|e| e.into_inner()).clone();
        let area = rect(r.x, r.y, right - r.x - 20.0, r.h);
        match status {
            Some((ok, text)) => k.label(area, &text, if ok { GOOD } else { BAD }),
            None if hub().hosted().is_none() => k.label(area, "Changes work only in a private local game. You can look around here.", MUTED),
            None => k.label(area, "Changes apply when you enter the game again. The save is backed up.", MUTED),
        }
        leave
    }

    // Items.

    fn items(&mut self, k: &mut Kit, r: Rect, data: &Data, snapshot: &Snapshot) {
        let (left, right) = (r.w * 0.31, r.w * 0.31);
        self.item_list(k, rect(r.x, r.y, left, r.h), data, snapshot);
        self.item_form(k, rect(r.x + left + 20.0, r.y, r.w - left - right - 40.0, r.h), data);
        self.item_preview(k, rect(r.right() - right, r.y, right, r.h), data, snapshot);
    }

    fn in_class(data: &Data, class: usize, code: &str) -> bool {
        let types = CLASSES[class].1;
        types.is_empty() || types.iter().any(|t| data.item_is(code, t))
    }

    /// Searches again only when the question changed.
    fn find(&mut self, key: String, search: impl FnOnce() -> Vec<Hit>) {
        if self.found.key != key {
            self.found = Found { hits: search(), key };
        }
    }

    fn item_list(&mut self, k: &mut Kit, r: Rect, data: &Data, snapshot: &Snapshot) {
        let mut y = r.y;
        if let Some(picking) = self.picking {
            self.pick_list(k, r, data, picking);
            return;
        }
        let labels: Vec<_> = SOURCES.iter().map(|s| s.1).collect();
        let (chosen, h) = k.chips("source", r.x, y, r.w, &labels, |i| SOURCES[i].0 == self.source);
        if let Some(i) = chosen {
            self.source = SOURCES[i].0;
        }
        y += h + 10.0;
        k.field("search", rect(r.x, y, r.w, 56.0), "Search by name, type or rune");
        y += 66.0;
        let query = k.w.value("search").to_string();
        if let Source::Of(kind) = self.source {
            let labels: Vec<_> = CLASSES.iter().map(|c| c.0).collect();
            let (chosen, h) = k.chips("class", r.x, y, r.w, &labels, |i| i == self.class);
            if let Some(i) = chosen {
                self.class = i;
            }
            y += h + 10.0;
            let class = self.class;
            self.find(format!("{kind:?}/{class}/{query}/{}", data.edition), || {
                let keep = |h: &Hit| match kind {
                    Kind::Base => Self::in_class(data, class, &h.key),
                    Kind::Unique => data.unique(&h.key).is_some_and(|u| Self::in_class(data, class, &u.code)),
                    Kind::SetItem => data.set_item(&h.key).is_some_and(|u| Self::in_class(data, class, &u.code)),
                    _ => class == 0 || data.runeword(&h.key).is_some_and(|w| {
                        data.bases.values().any(|b| Self::in_class(data, class, &b.code) && data.fits(&b.code, &w.include, &w.exclude))
                    }),
                };
                let mut hits: Vec<_> = kb::search(data, &query, Some(kind), usize::MAX).into_iter().filter(keep).collect();
                if query.trim().is_empty() {
                    hits.sort_by(|a, b| a.name.cmp(&b.name));
                }
                hits
            });
            let mut picked = None;
            let color = quality_color(match kind {
                Kind::Unique | Kind::Runeword => "unique",
                Kind::SetItem => "set",
                _ => "normal",
            });
            let hits = &self.found.hits;
            k.list("items", rect(r.x, y, r.w, r.bottom() - y), 88.0, hits.len(), |k, i, row| {
                if k.row(&format!("item/{i}"), row, i, &hits[i].name, &hits[i].note, color, false) {
                    picked = Some(i);
                }
            });
            if let Some(i) = picked {
                let key = self.found.hits[i].key.clone();
                self.draft = Some(Draft::new(match kind {
                    Kind::Unique => json!({ "unique": key }),
                    Kind::SetItem => json!({ "set": key }),
                    Kind::Runeword => {
                        // The best plain base of the word, which the player can exchange.
                        let word = data.runeword(&key);
                        let fits = |b: &&super::data::Base| word.is_some_and(|w| {
                            data.fits(&b.code, &w.include, &w.exclude) && data.max_sockets(b, 99) >= w.runes.len() as i64 && Self::in_class(data, self.class, &b.code)
                        });
                        let base = data.bases.values().filter(|b| b.spawnable).filter(fits).max_by_key(|b| b.level).map_or("", |b| b.code.as_str());
                        json!({ "code": base, "runeword": key })
                    }
                    _ => json!({ "code": key }),
                }));
            }
            return;
        }
        let wanted = super::data::norm(&query);
        let items: Vec<_> = view::items(snapshot).into_iter().filter(|i| super::data::norm(&format!("{} {}", i.name, i.base)).contains(&wanted)).collect();
        let chosen = self.draft.as_ref().and_then(|d| d.target.as_ref()).map(|t| t.id);
        let mut picked = None;
        k.list("carried", rect(r.x, y, r.w, r.bottom() - y), 88.0, items.len(), |k, i, row| {
            let item = &items[i];
            if k.row(&format!("carried/{i}"), row, i, &item.name, &format!("{}, {}", item.place.describe(), item.base), quality_color(item.quality), chosen == Some(item.id)) {
                picked = Some(i);
            }
        });
        if items.is_empty() {
            k.label(rect(r.x + 20.0, y + 10.0, r.w - 60.0, LINE), "No items. Open the stash to edit it.", MUTED);
        }
        if let Some(i) = picked {
            self.draft = Some(Draft::of(&items[i]));
        }
    }

    fn pick_list(&mut self, k: &mut Kit, r: Rect, data: &Data, picking: Picking) {
        let (title, kinds): (&str, &[Kind]) = match &picking {
            Picking::Affix { prefix: true, .. } => ("CHOOSE A PREFIX", &[Kind::Prefix]),
            Picking::Affix { .. } => ("CHOOSE A SUFFIX", &[Kind::Suffix]),
            Picking::Runeword => ("CHOOSE A RUNEWORD", &[Kind::Runeword]),
            Picking::Socket => ("CHOOSE A RUNE, GEM OR JEWEL", &[Kind::Base, Kind::Unique]),
            Picking::Stat => ("CHOOSE A STAT", &[Kind::Stat]),
            Picking::Parameter { kind, .. } => ("FOR WHICH ONE?", std::slice::from_ref(kind)),
        };
        k.title(rect(r.x, r.y, r.w - 220.0, 56.0), title);
        if k.button("pick/cancel", rect(r.right() - 200.0, r.y, 200.0, 56.0), "Cancel", true) {
            self.picking = None;
            return;
        }
        k.field("pick", rect(r.x, r.y + 68.0, r.w, 56.0), "Search");
        let query = k.w.value("pick").to_string();
        let Some(draft) = self.draft.as_ref() else { return };
        let code = draft.base(data).map(|b| b.code.clone()).unwrap_or_default();
        self.find(format!("{picking:?}/{code}/{query}/{}", data.edition), || {
            let keep = |h: &Hit| match picking {
                Picking::Affix { prefix, .. } => {
                    let list = if prefix { &data.prefixes } else { &data.suffixes };
                    list.iter().find(|a| a.id.to_string() == h.key).is_some_and(|a| data.fits(&code, &a.include, &a.exclude))
                }
                Picking::Runeword => data.runeword(&h.key).is_some_and(|w| data.fits(&code, &w.include, &w.exclude)),
                Picking::Socket if h.kind == Kind::Base => data.item_is(&h.key, "sock"),
                Picking::Socket => data.unique(&h.key).is_some_and(|u| data.item_is(&u.code, "sock")),
                Picking::Parameter { kind: Kind::Skill, .. } => h.note != "monster or item skill" || !query.is_empty(),
                _ => true,
            };
            kinds.iter().flat_map(|kind| kb::search(data, &query, Some(*kind), usize::MAX)).filter(keep).collect()
        });
        let hits = &self.found.hits;
        let mut picked = None;
        let y = r.y + 136.0;
        k.list("pick", rect(r.x, y, r.w, r.bottom() - y), 88.0, hits.len(), |k, i, row| {
            let (name, note) = if hits[i].kind == Kind::Stat && !hits[i].note.is_empty() { (&hits[i].note, &hits[i].name) } else { (&hits[i].name, &hits[i].note) };
            if k.row(&format!("pick/{i}"), row, i, name, note, TEXT, false) {
                picked = Some(i);
            }
        });
        if let Some(i) = picked {
            let hit = self.found.hits[i].clone();
            self.picked(data, picking, &hit);
            k.w.set("pick", "");
        }
    }

    fn picked(&mut self, data: &Data, picking: Picking, hit: &Hit) {
        let Some(draft) = self.draft.as_mut() else { return };
        self.picking = None;
        let id: u32 = hit.key.parse().unwrap_or(0);
        match picking {
            Picking::Affix { prefix, slot } => {
                let quality = draft.quality().to_string();
                let value = draft.spec.entry(quality.clone()).or_insert_with(|| json!({}));
                if quality == "magic" {
                    value[if prefix { "prefix" } else { "suffix" }] = json!(id);
                } else {
                    let key = if prefix { "prefixes" } else { "suffixes" };
                    let mut list = value[key].as_array().cloned().unwrap_or_default();
                    if slot < list.len() { list[slot] = json!(id) } else { list.push(json!(id)) }
                    value[key] = list.into();
                }
            }
            Picking::Runeword => {
                if !draft.replaces() || !matches!(draft.quality(), "normal" | "superior") {
                    draft.spec.remove("socketed");
                }
                draft.spec.remove("sockets");
                draft.spec.remove("socketed");
                draft.set("runeword", hit.key.clone());
            }
            Picking::Socket => {
                let mut list = draft.socketed();
                list.push(if hit.kind == Kind::Unique { json!({ "unique": hit.key }) } else { json!({ "code": hit.key }) });
                if draft.sockets() < list.len() as i64 {
                    draft.set("sockets", list.len() as i64);
                }
                draft.set("socketed", list);
                draft.spec.remove("runeword");
            }
            Picking::Stat => {
                let Some(stat) = data.stats.get(&id) else { return };
                let kind = match (stat.name.as_str(), stat.encode) {
                    ("item_addclassskills", _) => Some(Kind::Class),
                    ("item_addskill_tab" | "item_singleskill" | "item_nonclassskill" | "item_aura", _) | (_, 2 | 3) => Some(Kind::Skill),
                    _ => None,
                };
                match kind {
                    Some(kind) => self.picking = Some(Picking::Parameter { stat: id as u16, kind }),
                    None => draft.add_stat(id as u16, 0, 1),
                }
            }
            Picking::Parameter { stat, .. } => {
                let Some(info) = data.stats.get(&u32::from(stat)) else { return };
                let (param, value) = if info.name == "item_addskill_tab" {
                    let skill = data.skills.get(&id);
                    (u32::from(skill.and_then(|s| s.class).unwrap_or(0)) * 8 + skill.map_or(0, |s| (s.page - 1).clamp(0, 2)) as u32, 1)
                } else if matches!(info.encode, 2 | 3) {
                    // A skill at level 20: 20 charges or a chance of 10 percent.
                    (super::build::leveled_skill(20, i64::from(id)), if info.encode == 3 { 20 | (20 << 8) } else { 10 })
                } else {
                    (id, 1)
                };
                draft.add_stat(stat, param, value);
            }
        }
    }

    fn item_form(&mut self, k: &mut Kit, r: Rect, data: &Data) {
        let Some(draft) = self.draft.as_mut() else {
            k.frame(r, PANE, BORDER);
            k.label_as(rect(r.x, r.y + r.h * 0.4, r.w, LINE), "Choose an item on the left.", SIZE, MUTED, HAlign::Center);
            return;
        };
        let Some(base) = draft.base(data).cloned() else {
            k.label(rect(r.x, r.y, r.w, LINE), "This item is not in the tables.", BAD);
            return;
        };
        let mut y = r.y;
        let mut picking = self.picking;
        k.title(rect(r.x, y, r.w, 56.0), if draft.target.is_some() { "CHANGE THIS ITEM" } else { "NEW ITEM" });
        y += 64.0;
        // Base and its better or plainer versions.
        let tiers: Vec<_> = base.tiers.iter().filter(|t| !t.is_empty()).filter_map(|t| data.bases.get(t)).collect();
        if tiers.len() > 1 {
            let labels: Vec<_> = tiers.iter().map(|b| b.name.as_str()).collect();
            let (chosen, h) = k.chips("tier", r.x, y, r.w, &labels, |i| tiers[i].code == base.code);
            if let Some(i) = chosen {
                draft.set("code", tiers[i].code.clone());
            }
            y += h + 10.0;
        } else {
            k.label(rect(r.x, y, r.w, LINE), &base.name, TEXT);
            y += LINE + 6.0;
        }
        if base.compact {
            k.label(rect(r.x, y, r.w, LINE), "A simple item without quality, stats or sockets.", MUTED);
            return;
        }
        let quality = draft.quality().to_string();
        let (chosen, h) = k.chips("quality", r.x, y, r.w, &QUALITIES, |i| QUALITIES[i] == quality);
        if let Some(i) = chosen {
            match QUALITIES[i] {
                q @ ("magic" | "rare" | "crafted") => draft.identify(q, json!({})),
                q => draft.identify("quality", json!(q)),
            }
        }
        y += h + 10.0;
        if draft.replaces() {
            let roll = draft.text("roll").unwrap_or("max").to_string();
            k.label(rect(r.x, y, 170.0, LINE), "Rolls", MUTED);
            let (chosen, h) = k.chips("roll", r.x + 170.0, y, r.w - 170.0, &ROLLS, |i| ROLLS[i] == roll);
            if let Some(i) = chosen {
                draft.set("roll", ROLLS[i]);
            }
            y += h + 10.0;
        }
        // Numbers two by two, only those this item has.
        let armor = data.item_is(&base.code, "armo");
        let worn_out = armor || data.item_is(&base.code, "weap");
        let target = draft.target.clone().filter(|_| !draft.replaces());
        let range = |stat: &str| data.item_range(stat).map_or([0, 0], |r| [r.0.max(0), r.1]);
        let now_ethereal = draft.flag("ethereal").unwrap_or(target.as_ref().is_some_and(|t| t.ethereal));
        let up = |v: i64| if now_ethereal { v * 3 / 2 } else { v };
        let max_sockets = (i64::from(base.size[0] * base.size[1])).min(6) * i64::from(base.gem_sockets > 0);
        let durability = target.as_ref().and_then(|t| t.durability);
        let numbers = [
            (true, "ilvl", "Item level", target.as_ref().and_then(|t| t.level).map_or(99, i64::from), [1, 99], 1),
            (max_sockets > 0, "sockets", "Sockets", draft.sockets(), [0, max_sockets], 1),
            (armor, "defense", "Defense", target.as_ref().and_then(|t| t.defense).unwrap_or(up(base.ac[1])), range("armorclass"), 10),
            (worn_out && !base.no_durability, "max_durability", "Durability", durability.map_or(base.durability, |d| d.1), range("maxdurability"), 5),
            (base.stackable, "quantity", "Quantity", target.as_ref().and_then(|t| t.quantity).unwrap_or(base.max_stack), [0, 511], 10),
        ];
        let half = (r.w - 20.0) * 0.5;
        for (i, (_, key, label, start, range, step)) in numbers.into_iter().filter(|n| n.0).enumerate() {
            let x = r.x + (i % 2) as f32 * (half + 20.0);
            if i > 0 && i % 2 == 0 {
                y += 62.0;
            }
            k.label(rect(x, y, half * 0.45, 54.0), label, MUTED);
            let value = draft.number(key).unwrap_or(start);
            if let Some(next) = k.number(&format!("form/{key}"), rect(x + half * 0.45, y, half * 0.55, 54.0), value, range, step) {
                draft.set(key, next);
                if key == "max_durability" {
                    draft.set("durability", next);
                }
            }
        }
        y += 66.0;
        for (i, (key, label, value)) in [
            ("ethereal", "Ethereal", now_ethereal),
            ("identified", "Identified", draft.flag("identified").unwrap_or(target.as_ref().is_none_or(|t| t.identified))),
        ].into_iter().enumerate() {
            if k.check(key, rect(r.x + i as f32 * 320.0, y, 300.0, LINE), label, value) {
                draft.set(key, !value);
            }
        }
        y += LINE + 10.0;
        // Affix slots.
        if draft.replaces() && matches!(quality.as_str(), "magic" | "rare" | "crafted") {
            let slots = if quality == "magic" { 1 } else { 3 };
            let chosen = draft.spec.get(&quality).cloned().unwrap_or(Value::Null);
            for slot in 0..slots {
                for (side, prefix) in [true, false].into_iter().enumerate() {
                    let list = if prefix { &data.prefixes } else { &data.suffixes };
                    let id = if quality == "magic" { chosen[if prefix { "prefix" } else { "suffix" }].as_u64() } else { chosen[if prefix { "prefixes" } else { "suffixes" }][slot].as_u64() };
                    let affix = id.and_then(|i| list.iter().find(|a| u64::from(a.id) == i));
                    let text = affix.map_or_else(|| format!("+ {}", if prefix { "prefix" } else { "suffix" }), |a| {
                        format!("{}: {}", a.name, a.mods.iter().map(|m| property_text(data, &base.code, m)).collect::<Vec<_>>().join(", "))
                    });
                    let here = Picking::Affix { prefix, slot };
                    if k.chip(&format!("affix/{slot}/{side}"), rect(r.x + side as f32 * (half + 20.0), y, half, 54.0), &text, picking == Some(here), true) {
                        picking = Some(here);
                    }
                }
                y += 62.0;
            }
        }
        // Sockets and runeword.
        if max_sockets > 0 {
            let children = draft.socketed();
            let names: Vec<_> = children.iter().map(|c| format!("{}  x", super::edits::spec_name(c, data))).collect();
            let mut labels: Vec<&str> = names.iter().map(String::as_str).collect();
            if (children.len() as i64) < max_sockets {
                labels.push("+ rune, gem or jewel");
            }
            let word = draft.text("runeword").and_then(|w| data.runeword(w)).map(|w| format!("Runeword: {}", w.name));
            let plain = matches!(quality.as_str(), "normal" | "superior");
            if plain {
                labels.push(word.as_deref().unwrap_or("+ runeword"));
            }
            let adds = (children.len() as i64) < max_sockets;
            let (clicked, h) = k.chips("socket", r.x, y, r.w, &labels, |i| {
                picking == Some(Picking::Socket) && adds && i == names.len() || picking == Some(Picking::Runeword) && plain && i + 1 == labels.len()
            });
            match clicked {
                Some(i) if i < children.len() => {
                    let mut left = children;
                    left.remove(i);
                    draft.set("socketed", left);
                }
                Some(i) if adds && i == names.len() => picking = Some(Picking::Socket),
                Some(_) => picking = Some(Picking::Runeword),
                None => {}
            }
            y += h + 10.0;
        }
        // Stats.
        k.title(rect(r.x, y, r.w - 260.0, 54.0), if draft.replaces() { "EXTRA STATS" } else { "STATS" });
        if k.chip("stat/add", rect(r.right() - 240.0, y, 240.0, 54.0), "+ stat", matches!(picking, Some(Picking::Stat | Picking::Parameter { .. })), true) {
            picking = Some(Picking::Stat);
        }
        y += 62.0;
        let rows = draft.stats.clone();
        let (mut change, mut remove) = (None, None);
        k.list("stats", rect(r.x, y, r.w, r.bottom() - y), 62.0, rows.len(), |k, i, row| {
            let stat = rows[i];
            k.fill(row, ROWS[i % 2]);
            let wide = row.w * 0.34;
            k.label(rect(row.x + 14.0, row.y, row.w - wide - 90.0, row.h), &draft.stat_text(data, stat), TEXT);
            let info = data.stats.get(&u32::from(stat.id));
            // Only what the field of this save format holds can be entered.
            let range = info.map_or([stat.value; 2], |s| [s.item_range().0, s.item_range().1]);
            let name = format!("stat/{}/{}", stat.id, stat.param);
            if let Some(v) = k.number(&name, rect(row.right() - wide - 64.0, row.y + 4.0, wide, 54.0), stat.value, range, 1) {
                change = Some((i, v));
            }
            if k.button(&format!("{name}/remove"), rect(row.right() - 58.0, row.y + 4.0, 54.0, 54.0), "x", true) {
                remove = Some(stat);
            }
        });
        if let Some((i, v)) = change {
            draft.stats[i].value = v;
        }
        if let Some(stat) = remove {
            draft.remove_stat(stat);
        }
        if picking != self.picking {
            k.w.set("pick", "");
            k.w.focus = Some("pick".into());
        }
        self.picking = picking;
    }

    fn place(&self, data: &Data, draft: &Draft) -> Result<Place, String> {
        Ok(match PLACES[self.place] {
            "inventory" => Place::Page(PAGE_INVENTORY),
            "stash" => Place::Page(PAGE_STASH),
            "cube" => Place::Page(PAGE_CUBE),
            "wear" => {
                let base = draft.base(data).ok_or("choose an item")?;
                // Body locations by the item type's name for them.
                let slots = [("head", 1), ("neck", 2), ("tors", 3), ("rarm", 4), ("larm", 5), ("rrin", 6), ("belt", 8), ("feet", 9), ("glov", 10)];
                let locations: Vec<_> = base.types.iter().filter_map(|t| data.types.get(t)).flat_map(|t| &t.body_locs).collect();
                slots.iter().find(|s| locations.iter().any(|l| *l == s.0)).map(|s| Place::Worn(s.1)).ok_or("this item cannot be worn")?
            }
            _ => Place::Auto,
        })
    }

    fn item_preview(&mut self, k: &mut Kit, r: Rect, data: &Data, snapshot: &Snapshot) {
        let Some(draft) = self.draft.as_ref() else {
            k.frame(r, PANE, BORDER);
            return;
        };
        let key = format!("{}{:?}{:?}", draft.finished(), draft.target.as_ref().map(|t| t.id), data.edition);
        if self.preview.0 != key {
            self.preview = (key, draft.preview(data));
        }
        let buttons = 3.0 * 66.0 + LINE + 20.0;
        let text = rect(r.x, r.y + 64.0, r.w, r.h - 64.0 - buttons);
        // A change is compared with the item as it is, a new item with the one worn in its place.
        let worn = match (&draft.target, draft.base(data)) {
            (Some(t), _) => Some(t.clone()),
            (None, Some(base)) => {
                let same = |i: &view::Item| matches!(i.place, Place::Worn(l) if l <= 10) && base.types.iter().any(|t| !t.is_empty() && data.types.get(t).is_some_and(|t| {
                    let other = data.bases.get(&i.code).and_then(|b| data.types.get(&b.types[0]));
                    !t.body_locs[0].is_empty() && other.is_some_and(|o| o.body_locs[0] == t.body_locs[0])
                }));
                view::items(snapshot).into_iter().find(same)
            }
            _ => None,
        };
        let mut lines: Vec<(String, Color)> = Vec::new();
        match &self.preview.1 {
            Err(e) => {
                k.title(rect(r.x, r.y, r.w, 56.0), "NOT POSSIBLE");
                lines.extend(k.wrapped(e, text.w - 90.0).into_iter().map(|l| (l, BAD)));
            }
            Ok(p) => {
                k.label_as(rect(r.x, r.y, r.w, 56.0), &p.name, 42.0, quality_color(&p.quality), HAlign::Left);
                if p.name != p.base {
                    lines.push((p.base.clone(), MUTED));
                }
                let before = worn.as_ref().map(|w| view::lines(data, w)).unwrap_or_default();
                for l in &p.lines {
                    let new = worn.is_some() && !before.contains(l);
                    lines.extend(k.wrapped(l, text.w - 90.0).into_iter().map(|t| (t, if new { GOOD } else { TEXT })));
                }
                if let Some(worn) = &worn {
                    let lost: Vec<_> = before.iter().filter(|l| !p.lines.contains(l)).collect();
                    if !lost.is_empty() {
                        lines.push((String::new(), TEXT));
                        lines.push((if draft.target.is_some() { "Before:".into() } else { format!("Instead of {}:", worn.name) }, MUTED));
                        lines.extend(lost.iter().flat_map(|l| k.wrapped(l, text.w - 90.0)).map(|t| (t, BAD)));
                    }
                }
                for note in &p.notes {
                    lines.extend(k.wrapped(&format!("Note: {note}"), text.w - 90.0).into_iter().map(|l| (l, GOLD)));
                }
            }
        }
        k.lines("preview", text, &lines);
        let ready = self.preview.1.is_ok();
        let mut y = text.bottom() + 12.0;
        let (chosen, _) = k.chips("place", r.x, y, r.w, &PLACES, |i| i == self.place);
        y += LINE + 12.0;
        let half = (r.w - 10.0) * 0.5;
        let place = self.place(data, draft);
        if let Some(target) = draft.target.clone() {
            if k.button("do/change", rect(r.x, y, r.w, 58.0), "Change the item", ready && draft.changed()) {
                self.queue(draft.edit(Place::Auto));
            }
            y += 66.0;
            if k.button("do/copy", rect(r.x, y, half, 58.0), "Copy it", true) {
                match &place {
                    Ok(place) => self.queue(Edit::Copy { target: target.target(), place: *place }),
                    Err(e) => self.say(Err(e.clone())),
                }
            }
            if k.button("do/delete", rect(r.x + half + 10.0, y, half, 58.0), "Delete it", true) {
                self.queue(Edit::Delete { target: target.target() });
            }
        } else {
            if k.button("do/create", rect(r.x, y, r.w, 58.0), "Create with these values", ready) {
                match &place {
                    Ok(place) => self.queue(draft.edit(*place)),
                    Err(e) => self.say(Err(e.clone())),
                }
            }
            y += 66.0;
            let spec = draft.finished();
            let can_drop = ready && tools::droppable(data, &spec).is_some() && hub().hosted().is_some();
            if k.button("do/drop", rect(r.x, y, r.w, 58.0), if can_drop { "Drop one now, random rolls" } else { "Exact items come with the next game" }, can_drop) {
                self.run("create_item", json!({ "item": spec, "when": "now" }), "Dropped next to the hero");
            }
        }
        if let Some(i) = chosen {
            self.place = i;
        }
    }

    // Hero.

    fn load_hero(&mut self, data: &Data, s: &Snapshot) {
        let attribute = |id: u8| s.hud.attributes.get(&id).map_or(0, |v| i64::from(*v));
        let values = vec![
            ("level", attribute(12)), ("strength", attribute(0)), ("dexterity", attribute(2)), ("vitality", attribute(3)), ("energy", attribute(1)),
            ("stat_points", attribute(4)), ("skill_points", attribute(5)), ("gold", s.gold.map_or(0, i64::from)),
        ];
        let rank = |id: u32| s.skills.iter().flat_map(|k| &k.ranks).find(|r| u32::from(r.0) == id).map_or(0, |r| i64::from(r.1));
        let skills = s.hud.class.map(|c| class_skills(data, c)).unwrap_or_default();
        self.hero = HeroForm {
            start: values.clone(), values, skills: skills.into_iter().map(|id| (id, rank(id), rank(id))).collect(),
            character: hub().hosted().map(|h| h.character).unwrap_or_default(),
        };
        self.builds = super::builds_of(&self.hero.character);
    }

    fn hero(&mut self, k: &mut Kit, r: Rect, data: &Data, s: &Snapshot) {
        let character = hub().hosted().map(|h| h.character).unwrap_or_default();
        if self.hero.start.is_empty() || self.hero.character != character {
            self.load_hero(data, s);
        }
        let third = (r.w - 40.0) / 3.0;
        // Values.
        let mut y = r.y;
        k.title(rect(r.x, y, third, 56.0), "VALUES");
        y += 64.0;
        let stat_ids = [("strength", 0), ("dexterity", 2), ("vitality", 3), ("energy", 1), ("stat_points", 4), ("skill_points", 5), ("gold", 14)];
        for (key, value) in &mut self.hero.values {
            // The save's field widths are the limit; they differ between the 1.14d and the 3.4 format.
            let top = if *key == "level" { 99 } else { stat_ids.iter().find(|s| s.0 == *key).map_or(0, |s| data.hero_limit(s.1)) };
            k.label(rect(r.x, y, third * 0.45, 54.0), &key.replace('_', " "), TEXT);
            let step = if *key == "gold" { 10_000 } else { 1 };
            let low = i64::from(!key.contains("points") && *key != "gold");
            if let Some(v) = k.number(&format!("hero/{key}"), rect(r.x + third * 0.45, y, third * 0.55, 54.0), *value, [low, top], step) {
                *value = v;
            }
            y += 62.0;
        }
        let mut changes = serde_json::Map::new();
        for ((key, old), (_, new)) in self.hero.start.iter().zip(&self.hero.values) {
            if old != new {
                changes.insert((*key).into(), json!(new));
            }
        }
        let skills: serde_json::Map<_, _> = self.hero.skills.iter().filter(|s| s.1 != s.2).map(|s| (s.0.to_string(), json!(s.2))).collect();
        if !skills.is_empty() {
            changes.insert("skills".into(), skills.into());
        }
        let half = (third - 10.0) * 0.5;
        if k.button("hero/apply", rect(r.x, y, half, 58.0), "Change the hero", !changes.is_empty()) {
            self.queue(Edit::Hero(changes.into()));
        }
        if k.button("hero/reload", rect(r.x + half + 10.0, y, half, 58.0), "Reset the form", true) {
            self.load_hero(data, s);
        }
        y += 66.0;
        if k.button("hero/stats", rect(r.x, y, half, 58.0), "Free all stats", true) {
            self.queue(Edit::Hero(json!({ "reset_stats": true })));
        }
        if k.button("hero/skills", rect(r.x + half + 10.0, y, half, 58.0), "Free all skills", true) {
            self.queue(Edit::Hero(json!({ "reset_skills": true })));
        }
        y += 84.0;
        k.title(rect(r.x, y, third, 56.0), "RIGHT NOW");
        y += 64.0;
        for (i, (label, action)) in [("Heal", "heal"), ("Respec", "respec"), ("God mode on", "god_on"), ("God mode off", "god_off")].into_iter().enumerate() {
            let x = r.x + (i % 2) as f32 * (half + 10.0);
            if k.button(&format!("hero/now/{i}"), rect(x, y + (i / 2) as f32 * 66.0, half, 58.0), label, hub().hosted().is_some()) {
                self.run("hero_command", json!({ "action": action }), "Done");
            }
        }
        // Skills.
        let x = r.x + third + 20.0;
        k.title(rect(x, r.y, third, 56.0), "SKILL POINTS");
        let skills = &mut self.hero.skills;
        let rows: Vec<_> = skills.clone();
        let mut change = None;
        k.list("skills", rect(x, r.y + 64.0, third, r.h - 64.0), 62.0, rows.len(), |k, i, row| {
            let (id, _, points) = rows[i];
            k.fill(row, ROWS[i % 2]);
            let Some(skill) = data.skills.get(&id) else { return };
            k.label(rect(row.x + 14.0, row.y, row.w * 0.58, row.h), &skill.name, if points > 0 { LIGHT } else { TEXT });
            if let Some(v) = k.number(&format!("skill/{id}"), rect(row.right() - row.w * 0.36, row.y + 4.0, row.w * 0.35, 54.0), points, [0, skill.max_level.max(1)], 1) {
                change = Some((i, v));
            }
        });
        if let Some((i, v)) = change {
            skills[i].2 = v;
        }
        // Speeds, resistances and builds.
        let x = r.x + 2.0 * (third + 20.0);
        k.title(rect(x, r.y, third, 56.0), "SPEEDS AND RESISTANCES");
        let mut lines: Vec<(String, Color)> = view::speeds(data, s).into_iter().map(|(speed, bonus, frames, next)| {
            let next = next.map_or(" (fastest)".into(), |n| format!(", next at {n}"));
            (format!("{} {bonus}: {} frames{next}", speed.label(), frames.unwrap_or(0)), TEXT)
        }).collect();
        for (name, value) in ["Fire", "Cold", "Lightning", "Poison"].into_iter().zip(view::resistances(s)) {
            if let Some(v) = value {
                lines.push((format!("{name} resistance {v} (before the cap)"), if v < 75 { BAD } else { GOOD }));
            }
        }
        k.lines("speeds", rect(x, r.y + 64.0, third, 420.0), &lines);
        let mut y = r.y + 510.0;
        k.title(rect(x, y, third, 56.0), "STORED BUILDS");
        y += 64.0;
        k.field("build", rect(x, y, third - 190.0, 56.0), "Name of the build");
        let named = k.submitted("build");
        if (k.button("build/store", rect(x + third - 180.0, y, 180.0, 56.0), "Store", true) || named) && !k.w.value("build").trim().is_empty() {
            match super::build_name(k.w.value("build")) {
                Ok(name) => self.queue(Edit::SaveBuild(name)),
                Err(e) => self.say(Err(e)),
            }
        }
        y += 68.0;
        let builds = self.builds.clone();
        let mut load = None;
        k.list("builds", rect(x, y, third, r.bottom() - y), 62.0, builds.len(), |k, i, row| {
            if k.row(&format!("build/{i}"), row, i, &builds[i], "click to load", TEXT, false) {
                load = Some(i);
            }
        });
        if let Some(i) = load {
            self.queue(Edit::LoadBuild(builds[i].clone()));
        }
    }

    // Monsters and areas.

    fn monsters(&mut self, k: &mut Kit, r: Rect, data: &Data, s: &Snapshot) {
        let left = r.w * 0.40;
        let (chosen, _) = k.chips("monster/kind", r.x, r.y, left, &["Monsters", "Areas"], |i| (i == 1) == self.areas);
        if let Some(i) = chosen {
            self.areas = i == 1;
        }
        k.field("monster/search", rect(r.x, r.y + 60.0, left, 56.0), "Search");
        let query = k.w.value("monster/search").to_string();
        let kind = if self.areas { Kind::Level } else { Kind::Monster };
        self.find(format!("{kind:?}/{query}/{}", data.edition), || kb::search(data, &query, Some(kind), usize::MAX));
        let current = if self.areas { self.level } else { self.monster };
        let hits = &self.found.hits;
        let mut picked = None;
        k.list("monsters", rect(r.x, r.y + 128.0, left, r.h - 128.0), 62.0, hits.len(), |k, i, row| {
            if k.row(&format!("monster/{i}"), row, i, &hits[i].name, &hits[i].note, TEXT, current.is_some_and(|c| c.to_string() == hits[i].key)) {
                picked = Some(i);
            }
        });
        if let Some(i) = picked {
            let id = self.found.hits[i].key.parse().ok();
            if self.areas { self.level = id } else { self.monster = id }
        }
        let x = r.x + left + 30.0;
        let w = r.right() - x;
        let live = hub().hosted().is_some();
        let mut y = r.y;
        if self.areas {
            let Some(level) = self.level.and_then(|id| data.levels.iter().find(|l| l.id == id)) else {
                k.label(rect(x, y, w, LINE), "Choose an area to go there.", MUTED);
                return;
            };
            k.title(rect(x, y, w, 56.0), &level.name);
            k.label(rect(x, y + 64.0, w, LINE), &format!("Act {}, monster level {} / {} / {}", level.act, level.monster_level[0], level.monster_level[1], level.monster_level[2]), TEXT);
            if k.button("travel", rect(x, y + 130.0, 420.0, 58.0), "Go there", live) {
                self.run("travel", json!({ "area": level.id.to_string() }), "Arrived");
            }
            return;
        }
        if let Some(m) = self.monster.and_then(|id| data.monsters.iter().find(|m| m.id == id)) {
            k.title(rect(x, y, w, 56.0), &m.name);
            y += 64.0;
            k.label(rect(x, y, 300.0, 54.0), "Players", MUTED);
            if let Some(v) = k.number("monster/players", rect(x + 300.0, y, 360.0, 54.0), self.players, [1, 8], 1) {
                self.players = v;
            }
            y += 70.0;
            // In nightmare and hell a monster has the level of its area, a boss its own.
            let area = s.hero_level.or(s.world_level).and_then(|l| data.levels.iter().find(|x| x.id == u32::from(l)));
            let dps = hub().log(|log| log.fight.parts.map(|p| p / log.fight.seconds.max(1.0)));
            let columns = [0.0, 0.13, 0.24, 0.44, 0.535, 0.63, 0.725, 0.82, 0.91];
            let table = |k: &mut Kit, y: f32, cells: &[(String, Color)]| {
                for (i, (text, color)) in cells.iter().enumerate() {
                    let next = columns.get(i + 1).copied().unwrap_or(1.0);
                    k.label_as(rect(x + columns[i] * w, y, (next - columns[i]) * w - 10.0, LINE), text, 30.0, *color, HAlign::Left);
                }
            };
            let mut head: Vec<_> = ["", "Level", "Life"].map(|t| (t.to_string(), MUTED)).into();
            head.extend(ELEMENTS.iter().enumerate().map(|(i, e)| ((*e).to_string(), element_color(i))));
            table(k, y, &head);
            y += LINE;
            let mut kill = Vec::new();
            for (d, name) in DIFFICULTIES.iter().enumerate() {
                let level = if d == 0 || m.boss { m.level[d] } else { area.map(|a| a.monster_level[d]).filter(|l| *l > 0).unwrap_or(m.level[d]) };
                let life = monster_life(data, m, d, Some(level), self.players);
                let mut cells = vec![((*name).to_string(), TEXT), (level.to_string(), TEXT), (life.map_or("?".into(), |[a, b]| if a == b { thousands(a) } else { format!("{} to {}", thousands(a), thousands(b)) }), TEXT)];
                cells.extend(m.resist[d].iter().map(|v| (v.to_string(), if *v >= 100 { BAD } else if *v > 0 { GOLD } else { TEXT })));
                k.fill(rect(x, y, w, LINE), ROWS[d % 2]);
                table(k, y, &cells);
                y += LINE;
                if let Some(seconds) = life.and_then(|l| time_to_kill(l[1], m.resist[d], dps)) {
                    kill.push(format!("{name} {seconds:.1} s"));
                }
            }
            y += 10.0;
            let text = if kill.is_empty() { "Hit something and this shows how long this monster takes.".into() } else { format!("At the last fight's damage: {}", kill.join(", ")) };
            k.label(rect(x, y, w, LINE), &text, MUTED);
            y += 74.0;
            let third = (w - 40.0) / 3.0;
            for (i, (label, value, top)) in [("Count", &mut self.count, 40), ("Distance", &mut self.distance, 20)].into_iter().enumerate() {
                let at = x + i as f32 * (third + 20.0);
                k.label(rect(at, y, third * 0.4, 54.0), label, MUTED);
                if let Some(v) = k.number(&format!("monster/{label}"), rect(at + third * 0.4, y, third * 0.6, 54.0), *value, [1, top], 1) {
                    *value = v;
                }
            }
            y += 70.0;
            let body = json!({ "monster": m.id.to_string(), "count": self.count, "distance": self.distance });
            if k.button("monster/spawn", rect(x, y, third, 58.0), "Spawn", live) {
                self.run("spawn_monsters", body.clone(), "Spawned");
            }
            if k.button("monster/corpses", rect(x + third + 20.0, y, third, 58.0), "Spawn corpses", live) {
                let mut body = body;
                body["corpses"] = json!(true);
                self.run("spawn_monsters", body, "Spawned");
            }
        } else {
            k.label(rect(x, y, w, LINE), "Choose a monster to see its life and resistances and to spawn it.", MUTED);
        }
        if k.button("monster/kill", rect(x, r.bottom() - 60.0, 560.0, 58.0), "Kill all monsters nearby", live) {
            self.run("kill_monsters", json!({}), "Killed");
        }
    }

    // Damage.

    fn damage(&mut self, k: &mut Kit, r: Rect, data: &Data) {
        let name = |class: i32| u32::try_from(class).ok().and_then(|c| data.monsters.iter().find(|m| m.id == c)).map_or_else(|| "unknown".to_string(), |m| m.name.clone());
        let half = (r.w - 30.0) * 0.5;
        let (fight, session, entries) = hub().log(|log| {
            let entries: Vec<_> = log.entries.iter().rev().take(400).map(|e| match e.message {
                Message::Hit(h) => {
                    let strongest = (0..6).max_by_key(|i| h.parts[*i]).unwrap_or(0);
                    let parts: Vec<_> = h.parts.iter().enumerate().filter(|p| *p.1 > 0).map(|(i, p)| format!("{} {}", ELEMENTS[i], p / 256)).collect();
                    let victim = if h.victim_kind == UNIT_MONSTER { Some(h.victim_class) } else { None };
                    (e.at.as_secs_f64(), victim, h.total / 256, parts.join(", "), strongest)
                }
                Message::Kill { victim_class, .. } => (e.at.as_secs_f64(), Some(victim_class), -1, String::new(), 0),
            }).collect();
            (log.fight.clone(), log.session.clone(), entries)
        });
        let mut y = r.y;
        for (title, f) in [("LAST FIGHT", &fight), ("SESSION", &session)] {
            k.title(rect(r.x, y, half, 56.0), title);
            y += 60.0;
            y = Self::fight(k, rect(r.x, y, half, 0.0), f) + 24.0;
        }
        let mut victims: Vec<_> = session.by_victim.iter().collect();
        victims.sort_by(|a, b| b.1.total_cmp(a.1));
        let rows: Vec<_> = victims.into_iter().map(|(c, d)| (format!("{}: {}", name(*c), thousands(d.round() as i64)), TEXT)).collect();
        k.lines("victims", rect(r.x, y, half, (r.bottom() - 70.0 - y).max(0.0)), &rows);
        let third = (half - 20.0) / 3.0;
        if k.button("damage/reset", rect(r.x, r.bottom() - 58.0, third, 58.0), "Start again", true) {
            hub().log(|log| log.clear());
        }
        if k.button("damage/export", rect(r.x + third + 10.0, r.bottom() - 58.0, third, 58.0), "Write CSV", true) {
            self.say(tools::export_log(hub()).map(|p| format!("Written: {p}")));
        }
        let settings = hub().settings();
        if k.check("damage/numbers", rect(r.x + 2.0 * (third + 10.0), r.bottom() - 58.0, third, 58.0), "Numbers in the world", settings.numbers) {
            hub().change_settings(|s| s.numbers = !s.numbers);
        }
        let x = r.x + half + 30.0;
        k.title(rect(x, r.y, half, 56.0), "LOG");
        k.list("log", rect(x, r.y + 60.0, half, r.h - 60.0), LINE, entries.len(), |k, i, row| {
            let (at, victim, total, parts, strongest) = &entries[i];
            k.fill(row, ROWS[i % 2]);
            k.label_as(rect(row.x + 10.0, row.y, 130.0, row.h), &format!("{at:.1} s"), 28.0, MUTED, HAlign::Left);
            let who = victim.map_or("You".to_string(), &name);
            k.label_as(rect(row.x + 150.0, row.y, row.w * 0.33, row.h), &who, 30.0, if victim.is_none() { BAD } else { TEXT }, HAlign::Left);
            let (text, color) = if *total < 0 { ("killed".to_string(), GOLD) } else { (format!("{}  ({parts})", thousands((*total).into())), element_color(*strongest)) };
            k.label_as(rect(row.x + 160.0 + row.w * 0.33, row.y, row.w * 0.67 - 170.0, row.h), &text, 30.0, color, HAlign::Left);
        });
    }

    /// A fight's numbers and its bar of elements. Returns the lower end.
    fn fight(k: &mut Kit, r: Rect, f: &Fight) -> f32 {
        let line = format!("{} damage, {} per second, {} hits, {} kills", thousands(f.total.round() as i64), thousands(f.dps().round() as i64), f.hits, f.kills);
        k.label(rect(r.x, r.y, r.w, LINE), &line, LIGHT);
        k.label(rect(r.x, r.y + LINE, r.w, LINE), &format!("Biggest hit {}, taken {}, {:.1} seconds", thousands(f.biggest.round() as i64), thousands(f.taken.round() as i64), f.seconds), TEXT);
        let mut y = r.y + 2.0 * LINE + 6.0;
        k.fill(rect(r.x, y, r.w, 30.0), ROWS[1]);
        let sum: f64 = f.parts.iter().sum();
        let mut x = r.x;
        let mut words = Vec::new();
        for (i, part) in f.parts.iter().enumerate().filter(|p| *p.1 > 0.0 && sum > 0.0) {
            let w = (part / sum) as f32 * r.w;
            k.fill(rect(x, y, w, 30.0), element_color(i));
            x += w;
            words.push(format!("{} {:.0}%", ELEMENTS[i], part / sum * 100.0));
        }
        y += 34.0;
        k.label_as(rect(r.x, y, r.w, 40.0), &words.join(", "), 28.0, MUTED, HAlign::Left);
        y + 40.0
    }

    // Assistant.

    fn assistant(&mut self, k: &mut Kit, r: Rect) {
        let settings = hub().settings();
        let busy = assistant().busy();
        let providers = [Provider::Codex, Provider::Claude];
        let labels: Vec<_> = providers.iter().map(|p| p.title()).collect();
        let (chosen, _) = k.chips("provider", r.x, r.y, r.w * 0.4, &labels, |i| providers[i] == settings.provider);
        if let Some(i) = chosen && providers[i] != settings.provider {
            hub().change_settings(|s| s.provider = providers[i]);
            assistant().renew();
        }
        let hint = format!("Hold {} and speak. In the chat, start a line with ? to ask.", settings.talk.text());
        k.label_as(rect(r.x + r.w * 0.4, r.y, r.w * 0.6, LINE), &hint, 30.0, MUTED, HAlign::Right);
        let mut lines: Vec<(String, Color)> = Vec::new();
        for l in hub().lines() {
            let (who, color) = match l.speaker {
                Speaker::Player => ("You: ", LIGHT),
                Speaker::Assistant => ("", TEXT),
                Speaker::Heard => ("   heard: ", MUTED),
                Speaker::Tool => ("   uses ", MUTED),
                Speaker::Notice => ("", GOOD),
                Speaker::Problem => ("", BAD),
            };
            lines.extend(k.wrapped(&format!("{who}{}", l.text), r.w - 100.0).into_iter().map(|t| (t, color)));
        }
        if lines.is_empty() {
            for t in [
                "Ask about items, skills, monsters, breakpoints or your hero, or have things made:",
                "   Spawn ten zombies and give me a perfect Shako.",
                "   What does my next cast rate breakpoint need?",
                "   How long does Baal take in hell with eight players at my damage?",
                "The assistant uses your Codex or Claude Code login and can only use the tools of this mod.",
            ] {
                lines.push((t.into(), MUTED));
            }
        }
        if busy {
            lines.push(("...".into(), MUTED));
        }
        let view = rect(r.x, r.y + 66.0, r.w, r.h - 66.0 - 76.0);
        if lines.len() != self.seen_lines {
            // New lines are at the end: a large offset is cut to the end by the list.
            self.seen_lines = lines.len();
            k.scroll_to_end("conversation");
        }
        k.lines("conversation", view, &lines);
        let y = r.bottom() - 60.0;
        k.field("ask", rect(r.x, y, r.w - 660.0, 60.0), "Ask or order something");
        let entered = k.submitted("ask");
        if k.button("ask/send", rect(r.right() - 645.0, y, 205.0, 60.0), "Send", !busy) || entered && !busy {
            let text = k.w.value("ask").trim().to_string();
            if !text.is_empty() {
                assistant().ask(Ask::Text(text));
                k.w.set("ask", "");
            }
        }
        if k.button("ask/stop", rect(r.right() - 430.0, y, 205.0, 60.0), "Stop", busy) {
            assistant().stop();
        }
        if k.button("ask/new", rect(r.right() - 215.0, y, 215.0, 60.0), "New talk", true) {
            assistant().renew();
            hub().clear_lines();
        }
    }

    // Voice.

    fn voice(&mut self, k: &mut Kit, r: Rect, data: &Data, snapshot: &Snapshot) {
        let s = hub().settings();
        let half = (r.w - 60.0) * 0.5;
        let x = r.x + half + 60.0;
        let mut y = r.y;
        k.title(rect(r.x, y, half, 56.0), "WHO WRITES DOWN YOUR WORDS");
        y += 60.0;
        let choices = [
            (Speech::CodexLive, "Codex, while you speak", "Needs a Codex login. Experimental."),
            (Speech::Codex, "Codex, after you speak", "Needs a Codex login."),
            (Speech::Whisper, "Whisper on this computer", "Needs the downloads on the right. Nothing you say leaves the computer."),
        ];
        for (i, (speech, title, note)) in choices.into_iter().enumerate() {
            let row = rect(r.x, y, half, 84.0);
            if k.row(&format!("speech/{i}"), row, i, title, note, if s.speech == speech { LIGHT } else { TEXT }, s.speech == speech) && s.speech != speech {
                hub().change_settings(|s| s.speech = speech);
                voice().renew();
            }
            y += 86.0;
        }
        y += 14.0;
        for (key, label, on) in [("check", "Show me the words before they are sent", s.check_words), ("names", "Put misheard game names right", s.fix_names)] {
            if k.check(&format!("voice/{key}"), rect(r.x, y, half, LINE), label, on) {
                hub().change_settings(|s| if key == "check" { s.check_words = !s.check_words } else { s.fix_names = !s.fix_names });
            }
            y += LINE + 8.0;
        }
        y += 12.0;
        k.title(rect(r.x, y, half, 56.0), "TRY IT");
        y += 60.0;
        k.label(rect(r.x, y, half, LINE), &format!("Hold {} and speak. On this tab nothing is sent.", s.talk.text()), TEXT);
        y += LINE + 6.0;
        let last = voice().view().last;
        let (text, heard) = (names::joined(&last), super::speech::heard(&last));
        let written = if last.is_empty() { "Your words appear here.".to_string() } else { text };
        let box_height = 214.0;
        k.frame(rect(r.x, y, half, box_height), PANE, BORDER);
        for (i, line) in k.wrapped(&written, half - 40.0).into_iter().take(2).enumerate() {
            k.label(rect(r.x + 18.0, y + 8.0 + i as f32 * 44.0, half - 30.0, 44.0), &line, if last.is_empty() { MUTED } else { LIGHT });
        }
        if let Some(heard) = heard {
            for (i, line) in k.wrapped(&format!("Heard: {heard}"), half - 40.0).into_iter().take(2).enumerate() {
                k.label(rect(r.x + 18.0, y + 104.0 + i as f32 * 44.0, half - 30.0, 44.0), &line, MUTED);
            }
        }
        y += box_height + 24.0;
        k.title(rect(r.x, y, half, 56.0), "OTHER DICTATION");
        y += 60.0;
        for line in k.wrapped("Claude Desktop's Quick write, or any other dictation, puts your words on the clipboard. Paste them on the Assistant tab with Ctrl+V. Give it these names so that it knows them:", half) {
            k.label(rect(r.x, y, half, 44.0), &line, MUTED);
            y += 44.0;
        }
        y += 8.0;
        if k.button("voice/copy", rect(r.x, y, 520.0, 58.0), "Copy game names", true) {
            let list: Vec<_> = names::likely(data, Some(snapshot)).into_iter().take(200).collect();
            self.say(crate::loot::store::set_clipboard_text(&list.join("\n")).map(|()| format!("{} names are on the clipboard.", list.len())));
        }
        self.whisper(k, rect(x, r.y, half, r.h), &s);
    }

    fn whisper(&mut self, k: &mut Kit, r: Rect, s: &super::settings::Settings) {
        let mut y = r.y;
        k.title(rect(r.x, y, r.w, 56.0), "WHISPER PROGRAM");
        y += 60.0;
        let engines = [(Engine::Processor, "Processor"), (Engine::Nvidia, "NVIDIA graphics card"), (Engine::Own, "My own")];
        let (chosen, height) = k.chips("engine", r.x, y, r.w, &engines.map(|e| e.1), |i| engines[i].0 == s.engine);
        if let Some(i) = chosen && engines[i].0 != s.engine {
            hub().change_settings(|s| s.engine = engines[i].0);
            voice().renew();
        }
        y += height + 10.0;
        match whisper::PROGRAMS.iter().find(|p| p.engine == s.engine) {
            Some(p) => {
                let note = if !cfg!(windows) {
                    "The downloads are for Windows. Choose your own program.".to_string()
                } else if p.engine == Engine::Nvidia && !whisper::nvidia_present() {
                    "This computer has no NVIDIA driver.".into()
                } else {
                    format!("{} to download, {} on the disk.", bytes(p.size), bytes(p.unpacked))
                };
                let usable = cfg!(windows) && (p.engine != Engine::Nvidia || whisper::nvidia_present());
                match self.transfer(k, rect(r.x, y, r.w, 58.0), p.key(), &note, p.installed(), usable) {
                    Some(true) => p.download(),
                    Some(false) => {
                        voice().renew();
                        self.say(p.remove().map(|()| "The program was removed.".into()));
                    }
                    None => {}
                }
            }
            None => {
                if let Some(path) = self.setting(k, rect(r.x, y, r.w, 58.0), "voice/program", "Path of whisper-server", &s.whisper_path, "a build for your graphics card") {
                    hub().change_settings(|s| s.whisper_path = path);
                    voice().renew();
                }
            }
        }
        y += 70.0;
        k.title(rect(r.x, y, r.w, 56.0), "SPEECH MODEL");
        y += 60.0;
        // One row for each model that can be had or is there, with its key, size and note.
        let mut rows: Vec<(String, String, String, u64)> =
            whisper::MODELS.iter().map(|m| (m.file.to_string(), m.title.to_string(), m.note.to_string(), m.size)).collect();
        rows.extend(whisper::other_models().into_iter().map(|(file, size)| (file.clone(), file, "your own choice".into(), size)));
        if std::path::Path::new(&s.whisper_model).is_absolute() {
            rows.push((s.whisper_model.clone(), s.whisper_model.clone(), "a file of yours".into(), 0));
        }
        let found = whisper::found();
        let remotes = found.iter().flatten().flatten().filter(|m| !rows.iter().any(|r| r.0 == m.file())).cloned().collect::<Vec<_>>();
        rows.extend(remotes.iter().map(|m| (m.file(), m.path.clone(), "found on Hugging Face".into(), m.size)));
        if !rows.iter().any(|r| r.0 == self.model) {
            self.model = if s.whisper_model.is_empty() { "ggml-base.bin".into() } else { s.whisper_model.clone() };
        }
        let bottom = 3.0 * 68.0 + 76.0;
        let view = rect(r.x, y, r.w, r.bottom() - y - bottom);
        let mut pick = None;
        k.list("models", view, 52.0, rows.len(), |k, i, at| {
            let (key, title, note, size) = &rows[i];
            let there = whisper::model_path(key).is_some();
            let used = there && *key == s.whisper_model;
            let state = if used { "in use".into() } else if there { "downloaded".into() } else { bytes(*size) };
            let color = if used { GOOD } else if there { LIGHT } else { TEXT };
            if k.row(&format!("model/{key}"), at, i, title, &format!("{note}, {state}"), color, self.model == *key) {
                pick = Some(key.clone());
            }
        });
        if let Some(key) = pick {
            self.model = key;
        }
        y = view.bottom() + 12.0;
        let key = self.model.clone();
        let there = whisper::model_path(&key).is_some();
        let used = key == s.whisper_model;
        let row = rect(r.x, y, r.w - if there { 285.0 } else { 0.0 }, 58.0);
        let title = rows.iter().find(|r| r.0 == key).map_or("", |r| &r.1).to_string();
        match self.transfer(k, row, &key, &title, there, true) {
            Some(true) => match (whisper::MODELS.iter().find(|m| m.file == key), remotes.iter().find(|m| m.file() == key)) {
                (Some(m), _) => whisper::download_model(m),
                (_, Some(m)) => whisper::download_remote(m),
                _ => {}
            },
            Some(false) => {
                voice().renew();
                self.say(whisper::remove_model(&key).map(|()| "The model was removed.".into()));
            }
            None => {}
        }
        if there && k.button("model/use", rect(r.right() - 270.0, y, 270.0, 58.0), if used { "In use" } else { "Use" }, !used) {
            hub().change_settings(|s| (s.whisper_model, s.speech) = (key.clone(), Speech::Whisper));
            voice().renew();
        }
        y += 76.0;
        let side = 270.0;
        k.field("voice/custom", rect(r.x, y, r.w - side - 10.0, 58.0), "Other model: owner/repository, a link or a .bin file");
        let entered = k.submitted("voice/custom");
        if k.button("voice/find", rect(r.right() - side, y, side, 58.0), "Find", true) || entered {
            match whisper::find(k.w.value("voice/custom")) {
                Ok(Some(path)) => {
                    let path = path.to_string_lossy().into_owned();
                    self.model = path.clone();
                    hub().change_settings(|s| (s.whisper_model, s.speech) = (path, Speech::Whisper));
                    voice().renew();
                }
                Ok(None) => {}
                Err(e) => self.say(Err(e)),
            }
        }
        if let Some(Err(e)) = &found {
            k.label_as(rect(r.x, y - 26.0, r.w, 24.0), e, 24.0, BAD, HAlign::Left);
        }
        y += 68.0;
        let stored = secret::present();
        k.secret_field("voice/token", rect(r.x, y, r.w - side - 10.0, 58.0), if stored { "A Hugging Face token is stored" } else { "Hugging Face token, only for models that ask for it" });
        let typed = !k.w.value("voice/token").trim().is_empty();
        let entered = k.submitted("voice/token") && typed;
        if k.button("voice/token/save", rect(r.right() - side, y, side, 58.0), if stored && !typed { "Forget" } else { "Save" }, stored || typed) || entered {
            if typed {
                self.say(secret::store(k.w.value("voice/token")).map(|()| "The token is stored encrypted and sent only to huggingface.co.".into()));
                k.w.set("voice/token", "");
            } else {
                secret::remove();
                self.say(Ok("The token was deleted.".into()));
            }
        }
        y += 68.0;
        if let Some(language) = self.setting(k, rect(r.x, y, r.w, 58.0), "voice/language", "Language of your speech", &s.language, "any, recognized by itself") {
            hub().change_settings(|s| s.language = language.to_lowercase().chars().filter(char::is_ascii_lowercase).take(3).collect());
        }
    }

    /// A label and a text field for one setting. Returns the new text after a change.
    fn setting(&self, k: &mut Kit, r: Rect, name: &str, label: &str, value: &str, hint: &str) -> Option<String> {
        k.label(rect(r.x, r.y, r.w * 0.4, r.h), label, TEXT);
        let had = k.w.focus.as_deref() == Some(name);
        if !had {
            k.w.set(name, value);
        }
        k.field(name, rect(r.x + r.w * 0.4, r.y, r.w * 0.6, r.h), hint);
        if k.submitted(name) {
            k.w.focus = None;
        }
        let typed = k.w.value(name).trim().to_string();
        (had && typed != value).then_some(typed)
    }

    /// One thing to download with its state and button. True: download it. False: remove it.
    fn transfer(&self, k: &mut Kit, r: Rect, key: &str, note: &str, there: bool, usable: bool) -> Option<bool> {
        let side = 270.0;
        let text = rect(r.x, r.y, r.w - side - 16.0, r.h);
        let button = rect(r.right() - side, r.y, side, r.h);
        match whisper::transfer(key) {
            Some(t) if t.failed.is_none() => {
                let part = (t.done as f32 / t.total.max(1) as f32).clamp(0.0, 1.0);
                k.frame(text, PANE, BORDER);
                k.fill(rect(text.x + 3.0, text.y + 3.0, (text.w - 6.0) * part, text.h - 6.0), SELECTED);
                k.label(rect(text.x + 14.0, text.y, text.w - 20.0, text.h), &format!("{}, {} of {}", t.step, bytes(t.done), bytes(t.total)), LIGHT);
                if k.button(&format!("{key}/cancel"), button, "Cancel", true) {
                    whisper::cancel(key);
                }
                None
            }
            state => {
                let failed = state.and_then(|t| t.failed);
                k.label(text, failed.as_deref().unwrap_or(note), if failed.is_some() { BAD } else if there { GOOD } else { TEXT });
                let label = if there { "Remove" } else if failed.is_some() { "Try again" } else { "Download" };
                k.button(&format!("{key}/get"), button, label, there || usable).then_some(!there)
            }
        }
    }

    // Settings.

    fn settings(&mut self, k: &mut Kit, r: Rect) {
        let s = hub().settings();
        let half = (r.w - 60.0) * 0.5;
        let mut y = r.y;
        k.title(rect(r.x, y, half, 56.0), "KEYS");
        y += 64.0;
        for (open, label, hotkey) in [(true, "Open this window", s.open), (false, "Hold to talk", s.talk)] {
            k.label(rect(r.x, y, half * 0.5, 58.0), label, TEXT);
            let waits = self.binding == Some(open);
            if k.chip(&format!("bind/{open}"), rect(r.x + half * 0.5, y, half * 0.5, 58.0), &if waits { "Press the keys".into() } else { hotkey.text() }, waits, true) {
                self.binding = Some(open);
                k.w.focus = None;
            }
            y += 68.0;
        }
        for (key, label, value) in [("right", "Right click on an item opens it here", s.right_click), ("numbers", "Damage numbers in the world", s.numbers), ("meter", "Damage meter on the screen", s.meter)] {
            if k.check(&format!("set/{key}"), rect(r.x, y, half, LINE), label, value) {
                hub().change_settings(|s| match key {
                    "right" => s.right_click = !s.right_click,
                    "numbers" => s.numbers = !s.numbers,
                    _ => s.meter = !s.meter,
                });
            }
            y += LINE + 10.0;
        }
        y += 20.0;
        k.title(rect(r.x, y, half, 56.0), "OTHER PROGRAMS");
        y += 64.0;
        k.label(rect(r.x, y, half * 0.5, 56.0), "MCP port, 0 is off", TEXT);
        if let Some(v) = k.number("set/port", rect(r.x + half * 0.5, y, half * 0.5, 56.0), s.external_port.into(), [0, 65_535], 1) {
            hub().change_settings(|s| s.external_port = v as u16);
        }
        y += 66.0;
        let text = if s.external_port == 0 {
            "With a port, Codex, Claude or another program outside the game can use the same tools.".to_string()
        } else {
            let token = super::settings::directory().map_or_else(String::new, |d| d.join("mcp-token.txt").display().to_string());
            format!("Address http://127.0.0.1:{}/mcp with the header Authorization: Bearer and the token in {token}. It starts with the mod.", s.external_port)
        };
        for line in k.wrapped(&text, half) {
            k.label(rect(r.x, y, half, 44.0), &line, MUTED);
            y += 44.0;
        }
        let x = r.x + half + 60.0;
        let mut y = r.y;
        k.title(rect(x, y, half, 56.0), "ASSISTANT");
        y += 64.0;
        for (key, label, value, hint) in [
            ("codex_model", "Codex model", &s.codex_model, "the voice model"), ("voice_model", "Model for voice", &s.voice_model, ""),
            ("claude_model", "Claude model", &s.claude_model, "your default"), ("codex_path", "Codex program", &s.codex_path, "found by itself"),
            ("claude_path", "Claude program", &s.claude_path, "found by itself"),
        ] {
            k.label(rect(x, y, half * 0.35, 56.0), label, TEXT);
            let name = format!("set/{key}");
            let had = k.w.focus.as_deref() == Some(&name);
            if !had {
                k.w.set(&name, value.clone());
            }
            k.field(&name, rect(x + half * 0.35, y, half * 0.65, 56.0), hint);
            if k.submitted(&name) {
                k.w.focus = None;
            }
            let typed = k.w.value(&name).trim().to_string();
            if had && typed != *value {
                hub().change_settings(|s| match key {
                    "codex_model" => s.codex_model = typed,
                    "voice_model" => s.voice_model = typed,
                    "claude_model" => s.claude_model = typed,
                    "codex_path" => s.codex_path = typed,
                    _ => s.claude_path = typed,
                });
                assistant().renew();
                voice().renew();
            }
            y += 66.0;
        }
        if k.check("set/api", rect(x, y, half, LINE), "Use an API key from the environment instead of the login", s.api_key) {
            hub().change_settings(|s| s.api_key = !s.api_key);
            assistant().renew();
        }
        y += LINE + 16.0;
        if hub().hosted().is_some_and(|h| h.edition == LEGACY) {
            k.label(rect(x, y + 20.0, half, LINE), "This character has a 1.14d save: its smaller limits are used.", GOLD);
        }
    }
}

/// A size in the units of download pages.
fn bytes(n: u64) -> String {
    match n {
        1_000_000_000.. => format!("{:.1} GB", n as f64 / 1e9),
        10_000_000.. => format!("{:.0} MB", n as f64 / 1e6),
        _ => format!("{:.1} MB", n as f64 / 1e6),
    }
}

/// The spoken words in the middle of the screen while they are written, and for the check before they are sent.
pub fn words_box(ui: &mut Ui<'_>, size: [u32; 2]) {
    let v = voice().view();
    if v.phase == Phase::Idle {
        return;
    }
    let scale = ui.px(1.0);
    let screen = [size[0] as f32 / scale, size[1] as f32 / scale];
    let width = (screen[0] - 200.0).min(2000.0);
    let mut widgets = Widgets::default();
    let mut k = Kit { ui, w: &mut widgets, origin: [(screen[0] - width) * 0.5 * scale, 0.0], scale, pressed: false };
    // Words in order with their colour; names that were put right stand out.
    let words: Vec<(String, Color)> = if v.phase == Phase::Check {
        format!("{}_", v.edited).split_whitespace().map(|w| (w.to_string(), LIGHT)).collect()
    } else {
        v.words.iter().flat_map(|p| p.text.split_whitespace().map(|w| (w.to_string(), if p.heard.is_some() { GOLD } else { LIGHT }))).collect()
    };
    const BIG: f32 = 44.0;
    let space = k.width("n n", BIG) - 2.0 * k.width("n", BIG);
    let mut lines: Vec<Vec<(f32, String, Color)>> = vec![Vec::new()];
    let mut at = 0.0;
    for (word, color) in words {
        let w = k.width(&word, BIG);
        if at + w > width - 80.0 && at > 0.0 {
            lines.push(Vec::new());
            at = 0.0;
        }
        lines.last_mut().expect("starts with one line").push((at, word, color));
        at += w + space;
    }
    // The end of a long speech stays in sight.
    let lines = &lines[lines.len().saturating_sub(5)..];
    let heard = super::speech::heard(&v.words);
    let head = match v.phase {
        Phase::Check if assistant().busy() => "The assistant still answers. Enter sends this when it is done, Escape drops it.",
        Phase::Check => "Enter sends this, Escape drops it. You can change it first.",
        Phase::Listening => "Listening...",
        _ => "Writing the last words...",
    };
    let notes = [Some(v.note.clone()).filter(|n| !n.is_empty()), heard.map(|h| format!("Heard: {h}"))];
    let notes: Vec<String> = notes.into_iter().flatten().collect();
    let height = 64.0 + lines.len() as f32 * 58.0 + notes.len() as f32 * 44.0 + 20.0;
    let y = screen[1] * 0.78 - height;
    k.frame(rect(0.0, y, width, height), PANE, if v.phase == Phase::Check { SELECTED_BORDER } else { BORDER });
    k.label_as(rect(40.0, y + 8.0, width - 80.0, 48.0), head, 32.0, if v.phase == Phase::Listening { GOOD } else { MUTED }, HAlign::Left);
    for (i, line) in lines.iter().enumerate() {
        for (x, word, color) in line {
            k.label_as(rect(40.0 + x, y + 60.0 + i as f32 * 58.0, width - 60.0 - x, 58.0), word, BIG, *color, HAlign::Left);
        }
    }
    for (i, note) in notes.iter().enumerate() {
        k.label_as(rect(40.0, y + 64.0 + lines.len() as f32 * 58.0 + i as f32 * 44.0, width - 80.0, 44.0), note, 30.0, MUTED, HAlign::Left);
    }
}

#[cfg(test)]
#[path = "installed_tests.rs"]
mod installed_tests;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escape_goes_back_one_step_at_a_time() {
        let mut p = Panel::default();
        p.show(Tab::Items);
        p.picking = Some(Picking::Stat);
        p.widgets.focus = Some("pick".into());
        p.key(Key::Escape);
        assert!(p.widgets.focus.is_none() && p.picking.is_some());
        p.key(Key::Escape);
        assert!(p.picking.is_none() && p.is_open());
        p.key(Key::Escape);
        assert!(!p.is_open());
    }

    #[test]
    fn typing_goes_to_the_field_with_the_focus() {
        let mut p = Panel::default();
        p.typed("lost");
        p.widgets.focus = Some("search".into());
        p.typed("harle\u{8}quin crest");
        p.key(Key::Backspace { word: true });
        assert_eq!(p.widgets.value("search"), "harlequin ");
    }

    #[test]
    fn numbers_are_grouped() {
        assert_eq!([0, 999, 1000, 1_234_567, -1500].map(thousands), ["0", "999", "1 000", "1 234 567", "-1 500"]);
    }
}
