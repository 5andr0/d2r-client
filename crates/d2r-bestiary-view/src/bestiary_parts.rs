//! Bestiary model parts: the per-slot body-part and attachment choices an original HD unit
//! definition declares, their monstats2 defaults (the encounter's `MonStatsEx` row), and the
//! complete per-slot selection the preview loader assembles.
//!
//! SOURCE: every choice is a `UnitPartComponent` entity (its `ModelDefinitionComponent` files) or a
//! `UnitAttachmentComponent` (its item definition) of the installed unit JSON, keyed by HD part
//! name and variant code. The monstats2 `<slot>` flag and `<slot>v` list name the table choices;
//! the Bestiary default is the first listed code (as `default_part_variants`). A choice is
//! drawable only when the installed game contains its resolved LOD0 model files (the census
//! found authored references with no installed file); phantom references never become defaults
//! and are dropped from a per-slot body instead of failing the load.
//!
//! Override contract (`View::part_overrides`): a key is an HD part name. A missing key keeps
//! the default, an empty value is the viewer's forced None (no model and no attachment for the
//! slot, no fallback to a default), and any other value is an authored variant code, passed on
//! unmodified. A game `nil`/`null` code is authored data, distinct from the viewer's None: some
//! units (zealot1 `head_nil.model`) draw a real model for it; otherwise it selects that slot's
//! authored empty (no model, no attachment, no default fallback).

use std::collections::BTreeMap;

use d2r_render::map_cows::{attachment_withheld, entity_path, item_models};

pub(super) type Read<'a> = &'a dyn Fn(&str) -> Result<Vec<u8>, String>;

/// HD part names with their monstats2 component flag and variant columns, in table order.
pub(super) const PART_COLUMNS: [(&str, &str, &str); 16] = [
    ("head", "HD", "HDv"), ("torso", "TR", "TRv"), ("legs", "LG", "LGv"),
    ("rarm", "RA", "RAv"), ("larm", "LA", "LAv"), ("rhand", "RH", "RHv"),
    ("lhand", "LH", "LHv"), ("shield", "SH", "SHv"),
    ("special1", "S1", "S1v"), ("special2", "S2", "S2v"), ("special3", "S3", "S3v"),
    ("special4", "S4", "S4v"), ("special5", "S5", "S5v"), ("special6", "S6", "S6v"),
    ("special7", "S7", "S7v"), ("special8", "S8", "S8v"),
];

/// Parts whose first table code is the default without consulting the component flag. These
/// are the columns the earlier per-slot default (`default_part_variants`) read, kept unchanged
/// so actors that already assembled a per-slot body keep it. The other special slots join a
/// default body only when their monstats2 flag enables them (the earlier hair supplement rule).
const UNFLAGGED_DEFAULT_PARTS: [&str; 9] =
    ["head", "torso", "legs", "rarm", "larm", "rhand", "lhand", "shield", "special1"];

/// Body parts a conventional single-code (`lit`) assembly must cover. A unit whose source has a
/// drawable model for one of these parts but none under the shared code (act3female torso and
/// legs) is assembled per slot instead.
const BODY_PARTS: [&str; 5] = ["head", "torso", "legs", "rarm", "larm"];

/// The monstats2 component slot keys of the weapon picker and their HD parts.
pub(super) const SLOT_PARTS: [(&str, &str); 6] =
    [("RH", "rhand"), ("LH", "lhand"), ("SH", "shield"), ("TR", "torso"), ("S1", "special1"), ("S2", "special2")];

pub(super) fn slot_part(slot: &str) -> Option<&'static str> {
    SLOT_PARTS.iter().find(|(key, _)| *key == slot).map(|(_, part)| *part)
}

pub(super) fn part_slot(part: &str) -> Option<&'static str> {
    SLOT_PARTS.iter().find(|(_, p)| *p == part).map(|(slot, _)| *slot)
}

/// A game-authored empty code (`nil`/`null`, any case). Not the viewer's forced None ("").
pub(super) fn nil_code(code: &str) -> bool {
    code.eq_ignore_ascii_case("nil") || code.eq_ignore_ascii_case("null")
}

/// What the loader receives besides the weapon request: the monstats2 row of the defaults and
/// the user's explicit per-part choices. Part of the load and cache identity.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub(super) struct PartRequest {
    /// monstats2 `Id` of the encounter (`MonStatsEx`, else the monstats `Id`). None: the unit's
    /// HD directory, as the earlier default.
    pub row2: Option<String>,
    pub overrides: BTreeMap<String, String>,
}

impl PartRequest {
    pub fn is_default(&self) -> bool {
        self.overrides.is_empty()
    }

    /// The override of `part`: None keeps the default, Some("") clears the slot.
    pub fn get(&self, part: &str) -> Option<&str> {
        self.overrides.get(part).map(String::as_str)
    }

    pub fn cleared(&self, part: &str) -> bool {
        self.get(part) == Some("")
    }
}

/// One variant of one part in the unit definition.
#[derive(Clone, Debug, Default)]
pub(super) struct SourceChoice {
    /// A `UnitPartComponent` entity names this variant (its models join the body when selected).
    pub part_entity: bool,
    /// Non-empty `ModelDefinitionComponent` files of that entity.
    pub models: Vec<String>,
    /// Non-empty `UnitAttachmentComponent` item files of this part variant.
    pub attachments: Vec<String>,
    /// An attachment component with an empty filename: an intentionally empty slot.
    pub empty_attachment: bool,
    /// A `ModelDefinitionComponent` of the part entity with an empty filename: an intentionally
    /// empty model slot (Overseer lhand).
    pub empty_model: bool,
}

/// Every part and variant the unit definition declares, in source order.
#[derive(Clone, Debug, Default)]
pub(super) struct SourceParts {
    pub parts: Vec<(String, Vec<(String, SourceChoice)>)>,
}

impl SourceParts {
    pub fn scan(def: &serde_json::Value) -> Self {
        let mut out = Self::default();
        for entity in def["entities"].as_array().into_iter().flatten() {
            let components: Vec<_> = entity["components"].as_array().into_iter().flatten().collect();
            // The last UnitPartComponent of the entity names it (read_actor_definition's rule).
            if let Some((part, variant)) = components.iter().rev().find(|c| c["type"] == "UnitPartComponent")
                .and_then(|c| Some((c["part"].as_str()?, c["variant"].as_str()?)))
                .filter(|(part, variant)| !part.is_empty() && !variant.is_empty())
            {
                let choice = out.entry(part, variant);
                choice.part_entity = true;
                let files: Vec<&str> = components.iter().filter(|c| c["type"] == "ModelDefinitionComponent")
                    .filter_map(|c| c["filename"].as_str()).collect();
                choice.empty_model |= files.iter().any(|f| f.is_empty());
                choice.models.extend(files.into_iter().filter(|f| !f.is_empty()).map(str::to_owned));
            }
            for c in components.iter().filter(|c| c["type"] == "UnitAttachmentComponent") {
                let (Some(part), Some(variant)) = (c["part"].as_str(), c["variant"].as_str()) else { continue };
                if part.is_empty() || variant.is_empty() { continue; }
                let choice = out.entry(part, variant);
                match c["filename"].as_str() {
                    Some(file) if !file.is_empty() => {
                        if !choice.attachments.iter().any(|f| f == file) { choice.attachments.push(file.to_owned()); }
                    }
                    _ => choice.empty_attachment = true,
                }
            }
        }
        out
    }

    fn entry(&mut self, part: &str, variant: &str) -> &mut SourceChoice {
        let index = match self.parts.iter().position(|(p, _)| p == part) {
            Some(index) => index,
            None => { self.parts.push((part.to_owned(), Vec::new())); self.parts.len() - 1 }
        };
        let codes = &mut self.parts[index].1;
        let at = match codes.iter().position(|(code, _)| code == variant) {
            Some(at) => at,
            None => { codes.push((variant.to_owned(), SourceChoice::default())); codes.len() - 1 }
        };
        &mut codes[at].1
    }

    pub fn choices(&self, part: &str) -> &[(String, SourceChoice)] {
        self.parts.iter().find(|(p, _)| p == part).map_or(&[], |(_, codes)| codes.as_slice())
    }

    pub fn choice(&self, part: &str, code: &str) -> Option<&SourceChoice> {
        self.choices(part).iter().find(|(c, _)| c == code).map(|(_, choice)| choice)
    }

    pub fn defines_part(&self, part: &str, code: &str) -> bool {
        self.choice(part, code).is_some_and(|c| c.part_entity)
    }

    pub fn declares_attachment(&self, part: &str, code: &str) -> bool {
        self.choice(part, code).is_some_and(|c| !c.attachments.is_empty())
    }

    /// Any attachment component for this part variant, an empty filename included (the
    /// unit-JSON rule of the weapon path's `declares_attachment`).
    pub fn declares_any_attachment(&self, part: &str, code: &str) -> bool {
        self.choice(part, code).is_some_and(|c| !c.attachments.is_empty() || c.empty_attachment)
    }

    /// Every (part, code) with a non-empty attachment item, in source order.
    pub fn attachments(&self) -> Vec<(String, String)> {
        self.parts.iter().flat_map(|(part, codes)| codes.iter()
            .filter(|(code, _)| self.declares_attachment(part, code))
            .map(move |(code, _)| (part.clone(), code.clone()))).collect()
    }

    /// A choice usable as a default: declared, and not only phantom model references.
    fn usable(&self, part: &str, code: &str, present: &dyn Fn(&str) -> bool) -> bool {
        self.choice(part, code).is_some_and(|c| {
            c.models.is_empty() || !c.attachments.is_empty() || c.models.iter().any(|m| model_present(m, present))
        })
    }

    /// Whether `definition` (a conventional single-code assembly) covers every body part that
    /// has an installed model choice.
    pub fn covers_body(&self, definition: &d2r_assets::actor::ActorDefinition, present: &dyn Fn(&str) -> bool) -> bool {
        BODY_PARTS.iter().all(|part| {
            let drawable = self.choices(part).iter().any(|(_, c)| c.models.iter().any(|m| model_present(m, present)));
            !drawable || definition.models.iter().any(|m| m.part == *part)
        })
    }

    /// The conventional assembly as a per-slot selection: `code` for every part that has it.
    pub fn uniform(&self, code: &str) -> BTreeMap<String, String> {
        self.parts.iter().filter(|(_, codes)| codes.iter().any(|(c, choice)| c == code && choice.part_entity))
            .map(|(part, _)| (part.clone(), code.to_owned())).collect()
    }

    /// Table-driven defaults for every declared part. The first table code of an eligible column
    /// is the default even when the HD source does not define it (the slot then draws nothing,
    /// as the earlier per-slot default). A part without a table default takes `lit`, else its
    /// only usable code.
    pub fn table_defaults(&self, table: Option<&TableRow>, present: &dyn Fn(&str) -> bool) -> BTreeMap<String, String> {
        let mut out = BTreeMap::new();
        for (part, codes) in &self.parts {
            let listed = table.and_then(|t| t.default_code(part));
            let code = listed.or_else(|| {
                if self.usable(part, "lit", present) { return Some("lit".to_owned()); }
                let mut usable = codes.iter().filter(|(code, _)| self.usable(part, code, present));
                let only = usable.next()?;
                usable.next().is_none().then(|| only.0.clone())
            });
            if let Some(code) = code { out.insert(part.clone(), code); }
        }
        out
    }

    /// The choices the Bestiary offers per part: drawable codes, table order first, then the
    /// remaining source codes in source order. A game `nil`/`null` code is offered once on a slot
    /// that has a drawable code when it draws an installed model itself (zealot1 `head_nil`), when
    /// the monstats2 row lists it (it may have no HD component: skeleton1 SHv `nil,buc,...`), or
    /// when the source declares it as a deliberately empty model or attachment component. A nil
    /// reference whose asset is merely missing is not an authored empty. Parts without a drawable
    /// code are omitted, even when they list a nil.
    pub fn offered(&self, table: Option<&TableRow>, present: &dyn Fn(&str) -> bool, read: Read<'_>) -> Vec<(String, Vec<String>)> {
        let mut parts: Vec<&str> = PART_COLUMNS.iter().map(|(part, _, _)| *part)
            .filter(|part| self.parts.iter().any(|(p, _)| p == part)).collect();
        parts.extend(self.parts.iter().map(|(p, _)| p.as_str()).filter(|p| !PART_COLUMNS.iter().any(|(known, _, _)| known == p)));
        let mut out = Vec::new();
        for part in parts {
            let listed: Vec<&str> = table.map_or(Vec::new(), |t| t.codes(part).iter().map(String::as_str).collect());
            let mut order = listed.clone();
            order.extend(self.choices(part).iter().map(|(code, _)| code.as_str()));
            let mut codes: Vec<String> = Vec::new();
            let (mut drawable, mut nil_offered) = (false, false);
            for code in order {
                if codes.iter().any(|c| c == code) { continue; }
                let choice = self.choice(part, code);
                if choice.is_some_and(|c| choice_is_drawable(part, code, c, present, read)) {
                    codes.push(code.to_owned());
                    drawable = true;
                    nil_offered |= nil_code(code);
                } else if nil_code(code) && !nil_offered
                    && (listed.contains(&code) || choice.is_some_and(|c| c.empty_model || c.empty_attachment))
                {
                    codes.push(code.to_owned());
                    nil_offered = true;
                }
            }
            if drawable { out.push((part.to_owned(), codes)); }
        }
        out
    }
}

/// The per-slot body selection rules of one unit, without file reads: the frame thread applies
/// equipment choices to a resident body with them, and the loader assembles its definition from
/// the same selection.
#[derive(Clone, Debug, Default)]
pub(super) struct BodyRules {
    pub source: SourceParts,
    /// The conventional single code (`lit`, or the only armour variant).
    pub variant: String,
    /// The conventional single-code assembly exists and covers every installed body part.
    pub covers: bool,
    /// The named minion: every part from its own row, no S1 default weapon.
    pub table_only: bool,
    pub defaults: BTreeMap<String, String>,
    /// (part, code) choices with at least one installed model.
    pub installed: std::collections::BTreeSet<(String, String)>,
    /// The unit has an installed model without a part key (always drawn).
    pub unkeyed: bool,
    /// The monstats2 special3 hair supplement code (S3 set, installed visible StandardHair).
    pub hair: Option<String>,
    /// The monstats2 row of the defaults (the other hand's default weapon).
    pub table: Option<TableRow>,
}

/// One body selection: the selected code per part (the special3 hair supplement included) and the
/// S1 default weapon a per-slot body supplies.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct BodySelection {
    pub selected: BTreeMap<String, String>,
    pub default_weapon: Option<(String, String)>,
    /// The conventional single-code body is kept unchanged.
    pub conventional: bool,
    /// The special3 hair supplement joined (`selected["special3"]` is its code).
    pub hair: Option<String>,
}

impl BodyRules {
    pub fn is_installed(&self, part: &str, code: &str) -> bool {
        self.installed.contains(&(part.to_owned(), code.to_owned()))
    }

    /// `weapon` is already resolved by the part overrides (`part_weapon`).
    pub fn select(&self, weapon: Option<&(String, String)>, parts: &PartRequest) -> BodySelection {
        // The weapon's own part variant (a hand, torso or special model beside its attachment).
        let weapon_part = weapon.and_then(|(slot, code)| {
            slot_part(slot).filter(|part| self.source.defines_part(part, code)).map(|part| (part.to_owned(), code.clone()))
        });
        let weapon_model = weapon_part.as_ref().is_some_and(|(part, code)| self.is_installed(part, code));
        let conventional = self.covers && parts.is_default() && !weapon_model;
        let mut default_weapon = None;
        let mut selected = if self.covers {
            // Choices on a complete conventional body keep every other part's code.
            self.source.uniform(&self.variant)
        } else {
            if !self.table_only && !parts.cleared("special1")
                && let Some(code) = self.defaults.get("special1")
                && self.source.declares_any_attachment("special1", code)
            {
                default_weapon = Some(("S1".to_owned(), code.clone()));
            }
            self.defaults.clone()
        };
        if !conventional {
            if let Some((part, code)) = weapon_part {
                selected.insert(part, code);
            }
            apply_overrides(&mut selected, parts);
        }
        // A common code can leave a keyed hair component unselected: the first authored special3
        // choice joins a drawn body unless special3 is chosen or already draws.
        let drawn = self.unkeyed || selected.iter().any(|(part, code)| self.is_installed(part, code));
        let hair = self.hair.clone().filter(|_| drawn && !parts.overrides.contains_key("special3")
            && !selected.get("special3").is_some_and(|code| self.is_installed("special3", code)));
        if let Some(code) = &hair {
            selected.insert("special3".to_owned(), code.clone());
        }
        BodySelection { selected, default_weapon, conventional, hair }
    }

    /// Whether a component tagged (part, variant) draws in `selection` (unkeyed always does).
    pub fn shows(selection: &BodySelection, part: &str, variant: &str) -> bool {
        part.is_empty() || selection.selected.get(part).is_some_and(|code| code == variant)
    }

    /// bestiaryreuse BE6: the shield the unit carries beside its weapon outside Block. The
    /// monstats2 row enables its SH component and lists a first SHv code that is not a game nil,
    /// and the HD unit declares an attachment item for that code. Examples: act3hire SH buc
    /// (`act3hire_shield`), pantherwoman1-4 and slinger1-6 SH buc (`sabrecat_shield`), and
    /// minion1-8 SH med (`baals_minion_med_shield`). Any explicit shield choice wins: a code is
    /// mounted as an ordinary part attachment and None clears the slot, so this returns None.
    pub fn default_shield(&self, parts: &PartRequest) -> Option<String> {
        if parts.overrides.contains_key("shield") {
            return None;
        }
        let table = self.table.as_ref().filter(|t| t.enabled("shield"))?;
        table.default_code("shield").filter(|code| !nil_code(code) && self.source.declares_attachment("shield", code))
    }

    /// bestiaryreuse BE6: the default item of one hand (`rhand` / `lhand`) carried beside a weapon in the
    /// other hand. The monstats2 row enables both RH and LH components, the hand's first code is not a game
    /// nil, and the HD unit declares an attachment item for it. Examples: act5barb1 and act5barb3 RH axe + LH
    /// axe (`axe`), act5hire1 RH lsd + LH lsd (`long_sword`), and bloodlord1-5 RH axe + LH axe
    /// (`blood_lord_dbl_axe`). An explicit choice for that hand wins (None).
    pub fn default_hand(&self, part: &str, parts: &PartRequest) -> Option<String> {
        if !matches!(part, "rhand" | "lhand") || parts.overrides.contains_key(part) {
            return None;
        }
        let table = self.table.as_ref().filter(|t| t.enabled("rhand") && t.enabled("lhand"))?;
        table.default_code(part).filter(|code| !nil_code(code) && self.source.declares_attachment(part, code))
    }

    /// bestiaryreuse BE6: the helm a unit wears by default. The monstats2 row enables HD, its first
    /// HDv code is not a game nil, and the HD unit declares an attachment item for that head code. The
    /// installed head entities of these codes have an empty model, so the helm exists only as that
    /// attachment: act5barb1-4 and act5hire1-2 HD fhm (`full_helm`), colbarbthrow and colbarbfrenzy HD lit
    /// (`colbarbthrow_helm` / `colbarbfrenzy_helm`). An explicit head choice wins (None); the override
    /// path mounts a chosen helm.
    pub fn default_head(&self, parts: &PartRequest) -> Option<String> {
        if parts.overrides.contains_key("head") {
            return None;
        }
        let table = self.table.as_ref().filter(|t| t.enabled("head"))?;
        table.default_code("head").filter(|code| !nil_code(code) && self.source.declares_attachment("head", code))
    }

    /// The other hand's monstats2 default (first) code when it declares an attachment.
    pub fn other_hand_default(&self, part: &str) -> Option<String> {
        self.table.as_ref()?.default_code(part)
            .filter(|code| !nil_code(code) && self.source.declares_any_attachment(part, code))
    }
}

/// A choice draws something: an installed model, or an attachment whose item definition has
/// installed models (an effect-only or missing item definition is not gear).
fn choice_is_drawable(part: &str, code: &str, choice: &SourceChoice, present: &dyn Fn(&str) -> bool, read: Read<'_>) -> bool {
    choice.models.iter().any(|m| model_present(m, present))
        || (!attachment_withheld(part, code) && choice.attachments.iter().any(|item| item_drawable(item, present, read)))
}

pub(super) fn item_drawable(item: &str, present: &dyn Fn(&str) -> bool, read: Read<'_>) -> bool {
    read(item).ok().and_then(|bytes| item_models(&bytes).ok())
        .is_some_and(|paths| !paths.is_empty() && paths.iter().all(|path| present(path)))
}

pub(super) fn model_present(logical: &str, present: &dyn Fn(&str) -> bool) -> bool {
    d2r_assets::actor::diagnostic_lod_path(logical, 0).is_ok_and(|path| present(&path))
}

/// Presence of an installed file: the active game storage, else a read of the extracted tree.
pub(super) fn present(read: Read<'_>) -> impl Fn(&str) -> bool + '_ {
    move |path: &str| match d2r_assets::gamefiles::active() {
        Some(game) => game.contains(path),
        None => read(path).is_ok(),
    }
}

/// The component columns of one monstats2 row.
#[derive(Clone, Debug, Default)]
pub(super) struct TableRow {
    /// part -> (flag enabled, listed codes in table order, duplicates kept).
    columns: BTreeMap<&'static str, (bool, Vec<String>)>,
}

impl TableRow {
    pub fn load(read: Read<'_>, row2: &str) -> Option<Self> {
        let table = d2r_bestiary::tsv::Tsv::parse(&read("data/global/excel/monstats2.txt").ok()?);
        let row = table.find("Id", row2)?;
        let mut columns = BTreeMap::new();
        for (part, flag, list) in PART_COLUMNS {
            let cell = table.get(row, list).trim_matches('"');
            let mut codes = Vec::new();
            // The catalogue's split rule (map_units::component_choices).
            for code in cell.split(',') {
                let code = code.trim();
                if code.is_empty() || code.len() > 4 || codes.len() >= 12 { break; }
                codes.push(code.to_owned());
            }
            columns.insert(part, (table.flag(row, flag), codes));
        }
        Some(Self { columns })
    }

    pub fn codes(&self, part: &str) -> &[String] {
        self.columns.get(part).map_or(&[], |(_, codes)| codes.as_slice())
    }

    /// The Bestiary default of an eligible column: its first listed code.
    pub fn default_code(&self, part: &str) -> Option<String> {
        let (flag, codes) = self.columns.get(part)?;
        (*flag || UNFLAGGED_DEFAULT_PARTS.contains(&part)).then(|| codes.first().cloned()).flatten()
    }

    /// The monstats2 component flag of a part's column (`SH`, `RH`, ...).
    pub fn enabled(&self, part: &str) -> bool {
        self.columns.get(part).is_some_and(|(flag, _)| *flag)
    }
}

/// The monstats2 row of the defaults: the request's row, else the monstats row's `MonStatsEx`
/// (the catalogue row of a named minion), else the HD directory.
pub(super) fn resolve_row2(read: Read<'_>, hd_dir: &str, row: Option<&str>, request: &PartRequest) -> String {
    if let Some(row2) = request.row2.as_deref().filter(|r| !r.is_empty()) {
        return row2.to_owned();
    }
    if let Some(row) = row
        && let Ok(bytes) = read("data/global/excel/monstats.txt")
    {
        let monstats = d2r_bestiary::tsv::Tsv::parse(&bytes);
        if let Some(index) = monstats.find("Id", row) {
            let ex = monstats.get(index, "MonStatsEx");
            return if ex.is_empty() { row.to_owned() } else { ex.to_owned() };
        }
    }
    hd_dir.to_owned()
}

/// The encounter's monstats2 row from the loaded catalogue (frame thread, no file reads).
pub(super) fn catalogue_row2(catalogue: &d2r_ui::bestiary::Catalogue, monstats_id: &str) -> Option<String> {
    let monstats = &catalogue.tables.monstats;
    let index = monstats.find("Id", monstats_id)?;
    let ex = monstats.get(index, "MonStatsEx");
    let row2 = if ex.is_empty() { monstats.get(index, "Id") } else { ex };
    catalogue.tables.monstats2.find("Id", row2).map(|_| row2.to_owned())
}

/// Apply explicit choices to a per-slot selection: an empty value removes the part.
pub(super) fn apply_overrides(selected: &mut BTreeMap<String, String>, request: &PartRequest) {
    for (part, code) in &request.overrides {
        if code.is_empty() {
            selected.remove(part);
        } else {
            selected.insert(part.clone(), code.clone());
        }
    }
}

/// The offered choices of a unit for the Bestiary part pickers (load thread). Errors yield no
/// choices; they never block the model load or its error message.
pub(super) fn offered_parts(hd_dir: &str, row: Option<&str>, request: &PartRequest, read: Read<'_>) -> Vec<(String, Vec<String>)> {
    let entity = match read(&entity_path(hd_dir)) {
        Ok(bytes) => bytes,
        Err(_) => match read(&format!("data/hd/character/npc/{hd_dir}.json")) {
            Ok(bytes) => bytes,
            Err(_) => return Vec::new(),
        },
    };
    let Ok(def) = serde_json::from_slice::<serde_json::Value>(&entity) else { return Vec::new() };
    let row2 = resolve_row2(read, hd_dir, row, request);
    let table = TableRow::load(read, &row2);
    let present = present(read);
    SourceParts::scan(&def).offered(table.as_ref(), &present, read)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn unit() -> serde_json::Value {
        serde_json::json!({ "entities": [
            { "type": "Entity", "name": "h1", "components": [
                { "type": "UnitPartComponent", "part": "head", "variant": "lit" },
                { "type": "ModelDefinitionComponent", "name": "m", "filename": "data/hd/u/head_lit.model", "visibleLayers": 1 } ] },
            { "type": "Entity", "name": "t1", "components": [
                { "type": "UnitPartComponent", "part": "torso", "variant": "btp" },
                { "type": "ModelDefinitionComponent", "name": "m", "filename": "data/hd/u/torso_btp.model", "visibleLayers": 1 } ] },
            { "type": "Entity", "name": "t2", "components": [
                { "type": "UnitPartComponent", "part": "torso", "variant": "mtp" },
                { "type": "ModelDefinitionComponent", "name": "m", "filename": "data/hd/u/torso_mtp.model", "visibleLayers": 1 } ] },
            { "type": "Entity", "name": "r1", "components": [
                { "type": "UnitPartComponent", "part": "rhand", "variant": "bsk" },
                { "type": "ModelDefinitionComponent", "name": "m", "filename": "data/hd/u/rhand_bsk.model", "visibleLayers": 1 } ] },
            { "type": "Entity", "name": "r2", "components": [
                { "type": "UnitPartComponent", "part": "rhand", "variant": "phx" },
                { "type": "ModelDefinitionComponent", "name": "m", "filename": "data/hd/u/missing.model", "visibleLayers": 1 } ] },
            { "type": "Entity", "name": "a", "components": [
                { "type": "UnitAttachmentComponent", "part": "head", "variant": "fhm", "filename": "data/hd/items/armor/helmet/full_helm.json" },
                { "type": "UnitAttachmentComponent", "part": "lhand", "variant": "nil", "filename": "" } ] },
        ] })
    }

    fn present(path: &str) -> bool { !path.contains("missing") }

    #[test]
    fn scan_keeps_parts_attachments_and_empty_slots() {
        let parts = SourceParts::scan(&unit());
        assert!(parts.defines_part("torso", "mtp") && !parts.defines_part("head", "fhm"));
        assert!(parts.declares_attachment("head", "fhm"));
        assert!(parts.choice("lhand", "nil").is_some_and(|c| c.empty_attachment && c.attachments.is_empty()));
        assert_eq!(parts.uniform("lit"), BTreeMap::from([("head".to_owned(), "lit".to_owned())]));
    }

    #[test]
    fn defaults_follow_table_then_lit_then_only_usable() {
        let parts = SourceParts::scan(&unit());
        let mut table = TableRow::default();
        table.columns.insert("torso", (true, vec!["mtp".into(), "btp".into()]));
        table.columns.insert("rhand", (true, vec!["nil".into(), "nil".into(), "bsk".into()]));
        let selected = parts.table_defaults(Some(&table), &present);
        assert_eq!(selected.get("head").map(String::as_str), Some("lit"));
        assert_eq!(selected.get("torso").map(String::as_str), Some("mtp"));
        // The first listed code wins even when the HD source does not define it.
        assert_eq!(selected.get("rhand").map(String::as_str), Some("nil"));
        // Without a table, the phantom rhand choice does not count against the only usable code.
        let untabled = parts.table_defaults(None, &present);
        assert_eq!(untabled.get("rhand").map(String::as_str), Some("bsk"));
        assert_eq!(untabled.get("torso"), None, "two usable torso codes and no table: no invented default");
    }

    #[test]
    fn unflagged_special_slots_do_not_join_defaults() {
        let mut table = TableRow::default();
        table.columns.insert("special4", (false, vec!["lit".into()]));
        table.columns.insert("special1", (false, vec!["lit".into()]));
        assert_eq!(table.default_code("special4"), None);
        assert_eq!(table.default_code("special1").as_deref(), Some("lit"));
    }

    #[test]
    fn overrides_clear_without_fallback_and_keep_nil() {
        let mut selected = BTreeMap::from([("head".to_owned(), "hd1".to_owned()), ("torso".to_owned(), "zz1".to_owned())]);
        let request = PartRequest { row2: None, overrides: BTreeMap::from([
            ("head".to_owned(), "nil".to_owned()), ("torso".to_owned(), String::new())]) };
        apply_overrides(&mut selected, &request);
        assert_eq!(selected, BTreeMap::from([("head".to_owned(), "nil".to_owned())]));
        assert!(request.cleared("torso") && !request.cleared("head"));
    }

    #[test]
    fn nil_is_offered_once_when_authored_or_listed() {
        let mut unit = unit();
        unit["entities"].as_array_mut().unwrap().extend([
            serde_json::json!({ "type": "Entity", "name": "z", "components": [
                { "type": "UnitPartComponent", "part": "head", "variant": "nil" },
                { "type": "ModelDefinitionComponent", "name": "m", "filename": "data/hd/u/head_nil.model", "visibleLayers": 1 } ] }),
            serde_json::json!({ "type": "Entity", "name": "e", "components": [
                { "type": "UnitPartComponent", "part": "torso", "variant": "NULL" },
                { "type": "ModelDefinitionComponent", "name": "m", "filename": "", "visibleLayers": 1 } ] }),
            serde_json::json!({ "type": "Entity", "name": "p", "components": [
                { "type": "UnitPartComponent", "part": "rhand", "variant": "nil" },
                { "type": "ModelDefinitionComponent", "name": "m", "filename": "data/hd/u/missing_nil.model", "visibleLayers": 1 } ] }),
        ]);
        let parts = SourceParts::scan(&unit);
        let read = |_: &str| -> Result<Vec<u8>, String> { Err("absent".into()) };
        let mut table = TableRow::default();
        table.columns.insert("torso", (true, vec!["nil".into(), "mtp".into()]));
        table.columns.insert("lhand", (true, vec!["nil".into()]));
        let offered = parts.offered(Some(&table), &present, &read);
        let get = |part: &str| offered.iter().find(|(p, _)| p == part).map(|(_, codes)| codes.clone());
        // A real nil mesh draws and is an ordinary drawable code.
        assert_eq!(get("head").unwrap(), ["lit", "nil"]);
        // The listed table nil comes first, once; the source NULL empty model is not a second nil.
        assert_eq!(get("torso").unwrap(), ["nil", "mtp", "btp"]);
        // A nil whose model is merely missing is not offered.
        assert_eq!(get("rhand").unwrap(), ["bsk"]);
        // A slot with only an empty nil is not drawable.
        assert_eq!(get("lhand"), None);
        assert!(nil_code("NIL") && nil_code("null") && !nil_code(""));
    }

    #[test]
    fn body_rules_select_like_the_loader() {
        let source = SourceParts::scan(&unit());
        let installed = ["head:lit", "torso:btp", "torso:mtp", "rhand:bsk"].iter()
            .map(|s| { let (p, c) = s.split_once(':').unwrap(); (p.to_owned(), c.to_owned()) }).collect();
        let rules = BodyRules { source, variant: "lit".into(), covers: false, table_only: false,
            defaults: BTreeMap::from([("head".to_owned(), "lit".to_owned()), ("torso".to_owned(), "mtp".to_owned())]),
            installed, unkeyed: false, hair: None, table: None };
        let default = rules.select(None, &PartRequest::default());
        assert!(!default.conventional);
        assert_eq!(default.selected.get("torso").map(String::as_str), Some("mtp"));
        // The weapon's own installed part joins the body; an explicit None removes a part.
        let request = PartRequest { row2: None, overrides: BTreeMap::from([("torso".to_owned(), String::new())]) };
        let chosen = rules.select(Some(&("RH".to_owned(), "bsk".to_owned())), &request);
        assert_eq!(chosen.selected, BTreeMap::from([("head".to_owned(), "lit".to_owned()), ("rhand".to_owned(), "bsk".to_owned())]));
        assert!(BodyRules::shows(&chosen, "", "anything") && !BodyRules::shows(&chosen, "torso", "mtp"));
    }

    #[test]
    fn default_shield_needs_the_flag_a_real_code_and_an_attachment() {
        let mut unit = unit();
        unit["entities"].as_array_mut().unwrap().push(serde_json::json!({ "type": "Entity", "name": "s", "components": [
            { "type": "UnitAttachmentComponent", "part": "shield", "variant": "buc",
              "filename": "data/hd/items/armor/shield/_monsters/act3hire_shield.json" } ] }));
        let rules = |flag: bool, codes: &[&str]| {
            let mut table = TableRow::default();
            table.columns.insert("shield", (flag, codes.iter().map(|c| (*c).to_owned()).collect()));
            BodyRules { source: SourceParts::scan(&unit), table: Some(table), ..Default::default() }
        };
        let default = PartRequest::default();
        assert_eq!(rules(true, &["buc", "lrg"]).default_shield(&default).as_deref(), Some("buc"));
        assert_eq!(rules(false, &["buc"]).default_shield(&default), None, "SH component disabled");
        assert_eq!(rules(true, &["nil", "buc"]).default_shield(&default), None, "the authored empty first code");
        assert_eq!(rules(true, &["lrg"]).default_shield(&default), None, "no attachment item for the code");
        assert_eq!(BodyRules { source: SourceParts::scan(&unit), ..Default::default() }.default_shield(&default), None, "no table row");
        for choice in ["", "buc", "nil"] {
            let request = PartRequest { row2: None, overrides: BTreeMap::from([("shield".to_owned(), choice.to_owned())]) };
            assert_eq!(rules(true, &["buc"]).default_shield(&request), None, "explicit shield choice {choice:?} wins");
        }
    }

    #[test]
    fn default_hand_needs_both_hand_flags_a_real_code_and_an_attachment() {
        let mut unit = unit();
        unit["entities"].as_array_mut().unwrap().push(serde_json::json!({ "type": "Entity", "name": "x", "components": [
            { "type": "UnitAttachmentComponent", "part": "rhand", "variant": "axe", "filename": "data/hd/items/weapon/axe/axe.json" },
            { "type": "UnitAttachmentComponent", "part": "lhand", "variant": "axe", "filename": "data/hd/items/weapon/axe/axe.json" } ] }));
        let rules = |rh: bool, lh: bool, lcodes: &[&str]| {
            let mut table = TableRow::default();
            table.columns.insert("rhand", (rh, vec!["axe".to_owned()]));
            table.columns.insert("lhand", (lh, lcodes.iter().map(|c| (*c).to_owned()).collect()));
            BodyRules { source: SourceParts::scan(&unit), table: Some(table), ..Default::default() }
        };
        let default = PartRequest::default();
        assert_eq!(rules(true, true, &["axe"]).default_hand("lhand", &default).as_deref(), Some("axe"));
        assert_eq!(rules(true, true, &["axe"]).default_hand("rhand", &default).as_deref(), Some("axe"));
        assert_eq!(rules(true, false, &["axe"]).default_hand("lhand", &default), None, "LH component disabled");
        assert_eq!(rules(false, true, &["axe"]).default_hand("lhand", &default), None, "RH component disabled");
        assert_eq!(rules(true, true, &["nil", "axe"]).default_hand("lhand", &default), None, "authored empty first code");
        assert_eq!(rules(true, true, &["lbb"]).default_hand("lhand", &default), None, "no attachment item for the code");
        assert_eq!(rules(true, true, &["axe"]).default_hand("shield", &default), None, "hands only");
        let cleared = PartRequest { row2: None, overrides: BTreeMap::from([("lhand".to_owned(), String::new())]) };
        assert_eq!(rules(true, true, &["axe"]).default_hand("lhand", &cleared), None, "explicit None wins");
    }

    #[test]
    fn default_head_needs_the_flag_a_real_code_and_an_attachment() {
        let mut unit = unit();
        unit["entities"].as_array_mut().unwrap().push(serde_json::json!({ "type": "Entity", "name": "entity_head_ghm", "components": [
            { "type": "UnitPartComponent", "part": "head", "variant": "ghm" },
            { "type": "ModelDefinitionComponent", "filename": "" },
            { "type": "UnitAttachmentComponent", "part": "head", "variant": "ghm", "filename": "data/hd/items/armor/helmet/great_helm.json" } ] }));
        let rules = |flag: bool, codes: &[&str]| {
            let mut table = TableRow::default();
            table.columns.insert("head", (flag, codes.iter().map(|c| (*c).to_owned()).collect()));
            BodyRules { source: SourceParts::scan(&unit), table: Some(table), ..Default::default() }
        };
        let default = PartRequest::default();
        // The fixture unit declares head fhm and ghm attachments.
        assert_eq!(rules(true, &["fhm", "ghm"]).default_head(&default).as_deref(), Some("fhm"));
        assert_eq!(rules(true, &["ghm"]).default_head(&default).as_deref(), Some("ghm"));
        assert_eq!(rules(false, &["fhm"]).default_head(&default), None, "HD component disabled");
        assert_eq!(rules(true, &["nil", "fhm"]).default_head(&default), None, "authored empty first code");
        assert_eq!(rules(true, &["lit"]).default_head(&default), None, "a body model code, no helm attachment");
        let chosen = PartRequest { row2: None, overrides: BTreeMap::from([("head".to_owned(), "ghm".to_owned())]) };
        assert_eq!(rules(true, &["fhm"]).default_head(&chosen), None, "an explicit head choice wins");
    }

    #[test]
    fn offered_lists_drawable_codes_in_table_order() {
        let parts = SourceParts::scan(&unit());
        let mut table = TableRow::default();
        table.columns.insert("torso", (true, vec!["mtp".into(), "btp".into()]));
        let read = |_: &str| -> Result<Vec<u8>, String> { Err("absent".into()) };
        let offered = parts.offered(Some(&table), &present, &read);
        let names: Vec<_> = offered.iter().map(|(p, _)| p.as_str()).collect();
        // The helm item is unreadable here and lhand only declares an empty slot.
        assert_eq!(names, ["head", "torso", "rhand"]);
        assert_eq!(offered[1].1, ["mtp", "btp"]);
        assert_eq!(offered[2].1, ["bsk"], "phantom rhand phx is not offered");
    }
}
