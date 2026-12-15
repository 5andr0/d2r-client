//! stash_pick: world selection of the original stash (objects.txt record 267) and waypoints (OperateFn 23).
//! Lane grassref.
//! [`StashBinding::open_request`] hands a re-validated `d2_gs::stash_commands::StashObject` to the existing
//! `StashGuard::open`; [`StashBinding::waypoint_request`] hands the waypoint's GUID to play's waypoint guard.
//!
//! # Data flow
//!
//! - Game-state side (`play.rs`), one [`StashBinding`] per `ClientWorld`:
//!   1. [`StashBinding::on_event`] after every `ClientWorld::apply`. It counts act loads (0x03) as the act epoch and
//!      keeps the pick key in step with `ClientWorld::stash_object`.
//!   2. [`StashBinding::pickables`] goes into the presentation snapshot. It lists the stash only while it is
//!      eligible:
//!      - the live GUID of the current act epoch;
//!      - in town (`ClientWorld::in_town() == Some(true)`);
//!      - selectable in its mode;
//!      - the installed record is loaded.
//!   3. On the window's object action, [`StashBinding::open_request`] checks the same conditions again for the
//!      picked key. Only then does the guard's `open` see a `StashObject`.
//! - Window side: [`object_candidates`] turns the published pickables and the host's [`ObjectDrawnBounds`] into
//!   pick candidates, and [`pick_world`] makes one shared pick with the monster candidates.
//! - World host side (world_feed): [`ObjectCommand`]s carry each instance and its original definition path,
//!   and the host returns what it drew per [`ObjectKey`].
//!
//! # Eligibility rules
//!
//! - **One town source.** collide's `d2_gs::area_state` (`ClientWorld::in_town`):
//!   - the player's room set from 0x07 / 0x08;
//!   - the town areas from the installed actinfo / levels tables;
//!   - `Some(true)` only when every room in the set is a town area.
//!   - The set also contains the stash's room. Room assignment (0x07) precedes its units,
//!     and unit removals (0x0A) precede room removal (0x08). Both the player and stash must
//!     be in town. An unknown result never qualifies.
//! - **Live, same-act GUID.** [`ObjectKey`] is the server GUID plus a local generation. A new generation is issued
//!   when the tracked unit changes (GUID, position, mode or interact type) or when an act load raises the act epoch.
//!   An act reset followed by a reassignment of the same GUID before the next sync is therefore a new key. A key is
//!   live only while the tracker holds exactly the unit it was issued for, in the epoch it was issued in.
//!   - A 0x51 for the stash class renews the key even when the unit repeats (a missed 0x0A), as a repeated monster
//!   assignment makes a new spawn (`monster_view`). How the original client handles duplicate GUIDs is unverified.
//! - **Host commands.** [`ObjectCommand::host_command`] turns each spawn and removal into the engine host's pair
//!   (supplier key, `Some((record, HD definition path, world_feed::ground_hd))` or `None`). They ride in the
//!   session's one `world_feed::CommandInbox` as `world_feed::UnitCommand::Object`, appended by
//!   `world_pointer::PointerProducer::publish` after that publish's unit commands; the window splits them off in order
//!   (`presentation::world_view::ObjectSupply`, which also removes every held key at an act load's `Reset`). Order: a renewal is the removal of the old key, then the new key. An act load
//!   sends the removal; a removal (0x0A) or another class on the stash GUID sends the removal; a reused GUID is a new
//!   key. The engine side is d2r-render `object_pick::actors::ServerObjectHost`.
//! - **Selectable.** Read objects.txt `Selectable[mode]` using the stash spawn mode.
//!
//! # Geometry and projection
//!
//! - Pick rectangles come only from what the host drew ([`DrawnObject`]):
//!   - `Screen`: the host's own screen rectangle of the drawn object. The engine world pass gets it from d2r-render
//!     `object_pick::drawn_objects`: the AABB of the raw20 rows that `ModelInstances` staged for the
//!     instance this frame, under the frame's view-projection. `object_hit` gives the exact triangle hit;
//!   - `WorldBox`: the world AABB of the drawn object's vertices, as the engine already computes it for its casters
//!     (d2r-map `caster_bounds::raw20_world_aabb`). It is projected with the existing original gameplay camera,
//!     `monster_view::GameplayView::project` (orthographic, pitch 30 degrees). HD (x, z) is
//!     the subtile times `HD_UNITS_PER_SUBTILE` (`world_feed::ground_hd`), and the height is taken above the
//!     focus ground that the host reports.
//! - Unknown geometry is unpickable:
//!   - no host entry for the exact key;
//!   - an unresolved side-panel pan (`GameplayView::project` gives `None`);
//!   - a non-finite box.
//! - [`StashGeometry`] carries the installed definition for the host:
//!   - the objects.txt row;
//!   - the HD definition (record order of `data/hd/objects/objects.json` -> `chests/bank.json`);
//!   - its models (installed path, mesh-space bounds, mesh and skinned-mesh counts);
//!   - the root rotation fields and the state machine reference.
//!   - It is never turned into a pick area.
//! - Placement: the engine host places the instance with the camp rule (`object_pick::root_world`).
//!   It is a HYPOTHESIS: `rotationOverride` with object heading 0 at the host's ground. The object heading
//!   (`doNotInheritRotation` false) and the ground height are UNRESOLVED. The pick follows whatever the host
//!   staged.
//!
//! # Installed data
//!
//! - objects.txt record 267 = `Bank` / `bank` / token `b6` / `*ID` 267:
//!   - `Selectable0` 1, `Selectable1..7` 0;
//!   - `SizeX`/`SizeY` 1/1, `NameOffset` -40, `OperateFn` 32;
//!   - `Left`/`Top`/`Width`/`Height` 1/0/0/0, so the table has no hit box.
//!   - The record index skips the `Expansion` separator row. `*ID` equals the index on records 0..=572; the D2R rows
//!     573..=586 differ, and their class-id rule is UNRESOLVED and unused. The parse refuses a record whose `*ID`
//!     differs.
//! - `data/hd/objects/objects.json`: 587 keys in record order; key 267 is `bank`, asset path `chests`. This is the
//!   camp_fx rule.
//! - `chests/bank.json`:
//!   - `rotationOverride` (0, 0.3826834, 0, 0.9238795), `doNotInheritRotation` false, `doNotUseHDHeight` false;
//!   - model `torso.model`; the storage holds `torso_lod0..4.model` (the camp rule reads `_lod0`);
//!   - `state_machine_filename` "" and no animations. The storage has an unreferenced `bank_state_machine.json`
//!     (Neutral -> `bank_neutral.animation`, not installed); the skeleton `bank.skeleton` is not installed.
//! - `torso_lod0.model`: one mesh `chest_bank1Shape`, not skinned, 4161 vertices, render layer 1. So the drawn stash
//!   is a static mesh, and hover needs no animation input ([`StashGeometry::is_static`]).
//!
//! # Waypoint geometry and interaction
//!
//! - In objpreset.txt, Act 1 id 52 = `WaypointOutsideAct1` = objects.txt
//!   record 119 (`*ID` 119, `OperateFn` 23, `Selectable0..2` 1/0/1). Each Act 1 town DS1 (`towne1`, `townn1`,
//!   `towns1`, `townw1`) holds one such type-2 preset. objects.json key 119 = `waypoint_outside_act_1`, asset
//!   `waypoint_portals`. Its definition names `torso.model` (installed `torso_lod0.model`), `special1.model` (not
//!   installed) and a state machine; the skeleton is not installed.
//! - The installed objects.txt `OperateFn` selects eligible waypoint classes. The HD index supplies each class's
//!   own original definition. The host loads an instance after the server confirms its class, GUID and position.
//! - The regular camp path draws the waypoint torso. A matching
//!   server waypoint takes the box of that preset. An unbound waypoint uses the installed drawable parts in the
//!   same Standard props pass.
//! - The binding issues its keys from the 0x51 / 0x0A events with the stash tracker's rules (`world_objects`), by
//!   GUID: a waypoint assignment spawns a new key (a repeated one renews it, the same HYPOTHESIS as the stash);
//!   another class on its GUID, a 0x0A for unit type 2 and an act load remove it. No `ClientWorld` field tracks
//!   waypoint objects, so the binding reads the events itself.
//! - **Pick.** [`StashBinding::pickables`] lists each live waypoint whose spawn mode is selectable (objects.txt
//!   `Selectable[mode]`). Town waypoints spawn Opened (mode 2). Waypoint operation 23 has no town
//!   requirement. The window offers only waypoints with drawn geometry.
//!   A drawn waypoint's pick rectangle also covers its classic selection box
//!   ([`crate::classic_select`], the COF box gate and the padded piece boxes of the
//!   installed classic sprite in the spawn mode). For class 429 (`yy`, Opened) that is 129 x 115 classic pixels
//!   around the subtile; for class 119 (`wp`) it spans the classic stone platform. The original rule does not
//!   extend to the Harrogath stone platform: in the classic game it is floor tiles, in D2R the environment model
//!   `waypoint01_01`, and neither is an object piece. D2R parity of the classic rule is a HYPOTHESIS.
//! - **Press.** The window's press names the exact key, as for the stash (`Action::OperateStash`, the world press
//!   path). Play asks [`StashBinding::waypoint_request`] first: for the live, selectable waypoint instance of that key
//!   it returns the server GUID, and `WaypointGuard::interact` sends 0x13 (unit type 2, GUID).
//!   The server walks the player there and operates it. Operation 23 answers with the
//!   menu 0x63, which `ClientWorld::waypoints` and the existing menu, travel and close path take from there. Any
//!   other key goes on to the stash path unchanged ([`StashBinding::open_request`] refuses waypoint keys).
//!
//! # UNRESOLVED
//!
//! - Object versus monster priority in the original hover. [`pick_world`] applies the shared depth rule to both
//!   types (HOST POLICY).
//! - The waypoint hover title (object titles are UNRESOLVED for the stash too).
//! - Whether the original client sends a waypoint press while a menu is open: the guard refuses it, because the
//!   server already holds the interaction.
//! - The live object mode (0x0E).
//! - Object heading and ground height (placement, above).

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

use d2r_game::units::HD_UNITS_PER_SUBTILE;
use d2r_ui::draw::Rect;
use d2r_ui::monster_target::{iso_depth, pick, PickCandidate};
use d2_gs::d2gs::WorldEvent;
use d2_gs::skill_casts::{parse_cast, CastPacket};
use d2_gs::stash_commands::{StashCommand, StashCompletion, StashGuard, StashObject};
use d2_gs::waypoints::{MenuRefused, WaypointMenu, WaypointSession};
use d2_gs::world_objects::{StashTracker, StashUnit, OBJECT_STASH, UNIT_OBJECT};

use crate::monster_view::{ActorKey, GameplayView};
use crate::stash_view::{StashSession, UPDATEUI_CLOSESTASH, UPDATEUI_CLOSETRADE, UPDATEUI_OPENSTASH};
use crate::world::ClientWorld;

pub mod hover;

pub const OBJECTS_TXT: &str = "data/global/excel/objects.txt";
pub const HD_OBJECTS: &str = "data/hd/objects/objects.json";
pub const HD_OBJECTS_DIR: &str = "data/hd/objects";
/// objects.txt record of the Act 1 waypoint (`WaypointOutsideAct1`, objpreset Act 1 id 52; module notes "Town
/// waypoint"). Drawn, offered to the pick and operated through play's waypoint guard.
#[cfg(test)]
pub const OBJECT_WAYPOINT_ACT1: u16 = 119;
/// objects.txt dispatches each waypoint class through the same operation.
const OPERATE_WAYPOINT: i32 = 23;

// ---------------------------------------------------------------------------------------------------------------
// Installed record and HD definition
// ---------------------------------------------------------------------------------------------------------------

/// The objects.txt columns the selection and its host use.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ObjectRow {
    pub record: u16,
    pub class: String,
    pub name: String,
    pub token: String,
    /// `Selectable0..7`, by object mode.
    pub selectable: [bool; 8],
    pub size: [i32; 2],
    pub name_offset: i32,
    pub operate_fn: i32,
    /// bug 1: how long mode 1 (operating) plays before the object is in mode 2 (opened)
    /// ([`crate::portal_pick::operate_ms`]: `FrameCnt1`, `FrameDelta1`, `CycleAnim1`, `IsDoor`), None when the
    /// record has no `Mode2` or the columns are absent (a fixture table).
    pub operate_ms: Option<u32>,
}

impl ObjectRow {
    /// Check objects.txt `Selectable[mode]`. Modes outside 0..8 are unselectable.
    pub fn selectable_in(&self, mode: u8) -> bool {
        self.selectable.get(usize::from(mode)).copied().unwrap_or(false)
    }

    /// Record `record` of an objects.txt text: data rows without the `Expansion` separator. With a `*ID` column the
    /// row's value must equal the record (module notes).
    pub fn parse(text: &str, record: u16) -> Result<Self, String> {
        let (header, mut rows) = object_rows(text)?;
        let row = rows.nth(usize::from(record)).ok_or_else(|| format!("objects.txt: no record {record}"))?;
        Self::from_row(&header, row, record)
    }

    fn from_row(header: &[&str], row: &str, record: u16) -> Result<Self, String> {
        let col = |name: &str| header.iter().position(|h| h.trim() == name).ok_or_else(|| format!("objects.txt: no column {name}"));
        let cells: Vec<&str> = row.split('\t').collect();
        let cell = |name: &str| -> Result<String, String> { Ok(cells.get(col(name)?).map_or("", |c| c.trim()).to_owned()) };
        let int = |name: &str| -> Result<i32, String> { cell(name)?.parse().map_err(|_| format!("objects.txt record {record}: {name} is not a number")) };
        if col("*ID").is_ok() && cell("*ID")? != record.to_string() {
            return Err(format!("objects.txt: record {record} has *ID {:?}", cell("*ID")?));
        }
        let mut selectable = [false; 8];
        for (m, s) in selectable.iter_mut().enumerate() {
            *s = int(&format!("Selectable{m}"))? != 0;
        }
        Ok(Self {
            record,
            class: cell("Class")?,
            name: cell("Name")?,
            token: cell("Token")?,
            selectable,
            size: [int("SizeX")?, int("SizeY")?],
            name_offset: int("NameOffset")?,
            operate_fn: int("OperateFn")?,
            operate_ms: (|| {
                let opt = |name: &str| col(name).ok().and_then(|i| cells.get(i)).and_then(|c| c.trim().parse::<i32>().ok());
                // Advance from mode 1 to 2 only when objects.txt `Mode2` is set.
                if opt("Mode2")? == 0 {
                    return None;
                }
                crate::portal_pick::operate_ms(opt("FrameCnt1")?, opt("FrameDelta1")?, opt("CycleAnim1")? != 0, opt("IsDoor")? != 0)
            })(),
        })
    }
}

fn object_rows(text: &str) -> Result<(Vec<&str>, impl Iterator<Item = &str>), String> {
    let mut lines = text.trim_start_matches('\u{feff}').lines();
    let header = lines.next().ok_or("objects.txt: empty")?.split('\t').collect();
    let rows = lines.filter(|line| !line.trim().is_empty() && line.split('\t').next().map(str::trim) != Some("Expansion"));
    Ok((header, rows))
}

/// `objects.json` keys in file order (= the objects.txt record order) with their asset paths. This is the line rule
/// of the viewer's camp objects: serde_json maps sort their keys, so a parsed map loses the order.
pub fn hd_object_keys(text: &str) -> Vec<(String, String)> {
    text.lines()
        .map(str::trim_start)
        .filter(|t| t.starts_with('"') && t.contains("asset_path"))
        .map(|t| {
            let key = t[1..].split('"').next().unwrap_or("").to_owned();
            let asset = t.split("\"asset_path\"").nth(1).and_then(|r| r.split('"').nth(1)).unwrap_or("").to_owned();
            (key, asset)
        })
        .collect()
}

#[derive(Clone, Debug)]
struct WaypointDefinition {
    row: ObjectRow,
    path: String,
    /// The classic selection box per selectable mode (`crate::classic_select`), read from the
    /// installed classic COF / DCC headers. Empty when the files are absent: the pick keeps the drawn HD box.
    select: BTreeMap<u8, crate::classic_select::ClassicBox>,
    /// Objects.txt `AutoMap` of the record (`None`: no such column, a fixture
    /// table). The Act I waypoints (119, 157, ...) have 0: their automap mark is the DS1 floor tile's cel 307.
    automap: Option<u16>,
}

/// Resolve the waypoint classes through the operate table and HD index.
/// The renderer loads the geometry on the first confirmed assignment.
/// The classic selection box of each selectable mode of every waypoint definition (module note "Pick").
fn load_waypoint_select_boxes(definitions: &mut BTreeMap<u16, WaypointDefinition>, read: impl Fn(&str) -> Option<Vec<u8>>) {
    for d in definitions.values_mut() {
        for mode in (0..8u8).filter(|&m| d.row.selectable_in(m)) {
            if let Some(b) = crate::classic_select::load_select_box(&d.row.token, mode, &read) {
                d.select.insert(mode, b);
            }
        }
    }
}

fn waypoint_definitions(objects: &str, index: &str) -> Result<BTreeMap<u16, WaypointDefinition>, String> {
    let (header, rows) = object_rows(objects)?;
    let operate = header.iter().position(|col| col.trim() == "OperateFn").ok_or("objects.txt: no column OperateFn")?;
    let automap_col = header.iter().position(|col| col.trim() == "AutoMap");
    let keys = hd_object_keys(index);
    Ok(rows.enumerate().filter_map(|(record, source)| {
        let operate_fn = source.split('\t').nth(operate)?.trim().parse::<i32>().ok()?;
        if operate_fn != OPERATE_WAYPOINT {
            return None;
        }
        let (key, asset) = keys.get(record)?;
        if asset == "dummy" || asset.is_empty() || key.is_empty() {
            return None;
        }
        let record = u16::try_from(record).ok()?;
        let row = ObjectRow::from_row(&header, source, record).ok()?;
        let automap = automap_col.map(|c| source.split('\t').nth(c).and_then(|v| v.trim().parse::<u16>().ok()).unwrap_or(0));
        Some((record, WaypointDefinition { row, path: format!("{HD_OBJECTS_DIR}/{asset}/{key}.json"), select: BTreeMap::new(), automap }))
    }).collect())
}

/// The HD unit definition of one object record.
#[derive(Clone, Debug, PartialEq)]
pub struct HdObjectDefinition {
    /// `data/hd/objects/<asset_path>/<key>.json`.
    pub path: String,
    pub key: String,
    /// `ModelDefinitionComponent.filename` of each entity, in file order.
    pub models: Vec<String>,
    pub skeleton: Option<String>,
    /// `UnitRootComponent.state_machine_filename`; `None` when empty or absent.
    pub state_machine: Option<String>,
    /// Root `rotationOverride` (x, y, z, w): stored, not applied (module notes).
    pub rotation_override: Option<[f32; 4]>,
    pub do_not_inherit_rotation: Option<bool>,
    pub do_not_use_hd_height: Option<bool>,
}

impl HdObjectDefinition {
    pub fn parse(path: &str, key: &str, json: &[u8]) -> Result<Self, String> {
        let v: serde_json::Value = serde_json::from_slice(json).map_err(|e| format!("{path}: {e}"))?;
        let mut d = Self { path: path.to_owned(), key: key.to_owned(), models: Vec::new(), skeleton: None, state_machine: None, rotation_override: None, do_not_inherit_rotation: None, do_not_use_hd_height: None };
        for c in v["entities"].as_array().into_iter().flatten().flat_map(|e| e["components"].as_array().into_iter().flatten()) {
            match c["type"].as_str() {
                Some("UnitRootComponent") => {
                    let q = &c["rotationOverride"];
                    let f = |a: &str| q[a].as_f64().map(|x| x as f32);
                    d.rotation_override = match (f("x"), f("y"), f("z"), f("w")) {
                        (Some(x), Some(y), Some(z), Some(w)) => Some([x, y, z, w]),
                        _ => None,
                    };
                    d.do_not_inherit_rotation = c["doNotInheritRotation"].as_bool();
                    d.do_not_use_hd_height = c["doNotUseHDHeight"].as_bool();
                    d.state_machine = c["state_machine_filename"].as_str().filter(|s| !s.is_empty()).map(str::to_owned);
                }
                Some("ModelDefinitionComponent") => d.models.extend(c["filename"].as_str().map(str::to_owned)),
                Some("SkeletonDefinitionComponent") => d.skeleton = c["filename"].as_str().map(str::to_owned),
                _ => {}
            }
        }
        if d.models.is_empty() {
            return Err(format!("{path}: no model"));
        }
        Ok(d)
    }
}

/// What an installed `.model` file holds for hover.
#[derive(Clone, Debug, PartialEq)]
pub struct ModelSummary {
    /// Mesh-space bounds `[lo, hi]` over every vertex (vertex scale applied by `d2r_assets::model::read_model`).
    pub bounds: [[f32; 3]; 2],
    pub meshes: usize,
    /// Meshes with bone weights: drawn posed, so their rows depend on a clip.
    pub skinned_meshes: usize,
}

pub fn model_summary(bytes: &[u8]) -> Result<ModelSummary, String> {
    let mut reader = d2r_assets::gr2::Reader::new(bytes).map_err(|e| e.to_string())?;
    let model = d2r_assets::model::read_model(&mut reader).map_err(|e| e.to_string())?;
    let mut b = [[f32::INFINITY; 3], [f32::NEG_INFINITY; 3]];
    for p in model.meshes.iter().flat_map(|m| m.vertices.iter().map(|v| v.position)) {
        for c in 0..3 {
            b[0][c] = b[0][c].min(p[c]);
            b[1][c] = b[1][c].max(p[c]);
        }
    }
    if !b.iter().flatten().all(|x| x.is_finite()) {
        return Err("model has no finite vertex".into());
    }
    Ok(ModelSummary { bounds: b, meshes: model.meshes.len(), skinned_meshes: model.meshes.iter().filter(|m| m.skinned).count() })
}

/// The installed path of an authored model: the authored path, else its `_lod0.model` (camp rule).
pub fn installed_model(authored: &str, files: &dyn ObjectFiles) -> Result<(String, Vec<u8>), String> {
    match files.read(authored) {
        Ok(b) => Ok((authored.to_owned(), b)),
        Err(error) => {
            let stem = authored.strip_suffix(".model").ok_or(error)?;
            let lod0 = format!("{stem}_lod0.model");
            files.read(&lod0).map(|b| (lod0, b))
        }
    }
}

/// Read access to installed files (`data/...` paths).
pub trait ObjectFiles {
    fn read(&self, rel: &str) -> Result<Vec<u8>, String>;
}

impl ObjectFiles for d2r_assets::gamefiles::GameFiles {
    fn read(&self, rel: &str) -> Result<Vec<u8>, String> {
        d2r_assets::gamefiles::GameFiles::read(self, rel).map_err(|e| e.to_string())
    }
}

/// An installed object record, resolved once and shared by every instance (`Arc`): the stash, and the
/// waypoint ([`Self::load_record`]).
#[derive(Clone, Debug, PartialEq)]
pub struct StashGeometry {
    pub row: ObjectRow,
    pub definition: HdObjectDefinition,
    /// Per authored model: (installed path or the authored path, its summary or why there is none).
    pub models: Vec<(String, Result<ModelSummary, String>)>,
}

impl StashGeometry {
    /// Reads objects.txt, objects.json, the HD definition and its LOD 0 models. A missing table or definition fails the
    /// load (nothing is pickable then); an unreadable model keeps its error in `models`.
    pub fn load(files: &dyn ObjectFiles) -> Result<Arc<Self>, String> {
        Self::load_record(files, OBJECT_STASH)
    }

    /// [`Self::load`] for any objects.txt record (the same record -> objects.json key -> definition rule).
    pub fn load_record(files: &dyn ObjectFiles, record: u16) -> Result<Arc<Self>, String> {
        let text = |rel: &str| files.read(rel).map(|b| String::from_utf8_lossy(&b).into_owned());
        let row = ObjectRow::parse(&text(OBJECTS_TXT)?, record)?;
        let keys = hd_object_keys(&text(HD_OBJECTS)?);
        let (key, asset) = keys.get(usize::from(record)).ok_or_else(|| format!("{HD_OBJECTS}: no key for record {record}"))?;
        let path = format!("{HD_OBJECTS_DIR}/{asset}/{key}.json");
        let definition = HdObjectDefinition::parse(&path, key, &files.read(&path)?)?;
        let models = definition
            .models
            .iter()
            .map(|m| match installed_model(m, files) {
                Ok((path, bytes)) => (path, model_summary(&bytes)),
                Err(e) => (m.clone(), Err(e)),
            })
            .collect();
        Ok(Arc::new(Self { row, definition, models }))
    }

    /// The drawn geometry is static: no state machine is referenced and every model reads with no skinned mesh. The
    /// installed stash qualifies (module notes), so its drawn rows, and its hover bounds, need no clip.
    pub fn is_static(&self) -> bool {
        self.definition.state_machine.is_none() && !self.models.is_empty() && self.models.iter().all(|(_, s)| s.as_ref().is_ok_and(|s| s.skinned_meshes == 0))
    }
}

// ---------------------------------------------------------------------------------------------------------------
// Identity and eligibility (game-state side)
// ---------------------------------------------------------------------------------------------------------------

/// Identity of one object instance: the server GUID plus the local generation (module notes).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ObjectKey {
    pub guid: u32,
    pub generation: u32,
}

impl ObjectKey {
    /// The engine world frame's supplier key (d2r-render `object_pick::actors::object_key`):
    /// `(generation << 32) | guid`, below the renderer's external bit. `None` from generation 2^30 on: such an
    /// instance is not given to the engine, so it is not pickable.
    pub fn supplier_key(self) -> Option<u64> {
        (self.generation < 1 << 30).then(|| (u64::from(self.generation) << 32) | u64::from(self.guid))
    }

    /// The inverse of [`Self::supplier_key`]; `None` for a key that no object instance gives.
    pub fn from_supplier_key(key: u64) -> Option<Self> {
        (key >> 62 == 0 && key >> 32 < 1 << 30).then(|| Self { guid: key as u32, generation: (key >> 32) as u32 })
    }
}

/// What a world host does with an object instance.
#[derive(Clone, Debug, PartialEq)]
pub enum ObjectCommand {
    /// Create the instance at the server position (subtiles). The host's ground is `world_feed::ground_hd` plus its
    /// terrain height. The definition path identifies the renderer's shared model set.
    Spawn { key: ObjectKey, subtile: [f32; 2], mode: u8, record: u16, definition: String },
    /// Drop the instance and its drawn bounds.
    Despawn { key: ObjectKey },
}

/// One server object instruction for the engine world frame host, in its own terms:
/// `(supplier key, Some((objects.txt record, installed HD definition path, HD ground x z)))`, or `None` for a
/// removal. This is the argument pair of d2r-render `ServerObjectHost::object_command` /
/// `ServerObjects::supply` (grassref hooks); d2r-client does not depend on d2r-render, so the window
/// host passes it on unchanged.
pub type HostObjectCommand = (u64, Option<(i32, String, [f32; 2])>);

impl ObjectCommand {
    /// The command in the host's terms. The ground is `world_feed::ground_hd` of the server subtile (the absolute
    /// subtile frame; whether the host's plan frame needs an offset is the host's HYPOTHESIS, see its notes).
    /// `None` for a key from generation 2^30 on, which is never given to the engine (`ObjectKey::supplier_key`).
    /// The spawn mode stays client-side for the objects.txt selectability check.
    pub fn host_command(&self) -> Option<HostObjectCommand> {
        match self {
            Self::Spawn { key, subtile, record, definition, .. } => Some((key.supplier_key()?, Some((i32::from(*record), definition.clone(), crate::world_feed::ground_hd(*subtile))))),
            Self::Despawn { key } => Some((key.supplier_key()?, None)),
        }
    }
}

/// An eligible object published to the window for this snapshot.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PickableObject {
    pub key: ObjectKey,
    /// Server position, subtiles.
    pub subtile: [f32; 2],
    /// Classic draw order (`iso_depth`), the depth rule of the monster pick.
    pub depth: f32,
}

/// The state the eligibility rules read, taken from `ClientWorld` (or a test fixture).
#[derive(Clone, Copy, Debug)]
pub struct WorldFacts<'a> {
    pub tracker: &'a StashTracker,
    /// `ClientWorld::in_town()` (collide's single town source).
    pub in_town: Option<bool>,
}

impl<'a> WorldFacts<'a> {
    pub fn of(world: &'a ClientWorld) -> Self {
        Self { tracker: &world.stash_object, in_town: world.in_town() }
    }
}

/// The game-state side of the stash selection: one per `ClientWorld` (module data flow).
#[derive(Clone, Debug)]
pub struct StashBinding {
    geometry: Option<Arc<StashGeometry>>,
    /// Act loads (0x03) seen since this binding was made.
    act_epoch: u64,
    /// The issued key, the unit it was issued for, and its act epoch.
    live: Option<(ObjectKey, StashUnit, u64)>,
    /// One counter for every key this binding issues (stash and waypoints), so no two instances share a key.
    generation: u32,
    commands: Vec<ObjectCommand>,
    /// The installed waypoint definitions by compiled objects.txt record.
    waypoint_definitions: BTreeMap<u16, WaypointDefinition>,
    /// Live waypoint instances by server GUID (module notes "Town waypoint").
    waypoints: BTreeMap<u32, LiveWaypoint>,
    /// waypoint flames: each live waypoint's mode change since the last
    /// [`Self::take_mode_feed`], for the object effect input ([`MODE_FEED_ENV`]).
    mode_feed: Vec<(ObjectKey, u8)>,
    /// Session-persistent lit waypoints keyed by
    /// `(act, record, subtile_x / 4, subtile_y / 4)` — preserved across act switches and overland returns
    /// within the same game seed, cleared on new game (`seed` change) or `UnloadComplete`.
    lit_waypoints: std::collections::BTreeSet<(u8, u16, i32, i32)>,
    session_seed: Option<u32>,
    current_act: u8,
    current_area: u16,
    /// When the local player last sent a WaypointTravel (`0x49` level != 0), so arrival flame bursts do not
    /// play the click-activation sound (`object_waypoint_open`).
    wp_travel_at: Option<std::time::Instant>,
    /// One-shot activation sounds queued when the waypoint enters Opened.
    sounds: Vec<(&'static str, [f32; 2])>,
    /// Unlit out-of-town waypoints that just transitioned `0 -> 1` on click (so `play.rs` can issue the
    /// follow-up 0x13 interaction to open the waypoint menu on the first click).
    wp_activated_for_menu: Vec<ObjectKey>,
    /// Active ambient flame loops (`object_waypoint_fire_loop`) for lit (mode 2) waypoints by GUID.
    wp_loops: BTreeMap<u32, WaypointLoop>,
    wp_stopped: Vec<u64>,
}

/// Retail waypoint flame/sound rules (`D2R_WAYPOINT_RETAIL=0` off).
pub const WAYPOINT_RETAIL_ENV: &str = "D2R_WAYPOINT_RETAIL";
/// Preserve `wp_travel_at` and `lit_waypoints` across cross-act `UnloadComplete` +
/// `ActLoaded` transitions (e.g. Act V Frigid Highlands -> Act I Cold Plains) and promote an unlit WP when `0x63`
/// opens its menu (`D2R_WP_CROSS_ACT_LIT=0` restores legacy clear-on-unload).
pub const WP_CROSS_ACT_LIT_ENV: &str = "D2R_WP_CROSS_ACT_LIT";
/// `sounds.txt` activation sound when clicking an unlit out-of-town waypoint (maps to `object_waypoint_open_hd`).
pub const WAYPOINT_OPEN_SOUND: &str = "object_waypoint_open";
/// `sounds.txt` ambient flame loop on lit (mode 2) waypoints.
pub const WAYPOINT_FIRE_LOOP: &str = "object_waypoint_fire_loop";
const WP_TRAVEL_WINDOW_MS: u64 = 15_000;

fn waypoint_retail_on() -> bool {
    std::env::var(WAYPOINT_RETAIL_ENV).map_or(true, |v| v.trim() != "0")
}

fn waypoint_cross_act_lit_on() -> bool {
    std::env::var(WP_CROSS_ACT_LIT_ENV).map_or(true, |v| v.trim() != "0")
}

#[derive(Clone, Debug)]
struct WaypointLoop {
    at: [f32; 2],
    voice: Option<(u64, String, String)>,
    started: bool,
}

/// Forward the waypoint's mode (0x51 spawn, 0x0E updates and the local Operating to Opened
/// transition) to `__a_ObjectState`. Flame layer 18 requires state 2, which the camp preset
/// already supplies. With `D2R_WAYPOINT_FX_MODE=0`, server-spawned effects stay at state 0.
pub const MODE_FEED_ENV: &str = "D2R_WAYPOINT_FX_MODE";

/// One live waypoint instance: its key and what its 0x51 sent.
#[derive(Clone, Copy, Debug, PartialEq)]
struct LiveWaypoint {
    key: ObjectKey,
    record: u16,
    /// Server position, subtiles.
    subtile: [f32; 2],
    /// The mode sent with the assignment, then each server 0x0E object mode ([`StashBinding::on_frame`]).
    mode: u8,
    /// bug 1: when mode 1 (operating) ends and the client itself moves the waypoint to mode 2
    /// ([`StashBinding::advance`]).
    opens_at: Option<std::time::Instant>,
    /// Armed on first activation via object mode or a matched menu on an unlit waypoint.
    /// `object_waypoint_open` fires synchronously when the waypoint reaches `Opened` (`mode 2`) and the blue flame
    /// VFX (`vfx_waypoint_fire.particles` layer 18, `__a_ObjectState == 2`) actually ignites.
    ignite_sound_pending: bool,
}

impl StashBinding {
    /// `geometry`: the installed stash definition. `None` (not loaded) makes nothing pickable.
    pub fn new(geometry: Option<Arc<StashGeometry>>) -> Self {
        Self {
            geometry,
            act_epoch: 0,
            live: None,
            generation: 0,
            commands: Vec::new(),
            waypoint_definitions: BTreeMap::new(),
            waypoints: BTreeMap::new(),
            mode_feed: Vec::new(),
            lit_waypoints: Default::default(),
            session_seed: None,
            current_act: 0,
            current_area: 0,
            wp_travel_at: None,
            sounds: Vec::new(),
            wp_activated_for_menu: Vec::new(),
            wp_loops: BTreeMap::new(),
            wp_stopped: Vec::new(),
        }
    }

    /// Record that the local player initiated a WaypointTravel (`0x49` level != 0)
    /// so the destination waypoint plays its flame burst without the click-activation sound.
    pub fn note_waypoint_travel(&mut self) {
        self.wp_travel_at = Some(std::time::Instant::now());
    }

    fn arrived_via_wp(&self, now: std::time::Instant) -> bool {
        self.wp_travel_at.is_some_and(|t| now.saturating_duration_since(t) <= std::time::Duration::from_millis(WP_TRAVEL_WINDOW_MS))
    }

    fn wp_session_key(&self, record: u16, subtile: [f32; 2]) -> (u8, u16, i32, i32) {
        (self.current_act, record, (subtile[0] as i32).div_euclid(4), (subtile[1] as i32).div_euclid(4))
    }

    fn sync_wp_loop(&mut self, guid: u32) {
        let want = self.waypoints.get(&guid).filter(|w| waypoint_retail_on() && w.mode == 2).map(|w| w.subtile);
        match (self.wp_loops.contains_key(&guid), want) {
            (true, Some(at)) => {
                if let Some(l) = self.wp_loops.get_mut(&guid) {
                    l.at = at;
                }
            }
            (true, None) => {
                if let Some(old) = self.wp_loops.remove(&guid) {
                    self.wp_stopped.extend(old.voice.map(|v| v.0));
                }
            }
            (false, Some(at)) => {
                self.wp_loops.insert(guid, WaypointLoop { at, voice: None, started: false });
            }
            (false, None) => {}
        }
    }

    fn stop_all_wp_loops(&mut self) {
        for (_, old) in std::mem::take(&mut self.wp_loops) {
            self.wp_stopped.extend(old.voice.map(|v| v.0));
        }
    }

    /// Unlit out-of-town waypoints that just transitioned `0 -> 1` on click (follow-up 0x13 opens WP menu).
    pub fn take_activated_waypoints(&mut self) -> Vec<ObjectKey> {
        std::mem::take(&mut self.wp_activated_for_menu)
    }

    /// Drive 3D ambient flame loops (`object_waypoint_fire_loop`) for lit (mode 2) waypoints.
    pub fn run_waypoint_loops(&mut self, sounds: &mut crate::item_sounds::ItemSounds, listener: [f32; 2]) {
        for v in self.wp_stopped.drain(..) {
            sounds.stop_voice(v);
        }
        for l in self.wp_loops.values_mut() {
            match &l.voice {
                None if !l.started => {
                    l.started = true;
                    l.voice = sounds.play_loop_at(WAYPOINT_FIRE_LOOP, l.at, listener);
                }
                Some((v, member, path)) => {
                    if !sounds.place_voice(*v, member, path, l.at, listener) {
                        l.voice = None;
                    }
                }
                None => {}
            }
        }
    }

    /// Live server waypoints as automap icon marks (cel `307`, drawn above Act II/IV/V town pictures).
    ///
    /// Only objects with nonzero objects.txt `AutoMap` get a unit cel. D2R parity is unverified.
    /// Act I waypoints have `AutoMap` 0. The DS1 floor tile supplies cel 307 and an extra live cel
    /// can fall outside the 5 HD `replace_static` window, duplicating the icon.
    /// `D2R_AUTOMAP_WP_TABLE_CEL=0` restores a cel for every waypoint.
    pub fn automap_waypoint_marks(&self) -> Vec<crate::automap_marks::Mark> {
        use crate::automap_marks::{live_objects_on, Kind, Mark};
        if !live_objects_on() {
            return Vec::new();
        }
        let table_rule = std::env::var_os("D2R_AUTOMAP_WP_TABLE_CEL").is_none_or(|v| v != "0");
        self.waypoints
            .values()
            .filter(|w| !table_rule || self.waypoint_definitions.get(&w.record).and_then(|d| d.automap).is_none_or(|cel| cel != 0))
            .map(|w| Mark {
                subtile: w.subtile,
                walk: None,
                kind: Kind::ObjectCel { cel: 307, replace_static: Some(307) },
            })
            .collect()
    }

    /// Read the active installed catalog. The host loads each waypoint model on its first assignment.
    pub fn from_active() -> Self {
        let Some(files) = d2r_assets::gamefiles::active() else { return Self::new(None) };
        let stash = StashGeometry::load(files).inspect_err(|e| eprintln!("stash pick: installed bank not loaded ({e})")).ok();
        let mut out = Self::new(stash);
        let load_waypoints = || {
            let objects = files.read(OBJECTS_TXT).map_err(|e| e.to_string())?;
            let index = files.read(HD_OBJECTS).map_err(|e| e.to_string())?;
            waypoint_definitions(&String::from_utf8_lossy(&objects), &String::from_utf8_lossy(&index))
        };
        match load_waypoints() {
            Ok(mut definitions) => {
                load_waypoint_select_boxes(&mut definitions, |p| files.read(p).ok());
                out.waypoint_definitions = definitions;
            }
            Err(e) => eprintln!("stash pick: waypoint catalog not loaded ({e})"),
        }
        out
    }

    pub fn geometry(&self) -> Option<&Arc<StashGeometry>> {
        self.geometry.as_ref()
    }

    /// Call after `ClientWorld::apply(event)` for every event.
    ///
    /// A 0x51 for the stash class renews the key even when GUID, position and mode repeat: the server sent a new
    /// instance (a 0x0A the client missed), as a repeated monster assignment makes a new spawn
    /// (`monster_view::ActorSync`, "sent again (a missed 0x0A)"). The host drops the old instance and its box.
    /// How the original client handles duplicate object GUIDs is unverified.
    pub fn on_event(&mut self, event: &WorldEvent, world: &ClientWorld) {
        self.on_waypoint_event(event, world);
        let renew = match event {
            WorldEvent::ActLoaded { .. } => {
                self.act_epoch += 1;
                false
            }
            WorldEvent::Object(assign) => assign.class == OBJECT_STASH,
            _ => false,
        };
        self.sync_renew(world.stash_object.stash().copied(), renew);
    }

    /// Apply 0x0E object updates (unit type 2, GUID, mode as u32 at byte 8).
    /// An arrival waypoint can spawn Operating (mode 1, objects.txt `Selectable1` 0).
    /// Keeping the 0x51 mode after opening would leave it unpickable.
    /// Return true when a live waypoint changes mode. Disable with `D2R_WAYPOINT_MODE=0`.
    pub fn on_frame(&mut self, raw: &[u8]) -> bool {
        if std::env::var("D2R_WAYPOINT_MODE").is_ok_and(|v| v.trim() == "0") {
            return false;
        }
        let Some((CastPacket::ObjectState { unit_type: UNIT_OBJECT, unit_id: guid, anim_mode, .. }, _)) = parse_cast(raw) else {
            return false;
        };
        let mode = u8::try_from(anim_mode).unwrap_or(u8::MAX);
        eprintln!("stash: object 0x0E guid {guid} mode {mode} (live waypoint: {:?})", self.waypoints.get(&guid).map(|w| w.mode));
        let now = std::time::Instant::now();
        let opens_at = self.waypoints.get(&guid).and_then(|w| self.waypoint_definitions.get(&w.record)).and_then(|d| Self::opens_at(d, mode, now));
        let via_wp = self.arrived_via_wp(now);
        let retail = waypoint_retail_on();
        let changed = match self.waypoints.get_mut(&guid) {
            Some(w) if w.mode != mode => {
                let prev = w.mode;
                w.mode = mode;
                w.opens_at = opens_at;
                self.mode_feed.push((w.key, mode));
                let (w_key, rec, subtile) = (w.key, w.record, w.subtile);
                let sk = (self.current_act, rec, (subtile[0] as i32).div_euclid(4), (subtile[1] as i32).div_euclid(4));
                let was_lit = retail && self.session_seed.is_some() && self.lit_waypoints.contains(&sk);
                // Blue flames in `vfx_waypoint_fire.particles` spawn at `__a_ObjectState == 2`
                // (`Opened`). When an unopened waypoint (`prev == 0`) enters `Operating` (`mode == 1`), arm
                // `ignite_sound_pending` so `object_waypoint_open` (`object_waypointignite_hd.flac`) fires right when
                // mode reaches `2` (in `advance` or on a direct `0 -> 2` / `1 -> 2` server 0x0E) — never 800-1040 ms
                // prematurely before the flames visually appear, and never on arrival waypoints spawned in mode 1/2.
                if mode == 0 {
                    w.ignite_sound_pending = false;
                } else if prev == 0 && mode == 1 {
                    if !retail || !via_wp {
                        if !was_lit {
                            w.ignite_sound_pending = true;
                        }
                        if retail {
                            self.wp_activated_for_menu.push(w_key);
                        }
                    }
                    if retail {
                        self.lit_waypoints.insert(sk);
                    }
                } else if mode == 2 {
                    if (prev == 0 && (!retail || (!via_wp && !was_lit))) || (prev == 1 && w.ignite_sound_pending) {
                        self.sounds.push((WAYPOINT_OPEN_SOUND, subtile));
                    }
                    w.ignite_sound_pending = false;
                    if retail {
                        self.lit_waypoints.insert(sk);
                    }
                }
                true
            }
            _ => false,
        };
        if changed {
            self.sync_wp_loop(guid);
        }
        changed
    }

    /// Defensive promotion when the server opens a waypoint menu (`0x63`) on a live waypoint
    /// that was still locally in mode 0 (e.g. already unlocked on server so no `0x0E` arrived). Lights its flames
    /// (`1 -> 2`), records it in `lit_waypoints`, and plays the click activation sound once.
    pub fn on_waypoint_menu_opened(&mut self, guid: u32) {
        if !waypoint_retail_on() || !waypoint_cross_act_lit_on() {
            return;
        }
        let now = std::time::Instant::now();
        let Some(w) = self.waypoints.get(&guid).filter(|w| w.mode == 0) else { return };
        let sk = self.wp_session_key(w.record, w.subtile);
        let opens_at = self.waypoint_definitions.get(&w.record).and_then(|d| Self::opens_at(d, 1, now));
        let newly_lit = self.lit_waypoints.insert(sk);
        let ignite = newly_lit && !self.arrived_via_wp(now);
        if let Some(w) = self.waypoints.get_mut(&guid) {
            w.mode = 1;
            w.opens_at = opens_at;
            // A matched menu confirms operation. Only the Opened transition starts the sound.
            w.ignite_sound_pending = ignite;
            self.mode_feed.push((w.key, 1));
        }
        self.sync_wp_loop(guid);
    }

    /// Track confirmed waypoint assignments by GUID. Every removal names a key whose spawn was queued.
    fn on_waypoint_event(&mut self, event: &WorldEvent, world: &ClientWorld) {
        match event {
            WorldEvent::UnloadComplete => {
                self.sounds.clear();
                for w in std::mem::take(&mut self.waypoints).into_values() {
                    self.commands.push(ObjectCommand::Despawn { key: w.key });
                }
                self.stop_all_wp_loops();
                if !waypoint_cross_act_lit_on() {
                    self.lit_waypoints.clear();
                    self.session_seed = None;
                    self.wp_travel_at = None;
                }
            }
            WorldEvent::ActLoaded { act, area, seed } => {
                self.sounds.clear();
                for w in std::mem::take(&mut self.waypoints).into_values() {
                    self.commands.push(ObjectCommand::Despawn { key: w.key });
                }
                self.stop_all_wp_loops();
                let same_act_new_seed = self.session_seed.is_some()
                    && self.session_seed != Some(*seed)
                    && *act == self.current_act;
                let reset_lit = if waypoint_cross_act_lit_on() {
                    same_act_new_seed && !self.arrived_via_wp(std::time::Instant::now())
                } else {
                    self.session_seed != Some(*seed)
                };
                if reset_lit {
                    self.lit_waypoints.clear();
                    self.wp_travel_at = None;
                }
                self.session_seed = Some(*seed);
                self.current_act = *act;
                self.current_area = *area;
            }
            WorldEvent::Object(assign) => {
                if let Some(w) = self.waypoints.remove(&assign.guid) {
                    self.commands.push(ObjectCommand::Despawn { key: w.key });
                    self.sync_wp_loop(assign.guid);
                }
                if let Some(def) = self.waypoint_definitions.get(&assign.class) {
                    let now = std::time::Instant::now();
                    let subtile = [f32::from(assign.position.x), f32::from(assign.position.y)];
                    let sk = self.wp_session_key(assign.class, subtile);
                    let retail = waypoint_retail_on();
                    let via_wp = self.arrived_via_wp(now);
                    let was_lit = self.session_seed.is_some() && self.lit_waypoints.contains(&sk);
                    let in_town = world.in_town().unwrap_or_else(|| matches!(self.current_area, 1 | 40 | 75 | 103 | 109));
                    let effective_mode = if !retail {
                        assign.mode
                    } else if via_wp || assign.mode == 1 {
                        // Retail Rules 3 & 4: porting via WP (to unlit or already-lit) plays taller flame burst (1 -> 2).
                        self.lit_waypoints.insert(sk);
                        if via_wp {
                            self.wp_travel_at = None;
                        }
                        1
                    } else if in_town {
                        // Retail Rule 1: town waypoints are always lit.
                        self.lit_waypoints.insert(sk);
                        2
                    } else if was_lit {
                        // Retail Rule 5: out-of-town WP stays lit across same-session overland return & act switches.
                        2
                    } else {
                        // Retail Rule 1: out-of-town WPs always start unlit & silent even if already unlocked.
                        0
                    };
                    self.generation = self.generation.wrapping_add(1);
                    let key = ObjectKey { guid: assign.guid, generation: self.generation };
                    let opens_at = Self::opens_at(def, effective_mode, now);
                    self.waypoints.insert(assign.guid, LiveWaypoint { key, record: assign.class, subtile, mode: effective_mode, opens_at, ignite_sound_pending: false });
                    self.mode_feed.push((key, effective_mode));
                    self.commands.push(ObjectCommand::Spawn {
                        key, subtile, mode: effective_mode, record: assign.class, definition: def.path.clone(),
                    });
                    self.sync_wp_loop(assign.guid);
                }
            }
            WorldEvent::Monster(d2_gs::monsters::MonsterPacket::Removed { unit }) if unit.unit_type == UNIT_OBJECT => {
                if let Some(w) = self.waypoints.remove(&unit.id.0) {
                    self.commands.push(ObjectCommand::Despawn { key: w.key });
                    self.sync_wp_loop(unit.id.0);
                }
            }
            _ => {}
        }
    }

    /// Brings the key up to the tracked unit and the act epoch (module notes); queues the host commands.
    fn sync(&mut self, now: Option<StashUnit>) {
        self.sync_renew(now, false);
    }

    /// [`Self::sync`]; `renew` issues a new key for an unchanged unit too.
    fn sync_renew(&mut self, now: Option<StashUnit>, renew: bool) {
        if !renew && self.live.map(|(_, u, e)| (u, e)) == now.map(|u| (u, self.act_epoch)) {
            return;
        }
        if let Some((key, _, _)) = self.live.take() {
            self.commands.push(ObjectCommand::Despawn { key });
        }
        if let Some(unit) = now {
            self.generation = self.generation.wrapping_add(1);
            let key = ObjectKey { guid: unit.guid, generation: self.generation };
            self.live = Some((key, unit, self.act_epoch));
            if let Some(geometry) = &self.geometry {
                self.commands.push(ObjectCommand::Spawn {
                    key, subtile: [f32::from(unit.position.x), f32::from(unit.position.y)], mode: unit.spawn_mode,
                    record: geometry.row.record, definition: geometry.definition.path.clone(),
                });
            }
        }
    }

    /// The host commands queued since the last call, oldest first.
    pub fn take_commands(&mut self) -> Vec<ObjectCommand> {
        std::mem::take(&mut self.commands)
    }

    /// drharro test driver (`crate::move_script` `stash`): the live Bank's key and server subtile.
    pub fn live_stash(&self) -> Option<(ObjectKey, (u16, u16))> {
        self.live.map(|(key, unit, _)| (key, (unit.position.x, unit.position.y)))
    }

    /// The live unit of `key` if it is eligible now (module rules), else `None`.
    pub fn eligible(&self, key: ObjectKey, facts: WorldFacts) -> Option<StashUnit> {
        let (k, unit, epoch) = self.live?;
        let row = &self.geometry.as_ref()?.row;
        let ok = k == key
            && epoch == self.act_epoch
            && facts.tracker.stash() == Some(&unit)
            && facts.in_town == Some(true)
            && row.record == OBJECT_STASH
            && row.selectable_in(unit.spawn_mode);
        ok.then_some(unit)
    }

    /// The objects the window may offer to the pick this snapshot: the eligible stash (zero or one), then each live,
    /// selectable waypoint in GUID order (module notes "Town waypoint").
    pub fn pickables(&self, facts: WorldFacts) -> Vec<PickableObject> {
        let stash = self.live.and_then(|(key, _, _)| {
            self.eligible(key, facts).map(|u| {
                let subtile = [f32::from(u.position.x), f32::from(u.position.y)];
                PickableObject { key, subtile, depth: iso_depth(subtile) }
            })
        });
        let waypoints = self.waypoints.values().filter(|w| self.waypoint_selectable(w)).map(|w| PickableObject { key: w.key, subtile: w.subtile, depth: iso_depth(w.subtile) });
        stash.into_iter().chain(waypoints).collect()
    }

    #[cfg(feature = "world")]
    pub(crate) fn label_row(&self) -> Option<&ObjectRow> {
        Some(&self.geometry.as_ref()?.row)
    }

    #[cfg(feature = "world")]
    pub(crate) fn label_key(&self, facts: WorldFacts<'_>) -> Option<ObjectKey> {
        let (key, _, _) = self.live?;
        self.eligible(key, facts)?;
        Some(key)
    }

    /// The classic selection box of each live, selectable waypoint in its spawn mode
    /// (`crate::classic_select`), with its server subtile.
    pub fn classic_select_boxes(&self) -> Vec<ClassicSelect> {
        self.waypoints.values().filter(|w| self.waypoint_selectable(w)).filter_map(|w| {
            let b = *self.waypoint_definitions.get(&w.record)?.select.get(&w.mode)?;
            Some(ClassicSelect { key: w.key, subtile: w.subtile, select: b })
        }).collect()
    }

    /// Confirmed bindings for the opt-in Harrogath press trace, in server GUID order.
    pub(crate) fn harrogath_press_bindings(&self) -> Vec<(ObjectKey, u8)> {
        self.waypoints.values().filter(|w| w.record == 429 && self.waypoint_selectable(w))
            .map(|w| (w.key, w.mode)).collect()
    }

    /// The installed row of a current, selectable waypoint.
    pub fn waypoint_label_row(&self, key: ObjectKey) -> Option<&ObjectRow> {
        let live = self.waypoints.get(&key.guid).filter(|live| live.key == key)?;
        let row = &self.waypoint_definitions.get(&live.record)?.row;
        row.selectable_in(live.mode).then_some(row)
    }

    /// An arrival waypoint can receive 0x0E mode 1 without a later update. Advance locally to
    /// Opened (mode 2) when the animation ends ([`crate::portal_pick::operate_ms`]).
    /// Only mode 2 is selectable during this transition. `D2R_WAYPOINT_OPENS=0` keeps the server mode.
    pub fn advance(&mut self, now: std::time::Instant) -> bool {
        let mut opened = Vec::new();
        for (&guid, w) in self.waypoints.iter_mut() {
            if w.mode == 1 && w.opens_at.is_some_and(|t| now >= t) {
                w.mode = 2;
                w.opens_at = None;
                eprintln!("stash: waypoint {:?} operating ended: mode 2 (client step, objects.txt FrameCnt1/FrameDelta1)", w.key);
                self.mode_feed.push((w.key, 2));
                if w.ignite_sound_pending {
                    w.ignite_sound_pending = false;
                    self.sounds.push((WAYPOINT_OPEN_SOUND, w.subtile));
                }
                opened.push((guid, w.record, w.subtile));
            }
        }
        let changed = !opened.is_empty();
        for (guid, rec, subtile) in opened {
            if waypoint_retail_on() {
                let sk = self.wp_session_key(rec, subtile);
                self.lit_waypoints.insert(sk);
            }
            self.sync_wp_loop(guid);
        }
        changed
    }

    /// waypoint flames: the waypoint mode changes since the last call, oldest first ([`MODE_FEED_ENV`];
    /// empty when off).
    pub(crate) fn take_mode_feed(&mut self) -> Vec<(ObjectKey, u8)> {
        let feed = std::mem::take(&mut self.mode_feed);
        if std::env::var(MODE_FEED_ENV).is_ok_and(|v| v.trim() == "0") { Vec::new() } else { feed }
    }

    /// Live opened waypoints (`mode == 2`, HD state `Opened` -> `object_waypoint_fire_loop`).
    pub fn opened_waypoints(&self) -> Vec<(u32, [f32; 2])> {
        self.waypoints.iter().filter(|(_, w)| w.mode == 2).map(|(&guid, w)| (guid, w.subtile)).collect()
    }

    /// Queued 3D waypoint activation sounds (`object_waypoint_open`) since the last call.
    pub fn take_sounds(&mut self) -> Vec<(&'static str, [f32; 2])> {
        std::mem::take(&mut self.sounds)
    }

    fn opens_at(def: &WaypointDefinition, mode: u8, now: std::time::Instant) -> Option<std::time::Instant> {
        if mode != 1 || std::env::var("D2R_WAYPOINT_OPENS").is_ok_and(|v| v.trim() == "0") {
            return None;
        }
        def.row.operate_ms.map(|ms| now + std::time::Duration::from_millis(u64::from(ms)))
    }

    fn waypoint_selectable(&self, w: &LiveWaypoint) -> bool {
        self.waypoint_definitions.get(&w.record).is_some_and(|d| d.row.selectable_in(w.mode))
    }

    /// Play's re-check of a window press on `key`: the waypoint's server GUID for client 0x13
    /// (`d2_gs::waypoints::WaypointGuard::interact`), only while `key` is the live, selectable waypoint
    /// instance issued for that GUID. `None` for any other key: a stale or reused GUID is another key, and a stash key
    /// keeps [`Self::open_request`].
    /// The current key of the live waypoint `guid` (the cast script presses it like the window).
    pub fn waypoint_key(&self, guid: u32) -> Option<ObjectKey> {
        self.waypoints.get(&guid).map(|w| w.key)
    }

    /// Every live waypoint, selectable or not: key, subtile, spawn mode, selectable.
    pub fn live_waypoints(&self) -> Vec<(ObjectKey, [f32; 2], u8, bool)> {
        self.waypoints.values().map(|w| (w.key, w.subtile, w.mode, self.waypoint_selectable(w))).collect()
    }

    pub fn waypoint_request(&self, key: ObjectKey) -> Option<u32> {
        let w = self.waypoints.get(&key.guid).filter(|w| w.key == key)?;
        self.waypoint_selectable(w).then_some(key.guid)
    }

    /// Whether `key` is still the live waypoint instance for its GUID
    /// (including while mode == 1 Operating right after clicking an unlit out-of-town WP, when `Selectable1 == 0`
    /// but the server sends `0x63` to open the menu on the first click!).
    pub fn has_live_waypoint(&self, key: ObjectKey) -> bool {
        self.waypoints.get(&key.guid).is_some_and(|w| w.key == key)
    }

    /// The window picked `key` and asks to interact: the object for `StashGuard::open`, only if `key` is still the
    /// eligible live stash of this act.
    pub fn open_request(&self, key: ObjectKey, facts: WorldFacts) -> Option<StashObject> {
        let unit = self.eligible(key, facts)?;
        Some(StashObject { guid: unit.guid, class: u32::from(OBJECT_STASH) })
    }
}

/// The last successfully sent local Bank press, until its reply or binding is retired.
#[derive(Default)]
pub struct StashOpenConfirmation {
    sent: Option<ObjectKey>,
}

impl StashOpenConfirmation {
    /// Record the key only after the existing stash guard's open command was written successfully.
    pub fn sent(&mut self, key: ObjectKey) {
        self.sent = Some(key);
    }

    /// Call after applying world events and updating the binding. A retired key cannot regain its reply even if a
    /// later assignment reuses the GUID. The wire guard still serializes writes until its reply or timeout.
    pub fn revalidate(&mut self, binding: &StashBinding, facts: WorldFacts<'_>) {
        if self.sent.is_some_and(|key| binding.open_request(key, facts).is_none()) {
            self.sent = None;
        }
    }

    /// `0x77 16` carries only the action byte. Accept an open in the context of a sent press on the current Bank.
    /// The request timeout permits another press, so a late reply can still open a continuously eligible Bank.
    pub fn on_trade_ui(
        &mut self,
        action: u8,
        binding: &StashBinding,
        facts: WorldFacts<'_>,
        guard: &mut StashGuard,
        session: &mut StashSession,
    ) -> Option<StashCompletion> {
        let completion = guard.on_trade_ui(action);
        if action == UPDATEUI_OPENSTASH && self.sent.take().and_then(|key| binding.open_request(key, facts)).is_none() {
            return None;
        }
        if matches!(action, UPDATEUI_CLOSETRADE | UPDATEUI_CLOSESTASH) {
            self.sent = None;
            if matches!(guard.pending(), Some(StashCommand::Open { .. })) {
                guard.cancel();
            }
        }
        session.on_trade_ui(action);
        completion
    }
}

/// Local 0x13 ownership for a drawn waypoint. The server's 0x63 has a GUID but no instance generation.
#[derive(Default)]
pub struct WaypointPress {
    sent: Option<(ObjectKey, u64)>,
    accepted: Option<(ObjectKey, u32)>,
}

impl WaypointPress {
    /// Keep one outstanding key until a matching reply or the standard client confirmation interval. A second press
    /// of the same live key is allowed because the neutral waypoint's first operation can send no menu.
    pub fn can_send(&self, key: ObjectKey, now_ms: u64) -> bool {
        self.sent.is_none_or(|(old, deadline)| old == key || now_ms >= deadline)
    }

    /// Record only a successful 0x13 write. Keep a retired key until its reply or a permitted replacement so a late
    /// response during a level change cannot become the new generation's open.
    pub fn sent(&mut self, key: ObjectKey, now_ms: u64) {
        self.sent = Some((key, now_ms.saturating_add(d2_gs::ui_commands::CONFIRM_TIMEOUT_MS)));
    }

    /// Pending pressed waypoint key awaiting its 0x63 menu (used for first-click unlit WP follow-up 0x13).
    pub fn pending_key(&self) -> Option<ObjectKey> {
        self.sent.map(|(k, _)| k)
    }

    /// Route the accepted live menu and its activation together. History-only replies never operate a waypoint.
    pub fn on_menu_and_promote(
        &mut self,
        menu: &WaypointMenu,
        binding: &mut StashBinding,
        session: &mut WaypointSession,
    ) -> Result<bool, MenuRefused> {
        let opened = self.on_menu(menu, binding, session)?;
        if opened {
            binding.on_waypoint_menu_opened(menu.object);
        }
        Ok(opened)
    }

    /// Always observe valid server history. Open the menu only for a reply to the exact local key still in the binding
    /// (including mode 1 Operating during first-click unlit WP activation).
    pub fn on_menu(&mut self, menu: &WaypointMenu, binding: &StashBinding, session: &mut WaypointSession) -> Result<bool, MenuRefused> {
        let matching = self.sent.filter(|(key, _)| key.guid == menu.object);
        let open = matching.filter(|(key, _)| binding.has_live_waypoint(*key));
        if let Some((key, _)) = open {
            session.on_menu(menu)?;
            self.accepted = Some((key, session.opens()));
        } else {
            session.on_menu_history(menu)?;
        }
        if matching.is_some() {
            self.sent = None;
        }
        Ok(open.is_some())
    }

    /// Drop the accepted menu if its bound object generation was removed or replaced.
    pub fn retire_stale_open(&mut self, binding: &StashBinding, session: &mut WaypointSession) {
        let Some((key, opened)) = self.accepted else { return };
        if session.opens() != opened || session.open().is_none_or(|menu| menu.object != key.guid) {
            self.accepted = None;
        } else if binding.waypoint_key(key.guid) != Some(key) {
            session.close();
            self.accepted = None;
        }
    }
}

// ---------------------------------------------------------------------------------------------------------------
// Drawn bounds and pick (window side)
// ---------------------------------------------------------------------------------------------------------------

/// What the host drew for one object instance this frame (module notes).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum DrawnObject {
    /// The host's screen rectangle of the drawn object, output pixels, y down.
    Screen(Rect),
    /// The world AABB of the drawn object's vertices (HD units; x and z on the ground, y up), and the host's ground
    /// height at the camera focus (the player's ground plane of `GameplayView`).
    WorldBox { lo: [f32; 3], hi: [f32; 3], focus_ground_y: f32 },
}

/// Per instance, what the host drew this frame.
pub type ObjectDrawnBounds = HashMap<ObjectKey, DrawnObject>;

impl DrawnObject {
    /// The screen rectangle: `Screen` as given; `WorldBox` as the bounding rectangle of its eight corners projected
    /// with the original gameplay camera. `None` for an unresolved pan or non-finite input.
    pub fn screen_rect(&self, view: &GameplayView) -> Option<Rect> {
        let rect = match *self {
            DrawnObject::Screen(r) => r,
            DrawnObject::WorldBox { lo, hi, focus_ground_y } => {
                let (mut a, mut b) = ([f32::INFINITY; 2], [f32::NEG_INFINITY; 2]);
                for i in 0..8 {
                    let c = |axis: usize| if i >> axis & 1 == 0 { lo[axis] } else { hi[axis] };
                    let p = view.project([c(0) / HD_UNITS_PER_SUBTILE, c(2) / HD_UNITS_PER_SUBTILE], c(1) - focus_ground_y)?;
                    a = [a[0].min(p[0]), a[1].min(p[1])];
                    b = [b[0].max(p[0]), b[1].max(p[1])];
                }
                Rect::new(a[0], a[1], b[0] - a[0], b[1] - a[1])
            }
        };
        ([rect.x, rect.y, rect.w, rect.h].iter().all(|v| v.is_finite()) && rect.w > 0. && rect.h > 0.).then_some(rect)
    }
}

/// The window's drawn bounds from the engine world frame's object boxes
/// (`ServerObjects::drawn_bounds`: drawn this frame, overlapping the output; supplier key, `[x, y, w, h]`).
pub fn drawn_from_supplier(bounds: &[(u64, [f32; 4])]) -> ObjectDrawnBounds {
    bounds.iter().filter_map(|&(k, r)| Some((ObjectKey::from_supplier_key(k)?, DrawnObject::Screen(Rect::new(r[0], r[1], r[2], r[3]))))).collect()
}

/// Pick candidates of the published objects whose exact key the host drew. Everything else is unpickable.
pub fn object_candidates<'a>(objects: &'a [PickableObject], drawn: &'a ObjectDrawnBounds, view: &'a GameplayView) -> impl Iterator<Item = PickCandidate<ObjectKey>> + 'a {
    object_candidates_with(objects, drawn, view, &[])
}

/// One object's classic selection box (`crate::classic_select`) at its server subtile.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ClassicSelect {
    pub key: ObjectKey,
    pub subtile: [f32; 2],
    pub select: crate::classic_select::ClassicBox,
}

impl ClassicSelect {
    /// The box in output pixels around an explicit screen root pixel (such as the world host's
    /// projected 3D object root from the same rendered frame), classic pixels times `scale`.
    pub fn screen_rect_at(&self, root: [f32; 2], scale: f32) -> Option<Rect> {
        let b = self.select;
        let r = Rect::new(
            root[0] + b.left as f32 * scale,
            root[1] + b.top as f32 * scale,
            (b.right - b.left + 1) as f32 * scale,
            (b.bottom - b.top + 1) as f32 * scale,
        );
        ([r.x, r.y, r.w, r.h].iter().all(|v| v.is_finite()) && r.w > 0. && r.h > 0.).then_some(r)
    }

    /// The box in output pixels around the subtile's screen point (`GameplayView::project` at the focus plane, the
    /// classic flat projection; with the unit ground ray the drawn object keeps that screen point), classic pixels
    /// times `GameplayView::scale`.
    pub fn screen_rect(&self, view: &GameplayView) -> Option<Rect> {
        let p = view.project(self.subtile, 0.)?;
        self.screen_rect_at(p, view.scale())
    }
}

/// Allow classic-select boxes (waypoints) to remain pickable before
/// the HD object model finishes streaming into `drawn` bounds. `D2R_WAYPOINT_JOIN=0`: require drawn HD bounds.
pub(crate) fn waypoint_join_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("D2R_WAYPOINT_JOIN").map_or(true, |v| v.trim() != "0"))
}

/// [`object_candidates`] with the classic selection boxes. A drawn object (the host's exact key) with a classic box
/// takes the bounding rectangle of its drawn box and its classic box. The classic box is the original rule
/// (`classic_select`); keeping the drawn HD box as well is HOST POLICY, so nothing drawn becomes unpickable.
/// An object the host did not draw stays unpickable.
pub fn object_candidates_with<'a>(objects: &'a [PickableObject], drawn: &'a ObjectDrawnBounds, view: &'a GameplayView, classic: &'a [ClassicSelect]) -> impl Iterator<Item = PickCandidate<ObjectKey>> + 'a {
    object_candidates_with_fallback(objects, drawn, view, classic, false)
}

/// [`object_candidates_with`] that optionally falls back to an offered
/// object's classic selection box while its HD bounds are still streaming after join (`allow_classic_fallback`).
pub fn object_candidates_with_fallback<'a>(
    objects: &'a [PickableObject],
    drawn: &'a ObjectDrawnBounds,
    view: &'a GameplayView,
    classic: &'a [ClassicSelect],
    allow_classic_fallback: bool,
) -> impl Iterator<Item = PickCandidate<ObjectKey>> + 'a {
    object_candidates_with_roots(objects, drawn, &[], view, classic, allow_classic_fallback)
}

/// [`object_candidates_with_fallback`] using the world host's projected 3D object roots
/// (`FrameBounds::object_roots`) when uniquely present so classic selection boxes stay locked onto
/// the rendered waypoint geometry even on sloped or elevated surfaces.
pub fn object_candidates_with_roots<'a>(
    objects: &'a [PickableObject],
    drawn: &'a ObjectDrawnBounds,
    roots: &'a [(u64, [f32; 2])],
    view: &'a GameplayView,
    classic: &'a [ClassicSelect],
    allow_classic_fallback: bool,
) -> impl Iterator<Item = PickCandidate<ObjectKey>> + 'a {
    let scale = view.scale();
    objects.iter().filter_map(move |o| {
        let drawn_rect = drawn.get(&o.key).and_then(|b| b.screen_rect(view));
        let rendered_root = o.key.supplier_key().and_then(|supplier| {
            let mut matching = roots.iter().filter(|(k, _)| *k == supplier);
            let (_, root) = matching.next()?;
            (matching.next().is_none() && root.iter().all(|v| v.is_finite())).then_some(*root)
        });
        let classic_rect = classic.iter().find(|c| c.key == o.key).and_then(|c| {
            rendered_root
                .and_then(|root| c.screen_rect_at(root, scale))
                .or_else(|| c.screen_rect(view))
        });
        let rect = match (drawn_rect, classic_rect) {
            (Some(r), Some(c)) => {
                let (x0, y0) = (r.x.min(c.x), r.y.min(c.y));
                let (x1, y1) = ((r.x + r.w).max(c.x + c.w), (r.y + r.h).max(c.y + c.h));
                Rect::new(x0, y0, x1 - x0, y1 - y0)
            }
            (Some(r), None) => r,
            (None, Some(c)) if allow_classic_fallback => c,
            (None, _) => return None,
        };
        Some(PickCandidate { key: o.key, rect, depth: o.depth, selectable: true })
    })
}

/// What the cursor is over.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WorldPick {
    Monster(ActorKey),
    Object(ObjectKey),
}

/// One shared `monster_target::pick` over the monster candidates (monster_view's filtered hover candidates) and the
/// object candidates.
pub fn pick_world(
    monsters: impl IntoIterator<Item = PickCandidate<ActorKey>>,
    objects: impl IntoIterator<Item = PickCandidate<ObjectKey>>,
    cursor: [f32; 2],
) -> Option<WorldPick> {
    let m = monsters.into_iter().map(|c| PickCandidate { key: WorldPick::Monster(c.key), rect: c.rect, depth: c.depth, selectable: c.selectable });
    let o = objects.into_iter().map(|c| PickCandidate { key: WorldPick::Object(c.key), rect: c.rect, depth: c.depth, selectable: c.selectable });
    pick(m.chain(o), cursor)
}

#[cfg(test)]
mod tests {
    //! Authored fixtures only, no installed file or capture:
    //! - an objects.txt with the used columns and 268 rows, where row 267 copies the installed `Bank` values;
    //! - synthetic 0x51 / 0x07 / 0x03 events;
    //! - town tables in the installed column layout (as in world.rs);
    //! - host bounds standing in for a host's drawn output (a test fixture, not a fallback).
    use super::*;
    use d2_gs::area_state::{RoomMessage, TownLevels};
    use d2_gs::d2gs::Position;
    use d2_gs::monsters::ServerUnitId;
    use d2_gs::world_objects::ObjectAssign;

    use crate::monster_view::ViewPan;

    const HEADER: &str = "Class\tName\t*ID\tToken\tSelectable0\tSelectable1\tSelectable2\tSelectable3\tSelectable4\tSelectable5\tSelectable6\tSelectable7\tSizeX\tSizeY\tNameOffset\tOperateFn";

    fn objects_txt(with_expansion: bool, bank_id: &str) -> String {
        let mut t = String::from(HEADER);
        for i in 0..268u32 {
            if with_expansion && i == 100 {
                t.push_str("\r\nExpansion");
            }
            let row = if i == 267 { format!("Bank\tbank\t{bank_id}\tb6\t1\t0\t0\t0\t0\t0\t0\t0\t1\t1\t-40\t32") } else { format!("Obj{i}\tobj\t{i}\tzz\t0\t0\t0\t0\t0\t0\t0\t0\t1\t1\t0\t0") };
            t.push_str("\r\n");
            t.push_str(&row);
        }
        t
    }

    fn geometry() -> Arc<StashGeometry> {
        let row = ObjectRow::parse(&objects_txt(false, "267"), OBJECT_STASH).unwrap();
        let definition = HdObjectDefinition { path: "p".into(), key: "bank".into(), models: vec!["m.model".into()], skeleton: None, state_machine: None, rotation_override: None, do_not_inherit_rotation: None, do_not_use_hd_height: None };
        Arc::new(StashGeometry { row, definition, models: Vec::new() })
    }

    /// 0x51 for the stash at subtile (100, 200).
    fn stash_assign(guid: u32, mode: u8) -> ObjectAssign {
        object_assign(guid, OBJECT_STASH, mode, [100, 200])
    }

    /// 0x51 for any class and subtile.
    fn object_assign(guid: u32, class: u16, mode: u8, at: [u16; 2]) -> ObjectAssign {
        let mut p = vec![0x51, 2];
        p.extend_from_slice(&guid.to_le_bytes());
        for v in [class, at[0], at[1]] {
            p.extend_from_slice(&v.to_le_bytes());
        }
        p.extend_from_slice(&[mode, 0]);
        ObjectAssign::parse(&p).unwrap()
    }

    fn assign(guid: u32, mode: u8) -> WorldEvent {
        WorldEvent::Object(stash_assign(guid, mode))
    }

    fn tracker(guid: u32, mode: u8) -> StashTracker {
        let mut t = StashTracker::new();
        t.on_assign(&stash_assign(guid, mode));
        t
    }

    fn room(add: bool, x: u16, level: u8) -> WorldEvent {
        let [x0, x1] = x.to_le_bytes();
        WorldEvent::Room(RoomMessage::parse(&[if add { 0x07 } else { 0x08 }, x0, x1, 7, 0, level]).unwrap())
    }

    /// A world in the Rogue Encampment with the town tables loaded.
    fn town_world() -> ClientWorld {
        let mut w = ClientWorld::new("Sage");
        w.towns = Some(Arc::new(TownLevels::from_tables(b"act\ttown\n0\tAct 1 - Town\n1\tAct 2 - Town\n", b"Name\tId\nAct 1 - Town\t1\nAct 1 - Wilderness 1\t2\nAct 2 - Town\t40\n").unwrap()));
        w
    }

    fn feed(b: &mut StashBinding, w: &mut ClientWorld, e: WorldEvent) {
        w.apply(&e);
        b.on_event(&e, w);
    }

    #[test]
    fn installed_record_and_definition_rules() {
        let row = ObjectRow::parse(&objects_txt(true, "267"), 267).unwrap();
        assert_eq!((row.class.as_str(), row.name.as_str(), row.token.as_str(), row.size, row.name_offset, row.operate_fn), ("Bank", "bank", "b6", [1, 1], -40, 32));
        assert!(row.selectable_in(0) && !row.selectable_in(1) && !row.selectable_in(8));
        assert!(ObjectRow::parse(&objects_txt(true, "266"), 267).is_err(), "*ID must equal the record");
        assert!(ObjectRow::parse(&objects_txt(false, "267"), 268).is_err());
        let keys = hd_object_keys("{\n  \"null\":   { \"asset_path\": \"dummy\" },\n  \"zeta\":   { \"asset_path\": \"chests\" },\n  \"alpha\": { \"asset_path\": \"x\" }\n}");
        assert_eq!(keys.iter().map(|(k, _)| k.as_str()).collect::<Vec<_>>(), ["null", "zeta", "alpha"], "file order, not sorted");
        let def = br#"{"entities":[{"components":[{"type":"UnitRootComponent","state_machine_filename":"","rotationOverride":{"x":0.0,"y":0.3826834,"z":0.0,"w":0.9238795},"doNotInheritRotation":false,"doNotUseHDHeight":false},{"type":"SkeletonDefinitionComponent","filename":"s.skeleton"}]},{"components":[{"type":"ModelDefinitionComponent","filename":"data/hd/objects/chests/bank/model/torso.model"}]}]}"#;
        let d = HdObjectDefinition::parse("p", "bank", def).unwrap();
        assert_eq!((d.models.len(), d.skeleton.as_deref(), d.state_machine.as_deref(), d.rotation_override, d.do_not_inherit_rotation), (1, Some("s.skeleton"), None, Some([0., 0.382_683_4, 0., 0.923_879_5]), Some(false)));
        // camp path rule against a fixture storage that holds only the LOD files.
        struct Lods;
        impl ObjectFiles for Lods {
            fn read(&self, rel: &str) -> Result<Vec<u8>, String> {
                if rel.ends_with("_lod0.model") { Ok(b"m".to_vec()) } else { Err(format!("{rel}: not in the fixture")) }
            }
        }
        assert_eq!(installed_model(&d.models[0], &Lods).map(|(p, _)| p).unwrap(), "data/hd/objects/chests/bank/model/torso_lod0.model");
        assert!(installed_model("a/b.skeleton", &Lods).is_err());
        // Static only with no state machine and every model read without a skinned mesh.
        let summary = |skinned| ModelSummary { bounds: [[0.; 3], [1.; 3]], meshes: 1, skinned_meshes: skinned };
        let mut g = (*geometry()).clone();
        assert!(!g.is_static(), "no model read: not static");
        g.models = vec![("m_lod0.model".into(), Ok(summary(0)))];
        assert!(g.is_static());
        g.models.push(("n.model".into(), Err("unreadable".into())));
        assert!(!g.is_static());
        g.models = vec![("m_lod0.model".into(), Ok(summary(1)))];
        assert!(!g.is_static(), "skinned mesh");
        g.models = vec![("m_lod0.model".into(), Ok(summary(0)))];
        g.definition.state_machine = Some("sm.json".into());
        assert!(!g.is_static(), "a referenced state machine");
    }

    /// At the Act I camp edge, 8-tile rooms cover the camp (level 1, x 856..880 / y 896..928)
    /// and Blood Moor (level 2, y 888). North of the stash at (868, 904) the nearby rooms span both
    /// levels. Use the room under the hero so the stash remains available from either side in town.
    #[test]
    fn the_bank_is_eligible_on_both_sides_of_the_camp_edge() {
        let at = |tx: u16, ty: u16| Position { x: tx * 5 + 2, y: ty * 5 + 2 };
        let side = |hero: Position| -> (Option<bool>, usize, bool) {
            let mut w = town_world();
            let mut b = StashBinding::new(Some(geometry()));
            feed(&mut b, &mut w, WorldEvent::ActLoaded { act: 0, area: 1, seed: 7 });
            let stash = at(868, 904);
            feed(&mut b, &mut w, WorldEvent::Object(object_assign(9, OBJECT_STASH, 0, [stash.x, stash.y])));
            let row = hero.y / 5 - (hero.y / 5) % 8;
            for x in (856u16..=880).step_by(8) {
                for (level, y) in std::iter::once((2u8, 888u16)).chain((896u16..=928).step_by(8).map(|y| (1u8, y))) {
                    if y + 8 >= row && y <= row + 8 {
                        let ([x0, x1], [y0, y1]) = (x.to_le_bytes(), y.to_le_bytes());
                        feed(&mut b, &mut w, WorldEvent::Room(RoomMessage::parse(&[0x07, x0, x1, y0, y1, level]).unwrap()));
                    }
                }
            }
            w.position = Some(hero);
            let facts = WorldFacts::of(&w);
            let picks = b.pickables(facts);
            let open = picks.first().is_some_and(|p| b.open_request(p.key, facts) == Some(StashObject { guid: 9, class: u32::from(OBJECT_STASH) }));
            (w.in_town(), picks.len(), open)
        };
        assert_eq!(side(at(868, 920)), (Some(true), 1, true), "south of the stash: town rooms only");
        assert_eq!(side(at(868, 897)), (Some(true), 1, true), "north of the stash: mixed near set, the hero's room is the camp");
        assert_eq!(side(at(868, 890)), (Some(false), 0, false), "in the Blood Moor row: not town");
    }

    #[test]
    fn only_the_live_same_act_guid_in_confirmed_town_is_eligible() {
        let mut w = town_world();
        let mut b = StashBinding::new(Some(geometry()));
        feed(&mut b, &mut w, WorldEvent::ActLoaded { act: 0, area: 1, seed: 7 });
        feed(&mut b, &mut w, assign(9, 0));
        let spawned = b.take_commands();
        let k1 = match spawned.as_slice() {
            [ObjectCommand::Spawn { key, subtile, mode: 0, .. }] => {
                assert_eq!(*subtile, [100., 200.]);
                *key
            }
            other => panic!("{other:?}"),
        };
        assert_eq!(b.pickables(WorldFacts::of(&w)), Vec::<PickableObject>::new(), "no room yet: town unknown");
        assert_eq!(b.open_request(k1, WorldFacts::of(&w)), None);
        feed(&mut b, &mut w, room(true, 10, 1));
        assert_eq!(w.in_town(), Some(true));
        assert_eq!(b.pickables(WorldFacts::of(&w)), [PickableObject { key: k1, subtile: [100., 200.], depth: 300. }]);
        assert_eq!(b.open_request(k1, WorldFacts::of(&w)), Some(StashObject { guid: 9, class: 267 }));
        feed(&mut b, &mut w, room(true, 11, 2));
        assert_eq!((w.in_town(), b.open_request(k1, WorldFacts::of(&w))), (None, None), "town edge: unknown");
        feed(&mut b, &mut w, room(false, 11, 2));
        // Act reload with a reassignment of the same GUID before the next sync: a new key, the old one is dead.
        let e = WorldEvent::ActLoaded { act: 0, area: 1, seed: 7 };
        w.apply(&e);
        w.apply(&assign(9, 0));
        b.on_event(&e, &w);
        let k2 = b.pickables(WorldFacts { tracker: &w.stash_object, in_town: Some(true) })[0].key;
        assert_ne!(k1, k2);
        assert!(matches!(b.take_commands().as_slice(), [ObjectCommand::Despawn { key }, ObjectCommand::Spawn { key: n, .. }] if *key == k1 && *n == k2));
        let facts = WorldFacts { tracker: &w.stash_object, in_town: Some(true) };
        assert_eq!(b.open_request(k1, facts), None, "a key from the previous act epoch");
        assert!(b.open_request(k2, facts).is_some());
        // Removal seen by the tracker but not yet by the binding: no longer eligible.
        w.apply(&WorldEvent::Monster(d2_gs::monsters::MonsterPacket::Removed { unit: d2_gs::monsters::UnitRef { unit_type: 2, id: ServerUnitId(9) } }));
        let facts = WorldFacts { tracker: &w.stash_object, in_town: Some(true) };
        assert_eq!((b.open_request(k2, facts), b.pickables(facts)), (None, Vec::new()));
        // A mode whose Selectable column is 0, and an object outside town, are never offered.
        let t = tracker(9, 1);
        b.sync(t.stash().copied());
        assert_eq!(b.pickables(WorldFacts { tracker: &t, in_town: Some(true) }), Vec::<PickableObject>::new(), "Selectable1 is 0");
        let t = tracker(9, 0);
        let mut unloaded = StashBinding::new(None);
        unloaded.sync(t.stash().copied());
        assert!(unloaded.take_commands().is_empty() && unloaded.pickables(WorldFacts { tracker: &t, in_town: Some(true) }).is_empty(), "no installed record: unpickable");
        let mut outside = StashBinding::new(Some(geometry()));
        outside.sync(t.stash().copied());
        assert_eq!(outside.pickables(WorldFacts { tracker: &t, in_town: Some(true) }).len(), 1);
        for in_town in [Some(false), None] {
            assert_eq!(outside.pickables(WorldFacts { tracker: &t, in_town }), Vec::<PickableObject>::new(), "{in_town:?}");
        }
    }

    #[test]
    fn object_lifecycle_reaches_the_host_adapter() {
        let mut w = town_world();
        let mut b = StashBinding::new(Some(geometry()));
        let host = |b: &mut StashBinding| b.take_commands().iter().map(|c| c.host_command().unwrap()).collect::<Vec<_>>();
        let spawn = |key: u64, at: [f32; 2]| (key, Some((267, "p".to_owned(), at)));
        feed(&mut b, &mut w, WorldEvent::ActLoaded { act: 0, area: 1, seed: 7 });
        feed(&mut b, &mut w, room(true, 10, 1));
        assert!(b.take_commands().is_empty());
        // First 0x51: one spawn at ground_hd(100, 200).
        feed(&mut b, &mut w, assign(9, 0));
        let k1 = ObjectKey { guid: 9, generation: 1 }.supplier_key().unwrap();
        assert_eq!(host(&mut b), [spawn(k1, [200., 400.])]);
        // The same 0x51 again (a missed 0x0A): a new instance, the old key is dropped first.
        feed(&mut b, &mut w, assign(9, 0));
        let k2 = ObjectKey { guid: 9, generation: 2 }.supplier_key().unwrap();
        assert_eq!(host(&mut b), [(k1, None), spawn(k2, [200., 400.])]);
        assert_eq!(b.pickables(WorldFacts::of(&w)).iter().map(|p| p.key.generation).collect::<Vec<_>>(), [2], "only the renewed key is offered");
        // The same GUID at another subtile.
        feed(&mut b, &mut w, WorldEvent::Object(object_assign(9, OBJECT_STASH, 0, [104, 201])));
        let k3 = ObjectKey { guid: 9, generation: 3 }.supplier_key().unwrap();
        assert_eq!(host(&mut b), [(k2, None), spawn(k3, [208., 402.])]);
        // Another object class or a monster removal is not a stash event; another class on the stash GUID removes it.
        feed(&mut b, &mut w, WorldEvent::Object(object_assign(7, 59, 0, [1, 1])));
        feed(&mut b, &mut w, WorldEvent::Monster(d2_gs::monsters::MonsterPacket::Removed { unit: d2_gs::monsters::UnitRef { unit_type: 1, id: ServerUnitId(9) } }));
        assert!(b.take_commands().is_empty());
        feed(&mut b, &mut w, WorldEvent::Object(object_assign(9, 59, 0, [104, 201])));
        assert_eq!(host(&mut b), [(k3, None)]);
        // GUID reused after a 0x0A removal: removal first, then a fresh key.
        feed(&mut b, &mut w, assign(9, 0));
        let k4 = ObjectKey { guid: 9, generation: 4 }.supplier_key().unwrap();
        assert_eq!(host(&mut b), [spawn(k4, [200., 400.])]);
        feed(&mut b, &mut w, WorldEvent::Monster(d2_gs::monsters::MonsterPacket::Removed { unit: d2_gs::monsters::UnitRef { unit_type: 2, id: ServerUnitId(9) } }));
        assert_eq!(host(&mut b), [(k4, None)]);
        assert!(b.pickables(WorldFacts::of(&w)).is_empty());
        feed(&mut b, &mut w, assign(9, 0));
        let k5 = ObjectKey { guid: 9, generation: 5 }.supplier_key().unwrap();
        assert_eq!(host(&mut b), [spawn(k5, [200., 400.])]);
        // Act load: the tracker forgets the stash, the host drops it; the next act's 0x51 spawns anew.
        feed(&mut b, &mut w, WorldEvent::ActLoaded { act: 1, area: 40, seed: 3 });
        assert_eq!(host(&mut b), [(k5, None)]);
        feed(&mut b, &mut w, assign(9, 0));
        let k6 = ObjectKey { guid: 9, generation: 6 }.supplier_key().unwrap();
        assert_eq!(host(&mut b), [spawn(k6, [200., 400.])]);
        // No installed definition: no spawn reaches the host, only removals of keys that were issued.
        let mut unloaded = StashBinding::new(None);
        unloaded.on_event(&assign(9, 0), &w);
        assert!(unloaded.take_commands().is_empty());
        // A key the engine never receives has no host command.
        assert_eq!(ObjectCommand::Despawn { key: ObjectKey { guid: 9, generation: 1 << 30 } }.host_command(), None);
        // The session's one inbox (as `PointerProducer::publish` appends): order kept across appends, act-load
        // removals kept, a key the engine never receives left out, drained once.
        use crate::world_feed::{CommandInbox, UnitCommand};
        let inbox = CommandInbox::default();
        let window = inbox.clone();
        let objects = |commands: Vec<ObjectCommand>| commands.iter().filter_map(ObjectCommand::host_command).map(UnitCommand::Object).collect::<Vec<_>>();
        feed(&mut b, &mut w, assign(9, 0));
        inbox.append(objects(b.take_commands()));
        feed(&mut b, &mut w, WorldEvent::ActLoaded { act: 0, area: 1, seed: 7 });
        inbox.append(objects(b.take_commands()));
        inbox.append(objects(vec![ObjectCommand::Despawn { key: ObjectKey { guid: 9, generation: 1 << 30 } }]));
        let k7 = ObjectKey { guid: 9, generation: 7 }.supplier_key().unwrap();
        assert_eq!(window.drain(), [(k6, None), spawn(k7, [200., 400.]), (k7, None)].map(UnitCommand::Object));
        assert!(window.drain().is_empty());
    }

    fn waypoint_catalog() -> BTreeMap<u16, WaypointDefinition> {
        let mut objects = objects_txt(true, "267");
        for record in [119, 157] {
            let nonselectable = format!("Obj{record}\tobj\t{record}\tzz\t0\t0\t0\t0\t0\t0\t0\t0\t1\t1\t0\t0");
            let waypoint = format!("Obj{record}\tWaypoint\t{record}\tzz\t1\t0\t1\t0\t0\t0\t0\t0\t1\t1\t0\t23");
            objects = objects.replace(&nonselectable, &waypoint);
        }
        let index = (0..268).map(|record| {
            let key = match record {
                119 => "waypoint_outside_act_1".to_string(),
                157 => "waypoint_inside_act_1".to_string(),
                _ => format!("obj{record}"),
            };
            format!("\"{key}\": {{ \"asset_path\": \"waypoint_portals\" }},\n")
        }).collect::<String>();
        waypoint_definitions(&objects, &index).unwrap()
    }

    /// The Act 1 waypoint (record 119) beside the stash: drawn through the same host commands, offered while
    /// selectable (in or out of town), and requested only for its live key.
    #[test]
    fn arrival_waypoint_opens_at_the_end_of_its_operating_animation() {
        // objects.txt timing columns: (FrameCnt1 - 1) * 256 / FrameDelta1 ticks of 40 ms; no Mode2, no step.
        let table = |mode2: &str| format!("Name	Class	Token	Selectable0	Selectable1	Selectable2	Selectable3	Selectable4	Selectable5	Selectable6	Selectable7	SizeX	SizeY	NameOffset	OperateFn	Mode2	FrameCnt1	FrameDelta1	CycleAnim1	IsDoor
Waypoint	waypoint	w1	1	0	1	0	0	0	0	0	2	2	-40	23	{mode2}	11	256	0	0
");
        assert_eq!(ObjectRow::parse(&table("1"), 0).unwrap().operate_ms, Some(400));
        assert_eq!(ObjectRow::parse(&table("0"), 0).unwrap().operate_ms, None);
        assert_eq!(ObjectRow::parse(&objects_txt(true, "267"), 267).unwrap().operate_ms, None, "a table without the columns");
        let mut w = town_world();
        let mut b = StashBinding::new(Some(geometry()));
        b.waypoint_definitions = waypoint_catalog();
        b.waypoint_definitions.get_mut(&OBJECT_WAYPOINT_ACT1).unwrap().row.operate_ms = Some(400);
        feed(&mut b, &mut w, WorldEvent::ActLoaded { act: 0, area: 1, seed: 7 });
        feed(&mut b, &mut w, room(true, 10, 1));
        // The arrival waypoint: mode 1 (Selectable1 0), not offered until its operating animation ends.
        feed(&mut b, &mut w, WorldEvent::Object(object_assign(30, OBJECT_WAYPOINT_ACT1, 1, [120, 90])));
        let k = ObjectKey { guid: 30, generation: 1 };
        assert_eq!(b.waypoint_request(k), None);
        let now = std::time::Instant::now();
        assert!(!b.advance(now));
        assert!(b.advance(now + std::time::Duration::from_millis(450)));
        assert_eq!(b.waypoint_request(k), Some(30), "mode 2 is selectable");
        assert!(!b.advance(now + std::time::Duration::from_secs(5)), "one step");
        // A server 0x0E back to mode 1 starts the animation again.
        let mut frame = vec![0u8; 13];
        frame[0] = 0x0E; frame[1] = UNIT_OBJECT; frame[2] = 30; frame[8] = 1;
        assert!(b.on_frame(&frame));
        assert_eq!(b.waypoint_request(k), None);
        assert!(b.advance(std::time::Instant::now() + std::time::Duration::from_millis(450)));
        assert_eq!(b.waypoint_request(k), Some(30));
        // waypoint flames: every mode the binding took, in order, for the object effect input.
        assert_eq!(b.take_mode_feed(), [(k, 1), (k, 2), (k, 1), (k, 2)]);
        assert!(b.take_mode_feed().is_empty());
    }

    #[test]
    fn town_waypoint_is_drawn_offered_and_requested_for_its_live_key() {
        let mut w = town_world();
        let mut b = StashBinding::new(Some(geometry()));
        b.waypoint_definitions = waypoint_catalog();
        assert_eq!(b.waypoint_definitions.keys().copied().collect::<Vec<_>>(), [119, 157]);
        let host = |b: &mut StashBinding| b.take_commands().iter().map(|c| c.host_command().unwrap()).collect::<Vec<_>>();
        let k = |guid, generation| ObjectKey { guid, generation };
        let key = |guid, generation| k(guid, generation).supplier_key().unwrap();
        let path = "data/hd/objects/waypoint_portals/waypoint_outside_act_1.json";
        let waypoint = |generation| (key(30, generation), Some((119, path.to_owned(), [240., 180.])));
        let removed = |unit_type| WorldEvent::Monster(d2_gs::monsters::MonsterPacket::Removed { unit: d2_gs::monsters::UnitRef { unit_type, id: ServerUnitId(30) } });
        let wp = |class, mode| WorldEvent::Object(object_assign(30, class, mode, [120, 90]));
        let offered = |b: &StashBinding, w: &ClientWorld, in_town| b.pickables(WorldFacts { tracker: &w.stash_object, in_town }).iter().map(|p| p.key).collect::<Vec<_>>();
        feed(&mut b, &mut w, WorldEvent::ActLoaded { act: 0, area: 1, seed: 7 });
        feed(&mut b, &mut w, room(true, 10, 1));
        assert!(b.take_commands().is_empty());
        // A 0x51 for record 119 in the Opened mode (2): one spawn at ground_hd(120, 90), the definition of key 119.
        feed(&mut b, &mut w, wp(OBJECT_WAYPOINT_ACT1, 2));
        assert_eq!(host(&mut b), [waypoint(1)]);
        // The stash beside it takes the next key. Both are offered (stash first); the waypoint also out of town.
        feed(&mut b, &mut w, assign(9, 0));
        assert_eq!(host(&mut b), [(key(9, 2), Some((267, "p".to_owned(), [200., 400.])))]);
        assert_eq!(offered(&b, &w, Some(true)), [k(9, 2), k(30, 1)]);
        assert_eq!(offered(&b, &w, Some(false)), [k(30, 1)], "operate function 23 has no town check");
        assert_eq!(b.pickables(WorldFacts::of(&w))[1], PickableObject { key: k(30, 1), subtile: [120., 90.], depth: 210. });
        // The press re-check: the waypoint key gives its GUID; the stash path refuses it; the stash key is not a waypoint.
        assert_eq!(b.waypoint_request(k(30, 1)), Some(30));
        assert_eq!(b.waypoint_label_row(k(30, 1)).unwrap().name, "Waypoint");
        assert!(b.waypoint_label_row(k(9, 2)).is_none());
        assert_eq!(b.open_request(k(30, 1), WorldFacts::of(&w)), None);
        assert_eq!((b.waypoint_request(k(9, 2)), b.open_request(k(9, 2), WorldFacts::of(&w)).is_some()), (None, true));
        // Repeated 0x51: the old key's removal, then a new key; the old key is no longer requested.
        feed(&mut b, &mut w, wp(OBJECT_WAYPOINT_ACT1, 2));
        assert_eq!(host(&mut b), [(key(30, 1), None), waypoint(3)]);
        assert_eq!((b.waypoint_request(k(30, 1)), b.waypoint_request(k(30, 3))), (None, Some(30)));
        assert!(b.waypoint_label_row(k(30, 1)).is_none());
        assert_eq!(b.waypoint_label_row(k(30, 3)).unwrap().record, OBJECT_WAYPOINT_ACT1);
        // Another class on the waypoint GUID removes it.
        feed(&mut b, &mut w, wp(59, 0));
        assert_eq!(host(&mut b), [(key(30, 3), None)]);
        assert_eq!((b.waypoint_request(k(30, 3)), offered(&b, &w, Some(true))), (None, vec![k(9, 2)]));
        // A mode whose Selectable column is 0: drawn (the host gets it) but neither offered nor requested.
        feed(&mut b, &mut w, wp(OBJECT_WAYPOINT_ACT1, 1));
        assert_eq!(host(&mut b), [waypoint(4)]);
        assert!(b.waypoint_label_row(k(30, 4)).is_none());
        assert_eq!((b.waypoint_request(k(30, 4)), offered(&b, &w, Some(true))), (None, vec![k(9, 2)]));
        // bug 1: the server's 0x0E Opened (the arrival animation ended) makes the same key pickable; another
        // unit type or GUID changes nothing; a repeat is no change.
        let mode_frame = |unit_type: u8, guid: u32, mode: u32| {
            let mut f = vec![0x0E, unit_type];
            f.extend(guid.to_le_bytes());
            f.extend([3, 1]);
            f.extend(mode.to_le_bytes());
            f
        };
        assert!(!b.on_frame(&mode_frame(1, 30, 2)), "a monster's 0x0E");
        assert!(!b.on_frame(&mode_frame(UNIT_OBJECT, 31, 2)), "another GUID");
        assert!(b.on_frame(&mode_frame(UNIT_OBJECT, 30, 2)));
        assert!(!b.on_frame(&mode_frame(UNIT_OBJECT, 30, 2)), "no change");
        assert!(b.take_commands().is_empty(), "the same instance: no respawn");
        assert_eq!((b.waypoint_request(k(30, 4)), offered(&b, &w, Some(true))), (Some(30), vec![k(9, 2), k(30, 4)]));
        assert_eq!(b.waypoint_label_row(k(30, 4)).unwrap().record, OBJECT_WAYPOINT_ACT1);
        assert!(b.on_frame(&mode_frame(UNIT_OBJECT, 30, 1)), "back to Operating");
        assert_eq!(b.waypoint_request(k(30, 4)), None);
        // A 0x0A for another unit type does not remove it; unit type 2 does.
        feed(&mut b, &mut w, removed(1));
        assert!(b.take_commands().is_empty());
        feed(&mut b, &mut w, removed(2));
        assert_eq!(host(&mut b), [(key(30, 4), None)]);
        // Act load: every waypoint and the stash removed; nothing is requested any more.
        feed(&mut b, &mut w, wp(OBJECT_WAYPOINT_ACT1, 2));
        assert_eq!(host(&mut b), [waypoint(5)]);
        feed(&mut b, &mut w, WorldEvent::ActLoaded { act: 1, area: 40, seed: 3 });
        assert_eq!(host(&mut b), [(key(30, 5), None), (key(9, 2), None)]);
        assert_eq!(b.waypoint_request(k(30, 5)), None);
        // Without the installed waypoint record nothing is tracked, sent or requested.
        let mut stash_only = StashBinding::new(Some(geometry()));
        stash_only.on_event(&wp(OBJECT_WAYPOINT_ACT1, 2), &w);
        assert!(stash_only.take_commands().is_empty() && stash_only.waypoint_request(k(30, 6)).is_none());

        // The indoor class has its own definition and uses the same request guard.
        feed(&mut b, &mut w, wp(157, 0));
        let path = "data/hd/objects/waypoint_portals/waypoint_inside_act_1.json";
        assert_eq!(host(&mut b), [(key(30, 6), Some((157, path.into(), [240., 180.])))]);
        assert_eq!(b.waypoint_request(k(30, 6)), Some(30));
    }

    #[test]
    fn render_picks_keep_new_level_objects_for_the_right_host_and_drop_removed_keys() {
        use crate::npc_pick::TownNpcList;
        use crate::world_feed::{CommandInbox, DrawnBounds, UnitCommand, WorldIdentity};
        use crate::world_pointer::{operate_target, world_picks, DrawnWorld, PointerProducer, PointerSnapshot};
        use d2_gs::monsters::{MonsterPacket, UnitRef};

        let inbox = CommandInbox::default();
        let mut geometry = geometry();
        let bank_path = "data/hd/objects/chests/bank.json";
        Arc::make_mut(&mut geometry).definition.path = bank_path.to_owned();
        let mut binding = StashBinding::new(Some(geometry));
        binding.waypoint_definitions = waypoint_catalog();
        let mut producer = PointerProducer::new(HashMap::new(), binding, Some(inbox.clone()));
        let mut world = town_world();
        let npcs = Arc::new(TownNpcList::default());
        let step = |producer: &mut PointerProducer, world: &mut ClientWorld, event| {
            world.apply(&event);
            producer.on_event(&event, world);
        };
        let old = WorldIdentity { act: 1, area: 40, seed: 9 };
        let camp = WorldIdentity { act: 0, area: 1, seed: 3101 };
        step(&mut producer, &mut world, WorldEvent::ActLoaded { act: old.act, area: old.area, seed: old.seed });
        let old_snapshot = producer.publish(&world, &npcs, 0);
        assert_eq!(inbox.drain_for_world(old).unwrap(), [UnitCommand::Reset(Some(old))]);

        step(&mut producer, &mut world, WorldEvent::ActLoaded { act: camp.act, area: camp.area, seed: camp.seed });
        step(&mut producer, &mut world, room(true, 1104, 1));
        // Seed 3101, installed towns1 Bank and outside waypoint, in act subtiles.
        world.position = Some(Position { x: 5646, y: 5524 });
        let bank_subtile = [5646, 5524];
        let waypoint_subtile = [5639, 5494];
        step(&mut producer, &mut world, WorldEvent::Object(object_assign(9, 267, 0, bank_subtile)));
        step(&mut producer, &mut world, WorldEvent::Object(object_assign(30, 119, 0, waypoint_subtile)));
        let first_camp = producer.publish(&world, &npcs, 1);
        // The producer has queued the Camp batch while the window may still be drawing the Act II snapshot.
        assert!(inbox.drain_for_world(old).is_none());
        let bank = first_camp.objects.iter().find(|o| o.key.guid == 9).unwrap().key;
        let waypoint = first_camp.objects.iter().find(|o| o.key.guid == 30).unwrap().key;
        let bank_key = bank.supplier_key().unwrap();
        let waypoint_key = waypoint.supplier_key().unwrap();
        let waypoint_path = "data/hd/objects/waypoint_portals/waypoint_outside_act_1.json";
        assert_eq!(inbox.drain_for_world(camp).unwrap(), [
            UnitCommand::Reset(Some(camp)),
            UnitCommand::Object((bank_key, Some((267, bank_path.to_owned(), [11292., 11048.])))),
            UnitCommand::Object((waypoint_key, Some((119, waypoint_path.to_owned(), [11278., 10988.])))),
        ]);

        // Authored screen boxes stand in for the two staged original models. Only an offered exact key can use one.
        let bank_box = (bank_key, [900., 420., 120., 120.]);
        let waypoint_box = (waypoint_key, [680., 420., 120., 120.]);
        let press = |snapshot: &PointerSnapshot, bounds: &[(u64, [f32; 4])], cursor| {
            let view = snapshot.view([1920., 1080.], ViewPan::Closed)?;
            let units = DrawnBounds::new();
            let objects = drawn_from_supplier(bounds);
            let picks = world_picks(snapshot, &view, DrawnWorld { units: &units, objects: &objects })?;
            operate_target(&picks, cursor)
        };
        let bank_cursor = [960., 500.];
        let waypoint_cursor = [720., 500.];
        assert_eq!(press(&old_snapshot, &[bank_box], bank_cursor), None);
        assert_eq!(press(&first_camp, &[], bank_cursor), None);
        assert_eq!(press(&first_camp, &[bank_box, waypoint_box], bank_cursor), Some(bank));
        assert_eq!(press(&first_camp, &[bank_box, waypoint_box], waypoint_cursor), Some(waypoint));
        assert!(producer.stash().open_request(bank, WorldFacts::of(&world)).is_some());

        let unit = UnitRef { unit_type: UNIT_OBJECT, id: ServerUnitId(9) };
        step(&mut producer, &mut world, WorldEvent::Monster(MonsterPacket::Removed { unit }));
        let removed = producer.publish(&world, &npcs, 2);
        assert_eq!(inbox.drain_for_world(camp).unwrap(), [UnitCommand::Object((bank_key, None))]);
        assert_eq!(press(&removed, &[bank_box, waypoint_box], bank_cursor), None);
        assert_eq!(press(&removed, &[waypoint_box], waypoint_cursor), Some(waypoint));
        assert!(producer.stash().open_request(bank, WorldFacts::of(&world)).is_none());

        step(&mut producer, &mut world, WorldEvent::ActLoaded { act: old.act, area: old.area, seed: old.seed });
        let left_camp = producer.publish(&world, &npcs, 3);
        assert!(inbox.drain_for_world(camp).is_none());
        assert_eq!(inbox.drain_for_world(old).unwrap(), [UnitCommand::Reset(Some(old)), UnitCommand::Object((waypoint_key, None))]);
        assert_eq!(press(&left_camp, &[waypoint_box], waypoint_cursor), None);
        assert!(producer.stash().waypoint_request(waypoint).is_none());
    }

    #[test]
    fn drawn_waypoint_reply_opens_original_window_only_for_the_live_generation() {
        use crate::waypoint_view::WaypointViews;
        use d2_gs::d2gs::decode_world;
        use d2_gs::monsters::{MonsterPacket, UnitRef};
        use d2_gs::waypoints::{HISTORY_MARKER, WaypointCommand, WaypointGuard};

        let mut world = town_world();
        let mut binding = StashBinding::new(None);
        binding.waypoint_definitions = waypoint_catalog();
        let mut press = WaypointPress::default();
        let mut guard = WaypointGuard::new();
        let mut views = WaypointViews::default();
        let guid = 0x0102_0304;
        let waypoint = || WorldEvent::Object(object_assign(guid, 119, 2, [5639, 5494]));
        let camp = || WorldEvent::ActLoaded { act: 0, area: 1, seed: 3101 };
        feed(&mut binding, &mut world, camp());
        feed(&mut binding, &mut world, room(true, 1104, 1));
        feed(&mut binding, &mut world, waypoint());
        let view = GameplayView::new(Some(Position { x: 5639, y: 5494 }), [1920., 1080.], ViewPan::Closed).unwrap();
        let pick = |binding: &StashBinding, world: &ClientWorld, drawn: &ObjectDrawnBounds| {
            let offered = binding.pickables(WorldFacts::of(world));
            pick_world([], object_candidates(&offered, drawn, &view), [960., 500.])
        };
        let drawn = |key: ObjectKey| drawn_from_supplier(&[(key.supplier_key().unwrap(), [900., 420., 120., 120.])]);
        let key = binding.pickables(WorldFacts::of(&world))[0].key;
        assert_eq!(pick(&binding, &world, &ObjectDrawnBounds::new()), None);
        assert_eq!(pick(&binding, &world, &drawn(key)), Some(WorldPick::Object(key)));
        let command = guard.interact(&world.waypoints, binding.waypoint_request(key).unwrap()).unwrap();
        assert_eq!(command.encode(), [0x13, 2, 0, 0, 0, 4, 3, 2, 1]);
        press.sent(key, 0);
        assert!(press.can_send(key, 1), "a neutral waypoint may need a second press");
        assert!(views.publish(&world.waypoints, world.current_level()).is_none());

        let response = |id, marker, bits| {
            let bytes = WaypointMenu { object: id, history: [marker, bits, 0, 0, 0, 0, 0, 0] }.encode();
            let Some((WorldEvent::WaypointMenu(menu), len)) = decode_world(&bytes).unwrap() else { panic!("expected 0x63") };
            assert_eq!(len, bytes.len());
            menu
        };
        let wrong = response(guid + 1, HISTORY_MARKER, 0b111);
        assert_eq!(press.on_menu(&wrong, &binding, &mut world.waypoints), Ok(false));
        assert_eq!(world.waypoints.availability().unwrap().is_activated(2), Some(true));
        assert_eq!(world.waypoints.opens(), 0);
        // Leave while the press is pending, then return to the same seed and area with the same GUID on a new key.
        feed(&mut binding, &mut world, WorldEvent::ActLoaded { act: 1, area: 40, seed: 3101 });
        feed(&mut binding, &mut world, camp());
        feed(&mut binding, &mut world, room(true, 1104, 1));
        feed(&mut binding, &mut world, waypoint());
        let replacement = binding.pickables(WorldFacts::of(&world))[0].key;
        assert_ne!(key, replacement);
        assert_eq!(pick(&binding, &world, &drawn(key)), None);
        assert!(!press.can_send(replacement, 1));
        assert!(press.can_send(replacement, d2_gs::ui_commands::CONFIRM_TIMEOUT_MS));
        let late = response(guid, HISTORY_MARKER, 0b11);
        assert_eq!(press.on_menu(&late, &binding, &mut world.waypoints), Ok(false));
        assert!(views.publish(&world.waypoints, world.current_level()).is_none());
        assert!(press.can_send(replacement, 2));
        assert_eq!(pick(&binding, &world, &drawn(replacement)), Some(WorldPick::Object(replacement)));
        assert_eq!(guard.interact(&world.waypoints, binding.waypoint_request(replacement).unwrap()), Ok(WaypointCommand::Interact { object: guid }));
        press.sent(replacement, 2);
        let malformed = response(guid, 0, 0);
        assert_eq!(press.on_menu(&malformed, &binding, &mut world.waypoints), Err(MenuRefused::Marker(0)));
        assert_eq!(press.on_menu(&late, &binding, &mut world.waypoints), Ok(true));
        let menu_view = views.publish(&world.waypoints, world.current_level()).unwrap();
        assert_eq!((menu_view.object, menu_view.opened, menu_view.current_level, menu_view.history[1]), (guid, 1, Some(1), 0b11));
        assert_eq!(press.on_menu(&late, &binding, &mut world.waypoints), Ok(false));
        assert_eq!(world.waypoints.opens(), 1);
        draw_installed_waypoint_window(&menu_view);

        assert_eq!(guard.close(&mut world.waypoints, menu_view.object).unwrap().encode(), [0x49, 4, 3, 2, 1, 0, 0, 0, 0]);
        // The old key can still own a pending press when the explicit unload arrives, before any new act.
        assert!(guard.interact(&world.waypoints, binding.waypoint_request(replacement).unwrap()).is_ok());
        press.sent(replacement, 3);
        let Some((unload, 1)) = decode_world(&[0x05]).unwrap() else { panic!("expected decoded unload") };
        feed(&mut binding, &mut world, unload);
        assert_eq!(world.current_level(), None);
        assert!(binding.waypoint_request(replacement).is_none());
        assert_eq!(pick(&binding, &world, &drawn(replacement)), None);
        assert_eq!(world.waypoints.availability().unwrap().is_activated(2), Some(false));
        let delayed = response(guid, HISTORY_MARKER, 0b111);
        assert_eq!(press.on_menu(&delayed, &binding, &mut world.waypoints), Ok(false));
        assert_eq!(world.waypoints.availability().unwrap().is_activated(2), Some(true));
        assert_eq!(world.waypoints.opens(), menu_view.opened);
        assert!(views.publish(&world.waypoints, world.current_level()).is_none());

        // Keep the existing unit-removal coverage on the next live generation.
        feed(&mut binding, &mut world, camp());
        feed(&mut binding, &mut world, room(true, 1104, 1));
        feed(&mut binding, &mut world, waypoint());
        let replacement = binding.pickables(WorldFacts::of(&world))[0].key;
        assert!(views.publish(&world.waypoints, world.current_level()).is_none());
        press.sent(replacement, 3);
        let unit = UnitRef { unit_type: UNIT_OBJECT, id: ServerUnitId(guid) };
        feed(&mut binding, &mut world, WorldEvent::Monster(MonsterPacket::Removed { unit }));
        assert_eq!(press.on_menu(&late, &binding, &mut world.waypoints), Ok(false));
        assert!(views.publish(&world.waypoints, world.current_level()).is_none());
    }

    #[test]
    fn queued_waypoint_actions_follow_open_level_and_confirmed_history() {
        use crate::waypoint_view::WaypointViews;
        use d2_gs::d2gs::decode_world;
        use d2_gs::waypoints::{HISTORY_MARKER, TravelOutcome, WaypointCommand, WaypointGuard, WaypointLevels, WaypointRefusal};

        let mut world = town_world();
        let mut binding = StashBinding::new(None);
        binding.waypoint_definitions = waypoint_catalog();
        let mut press = WaypointPress::default();
        let mut guard = WaypointGuard::new();
        let mut views = WaypointViews::default();
        let guid = 77;
        let table = WaypointLevels::from_rows([(1, 0), (3, 1), (4, 2)]);
        let feed_room = |binding: &mut StashBinding, world: &mut ClientWorld, bytes: [u8; 6]| {
            let (event, consumed) = decode_world(&bytes).unwrap().unwrap();
            assert_eq!(consumed, bytes.len());
            feed(binding, world, event);
            let here = world.current_level();
            world.waypoints.observe_level(here);
            here
        };
        feed(&mut binding, &mut world, WorldEvent::ActLoaded { act: 0, area: 1, seed: 3101 });
        assert_eq!(feed_room(&mut binding, &mut world, [0x07, 10, 0, 7, 0, 1]), Some(1));
        feed(&mut binding, &mut world, WorldEvent::Object(object_assign(guid, 119, 2, [5639, 5494])));
        let key = binding.pickables(WorldFacts::of(&world))[0].key;
        let history = |bits| {
            let bytes = WaypointMenu { object: guid, history: [HISTORY_MARKER, bits, 0, 0, 0, 0, 0, 0] }.encode();
            let (WorldEvent::WaypointMenu(menu), consumed) = decode_world(&bytes).unwrap().unwrap() else { panic!("expected 0x63") };
            assert_eq!(consumed, bytes.len());
            menu
        };
        let open = |world: &mut ClientWorld, press: &mut WaypointPress, guard: &WaypointGuard, now| {
            assert!(press.can_send(key, now));
            let target = binding.waypoint_request(key).unwrap();
            assert_eq!(guard.interact(&world.waypoints, target).unwrap().encode(), [0x13, 2, 0, 0, 0, 77, 0, 0, 0]);
            press.sent(key, now);
            assert_eq!(press.on_menu(&history(0b111), &binding, &mut world.waypoints), Ok(true));
        };
        let publish = |views: &mut WaypointViews, world: &ClientWorld| {
            views.publish(&world.waypoints, world.current_level()).unwrap()
        };

        open(&mut world, &mut press, &guard, 0);
        let first = publish(&mut views, &world);
        let old_travel = first.travel_action(3);
        let old_close = first.close_action();
        assert!(old_travel.matches_waypoint(&world.waypoints));
        assert!(old_close.matches_waypoint(&world.waypoints));
        assert_eq!(guard.close(&mut world.waypoints, first.object).unwrap().encode(), [0x49, 77, 0, 0, 0, 0, 0, 0, 0]);
        assert!(views.publish(&world.waypoints, world.current_level()).is_none());
        open(&mut world, &mut press, &guard, 1);
        let second = publish(&mut views, &world);
        assert_eq!((second.object, second.revision), (first.object, first.revision));
        assert_ne!(second.opened, first.opened);
        assert!(!old_travel.matches_waypoint(&world.waypoints));
        assert!(!old_close.matches_waypoint(&world.waypoints));

        // A history-only reply changes the choices without opening a new menu.
        assert_eq!(press.on_menu(&history(0b101), &binding, &mut world.waypoints), Ok(false));
        let locked = publish(&mut views, &world);
        assert_eq!((locked.opened, locked.history[1]), (second.opened, 0b101));
        assert!(!second.travel_action(3).matches_waypoint(&world.waypoints));
        assert!(second.close_action().matches_waypoint(&world.waypoints));
        assert_eq!(
            guard.travel(&mut world.waypoints, &table, guid, 3, Some(1), 2),
            Err(WaypointRefusal::NotActivated { level: 3, waypoint: 1 })
        );
        assert_eq!(press.on_menu(&history(0b111), &binding, &mut world.waypoints), Ok(false));
        let unlocked = publish(&mut views, &world);
        assert_eq!((unlocked.opened, unlocked.history[1]), (second.opened, 0b111));
        assert!(!second.travel_action(3).matches_waypoint(&world.waypoints));
        assert!(unlocked.travel_action(3).matches_waypoint(&world.waypoints));

        let choice = unlocked.travel_action(3);
        assert_eq!(feed_room(&mut binding, &mut world, [0x07, 11, 0, 7, 0, 4]), None);
        assert!(!choice.matches_waypoint(&world.waypoints));
        assert_eq!(feed_room(&mut binding, &mut world, [0x08, 10, 0, 7, 0, 1]), Some(4));
        assert!(!choice.matches_waypoint(&world.waypoints));
        assert_eq!(feed_room(&mut binding, &mut world, [0x07, 10, 0, 7, 0, 1]), None);
        assert_eq!(feed_room(&mut binding, &mut world, [0x08, 11, 0, 7, 0, 4]), Some(1));
        assert!(!choice.matches_waypoint(&world.waypoints));

        let fresh = publish(&mut views, &world);
        assert!(fresh.travel_action(3).matches_waypoint(&world.waypoints));
        let here = world.current_level();
        assert_eq!(
            guard.travel(&mut world.waypoints, &table, guid, 3, here, 3).unwrap().encode(),
            [0x49, 77, 0, 0, 0, 3, 0, 0, 0]
        );
        assert!(views.publish(&world.waypoints, here).is_none());
        assert!(!fresh.travel_action(3).matches_waypoint(&world.waypoints));
        assert_eq!(guard.interact(&world.waypoints, guid), Err(WaypointRefusal::Busy(3)));
        let mixed = feed_room(&mut binding, &mut world, [0x07, 12, 0, 7, 0, 3]);
        assert_eq!(guard.on_level(mixed), None);
        let arrived = feed_room(&mut binding, &mut world, [0x08, 10, 0, 7, 0, 1]);
        assert_eq!(guard.on_level(arrived).map(|done| (done.level, done.outcome)), Some((3, TravelOutcome::Arrived)));
        assert_eq!(guard.pending(), None);
        assert_eq!(guard.interact(&world.waypoints, guid), Ok(WaypointCommand::Interact { object: guid }));
    }

    fn draw_installed_waypoint_window(view: &crate::presentation::WaypointView) {
        use d2r_ui::{assets::{Assets, Files, GameReader}, draw::Tex, text::Fonts, ui::{Input, Ui, UiState}};
        use d2r_ui::waypoints_panel::{self as wp, Destinations, Variant, WaypointMenuMessage, WaypointNames, WaypointState, WaypointsAction, WaypointsLayout, WaypointsPanel, WaypointsView};

        let reader = GameReader::new().expect("the installed game files");
        let destinations = Destinations::load(|path| reader.read(path)).unwrap();
        let names = WaypointNames::load(|path| reader.read(path), wp::DEFAULT_LANGUAGE).unwrap();
        let assets = Assets::load(Box::new(reader)).unwrap();
        let message = WaypointMenuMessage { unit_id: view.object, history: view.history };
        let states = wp::states_from_menu(&destinations, &message, view.current_level);
        assert_eq!((states[0], states[1], states[2]), (WaypointState::Current, WaypointState::Unlocked, WaypointState::Locked));
        let input = Input::default();
        let mut state = UiState::default();
        let mut fonts = Fonts::new(&assets).unwrap();
        for variant in [Variant::Original, Variant::Expansion] {
            let layout = WaypointsLayout::load(&assets, variant).unwrap();
            let panel_view = WaypointsView { states: &states, terror: &[] };
            let mut panel = WaypointsPanel::default();
            panel.open_at(&destinations, &panel_view);
            let mut ui = Ui::new(&assets, &mut fonts, &input, &mut state, 1920, 1080);
            let look = layout.look(WaypointState::Unlocked, false);
            let sheet = assets.sheet(look.file).unwrap();
            let [x, y] = WaypointsPanel::origin(&ui, &layout);
            let [dx, dy] = layout.button_pos(1);
            let row = [x + ui.px(dx), y + ui.px(dy)];
            assert_eq!(panel.draw(&mut ui, &layout, &destinations, &names, &panel_view), None);
            let (list, _, _) = ui.finish();
            assert!(list.quads.iter().any(|quad| matches!(&quad.tex, Tex::Sheet(sprite) if Arc::ptr_eq(sprite, &sheet)) && quad.dst[..2] == row));
            assert_eq!(panel.dismiss(), Some(WaypointsAction::Close));
        }
    }

    /// Installed data (`D2R_GAMEFILES`; skipped without it): record 119 resolves to the Act 1 waypoint definition and
    /// its installed torso.
    #[test]
    #[ignore]
    fn installed_town_waypoint_record_resolves() {
        let gf = d2r_assets::gamefiles::require();
        let g = StashGeometry::load_record(gf, OBJECT_WAYPOINT_ACT1).unwrap();
        assert_eq!((g.row.record, g.definition.path.as_str()), (119, "data/hd/objects/waypoint_portals/waypoint_outside_act_1.json"));
        assert!(g.row.selectable_in(0) && !g.row.selectable_in(1) && g.row.selectable_in(2));
        assert!(g.models.iter().any(|(path, summary)| path.ends_with("waypoint_outside_act_1/model/torso_lod0.model") && summary.is_ok()));
    }

    #[test]
    fn rendered_bank_press_opens_only_on_a_local_live_confirmation() {
        use crate::stash_view::StashViews;
        use crate::world_pointer::{HeldInteraction, PointerRefusal, object_target};
        use d2r_ui::inventory::Variant;
        use d2_gs::monsters::{MonsterPacket, UnitRef};
        use d2_gs::stash_commands::{CONFIRM_TIMEOUT_MS, StashFacts, StashOutcome, StashRefusal};
        use d2_gs::ui_commands::ServerUiPacket;

        let mut world = town_world();
        let mut binding = StashBinding::new(Some(geometry()));
        let mut guard = StashGuard::new();
        let mut confirmation = StashOpenConfirmation::default();
        let mut session = StashSession::default();
        let mut views = StashViews::default();
        let guid = 0x0102_0304;
        let bank = || WorldEvent::Object(object_assign(guid, OBJECT_STASH, 0, [5646, 5524]));
        let facts = |world: &ClientWorld, session: &StashSession| StashFacts {
            in_town: world.in_town(),
            open: session.is_open(),
            ..StashFacts::default()
        };
        let action = |bytes: [u8; 2]| match ServerUiPacket::parse(&bytes) {
            Some((ServerUiPacket::TradeUi(action), 2)) => action,
            other => panic!("expected a 0x77 action, got {other:?}"),
        };
        let opened = action([0x77, 16]);
        feed(&mut binding, &mut world, WorldEvent::ActLoaded { act: 0, area: 1, seed: 3101 });
        feed(&mut binding, &mut world, room(true, 1104, 1));
        feed(&mut binding, &mut world, bank());
        let live_facts = WorldFacts::of(&world);
        let live = binding.pickables(live_facts);
        let key = live[0].key;
        // An authored screen box represents the Bank staged at the original seed-3101 placement this frame.
        let size = [1920., 1080.];
        let view = GameplayView::new(Some(Position { x: 5646, y: 5524 }), size, ViewPan::Closed).unwrap();
        let drawn = drawn_from_supplier(&[(key.supplier_key().unwrap(), [900., 420., 120., 120.])]);
        assert_eq!(pick_world([], object_candidates(&live, &drawn, &view), [960., 500.]), Some(WorldPick::Object(key)));
        assert_eq!(pick_world([], object_candidates(&live, &ObjectDrawnBounds::new(), &view), [960., 500.]), None);
        assert_eq!(object_target(key, &binding, live_facts, HeldInteraction { trading: true, ..Default::default() }), Err(PointerRefusal::Busy));
        let target = object_target(key, &binding, live_facts, HeldInteraction::default()).unwrap();

        // An unsolicited packet or a successful request by itself leaves the panel closed.
        assert_eq!(confirmation.on_trade_ui(opened, &binding, live_facts, &mut guard, &mut session), None);
        assert!(!session.is_open());
        let command = guard.open(target, &facts(&world, &session), 0).unwrap();
        let mut wire = Vec::new();
        command.write(&mut wire).unwrap();
        assert_eq!(wire, [0x13, 2, 0, 0, 0, 4, 3, 2, 1]);
        confirmation.sent(key);
        assert!(views.publish(&session, &mut world.items, &world.hud.attributes, Variant::Expansion).is_none());
        assert_eq!(guard.open(target, &facts(&world, &session), 1), Err(StashRefusal::AwaitingConfirmation));
        assert_eq!(confirmation.on_trade_ui(action([0x77, 21]), &binding, WorldFacts::of(&world), &mut guard, &mut session), None);
        assert!(!session.is_open());
        let done = confirmation.on_trade_ui(opened, &binding, WorldFacts::of(&world), &mut guard, &mut session).unwrap();
        assert_eq!((done.command, done.outcome), (command, StashOutcome::Confirmed));
        let first = views.publish(&session, &mut world.items, &world.hud.attributes, Variant::Expansion).unwrap();
        assert_eq!(first.opened, 1);
        assert_eq!(confirmation.on_trade_ui(opened, &binding, WorldFacts::of(&world), &mut guard, &mut session), None);
        assert_eq!(views.publish(&session, &mut world.items, &world.hud.attributes, Variant::Expansion).unwrap().opened, 1);
        assert_eq!(guard.close(&facts(&world, &session)).unwrap().encode(), [0x4f, 18, 0, 0, 0, 0, 0]);
        session.close();

        // A removed Bank and a new assignment of the same GUID have different local instance keys.
        guard.open(target, &facts(&world, &session), 2).unwrap();
        confirmation.sent(key);
        let unit = UnitRef { unit_type: UNIT_OBJECT, id: ServerUnitId(guid) };
        feed(&mut binding, &mut world, WorldEvent::Monster(MonsterPacket::Removed { unit }));
        confirmation.revalidate(&binding, WorldFacts::of(&world));
        feed(&mut binding, &mut world, bank());
        assert_eq!(object_target(key, &binding, WorldFacts::of(&world), HeldInteraction::default()), Err(PointerRefusal::NotEligible));
        assert_eq!(confirmation.on_trade_ui(opened, &binding, WorldFacts::of(&world), &mut guard, &mut session), None);
        assert!(!session.is_open());
        let new_key = binding.pickables(WorldFacts::of(&world))[0].key;
        let target = object_target(new_key, &binding, WorldFacts::of(&world), HeldInteraction::default()).unwrap();
        guard.open(target, &facts(&world, &session), 3).unwrap();
        confirmation.sent(new_key);
        assert_eq!(guard.tick(3 + CONFIRM_TIMEOUT_MS).unwrap().outcome, StashOutcome::TimedOut);
        // The server can walk the player to the Bank. A late reply can still open it while the exact press is live.
        assert_eq!(confirmation.on_trade_ui(opened, &binding, WorldFacts::of(&world), &mut guard, &mut session), None);
        assert_eq!(views.publish(&session, &mut world.items, &world.hud.attributes, Variant::Expansion).unwrap().opened, 2);
        confirmation.on_trade_ui(action([0x77, 17]), &binding, WorldFacts::of(&world), &mut guard, &mut session);
        assert!(!session.is_open());

        guard.open(target, &facts(&world, &session), 3 + CONFIRM_TIMEOUT_MS).unwrap();
        confirmation.sent(new_key);
        feed(&mut binding, &mut world, WorldEvent::ActLoaded { act: 1, area: 40, seed: 3101 });
        confirmation.revalidate(&binding, WorldFacts::of(&world));
        assert_eq!(confirmation.on_trade_ui(opened, &binding, WorldFacts::of(&world), &mut guard, &mut session), None);
        assert!(guard.pending().is_none());
        assert!(views.publish(&session, &mut world.items, &world.hud.attributes, Variant::Expansion).is_none());
    }

    #[test]
    fn a_classic_select_box_widens_only_a_drawn_waypoint() {
        use crate::classic_select::ClassicBox;
        let view = GameplayView::new(Some(Position { x: 100, y: 200 }), [1920., 1080.], ViewPan::Closed).unwrap();
        let key = ObjectKey { guid: 9, generation: 1 };
        let objects = [PickableObject { key, subtile: [100., 200.], depth: 300. }];
        // The installed class-429 Opened box (classic_select tests).
        let classic = [ClassicSelect { key, subtile: [100., 200.], select: ClassicBox { left: -70, top: -74, right: 59, bottom: 41 } }];
        let mut drawn = ObjectDrawnBounds::new();
        assert_eq!(object_candidates_with(&objects, &drawn, &view, &classic).count(), 0, "not drawn: still unpickable");
        let o = view.origin().unwrap();
        drawn.insert(key, DrawnObject::Screen(Rect::new(o[0] - 10., o[1] - 10., 20., 20.)));
        let rect = object_candidates_with(&objects, &drawn, &view, &classic).next().unwrap().rect;
        let s = view.scale();
        assert!((rect.x - (o[0] - 70. * s)).abs() < 1e-3 && (rect.y - (o[1] - 74. * s)).abs() < 1e-3);
        assert!((rect.w - 130. * s).abs() < 1e-3 && (rect.h - 116. * s).abs() < 1e-3);
        // A floor press 3 subtiles in front of the waypoint (48 classic rows down) lies outside the classic box.
        let far = view.project([103., 203.], 0.).unwrap();
        assert!(!rect.contains(far));
        // A drawn box wider than the classic box is kept (host policy).
        drawn.insert(key, DrawnObject::Screen(Rect::new(o[0] - 400., o[1], 800., 10.)));
        let rect = object_candidates_with(&objects, &drawn, &view, &classic).next().unwrap().rect;
        assert!((rect.w - 800.).abs() < 1e-3);
    }

    #[test]
    fn drawn_bounds_projection_and_one_shared_pick() {
        let view = GameplayView::new(Some(Position { x: 100, y: 200 }), [1920., 1080.], ViewPan::Closed).unwrap();
        let key = ObjectKey { guid: 9, generation: 1 };
        let objects = [PickableObject { key, subtile: [100., 200.], depth: 300. }];
        let mut drawn = ObjectDrawnBounds::new();
        assert_eq!(object_candidates(&objects, &drawn, &view).count(), 0, "nothing drawn: unpickable");
        // Engine supplier keys: round trip; a stale generation of the same GUID does not match the live key.
        assert_eq!(key.supplier_key(), Some((1 << 32) | 9));
        assert_eq!(ObjectKey::from_supplier_key((1 << 32) | 9), Some(key));
        assert_eq!(ObjectKey { guid: 9, generation: 1 << 30 }.supplier_key(), None);
        let engine = drawn_from_supplier(&[(9, [0., 0., 10., 10.]), ((1 << 32) | 9, [10., 20., 30., 40.])]);
        assert_eq!(engine.get(&key), Some(&DrawnObject::Screen(Rect::new(10., 20., 30., 40.))));
        assert_eq!(engine.len(), 2, "generation 0 is another instance of GUID 9");
        assert_eq!(object_candidates(&objects, &engine, &view).next().map(|c| c.key), Some(key));
        // A drawn box around the focus, 0..3 HD above the focus ground, projects around the screen focus.
        drawn.insert(key, DrawnObject::WorldBox { lo: [199., 5., 399.], hi: [201., 8., 401.], focus_ground_y: 5. });
        let rect = object_candidates(&objects, &drawn, &view).next().unwrap().rect;
        assert!(rect.contains(view.origin().unwrap()));
        assert!(rect.w > 0. && rect.h > 0.);
        let unresolved = GameplayView::new(Some(Position { x: 100, y: 200 }), [1920., 1080.], ViewPan::Unresolved).unwrap();
        assert_eq!(object_candidates(&objects, &drawn, &unresolved).count(), 0, "unresolved pan: unpickable");
        drawn.insert(key, DrawnObject::WorldBox { lo: [f32::NAN; 3], hi: [1.; 3], focus_ground_y: 0. });
        assert_eq!(object_candidates(&objects, &drawn, &view).count(), 0, "unknown geometry: unpickable");
        drawn.insert(ObjectKey { guid: 9, generation: 0 }, DrawnObject::Screen(Rect::new(0., 0., 100., 100.)));
        assert_eq!(object_candidates(&objects, &drawn, &view).count(), 0, "bounds of a stale key never match");
        drawn.insert(key, DrawnObject::Screen(Rect::new(0., 0., 100., 100.)));
        let objs = || object_candidates(&objects, &drawn, &view).collect::<Vec<_>>();
        let monster = |depth: f32| PickCandidate { key: ActorKey { id: ServerUnitId(5), spawn: 1 }, rect: Rect::new(50., 50., 100., 100.), depth, selectable: true };
        assert_eq!(pick_world([monster(299.)], objs(), [60., 60.]), Some(WorldPick::Object(key)), "the stash is in front");
        assert_eq!(pick_world([monster(301.)], objs(), [60., 60.]), Some(WorldPick::Monster(ActorKey { id: ServerUnitId(5), spawn: 1 })));
        assert_eq!(pick_world([monster(301.)], objs(), [10., 10.]), Some(WorldPick::Object(key)));
        assert_eq!(pick_world(Vec::<PickCandidate<ActorKey>>::new(), objs(), [100., 50.]), None, "right edge outside");
        assert_eq!(pick_world(Vec::<PickCandidate<ActorKey>>::new(), objs(), [-1., 50.]), None);
    }

    #[test]
    fn waypoint_classic_select_is_pickable_before_hd_bounds_arrive() {
        use crate::classic_select::ClassicBox;
        let view = GameplayView::new(Some(Position { x: 100, y: 200 }), [1920., 1080.], ViewPan::Closed).unwrap();
        let key = ObjectKey { guid: 9, generation: 1 };
        let objects = [PickableObject { key, subtile: [100., 200.], depth: 300. }];
        let classic = [ClassicSelect { key, subtile: [100., 200.], select: ClassicBox { left: -70, top: -74, right: 59, bottom: 41 } }];
        let drawn = ObjectDrawnBounds::new();
        assert_eq!(object_candidates_with_fallback(&objects, &drawn, &view, &classic, false).count(), 0);
        let cand = object_candidates_with_fallback(&objects, &drawn, &view, &classic, true).next().unwrap();
        assert_eq!(cand.key, key);
        assert!(cand.rect.contains(view.origin().unwrap()), "waypoint classic box must cover waypoint origin on Frame 1");
    }

    #[test]
    fn retail_waypoint_flame_rules_burst_sound_and_session_persistence() {
        let mut w = town_world();
        let mut b = StashBinding::new(Some(geometry()));
        b.waypoint_definitions = waypoint_catalog();
        for def in b.waypoint_definitions.values_mut() {
            def.row.operate_ms = Some(400);
        }
        let mode_frame = |guid: u8, mode: u8| {
            let mut f = vec![0u8; 13];
            f[0] = 0x0E; f[1] = UNIT_OBJECT; f[2] = guid; f[8] = mode;
            f
        };

        // New session (seed 42): town WP (119) starts lit (mode 2); out-of-town WP (157) starts unlit (mode 0) & silent.
        feed(&mut b, &mut w, WorldEvent::ActLoaded { act: 0, area: 1, seed: 42 });
        feed(&mut b, &mut w, room(true, 10, 1));
        feed(&mut b, &mut w, WorldEvent::Object(object_assign(10, 119, 0, [100, 200])));
        let town_cmds = b.take_commands();
        assert!(matches!(town_cmds.as_slice(), [ObjectCommand::Spawn { mode: 2, .. }]), "town WP starts lit: {town_cmds:?}");
        assert!(b.take_sounds().is_empty());

        // Out-of-town WP (157, in Cold Plains level 3) starts unlit even if server sends mode 2 on 0x51!
        feed(&mut b, &mut w, room(false, 10, 1));
        feed(&mut b, &mut w, room(true, 11, 3));
        feed(&mut b, &mut w, WorldEvent::Object(object_assign(20, 157, 2, [300, 400])));
        let wild_cmds = b.take_commands();
        assert!(matches!(wild_cmds.as_slice(), [ObjectCommand::Spawn { mode: 0, .. }]), "out-of-town WP starts unlit: {wild_cmds:?}");
        assert!(b.live_waypoints().iter().any(|(_, pos, mode, _)| *pos == [300., 400.] && *mode == 0) && !b.wp_loops.contains_key(&20), "unlit wild WP must be silent");

        // Clicking unlit out-of-town WP (server sends 0x0E mode 1) -> first-click menu activation + mode 1 burst ->
        // Activation sound and ambient loop start when the blue flame ignites at mode 2.
        let wp_key = b.waypoint_key(20).unwrap();
        let mut wp_press = WaypointPress::default();
        wp_press.sent(wp_key, 100);
        assert!(b.on_frame(&mode_frame(20, 1)));
        assert_eq!(b.take_activated_waypoints(), vec![wp_key], "clicking unlit WP queues follow-up 0x13 for first-click menu");
        assert!(b.take_sounds().is_empty(), "activation sound waits for mode 2 flame ignition");
        assert!(b.live_waypoints().iter().any(|(_, pos, mode, _)| *pos == [300., 400.] && *mode == 1) && !b.wp_loops.contains_key(&20), "mode 1 burst plays before mode 2 ambient loop");
        // 0x63 menu arriving during mode 1 (Selectable1 == 0) MUST STILL OPEN the waypoint menu!
        let menu = WaypointMenu { object: 20, history: [0x0102, 1, 0, 0, 0, 0, 0, 0] };
        assert_eq!(wp_press.on_menu(&menu, &b, &mut w.waypoints), Ok(true), "first-click 0x63 during mode 1 opens WP menu");
        assert!(b.advance(std::time::Instant::now() + std::time::Duration::from_millis(500)));
        assert_eq!(b.take_sounds(), vec![("object_waypoint_open", [300., 400.])], "clicking unlit WP plays activation sound synced with mode 2 blue flames");
        assert!(b.live_waypoints().iter().any(|(_, pos, mode, _)| *pos == [300., 400.] && *mode == 2) && b.wp_loops.contains_key(&20), "settles to mode 2 with flame loop");

        // Overland return (0x0A remove + 0x51 re-assign in same session seed 42): stays lit (mode 2), no activation sound.
        feed(&mut b, &mut w, WorldEvent::Monster(d2_gs::monsters::MonsterPacket::Removed { unit: d2_gs::monsters::UnitRef { unit_type: 2, id: ServerUnitId(20) } }));
        let _ = b.take_commands();
        feed(&mut b, &mut w, WorldEvent::Object(object_assign(20, 157, 0, [300, 400])));
        let return_cmds = b.take_commands();
        assert!(matches!(return_cmds.as_slice(), [ObjectCommand::Spawn { mode: 2, .. }]), "same-session overland return stays lit: {return_cmds:?}");
        assert!(b.take_sounds().is_empty());

        // Porting via WP to an unlit WP (record 157 at [500, 600]) -> plays mode 1 burst WITHOUT activation sound.
        b.note_waypoint_travel();
        feed(&mut b, &mut w, WorldEvent::Object(object_assign(21, 157, 2, [500, 600])));
        let port_unlit_cmds = b.take_commands();
        assert!(matches!(port_unlit_cmds.as_slice(), [ObjectCommand::Spawn { mode: 1, .. }]), "WP travel triggers taller flame burst: {port_unlit_cmds:?}");
        assert!(b.advance(std::time::Instant::now() + std::time::Duration::from_millis(500)));
        assert!(b.take_sounds().is_empty(), "WP travel must NOT play activation sound");

        // Porting via WP to an already-lit WP ([300, 400]) -> still plays mode 1 burst WITHOUT activation sound.
        feed(&mut b, &mut w, WorldEvent::Monster(d2_gs::monsters::MonsterPacket::Removed { unit: d2_gs::monsters::UnitRef { unit_type: 2, id: ServerUnitId(20) } }));
        let _ = b.take_commands();
        b.note_waypoint_travel();
        feed(&mut b, &mut w, WorldEvent::Object(object_assign(20, 157, 2, [300, 400])));
        let port_lit_cmds = b.take_commands();
        assert!(matches!(port_lit_cmds.as_slice(), [ObjectCommand::Spawn { mode: 1, .. }]), "WP travel to already-lit WP still triggers burst: {port_lit_cmds:?}");
        assert!(b.advance(std::time::Instant::now() + std::time::Duration::from_millis(500)));
        assert!(b.take_sounds().is_empty());

        // New game session (seed 99) -> resets lit state so [300, 400] starts unlit (mode 0) again!
        feed(&mut b, &mut w, WorldEvent::ActLoaded { act: 0, area: 3, seed: 99 });
        let _ = b.take_commands();
        feed(&mut b, &mut w, WorldEvent::Object(object_assign(20, 157, 2, [300, 400])));
        let new_game_cmds = b.take_commands();
        assert!(matches!(new_game_cmds.as_slice(), [ObjectCommand::Spawn { mode: 0, .. }]), "new game seed resets out-of-town WP to unlit: {new_game_cmds:?}");
    }

    #[test]
    fn kurast_docks_and_act4_waypoints_resolve_selectable_and_models() {
        let files = d2r_assets::gamefiles::require();
        let objects = String::from_utf8_lossy(&files.read(OBJECTS_TXT).unwrap()).into_owned();
        let index = String::from_utf8_lossy(&files.read(HD_OBJECTS).unwrap()).into_owned();
        let defs = waypoint_definitions(&objects, &index).unwrap();
        for (rec, token, expected_path) in [
            (237u16, "wz", "data/hd/objects/waypoint_portals/waypoint_act_3.json"),
            (398u16, "yg", "data/hd/objects/waypoint_portals/waypoint_act_4_town.json"),
        ] {
            let def = defs.get(&rec).unwrap_or_else(|| panic!("missing waypoint record {rec}"));
            assert_eq!(def.row.token, token, "rec {rec} token");
            assert_eq!(def.path, expected_path, "rec {rec} path");
            assert!(def.row.selectable_in(0) && !def.row.selectable_in(1) && def.row.selectable_in(2), "rec {rec} selectability");
            let json = files.read(&def.path).unwrap();
            let hd = HdObjectDefinition::parse(&def.path, &def.row.token, &json).unwrap();
            assert!(!hd.models.is_empty(), "rec {rec} models");
            let torso = hd.models.iter().find(|m| m.ends_with("torso.model")).unwrap();
            let lod0 = d2r_assets::actor::diagnostic_lod_path(torso, 0).unwrap();
            let model_bytes = files.read(&lod0).unwrap();
            assert!(!model_bytes.is_empty(), "rec {rec} {lod0}");
            let sel = crate::classic_select::load_select_box(&def.row.token, 2, |p| files.read(p).ok());
            assert!(sel.is_some(), "rec {rec} ({token}) mode 2 classic select box");
        }
    }

    /// The Harrogath
    /// waypoint (class 429, token `yy`) through the runtime chain with the installed tables and classic files. The
    /// installed Opened box is the one the authored hit-tests use (`a_classic_select_box_widens_only_a_drawn_waypoint`);
    /// a press on the stone sprite selects the live key, also before its HD bounds arrive, and a press on the stone
    /// platform in front of it (the town environment model, not an object piece) does not.
    #[test]
    fn installed_harrogath_waypoint_is_picked_on_its_classic_sprite_not_the_platform() {
        use crate::classic_select::ClassicBox;
        let files = d2r_assets::gamefiles::require();
        let objects = String::from_utf8_lossy(&files.read(OBJECTS_TXT).unwrap()).into_owned();
        let index = String::from_utf8_lossy(&files.read(HD_OBJECTS).unwrap()).into_owned();
        let mut defs = waypoint_definitions(&objects, &index).unwrap();
        load_waypoint_select_boxes(&mut defs, |p| files.read(p).ok());
        let def = defs.get(&429).expect("installed waypoint record 429");
        assert_eq!((def.row.token.as_str(), def.path.as_str()), ("yy", "data/hd/objects/waypoint_portals/waypoint_exp.json"));
        assert!(def.row.selectable_in(0) && !def.row.selectable_in(1) && def.row.selectable_in(2), "429 selectability");
        let opened = ClassicBox { left: -70, top: -74, right: 59, bottom: 41 };
        assert_eq!(def.select.get(&2), Some(&opened), "installed class-429 Opened classic box");

        // Harrogath (act 4, level 109) with the confirmed room; the waypoint assigned Opened at its preset subtile.
        let mut w = ClientWorld::new("Sage");
        w.towns = Some(Arc::new(TownLevels::from_tables(b"act\ttown\n4\tAct 5 - Town\n", b"Name\tId\nAct 5 - Town\t109\n").unwrap()));
        let mut b = StashBinding::new(None);
        b.waypoint_definitions = defs;
        feed(&mut b, &mut w, WorldEvent::ActLoaded { act: 4, area: 109, seed: 11 });
        feed(&mut b, &mut w, room(true, 640, 109));
        let at = [5114u16, 5069];
        feed(&mut b, &mut w, WorldEvent::Object(object_assign(36, 429, 2, at)));
        let key = ObjectKey { guid: 36, generation: 1 };
        let classic = b.classic_select_boxes();
        assert_eq!(classic, [ClassicSelect { key, subtile: [5114., 5069.], select: opened }]);
        let objects = b.pickables(WorldFacts::of(&w));
        assert_eq!(objects.iter().map(|o| o.key).collect::<Vec<_>>(), [key]);

        // The hero stands four subtiles south-west of the stone.
        let view = GameplayView::new(Some(Position { x: 5110, y: 5073 }), [1920., 1080.], ViewPan::Closed).unwrap();
        let (s, foot) = (view.scale(), view.project([5114., 5069.], 0.).unwrap());
        let sprite = [foot[0], foot[1] - 60. * s]; // the flame column above the stone
        let platform = view.project([5117., 5072.], 0.).unwrap(); // the stone platform 3 subtiles in front
        let pick = |drawn: &ObjectDrawnBounds, fallback: bool, at: [f32; 2]| {
            let objs = object_candidates_with_fallback(&objects, drawn, &view, &classic, fallback).collect::<Vec<_>>();
            pick_world(Vec::<PickCandidate<ActorKey>>::new(), objs, at)
        };
        // A small drawn torso box at the stone: the classic box widens it.
        let mut drawn = ObjectDrawnBounds::new();
        drawn.insert(key, DrawnObject::Screen(Rect::new(foot[0] - 8., foot[1] - 8., 16., 16.)));
        assert_eq!(pick(&drawn, false, sprite), Some(WorldPick::Object(key)), "press on the sprite");
        assert_eq!(pick(&drawn, false, platform), None, "press on the platform");
        assert_eq!(b.waypoint_request(key), Some(36), "the pick dispatches the live GUID");
        // Before the HD bounds arrive: the classic box alone (D2R_WAYPOINT_JOIN default on).
        let none = ObjectDrawnBounds::new();
        assert_eq!(pick(&none, true, sprite), Some(WorldPick::Object(key)));
        assert_eq!(pick(&none, true, platform), None);
        assert_eq!(pick(&none, false, sprite), None, "join fallback off: not drawn, not pickable");

        // When the renderer supplies a projected 3D root shifted by elevation, the classic box
        // locks onto that rendered root rather than drifting to flat y=0.
        let elevated_root = [foot[0], foot[1] - 40.];
        let roots = [(key.supplier_key().unwrap(), elevated_root)];
        let elevated_drawn = ObjectDrawnBounds::from([(key, DrawnObject::Screen(Rect::new(elevated_root[0] - 8., elevated_root[1] - 8., 16., 16.)))]);
        let elevated_objs: Vec<_> = object_candidates_with_roots(&objects, &elevated_drawn, &roots, &view, &classic, true).collect();
        let top_of_elevated = [elevated_root[0], elevated_root[1] - 70. * s];
        assert_eq!(pick_world(Vec::<PickCandidate<ActorKey>>::new(), elevated_objs, top_of_elevated), Some(WorldPick::Object(key)));
    }

    /// `object_waypoint_open` fires when blue flames ignite (mode 2),
    /// never 800-1040 ms prematurely on `0 -> 1` (`Operating`), and never on arrival waypoints spawned in mode 1 or 2.
    #[test]
    fn waypoint_ignition_sound_syncs_with_flame_opened_mode() {
        let mut b = StashBinding::new(None);
        b.waypoint_definitions.insert(
            119,
            WaypointDefinition {
                row: ObjectRow {
                    record: 119,
                    class: "WaypointOutsideAct1".into(),
                    token: "wp".into(),
                    name: "Waypoint".into(),
                    selectable: [true, false, true, false, false, false, false, false],
                    size: [2, 2],
                    name_offset: 0,
                    operate_fn: 23,
                    operate_ms: Some(800),
                },
                path: "data/hd/objects/waypoint_portals/waypoint_outside_act_1.json".into(),
                select: BTreeMap::new(),
                automap: None,
            },
        );
        let wp_assign = |guid: u32, mode: u8| {
            WorldEvent::Object(d2_gs::world_objects::ObjectAssign {
                guid,
                class: 119,
                position: Position { x: 200, y: 210 },
                mode,
                interact_type: 0,
            })
        };
        let frame_0e = |guid: u32, mode: u32| {
            let mut raw = [0u8; 12];
            raw[0] = 0x0E;
            raw[1] = UNIT_OBJECT;
            raw[2..6].copy_from_slice(&guid.to_le_bytes());
            raw[6] = 3;
            raw[7] = 1;
            raw[8..12].copy_from_slice(&mode.to_le_bytes());
            raw
        };
        let world = ClientWorld::new("test");
        // 1. Unopened waypoint (0x51 mode 0) -> 0x0E mode 1 (Operating): no premature sound before flames ignite!
        b.on_event(&wp_assign(10, 0), &world);
        assert!(b.take_sounds().is_empty());
        assert!(b.on_frame(&frame_0e(10, 1)));
        assert!(b.take_sounds().is_empty(), "must not play object_waypoint_open before mode 2 flame ignition");
        // 2. When Operating ends (`advance` -> mode 2 Opened, flames ignite), `object_waypoint_open` fires ONCE!
        let later = std::time::Instant::now() + std::time::Duration::from_millis(1000);
        assert!(b.advance(later));
        assert_eq!(b.take_sounds(), vec![("object_waypoint_open", [200.0, 210.0])]);
        assert!(b.take_sounds().is_empty());
        // 3. Direct 0 -> 2 server transition also fires once.
        b.on_event(&wp_assign(11, 0), &world);
        assert!(b.on_frame(&frame_0e(11, 2)));
        assert_eq!(b.take_sounds(), vec![("object_waypoint_open", [200.0, 210.0])]);
        // 4. Arrival waypoint spawned already Operating (mode 1) -> advance to mode 2 stays silent.
        b.on_event(&wp_assign(12, 1), &world);
        assert!(b.advance(later));
        assert!(b.take_sounds().is_empty(), "arrival waypoint must not replay ignition sound");
    }

    /// An Act I waypoint (objects.txt `AutoMap` 0) publishes no live automap cel,
    /// the floor tile draws it; an Act II waypoint (`AutoMap` 307) keeps its cel; a table without the column keeps
    /// the Batch 18 cel for every waypoint.
    #[test]
    fn act1_waypoint_has_no_live_automap_cel_but_act2_keeps_it() {
        let def = |record: u16, automap: Option<u16>| WaypointDefinition {
            row: ObjectRow {
                record,
                class: "Waypoint".into(),
                token: "wp".into(),
                name: "Waypoint".into(),
                selectable: [true, false, true, false, false, false, false, false],
                size: [2, 2],
                name_offset: 0,
                operate_fn: 23,
                operate_ms: Some(800),
            },
            path: String::new(),
            select: BTreeMap::new(),
            automap,
        };
        let assign = |guid: u32, class: u16, x: u16| {
            WorldEvent::Object(d2_gs::world_objects::ObjectAssign { guid, class, position: Position { x, y: 210 }, mode: 2, interact_type: 0 })
        };
        let world = ClientWorld::new("test");
        let mut b = StashBinding::new(None);
        b.waypoint_definitions.insert(119, def(119, Some(0)));
        b.waypoint_definitions.insert(156, def(156, Some(307)));
        b.on_event(&assign(10, 119, 200), &world);
        b.on_event(&assign(11, 156, 300), &world);
        let subtiles: Vec<[f32; 2]> = b.automap_waypoint_marks().iter().map(|m| m.subtile).collect();
        assert_eq!(subtiles, vec![[300., 210.]], "only the AutoMap 307 waypoint draws a live cel");
        b.waypoint_definitions.insert(119, def(119, None));
        assert_eq!(b.automap_waypoint_marks().len(), 2, "a table without AutoMap keeps every cel");
    }

    #[cfg(all(windows, feature = "world"))]
    #[test]
    #[ignore = "installed GameFiles and an in-memory mixer"]
    fn unmatched_waypoint_menus_stay_silent_and_live_reply_ignites_once() {
        use d2_gs::waypoints::{HISTORY_MARKER, WaypointGuard};
        use std::time::{Duration, Instant};

        let files = d2r_assets::gamefiles::require();
        let objects = files.read(OBJECTS_TXT).unwrap();
        let index = files.read(HD_OBJECTS).unwrap();
        let mut b = StashBinding::new(None);
        b.waypoint_definitions = waypoint_definitions(
            &String::from_utf8_lossy(&objects), &String::from_utf8_lossy(&index),
        ).unwrap();
        let ms = b.waypoint_definitions[&OBJECT_WAYPOINT_ACT1].row.operate_ms.unwrap();
        let duration = Duration::from_millis(u64::from(ms));
        let mut world = town_world();
        feed(&mut b, &mut world, WorldEvent::ActLoaded { act: 0, area: 3, seed: 42 });
        feed(&mut b, &mut world, room(true, 11, 3));
        let assign = || WorldEvent::Object(object_assign(20, OBJECT_WAYPOINT_ACT1, 0, [300, 400]));
        feed(&mut b, &mut world, assign());
        feed(&mut b, &mut world, WorldEvent::Object(object_assign(21, OBJECT_WAYPOINT_ACT1, 0, [320, 400])));
        let old = b.waypoint_key(20).unwrap();
        let other = b.waypoint_key(21).unwrap();
        assert_eq!(b.take_mode_feed(), vec![(old, 0), (other, 0)]);
        let mut press = WaypointPress::default();
        let mut guard = WaypointGuard::new();
        let reply = |object| WaypointMenu { object, history: [HISTORY_MARKER, 3, 0, 0, 0, 0, 0, 0] };
        let _command = guard.interact(&world.waypoints, b.waypoint_request(old).unwrap()).unwrap();
        press.sent(old, 0);
        assert_eq!(press.on_menu_and_promote(&reply(21), &mut b, &mut world.waypoints), Ok(false));
        assert_eq!(press.pending_key(), Some(old));
        assert!(b.take_mode_feed().is_empty());
        feed(&mut b, &mut world, assign());
        let live = b.waypoint_key(20).unwrap();
        assert_ne!(old, live);
        assert_eq!(b.take_mode_feed(), vec![(live, 0)]);
        // Same GUID, retired generation. The second copy has no outstanding press.
        for _ in 0..2 {
            assert_eq!(press.on_menu_and_promote(&reply(20), &mut b, &mut world.waypoints), Ok(false));
            assert_eq!(press.pending_key(), None);
            assert!(!world.waypoints.is_open());
            assert!(!b.advance(Instant::now() + duration));
            assert!(b.take_mode_feed().is_empty() && b.take_sounds().is_empty());
            assert!(b.wp_loops.is_empty() && b.lit_waypoints.is_empty());
            assert!(b.waypoints.values().all(|w| w.mode == 0 && !w.ignite_sound_pending && w.opens_at.is_none()));
        }

        let _command = guard.interact(&world.waypoints, b.waypoint_request(live).unwrap()).unwrap();
        press.sent(live, 1);
        let before = Instant::now();
        assert_eq!(press.on_menu_and_promote(&reply(20), &mut b, &mut world.waypoints), Ok(true));
        let opened = b.waypoints[&20].opens_at.unwrap();
        assert!((before + duration..=Instant::now() + duration).contains(&opened));
        assert_eq!(b.take_mode_feed(), vec![(live, 1)]);
        assert_eq!(press.on_menu_and_promote(&reply(20), &mut b, &mut world.waypoints), Ok(false));
        assert_eq!(b.waypoints[&20].opens_at, Some(opened));
        assert!(!b.advance(opened - Duration::from_nanos(1)));
        assert!(b.take_sounds().is_empty() && b.wp_loops.is_empty());
        assert!(b.advance(opened));
        assert_eq!(b.take_mode_feed(), vec![(live, 2)]);
        let cues = b.take_sounds();
        assert_eq!(cues, vec![(WAYPOINT_OPEN_SOUND, [300., 400.])]);
        let (mut host, mixer) = crate::item_sounds::whirlwind_fixture::memory_audio();
        for (sound, at) in cues {
            host.play_at(sound, at, at);
        }
        let mut mix = mixer.lock().unwrap();
        assert_eq!(mix.active(), 1);
        let pcm = mix.pull(4800).unwrap();
        let rms = (pcm.iter().map(|&x| f64::from(x).powi(2)).sum::<f64>() / pcm.len() as f64).sqrt();
        assert!(rms > 1e-4);
        drop(mix);
        assert_eq!(press.on_menu_and_promote(&reply(20), &mut b, &mut world.waypoints), Ok(false));
        assert!(!b.advance(opened + duration));
        assert!(b.take_mode_feed().is_empty() && b.take_sounds().is_empty());
        assert_eq!(world.waypoints.opens(), 1);
        assert_eq!(b.opened_waypoints(), vec![(20, [300., 400.])]);
        eprintln!("waypoint 119 menu ignition once, operating {ms} ms, open RMS {rms}");
    }

    #[cfg(all(windows, feature = "world"))]
    #[test]
    #[ignore = "installed waypoint tables, isolated 48 kHz host mixer"]
    fn waypoint_menu_close_preserves_ignition_and_mode_zero_retires_fire_in_range() {
        use crate::item_sounds::{ItemSounds, whirlwind_fixture::memory_audio};
        use crate::portal_pick::PortalBinding;
        use d2_gs::waypoints::{HISTORY_MARKER, WaypointGuard};
        use std::time::{Duration, Instant};

        const AT: [f32; 2] = [300., 400.];
        const HERE: [f32; 2] = [297., 403.];
        // Same confirmed object state frame as the synthetic ignition control, mode 0.
        let off = [0x0e, UNIT_OBJECT, 20, 0, 0, 0, 3, 1, 0, 0, 0, 0];
        let files = d2r_assets::gamefiles::require();
        let objects = files.read(OBJECTS_TXT).unwrap();
        let index = files.read(HD_OBJECTS).unwrap();
        let sync = |b: &mut StashBinding, loops: &mut PortalBinding, sounds: &mut ItemSounds| {
            assert!(sounds.in_range(WAYPOINT_FIRE_LOOP, AT, HERE));
            loops.sync_waypoint_loops(&b.opened_waypoints());
            for (cue, at) in b.take_sounds() {
                assert_eq!((cue, at), (WAYPOINT_OPEN_SOUND, AT));
                sounds.play_at(cue, at, HERE);
            }
            loops.run_loops(sounds, HERE);
        };

        // Fresh sessions keep the first activation independent of remembered lit waypoints.
        for cancel_before_open in [true, false] {
            let (mut sounds, mixer) = memory_audio();
            let mut loops = PortalBinding::default();
            let mut b = StashBinding::new(None);
            b.waypoint_definitions = waypoint_definitions(
                &String::from_utf8_lossy(&objects), &String::from_utf8_lossy(&index),
            ).unwrap();
            let ms = b.waypoint_definitions[&OBJECT_WAYPOINT_ACT1].row.operate_ms.unwrap();
            let duration = Duration::from_millis(u64::from(ms));
            assert!(!duration.is_zero());
            let mut world = town_world();
            feed(&mut b, &mut world, WorldEvent::ActLoaded { act: 0, area: 3, seed: 42 });
            feed(&mut b, &mut world, room(true, 11, 3));
            feed(&mut b, &mut world, WorldEvent::Object(object_assign(20, OBJECT_WAYPOINT_ACT1, 0, [300, 400])));
            let key = b.waypoint_key(20).unwrap();
            assert_eq!(b.take_mode_feed(), [(key, 0)]);
            let mut press = WaypointPress::default();
            let mut guard = WaypointGuard::new();
            let _command = guard.interact(&world.waypoints, b.waypoint_request(key).unwrap()).unwrap();
            press.sent(key, 0);
            let menu = WaypointMenu { object: 20, history: [HISTORY_MARKER, 3, 0, 0, 0, 0, 0, 0] };
            let before = Instant::now();
            assert_eq!(press.on_menu_and_promote(&menu, &mut b, &mut world.waypoints), Ok(true));
            let _ = guard.on_menu();
            assert!(world.waypoints.is_open());
            let deadline = b.waypoints[&20].opens_at.unwrap();
            assert!((before + duration..=Instant::now() + duration).contains(&deadline));
            assert_eq!(b.take_mode_feed(), [(key, 1)]);

            // Model a completed close write. No travel and no object-state packet yet.
            let close = guard.prepare_close(&world.waypoints, 20).unwrap();
            guard.sent(&mut world.waypoints, close, 1);
            press.retire_stale_open(&b, &mut world.waypoints);
            assert!(!world.waypoints.is_open());
            assert_eq!(b.waypoints[&20].opens_at, Some(deadline));
            assert!(b.waypoints[&20].ignite_sound_pending);
            assert!(!b.advance(deadline - Duration::from_nanos(1)));
            assert!(b.opened_waypoints().is_empty());
            sync(&mut b, &mut loops, &mut sounds);
            assert!(sounds.resolved_sounds().is_empty());
            assert!(mixer.lock().unwrap().pull(1600).unwrap().iter().all(|&x| x == 0.0));

            if cancel_before_open {
                assert!(b.on_frame(&off));
                assert_eq!(b.take_mode_feed(), [(key, 0)]);
                assert!(!b.waypoints[&20].ignite_sound_pending && b.waypoints[&20].opens_at.is_none());
                for now in [deadline, deadline + duration] {
                    assert!(!b.advance(now));
                    assert!(b.opened_waypoints().is_empty());
                    sync(&mut b, &mut loops, &mut sounds);
                    let mut m = mixer.lock().unwrap();
                    assert_eq!(m.active(), 0);
                    assert!(m.pull(4800).unwrap().iter().all(|&x| x == 0.0));
                }
                assert!(sounds.resolved_sounds().is_empty() && b.take_mode_feed().is_empty());
                eprintln!("waypoint 119 mode zero before {ms} ms prevented ignition and fire");
                continue;
            }

            assert!(b.advance(deadline));
            assert_eq!(b.take_mode_feed(), [(key, 2)]);
            assert_eq!(b.opened_waypoints(), [(20, AT)]);
            sync(&mut b, &mut loops, &mut sounds);
            let (open, fire) = sounds.waypoint_test_voices();
            assert_ne!(open, fire);
            {
                let m = mixer.lock().unwrap();
                assert_eq!(m.active(), 2);
                assert_eq!(m.looped(open), Some(false));
                assert_eq!(m.looped(fire), Some(true));
            }
            assert!(!b.advance(deadline + duration));
            let mut energy = 0.0_f64;
            let mut samples = 0;
            // Measure only complete blocks after the ignition one-shot has drained.
            for _ in 0..180 {
                sync(&mut b, &mut loops, &mut sounds);
                let mut m = mixer.lock().unwrap();
                assert!(m.joinable(fire) && m.matrix_of(fire).flatten().is_some());
                let alone = !m.playing(open);
                if alone {
                    assert_eq!(m.active(), 1);
                }
                let pcm = m.pull(1600).unwrap();
                assert!(pcm.iter().all(|x| x.is_finite()));
                if alone {
                    energy += pcm.iter().map(|&x| f64::from(x).powi(2)).sum::<f64>();
                    samples += pcm.len();
                    if samples >= 96_000 {
                        break;
                    }
                }
            }
            assert_eq!(samples, 96_000);
            let rms = (energy / samples as f64).sqrt();
            assert!(rms > 1e-4);
            assert_eq!(sounds.resolved_sounds(), [WAYPOINT_OPEN_SOUND, WAYPOINT_FIRE_LOOP]);

            // Only the object changes. Keep the listener fixed and the world ready.
            assert!(b.on_frame(&off));
            assert!(!b.on_frame(&off));
            assert_eq!(b.take_mode_feed(), [(key, 0)]);
            assert!(b.opened_waypoints().is_empty());
            for block in 0..33 {
                sync(&mut b, &mut loops, &mut sounds);
                let mut m = mixer.lock().unwrap();
                assert!(!m.joinable(fire));
                let pcm = m.pull(1600).unwrap();
                if block >= 2 {
                    assert_eq!(m.active(), 0);
                    assert!(m.matrix_of(fire).is_none());
                }
                if block >= 3 {
                    assert!(pcm.iter().all(|&x| x == 0.0));
                }
            }
            assert_eq!(sounds.resolved_sounds(), [WAYPOINT_OPEN_SOUND, WAYPOINT_FIRE_LOOP]);
            eprintln!("waypoint 119 closed menu, opened at {ms} ms, voices {open}/{fire}, fire RMS {rms}, 48000 silent frames");
        }
    }

    #[test]
    fn menu_only_waypoint_ignition_waits_for_opened_and_fires_once() {
        use d2_gs::waypoints::{HISTORY_MARKER, WaypointGuard};
        let frame = |mode: u8| {
            let mut raw = [0u8; 12];
            raw[0] = 0x0e;
            raw[1] = UNIT_OBJECT;
            raw[2] = 20;
            raw[6] = 3;
            raw[7] = 1;
            raw[8] = mode;
            raw
        };
        for (duration, next) in [(Some(400), None), (None, Some(2)), (Some(400), Some(0))] {
            let mut w = town_world();
            let mut b = StashBinding::new(Some(geometry()));
            b.waypoint_definitions = waypoint_catalog();
            b.waypoint_definitions.get_mut(&157).unwrap().row.operate_ms = duration;
            feed(&mut b, &mut w, WorldEvent::ActLoaded { act: 0, area: 3, seed: 42 });
            feed(&mut b, &mut w, room(true, 11, 3));
            feed(&mut b, &mut w, WorldEvent::Object(object_assign(20, 157, 0, [300, 400])));
            let key = b.waypoint_key(20).unwrap();
            assert_eq!(b.take_mode_feed(), vec![(key, 0)]);
            let menu = WaypointMenu { object: 20, history: [HISTORY_MARKER, 3, 0, 0, 0, 0, 0, 0] };
            let mut press = WaypointPress::default();
            assert_eq!(press.on_menu(&menu, &b, &mut w.waypoints), Ok(false), "history alone");
            assert!(!w.waypoints.is_open());
            let mut guard = WaypointGuard::new();
            let guid = b.waypoint_request(key).unwrap();
            let _command = guard.interact(&w.waypoints, guid).unwrap();
            press.sent(key, 100);
            assert_eq!(press.on_menu(&menu, &b, &mut w.waypoints), Ok(true));
            b.on_waypoint_menu_opened(menu.object);
            assert_eq!(b.take_mode_feed(), vec![(key, 1)]);
            assert!(b.waypoints[&20].ignite_sound_pending);
            assert!(!b.wp_loops.contains_key(&20));
            assert!(b.take_activated_waypoints().is_empty(), "menu already open");
            let deadline = b.waypoints[&20].opens_at;
            assert_eq!(deadline.is_some(), duration.is_some());
            if let Some(at) = deadline {
                assert!(!b.advance(at - std::time::Duration::from_nanos(1)));
            }
            assert!(b.take_sounds().is_empty());
            if let Some(mode) = next {
                assert!(b.on_frame(&frame(mode)));
                assert!(!b.on_frame(&frame(mode)));
                if mode == 0 {
                    assert!(!b.advance(deadline.unwrap()));
                    assert!(b.take_sounds().is_empty());
                    assert!(!b.wp_loops.contains_key(&20));
                    continue;
                }
            } else {
                assert!(b.advance(deadline.unwrap()));
            }
            assert_eq!(b.take_mode_feed(), vec![(key, 2)]);
            assert!(b.wp_loops.contains_key(&20));
            assert_eq!(b.take_sounds(), vec![(WAYPOINT_OPEN_SOUND, [300., 400.])]);
            b.on_waypoint_menu_opened(20);
            assert!(!b.on_frame(&frame(2)));
            assert!(b.take_sounds().is_empty());
        }
    }

    #[test]
    fn cross_act_waypoint_travel_keeps_destination_lit_and_menu_promotes() {
        let mut w = town_world();
        let mut b = StashBinding::new(Some(geometry()));
        b.waypoint_definitions = waypoint_catalog();
        for def in b.waypoint_definitions.values_mut() {
            def.row.operate_ms = Some(400);
        }
        // Start in Act V Frigid Highlands (act 4, area 111, seed 623321279).
        feed(&mut b, &mut w, WorldEvent::ActLoaded { act: 4, area: 111, seed: 623_321_279 });
        let _ = b.take_commands();
        // Travel via WP to Act I Cold Plains (triggers UnloadComplete + ActLoaded with different act & seed).
        b.note_waypoint_travel();
        feed(&mut b, &mut w, WorldEvent::UnloadComplete);
        feed(&mut b, &mut w, WorldEvent::ActLoaded { act: 0, area: 3, seed: 111_222_333 });
        let _ = b.take_commands();
        feed(&mut b, &mut w, WorldEvent::Object(object_assign(50, 157, 0, [500, 600])));
        let cmds = b.take_commands();
        assert!(
            matches!(cmds.as_slice(), [ObjectCommand::Spawn { mode: 1, .. }]),
            "cross-act WP arrival to Cold Plains must spawn lit (mode 1 burst): {cmds:?}"
        );

        // Defensive 0x63 menu open on an unlit out-of-town WP (mode 0) must promote it to lit (mode 1 -> 2).
        feed(&mut b, &mut w, WorldEvent::Object(object_assign(51, 157, 0, [700, 800])));
        let unlit_cmds = b.take_commands();
        assert!(matches!(unlit_cmds.as_slice(), [ObjectCommand::Spawn { mode: 0, .. }]), "walked-to WP starts unlit");
        b.on_waypoint_menu_opened(51);
        assert!(
            b.live_waypoints().iter().any(|(_, pos, mode, _)| *pos == [700., 800.] && *mode == 1),
            "0x63 WP menu open must promote mode 0 -> 1"
        );
    }
}
