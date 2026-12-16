# Automap, World & Pathfinding API

The generic client automap bridge (`src/ui/automap_wasm_bridge.rs` and
`src/ui/automap_overlay_draw.rs`) lets any Tier 2 WebAssembly or Tier 3 native mod request full
level reveal, query live monsters and DRLG objectives, compute walkable collision-grid A* paths,
and emit custom vector overlay geometry across Full Screen, Mini Map Left, and Mini Map Right.

> When no mod hooks `automap.overlay`, dispatch short-circuits on a single atomic check with zero
> overhead. Disabling a mod immediately clears full-reveal and custom overlays on the next frame.

## Full Reveal and Host Services

| Constant | Hook / Service ID | Direction | Purpose |
| --- | --- | --- | --- |
| `HOOK_AUTOMAP_OVERLAY` | `automap.overlay` | Host -> Mod (`register_hook`) | Supplies live world/monster/objective snapshot and collects `reveal_map` + overlay primitives |
| `SERVICE_FIND_PATH` | `mod:automap.find_path` | Mod -> Host (`dispatch_hook`) | 8-directional A* over `CollisionGrid` (with room-graph BFS fallback) |
| `SERVICE_QUERY_WORLD` | `mod:automap.query_world` | Mod -> Host (`dispatch_hook`) | Returns the full current `AutomapOverlayPayload` snapshot |
| `SERVICE_QUERY_MONSTERS` | `mod:automap.query_monsters` | Mod -> Host (`dispatch_hook`) | Returns `level_id` and all live `AutomapMonster` entries with rarity tiers |
| `SERVICE_QUERY_OBJECTIVES` | `mod:automap.query_objectives` | Mod -> Host (`dispatch_hook`) | Returns `exits`, `waypoints`, and `quest_goals` in plan-local HD coordinates |

### `AutomapOverlayPayload` Binary Schema (`abi_ver = 1`)

All spatial coordinates are **plan-local HD units** (matching the automap WGSL projection).
Binary payloads begin with `[abi_ver: u8 = 1]` followed by the fields below in declaration
order (encode/decode with `d2r_mod_sdk::automap::AutomapOverlayPayload` in Rust or
`encodeAutomapOverlayBin` / `decodeAutomapOverlayBin` in TypeScript):

| Field | Rust Type | TypeScript Type | Role |
| --- | --- | --- | --- |
| `level_id` | `u32` | `number` | Input: active level ID (`1..=136`) |
| `level_name` | `String` | `string` | Input: human-readable area name |
| `act` | `u8` | `number` | Input: active act index |
| `hero_x` | `f32` | `number` | Input: local hero X in plan-local HD units |
| `hero_y` | `f32` | `number` | Input: local hero Y in plan-local HD units |
| `monsters` | `Vec<AutomapMonster>` | `AutomapMonster[]` | Input: live hostile monsters (`AutomapMonster[]`) |
| `exits` | `Vec<AutomapExit>` | `AutomapExit[]` | Input: level warps and outdoor transitions (`AutomapExit[]`) |
| `waypoints` | `Vec<AutomapWaypoint>` | `AutomapWaypoint[]` | Input: discovered waypoints (`AutomapWaypoint[]`) |
| `quest_goals` | `Vec<AutomapQuestGoal>` | `AutomapQuestGoal[]` | Input: DRLG quest landmarks (`AutomapQuestGoal[]`) |
| `reveal_map` | `bool` | `boolean` | Output: set `true` to reveal the full level automap |
| `crosses` | `Vec<OverlayCross>` | `OverlayCross[]` | Output: color-coded cross primitives (`OverlayCross[]`) |
| `arrows` | `Vec<OverlayArrow>` | `OverlayArrow[]` | Output: directional arrows clamped to clip rect (`OverlayArrow[]`) |
| `polylines` | `Vec<OverlayPolyline>` | `OverlayPolyline[]` | Output: walkable path lines (`OverlayPolyline[]`) |
| `markers` | `Vec<OverlayMarker>` | `OverlayMarker[]` | Output: labeled geometric markers (`OverlayMarker[]`) |

## Monster and Rarity Queries

Live monsters are supplied in `AutomapOverlayPayload.monsters` and on-demand via
`mod:automap.query_monsters` (client-side), while server-side and packet mods query live
monsters and corpses via [`d2r_host.query_monsters_and_corpses`](api-wasm-abi.md#worldunit-binary-layout-query_monsters_and_corpses).

### `AutomapMonster` Fields

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `id` | `u32` | `number` |
| `class_id` | `u16` | `number` |
| `world_x` | `f32` | `number` |
| `world_y` | `f32` | `number` |
| `rarity` | `MonsterRarity` | `MonsterRarity` |
| `alive` | `bool` | `boolean` |
| `name` | `String` | `string` |

### 6-Tier `MonsterRarity` Classification

Encoded as a 1-byte `u8` discriminant (`0..=5`) in binary ABI v1 (`AutomapMonster.rarity`):

| `u8` Discriminant | Rust Variant | Label |
| --- | --- | --- |
| `0` | `Normal` | `normal` |
| `1` | `Minion` | `minion` |
| `2` | `Champion` | `champion` |
| `3` | `Unique` | `unique` |
| `4` | `SuperUnique` | `super_unique` |
| `5` | `Boss` | `boss` |

### Canonical Boss Class IDs (`is_boss_monster_class`)

Monsters matching these class IDs are always promoted to `"boss"`:

| Class ID(s) | Boss / Group |
| --- | --- |
| `156` | Andariel |
| `211` | Duriel |
| `229` | Radament |
| `242` | Mephisto |
| `243` | Diablo |
| `250` | The Summoner |
| `256` | Izual |
| `267` | Blood Raven |
| `365` | Griswold |
| `409` | Hephasto the Armorer |
| `526` | Nihlathak |
| `540..=542` | Korlic / Madawc / Talic (Ancients) |
| `544` | Baal (Throne) |
| `545` | Baal (Chamber) |
| `570` | Baal Clone |
| `704..=709` | Pandemonium Uber bosses |

## Exits, Waypoints and Quest Goals

Extracted from the active `AutomapGrid` / `MapPlan` and exposed both in `automap.overlay` and
on-demand via `mod:automap.query_objectives`:

### `AutomapExit`

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `target_level_id` | `u32` | `number` |
| `name` | `String` | `string` |
| `world_x` | `f32` | `number` |
| `world_y` | `f32` | `number` |

### `AutomapWaypoint`

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `name` | `String` | `string` |
| `world_x` | `f32` | `number` |
| `world_y` | `f32` | `number` |

### `AutomapQuestGoal`

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `quest` | `String` | `string` |
| `name` | `String` | `string` |
| `world_x` | `f32` | `number` |
| `world_y` | `f32` | `number` |

## A-Star Pathfinding

Mods invoke `d2r_host.dispatch_hook("mod:automap.find_path", payload)` synchronously during
`automap.overlay` (using `d2r_mod_sdk::automap::FindPathPayload` or `encodeFindPathBin` /
`decodeFindPathBin`). The host runs 8-directional octile A* over `CollisionGrid` (blocking flags
`0x0001 | 0x0008 | 0x1000` while keeping doors `0x0800` traversable for route planning, with
adaptive stride 1/2/3 and corner-cut prevention) and falls back to room-graph BFS over
`AutomapGrid` when static collision is not yet resident.

### `FindPathPayload` Binary Schema (`abi_ver = 1`)

| Field | Rust Type | TypeScript Type | Direction |
| --- | --- | --- | --- |
| `from_x` | `f32` | `number` | Request (start X in HD units) |
| `from_y` | `f32` | `number` | Request (start Y in HD units) |
| `to_x` | `f32` | `number` | Request (goal X in HD units) |
| `to_y` | `f32` | `number` | Request (goal Y in HD units) |
| `max_nodes` | `Option<u32>` | `number` | Request (optional A* expansion budget; default `16_384`, clamped `256..=65_536`) |
| `ok` | `bool` | `boolean` | Response (`true` when `points.len() >= 2`) |
| `points` | `Vec<[f32; 2]>` | `[number, number][]` | Response (simplified walkable polyline `[[x, y], ...]` in HD units) |

## Overlay Primitives

Defined in `src/ui/automap_overlay_draw.rs`. Overlay vertices are capped at `24_576` per frame
and rendered in strict z-order: polylines first, then crosses, arrows, and markers with
projected screen-space labels.

### `OverlayCross`

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `world_x` | `f32` | `number` |
| `world_y` | `f32` | `number` |
| `size_px` | `f32` | `number` |
| `rgba` | `[u8; 4]` | `[number, number, number, number]` |

### `OverlayArrow`

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `from_x` | `f32` | `number` |
| `from_y` | `f32` | `number` |
| `to_x` | `f32` | `number` |
| `to_y` | `f32` | `number` |
| `rgba` | `[u8; 4]` | `[number, number, number, number]` |
| `label` | `Option<String>` | `string` |

### `OverlayPolyline`

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `points` | `Vec<[f32; 2]>` | `[number, number][]` |
| `rgba` | `[u8; 4]` | `[number, number, number, number]` |
| `width_px` | `f32` | `number` |

### `OverlayMarker`

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `world_x` | `f32` | `number` |
| `world_y` | `f32` | `number` |
| `shape` | `MarkerShape` | `MarkerShape` |
| `rgba` | `[u8; 4]` | `[number, number, number, number]` |
| `label` | `Option<String>` | `string` |

### `MarkerShape` Discriminants (`u8`)

| `u8` Discriminant | Rust Variant | Label |
| --- | --- | --- |
| `0` | `Dot` | `dot` |
| `1` | `Diamond` | `diamond` |
| `2` | `Square` | `square` |
| `3` | `Ring` | `ring` |
| `4` | `Star` | `star` |
| `5` | `Cross` | `cross` |

## Walkthrough: `mods/maphack/` Tier 2 Wasm Showcase

`mods/maphack/` (**Author: Dr0**) is a zero-dependency Core WebAssembly mod
(`mods/maphack/src/lib.rs` compiled to `mods/maphack/client.wasm`) built on the generic API above:

1. In `d2r_mod_init()`, calls `d2r_host.register_hook("automap.overlay", 2 /* After */, 0, 1)`.
2. On every `d2r_mod_invoke(1, ...)`, reads `AutomapOverlayPayload` and sets `reveal_map = true`.
3. Emits rarity-colored crosses for every living monster plus labeled `star`/`diamond` badges for
   Bosses and SuperUniques:

| Rarity | RGBA Color | Cross Size | Marker Badge |
| --- | --- | --- | --- |
| `boss` | `[255, 45, 210, 255]` | `14.5 px` | `star` |
| `super_unique` | `[235, 85, 255, 255]` | `12.5 px` | `diamond` |
| `unique` | `[255, 215, 45, 255]` | `11.0 px` | `-` |
| `champion` | `[75, 165, 255, 248]` | `9.5 px` | `-` |
| `minion` | `[245, 140, 45, 230]` | `7.5 px` | `-` |
| `normal` | `[220, 50, 50, 220]` | `6.5 px` | `-` |

4. Queries `mod:automap.find_path` synchronously for up to 4 quest goals (gold diamond), 6 level
   exits (cyan square), and 2 waypoints (green ring), emitting directional arrows, markers, and
   walkable polylines.

See [Showcase Mods](showcase-mods.md#maphack) for manifest settings and build commands.
