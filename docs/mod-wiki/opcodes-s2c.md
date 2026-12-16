# S2C Opcodes Reference

Auto-generated reference for all **130 typed (146 total)** Server-to-Client (S2C)
D2GS packets (`PacketDirection::S2C = 1`), organized by subsystem and extracted
directly from `d2-proto/spec/d2gs/catalogue.toml`, `d2gs_messages.rs`, `movement.rs`, and `skill_casts.rs`.

## Subsystem Jump Table

| Subsystem | Opcodes | Description |
| --- | --- | --- |
| [World and Rooms](#subsystem-world-and-rooms) | **20** | Game bootstrap, act loading, room add/remove, world objects, warps, portals, waypoints, and automap updates. |
| [Monsters and Units](#subsystem-monsters-and-units) | **32** | Unit spawns/removals, movement, NPC state/actions, corpses, pets, mercenaries, and monster precaching. |
| [Combat, Skills and States](#subsystem-combat-skills-and-states) | **33** | Hits, skill casts, missiles, vitals, experience, character stats, overlays, and timed unit states. |
| [Items and Equipment](#subsystem-items-and-equipment) | **11** | Ground/owned item packets (0x9C/0x9D), item stats/flags, stackables, scrolls, weapon switch, and runes. |
| [NPC, Vendor and Trade](#subsystem-npc-vendor-and-trade) | **12** | NPC menus, shop transactions, mercenary hire rosters, trade window state, and trade gold updates. |
| [Party, Chat and Quests](#subsystem-party-chat-and-quests) | **15** | Server chat, game events, player join/leave, party rosters, hostility relations, and quest logs/updates. |
| [D2R 3.4 Native](#subsystem-d2r-34-native) | **23** | Session handshake/keepalive/save chunks, reserved opcodes, and native D2R 3.4 S2C extensions (0xE0-0xEC). |

## Shared Element Structs

Reusable nested structures referenced by S2C vector fields (`u16 LE` count + elements inline):

### Element: `NpcMenuEntry`

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `menu` | `u8` | `number` |
| `padding` | `u8` | `number` |
| `string_id` | `u16` | `number` |

### Element: `SkillLevel`

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `skill` | `u16` | `number` |
| `level` | `u8` | `number` |

### Element: `UnitPosition`

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `unit_type` | `u8` | `number` |
| `unit_id` | `u32` | `number` |
| `x` | `u16` | `number` |
| `y` | `u16` | `number` |

## Host-Decoded Bitstream Schemas

Five variable-length S2C packets (`0x9C` `ItemWorld`, `0x9D` `ItemOwned`, `0xAC` `AssignNpc`, `0xA8` `SetState`, and `0xAA` `AddState`) carry bit-packed payloads whose field widths depend on the active `.txt` game tables (`itemstatcost.txt`, `itemtypes.txt`, `weapons.txt`, `armor.txt`, `misc.txt`, and `monstats2.txt`).

When the host provides `d2_gs::mod_packets::ModPacketTables` (wired in `d2r-client` via `ClientModPacketTables`), subscribed mods receive a trailing binary `Option<Decoded...>` (`0` = absent, `1` + payload = present) automatically via `decode_s2c_frame_to_bin_with_tables`, and returning `PacketVerdict::Modify` re-encodes modified fields back into exact wire bitstreams via `encode_s2c_bytes_from_bin_with_tables`. Unsubscribed opcodes still bypass decoding completely via the 256-bit lock-free `AtomicOpcodeMask` (~1 ns), and sessions without `.txt` tables write `0` (`None`) cleanly.

| S2C Opcode | Packet | Trailing Binary `Option<T>` Field | Schema Type | Table Source |
| --- | --- | --- | --- | --- |
| [`0x9C`](#s2c-0x9c-itemworld) | `ItemWorld` | `decoded` | [`DecodedItem`](#decoded-decodeditem) | `d2_tables::SaveTables` (`itemstatcost`, `itemtypes`, `weapons`, `armor`, `misc`) |
| [`0x9D`](#s2c-0x9d-itemowned) | `ItemOwned` | `decoded` | [`DecodedItem`](#decoded-decodeditem) | `d2_tables::SaveTables` (`itemstatcost`, `itemtypes`, `weapons`, `armor`, `misc`) |
| [`0xAC`](#s2c-0xac-assignnpc) | `AssignNpc` | `decoded` | [`DecodedAssignBits`](#decoded-decodedassignbits) | `d2_gs::monsters::AssignTables` (`MonsterCatalog` / `monstats2` + `itemstatcost`) |
| [`0xA8`](#s2c-0xa8-setstate) | `SetState` | `decoded_stats` | `Vec<`[`DecodedStateStat`](#decoded-decodedstatestat)`>` | `d2_gs::unit_states::SendWidth` (`itemstatcost` `Send Bits`/`Send Param Bits`/`Signed`) |
| [`0xAA`](#s2c-0xaa-addstate) | `AddState` | `decoded_states` | `Vec<`[`DecodedUnitState`](#decoded-decodedunitstate)`>` | `d2_gs::unit_states::SendWidth` (`itemstatcost` `Send Bits`/`Send Param Bits`/`Signed`) |

### Decoded: `DecodedItem`

Full named representation of a `0x9C` (`ItemWorld`) or `0x9D` (`ItemOwned`) client-form item bitstream.

| Field | Rust Type | TypeScript Type | Notes |
| --- | --- | --- | --- |
| `id` | `u32` | `number` | Server item unit ID (re-synced onto outer `item_id` on `Modify`). |
| `action` | `u8` | `number` | Wire `ItemAction` byte (re-synced onto outer `action` on `Modify`). |
| `code` | `Option<String>` | `string (optional)` | Trimmed 3-4 character base item code (e.g. `"cap"`, `"gld"`), omitted on compact ears. |
| `flags` | `u32` | `number` | 32-bit wire `ItemFlags` bitmask (`0x10` identified, `0x800` socketed, `0x200000` compact, `0x4000000` runeword, etc.). |
| `format` | `u16` | `number` | Item bitstream format version (defaults to `101` when omitted). |
| `mode` | `u8` | `number` | Wire item mode (`0` stored, `1` equipped, `2` belt, `3`/`5` ground, `4` cursor, `6` socketed). |
| `position` | `DecodedItemPosition` | `DecodedItemPosition` | Tagged union: `ground` (`x`, `y`) or `stored` (`body_loc`, `x`, `y`, `page`). |
| `n_socketed` | `Option<u8>` | `number (optional)` | Count of filled socket child items. |
| `ilvl` | `Option<u8>` | `number (optional)` | Item level (`1..=99`). |
| `quality` | `Option<u8>` | `number (optional)` | Item quality (`1` low .. `9` tempered). |
| `gfx` | `Option<u8>` | `number (optional)` | Optional alternate inventory graphic index. |
| `auto_affix` | `Option<u16>` | `number (optional)` | Optional class-specific auto-affix row. |
| `quality_data` | `Option<DecodedQualityData>` | `DecodedQualityData (optional)` | Quality-specific affixes, row IDs, or name indices. |
| `runeword` | `Option<u16>` | `number (optional)` | Runeword string ID when `RUNEWORD` flag (`0x4000000`) is set. |
| `ear` | `Option<DecodedEar>` | `DecodedEar (optional)` | Player ear class, level, and name when `EAR` flag (`0x10000`) is set. |
| `personal_name` | `Option<String>` | `string (optional)` | Personalized owner name when `PERSONALIZED` flag (`0x1000000`) is set. |
| `defense` | `Option<i64>` | `number (optional)` | Unbiased armor class (stat `31`, `Save Add` already subtracted). |
| `durability` | `Option<i64>` | `number (optional)` | Current durability (stat `72`, omitted when `max_durability == 0`). |
| `max_durability` | `Option<i64>` | `number (optional)` | Maximum durability (stat `73`). |
| `quantity` | `Option<u16>` | `number (optional)` | Stack count for stackable bases. |
| `gold` | `Option<u32>` | `number (optional)` | Gold pile amount for gold items (`"gld"`). |
| `quest_difficulty` | `Option<i64>` | `number (optional)` | Quest difficulty value (stat `356`) on compact quest items. |
| `sockets` | `Option<u32>` | `number (optional)` | Total socket count when `SOCKETED` flag (`0x800`) is set. |
| `set_mask` | `Option<u8>` | `number (optional)` | 5-bit mask indicating which partial set bonus stat lists follow (quality `5`). |
| `stats` | `Vec<DecodedItemStat>` | `DecodedItemStat[]` | Primary item stat list (unbiased; grouped damage/cold/poison stats expanded and re-grouped automatically). |
| `set_stats` | `Vec<Vec<DecodedItemStat>>` | `DecodedItemStat[][] (optional)` | Partial set bonus stat lists matching set bits in `set_mask`. |
| `runeword_stats` | `Vec<DecodedItemStat>` | `DecodedItemStat[] (optional)` | Runeword bonus stat list when `RUNEWORD` flag is set. |

### Decoded: `DecodedItemStat`

One unbiased item stat entry inside `DecodedItem.stats`, `set_stats`, or `runeword_stats`.

| Field | Rust Type | TypeScript Type | Notes |
| --- | --- | --- | --- |
| `id` | `u16` | `number` | 9-bit `itemstatcost.txt` stat ID (`0..510`; `511` is wire terminator). |
| `param` | `u32` | `number` | Optional stat parameter (`Save Param Bits`), defaults to `0`. |
| `value` | `i64` | `number` | Unbiased stat value (`stored - Save Add`). Re-biased automatically on `Modify`. |

### Decoded: `DecodedItemPosition`

Binary tagged enum (`u8` discriminant: `0 = Ground`, `1 = Stored`).

| Field | Rust Type | TypeScript Type | Notes |
| --- | --- | --- | --- |
| `discriminant` | `u8` | `"ground" | "stored"` | `0` = `Ground { x: u16, y: u16 }`, `1` = `Stored { body_loc: u8, x: u8, y: u8, page: u8 }`. |
| `x, y` | `u16 / u8` | `number` | Ground subtile coordinates (`u16 LE`) or container grid column/row (`u8`). |
| `body_loc, page` | `u8` | `number` | Present when discriminant == `1` (`Stored`): equipped `BodyLoc` and inventory `InvPage`. |

### Decoded: `DecodedQualityData`

Binary tagged enum (`u8` discriminant `0..=8`: `0=Low, 1=Normal, 2=Superior, 3=Magic, 4=Set, 5=Rare, 6=Unique, 7=Crafted, 8=Tempered`).

| Field | Rust Type | TypeScript Type | Notes |
| --- | --- | --- | --- |
| `discriminant` | `u8` | `discriminated union` | `0` Low, `1` Normal, `2` Superior, `3` Magic, `4` Set, `5` Rare, `6` Unique, `7` Crafted, `8` Tempered. |
| `index` | `u8` | `number` | Used by `0` (`Low`) and `2` (`Superior`). |
| `prefix, suffix` | `Option<u16>` | `number (optional)` | Used by `3` (`Magic`) — 11-bit affix IDs. |
| `row` | `Option<u16>` | `number (optional)` | Used by `4` (`Set`) and `6` (`Unique`) — `setitems` / `uniqueitems` file index. |
| `name1, name2, affixes` | `Option<u8>, [Option<u16>; 6]` | `number | (number | null)[]` | Used by `5` (`Rare`), `7` (`Crafted`), and `8` (`Tempered`, `name1`/`name2` only). |

### Decoded: `DecodedNormalData`

Subtype fields flattened into `DecodedQualityData` when `kind == "normal"`.

| Field | Rust Type | TypeScript Type | Notes |
| --- | --- | --- | --- |
| `charm` | `Option<(bool, u16)>` | `[boolean, number] (optional)` | Charm `(is_prefix, affix_id)` when identified charm. |
| `body_part` | `Option<u16>` | `number (optional)` | Monster class ID on monster body-part items. |
| `scroll` | `Option<u8>` | `number (optional)` | Scroll/book suffix byte. |

### Decoded: `DecodedEar`

Player ear metadata attached to `DecodedItem.ear` when `ITEM_FLAG_EAR` (`0x10000`) is set.

| Field | Rust Type | TypeScript Type | Notes |
| --- | --- | --- | --- |
| `class` | `u8` | `number` | Victim character class ID (`0..=7`). |
| `level` | `u8` | `number` | Victim character level. |
| `name` | `String` | `string` | 7-bit ASCII victim character name. |

### Decoded: `DecodedAssignBits`

Host-decoded tail bitstream of S2C `0xAC` (`AssignNpc`).

| Field | Rust Type | TypeScript Type | Notes |
| --- | --- | --- | --- |
| `mode` | `u8` | `number` | 4-bit monster mode (`mode::NEUTRAL`, `mode::DEAD`, etc.). |
| `components` | `Option<[u8; 16]>` | `number[] (optional)` | 16 visual component variant choices sized by `monstats2.txt`. |
| `unique` | `Option<DecodedUniqueInfo>` | `DecodedUniqueInfo (optional)` | Present when the monster carries unique/champion/superunique/minion/hireling flags. |
| `stored_owner` | `Option<u32>` | `number (optional)` | Optional stored owner unit ID. |
| `stats` | `Vec<DecodedSentStat>` | `DecodedSentStat[]` | Monster `SEND_OTHER` stats (e.g. velocity, attack rate, alignment). |
| `padding_bits` | `u32` | `number` | Trailing alignment padding bits preserved across round-trips. |

### Decoded: `DecodedUniqueInfo`

Unique/champion/superunique monster metadata inside `DecodedAssignBits.unique`.

| Field | Rust Type | TypeScript Type | Notes |
| --- | --- | --- | --- |
| `champion, unique, superunique, minion, ghostly` | `bool` | `boolean` | Monster rank and ghostly flags. |
| `superunique_id` | `Option<u16>` | `number (optional)` | Row index in `superuniques.txt` when `superunique == true`. |
| `umods` | `Vec<u8>` | `number[]` | List of `monumod.txt` boss modifier IDs. |
| `name_seed` | `u16` | `number` | 16-bit seed driving random unique monster name generation. |
| `hireling_owner` | `Option<u32>` | `number (optional)` | Owner player unit ID for hireling spawns. |

### Decoded: `DecodedSentStat`

One `SEND_OTHER` monster stat inside `DecodedAssignBits.stats`.

| Field | Rust Type | TypeScript Type | Notes |
| --- | --- | --- | --- |
| `stat` | `u16` | `number` | 9-bit `itemstatcost.txt` stat ID. |
| `param` | `u32` | `number` | Optional `Send Param Bits` parameter (defaults to `0`). |
| `value` | `u32` | `number` | Unsigned `Send Bits` wire value. |

### Decoded: `DecodedStateStat`

One stat entry inside S2C `0xA8` (`SetState.decoded_stats`) and `0xAA` (`AddState.decoded_states[].stats`).

| Field | Rust Type | TypeScript Type | Notes |
| --- | --- | --- | --- |
| `stat` | `u16` | `number` | 9-bit `itemstatcost.txt` stat ID. |
| `param` | `u32` | `number` | Optional `Send Param Bits` parameter (defaults to `0`). |
| `value` | `i32` | `number` | Sign-extended wire stat value clamped to `Send Bits`. |

### Decoded: `DecodedUnitState`

One state record inside S2C `0xAA` (`AddState.decoded_states`).

| Field | Rust Type | TypeScript Type | Notes |
| --- | --- | --- | --- |
| `state` | `u8` | `number` | 8-bit `states.txt` state ID (`0x00..=0xFE`; `0xFF` is wire terminator). |
| `stats` | `Option<Vec<DecodedStateStat>>` | `DecodedStateStat[] (optional)` | `None` / omitted when the state carries no stat list; `Some([...])` otherwise. |


## Subsystem: World and Rooms

Game bootstrap, act loading, room add/remove, world objects, warps, portals, waypoints, and automap updates.

| Opcode | Packet Name | Status | Owner | Fields | TS Callback | Rust Callback |
| --- | --- | --- | --- | --- | --- | --- |
| [`0x00`](#s2c-0x00-gameloading) | `GameLoading` (`game_loading`) | `typed` | `direct` | 0 | `onGameLoading` / `onS2CGameLoading` | `on_game_loading` / `on_s2c_game_loading` |
| [`0x01`](#s2c-0x01-gameflags) | `GameFlags` (`game_flags`) | `typed` | `direct` | 4 | `onGameFlags` / `onS2CGameFlags` | `on_game_flags` / `on_s2c_game_flags` |
| [`0x02`](#s2c-0x02-loadsuccessful) | `LoadSuccessful` (`load_successful`) | `typed` | `direct` | 0 | `onLoadSuccessful` / `onS2CLoadSuccessful` | `on_load_successful` / `on_s2c_load_successful` |
| [`0x03`](#s2c-0x03-loadact) | `LoadAct` (`load_act`) | `typed` | `direct` | 4 | `onLoadAct` / `onS2CLoadAct` | `on_load_act` / `on_s2c_load_act` |
| [`0x04`](#s2c-0x04-loadcomplete) | `LoadComplete` (`load_complete`) | `typed` | `direct` | 0 | `onLoadComplete` / `onS2CLoadComplete` | `on_load_complete` / `on_s2c_load_complete` |
| [`0x05`](#s2c-0x05-unloadcomplete) | `UnloadComplete` (`unload_complete`) | `typed` | `direct` | 0 | `onUnloadComplete` / `onS2CUnloadComplete` | `on_unload_complete` / `on_s2c_unload_complete` |
| [`0x06`](#s2c-0x06-gameexitsuccessful) | `GameExitSuccessful` (`game_exit_successful`) | `typed` | `direct` | 0 | `onGameExitSuccessful` / `onS2CGameExitSuccessful` | `on_game_exit_successful` / `on_s2c_game_exit_successful` |
| [`0x07`](#s2c-0x07-roomadd) | `RoomAdd` (`room_add`) | `typed` | `direct` | 3 | `onRoomAdd` / `onS2CRoomAdd` | `on_room_add` / `on_s2c_room_add` |
| [`0x08`](#s2c-0x08-roomremove) | `RoomRemove` (`room_remove`) | `typed` | `direct` | 3 | `onRoomRemove` / `onS2CRoomRemove` | `on_room_remove` / `on_s2c_room_remove` |
| [`0x09`](#s2c-0x09-assignwarp) | `AssignWarp` (`assign_warp`) | `typed` | `direct` | 5 | `onAssignWarp` / `onS2CAssignWarp` | `on_assign_warp` / `on_s2c_assign_warp` |
| [`0x0E`](#s2c-0x0e-objectstate) | `ObjectState` (`object_state`) | `typed` | `cast` | 5 | `onObjectState` / `onS2CObjectState` | `on_object_state` / `on_s2c_object_state` |
| [`0x51`](#s2c-0x51-worldobject) | `WorldObject` (`world_object`) | `typed` | `direct` | 7 | `onWorldObject` / `onS2CWorldObject` | `on_world_object` / `on_s2c_world_object` |
| [`0x53`](#s2c-0x53-acttimer) | `ActTimer` (`act_timer`) | `typed` | `direct` | 3 | `onActTimer` / `onS2CActTimer` | `on_act_timer` / `on_s2c_act_timer` |
| [`0x5F`](#s2c-0x5f-portalflags) | `PortalFlags` (`portal_flags`) | `typed` | `direct` | 1 | `onPortalFlags` / `onS2CPortalFlags` | `on_portal_flags` / `on_s2c_portal_flags` |
| [`0x60`](#s2c-0x60-townportalstate) | `TownPortalState` (`town_portal_state`) | `typed` | `direct` | 3 | `onTownPortalState` / `onS2CTownPortalState` | `on_town_portal_state` / `on_s2c_town_portal_state` |
| [`0x61`](#s2c-0x61-cinematic) | `Cinematic` (`cinematic`) | `typed` | `direct` | 1 | `onCinematic` / `onS2CCinematic` | `on_cinematic` / `on_s2c_cinematic` |
| [`0x63`](#s2c-0x63-waypointmenu) | `WaypointMenu` (`waypoint_menu`) | `typed` | `direct` | 2 | `onWaypointMenu` / `onS2CWaypointMenu` | `on_waypoint_menu` / `on_s2c_waypoint_menu` |
| [`0x82`](#s2c-0x82-portalowner) | `PortalOwner` (`portal_owner`) | `typed` | `direct` | 4 | `onPortalOwner` / `onS2CPortalOwner` | `on_portal_owner` / `on_s2c_portal_owner` |
| [`0x89`](#s2c-0x89-uniqueevent) | `UniqueEvent` (`unique_event`) | `typed` | `direct` | 1 | `onUniqueEvent` / `onS2CUniqueEvent` | `on_unique_event` / `on_s2c_unique_event` |
| [`0x90`](#s2c-0x90-partyautomap) | `PartyAutomap` (`party_automap`) | `typed` | `direct` | 3 | `onPartyAutomap` / `onS2CPartyAutomap` | `on_party_automap` / `on_s2c_party_automap` |

### S2C 0x00: GameLoading

- **Opcode:** `0x00` (`0`) | **Snake name:** `game_loading` | **Status:** `typed` | **Owner:** `direct`
- **Rust SDK (`d2r-mod-sdk`):** struct `s2c::GameLoading` | callback `on_game_loading` / `on_s2c_game_loading` | helper `send_game_loading` / `send_s2c_game_loading`
- **TypeScript SDK:** type `S2CGameLoading` | callback `onGameLoading` / `onS2CGameLoading` | helper `sendGameLoading` / `sendS2CGameLoading`

*No payload fields (3-byte binary header only).*

```text
[0] abi_ver: u8 = 1 | [1] dir: u8 = 1 (S2C) | [2] opcode: u8 = 0x00
Total size: 3 bytes (header only)
```

### S2C 0x01: GameFlags

- **Opcode:** `0x01` (`1`) | **Snake name:** `game_flags` | **Status:** `typed` | **Owner:** `direct`
- **Rust SDK (`d2r-mod-sdk`):** struct `s2c::GameFlags` | callback `on_game_flags` / `on_s2c_game_flags` | helper `send_game_flags` / `send_s2c_game_flags`
- **TypeScript SDK:** type `S2CGameFlags` | callback `onGameFlags` / `onS2CGameFlags` | helper `sendGameFlags` / `sendS2CGameFlags`

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `difficulty` | `u8` | `number` |
| `arena_flags` | `u32` | `number` |
| `expansion` | `u8` | `number` |
| `ladder` | `u8` | `number` |

```text
[0] abi_ver: u8 = 1 | [1] dir: u8 = 1 (S2C) | [2] opcode: u8 = 0x01
  [3] difficulty: u8
  [4..8] arena_flags: u32 LE
  [8] expansion: u8
  [9] ladder: u8
Total size: 10 bytes (fixed little-endian)
```

### S2C 0x02: LoadSuccessful

- **Opcode:** `0x02` (`2`) | **Snake name:** `load_successful` | **Status:** `typed` | **Owner:** `direct`
- **Rust SDK (`d2r-mod-sdk`):** struct `s2c::LoadSuccessful` | callback `on_load_successful` / `on_s2c_load_successful` | helper `send_load_successful` / `send_s2c_load_successful`
- **TypeScript SDK:** type `S2CLoadSuccessful` | callback `onLoadSuccessful` / `onS2CLoadSuccessful` | helper `sendLoadSuccessful` / `sendS2CLoadSuccessful`

*No payload fields (3-byte binary header only).*

```text
[0] abi_ver: u8 = 1 | [1] dir: u8 = 1 (S2C) | [2] opcode: u8 = 0x02
Total size: 3 bytes (header only)
```

### S2C 0x03: LoadAct

- **Opcode:** `0x03` (`3`) | **Snake name:** `load_act` | **Status:** `typed` | **Owner:** `direct`
- **Rust SDK (`d2r-mod-sdk`):** struct `s2c::LoadAct` | callback `on_load_act` / `on_s2c_load_act` | helper `send_load_act` / `send_s2c_load_act`
- **TypeScript SDK:** type `S2CLoadAct` | callback `onLoadAct` / `onS2CLoadAct` | helper `sendLoadAct` / `sendS2CLoadAct`

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `act` | `u8` | `number` |
| `game_seed` | `u32` | `number` |
| `town_area` | `u16` | `number` |
| `object_seed` | `u32` | `number` |

```text
[0] abi_ver: u8 = 1 | [1] dir: u8 = 1 (S2C) | [2] opcode: u8 = 0x03
  [3] act: u8
  [4..8] game_seed: u32 LE
  [8..10] town_area: u16 LE
  [10..14] object_seed: u32 LE
Total size: 14 bytes (fixed little-endian)
```

### S2C 0x04: LoadComplete

- **Opcode:** `0x04` (`4`) | **Snake name:** `load_complete` | **Status:** `typed` | **Owner:** `direct`
- **Rust SDK (`d2r-mod-sdk`):** struct `s2c::LoadComplete` | callback `on_load_complete` / `on_s2c_load_complete` | helper `send_load_complete` / `send_s2c_load_complete`
- **TypeScript SDK:** type `S2CLoadComplete` | callback `onLoadComplete` / `onS2CLoadComplete` | helper `sendLoadComplete` / `sendS2CLoadComplete`

*No payload fields (3-byte binary header only).*

```text
[0] abi_ver: u8 = 1 | [1] dir: u8 = 1 (S2C) | [2] opcode: u8 = 0x04
Total size: 3 bytes (header only)
```

### S2C 0x05: UnloadComplete

- **Opcode:** `0x05` (`5`) | **Snake name:** `unload_complete` | **Status:** `typed` | **Owner:** `direct`
- **Rust SDK (`d2r-mod-sdk`):** struct `s2c::UnloadComplete` | callback `on_unload_complete` / `on_s2c_unload_complete` | helper `send_unload_complete` / `send_s2c_unload_complete`
- **TypeScript SDK:** type `S2CUnloadComplete` | callback `onUnloadComplete` / `onS2CUnloadComplete` | helper `sendUnloadComplete` / `sendS2CUnloadComplete`

*No payload fields (3-byte binary header only).*

```text
[0] abi_ver: u8 = 1 | [1] dir: u8 = 1 (S2C) | [2] opcode: u8 = 0x05
Total size: 3 bytes (header only)
```

### S2C 0x06: GameExitSuccessful

- **Opcode:** `0x06` (`6`) | **Snake name:** `game_exit_successful` | **Status:** `typed` | **Owner:** `direct`
- **Rust SDK (`d2r-mod-sdk`):** struct `s2c::GameExitSuccessful` | callback `on_game_exit_successful` / `on_s2c_game_exit_successful` | helper `send_game_exit_successful` / `send_s2c_game_exit_successful`
- **TypeScript SDK:** type `S2CGameExitSuccessful` | callback `onGameExitSuccessful` / `onS2CGameExitSuccessful` | helper `sendGameExitSuccessful` / `sendS2CGameExitSuccessful`

*No payload fields (3-byte binary header only).*

```text
[0] abi_ver: u8 = 1 | [1] dir: u8 = 1 (S2C) | [2] opcode: u8 = 0x06
Total size: 3 bytes (header only)
```

### S2C 0x07: RoomAdd

- **Opcode:** `0x07` (`7`) | **Snake name:** `room_add` | **Status:** `typed` | **Owner:** `direct`
- **Rust SDK (`d2r-mod-sdk`):** struct `s2c::RoomAdd` | callback `on_room_add` / `on_s2c_room_add` | helper `send_room_add` / `send_s2c_room_add`
- **TypeScript SDK:** type `S2CRoomAdd` | callback `onRoomAdd` / `onS2CRoomAdd` | helper `sendRoomAdd` / `sendS2CRoomAdd`
- **Catalogue note:** Automap room reveal (MephisTools MAPREVEAL).

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `x` | `u16` | `number` |
| `y` | `u16` | `number` |
| `area` | `u8` | `number` |

```text
[0] abi_ver: u8 = 1 | [1] dir: u8 = 1 (S2C) | [2] opcode: u8 = 0x07
  [3..5] x: u16 LE
  [5..7] y: u16 LE
  [7] area: u8
Total size: 8 bytes (fixed little-endian)
```

### S2C 0x08: RoomRemove

- **Opcode:** `0x08` (`8`) | **Snake name:** `room_remove` | **Status:** `typed` | **Owner:** `direct`
- **Rust SDK (`d2r-mod-sdk`):** struct `s2c::RoomRemove` | callback `on_room_remove` / `on_s2c_room_remove` | helper `send_room_remove` / `send_s2c_room_remove`
- **TypeScript SDK:** type `S2CRoomRemove` | callback `onRoomRemove` / `onS2CRoomRemove` | helper `sendRoomRemove` / `sendS2CRoomRemove`
- **Catalogue note:** The 6-byte width places the area at 0x05, as in 0x07.

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `x` | `u16` | `number` |
| `y` | `u16` | `number` |
| `area` | `u8` | `number` |

```text
[0] abi_ver: u8 = 1 | [1] dir: u8 = 1 (S2C) | [2] opcode: u8 = 0x08
  [3..5] x: u16 LE
  [5..7] y: u16 LE
  [7] area: u8
Total size: 8 bytes (fixed little-endian)
```

### S2C 0x09: AssignWarp

- **Opcode:** `0x09` (`9`) | **Snake name:** `assign_warp` | **Status:** `typed` | **Owner:** `direct`
- **Rust SDK (`d2r-mod-sdk`):** struct `s2c::AssignWarp` | callback `on_assign_warp` / `on_s2c_assign_warp` | helper `send_assign_warp` / `send_s2c_assign_warp`
- **TypeScript SDK:** type `S2CAssignWarp` | callback `onAssignWarp` / `onS2CAssignWarp` | helper `sendAssignWarp` / `sendS2CAssignWarp`
- **Catalogue note:** Level warp tile (MephisTools ASSIGNLVLWARP).

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `unit_type` | `u8` | `number` |
| `unit_id` | `u32` | `number` |
| `class_id` | `u8` | `number` |
| `x` | `u16` | `number` |
| `y` | `u16` | `number` |

```text
[0] abi_ver: u8 = 1 | [1] dir: u8 = 1 (S2C) | [2] opcode: u8 = 0x09
  [3] unit_type: u8
  [4..8] unit_id: u32 LE
  [8] class_id: u8
  [9..11] x: u16 LE
  [11..13] y: u16 LE
Total size: 13 bytes (fixed little-endian)
```

### S2C 0x0E: ObjectState

- **Opcode:** `0x0E` (`14`) | **Snake name:** `object_state` | **Status:** `typed` | **Owner:** `cast`
- **Rust SDK (`d2r-mod-sdk`):** struct `s2c::ObjectState` | callback `on_object_state` / `on_s2c_object_state` | helper `send_object_state` / `send_s2c_object_state`
- **TypeScript SDK:** type `S2CObjectState` | callback `onObjectState` / `onS2CObjectState` | helper `sendObjectState` / `sendS2CObjectState`
- **Catalogue note:** `targetable` is the boolean `(unit flags >> 1) & 1` (0 or 1), not the masked value 2. The mode is the 16-bit anim mode, zero-extended.

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `unit_type` | `u8` | `number` |
| `unit_id` | `u32` | `number` |
| `message` | `u8` | `number` |
| `targetable` | `u8` | `number` |
| `anim_mode` | `u32` | `number` |

```text
[0] abi_ver: u8 = 1 | [1] dir: u8 = 1 (S2C) | [2] opcode: u8 = 0x0E
  [3] unit_type: u8
  [4..8] unit_id: u32 LE
  [8] message: u8
  [9] targetable: u8
  [10..14] anim_mode: u32 LE
Total size: 14 bytes (fixed little-endian)
```

### S2C 0x51: WorldObject

- **Opcode:** `0x51` (`81`) | **Snake name:** `world_object` | **Status:** `typed` | **Owner:** `direct`
- **Rust SDK (`d2r-mod-sdk`):** struct `s2c::WorldObject` | callback `on_world_object` / `on_s2c_world_object` | helper `send_world_object` / `send_s2c_world_object`
- **TypeScript SDK:** type `S2CWorldObject` | callback `onWorldObject` / `onS2CWorldObject` | helper `sendWorldObject` / `sendS2CWorldObject`

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `unit_type` | `u8` | `number` |
| `unit_id` | `u32` | `number` |
| `object` | `u16` | `number` |
| `x` | `u16` | `number` |
| `y` | `u16` | `number` |
| `object_param` | `u8` | `number` |
| `interact_type` | `u8` | `number` |

```text
[0] abi_ver: u8 = 1 | [1] dir: u8 = 1 (S2C) | [2] opcode: u8 = 0x51
  [3] unit_type: u8
  [4..8] unit_id: u32 LE
  [8..10] object: u16 LE
  [10..12] x: u16 LE
  [12..14] y: u16 LE
  [14] object_param: u8
  [15] interact_type: u8
Total size: 16 bytes (fixed little-endian)
```

### S2C 0x53: ActTimer

- **Opcode:** `0x53` (`83`) | **Snake name:** `act_timer` | **Status:** `typed` | **Owner:** `direct`
- **Rust SDK (`d2r-mod-sdk`):** struct `s2c::ActTimer` | callback `on_act_timer` / `on_s2c_act_timer` | helper `send_act_timer` / `send_s2c_act_timer`
- **TypeScript SDK:** type `S2CActTimer` | callback `onActTimer` / `onS2CActTimer` | helper `sendActTimer` / `sendS2CActTimer`
- **Catalogue note:** Sent by the A2Q3 quest.

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `index` | `i32` | `number` |
| `ticks` | `i32` | `number` |
| `eclipse` | `u8` | `number` |

```text
[0] abi_ver: u8 = 1 | [1] dir: u8 = 1 (S2C) | [2] opcode: u8 = 0x53
  [3..7] index: i32 LE
  [7..11] ticks: i32 LE
  [11] eclipse: u8
Total size: 12 bytes (fixed little-endian)
```

### S2C 0x5F: PortalFlags

- **Opcode:** `0x5F` (`95`) | **Snake name:** `portal_flags` | **Status:** `typed` | **Owner:** `direct`
- **Rust SDK (`d2r-mod-sdk`):** struct `s2c::PortalFlags` | callback `on_portal_flags` / `on_s2c_portal_flags` | helper `send_portal_flags` / `send_s2c_portal_flags`
- **TypeScript SDK:** type `S2CPortalFlags` | callback `onPortalFlags` / `onS2CPortalFlags` | helper `sendPortalFlags` / `sendS2CPortalFlags`

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `flags` | `u32` | `number` |

```text
[0] abi_ver: u8 = 1 | [1] dir: u8 = 1 (S2C) | [2] opcode: u8 = 0x5F
  [3..7] flags: u32 LE
Total size: 7 bytes (fixed little-endian)
```

### S2C 0x60: TownPortalState

- **Opcode:** `0x60` (`96`) | **Snake name:** `town_portal_state` | **Status:** `typed` | **Owner:** `direct`
- **Rust SDK (`d2r-mod-sdk`):** struct `s2c::TownPortalState` | callback `on_town_portal_state` / `on_s2c_town_portal_state` | helper `send_town_portal_state` / `send_s2c_town_portal_state`
- **TypeScript SDK:** type `S2CTownPortalState` | callback `onTownPortalState` / `onS2CTownPortalState` | helper `sendTownPortalState` / `sendS2CTownPortalState`

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `flags` | `u8` | `number` |
| `area` | `u8` | `number` |
| `unit_id` | `u32` | `number` |

```text
[0] abi_ver: u8 = 1 | [1] dir: u8 = 1 (S2C) | [2] opcode: u8 = 0x60
  [3] flags: u8
  [4] area: u8
  [5..9] unit_id: u32 LE
Total size: 9 bytes (fixed little-endian)
```

### S2C 0x61: Cinematic

- **Opcode:** `0x61` (`97`) | **Snake name:** `cinematic` | **Status:** `typed` | **Owner:** `direct`
- **Rust SDK (`d2r-mod-sdk`):** struct `s2c::Cinematic` | callback `on_cinematic` / `on_s2c_cinematic` | helper `send_cinematic` / `send_s2c_cinematic`
- **TypeScript SDK:** type `S2CCinematic` | callback `onCinematic` / `onS2CCinematic` | helper `sendCinematic` / `sendS2CCinematic`

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `cinematic` | `u8` | `number` |

```text
[0] abi_ver: u8 = 1 | [1] dir: u8 = 1 (S2C) | [2] opcode: u8 = 0x61
  [3] cinematic: u8
Total size: 4 bytes (fixed little-endian)
```

### S2C 0x63: WaypointMenu

- **Opcode:** `0x63` (`99`) | **Snake name:** `waypoint_menu` | **Status:** `typed` | **Owner:** `direct`
- **Rust SDK (`d2r-mod-sdk`):** struct `s2c::WaypointMenu` | callback `on_waypoint_menu` / `on_s2c_waypoint_menu` | helper `send_waypoint_menu` / `send_s2c_waypoint_menu`
- **TypeScript SDK:** type `S2CWaypointMenu` | callback `onWaypointMenu` / `onS2CWaypointMenu` | helper `sendWaypointMenu` / `sendS2CWaypointMenu`

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `unit_id` | `u32` | `number` |
| `data` | `Vec<u16>` | `number[]` |

```text
[0] abi_ver: u8 = 1 | [1] dir: u8 = 1 (S2C) | [2] opcode: u8 = 0x63
  [3..7] unit_id: u32 LE
  [7+] data: u16 LE count + u16[]
Total size: variable-length little-endian (header + fields above)
```

### S2C 0x82: PortalOwner

- **Opcode:** `0x82` (`130`) | **Snake name:** `portal_owner` | **Status:** `typed` | **Owner:** `direct`
- **Rust SDK (`d2r-mod-sdk`):** struct `s2c::PortalOwner` | callback `on_portal_owner` / `on_s2c_portal_owner` | helper `send_portal_owner` / `send_s2c_portal_owner`
- **TypeScript SDK:** type `S2CPortalOwner` | callback `onPortalOwner` / `onS2CPortalOwner` | helper `sendPortalOwner` / `sendS2CPortalOwner`

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `owner_id` | `u32` | `number` |
| `owner_name` | `Vec<u8>` | `number[]` |
| `portal_id` | `u32` | `number` |
| `target_portal_id` | `u32` | `number` |

```text
[0] abi_ver: u8 = 1 | [1] dir: u8 = 1 (S2C) | [2] opcode: u8 = 0x82
  [3..7] owner_id: u32 LE
  [7+] owner_name: u16 LE len + bytes
  [var] portal_id: u32 LE
  [var] target_portal_id: u32 LE
Total size: variable-length little-endian (header + fields above)
```

### S2C 0x89: UniqueEvent

- **Opcode:** `0x89` (`137`) | **Snake name:** `unique_event` | **Status:** `typed` | **Owner:** `direct`
- **Rust SDK (`d2r-mod-sdk`):** struct `s2c::UniqueEvent` | callback `on_unique_event` / `on_s2c_unique_event` | helper `send_unique_event` / `send_s2c_unique_event`
- **TypeScript SDK:** type `S2CUniqueEvent` | callback `onUniqueEvent` / `onS2CUniqueEvent` | helper `sendUniqueEvent` / `sendS2CUniqueEvent`

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `event` | `u8` | `number` |

```text
[0] abi_ver: u8 = 1 | [1] dir: u8 = 1 (S2C) | [2] opcode: u8 = 0x89
  [3] event: u8
Total size: 4 bytes (fixed little-endian)
```

### S2C 0x90: PartyAutomap

- **Opcode:** `0x90` (`144`) | **Snake name:** `party_automap` | **Status:** `typed` | **Owner:** `direct`
- **Rust SDK (`d2r-mod-sdk`):** struct `s2c::PartyAutomap` | callback `on_party_automap` / `on_s2c_party_automap` | helper `send_party_automap` / `send_s2c_party_automap`
- **TypeScript SDK:** type `S2CPartyAutomap` | callback `onPartyAutomap` / `onS2CPartyAutomap` | helper `sendPartyAutomap` / `sendS2CPartyAutomap`

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `unit_id` | `u32` | `number` |
| `x` | `u32` | `number` |
| `y` | `u32` | `number` |

```text
[0] abi_ver: u8 = 1 | [1] dir: u8 = 1 (S2C) | [2] opcode: u8 = 0x90
  [3..7] unit_id: u32 LE
  [7..11] x: u32 LE
  [11..15] y: u32 LE
Total size: 15 bytes (fixed little-endian)
```


## Subsystem: Monsters and Units

Unit spawns/removals, movement, NPC state/actions, corpses, pets, mercenaries, and monster precaching.

| Opcode | Packet Name | Status | Owner | Fields | TS Callback | Rust Callback |
| --- | --- | --- | --- | --- | --- | --- |
| [`0x0A`](#s2c-0x0a-removeunit) | `RemoveUnit` (`remove_unit`) | `typed` | `direct` | 2 | `onRemoveUnit` / `onS2CRemoveUnit` | `on_remove_unit` / `on_s2c_remove_unit` |
| [`0x0F`](#s2c-0x0f-playermove) | `PlayerMove` (`player_move`) | `typed` | `direct` | 8 | `onPlayerMove` / `onS2CPlayerMove` | `on_player_move` / `on_s2c_player_move` |
| [`0x15`](#s2c-0x15-reassign) | `Reassign` (`reassign`) | `typed` | `direct` | 5 | `onReassign` / `onS2CReassign` | `on_reassign` / `on_s2c_reassign` |
| [`0x16`](#s2c-0x16-unitpositions) | `UnitPositions` (`unit_positions`) | `typed` | `motion` | 2 | `onUnitPositions` / `onS2CUnitPositions` | `on_unit_positions` / `on_s2c_unit_positions` |
| [`0x2C`](#s2c-0x2c-playsound) | `PlaySound` (`play_sound`) | `typed` | `direct` | 3 | `onPlaySound` / `onS2CPlaySound` | `on_play_sound` / `on_s2c_play_sound` |
| [`0x47`](#s2c-0x47-relator1) | `Relator1` (`relator_1`) | `typed` | `direct` | 4 | `onRelator1` / `onS2CRelator1` | `on_relator_1` / `on_s2c_relator_1` |
| [`0x48`](#s2c-0x48-relator2) | `Relator2` (`relator_2`) | `typed` | `direct` | 4 | `onRelator2` / `onS2CRelator2` | `on_relator_2` / `on_s2c_relator_2` |
| [`0x57`](#s2c-0x57-monsterkind) | `MonsterKind` (`monster_kind`) | `typed` | `direct` | 5 | `onMonsterKind` / `onS2CMonsterKind` | `on_monster_kind` / `on_s2c_monster_kind` |
| [`0x58`](#s2c-0x58-unitactionresult) | `UnitActionResult` (`unit_action_result`) | `typed` | `direct` | 3 | `onUnitActionResult` / `onS2CUnitActionResult` | `on_unit_action_result` / `on_s2c_unit_action_result` |
| [`0x59`](#s2c-0x59-createplayer) | `CreatePlayer` (`create_player`) | `typed` | `direct` | 5 | `onCreatePlayer` / `onS2CCreatePlayer` | `on_create_player` / `on_s2c_create_player` |
| [`0x67`](#s2c-0x67-npcmove) | `NpcMove` (`npc_move`) | `typed` | `direct` | 9 | `onNpcMove` / `onS2CNpcMove` | `on_npc_move` / `on_s2c_npc_move` |
| [`0x68`](#s2c-0x68-npcmovetotarget) | `NpcMoveToTarget` (`npc_move_to_target`) | `typed` | `direct` | 11 | `onNpcMoveToTarget` / `onS2CNpcMoveToTarget` | `on_npc_move_to_target` / `on_s2c_npc_move_to_target` |
| [`0x69`](#s2c-0x69-npcstate) | `NpcState` (`npc_state`) | `typed` | `direct` | 6 | `onNpcState` / `onS2CNpcState` | `on_npc_state` / `on_s2c_npc_state` |
| [`0x6A`](#s2c-0x6a-npcattarget) | `NpcAtTarget` (`npc_at_target`) | `typed` | `direct` | 5 | `onNpcAtTarget` / `onS2CNpcAtTarget` | `on_npc_at_target` / `on_s2c_npc_at_target` |
| [`0x6B`](#s2c-0x6b-npcaction) | `NpcAction` (`npc_action`) | `typed` | `direct` | 8 | `onNpcAction` / `onS2CNpcAction` | `on_npc_action` / `on_s2c_npc_action` |
| [`0x6C`](#s2c-0x6c-npcattack) | `NpcAttack` (`npc_attack`) | `typed` | `direct` | 7 | `onNpcAttack` / `onS2CNpcAttack` | `on_npc_attack` / `on_s2c_npc_attack` |
| [`0x6D`](#s2c-0x6d-npcstop) | `NpcStop` (`npc_stop`) | `typed` | `direct` | 4 | `onNpcStop` / `onS2CNpcStop` | `on_npc_stop` / `on_s2c_npc_stop` |
| [`0x74`](#s2c-0x74-playercorpse) | `PlayerCorpse` (`player_corpse`) | `typed` | `motion` | 3 | `onPlayerCorpse` / `onS2CPlayerCorpse` | `on_player_corpse` / `on_s2c_player_corpse` |
| [`0x76`](#s2c-0x76-playerinproximity) | `PlayerInProximity` (`player_in_proximity`) | `typed` | `direct` | 2 | `onPlayerInProximity` / `onS2CPlayerInProximity` | `on_player_in_proximity` / `on_s2c_player_in_proximity` |
| [`0x7A`](#s2c-0x7a-petupdate) | `PetUpdate` (`pet_update`) | `typed` | `direct` | 5 | `onPetUpdate` / `onS2CPetUpdate` | `on_pet_update` / `on_s2c_pet_update` |
| [`0x7E`](#s2c-0x7e-loadmonstercofs) | `LoadMonsterCofs` (`load_monster_cofs`) | `typed` | `direct` | 1 | `onLoadMonsterCofs` / `onS2CLoadMonsterCofs` | `on_load_monster_cofs` / `on_s2c_load_monster_cofs` |
| [`0x81`](#s2c-0x81-assignmerc) | `AssignMerc` (`assign_merc`) | `typed` | `direct` | 6 | `onAssignMerc` / `onS2CAssignMerc` | `on_assign_merc` / `on_s2c_assign_merc` |
| [`0x8E`](#s2c-0x8e-corpseassign) | `CorpseAssign` (`corpse_assign`) | `typed` | `motion` | 3 | `onCorpseAssign` / `onS2CCorpseAssign` | `on_corpse_assign` / `on_s2c_corpse_assign` |
| [`0x96`](#s2c-0x96-walkverify) | `WalkVerify` (`walk_verify`) | `typed` | `direct` | 6 | `onWalkVerify` / `onS2CWalkVerify` | `on_walk_verify` / `on_s2c_walk_verify` |
| [`0x98`](#s2c-0x98-minionspawn) | `MinionSpawn` (`minion_spawn`) | `typed` | `direct` | 2 | `onMinionSpawn` / `onS2CMinionSpawn` | `on_minion_spawn` / `on_s2c_minion_spawn` |
| [`0x9E`](#s2c-0x9e-mercstatbyte) | `MercStatByte` (`merc_stat_byte`) | `typed` | `direct` | 3 | `onMercStatByte` / `onS2CMercStatByte` | `on_merc_stat_byte` / `on_s2c_merc_stat_byte` |
| [`0x9F`](#s2c-0x9f-mercstatword) | `MercStatWord` (`merc_stat_word`) | `typed` | `direct` | 3 | `onMercStatWord` / `onS2CMercStatWord` | `on_merc_stat_word` / `on_s2c_merc_stat_word` |
| [`0xA0`](#s2c-0xa0-mercstatdword) | `MercStatDword` (`merc_stat_dword`) | `typed` | `direct` | 3 | `onMercStatDword` / `onS2CMercStatDword` | `on_merc_stat_dword` / `on_s2c_merc_stat_dword` |
| [`0xA1`](#s2c-0xa1-mercaddexpbyte) | `MercAddExpByte` (`merc_add_exp_byte`) | `typed` | `direct` | 3 | `onMercAddExpByte` / `onS2CMercAddExpByte` | `on_merc_add_exp_byte` / `on_s2c_merc_add_exp_byte` |
| [`0xA2`](#s2c-0xa2-mercaddexpword) | `MercAddExpWord` (`merc_add_exp_word`) | `typed` | `direct` | 3 | `onMercAddExpWord` / `onS2CMercAddExpWord` | `on_merc_add_exp_word` / `on_s2c_merc_add_exp_word` |
| [`0xA4`](#s2c-0xa4-monsterprecache) | `MonsterPrecache` (`monster_precache`) | `typed` | `direct` | 1 | `onMonsterPrecache` / `onS2CMonsterPrecache` | `on_monster_precache` / `on_s2c_monster_precache` |
| [`0xAC`](#s2c-0xac-assignnpc) | `AssignNpc` (`assign_npc`) | `typed` | `direct` | 7 | `onAssignNpc` / `onS2CAssignNpc` | `on_assign_npc` / `on_s2c_assign_npc` |

### S2C 0x0A: RemoveUnit

- **Opcode:** `0x0A` (`10`) | **Snake name:** `remove_unit` | **Status:** `typed` | **Owner:** `direct`
- **Rust SDK (`d2r-mod-sdk`):** struct `s2c::RemoveUnit` | callback `on_remove_unit` / `on_s2c_remove_unit` | helper `send_remove_unit` / `send_s2c_remove_unit`
- **TypeScript SDK:** type `S2CRemoveUnit` | callback `onRemoveUnit` / `onS2CRemoveUnit` | helper `sendRemoveUnit` / `sendS2CRemoveUnit`

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `unit_type` | `u8` | `number` |
| `unit_id` | `u32` | `number` |

```text
[0] abi_ver: u8 = 1 | [1] dir: u8 = 1 (S2C) | [2] opcode: u8 = 0x0A
  [3] unit_type: u8
  [4..8] unit_id: u32 LE
Total size: 8 bytes (fixed little-endian)
```

### S2C 0x0F: PlayerMove

- **Opcode:** `0x0F` (`15`) | **Snake name:** `player_move` | **Status:** `typed` | **Owner:** `direct`
- **Rust SDK (`d2r-mod-sdk`):** struct `s2c::PlayerMove` | callback `on_player_move` / `on_s2c_player_move` | helper `send_player_move` / `send_s2c_player_move`
- **TypeScript SDK:** type `S2CPlayerMove` | callback `onPlayerMove` / `onS2CPlayerMove` | helper `sendPlayerMove` / `sendS2CPlayerMove`

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `unit_type` | `u8` | `number` |
| `unit_id` | `u32` | `number` |
| `flags` | `u8` | `number` |
| `target_x` | `u16` | `number` |
| `target_y` | `u16` | `number` |
| `hit_class` | `u8` | `number` |
| `x` | `u16` | `number` |
| `y` | `u16` | `number` |

```text
[0] abi_ver: u8 = 1 | [1] dir: u8 = 1 (S2C) | [2] opcode: u8 = 0x0F
  [3] unit_type: u8
  [4..8] unit_id: u32 LE
  [8] flags: u8
  [9..11] target_x: u16 LE
  [11..13] target_y: u16 LE
  [13] hit_class: u8
  [14..16] x: u16 LE
  [16..18] y: u16 LE
Total size: 18 bytes (fixed little-endian)
```

### S2C 0x15: Reassign

- **Opcode:** `0x15` (`21`) | **Snake name:** `reassign` | **Status:** `typed` | **Owner:** `direct`
- **Rust SDK (`d2r-mod-sdk`):** struct `s2c::Reassign` | callback `on_reassign` / `on_s2c_reassign` | helper `send_reassign` / `send_s2c_reassign`
- **TypeScript SDK:** type `S2CReassign` | callback `onReassign` / `onS2CReassign` | helper `sendReassign` / `sendS2CReassign`

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `unit_type` | `u8` | `number` |
| `unit_id` | `u32` | `number` |
| `x` | `u16` | `number` |
| `y` | `u16` | `number` |
| `reassign` | `u8` | `number` |

```text
[0] abi_ver: u8 = 1 | [1] dir: u8 = 1 (S2C) | [2] opcode: u8 = 0x15
  [3] unit_type: u8
  [4..8] unit_id: u32 LE
  [8..10] x: u16 LE
  [10..12] y: u16 LE
  [12] reassign: u8
Total size: 13 bytes (fixed little-endian)
```

### S2C 0x16: UnitPositions

- **Opcode:** `0x16` (`22`) | **Snake name:** `unit_positions` | **Status:** `typed` | **Owner:** `motion`
- **Rust SDK (`d2r-mod-sdk`):** struct `s2c::UnitPositions` | callback `on_unit_positions` / `on_s2c_unit_positions` | helper `send_unit_positions` / `send_s2c_unit_positions`
- **TypeScript SDK:** type `S2CUnitPositions` | callback `onUnitPositions` / `onS2CUnitPositions` | helper `sendUnitPositions` / `sendS2CUnitPositions`
- **Catalogue note:** The server's size counts one record more than it writes ; `trailing` is that unused record. Sent only when the server's registry value `Diablo II\PlayerPos` was non-zero at startup.

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `units` | `Vec<UnitPosition>` | `UnitPosition[]` |
| `trailing` | `Vec<u8>` | `number[]` |

```text
[0] abi_ver: u8 = 1 | [1] dir: u8 = 1 (S2C) | [2] opcode: u8 = 0x16
  [3+] units: u16 LE count + UnitPosition[]
  [var] trailing: u16 LE len + bytes
Total size: variable-length little-endian (header + fields above)
```

### S2C 0x2C: PlaySound

- **Opcode:** `0x2C` (`44`) | **Snake name:** `play_sound` | **Status:** `typed` | **Owner:** `direct`
- **Rust SDK (`d2r-mod-sdk`):** struct `s2c::PlaySound` | callback `on_play_sound` / `on_s2c_play_sound` | helper `send_play_sound` / `send_s2c_play_sound`
- **TypeScript SDK:** type `S2CPlaySound` | callback `onPlaySound` / `onS2CPlaySound` | helper `sendPlaySound` / `sendS2CPlaySound`

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `unit_type` | `u8` | `number` |
| `unit_id` | `u32` | `number` |
| `sound` | `u16` | `number` |

```text
[0] abi_ver: u8 = 1 | [1] dir: u8 = 1 (S2C) | [2] opcode: u8 = 0x2C
  [3] unit_type: u8
  [4..8] unit_id: u32 LE
  [8..10] sound: u16 LE
Total size: 10 bytes (fixed little-endian)
```

### S2C 0x47: Relator1

- **Opcode:** `0x47` (`71`) | **Snake name:** `relator_1` | **Status:** `typed` | **Owner:** `direct`
- **Rust SDK (`d2r-mod-sdk`):** struct `s2c::Relator1` | callback `on_relator_1` / `on_s2c_relator_1` | helper `send_relator_1` / `send_s2c_relator_1`
- **TypeScript SDK:** type `S2CRelator1` | callback `onRelator1` / `onS2CRelator1` | helper `sendRelator1` / `sendS2CRelator1`
- **Catalogue note:** Zero-filled; `unit_type` 6 when there is no unit. The client refreshes the item unit from `unit_type` and `unit_id`.

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `unit_type` | `u8` | `number` |
| `zero_02` | `u8` | `number` |
| `unit_id` | `u32` | `number` |
| `zero_07` | `u32` | `number` |

```text
[0] abi_ver: u8 = 1 | [1] dir: u8 = 1 (S2C) | [2] opcode: u8 = 0x47
  [3] unit_type: u8
  [4] zero_02: u8
  [5..9] unit_id: u32 LE
  [9..13] zero_07: u32 LE
Total size: 13 bytes (fixed little-endian)
```

### S2C 0x48: Relator2

- **Opcode:** `0x48` (`72`) | **Snake name:** `relator_2` | **Status:** `typed` | **Owner:** `direct`
- **Rust SDK (`d2r-mod-sdk`):** struct `s2c::Relator2` | callback `on_relator_2` / `on_s2c_relator_2` | helper `send_relator_2` / `send_s2c_relator_2`
- **TypeScript SDK:** type `S2CRelator2` | callback `onRelator2` / `onS2CRelator2` | helper `sendRelator2` / `sendS2CRelator2`
- **Catalogue note:** As 0x47; byte 0x02 is always 0.

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `unit_type` | `u8` | `number` |
| `zero_02` | `u8` | `number` |
| `unit_id` | `u32` | `number` |
| `zero_07` | `u32` | `number` |

```text
[0] abi_ver: u8 = 1 | [1] dir: u8 = 1 (S2C) | [2] opcode: u8 = 0x48
  [3] unit_type: u8
  [4] zero_02: u8
  [5..9] unit_id: u32 LE
  [9..13] zero_07: u32 LE
Total size: 13 bytes (fixed little-endian)
```

### S2C 0x57: MonsterKind

- **Opcode:** `0x57` (`87`) | **Snake name:** `monster_kind` | **Status:** `typed` | **Owner:** `direct`
- **Rust SDK (`d2r-mod-sdk`):** struct `s2c::MonsterKind` | callback `on_monster_kind` / `on_s2c_monster_kind` | helper `send_monster_kind` / `send_s2c_monster_kind`
- **TypeScript SDK:** type `S2CMonsterKind` | callback `onMonsterKind` / `onS2CMonsterKind` | helper `sendMonsterKind` / `sendS2CMonsterKind`

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `unit_id` | `u32` | `number` |
| `unit_type` | `u8` | `number` |
| `name_seed` | `u16` | `number` |
| `unique_mods` | `Vec<u8>` | `number[]` |
| `champion` | `u16` | `number` |

```text
[0] abi_ver: u8 = 1 | [1] dir: u8 = 1 (S2C) | [2] opcode: u8 = 0x57
  [3..7] unit_id: u32 LE
  [7] unit_type: u8
  [8..10] name_seed: u16 LE
  [10+] unique_mods: u16 LE len + bytes
  [var] champion: u16 LE
Total size: variable-length little-endian (header + fields above)
```

### S2C 0x58: UnitActionResult

- **Opcode:** `0x58` (`88`) | **Snake name:** `unit_action_result` | **Status:** `typed` | **Owner:** `direct`
- **Rust SDK (`d2r-mod-sdk`):** struct `s2c::UnitActionResult` | callback `on_unit_action_result` / `on_s2c_unit_action_result` | helper `send_unit_action_result` / `send_s2c_unit_action_result`
- **TypeScript SDK:** type `S2CUnitActionResult` | callback `onUnitActionResult` / `onS2CUnitActionResult` | helper `sendUnitActionResult` / `sendS2CUnitActionResult`
- **Catalogue note:** Sent for object modes, by A2Q6 and for NPCs. The NPC and A2Q6 frames leave `success` (0x06) unset (any value); object-mode frames set it.

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `unit_id` | `i32` | `number` |
| `action` | `u8` | `number` |
| `success` | `u8` | `number` |

```text
[0] abi_ver: u8 = 1 | [1] dir: u8 = 1 (S2C) | [2] opcode: u8 = 0x58
  [3..7] unit_id: i32 LE
  [7] action: u8
  [8] success: u8
Total size: 9 bytes (fixed little-endian)
```

### S2C 0x59: CreatePlayer

- **Opcode:** `0x59` (`89`) | **Snake name:** `create_player` | **Status:** `typed` | **Owner:** `direct`
- **Rust SDK (`d2r-mod-sdk`):** struct `s2c::CreatePlayer` | callback `on_create_player` / `on_s2c_create_player` | helper `send_create_player` / `send_s2c_create_player`
- **TypeScript SDK:** type `S2CCreatePlayer` | callback `onCreatePlayer` / `onS2CCreatePlayer` | helper `sendCreatePlayer` / `sendS2CCreatePlayer`

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `unit_id` | `u32` | `number` |
| `class_id` | `u8` | `number` |
| `name` | `Vec<u8>` | `number[]` |
| `x` | `u16` | `number` |
| `y` | `u16` | `number` |

```text
[0] abi_ver: u8 = 1 | [1] dir: u8 = 1 (S2C) | [2] opcode: u8 = 0x59
  [3..7] unit_id: u32 LE
  [7] class_id: u8
  [8+] name: u16 LE len + bytes
  [var] x: u16 LE
  [var] y: u16 LE
Total size: variable-length little-endian (header + fields above)
```

### S2C 0x67: NpcMove

- **Opcode:** `0x67` (`103`) | **Snake name:** `npc_move` | **Status:** `typed` | **Owner:** `direct`
- **Rust SDK (`d2r-mod-sdk`):** struct `s2c::NpcMove` | callback `on_npc_move` / `on_s2c_npc_move` | helper `send_npc_move` / `send_s2c_npc_move`
- **TypeScript SDK:** type `S2CNpcMove` | callback `onNpcMove` / `onS2CNpcMove` | helper `sendNpcMove` / `sendS2CNpcMove`

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `unit_id` | `u32` | `number` |
| `message` | `u8` | `number` |
| `x` | `u16` | `number` |
| `y` | `u16` | `number` |
| `life` | `u8` | `number` |
| `hit_class` | `u8` | `number` |
| `path_type` | `u8` | `number` |
| `velocity` | `u16` | `number` |
| `max_distance` | `u8` | `number` |

```text
[0] abi_ver: u8 = 1 | [1] dir: u8 = 1 (S2C) | [2] opcode: u8 = 0x67
  [3..7] unit_id: u32 LE
  [7] message: u8
  [8..10] x: u16 LE
  [10..12] y: u16 LE
  [12] life: u8
  [13] hit_class: u8
  [14] path_type: u8
  [15..17] velocity: u16 LE
  [17] max_distance: u8
Total size: 18 bytes (fixed little-endian)
```

### S2C 0x68: NpcMoveToTarget

- **Opcode:** `0x68` (`104`) | **Snake name:** `npc_move_to_target` | **Status:** `typed` | **Owner:** `direct`
- **Rust SDK (`d2r-mod-sdk`):** struct `s2c::NpcMoveToTarget` | callback `on_npc_move_to_target` / `on_s2c_npc_move_to_target` | helper `send_npc_move_to_target` / `send_s2c_npc_move_to_target`
- **TypeScript SDK:** type `S2CNpcMoveToTarget` | callback `onNpcMoveToTarget` / `onS2CNpcMoveToTarget` | helper `sendNpcMoveToTarget` / `sendS2CNpcMoveToTarget`

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `unit_id` | `u32` | `number` |
| `message` | `u8` | `number` |
| `x` | `u16` | `number` |
| `y` | `u16` | `number` |
| `target_type` | `u8` | `number` |
| `target_id` | `u32` | `number` |
| `life` | `u8` | `number` |
| `hit_class` | `u8` | `number` |
| `path_type` | `u8` | `number` |
| `velocity` | `u16` | `number` |
| `max_distance` | `u8` | `number` |

```text
[0] abi_ver: u8 = 1 | [1] dir: u8 = 1 (S2C) | [2] opcode: u8 = 0x68
  [3..7] unit_id: u32 LE
  [7] message: u8
  [8..10] x: u16 LE
  [10..12] y: u16 LE
  [12] target_type: u8
  [13..17] target_id: u32 LE
  [17] life: u8
  [18] hit_class: u8
  [19] path_type: u8
  [20..22] velocity: u16 LE
  [22] max_distance: u8
Total size: 23 bytes (fixed little-endian)
```

### S2C 0x69: NpcState

- **Opcode:** `0x69` (`105`) | **Snake name:** `npc_state` | **Status:** `typed` | **Owner:** `direct`
- **Rust SDK (`d2r-mod-sdk`):** struct `s2c::NpcState` | callback `on_npc_state` / `on_s2c_npc_state` | helper `send_npc_state` / `send_s2c_npc_state`
- **TypeScript SDK:** type `S2CNpcState` | callback `onNpcState` / `onS2CNpcState` | helper `sendNpcState` / `sendS2CNpcState`

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `unit_id` | `u32` | `number` |
| `message` | `u8` | `number` |
| `x` | `u16` | `number` |
| `y` | `u16` | `number` |
| `life` | `u8` | `number` |
| `hit_class` | `u8` | `number` |

```text
[0] abi_ver: u8 = 1 | [1] dir: u8 = 1 (S2C) | [2] opcode: u8 = 0x69
  [3..7] unit_id: u32 LE
  [7] message: u8
  [8..10] x: u16 LE
  [10..12] y: u16 LE
  [12] life: u8
  [13] hit_class: u8
Total size: 14 bytes (fixed little-endian)
```

### S2C 0x6A: NpcAtTarget

- **Opcode:** `0x6A` (`106`) | **Snake name:** `npc_at_target` | **Status:** `typed` | **Owner:** `direct`
- **Rust SDK (`d2r-mod-sdk`):** struct `s2c::NpcAtTarget` | callback `on_npc_at_target` / `on_s2c_npc_at_target` | helper `send_npc_at_target` / `send_s2c_npc_at_target`
- **TypeScript SDK:** type `S2CNpcAtTarget` | callback `onNpcAtTarget` / `onS2CNpcAtTarget` | helper `sendNpcAtTarget` / `sendS2CNpcAtTarget`
- **Catalogue note:** Mode update of a blocking monster (BL) whose path still has a target unit; without one the server sends 0x69.

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `unit_id` | `u32` | `number` |
| `message` | `u8` | `number` |
| `target_type` | `u8` | `number` |
| `target_id` | `u32` | `number` |
| `direction` | `u8` | `number` |

```text
[0] abi_ver: u8 = 1 | [1] dir: u8 = 1 (S2C) | [2] opcode: u8 = 0x6A
  [3..7] unit_id: u32 LE
  [7] message: u8
  [8] target_type: u8
  [9..13] target_id: u32 LE
  [13] direction: u8
Total size: 14 bytes (fixed little-endian)
```

### S2C 0x6B: NpcAction

- **Opcode:** `0x6B` (`107`) | **Snake name:** `npc_action` | **Status:** `typed` | **Owner:** `direct`
- **Rust SDK (`d2r-mod-sdk`):** struct `s2c::NpcAction` | callback `on_npc_action` / `on_s2c_npc_action` | helper `send_npc_action` / `send_s2c_npc_action`
- **TypeScript SDK:** type `S2CNpcAction` | callback `onNpcAction` / `onS2CNpcAction` | helper `sendNpcAction` / `sendS2CNpcAction`

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `unit_id` | `u32` | `number` |
| `message` | `u8` | `number` |
| `target_x` | `u16` | `number` |
| `target_y` | `u16` | `number` |
| `life` | `u8` | `number` |
| `hit_class` | `u8` | `number` |
| `x` | `u16` | `number` |
| `y` | `u16` | `number` |

```text
[0] abi_ver: u8 = 1 | [1] dir: u8 = 1 (S2C) | [2] opcode: u8 = 0x6B
  [3..7] unit_id: u32 LE
  [7] message: u8
  [8..10] target_x: u16 LE
  [10..12] target_y: u16 LE
  [12] life: u8
  [13] hit_class: u8
  [14..16] x: u16 LE
  [16..18] y: u16 LE
Total size: 18 bytes (fixed little-endian)
```

### S2C 0x6C: NpcAttack

- **Opcode:** `0x6C` (`108`) | **Snake name:** `npc_attack` | **Status:** `typed` | **Owner:** `direct`
- **Rust SDK (`d2r-mod-sdk`):** struct `s2c::NpcAttack` | callback `on_npc_attack` / `on_s2c_npc_attack` | helper `send_npc_attack` / `send_s2c_npc_attack`
- **TypeScript SDK:** type `S2CNpcAttack` | callback `onNpcAttack` / `onS2CNpcAttack` | helper `sendNpcAttack` / `sendS2CNpcAttack`

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `unit_id` | `u32` | `number` |
| `message` | `u8` | `number` |
| `target_type` | `u8` | `number` |
| `target_id` | `u32` | `number` |
| `life` | `u8` | `number` |
| `x` | `u16` | `number` |
| `y` | `u16` | `number` |

```text
[0] abi_ver: u8 = 1 | [1] dir: u8 = 1 (S2C) | [2] opcode: u8 = 0x6C
  [3..7] unit_id: u32 LE
  [7] message: u8
  [8] target_type: u8
  [9..13] target_id: u32 LE
  [13] life: u8
  [14..16] x: u16 LE
  [16..18] y: u16 LE
Total size: 18 bytes (fixed little-endian)
```

### S2C 0x6D: NpcStop

- **Opcode:** `0x6D` (`109`) | **Snake name:** `npc_stop` | **Status:** `typed` | **Owner:** `direct`
- **Rust SDK (`d2r-mod-sdk`):** struct `s2c::NpcStop` | callback `on_npc_stop` / `on_s2c_npc_stop` | helper `send_npc_stop` / `send_s2c_npc_stop`
- **TypeScript SDK:** type `S2CNpcStop` | callback `onNpcStop` / `onS2CNpcStop` | helper `sendNpcStop` / `sendS2CNpcStop`

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `unit_id` | `u32` | `number` |
| `x` | `u16` | `number` |
| `y` | `u16` | `number` |
| `life` | `u8` | `number` |

```text
[0] abi_ver: u8 = 1 | [1] dir: u8 = 1 (S2C) | [2] opcode: u8 = 0x6D
  [3..7] unit_id: u32 LE
  [7..9] x: u16 LE
  [9..11] y: u16 LE
  [11] life: u8
Total size: 12 bytes (fixed little-endian)
```

### S2C 0x74: PlayerCorpse

- **Opcode:** `0x74` (`116`) | **Snake name:** `player_corpse` | **Status:** `typed` | **Owner:** `motion`
- **Rust SDK (`d2r-mod-sdk`):** struct `s2c::PlayerCorpse` | callback `on_player_corpse` / `on_s2c_player_corpse` | helper `send_player_corpse` / `send_s2c_player_corpse`
- **TypeScript SDK:** type `S2CPlayerCorpse` | callback `onPlayerCorpse` / `onS2CPlayerCorpse` | helper `sendPlayerCorpse` / `sendS2CPlayerCorpse`

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `assign` | `u8` | `number` |
| `player_id` | `u32` | `number` |
| `corpse_id` | `u32` | `number` |

```text
[0] abi_ver: u8 = 1 | [1] dir: u8 = 1 (S2C) | [2] opcode: u8 = 0x74
  [3] assign: u8
  [4..8] player_id: u32 LE
  [8..12] corpse_id: u32 LE
Total size: 12 bytes (fixed little-endian)
```

### S2C 0x76: PlayerInProximity

- **Opcode:** `0x76` (`118`) | **Snake name:** `player_in_proximity` | **Status:** `typed` | **Owner:** `direct`
- **Rust SDK (`d2r-mod-sdk`):** struct `s2c::PlayerInProximity` | callback `on_player_in_proximity` / `on_s2c_player_in_proximity` | helper `send_player_in_proximity` / `send_s2c_player_in_proximity`
- **TypeScript SDK:** type `S2CPlayerInProximity` | callback `onPlayerInProximity` / `onS2CPlayerInProximity` | helper `sendPlayerInProximity` / `sendS2CPlayerInProximity`
- **Catalogue note:** The generic 6-byte unit message.

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `unit_type` | `u8` | `number` |
| `unit_id` | `u32` | `number` |

```text
[0] abi_ver: u8 = 1 | [1] dir: u8 = 1 (S2C) | [2] opcode: u8 = 0x76
  [3] unit_type: u8
  [4..8] unit_id: u32 LE
Total size: 8 bytes (fixed little-endian)
```

### S2C 0x7A: PetUpdate

- **Opcode:** `0x7A` (`122`) | **Snake name:** `pet_update` | **Status:** `typed` | **Owner:** `direct`
- **Rust SDK (`d2r-mod-sdk`):** struct `s2c::PetUpdate` | callback `on_pet_update` / `on_s2c_pet_update` | helper `send_pet_update` / `send_s2c_pet_update`
- **TypeScript SDK:** type `S2CPetUpdate` | callback `onPetUpdate` / `onS2CPetUpdate` | helper `sendPetUpdate` / `sendS2CPetUpdate`

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `add` | `u8` | `number` |
| `pet_type` | `u8` | `number` |
| `monstats` | `u16` | `number` |
| `owner_id` | `u32` | `number` |
| `pet_id` | `u32` | `number` |

```text
[0] abi_ver: u8 = 1 | [1] dir: u8 = 1 (S2C) | [2] opcode: u8 = 0x7A
  [3] add: u8
  [4] pet_type: u8
  [5..7] monstats: u16 LE
  [7..11] owner_id: u32 LE
  [11..15] pet_id: u32 LE
Total size: 15 bytes (fixed little-endian)
```

### S2C 0x7E: LoadMonsterCofs

- **Opcode:** `0x7E` (`126`) | **Snake name:** `load_monster_cofs` | **Status:** `typed` | **Owner:** `direct`
- **Rust SDK (`d2r-mod-sdk`):** struct `s2c::LoadMonsterCofs` | callback `on_load_monster_cofs` / `on_s2c_load_monster_cofs` | helper `send_load_monster_cofs` / `send_s2c_load_monster_cofs`
- **TypeScript SDK:** type `S2CLoadMonsterCofs` | callback `onLoadMonsterCofs` / `onS2CLoadMonsterCofs` | helper `sendLoadMonsterCofs` / `sendS2CLoadMonsterCofs`
- **Catalogue note:** Sent once per join from the join placement, right after the join's 0x15 reassign. Only the header is set; the 4 payload bytes are unset (any value). No 0x7E follows a waypoint act change or the 0x15 of a resurrect. The client ignores the payload and loads the monster COF archive of the act its player unit stands in.

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `pad_01` | `Vec<u8>` | `number[]` |

```text
[0] abi_ver: u8 = 1 | [1] dir: u8 = 1 (S2C) | [2] opcode: u8 = 0x7E
  [3+] pad_01: u16 LE len + bytes
Total size: variable-length little-endian (header + fields above)
```

### S2C 0x81: AssignMerc

- **Opcode:** `0x81` (`129`) | **Snake name:** `assign_merc` | **Status:** `typed` | **Owner:** `direct`
- **Rust SDK (`d2r-mod-sdk`):** struct `s2c::AssignMerc` | callback `on_assign_merc` / `on_s2c_assign_merc` | helper `send_assign_merc` / `send_s2c_assign_merc`
- **TypeScript SDK:** type `S2CAssignMerc` | callback `onAssignMerc` / `onS2CAssignMerc` | helper `sendAssignMerc` / `sendS2CAssignMerc`

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `pet_type` | `u8` | `number` |
| `monstats` | `u16` | `number` |
| `owner_id` | `u32` | `number` |
| `pet_id` | `u32` | `number` |
| `name_seed` | `u32` | `number` |
| `name_string` | `u32` | `number` |

```text
[0] abi_ver: u8 = 1 | [1] dir: u8 = 1 (S2C) | [2] opcode: u8 = 0x81
  [3] pet_type: u8
  [4..6] monstats: u16 LE
  [6..10] owner_id: u32 LE
  [10..14] pet_id: u32 LE
  [14..18] name_seed: u32 LE
  [18..22] name_string: u32 LE
Total size: 22 bytes (fixed little-endian)
```

### S2C 0x8E: CorpseAssign

- **Opcode:** `0x8E` (`142`) | **Snake name:** `corpse_assign` | **Status:** `typed` | **Owner:** `motion`
- **Rust SDK (`d2r-mod-sdk`):** struct `s2c::CorpseAssign` | callback `on_corpse_assign` / `on_s2c_corpse_assign` | helper `send_corpse_assign` / `send_s2c_corpse_assign`
- **TypeScript SDK:** type `S2CCorpseAssign` | callback `onCorpseAssign` / `onS2CCorpseAssign` | helper `sendCorpseAssign` / `sendS2CCorpseAssign`

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `assign` | `u8` | `number` |
| `player_id` | `u32` | `number` |
| `corpse_id` | `u32` | `number` |

```text
[0] abi_ver: u8 = 1 | [1] dir: u8 = 1 (S2C) | [2] opcode: u8 = 0x8E
  [3] assign: u8
  [4..8] player_id: u32 LE
  [8..12] corpse_id: u32 LE
Total size: 12 bytes (fixed little-endian)
```

### S2C 0x96: WalkVerify

- **Opcode:** `0x96` (`150`) | **Snake name:** `walk_verify` | **Status:** `typed` | **Owner:** `direct`
- **Rust SDK (`d2r-mod-sdk`):** struct `s2c::WalkVerify` | callback `on_walk_verify` / `on_s2c_walk_verify` | helper `send_walk_verify` / `send_s2c_walk_verify`
- **TypeScript SDK:** type `S2CWalkVerify` | callback `onWalkVerify` / `onS2CWalkVerify` | helper `sendWalkVerify` / `sendS2CWalkVerify`

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `stamina` | `u16` | `number` |
| `x` | `u16` | `number` |
| `y` | `u16` | `number` |
| `offset_x` | `u8` | `number` |
| `offset_y` | `u8` | `number` |
| `padding` | `bool` | `boolean` |

```text
[0] abi_ver: u8 = 1 | [1] dir: u8 = 1 (S2C) | [2] opcode: u8 = 0x96
  [3..5] stamina: u16 LE
  [5..7] x: u16 LE
  [7..9] y: u16 LE
  [9] offset_x: u8
  [10] offset_y: u8
  [11] padding: u8 (0|1)
Total size: 12 bytes (fixed little-endian)
```

### S2C 0x98: MinionSpawn

- **Opcode:** `0x98` (`152`) | **Snake name:** `minion_spawn` | **Status:** `typed` | **Owner:** `direct`
- **Rust SDK (`d2r-mod-sdk`):** struct `s2c::MinionSpawn` | callback `on_minion_spawn` / `on_s2c_minion_spawn` | helper `send_minion_spawn` / `send_s2c_minion_spawn`
- **TypeScript SDK:** type `S2CMinionSpawn` | callback `onMinionSpawn` / `onS2CMinionSpawn` | helper `sendMinionSpawn` / `sendS2CMinionSpawn`

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `unit_id` | `u32` | `number` |
| `monstats` | `u16` | `number` |

```text
[0] abi_ver: u8 = 1 | [1] dir: u8 = 1 (S2C) | [2] opcode: u8 = 0x98
  [3..7] unit_id: u32 LE
  [7..9] monstats: u16 LE
Total size: 9 bytes (fixed little-endian)
```

### S2C 0x9E: MercStatByte

- **Opcode:** `0x9E` (`158`) | **Snake name:** `merc_stat_byte` | **Status:** `typed` | **Owner:** `direct`
- **Rust SDK (`d2r-mod-sdk`):** struct `s2c::MercStatByte` | callback `on_merc_stat_byte` / `on_s2c_merc_stat_byte` | helper `send_merc_stat_byte` / `send_s2c_merc_stat_byte`
- **TypeScript SDK:** type `S2CMercStatByte` | callback `onMercStatByte` / `onS2CMercStatByte` | helper `sendMercStatByte` / `sendS2CMercStatByte`

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `stat` | `u8` | `number` |
| `unit_id` | `u32` | `number` |
| `value` | `u8` | `number` |

```text
[0] abi_ver: u8 = 1 | [1] dir: u8 = 1 (S2C) | [2] opcode: u8 = 0x9E
  [3] stat: u8
  [4..8] unit_id: u32 LE
  [8] value: u8
Total size: 9 bytes (fixed little-endian)
```

### S2C 0x9F: MercStatWord

- **Opcode:** `0x9F` (`159`) | **Snake name:** `merc_stat_word` | **Status:** `typed` | **Owner:** `direct`
- **Rust SDK (`d2r-mod-sdk`):** struct `s2c::MercStatWord` | callback `on_merc_stat_word` / `on_s2c_merc_stat_word` | helper `send_merc_stat_word` / `send_s2c_merc_stat_word`
- **TypeScript SDK:** type `S2CMercStatWord` | callback `onMercStatWord` / `onS2CMercStatWord` | helper `sendMercStatWord` / `sendS2CMercStatWord`

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `stat` | `u8` | `number` |
| `unit_id` | `u32` | `number` |
| `value` | `u16` | `number` |

```text
[0] abi_ver: u8 = 1 | [1] dir: u8 = 1 (S2C) | [2] opcode: u8 = 0x9F
  [3] stat: u8
  [4..8] unit_id: u32 LE
  [8..10] value: u16 LE
Total size: 10 bytes (fixed little-endian)
```

### S2C 0xA0: MercStatDword

- **Opcode:** `0xA0` (`160`) | **Snake name:** `merc_stat_dword` | **Status:** `typed` | **Owner:** `direct`
- **Rust SDK (`d2r-mod-sdk`):** struct `s2c::MercStatDword` | callback `on_merc_stat_dword` / `on_s2c_merc_stat_dword` | helper `send_merc_stat_dword` / `send_s2c_merc_stat_dword`
- **TypeScript SDK:** type `S2CMercStatDword` | callback `onMercStatDword` / `onS2CMercStatDword` | helper `sendMercStatDword` / `sendS2CMercStatDword`

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `stat` | `u8` | `number` |
| `unit_id` | `u32` | `number` |
| `value` | `u32` | `number` |

```text
[0] abi_ver: u8 = 1 | [1] dir: u8 = 1 (S2C) | [2] opcode: u8 = 0xA0
  [3] stat: u8
  [4..8] unit_id: u32 LE
  [8..12] value: u32 LE
Total size: 12 bytes (fixed little-endian)
```

### S2C 0xA1: MercAddExpByte

- **Opcode:** `0xA1` (`161`) | **Snake name:** `merc_add_exp_byte` | **Status:** `typed` | **Owner:** `direct`
- **Rust SDK (`d2r-mod-sdk`):** struct `s2c::MercAddExpByte` | callback `on_merc_add_exp_byte` / `on_s2c_merc_add_exp_byte` | helper `send_merc_add_exp_byte` / `send_s2c_merc_add_exp_byte`
- **TypeScript SDK:** type `S2CMercAddExpByte` | callback `onMercAddExpByte` / `onS2CMercAddExpByte` | helper `sendMercAddExpByte` / `sendS2CMercAddExpByte`

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `stat` | `u8` | `number` |
| `unit_id` | `u32` | `number` |
| `value` | `u8` | `number` |

```text
[0] abi_ver: u8 = 1 | [1] dir: u8 = 1 (S2C) | [2] opcode: u8 = 0xA1
  [3] stat: u8
  [4..8] unit_id: u32 LE
  [8] value: u8
Total size: 9 bytes (fixed little-endian)
```

### S2C 0xA2: MercAddExpWord

- **Opcode:** `0xA2` (`162`) | **Snake name:** `merc_add_exp_word` | **Status:** `typed` | **Owner:** `direct`
- **Rust SDK (`d2r-mod-sdk`):** struct `s2c::MercAddExpWord` | callback `on_merc_add_exp_word` / `on_s2c_merc_add_exp_word` | helper `send_merc_add_exp_word` / `send_s2c_merc_add_exp_word`
- **TypeScript SDK:** type `S2CMercAddExpWord` | callback `onMercAddExpWord` / `onS2CMercAddExpWord` | helper `sendMercAddExpWord` / `sendS2CMercAddExpWord`

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `stat` | `u8` | `number` |
| `unit_id` | `u32` | `number` |
| `value` | `u16` | `number` |

```text
[0] abi_ver: u8 = 1 | [1] dir: u8 = 1 (S2C) | [2] opcode: u8 = 0xA2
  [3] stat: u8
  [4..8] unit_id: u32 LE
  [8..10] value: u16 LE
Total size: 10 bytes (fixed little-endian)
```

### S2C 0xA4: MonsterPrecache

- **Opcode:** `0xA4` (`164`) | **Snake name:** `monster_precache` | **Status:** `typed` | **Owner:** `direct`
- **Rust SDK (`d2r-mod-sdk`):** struct `s2c::MonsterPrecache` | callback `on_monster_precache` / `on_s2c_monster_precache` | helper `send_monster_precache` / `send_s2c_monster_precache`
- **TypeScript SDK:** type `S2CMonsterPrecache` | callback `onMonsterPrecache` / `onS2CMonsterPrecache` | helper `sendMonsterPrecache` / `sendS2CMonsterPrecache`

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `monstats` | `u16` | `number` |

```text
[0] abi_ver: u8 = 1 | [1] dir: u8 = 1 (S2C) | [2] opcode: u8 = 0xA4
  [3..5] monstats: u16 LE
Total size: 5 bytes (fixed little-endian)
```

### S2C 0xAC: AssignNpc

- **Opcode:** `0xAC` (`172`) | **Snake name:** `assign_npc` | **Status:** `typed` | **Owner:** `direct`
- **Rust SDK (`d2r-mod-sdk`):** struct `s2c::AssignNpc` | callback `on_assign_npc` / `on_s2c_assign_npc` | helper `send_assign_npc` / `send_s2c_assign_npc`
- **TypeScript SDK:** type `S2CAssignNpc` | callback `onAssignNpc` / `onS2CAssignNpc` | helper `sendAssignNpc` / `sendS2CAssignNpc`
- **Catalogue note:** `bits` is the monster bit stream.
- **Host bitstream decode/re-encode:** When `AssignTables` (`MonsterCatalog` / `monstats2.txt` + `itemstatcost.txt`) are loaded, trailing `decoded: Option<DecodedAssignBits>` carries [`DecodedAssignBits`](#decoded-decodedassignbits) (`mode`, `components`, `unique`, `stats[]`). Mutating `decoded` and returning `PacketVerdict::Modify` re-encodes `bits` automatically.

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `unit_id` | `u32` | `number` |
| `class_id` | `u16` | `number` |
| `x` | `u16` | `number` |
| `y` | `u16` | `number` |
| `life` | `u8` | `number` |
| `bits` | `Vec<u8>` | `number[]` |
| `decoded` | `Option<DecodedAssignBits>` | `DecodedAssignBits` (optional) |

```text
[0] abi_ver: u8 = 1 | [1] dir: u8 = 1 (S2C) | [2] opcode: u8 = 0xAC
  [3..7] unit_id: u32 LE
  [7..9] class_id: u16 LE
  [9..11] x: u16 LE
  [11..13] y: u16 LE
  [13] life: u8
  [14+] bits: u16 LE len + bytes
  [var] decoded: u8 (0|1) + DecodedAssignBits
Total size: variable-length little-endian (header + fields above)
```


## Subsystem: Combat, Skills and States

Hits, skill casts, missiles, vitals, experience, character stats, overlays, and timed unit states.

| Opcode | Packet Name | Status | Owner | Fields | TS Callback | Rust Callback |
| --- | --- | --- | --- | --- | --- | --- |
| [`0x0C`](#s2c-0x0c-unithit) | `UnitHit` (`unit_hit`) | `typed` | `cast` | 5 | `onUnitHit` / `onS2CUnitHit` | `on_unit_hit` / `on_s2c_unit_hit` |
| [`0x0D`](#s2c-0x0d-playerhit) | `PlayerHit` (`player_hit`) | `typed` | `cast` | 7 | `onPlayerHit` / `onS2CPlayerHit` | `on_player_hit` / `on_s2c_player_hit` |
| [`0x10`](#s2c-0x10-playertotarget) | `PlayerToTarget` (`player_to_target`) | `typed` | `cast` | 7 | `onPlayerToTarget` / `onS2CPlayerToTarget` | `on_player_to_target` / `on_s2c_player_to_target` |
| [`0x11`](#s2c-0x11-unitoverlay) | `UnitOverlay` (`unit_overlay`) | `typed` | `cast` | 3 | `onUnitOverlay` / `onS2CUnitOverlay` | `on_unit_overlay` / `on_s2c_unit_overlay` |
| [`0x18`](#s2c-0x18-vitalsprediction) | `VitalsPrediction` (`vitals_prediction`) | `typed` | `direct` | 10 | `onVitalsPrediction` / `onS2CVitalsPrediction` | `on_vitals_prediction` / `on_s2c_vitals_prediction` |
| [`0x1A`](#s2c-0x1a-addexpbyte) | `AddExpByte` (`add_exp_byte`) | `typed` | `direct` | 1 | `onAddExpByte` / `onS2CAddExpByte` | `on_add_exp_byte` / `on_s2c_add_exp_byte` |
| [`0x1B`](#s2c-0x1b-addexpword) | `AddExpWord` (`add_exp_word`) | `typed` | `direct` | 1 | `onAddExpWord` / `onS2CAddExpWord` | `on_add_exp_word` / `on_s2c_add_exp_word` |
| [`0x1C`](#s2c-0x1c-addexpdword) | `AddExpDword` (`add_exp_dword`) | `typed` | `direct` | 1 | `onAddExpDword` / `onS2CAddExpDword` | `on_add_exp_dword` / `on_s2c_add_exp_dword` |
| [`0x1D`](#s2c-0x1d-statbyte) | `StatByte` (`stat_byte`) | `typed` | `direct` | 2 | `onStatByte` / `onS2CStatByte` | `on_stat_byte` / `on_s2c_stat_byte` |
| [`0x1E`](#s2c-0x1e-statword) | `StatWord` (`stat_word`) | `typed` | `direct` | 2 | `onStatWord` / `onS2CStatWord` | `on_stat_word` / `on_s2c_stat_word` |
| [`0x1F`](#s2c-0x1f-statdword) | `StatDword` (`stat_dword`) | `typed` | `direct` | 2 | `onStatDword` / `onS2CStatDword` | `on_stat_dword` / `on_s2c_stat_dword` |
| [`0x20`](#s2c-0x20-unitstat) | `UnitStat` (`unit_stat`) | `typed` | `direct` | 3 | `onUnitStat` / `onS2CUnitStat` | `on_unit_stat` / `on_s2c_unit_stat` |
| [`0x21`](#s2c-0x21-itemoskill) | `ItemOskill` (`item_oskill`) | `typed` | `direct` | 7 | `onItemOskill` / `onS2CItemOskill` | `on_item_oskill` / `on_s2c_item_oskill` |
| [`0x22`](#s2c-0x22-itemskill) | `ItemSkill` (`item_skill`) | `typed` | `direct` | 7 | `onItemSkill` / `onS2CItemSkill` | `on_item_skill` / `on_s2c_item_skill` |
| [`0x23`](#s2c-0x23-setskill) | `SetSkill` (`set_skill`) | `typed` | `direct` | 5 | `onSetSkill` / `onS2CSetSkill` | `on_set_skill` / `on_s2c_set_skill` |
| [`0x2B`](#s2c-0x2b-skillframe) | `SkillFrame` (`skill_frame`) | `size0` | `direct` | 2 | `onSkillFrame` / `onS2CSkillFrame` | `on_skill_frame` / `on_s2c_skill_frame` |
| [`0x4C`](#s2c-0x4c-skillonunit) | `SkillOnUnit` (`skill_on_unit`) | `typed` | `cast` | 7 | `onSkillOnUnit` / `onS2CSkillOnUnit` | `on_skill_on_unit` / `on_s2c_skill_on_unit` |
| [`0x4D`](#s2c-0x4d-skillatpoint) | `SkillAtPoint` (`skill_at_point`) | `typed` | `cast` | 7 | `onSkillAtPoint` / `onS2CSkillAtPoint` | `on_skill_at_point` / `on_s2c_skill_at_point` |
| [`0x65`](#s2c-0x65-playerkillcount) | `PlayerKillCount` (`player_kill_count`) | `typed` | `direct` | 2 | `onPlayerKillCount` / `onS2CPlayerKillCount` | `on_player_kill_count` / `on_s2c_player_kill_count` |
| [`0x73`](#s2c-0x73-missile) | `Missile` (`missile`) | `typed` | `direct` | 11 | `onMissile` / `onS2CMissile` | `on_missile` / `on_s2c_missile` |
| [`0x7B`](#s2c-0x7b-skillhotkey) | `SkillHotkey` (`skill_hotkey`) | `typed` | `direct` | 4 | `onSkillHotkey` / `onS2CSkillHotkey` | `on_skill_hotkey` / `on_s2c_skill_hotkey` |
| [`0x93`](#s2c-0x93-skilltabbonus) | `SkillTabBonus` (`skill_tab_bonus`) | `typed` | `direct` | 4 | `onSkillTabBonus` / `onS2CSkillTabBonus` | `on_skill_tab_bonus` / `on_s2c_skill_tab_bonus` |
| [`0x94`](#s2c-0x94-baseskilllevels) | `BaseSkillLevels` (`base_skill_levels`) | `typed` | `direct` | 2 | `onBaseSkillLevels` / `onS2CBaseSkillLevels` | `on_base_skill_levels` / `on_s2c_base_skill_levels` |
| [`0x95`](#s2c-0x95-vitals) | `Vitals` (`vitals`) | `typed` | `direct` | 8 | `onVitals` / `onS2CVitals` | `on_vitals` / `on_s2c_vitals` |
| [`0x99`](#s2c-0x99-queuedskillonunit) | `QueuedSkillOnUnit` (`queued_skill_on_unit`) | `typed` | `cast` | 7 | `onQueuedSkillOnUnit` / `onS2CQueuedSkillOnUnit` | `on_queued_skill_on_unit` / `on_s2c_queued_skill_on_unit` |
| [`0x9A`](#s2c-0x9a-queuedskillatpoint) | `QueuedSkillAtPoint` (`queued_skill_at_point`) | `typed` | `cast` | 7 | `onQueuedSkillAtPoint` / `onS2CQueuedSkillAtPoint` | `on_queued_skill_at_point` / `on_s2c_queued_skill_at_point` |
| [`0xA3`](#s2c-0xa3-queueskillevent) | `QueueSkillEvent` (`queue_skill_event`) | `typed` | `direct` | 9 | `onQueueSkillEvent` / `onS2CQueueSkillEvent` | `on_queue_skill_event` / `on_s2c_queue_skill_event` |
| [`0xA5`](#s2c-0xa5-queueskillstop) | `QueueSkillStop` (`queue_skill_stop`) | `typed` | `direct` | 3 | `onQueueSkillStop` / `onS2CQueueSkillStop` | `on_queue_skill_stop` / `on_s2c_queue_skill_stop` |
| [`0xA7`](#s2c-0xa7-delayedstate) | `DelayedState` (`delayed_state`) | `typed` | `direct` | 3 | `onDelayedState` / `onS2CDelayedState` | `on_delayed_state` / `on_s2c_delayed_state` |
| [`0xA8`](#s2c-0xa8-setstate) | `SetState` (`set_state`) | `typed` | `direct` | 5 | `onSetState` / `onS2CSetState` | `on_set_state` / `on_s2c_set_state` |
| [`0xA9`](#s2c-0xa9-endstate) | `EndState` (`end_state`) | `typed` | `direct` | 3 | `onEndState` / `onS2CEndState` | `on_end_state` / `on_s2c_end_state` |
| [`0xAA`](#s2c-0xaa-addstate) | `AddState` (`add_state`) | `typed` | `direct` | 4 | `onAddState` / `onS2CAddState` | `on_add_state` / `on_s2c_add_state` |
| [`0xAB`](#s2c-0xab-unitheal) | `UnitHeal` (`unit_heal`) | `typed` | `direct` | 3 | `onUnitHeal` / `onS2CUnitHeal` | `on_unit_heal` / `on_s2c_unit_heal` |

### S2C 0x0C: UnitHit

- **Opcode:** `0x0C` (`12`) | **Snake name:** `unit_hit` | **Status:** `typed` | **Owner:** `cast`
- **Rust SDK (`d2r-mod-sdk`):** struct `s2c::UnitHit` | callback `on_unit_hit` / `on_s2c_unit_hit` | helper `send_unit_hit` / `send_s2c_unit_hit`
- **TypeScript SDK:** type `S2CUnitHit` | callback `onUnitHit` / `onS2CUnitHit` | helper `sendUnitHit` / `sendS2CUnitHit`

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `unit_type` | `u8` | `number` |
| `unit_id` | `u32` | `number` |
| `message` | `u8` | `number` |
| `hit_class` | `u8` | `number` |
| `life` | `u8` | `number` |

```text
[0] abi_ver: u8 = 1 | [1] dir: u8 = 1 (S2C) | [2] opcode: u8 = 0x0C
  [3] unit_type: u8
  [4..8] unit_id: u32 LE
  [8] message: u8
  [9] hit_class: u8
  [10] life: u8
Total size: 11 bytes (fixed little-endian)
```

### S2C 0x0D: PlayerHit

- **Opcode:** `0x0D` (`13`) | **Snake name:** `player_hit` | **Status:** `typed` | **Owner:** `cast`
- **Rust SDK (`d2r-mod-sdk`):** struct `s2c::PlayerHit` | callback `on_player_hit` / `on_s2c_player_hit` | helper `send_player_hit` / `send_s2c_player_hit`
- **TypeScript SDK:** type `S2CPlayerHit` | callback `onPlayerHit` / `onS2CPlayerHit` | helper `sendPlayerHit` / `sendS2CPlayerHit`

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `unit_type` | `u8` | `number` |
| `unit_id` | `u32` | `number` |
| `hit_class` | `u8` | `number` |
| `x` | `u16` | `number` |
| `y` | `u16` | `number` |
| `hit_type` | `u8` | `number` |
| `life` | `u8` | `number` |

```text
[0] abi_ver: u8 = 1 | [1] dir: u8 = 1 (S2C) | [2] opcode: u8 = 0x0D
  [3] unit_type: u8
  [4..8] unit_id: u32 LE
  [8] hit_class: u8
  [9..11] x: u16 LE
  [11..13] y: u16 LE
  [13] hit_type: u8
  [14] life: u8
Total size: 15 bytes (fixed little-endian)
```

### S2C 0x10: PlayerToTarget

- **Opcode:** `0x10` (`16`) | **Snake name:** `player_to_target` | **Status:** `typed` | **Owner:** `cast`
- **Rust SDK (`d2r-mod-sdk`):** struct `s2c::PlayerToTarget` | callback `on_player_to_target` / `on_s2c_player_to_target` | helper `send_player_to_target` / `send_s2c_player_to_target`
- **TypeScript SDK:** type `S2CPlayerToTarget` | callback `onPlayerToTarget` / `onS2CPlayerToTarget` | helper `sendPlayerToTarget` / `sendS2CPlayerToTarget`

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `unit_type` | `u8` | `number` |
| `unit_id` | `u32` | `number` |
| `flags` | `u8` | `number` |
| `target_type` | `u8` | `number` |
| `target_id` | `u32` | `number` |
| `x` | `u16` | `number` |
| `y` | `u16` | `number` |

```text
[0] abi_ver: u8 = 1 | [1] dir: u8 = 1 (S2C) | [2] opcode: u8 = 0x10
  [3] unit_type: u8
  [4..8] unit_id: u32 LE
  [8] flags: u8
  [9] target_type: u8
  [10..14] target_id: u32 LE
  [14..16] x: u16 LE
  [16..18] y: u16 LE
Total size: 18 bytes (fixed little-endian)
```

### S2C 0x11: UnitOverlay

- **Opcode:** `0x11` (`17`) | **Snake name:** `unit_overlay` | **Status:** `typed` | **Owner:** `cast`
- **Rust SDK (`d2r-mod-sdk`):** struct `s2c::UnitOverlay` | callback `on_unit_overlay` / `on_s2c_unit_overlay` | helper `send_unit_overlay` / `send_s2c_unit_overlay`
- **TypeScript SDK:** type `S2CUnitOverlay` | callback `onUnitOverlay` / `onS2CUnitOverlay` | helper `sendUnitOverlay` / `sendS2CUnitOverlay`

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `unit_type` | `u8` | `number` |
| `unit_id` | `u32` | `number` |
| `overlay` | `u16` | `number` |

```text
[0] abi_ver: u8 = 1 | [1] dir: u8 = 1 (S2C) | [2] opcode: u8 = 0x11
  [3] unit_type: u8
  [4..8] unit_id: u32 LE
  [8..10] overlay: u16 LE
Total size: 10 bytes (fixed little-endian)
```

### S2C 0x18: VitalsPrediction

- **Opcode:** `0x18` (`24`) | **Snake name:** `vitals_prediction` | **Status:** `typed` | **Owner:** `direct`
- **Rust SDK (`d2r-mod-sdk`):** struct `s2c::VitalsPrediction` | callback `on_vitals_prediction` / `on_s2c_vitals_prediction` | helper `send_vitals_prediction` / `send_s2c_vitals_prediction`
- **TypeScript SDK:** type `S2CVitalsPrediction` | callback `onVitalsPrediction` / `onS2CVitalsPrediction` | helper `sendVitalsPrediction` / `sendS2CVitalsPrediction`
- **Catalogue note:** Bit stream, least significant bit first: vitals, the potion regeneration percents and the position.

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `life` | `u16` | `number` |
| `mana` | `u16` | `number` |
| `stamina` | `u16` | `number` |
| `potion_life` | `u8` | `number` |
| `potion_mana` | `u8` | `number` |
| `x` | `u16` | `number` |
| `y` | `u16` | `number` |
| `offset_x` | `u8` | `number` |
| `offset_y` | `u8` | `number` |
| `padding` | `u8` | `number` |

```text
[0] abi_ver: u8 = 1 | [1] dir: u8 = 1 (S2C) | [2] opcode: u8 = 0x18
  [3..5] life: u16 LE
  [5..7] mana: u16 LE
  [7..9] stamina: u16 LE
  [9] potion_life: u8
  [10] potion_mana: u8
  [11..13] x: u16 LE
  [13..15] y: u16 LE
  [15] offset_x: u8
  [16] offset_y: u8
  [17] padding: u8
Total size: 18 bytes (fixed little-endian)
```

### S2C 0x1A: AddExpByte

- **Opcode:** `0x1A` (`26`) | **Snake name:** `add_exp_byte` | **Status:** `typed` | **Owner:** `direct`
- **Rust SDK (`d2r-mod-sdk`):** struct `s2c::AddExpByte` | callback `on_add_exp_byte` / `on_s2c_add_exp_byte` | helper `send_add_exp_byte` / `send_s2c_add_exp_byte`
- **TypeScript SDK:** type `S2CAddExpByte` | callback `onAddExpByte` / `onS2CAddExpByte` | helper `sendAddExpByte` / `sendS2CAddExpByte`

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `amount` | `u8` | `number` |

```text
[0] abi_ver: u8 = 1 | [1] dir: u8 = 1 (S2C) | [2] opcode: u8 = 0x1A
  [3] amount: u8
Total size: 4 bytes (fixed little-endian)
```

### S2C 0x1B: AddExpWord

- **Opcode:** `0x1B` (`27`) | **Snake name:** `add_exp_word` | **Status:** `typed` | **Owner:** `direct`
- **Rust SDK (`d2r-mod-sdk`):** struct `s2c::AddExpWord` | callback `on_add_exp_word` / `on_s2c_add_exp_word` | helper `send_add_exp_word` / `send_s2c_add_exp_word`
- **TypeScript SDK:** type `S2CAddExpWord` | callback `onAddExpWord` / `onS2CAddExpWord` | helper `sendAddExpWord` / `sendS2CAddExpWord`

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `amount` | `u16` | `number` |

```text
[0] abi_ver: u8 = 1 | [1] dir: u8 = 1 (S2C) | [2] opcode: u8 = 0x1B
  [3..5] amount: u16 LE
Total size: 5 bytes (fixed little-endian)
```

### S2C 0x1C: AddExpDword

- **Opcode:** `0x1C` (`28`) | **Snake name:** `add_exp_dword` | **Status:** `typed` | **Owner:** `direct`
- **Rust SDK (`d2r-mod-sdk`):** struct `s2c::AddExpDword` | callback `on_add_exp_dword` / `on_s2c_add_exp_dword` | helper `send_add_exp_dword` / `send_s2c_add_exp_dword`
- **TypeScript SDK:** type `S2CAddExpDword` | callback `onAddExpDword` / `onS2CAddExpDword` | helper `sendAddExpDword` / `sendS2CAddExpDword`

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `amount` | `u32` | `number` |

```text
[0] abi_ver: u8 = 1 | [1] dir: u8 = 1 (S2C) | [2] opcode: u8 = 0x1C
  [3..7] amount: u32 LE
Total size: 7 bytes (fixed little-endian)
```

### S2C 0x1D: StatByte

- **Opcode:** `0x1D` (`29`) | **Snake name:** `stat_byte` | **Status:** `typed` | **Owner:** `direct`
- **Rust SDK (`d2r-mod-sdk`):** struct `s2c::StatByte` | callback `on_stat_byte` / `on_s2c_stat_byte` | helper `send_stat_byte` / `send_s2c_stat_byte`
- **TypeScript SDK:** type `S2CStatByte` | callback `onStatByte` / `onS2CStatByte` | helper `sendStatByte` / `sendS2CStatByte`

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `stat` | `u8` | `number` |
| `value` | `u8` | `number` |

```text
[0] abi_ver: u8 = 1 | [1] dir: u8 = 1 (S2C) | [2] opcode: u8 = 0x1D
  [3] stat: u8
  [4] value: u8
Total size: 5 bytes (fixed little-endian)
```

### S2C 0x1E: StatWord

- **Opcode:** `0x1E` (`30`) | **Snake name:** `stat_word` | **Status:** `typed` | **Owner:** `direct`
- **Rust SDK (`d2r-mod-sdk`):** struct `s2c::StatWord` | callback `on_stat_word` / `on_s2c_stat_word` | helper `send_stat_word` / `send_s2c_stat_word`
- **TypeScript SDK:** type `S2CStatWord` | callback `onStatWord` / `onS2CStatWord` | helper `sendStatWord` / `sendS2CStatWord`

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `stat` | `u8` | `number` |
| `value` | `u16` | `number` |

```text
[0] abi_ver: u8 = 1 | [1] dir: u8 = 1 (S2C) | [2] opcode: u8 = 0x1E
  [3] stat: u8
  [4..6] value: u16 LE
Total size: 6 bytes (fixed little-endian)
```

### S2C 0x1F: StatDword

- **Opcode:** `0x1F` (`31`) | **Snake name:** `stat_dword` | **Status:** `typed` | **Owner:** `direct`
- **Rust SDK (`d2r-mod-sdk`):** struct `s2c::StatDword` | callback `on_stat_dword` / `on_s2c_stat_dword` | helper `send_stat_dword` / `send_s2c_stat_dword`
- **TypeScript SDK:** type `S2CStatDword` | callback `onStatDword` / `onS2CStatDword` | helper `sendStatDword` / `sendS2CStatDword`

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `stat` | `u8` | `number` |
| `value` | `i32` | `number` |

```text
[0] abi_ver: u8 = 1 | [1] dir: u8 = 1 (S2C) | [2] opcode: u8 = 0x1F
  [3] stat: u8
  [4..8] value: i32 LE
Total size: 8 bytes (fixed little-endian)
```

### S2C 0x20: UnitStat

- **Opcode:** `0x20` (`32`) | **Snake name:** `unit_stat` | **Status:** `typed` | **Owner:** `direct`
- **Rust SDK (`d2r-mod-sdk`):** struct `s2c::UnitStat` | callback `on_unit_stat` / `on_s2c_unit_stat` | helper `send_unit_stat` / `send_s2c_unit_stat`
- **TypeScript SDK:** type `S2CUnitStat` | callback `onUnitStat` / `onS2CUnitStat` | helper `sendUnitStat` / `sendS2CUnitStat`

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `unit_id` | `u32` | `number` |
| `stat` | `u8` | `number` |
| `value` | `i32` | `number` |

```text
[0] abi_ver: u8 = 1 | [1] dir: u8 = 1 (S2C) | [2] opcode: u8 = 0x20
  [3..7] unit_id: u32 LE
  [7] stat: u8
  [8..12] value: i32 LE
Total size: 12 bytes (fixed little-endian)
```

### S2C 0x21: ItemOskill

- **Opcode:** `0x21` (`33`) | **Snake name:** `item_oskill` | **Status:** `typed` | **Owner:** `direct`
- **Rust SDK (`d2r-mod-sdk`):** struct `s2c::ItemOskill` | callback `on_item_oskill` / `on_s2c_item_oskill` | helper `send_item_oskill` / `send_s2c_item_oskill`
- **TypeScript SDK:** type `S2CItemOskill` | callback `onItemOskill` / `onS2CItemOskill` | helper `sendItemOskill` / `sendS2CItemOskill`
- **Catalogue note:** The server sets bytes 0x00-0x0A (0x0A = the bonus level) and leaves 0x0B unset (any value); the client reads 0x01-0x09 only.

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `unit_type` | `u8` | `number` |
| `remove` | `u8` | `number` |
| `unit_id` | `u32` | `number` |
| `skill` | `u16` | `number` |
| `level` | `u8` | `number` |
| `bonus_level` | `u8` | `number` |
| `pad_0b` | `u8` | `number` |

```text
[0] abi_ver: u8 = 1 | [1] dir: u8 = 1 (S2C) | [2] opcode: u8 = 0x21
  [3] unit_type: u8
  [4] remove: u8
  [5..9] unit_id: u32 LE
  [9..11] skill: u16 LE
  [11] level: u8
  [12] bonus_level: u8
  [13] pad_0b: u8
Total size: 14 bytes (fixed little-endian)
```

### S2C 0x22: ItemSkill

- **Opcode:** `0x22` (`34`) | **Snake name:** `item_skill` | **Status:** `typed` | **Owner:** `direct`
- **Rust SDK (`d2r-mod-sdk`):** struct `s2c::ItemSkill` | callback `on_item_skill` / `on_s2c_item_skill` | helper `send_item_skill` / `send_s2c_item_skill`
- **TypeScript SDK:** type `S2CItemSkill` | callback `onItemSkill` / `onS2CItemSkill` | helper `sendItemSkill` / `sendS2CItemSkill`
- **Catalogue note:** Bytes 0x02 and 0x0A are unset (any value); the client reads the unit id, skill, quantity and `is_corpse` (a nonzero `is_corpse` drops the frame), not `unit_type`.

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `unit_type` | `u8` | `number` |
| `pad_02` | `u8` | `number` |
| `unit_id` | `u32` | `number` |
| `skill` | `u16` | `number` |
| `quantity` | `u8` | `number` |
| `pad_0a` | `u8` | `number` |
| `is_corpse` | `u8` | `number` |

```text
[0] abi_ver: u8 = 1 | [1] dir: u8 = 1 (S2C) | [2] opcode: u8 = 0x22
  [3] unit_type: u8
  [4] pad_02: u8
  [5..9] unit_id: u32 LE
  [9..11] skill: u16 LE
  [11] quantity: u8
  [12] pad_0a: u8
  [13] is_corpse: u8
Total size: 14 bytes (fixed little-endian)
```

### S2C 0x23: SetSkill

- **Opcode:** `0x23` (`35`) | **Snake name:** `set_skill` | **Status:** `typed` | **Owner:** `direct`
- **Rust SDK (`d2r-mod-sdk`):** struct `s2c::SetSkill` | callback `on_set_skill` / `on_s2c_set_skill` | helper `send_set_skill` / `send_s2c_set_skill`
- **TypeScript SDK:** type `S2CSetSkill` | callback `onSetSkill` / `onS2CSetSkill` | helper `sendSetSkill` / `sendS2CSetSkill`

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `unit_type` | `u8` | `number` |
| `unit_id` | `u32` | `number` |
| `hand` | `u8` | `number` |
| `skill` | `u16` | `number` |
| `owner_id` | `u32` | `number` |

```text
[0] abi_ver: u8 = 1 | [1] dir: u8 = 1 (S2C) | [2] opcode: u8 = 0x23
  [3] unit_type: u8
  [4..8] unit_id: u32 LE
  [8] hand: u8
  [9..11] skill: u16 LE
  [11..15] owner_id: u32 LE
Total size: 15 bytes (fixed little-endian)
```

### S2C 0x2B: SkillFrame

- **Opcode:** `0x2B` (`43`) | **Snake name:** `skill_frame` | **Status:** `size0` | **Owner:** `direct`
- **Rust SDK (`d2r-mod-sdk`):** struct `s2c::SkillFrame` | callback `on_skill_frame` / `on_s2c_skill_frame` | helper `send_skill_frame` / `send_s2c_skill_frame`
- **TypeScript SDK:** type `S2CSkillFrame` | callback `onSkillFrame` / `onS2CSkillFrame` | helper `sendSkillFrame` / `sendS2CSkillFrame`
- **Catalogue note:** A 9-byte layout in older versions. The width is 0, so the receiver cannot frame it; no sender sends it.

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `skill` | `u32` | `number` |
| `frame` | `u32` | `number` |

```text
[0] abi_ver: u8 = 1 | [1] dir: u8 = 1 (S2C) | [2] opcode: u8 = 0x2B
  [3..7] skill: u32 LE
  [7..11] frame: u32 LE
Total size: 11 bytes (fixed little-endian)
```

### S2C 0x4C: SkillOnUnit

- **Opcode:** `0x4C` (`76`) | **Snake name:** `skill_on_unit` | **Status:** `typed` | **Owner:** `cast`
- **Rust SDK (`d2r-mod-sdk`):** struct `s2c::SkillOnUnit` | callback `on_skill_on_unit` / `on_s2c_skill_on_unit` | helper `send_skill_on_unit` / `send_s2c_skill_on_unit`
- **TypeScript SDK:** type `S2CSkillOnUnit` | callback `onSkillOnUnit` / `onS2CSkillOnUnit` | helper `sendSkillOnUnit` / `sendS2CSkillOnUnit`

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `unit_type` | `u8` | `number` |
| `unit_id` | `u32` | `number` |
| `skill` | `u16` | `number` |
| `level` | `u8` | `number` |
| `target_type` | `u8` | `number` |
| `target_id` | `u32` | `number` |
| `item_effect` | `u16` | `number` |

```text
[0] abi_ver: u8 = 1 | [1] dir: u8 = 1 (S2C) | [2] opcode: u8 = 0x4C
  [3] unit_type: u8
  [4..8] unit_id: u32 LE
  [8..10] skill: u16 LE
  [10] level: u8
  [11] target_type: u8
  [12..16] target_id: u32 LE
  [16..18] item_effect: u16 LE
Total size: 18 bytes (fixed little-endian)
```

### S2C 0x4D: SkillAtPoint

- **Opcode:** `0x4D` (`77`) | **Snake name:** `skill_at_point` | **Status:** `typed` | **Owner:** `cast`
- **Rust SDK (`d2r-mod-sdk`):** struct `s2c::SkillAtPoint` | callback `on_skill_at_point` / `on_s2c_skill_at_point` | helper `send_skill_at_point` / `send_s2c_skill_at_point`
- **TypeScript SDK:** type `S2CSkillAtPoint` | callback `onSkillAtPoint` / `onS2CSkillAtPoint` | helper `sendSkillAtPoint` / `sendS2CSkillAtPoint`

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `unit_type` | `u8` | `number` |
| `unit_id` | `u32` | `number` |
| `skill` | `u32` | `number` |
| `level` | `u8` | `number` |
| `x` | `u16` | `number` |
| `y` | `u16` | `number` |
| `item_effect` | `u16` | `number` |

```text
[0] abi_ver: u8 = 1 | [1] dir: u8 = 1 (S2C) | [2] opcode: u8 = 0x4D
  [3] unit_type: u8
  [4..8] unit_id: u32 LE
  [8..12] skill: u32 LE
  [12] level: u8
  [13..15] x: u16 LE
  [15..17] y: u16 LE
  [17..19] item_effect: u16 LE
Total size: 19 bytes (fixed little-endian)
```

### S2C 0x65: PlayerKillCount

- **Opcode:** `0x65` (`101`) | **Snake name:** `player_kill_count` | **Status:** `typed` | **Owner:** `direct`
- **Rust SDK (`d2r-mod-sdk`):** struct `s2c::PlayerKillCount` | callback `on_player_kill_count` / `on_s2c_player_kill_count` | helper `send_player_kill_count` / `send_s2c_player_kill_count`
- **TypeScript SDK:** type `S2CPlayerKillCount` | callback `onPlayerKillCount` / `onS2CPlayerKillCount` | helper `sendPlayerKillCount` / `sendS2CPlayerKillCount`

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `unit_id` | `u32` | `number` |
| `kill_count` | `u16` | `number` |

```text
[0] abi_ver: u8 = 1 | [1] dir: u8 = 1 (S2C) | [2] opcode: u8 = 0x65
  [3..7] unit_id: u32 LE
  [7..9] kill_count: u16 LE
Total size: 9 bytes (fixed little-endian)
```

### S2C 0x73: Missile

- **Opcode:** `0x73` (`115`) | **Snake name:** `missile` | **Status:** `typed` | **Owner:** `direct`
- **Rust SDK (`d2r-mod-sdk`):** struct `s2c::Missile` | callback `on_missile` / `on_s2c_missile` | helper `send_missile` / `send_s2c_missile`
- **TypeScript SDK:** type `S2CMissile` | callback `onMissile` / `onS2CMissile` | helper `sendMissile` / `sendS2CMissile`
- **Catalogue note:** Byte 0x01 is always 0 and ignored. Sent only when a missiles.txt `ClientSend` missile enters a client's view (a room added to the client, or the missile moving into a room the client sees), never at creation. `first_x`/`first_y` are the path's first point, written only while the path velocity is nonzero (0 otherwise); the client aims at it only when both are nonzero. A nonzero `pierce` sets stat 328 on the client missile.

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `zero_01` | `i32` | `number` |
| `missile` | `u16` | `number` |
| `x` | `i32` | `number` |
| `y` | `i32` | `number` |
| `first_x` | `i32` | `number` |
| `first_y` | `i32` | `number` |
| `current_frame` | `i16` | `number` |
| `unit_type` | `u8` | `number` |
| `unit_id` | `i32` | `number` |
| `level` | `u8` | `number` |
| `pierce` | `u8` | `number` |

```text
[0] abi_ver: u8 = 1 | [1] dir: u8 = 1 (S2C) | [2] opcode: u8 = 0x73
  [3..7] zero_01: i32 LE
  [7..9] missile: u16 LE
  [9..13] x: i32 LE
  [13..17] y: i32 LE
  [17..21] first_x: i32 LE
  [21..25] first_y: i32 LE
  [25..27] current_frame: i16 LE
  [27] unit_type: u8
  [28..32] unit_id: i32 LE
  [32] level: u8
  [33] pierce: u8
Total size: 34 bytes (fixed little-endian)
```

### S2C 0x7B: SkillHotkey

- **Opcode:** `0x7B` (`123`) | **Snake name:** `skill_hotkey` | **Status:** `typed` | **Owner:** `direct`
- **Rust SDK (`d2r-mod-sdk`):** struct `s2c::SkillHotkey` | callback `on_skill_hotkey` / `on_s2c_skill_hotkey` | helper `send_skill_hotkey` / `send_s2c_skill_hotkey`
- **TypeScript SDK:** type `S2CSkillHotkey` | callback `onSkillHotkey` / `onS2CSkillHotkey` | helper `sendSkillHotkey` / `sendS2CSkillHotkey`

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `slot` | `u8` | `number` |
| `skill` | `u16` | `number` |
| `hand` | `u8` | `number` |
| `item_id` | `u32` | `number` |

```text
[0] abi_ver: u8 = 1 | [1] dir: u8 = 1 (S2C) | [2] opcode: u8 = 0x7B
  [3] slot: u8
  [4..6] skill: u16 LE
  [6] hand: u8
  [7..11] item_id: u32 LE
Total size: 11 bytes (fixed little-endian)
```

### S2C 0x93: SkillTabBonus

- **Opcode:** `0x93` (`147`) | **Snake name:** `skill_tab_bonus` | **Status:** `typed` | **Owner:** `direct`
- **Rust SDK (`d2r-mod-sdk`):** struct `s2c::SkillTabBonus` | callback `on_skill_tab_bonus` / `on_s2c_skill_tab_bonus` | helper `send_skill_tab_bonus` / `send_s2c_skill_tab_bonus`
- **TypeScript SDK:** type `S2CSkillTabBonus` | callback `onSkillTabBonus` / `onS2CSkillTabBonus` | helper `sendSkillTabBonus` / `sendS2CSkillTabBonus`

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `unit_id` | `u32` | `number` |
| `bonus` | `u8` | `number` |
| `class_id` | `u8` | `number` |
| `skill_tab` | `u8` | `number` |

```text
[0] abi_ver: u8 = 1 | [1] dir: u8 = 1 (S2C) | [2] opcode: u8 = 0x93
  [3..7] unit_id: u32 LE
  [7] bonus: u8
  [8] class_id: u8
  [9] skill_tab: u8
Total size: 10 bytes (fixed little-endian)
```

### S2C 0x94: BaseSkillLevels

- **Opcode:** `0x94` (`148`) | **Snake name:** `base_skill_levels` | **Status:** `typed` | **Owner:** `direct`
- **Rust SDK (`d2r-mod-sdk`):** struct `s2c::BaseSkillLevels` | callback `on_base_skill_levels` / `on_s2c_base_skill_levels` | helper `send_base_skill_levels` / `send_s2c_base_skill_levels`
- **TypeScript SDK:** type `S2CBaseSkillLevels` | callback `onBaseSkillLevels` / `onS2CBaseSkillLevels` | helper `sendBaseSkillLevels` / `sendS2CBaseSkillLevels`

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `unit_id` | `u32` | `number` |
| `skills` | `Vec<SkillLevel>` | `SkillLevel[]` |

```text
[0] abi_ver: u8 = 1 | [1] dir: u8 = 1 (S2C) | [2] opcode: u8 = 0x94
  [3..7] unit_id: u32 LE
  [7+] skills: u16 LE count + SkillLevel[]
Total size: variable-length little-endian (header + fields above)
```

### S2C 0x95: Vitals

- **Opcode:** `0x95` (`149`) | **Snake name:** `vitals` | **Status:** `typed` | **Owner:** `direct`
- **Rust SDK (`d2r-mod-sdk`):** struct `s2c::Vitals` | callback `on_vitals` / `on_s2c_vitals` | helper `send_vitals` / `send_s2c_vitals`
- **TypeScript SDK:** type `S2CVitals` | callback `onVitals` / `onS2CVitals` | helper `sendVitals` / `sendS2CVitals`

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `life` | `u16` | `number` |
| `mana` | `u16` | `number` |
| `stamina` | `u16` | `number` |
| `x` | `u16` | `number` |
| `y` | `u16` | `number` |
| `offset_x` | `u8` | `number` |
| `offset_y` | `u8` | `number` |
| `padding` | `u8` | `number` |

```text
[0] abi_ver: u8 = 1 | [1] dir: u8 = 1 (S2C) | [2] opcode: u8 = 0x95
  [3..5] life: u16 LE
  [5..7] mana: u16 LE
  [7..9] stamina: u16 LE
  [9..11] x: u16 LE
  [11..13] y: u16 LE
  [13] offset_x: u8
  [14] offset_y: u8
  [15] padding: u8
Total size: 16 bytes (fixed little-endian)
```

### S2C 0x99: QueuedSkillOnUnit

- **Opcode:** `0x99` (`153`) | **Snake name:** `queued_skill_on_unit` | **Status:** `typed` | **Owner:** `cast`
- **Rust SDK (`d2r-mod-sdk`):** struct `s2c::QueuedSkillOnUnit` | callback `on_queued_skill_on_unit` / `on_s2c_queued_skill_on_unit` | helper `send_queued_skill_on_unit` / `send_s2c_queued_skill_on_unit`
- **TypeScript SDK:** type `S2CQueuedSkillOnUnit` | callback `onQueuedSkillOnUnit` / `onS2CQueuedSkillOnUnit` | helper `sendQueuedSkillOnUnit` / `sendS2CQueuedSkillOnUnit`

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `unit_type` | `u8` | `number` |
| `unit_id` | `u32` | `number` |
| `skill` | `u16` | `number` |
| `level` | `u8` | `number` |
| `target_type` | `u8` | `number` |
| `target_id` | `u32` | `number` |
| `item_effect` | `u16` | `number` |

```text
[0] abi_ver: u8 = 1 | [1] dir: u8 = 1 (S2C) | [2] opcode: u8 = 0x99
  [3] unit_type: u8
  [4..8] unit_id: u32 LE
  [8..10] skill: u16 LE
  [10] level: u8
  [11] target_type: u8
  [12..16] target_id: u32 LE
  [16..18] item_effect: u16 LE
Total size: 18 bytes (fixed little-endian)
```

### S2C 0x9A: QueuedSkillAtPoint

- **Opcode:** `0x9A` (`154`) | **Snake name:** `queued_skill_at_point` | **Status:** `typed` | **Owner:** `cast`
- **Rust SDK (`d2r-mod-sdk`):** struct `s2c::QueuedSkillAtPoint` | callback `on_queued_skill_at_point` / `on_s2c_queued_skill_at_point` | helper `send_queued_skill_at_point` / `send_s2c_queued_skill_at_point`
- **TypeScript SDK:** type `S2CQueuedSkillAtPoint` | callback `onQueuedSkillAtPoint` / `onS2CQueuedSkillAtPoint` | helper `sendQueuedSkillAtPoint` / `sendS2CQueuedSkillAtPoint`

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `unit_type` | `u8` | `number` |
| `unit_id` | `u32` | `number` |
| `skill` | `u32` | `number` |
| `level` | `u8` | `number` |
| `x` | `u16` | `number` |
| `y` | `u16` | `number` |
| `item_effect` | `u16` | `number` |

```text
[0] abi_ver: u8 = 1 | [1] dir: u8 = 1 (S2C) | [2] opcode: u8 = 0x9A
  [3] unit_type: u8
  [4..8] unit_id: u32 LE
  [8..12] skill: u32 LE
  [12] level: u8
  [13..15] x: u16 LE
  [15..17] y: u16 LE
  [17..19] item_effect: u16 LE
Total size: 19 bytes (fixed little-endian)
```

### S2C 0xA3: QueueSkillEvent

- **Opcode:** `0xA3` (`163`) | **Snake name:** `queue_skill_event` | **Status:** `typed` | **Owner:** `direct`
- **Rust SDK (`d2r-mod-sdk`):** struct `s2c::QueueSkillEvent` | callback `on_queue_skill_event` / `on_s2c_queue_skill_event` | helper `send_queue_skill_event` / `send_s2c_queue_skill_event`
- **TypeScript SDK:** type `S2CQueueSkillEvent` | callback `onQueueSkillEvent` / `onS2CQueueSkillEvent` | helper `sendQueueSkillEvent` / `sendS2CQueueSkillEvent`
- **Catalogue note:** `param`: Volcano's random value (also its missile's target X), the assassin progressive-charge release value, 0 for Thunder Storm bolts, periodic random missiles and Druid vine cycles. `target_id` is -1 without a target.

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `param` | `u8` | `number` |
| `skill` | `u16` | `number` |
| `level` | `u16` | `number` |
| `unit_type` | `u8` | `number` |
| `unit_id` | `u32` | `number` |
| `target_type` | `u8` | `number` |
| `target_id` | `u32` | `number` |
| `x` | `u32` | `number` |
| `y` | `u32` | `number` |

```text
[0] abi_ver: u8 = 1 | [1] dir: u8 = 1 (S2C) | [2] opcode: u8 = 0xA3
  [3] param: u8
  [4..6] skill: u16 LE
  [6..8] level: u16 LE
  [8] unit_type: u8
  [9..13] unit_id: u32 LE
  [13] target_type: u8
  [14..18] target_id: u32 LE
  [18..22] x: u32 LE
  [22..26] y: u32 LE
Total size: 26 bytes (fixed little-endian)
```

### S2C 0xA5: QueueSkillStop

- **Opcode:** `0xA5` (`165`) | **Snake name:** `queue_skill_stop` | **Status:** `typed` | **Owner:** `direct`
- **Rust SDK (`d2r-mod-sdk`):** struct `s2c::QueueSkillStop` | callback `on_queue_skill_stop` / `on_s2c_queue_skill_stop` | helper `send_queue_skill_stop` / `send_s2c_queue_skill_stop`
- **TypeScript SDK:** type `S2CQueueSkillStop` | callback `onQueueSkillStop` / `onS2CQueueSkillStop` | helper `sendQueueSkillStop` / `sendS2CQueueSkillStop`
- **Catalogue note:** Also clears the skill_move state; sent when a skill bar or skill palette (charge) skill stops.

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `unit_type` | `u8` | `number` |
| `unit_id` | `u32` | `number` |
| `skill` | `u16` | `number` |

```text
[0] abi_ver: u8 = 1 | [1] dir: u8 = 1 (S2C) | [2] opcode: u8 = 0xA5
  [3] unit_type: u8
  [4..8] unit_id: u32 LE
  [8..10] skill: u16 LE
Total size: 10 bytes (fixed little-endian)
```

### S2C 0xA7: DelayedState

- **Opcode:** `0xA7` (`167`) | **Snake name:** `delayed_state` | **Status:** `typed` | **Owner:** `direct`
- **Rust SDK (`d2r-mod-sdk`):** struct `s2c::DelayedState` | callback `on_delayed_state` / `on_s2c_delayed_state` | helper `send_delayed_state` / `send_s2c_delayed_state`
- **TypeScript SDK:** type `S2CDelayedState` | callback `onDelayedState` / `onS2CDelayedState` | helper `sendDelayedState` / `sendS2CDelayedState`

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `unit_type` | `u8` | `number` |
| `unit_id` | `u32` | `number` |
| `state` | `u8` | `number` |

```text
[0] abi_ver: u8 = 1 | [1] dir: u8 = 1 (S2C) | [2] opcode: u8 = 0xA7
  [3] unit_type: u8
  [4..8] unit_id: u32 LE
  [8] state: u8
Total size: 9 bytes (fixed little-endian)
```

### S2C 0xA8: SetState

- **Opcode:** `0xA8` (`168`) | **Snake name:** `set_state` | **Status:** `typed` | **Owner:** `direct`
- **Rust SDK (`d2r-mod-sdk`):** struct `s2c::SetState` | callback `on_set_state` / `on_s2c_set_state` | helper `send_set_state` / `send_s2c_set_state`
- **TypeScript SDK:** type `S2CSetState` | callback `onSetState` / `onS2CSetState` | helper `sendSetState` / `sendS2CSetState`
- **Host bitstream decode/re-encode:** When `itemstatcost.txt` `SendWidth` tables are loaded, trailing `decoded_stats: Option<Vec<DecodedStateStat>>` carries [`DecodedStateStat`](#decoded-decodedstatestat) entries. Mutating `decoded_stats` and returning `PacketVerdict::Modify` re-encodes `stats` automatically.

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `unit_type` | `u8` | `number` |
| `unit_id` | `u32` | `number` |
| `state` | `u8` | `number` |
| `stats` | `Vec<u8>` | `number[]` |
| `decoded_stats` | `Option<Vec<DecodedStateStat>>` | `DecodedStateStat[]` (optional) |

```text
[0] abi_ver: u8 = 1 | [1] dir: u8 = 1 (S2C) | [2] opcode: u8 = 0xA8
  [3] unit_type: u8
  [4..8] unit_id: u32 LE
  [8] state: u8
  [9+] stats: u16 LE len + bytes
  [var] decoded_stats: u8 (0|1) + Vec<DecodedStateStat>
Total size: variable-length little-endian (header + fields above)
```

### S2C 0xA9: EndState

- **Opcode:** `0xA9` (`169`) | **Snake name:** `end_state` | **Status:** `typed` | **Owner:** `direct`
- **Rust SDK (`d2r-mod-sdk`):** struct `s2c::EndState` | callback `on_end_state` / `on_s2c_end_state` | helper `send_end_state` / `send_s2c_end_state`
- **TypeScript SDK:** type `S2CEndState` | callback `onEndState` / `onS2CEndState` | helper `sendEndState` / `sendS2CEndState`

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `unit_type` | `u8` | `number` |
| `unit_id` | `u32` | `number` |
| `state` | `u8` | `number` |

```text
[0] abi_ver: u8 = 1 | [1] dir: u8 = 1 (S2C) | [2] opcode: u8 = 0xA9
  [3] unit_type: u8
  [4..8] unit_id: u32 LE
  [8] state: u8
Total size: 9 bytes (fixed little-endian)
```

### S2C 0xAA: AddState

- **Opcode:** `0xAA` (`170`) | **Snake name:** `add_state` | **Status:** `typed` | **Owner:** `direct`
- **Rust SDK (`d2r-mod-sdk`):** struct `s2c::AddState` | callback `on_add_state` / `on_s2c_add_state` | helper `send_add_state` / `send_s2c_add_state`
- **TypeScript SDK:** type `S2CAddState` | callback `onAddState` / `onS2CAddState` | helper `sendAddState` / `sendS2CAddState`
- **Host bitstream decode/re-encode:** When `itemstatcost.txt` `SendWidth` tables are loaded, trailing `decoded_states: Option<Vec<DecodedUnitState>>` carries [`DecodedUnitState`](#decoded-decodedunitstate) entries. Mutating `decoded_states` and returning `PacketVerdict::Modify` re-encodes `stats` automatically.

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `unit_type` | `u8` | `number` |
| `unit_id` | `u32` | `number` |
| `stats` | `Vec<u8>` | `number[]` |
| `decoded_states` | `Option<Vec<DecodedUnitState>>` | `DecodedUnitState[]` (optional) |

```text
[0] abi_ver: u8 = 1 | [1] dir: u8 = 1 (S2C) | [2] opcode: u8 = 0xAA
  [3] unit_type: u8
  [4..8] unit_id: u32 LE
  [8+] stats: u16 LE len + bytes
  [var] decoded_states: u8 (0|1) + Vec<DecodedUnitState>
Total size: variable-length little-endian (header + fields above)
```

### S2C 0xAB: UnitHeal

- **Opcode:** `0xAB` (`171`) | **Snake name:** `unit_heal` | **Status:** `typed` | **Owner:** `direct`
- **Rust SDK (`d2r-mod-sdk`):** struct `s2c::UnitHeal` | callback `on_unit_heal` / `on_s2c_unit_heal` | helper `send_unit_heal` / `send_s2c_unit_heal`
- **TypeScript SDK:** type `S2CUnitHeal` | callback `onUnitHeal` / `onS2CUnitHeal` | helper `sendUnitHeal` / `sendS2CUnitHeal`

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `unit_type` | `u8` | `number` |
| `unit_id` | `u32` | `number` |
| `life` | `u8` | `number` |

```text
[0] abi_ver: u8 = 1 | [1] dir: u8 = 1 (S2C) | [2] opcode: u8 = 0xAB
  [3] unit_type: u8
  [4..8] unit_id: u32 LE
  [8] life: u8
Total size: 9 bytes (fixed little-endian)
```


## Subsystem: Items and Equipment

Ground/owned item packets (0x9C/0x9D), item stats/flags, stackables, scrolls, weapon switch, and runes.

| Opcode | Packet Name | Status | Owner | Fields | TS Callback | Rust Callback |
| --- | --- | --- | --- | --- | --- | --- |
| [`0x19`](#s2c-0x19-goldsmall) | `GoldSmall` (`gold_small`) | `typed` | `direct` | 1 | `onGoldSmall` / `onS2CGoldSmall` | `on_gold_small` / `on_s2c_gold_small` |
| [`0x3E`](#s2c-0x3e-itemstats) | `ItemStats` (`item_stats`) | `typed` | `direct` | 1 | `onItemStats` / `onS2CItemStats` | `on_item_stats` / `on_s2c_item_stats` |
| [`0x3F`](#s2c-0x3f-usestackableitem) | `UseStackableItem` (`use_stackable_item`) | `typed` | `direct` | 3 | `onUseStackableItem` / `onS2CUseStackableItem` | `on_use_stackable_item` / `on_s2c_use_stackable_item` |
| [`0x40`](#s2c-0x40-itemflag) | `ItemFlag` (`item_flag`) | `typed` | `direct` | 3 | `onItemFlag` / `onS2CItemFlag` | `on_item_flag` / `on_s2c_item_flag` |
| [`0x42`](#s2c-0x42-clearcursor) | `ClearCursor` (`clear_cursor`) | `typed` | `direct` | 2 | `onClearCursor` / `onS2CClearCursor` | `on_clear_cursor` / `on_s2c_clear_cursor` |
| [`0x7C`](#s2c-0x7c-usescroll) | `UseScroll` (`use_scroll`) | `typed` | `direct` | 2 | `onUseScroll` / `onS2CUseScroll` | `on_use_scroll` / `on_s2c_use_scroll` |
| [`0x7D`](#s2c-0x7d-setitemstate) | `SetItemState` (`set_item_state`) | `typed` | `direct` | 5 | `onSetItemState` / `onS2CSetItemState` | `on_set_item_state` / `on_s2c_set_item_state` |
| [`0x97`](#s2c-0x97-weaponswitch) | `WeaponSwitch` (`weapon_switch`) | `typed` | `direct` | 0 | `onWeaponSwitch` / `onS2CWeaponSwitch` | `on_weapon_switch` / `on_s2c_weapon_switch` |
| [`0x9C`](#s2c-0x9c-itemworld) | `ItemWorld` (`item_world`) | `typed` | `direct` | 5 | `onItemWorld` / `onS2CItemWorld` | `on_item_world` / `on_s2c_item_world` |
| [`0x9D`](#s2c-0x9d-itemowned) | `ItemOwned` (`item_owned`) | `typed` | `direct` | 7 | `onItemOwned` / `onS2CItemOwned` | `on_item_owned` / `on_s2c_item_owned` |
| [`0xA6`](#s2c-0xa6-runerecord) | `RuneRecord` (`rune_record`) | `typed` | `direct` | 3 | `onRuneRecord` / `onS2CRuneRecord` | `on_rune_record` / `on_s2c_rune_record` |

### S2C 0x19: GoldSmall

- **Opcode:** `0x19` (`25`) | **Snake name:** `gold_small` | **Status:** `typed` | **Owner:** `direct`
- **Rust SDK (`d2r-mod-sdk`):** struct `s2c::GoldSmall` | callback `on_gold_small` / `on_s2c_gold_small` | helper `send_gold_small` / `send_s2c_gold_small`
- **TypeScript SDK:** type `S2CGoldSmall` | callback `onGoldSmall` / `onS2CGoldSmall` | helper `sendGoldSmall` / `sendS2CGoldSmall`

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `amount` | `u8` | `number` |

```text
[0] abi_ver: u8 = 1 | [1] dir: u8 = 1 (S2C) | [2] opcode: u8 = 0x19
  [3] amount: u8
Total size: 4 bytes (fixed little-endian)
```

### S2C 0x3E: ItemStats

- **Opcode:** `0x3E` (`62`) | **Snake name:** `item_stats` | **Status:** `typed` | **Owner:** `direct`
- **Rust SDK (`d2r-mod-sdk`):** struct `s2c::ItemStats` | callback `on_item_stats` / `on_s2c_item_stats` | helper `send_item_stats` / `send_s2c_item_stats`
- **TypeScript SDK:** type `S2CItemStats` | callback `onItemStats` / `onS2CItemStats` | helper `sendItemStats` / `sendS2CItemStats`
- **Catalogue note:** Item stat update; `data` is the stat bit stream (item_commands).

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `data` | `Vec<u8>` | `number[]` |

```text
[0] abi_ver: u8 = 1 | [1] dir: u8 = 1 (S2C) | [2] opcode: u8 = 0x3E
  [3+] data: u16 LE len + bytes
Total size: variable-length little-endian (header + fields above)
```

### S2C 0x3F: UseStackableItem

- **Opcode:** `0x3F` (`63`) | **Snake name:** `use_stackable_item` | **Status:** `typed` | **Owner:** `direct`
- **Rust SDK (`d2r-mod-sdk`):** struct `s2c::UseStackableItem` | callback `on_use_stackable_item` / `on_s2c_use_stackable_item` | helper `send_use_stackable_item` / `send_s2c_use_stackable_item`
- **TypeScript SDK:** type `S2CUseStackableItem` | callback `onUseStackableItem` / `onS2CUseStackableItem` | helper `sendUseStackableItem` / `sendS2CUseStackableItem`

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `cursor` | `u8` | `number` |
| `item_id` | `u32` | `number` |
| `skill` | `u16` | `number` |

```text
[0] abi_ver: u8 = 1 | [1] dir: u8 = 1 (S2C) | [2] opcode: u8 = 0x3F
  [3] cursor: u8
  [4..8] item_id: u32 LE
  [8..10] skill: u16 LE
Total size: 10 bytes (fixed little-endian)
```

### S2C 0x40: ItemFlag

- **Opcode:** `0x40` (`64`) | **Snake name:** `item_flag` | **Status:** `typed` | **Owner:** `direct`
- **Rust SDK (`d2r-mod-sdk`):** struct `s2c::ItemFlag` | callback `on_item_flag` / `on_s2c_item_flag` | helper `send_item_flag` / `send_s2c_item_flag`
- **TypeScript SDK:** type `S2CItemFlag` | callback `onItemFlag` / `onS2CItemFlag` | helper `sendItemFlag` / `sendS2CItemFlag`

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `item_id` | `u32` | `number` |
| `flag` | `u32` | `number` |
| `set` | `u32` | `number` |

```text
[0] abi_ver: u8 = 1 | [1] dir: u8 = 1 (S2C) | [2] opcode: u8 = 0x40
  [3..7] item_id: u32 LE
  [7..11] flag: u32 LE
  [11..15] set: u32 LE
Total size: 15 bytes (fixed little-endian)
```

### S2C 0x42: ClearCursor

- **Opcode:** `0x42` (`66`) | **Snake name:** `clear_cursor` | **Status:** `typed` | **Owner:** `direct`
- **Rust SDK (`d2r-mod-sdk`):** struct `s2c::ClearCursor` | callback `on_clear_cursor` / `on_s2c_clear_cursor` | helper `send_clear_cursor` / `send_s2c_clear_cursor`
- **TypeScript SDK:** type `S2CClearCursor` | callback `onClearCursor` / `onS2CClearCursor` | helper `sendClearCursor` / `sendS2CClearCursor`

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `unit_type` | `u8` | `number` |
| `unit_id` | `u32` | `number` |

```text
[0] abi_ver: u8 = 1 | [1] dir: u8 = 1 (S2C) | [2] opcode: u8 = 0x42
  [3] unit_type: u8
  [4..8] unit_id: u32 LE
Total size: 8 bytes (fixed little-endian)
```

### S2C 0x7C: UseScroll

- **Opcode:** `0x7C` (`124`) | **Snake name:** `use_scroll` | **Status:** `typed` | **Owner:** `direct`
- **Rust SDK (`d2r-mod-sdk`):** struct `s2c::UseScroll` | callback `on_use_scroll` / `on_s2c_use_scroll` | helper `send_use_scroll` / `send_s2c_use_scroll`
- **TypeScript SDK:** type `S2CUseScroll` | callback `onUseScroll` / `onS2CUseScroll` | helper `sendUseScroll` / `sendS2CUseScroll`

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `unit_type` | `u8` | `number` |
| `item_id` | `u32` | `number` |

```text
[0] abi_ver: u8 = 1 | [1] dir: u8 = 1 (S2C) | [2] opcode: u8 = 0x7C
  [3] unit_type: u8
  [4..8] item_id: u32 LE
Total size: 8 bytes (fixed little-endian)
```

### S2C 0x7D: SetItemState

- **Opcode:** `0x7D` (`125`) | **Snake name:** `set_item_state` | **Status:** `typed` | **Owner:** `direct`
- **Rust SDK (`d2r-mod-sdk`):** struct `s2c::SetItemState` | callback `on_set_item_state` / `on_s2c_set_item_state` | helper `send_set_item_state` / `send_s2c_set_item_state`
- **TypeScript SDK:** type `S2CSetItemState` | callback `onSetItemState` / `onS2CSetItemState` | helper `sendSetItemState` / `sendS2CSetItemState`

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `unit_type` | `u8` | `number` |
| `unit_id` | `u32` | `number` |
| `item_id` | `u32` | `number` |
| `flag` | `u32` | `number` |
| `set` | `u32` | `number` |

```text
[0] abi_ver: u8 = 1 | [1] dir: u8 = 1 (S2C) | [2] opcode: u8 = 0x7D
  [3] unit_type: u8
  [4..8] unit_id: u32 LE
  [8..12] item_id: u32 LE
  [12..16] flag: u32 LE
  [16..20] set: u32 LE
Total size: 20 bytes (fixed little-endian)
```

### S2C 0x97: WeaponSwitch

- **Opcode:** `0x97` (`151`) | **Snake name:** `weapon_switch` | **Status:** `typed` | **Owner:** `direct`
- **Rust SDK (`d2r-mod-sdk`):** struct `s2c::WeaponSwitch` | callback `on_weapon_switch` / `on_s2c_weapon_switch` | helper `send_weapon_switch` / `send_s2c_weapon_switch`
- **TypeScript SDK:** type `S2CWeaponSwitch` | callback `onWeaponSwitch` / `onS2CWeaponSwitch` | helper `sendWeaponSwitch` / `sendS2CWeaponSwitch`

*No payload fields (3-byte binary header only).*

```text
[0] abi_ver: u8 = 1 | [1] dir: u8 = 1 (S2C) | [2] opcode: u8 = 0x97
Total size: 3 bytes (header only)
```

### S2C 0x9C: ItemWorld

- **Opcode:** `0x9C` (`156`) | **Snake name:** `item_world` | **Status:** `typed` | **Owner:** `direct`
- **Rust SDK (`d2r-mod-sdk`):** struct `s2c::ItemWorld` | callback `on_item_world` / `on_s2c_item_world` | helper `send_item_world` / `send_s2c_item_world`
- **TypeScript SDK:** type `S2CItemWorld` | callback `onItemWorld` / `onS2CItemWorld` | helper `sendItemWorld` / `sendS2CItemWorld`
- **Catalogue note:** `bits` is the item bit stream (items).
- **Host bitstream decode/re-encode:** When `.txt` tables are loaded (`ModPacketTables` / `ClientModPacketTables`), trailing `decoded: Option<DecodedItem>` (`0` = absent, `1` + binary [`DecodedItem`](#decoded-decodeditem)) carries full item fields and stats. Mutating `decoded` and returning `PacketVerdict::Modify` re-encodes `bits`, `item_id`, and `action` via `encode_s2c_bytes_from_bin_with_tables`.

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `action` | `u8` | `number` |
| `component` | `u8` | `number` |
| `item_id` | `u32` | `number` |
| `bits` | `Vec<u8>` | `number[]` |
| `decoded` | `Option<DecodedItem>` | `DecodedItem` (optional) |

```text
[0] abi_ver: u8 = 1 | [1] dir: u8 = 1 (S2C) | [2] opcode: u8 = 0x9C
  [3] action: u8
  [4] component: u8
  [5..9] item_id: u32 LE
  [9+] bits: u16 LE len + bytes
  [var] decoded: u8 (0|1) + DecodedItem
Total size: variable-length little-endian (header + fields above)
```

### S2C 0x9D: ItemOwned

- **Opcode:** `0x9D` (`157`) | **Snake name:** `item_owned` | **Status:** `typed` | **Owner:** `direct`
- **Rust SDK (`d2r-mod-sdk`):** struct `s2c::ItemOwned` | callback `on_item_owned` / `on_s2c_item_owned` | helper `send_item_owned` / `send_s2c_item_owned`
- **TypeScript SDK:** type `S2CItemOwned` | callback `onItemOwned` / `onS2CItemOwned` | helper `sendItemOwned` / `sendS2CItemOwned`
- **Catalogue note:** `bits` is the item bit stream (items).
- **Host bitstream decode/re-encode:** When `.txt` tables are loaded (`ModPacketTables` / `ClientModPacketTables`), trailing `decoded: Option<DecodedItem>` carries full item fields alongside `owner_type`/`owner_id`. Mutating `decoded` and returning `PacketVerdict::Modify` re-encodes `bits`, `item_id`, and `action` via `encode_s2c_bytes_from_bin_with_tables`.

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `action` | `u8` | `number` |
| `component` | `u8` | `number` |
| `item_id` | `u32` | `number` |
| `owner_type` | `u8` | `number` |
| `owner_id` | `u32` | `number` |
| `bits` | `Vec<u8>` | `number[]` |
| `decoded` | `Option<DecodedItem>` | `DecodedItem` (optional) |

```text
[0] abi_ver: u8 = 1 | [1] dir: u8 = 1 (S2C) | [2] opcode: u8 = 0x9D
  [3] action: u8
  [4] component: u8
  [5..9] item_id: u32 LE
  [9] owner_type: u8
  [10..14] owner_id: u32 LE
  [14+] bits: u16 LE len + bytes
  [var] decoded: u8 (0|1) + DecodedItem
Total size: variable-length little-endian (header + fields above)
```

### S2C 0xA6: RuneRecord

- **Opcode:** `0xA6` (`166`) | **Snake name:** `rune_record` | **Status:** `typed` | **Owner:** `direct`
- **Rust SDK (`d2r-mod-sdk`):** struct `s2c::RuneRecord` | callback `on_rune_record` / `on_s2c_rune_record` | helper `send_rune_record` / `send_s2c_rune_record`
- **TypeScript SDK:** type `S2CRuneRecord` | callback `onRuneRecord` / `onS2CRuneRecord` | helper `sendRuneRecord` / `sendS2CRuneRecord`
- **Catalogue note:** A runes.txt record push: only `action` 0 is meaningful; `record` is the 0x120-byte row stored at `record_id`. The server never sends it.

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `action` | `u8` | `number` |
| `record_id` | `u16` | `number` |
| `record` | `Vec<u8>` | `number[]` |

```text
[0] abi_ver: u8 = 1 | [1] dir: u8 = 1 (S2C) | [2] opcode: u8 = 0xA6
  [3] action: u8
  [4..6] record_id: u16 LE
  [6+] record: u16 LE len + bytes
Total size: variable-length little-endian (header + fields above)
```


## Subsystem: NPC, Vendor and Trade

NPC menus, shop transactions, mercenary hire rosters, trade window state, and trade gold updates.

| Opcode | Packet Name | Status | Owner | Fields | TS Callback | Rust Callback |
| --- | --- | --- | --- | --- | --- | --- |
| [`0x27`](#s2c-0x27-npcinfo) | `NpcInfo` (`npc_info`) | `typed` | `direct` | 5 | `onNpcInfo` / `onS2CNpcInfo` | `on_npc_info` / `on_s2c_npc_info` |
| [`0x2A`](#s2c-0x2a-npctransaction) | `NpcTransaction` (`npc_transaction`) | `typed` | `direct` | 5 | `onNpcTransaction` / `onS2CNpcTransaction` | `on_npc_transaction` / `on_s2c_npc_transaction` |
| [`0x4E`](#s2c-0x4e-mercforhire) | `MercForHire` (`merc_for_hire`) | `typed` | `direct` | 2 | `onMercForHire` / `onS2CMercForHire` | `on_merc_for_hire` / `on_s2c_merc_for_hire` |
| [`0x4F`](#s2c-0x4f-mercliststart) | `MercListStart` (`merc_list_start`) | `typed` | `direct` | 0 | `onMercListStart` / `onS2CMercListStart` | `on_merc_list_start` / `on_s2c_merc_list_start` |
| [`0x62`](#s2c-0x62-interactiontarget) | `InteractionTarget` (`interaction_target`) | `typed` | `direct` | 3 | `onInteractionTarget` / `onS2CInteractionTarget` | `on_interaction_target` / `on_s2c_interaction_target` |
| [`0x77`](#s2c-0x77-tradeaction) | `TradeAction` (`trade_action`) | `typed` | `direct` | 1 | `onTradeAction` / `onS2CTradeAction` | `on_trade_action` / `on_s2c_trade_action` |
| [`0x78`](#s2c-0x78-tradeaccepted) | `TradeAccepted` (`trade_accepted`) | `typed` | `direct` | 2 | `onTradeAccepted` / `onS2CTradeAccepted` | `on_trade_accepted` / `on_s2c_trade_accepted` |
| [`0x79`](#s2c-0x79-tradegold) | `TradeGold` (`trade_gold`) | `typed` | `direct` | 2 | `onTradeGold` / `onS2CTradeGold` | `on_trade_gold` / `on_s2c_trade_gold` |
| [`0x8A`](#s2c-0x8a-npcwantsinteract) | `NpcWantsInteract` (`npc_wants_interact`) | `typed` | `direct` | 2 | `onNpcWantsInteract` / `onS2CNpcWantsInteract` | `on_npc_wants_interact` / `on_s2c_npc_wants_interact` |
| [`0x91`](#s2c-0x91-actnpcflags) | `ActNpcFlags` (`act_npc_flags`) | `typed` | `direct` | 2 | `onActNpcFlags` / `onS2CActNpcFlags` | `on_act_npc_flags` / `on_s2c_act_npc_flags` |
| [`0x92`](#s2c-0x92-tradeunit) | `TradeUnit` (`trade_unit`) | `typed` | `direct` | 2 | `onTradeUnit` / `onS2CTradeUnit` | `on_trade_unit` / `on_s2c_trade_unit` |
| [`0x9B`](#s2c-0x9b-mercrevivecost) | `MercReviveCost` (`merc_revive_cost`) | `typed` | `direct` | 2 | `onMercReviveCost` / `onS2CMercReviveCost` | `on_merc_revive_cost` / `on_s2c_merc_revive_cost` |

### S2C 0x27: NpcInfo

- **Opcode:** `0x27` (`39`) | **Snake name:** `npc_info` | **Status:** `typed` | **Owner:** `direct`
- **Rust SDK (`d2r-mod-sdk`):** struct `s2c::NpcInfo` | callback `on_npc_info` / `on_s2c_npc_info` | helper `send_npc_info` / `send_s2c_npc_info`
- **TypeScript SDK:** type `S2CNpcInfo` | callback `onNpcInfo` / `onS2CNpcInfo` | helper `sendNpcInfo` / `sendS2CNpcInfo`
- **Catalogue note:** The menu list: count, padding, eight menu entries (menu, padding, string id).

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `unit_type` | `u8` | `number` |
| `unit_id` | `u32` | `number` |
| `count` | `u8` | `number` |
| `padding` | `u8` | `number` |
| `entries` | `Vec<NpcMenuEntry>` | `NpcMenuEntry[]` |

```text
[0] abi_ver: u8 = 1 | [1] dir: u8 = 1 (S2C) | [2] opcode: u8 = 0x27
  [3] unit_type: u8
  [4..8] unit_id: u32 LE
  [8] count: u8
  [9] padding: u8
  [10+] entries: u16 LE count + NpcMenuEntry[]
Total size: variable-length little-endian (header + fields above)
```

### S2C 0x2A: NpcTransaction

- **Opcode:** `0x2A` (`42`) | **Snake name:** `npc_transaction` | **Status:** `typed` | **Owner:** `direct`
- **Rust SDK (`d2r-mod-sdk`):** struct `s2c::NpcTransaction` | callback `on_npc_transaction` / `on_s2c_npc_transaction` | helper `send_npc_transaction` / `send_s2c_npc_transaction`
- **TypeScript SDK:** type `S2CNpcTransaction` | callback `onNpcTransaction` / `onS2CNpcTransaction` | helper `sendNpcTransaction` / `sendS2CNpcTransaction`
- **Catalogue note:** Bytes 0x03-0x06 are unset (any value); the client reads `result` and `unit_id`.

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `transaction_type` | `u8` | `number` |
| `result` | `u8` | `number` |
| `pad_03` | `u32` | `number` |
| `unit_id` | `u32` | `number` |
| `gold` | `u32` | `number` |

```text
[0] abi_ver: u8 = 1 | [1] dir: u8 = 1 (S2C) | [2] opcode: u8 = 0x2A
  [3] transaction_type: u8
  [4] result: u8
  [5..9] pad_03: u32 LE
  [9..13] unit_id: u32 LE
  [13..17] gold: u32 LE
Total size: 17 bytes (fixed little-endian)
```

### S2C 0x4E: MercForHire

- **Opcode:** `0x4E` (`78`) | **Snake name:** `merc_for_hire` | **Status:** `typed` | **Owner:** `direct`
- **Rust SDK (`d2r-mod-sdk`):** struct `s2c::MercForHire` | callback `on_merc_for_hire` / `on_s2c_merc_for_hire` | helper `send_merc_for_hire` / `send_s2c_merc_for_hire`
- **TypeScript SDK:** type `S2CMercForHire` | callback `onMercForHire` / `onS2CMercForHire` | helper `sendMercForHire` / `sendS2CMercForHire`

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `name_id` | `u16` | `number` |
| `seed` | `u32` | `number` |

```text
[0] abi_ver: u8 = 1 | [1] dir: u8 = 1 (S2C) | [2] opcode: u8 = 0x4E
  [3..5] name_id: u16 LE
  [5..9] seed: u32 LE
Total size: 9 bytes (fixed little-endian)
```

### S2C 0x4F: MercListStart

- **Opcode:** `0x4F` (`79`) | **Snake name:** `merc_list_start` | **Status:** `typed` | **Owner:** `direct`
- **Rust SDK (`d2r-mod-sdk`):** struct `s2c::MercListStart` | callback `on_merc_list_start` / `on_s2c_merc_list_start` | helper `send_merc_list_start` / `send_s2c_merc_list_start`
- **TypeScript SDK:** type `S2CMercListStart` | callback `onMercListStart` / `onS2CMercListStart` | helper `sendMercListStart` / `sendS2CMercListStart`

*No payload fields (3-byte binary header only).*

```text
[0] abi_ver: u8 = 1 | [1] dir: u8 = 1 (S2C) | [2] opcode: u8 = 0x4F
Total size: 3 bytes (header only)
```

### S2C 0x62: InteractionTarget

- **Opcode:** `0x62` (`98`) | **Snake name:** `interaction_target` | **Status:** `typed` | **Owner:** `direct`
- **Rust SDK (`d2r-mod-sdk`):** struct `s2c::InteractionTarget` | callback `on_interaction_target` / `on_s2c_interaction_target` | helper `send_interaction_target` / `send_s2c_interaction_target`
- **TypeScript SDK:** type `S2CInteractionTarget` | callback `onInteractionTarget` / `onS2CInteractionTarget` | helper `sendInteractionTarget` / `sendS2CInteractionTarget`
- **Catalogue note:** Byte 0x06 is unset (any value); the client reads the unit.

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `unit_type` | `u8` | `number` |
| `unit_id` | `u32` | `number` |
| `pad_06` | `u8` | `number` |

```text
[0] abi_ver: u8 = 1 | [1] dir: u8 = 1 (S2C) | [2] opcode: u8 = 0x62
  [3] unit_type: u8
  [4..8] unit_id: u32 LE
  [8] pad_06: u8
Total size: 9 bytes (fixed little-endian)
```

### S2C 0x77: TradeAction

- **Opcode:** `0x77` (`119`) | **Snake name:** `trade_action` | **Status:** `typed` | **Owner:** `direct`
- **Rust SDK (`d2r-mod-sdk`):** struct `s2c::TradeAction` | callback `on_trade_action` / `on_s2c_trade_action` | helper `send_trade_action` / `send_s2c_trade_action`
- **TypeScript SDK:** type `S2CTradeAction` | callback `onTradeAction` / `onS2CTradeAction` | helper `sendTradeAction` / `sendS2CTradeAction`

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `action` | `u8` | `number` |

```text
[0] abi_ver: u8 = 1 | [1] dir: u8 = 1 (S2C) | [2] opcode: u8 = 0x77
  [3] action: u8
Total size: 4 bytes (fixed little-endian)
```

### S2C 0x78: TradeAccepted

- **Opcode:** `0x78` (`120`) | **Snake name:** `trade_accepted` | **Status:** `typed` | **Owner:** `direct`
- **Rust SDK (`d2r-mod-sdk`):** struct `s2c::TradeAccepted` | callback `on_trade_accepted` / `on_s2c_trade_accepted` | helper `send_trade_accepted` / `send_s2c_trade_accepted`
- **TypeScript SDK:** type `S2CTradeAccepted` | callback `onTradeAccepted` / `onS2CTradeAccepted` | helper `sendTradeAccepted` / `sendS2CTradeAccepted`

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `name` | `Vec<u8>` | `number[]` |
| `player_id` | `u32` | `number` |

```text
[0] abi_ver: u8 = 1 | [1] dir: u8 = 1 (S2C) | [2] opcode: u8 = 0x78
  [3+] name: u16 LE len + bytes
  [var] player_id: u32 LE
Total size: variable-length little-endian (header + fields above)
```

### S2C 0x79: TradeGold

- **Opcode:** `0x79` (`121`) | **Snake name:** `trade_gold` | **Status:** `typed` | **Owner:** `direct`
- **Rust SDK (`d2r-mod-sdk`):** struct `s2c::TradeGold` | callback `on_trade_gold` / `on_s2c_trade_gold` | helper `send_trade_gold` / `send_s2c_trade_gold`
- **TypeScript SDK:** type `S2CTradeGold` | callback `onTradeGold` / `onS2CTradeGold` | helper `sendTradeGold` / `sendS2CTradeGold`

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `own_gold` | `u8` | `number` |
| `gold` | `u32` | `number` |

```text
[0] abi_ver: u8 = 1 | [1] dir: u8 = 1 (S2C) | [2] opcode: u8 = 0x79
  [3] own_gold: u8
  [4..8] gold: u32 LE
Total size: 8 bytes (fixed little-endian)
```

### S2C 0x8A: NpcWantsInteract

- **Opcode:** `0x8A` (`138`) | **Snake name:** `npc_wants_interact` | **Status:** `typed` | **Owner:** `direct`
- **Rust SDK (`d2r-mod-sdk`):** struct `s2c::NpcWantsInteract` | callback `on_npc_wants_interact` / `on_s2c_npc_wants_interact` | helper `send_npc_wants_interact` / `send_s2c_npc_wants_interact`
- **TypeScript SDK:** type `S2CNpcWantsInteract` | callback `onNpcWantsInteract` / `onS2CNpcWantsInteract` | helper `sendNpcWantsInteract` / `sendS2CNpcWantsInteract`
- **Catalogue note:** The 6-byte width places the GUID at 0x02.

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `unit_type` | `u8` | `number` |
| `unit_id` | `u32` | `number` |

```text
[0] abi_ver: u8 = 1 | [1] dir: u8 = 1 (S2C) | [2] opcode: u8 = 0x8A
  [3] unit_type: u8
  [4..8] unit_id: u32 LE
Total size: 8 bytes (fixed little-endian)
```

### S2C 0x91: ActNpcFlags

- **Opcode:** `0x91` (`145`) | **Snake name:** `act_npc_flags` | **Status:** `typed` | **Owner:** `direct`
- **Rust SDK (`d2r-mod-sdk`):** struct `s2c::ActNpcFlags` | callback `on_act_npc_flags` / `on_s2c_act_npc_flags` | helper `send_act_npc_flags` / `send_s2c_act_npc_flags`
- **TypeScript SDK:** type `S2CActNpcFlags` | callback `onActNpcFlags` / `onS2CActNpcFlags` | helper `sendActNpcFlags` / `sendS2CActNpcFlags`

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `act` | `u8` | `number` |
| `flags` | `Vec<u16>` | `number[]` |

```text
[0] abi_ver: u8 = 1 | [1] dir: u8 = 1 (S2C) | [2] opcode: u8 = 0x91
  [3] act: u8
  [4+] flags: u16 LE count + u16[]
Total size: variable-length little-endian (header + fields above)
```

### S2C 0x92: TradeUnit

- **Opcode:** `0x92` (`146`) | **Snake name:** `trade_unit` | **Status:** `typed` | **Owner:** `direct`
- **Rust SDK (`d2r-mod-sdk`):** struct `s2c::TradeUnit` | callback `on_trade_unit` / `on_s2c_trade_unit` | helper `send_trade_unit` / `send_s2c_trade_unit`
- **TypeScript SDK:** type `S2CTradeUnit` | callback `onTradeUnit` / `onS2CTradeUnit` | helper `sendTradeUnit` / `sendS2CTradeUnit`
- **Catalogue note:** The generic 6-byte unit message, sent by the trade code.

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `unit_type` | `u8` | `number` |
| `unit_id` | `u32` | `number` |

```text
[0] abi_ver: u8 = 1 | [1] dir: u8 = 1 (S2C) | [2] opcode: u8 = 0x92
  [3] unit_type: u8
  [4..8] unit_id: u32 LE
Total size: 8 bytes (fixed little-endian)
```

### S2C 0x9B: MercReviveCost

- **Opcode:** `0x9B` (`155`) | **Snake name:** `merc_revive_cost` | **Status:** `typed` | **Owner:** `direct`
- **Rust SDK (`d2r-mod-sdk`):** struct `s2c::MercReviveCost` | callback `on_merc_revive_cost` / `on_s2c_merc_revive_cost` | helper `send_merc_revive_cost` / `send_s2c_merc_revive_cost`
- **TypeScript SDK:** type `S2CMercReviveCost` | callback `onMercReviveCost` / `onS2CMercReviveCost` | helper `sendMercReviveCost` / `sendS2CMercReviveCost`

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `name_id` | `u16` | `number` |
| `cost` | `u32` | `number` |

```text
[0] abi_ver: u8 = 1 | [1] dir: u8 = 1 (S2C) | [2] opcode: u8 = 0x9B
  [3..5] name_id: u16 LE
  [5..9] cost: u32 LE
Total size: 9 bytes (fixed little-endian)
```


## Subsystem: Party, Chat and Quests

Server chat, game events, player join/leave, party rosters, hostility relations, and quest logs/updates.

| Opcode | Packet Name | Status | Owner | Fields | TS Callback | Rust Callback |
| --- | --- | --- | --- | --- | --- | --- |
| [`0x26`](#s2c-0x26-chat) | `Chat` (`chat`) | `typed` | `direct` | 8 | `onS2CChat` | `on_s2c_chat` |
| [`0x28`](#s2c-0x28-questinfo) | `QuestInfo` (`quest_info`) | `typed` | `direct` | 4 | `onQuestInfo` / `onS2CQuestInfo` | `on_quest_info` / `on_s2c_quest_info` |
| [`0x29`](#s2c-0x29-gamequestinfo) | `GameQuestInfo` (`game_quest_info`) | `typed` | `direct` | 1 | `onGameQuestInfo` / `onS2CGameQuestInfo` | `on_game_quest_info` / `on_s2c_game_quest_info` |
| [`0x50`](#s2c-0x50-questspecial) | `QuestSpecial` (`quest_special`) | `typed` | `direct` | 2 | `onQuestSpecial` / `onS2CQuestSpecial` | `on_quest_special` / `on_s2c_quest_special` |
| [`0x52`](#s2c-0x52-questlog) | `QuestLog` (`quest_log`) | `typed` | `direct` | 1 | `onS2CQuestLog` | `on_s2c_quest_log` |
| [`0x5A`](#s2c-0x5a-gameevent) | `GameEvent` (`game_event`) | `typed` | `direct` | 2 | `onGameEvent` / `onS2CGameEvent` | `on_game_event` / `on_s2c_game_event` |
| [`0x5B`](#s2c-0x5b-playerjoined) | `PlayerJoined` (`player_joined`) | `typed` | `direct` | 9 | `onPlayerJoined` / `onS2CPlayerJoined` | `on_player_joined` / `on_s2c_player_joined` |
| [`0x5C`](#s2c-0x5c-playerleft) | `PlayerLeft` (`player_left`) | `typed` | `direct` | 1 | `onPlayerLeft` / `onS2CPlayerLeft` | `on_player_left` / `on_s2c_player_left` |
| [`0x5D`](#s2c-0x5d-questitemstate) | `QuestItemState` (`quest_item_state`) | `typed` | `direct` | 4 | `onQuestItemState` / `onS2CQuestItemState` | `on_quest_item_state` / `on_s2c_quest_item_state` |
| [`0x5E`](#s2c-0x5e-questintroflags) | `QuestIntroFlags` (`quest_intro_flags`) | `typed` | `direct` | 1 | `onQuestIntroFlags` / `onS2CQuestIntroFlags` | `on_quest_intro_flags` / `on_s2c_quest_intro_flags` |
| [`0x75`](#s2c-0x75-partyinfo) | `PartyInfo` (`party_info`) | `typed` | `direct` | 5 | `onPartyInfo` / `onS2CPartyInfo` | `on_party_info` / `on_s2c_party_info` |
| [`0x7F`](#s2c-0x7f-allypartyinfo) | `AllyPartyInfo` (`ally_party_info`) | `typed` | `direct` | 4 | `onAllyPartyInfo` / `onS2CAllyPartyInfo` | `on_ally_party_info` / `on_s2c_ally_party_info` |
| [`0x8B`](#s2c-0x8b-playerrelation) | `PlayerRelation` (`player_relation`) | `typed` | `direct` | 2 | `onPlayerRelation` / `onS2CPlayerRelation` | `on_player_relation` / `on_s2c_player_relation` |
| [`0x8C`](#s2c-0x8c-relationupdate) | `RelationUpdate` (`relation_update`) | `typed` | `direct` | 3 | `onRelationUpdate` / `onS2CRelationUpdate` | `on_relation_update` / `on_s2c_relation_update` |
| [`0x8D`](#s2c-0x8d-assignparty) | `AssignParty` (`assign_party`) | `typed` | `direct` | 2 | `onAssignParty` / `onS2CAssignParty` | `on_assign_party` / `on_s2c_assign_party` |

### S2C 0x26: Chat

- **Opcode:** `0x26` (`38`) | **Snake name:** `chat` | **Status:** `typed` | **Owner:** `direct`
- **Rust SDK (`d2r-mod-sdk`):** struct `s2c::Chat` | callback `on_s2c_chat` | helper `send_s2c_chat`
- **TypeScript SDK:** type `S2CChat` | callback `onS2CChat` | helper `sendS2CChat`

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `chat_type` | `u8` | `number` |
| `language` | `u8` | `number` |
| `unit_type` | `u8` | `number` |
| `unit_id` | `u32` | `number` |
| `message_color` | `u8` | `number` |
| `name_color` | `u8` | `number` |
| `name` | `Vec<u8>` | `number[]` |
| `message` | `Vec<u8>` | `number[]` |

```text
[0] abi_ver: u8 = 1 | [1] dir: u8 = 1 (S2C) | [2] opcode: u8 = 0x26
  [3] chat_type: u8
  [4] language: u8
  [5] unit_type: u8
  [6..10] unit_id: u32 LE
  [10] message_color: u8
  [11] name_color: u8
  [12+] name: u16 LE len + bytes
  [var] message: u16 LE len + bytes
Total size: variable-length little-endian (header + fields above)
```

### S2C 0x28: QuestInfo

- **Opcode:** `0x28` (`40`) | **Snake name:** `quest_info` | **Status:** `typed` | **Owner:** `direct`
- **Rust SDK (`d2r-mod-sdk`):** struct `s2c::QuestInfo` | callback `on_quest_info` / `on_s2c_quest_info` | helper `send_quest_info` / `send_s2c_quest_info`
- **TypeScript SDK:** type `S2CQuestInfo` | callback `onQuestInfo` / `onS2CQuestInfo` | helper `sendQuestInfo` / `sendS2CQuestInfo`

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `unit_type` | `u8` | `number` |
| `unit_id` | `u32` | `number` |
| `terminate_type` | `u8` | `number` |
| `data` | `Vec<u8>` | `number[]` |

```text
[0] abi_ver: u8 = 1 | [1] dir: u8 = 1 (S2C) | [2] opcode: u8 = 0x28
  [3] unit_type: u8
  [4..8] unit_id: u32 LE
  [8] terminate_type: u8
  [9+] data: u16 LE len + bytes
Total size: variable-length little-endian (header + fields above)
```

### S2C 0x29: GameQuestInfo

- **Opcode:** `0x29` (`41`) | **Snake name:** `game_quest_info` | **Status:** `typed` | **Owner:** `direct`
- **Rust SDK (`d2r-mod-sdk`):** struct `s2c::GameQuestInfo` | callback `on_game_quest_info` / `on_s2c_game_quest_info` | helper `send_game_quest_info` / `send_s2c_game_quest_info`
- **TypeScript SDK:** type `S2CGameQuestInfo` | callback `onGameQuestInfo` / `onS2CGameQuestInfo` | helper `sendGameQuestInfo` / `sendS2CGameQuestInfo`

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `data` | `Vec<u8>` | `number[]` |

```text
[0] abi_ver: u8 = 1 | [1] dir: u8 = 1 (S2C) | [2] opcode: u8 = 0x29
  [3+] data: u16 LE len + bytes
Total size: variable-length little-endian (header + fields above)
```

### S2C 0x50: QuestSpecial

- **Opcode:** `0x50` (`80`) | **Snake name:** `quest_special` | **Status:** `typed` | **Owner:** `direct`
- **Rust SDK (`d2r-mod-sdk`):** struct `s2c::QuestSpecial` | callback `on_quest_special` / `on_s2c_quest_special` | helper `send_quest_special` / `send_s2c_quest_special`
- **TypeScript SDK:** type `S2CQuestSpecial` | callback `onQuestSpecial` / `onS2CQuestSpecial` | helper `sendQuestSpecial` / `sendS2CQuestSpecial`
- **Catalogue note:** `payload` is a union by quest (Den of Evil counts, the hireling, the tomb offset, the Cain stones, the Baal zoo monster).

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `quest` | `u16` | `number` |
| `payload` | `Vec<u8>` | `number[]` |

```text
[0] abi_ver: u8 = 1 | [1] dir: u8 = 1 (S2C) | [2] opcode: u8 = 0x50
  [3..5] quest: u16 LE
  [5+] payload: u16 LE len + bytes
Total size: variable-length little-endian (header + fields above)
```

### S2C 0x52: QuestLog

- **Opcode:** `0x52` (`82`) | **Snake name:** `quest_log` | **Status:** `typed` | **Owner:** `direct`
- **Rust SDK (`d2r-mod-sdk`):** struct `s2c::QuestLog` | callback `on_s2c_quest_log` | helper `send_s2c_quest_log`
- **TypeScript SDK:** type `S2CQuestLog` | callback `onS2CQuestLog` | helper `sendS2CQuestLog`

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `quests` | `Vec<u8>` | `number[]` |

```text
[0] abi_ver: u8 = 1 | [1] dir: u8 = 1 (S2C) | [2] opcode: u8 = 0x52
  [3+] quests: u16 LE len + bytes
Total size: variable-length little-endian (header + fields above)
```

### S2C 0x5A: GameEvent

- **Opcode:** `0x5A` (`90`) | **Snake name:** `game_event` | **Status:** `typed` | **Owner:** `direct`
- **Rust SDK (`d2r-mod-sdk`):** struct `s2c::GameEvent` | callback `on_game_event` / `on_s2c_game_event` | helper `send_game_event` / `send_s2c_game_event`
- **TypeScript SDK:** type `S2CGameEvent` | callback `onGameEvent` / `onS2CGameEvent` | helper `sendGameEvent` / `sendS2CGameEvent`
- **Catalogue note:** `payload` is a union by type; `d2gs_events` decodes it.

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `event_type` | `u8` | `number` |
| `payload` | `Vec<u8>` | `number[]` |

```text
[0] abi_ver: u8 = 1 | [1] dir: u8 = 1 (S2C) | [2] opcode: u8 = 0x5A
  [3] event_type: u8
  [4+] payload: u16 LE len + bytes
Total size: variable-length little-endian (header + fields above)
```

### S2C 0x5B: PlayerJoined

- **Opcode:** `0x5B` (`91`) | **Snake name:** `player_joined` | **Status:** `typed` | **Owner:** `direct`
- **Rust SDK (`d2r-mod-sdk`):** struct `s2c::PlayerJoined` | callback `on_player_joined` / `on_s2c_player_joined` | helper `send_player_joined` / `send_s2c_player_joined`
- **TypeScript SDK:** type `S2CPlayerJoined` | callback `onPlayerJoined` / `onS2CPlayerJoined` | helper `sendPlayerJoined` / `sendS2CPlayerJoined`
- **Catalogue note:** The server writes 0 at 0x1C; the client ignores it.

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `unit_id` | `u32` | `number` |
| `class_id` | `u8` | `number` |
| `name` | `Vec<u8>` | `number[]` |
| `level` | `u16` | `number` |
| `party_id` | `u16` | `number` |
| `zero_1c` | `u16` | `number` |
| `party_flags` | `u16` | `number` |
| `guild_flags` | `u16` | `number` |
| `guild_tag` | `Vec<u8>` | `number[]` |

```text
[0] abi_ver: u8 = 1 | [1] dir: u8 = 1 (S2C) | [2] opcode: u8 = 0x5B
  [3..7] unit_id: u32 LE
  [7] class_id: u8
  [8+] name: u16 LE len + bytes
  [var] level: u16 LE
  [var] party_id: u16 LE
  [var] zero_1c: u16 LE
  [var] party_flags: u16 LE
  [var] guild_flags: u16 LE
  [var] guild_tag: u16 LE len + bytes
Total size: variable-length little-endian (header + fields above)
```

### S2C 0x5C: PlayerLeft

- **Opcode:** `0x5C` (`92`) | **Snake name:** `player_left` | **Status:** `typed` | **Owner:** `direct`
- **Rust SDK (`d2r-mod-sdk`):** struct `s2c::PlayerLeft` | callback `on_player_left` / `on_s2c_player_left` | helper `send_player_left` / `send_s2c_player_left`
- **TypeScript SDK:** type `S2CPlayerLeft` | callback `onPlayerLeft` / `onS2CPlayerLeft` | helper `sendPlayerLeft` / `sendS2CPlayerLeft`

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `unit_id` | `u32` | `number` |

```text
[0] abi_ver: u8 = 1 | [1] dir: u8 = 1 (S2C) | [2] opcode: u8 = 0x5C
  [3..7] unit_id: u32 LE
Total size: 7 bytes (fixed little-endian)
```

### S2C 0x5D: QuestItemState

- **Opcode:** `0x5D` (`93`) | **Snake name:** `quest_item_state` | **Status:** `typed` | **Owner:** `direct`
- **Rust SDK (`d2r-mod-sdk`):** struct `s2c::QuestItemState` | callback `on_quest_item_state` / `on_s2c_quest_item_state` | helper `send_quest_item_state` / `send_s2c_quest_item_state`
- **TypeScript SDK:** type `S2CQuestItemState` | callback `onQuestItemState` / `onS2CQuestItemState` | helper `sendQuestItemState` / `sendS2CQuestItemState`

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `quest` | `u8` | `number` |
| `flags` | `u8` | `number` |
| `state` | `u8` | `number` |
| `value` | `u16` | `number` |

```text
[0] abi_ver: u8 = 1 | [1] dir: u8 = 1 (S2C) | [2] opcode: u8 = 0x5D
  [3] quest: u8
  [4] flags: u8
  [5] state: u8
  [6..8] value: u16 LE
Total size: 8 bytes (fixed little-endian)
```

### S2C 0x5E: QuestIntroFlags

- **Opcode:** `0x5E` (`94`) | **Snake name:** `quest_intro_flags` | **Status:** `typed` | **Owner:** `direct`
- **Rust SDK (`d2r-mod-sdk`):** struct `s2c::QuestIntroFlags` | callback `on_quest_intro_flags` / `on_s2c_quest_intro_flags` | helper `send_quest_intro_flags` / `send_s2c_quest_intro_flags`
- **TypeScript SDK:** type `S2CQuestIntroFlags` | callback `onQuestIntroFlags` / `onS2CQuestIntroFlags` | helper `sendQuestIntroFlags` / `sendS2CQuestIntroFlags`

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `flags` | `Vec<u8>` | `number[]` |

```text
[0] abi_ver: u8 = 1 | [1] dir: u8 = 1 (S2C) | [2] opcode: u8 = 0x5E
  [3+] flags: u16 LE len + bytes
Total size: variable-length little-endian (header + fields above)
```

### S2C 0x75: PartyInfo

- **Opcode:** `0x75` (`117`) | **Snake name:** `party_info` | **Status:** `typed` | **Owner:** `direct`
- **Rust SDK (`d2r-mod-sdk`):** struct `s2c::PartyInfo` | callback `on_party_info` / `on_s2c_party_info` | helper `send_party_info` / `send_s2c_party_info`
- **TypeScript SDK:** type `S2CPartyInfo` | callback `onPartyInfo` / `onS2CPartyInfo` | helper `sendPartyInfo` / `sendS2CPartyInfo`

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `unit_id` | `u32` | `number` |
| `party_id` | `u16` | `number` |
| `level` | `u16` | `number` |
| `flags` | `u16` | `number` |
| `party_flags` | `u16` | `number` |

```text
[0] abi_ver: u8 = 1 | [1] dir: u8 = 1 (S2C) | [2] opcode: u8 = 0x75
  [3..7] unit_id: u32 LE
  [7..9] party_id: u16 LE
  [9..11] level: u16 LE
  [11..13] flags: u16 LE
  [13..15] party_flags: u16 LE
Total size: 15 bytes (fixed little-endian)
```

### S2C 0x7F: AllyPartyInfo

- **Opcode:** `0x7F` (`127`) | **Snake name:** `ally_party_info` | **Status:** `typed` | **Owner:** `direct`
- **Rust SDK (`d2r-mod-sdk`):** struct `s2c::AllyPartyInfo` | callback `on_ally_party_info` / `on_s2c_ally_party_info` | helper `send_ally_party_info` / `send_s2c_ally_party_info`
- **TypeScript SDK:** type `S2CAllyPartyInfo` | callback `onAllyPartyInfo` / `onS2CAllyPartyInfo` | helper `sendAllyPartyInfo` / `sendS2CAllyPartyInfo`

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `is_player` | `u8` | `number` |
| `life_percent` | `u16` | `number` |
| `unit_id` | `i32` | `number` |
| `area` | `u16` | `number` |

```text
[0] abi_ver: u8 = 1 | [1] dir: u8 = 1 (S2C) | [2] opcode: u8 = 0x7F
  [3] is_player: u8
  [4..6] life_percent: u16 LE
  [6..10] unit_id: i32 LE
  [10..12] area: u16 LE
Total size: 12 bytes (fixed little-endian)
```

### S2C 0x8B: PlayerRelation

- **Opcode:** `0x8B` (`139`) | **Snake name:** `player_relation` | **Status:** `typed` | **Owner:** `direct`
- **Rust SDK (`d2r-mod-sdk`):** struct `s2c::PlayerRelation` | callback `on_player_relation` / `on_s2c_player_relation` | helper `send_player_relation` / `send_s2c_player_relation`
- **TypeScript SDK:** type `S2CPlayerRelation` | callback `onPlayerRelation` / `onS2CPlayerRelation` | helper `sendPlayerRelation` / `sendS2CPlayerRelation`

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `unit_id` | `u32` | `number` |
| `party` | `u8` | `number` |

```text
[0] abi_ver: u8 = 1 | [1] dir: u8 = 1 (S2C) | [2] opcode: u8 = 0x8B
  [3..7] unit_id: u32 LE
  [7] party: u8
Total size: 8 bytes (fixed little-endian)
```

### S2C 0x8C: RelationUpdate

- **Opcode:** `0x8C` (`140`) | **Snake name:** `relation_update` | **Status:** `typed` | **Owner:** `direct`
- **Rust SDK (`d2r-mod-sdk`):** struct `s2c::RelationUpdate` | callback `on_relation_update` / `on_s2c_relation_update` | helper `send_relation_update` / `send_s2c_relation_update`
- **TypeScript SDK:** type `S2CRelationUpdate` | callback `onRelationUpdate` / `onS2CRelationUpdate` | helper `sendRelationUpdate` / `sendS2CRelationUpdate`

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `player_id` | `u32` | `number` |
| `other_id` | `u32` | `number` |
| `flags` | `u16` | `number` |

```text
[0] abi_ver: u8 = 1 | [1] dir: u8 = 1 (S2C) | [2] opcode: u8 = 0x8C
  [3..7] player_id: u32 LE
  [7..11] other_id: u32 LE
  [11..13] flags: u16 LE
Total size: 13 bytes (fixed little-endian)
```

### S2C 0x8D: AssignParty

- **Opcode:** `0x8D` (`141`) | **Snake name:** `assign_party` | **Status:** `typed` | **Owner:** `direct`
- **Rust SDK (`d2r-mod-sdk`):** struct `s2c::AssignParty` | callback `on_assign_party` / `on_s2c_assign_party` | helper `send_assign_party` / `send_s2c_assign_party`
- **TypeScript SDK:** type `S2CAssignParty` | callback `onAssignParty` / `onS2CAssignParty` | helper `sendAssignParty` / `sendS2CAssignParty`

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `player_id` | `u32` | `number` |
| `party_id` | `u16` | `number` |

```text
[0] abi_ver: u8 = 1 | [1] dir: u8 = 1 (S2C) | [2] opcode: u8 = 0x8D
  [3..7] player_id: u32 LE
  [7..9] party_id: u16 LE
Total size: 9 bytes (fixed little-endian)
```


## Subsystem: D2R 3.4 Native

Session handshake/keepalive/save chunks, reserved opcodes, and native D2R 3.4 S2C extensions (0xE0-0xEC).

| Opcode | Packet Name | Status | Owner | Fields | TS Callback | Rust Callback |
| --- | --- | --- | --- | --- | --- | --- |
| [`0x0B`](#s2c-0x0b-gamehandshake) | `GameHandshake` (`game_handshake`) | `typed` | `direct` | 2 | `onGameHandshake` / `onS2CGameHandshake` | `on_game_handshake` / `on_s2c_game_handshake` |
| [`0x12`](#s2c-0x12-unused12) | `Unused12` (`unused_12`) | `unused` | `direct` | 1 | `onUnused12` / `onS2CUnused12` | `on_unused_12` / `on_s2c_unused_12` |
| [`0x13`](#s2c-0x13-unused13) | `Unused13` (`unused_13`) | `unused` | `direct` | 1 | `onUnused13` / `onS2CUnused13` | `on_unused_13` / `on_s2c_unused_13` |
| [`0x14`](#s2c-0x14-unused14) | `Unused14` (`unused_14`) | `unused` | `direct` | 1 | `onUnused14` / `onS2CUnused14` | `on_unused_14` / `on_s2c_unused_14` |
| [`0x24`](#s2c-0x24-unused24) | `Unused24` (`unused_24`) | `unused` | `direct` | 1 | `onUnused24` / `onS2CUnused24` | `on_unused_24` / `on_s2c_unused_24` |
| [`0x25`](#s2c-0x25-unused25) | `Unused25` (`unused_25`) | `unused` | `direct` | 1 | `onUnused25` / `onS2CUnused25` | `on_unused_25` / `on_s2c_unused_25` |
| [`0x45`](#s2c-0x45-unused45) | `Unused45` (`unused_45`) | `unused` | `direct` | 1 | `onUnused45` / `onS2CUnused45` | `on_unused_45` / `on_s2c_unused_45` |
| [`0x54`](#s2c-0x54-unused54) | `Unused54` (`unused_54`) | `unused` | `direct` | 1 | `onUnused54` / `onS2CUnused54` | `on_unused_54` / `on_s2c_unused_54` |
| [`0x66`](#s2c-0x66-unused66) | `Unused66` (`unused_66`) | `unused` | `direct` | 1 | `onUnused66` / `onS2CUnused66` | `on_unused_66` / `on_s2c_unused_66` |
| [`0x6E`](#s2c-0x6e-unused6e) | `Unused6e` (`unused_6e`) | `unused` | `direct` | 0 | `onUnused6e` / `onS2CUnused6e` | `on_unused_6e` / `on_s2c_unused_6e` |
| [`0x6F`](#s2c-0x6f-unused6f) | `Unused6f` (`unused_6f`) | `unused` | `direct` | 0 | `onS2CUnused6f` | `on_s2c_unused_6f` |
| [`0x70`](#s2c-0x70-unused70) | `Unused70` (`unused_70`) | `unused` | `direct` | 0 | `onUnused70` / `onS2CUnused70` | `on_unused_70` / `on_s2c_unused_70` |
| [`0x71`](#s2c-0x71-unused71) | `Unused71` (`unused_71`) | `unused` | `direct` | 0 | `onUnused71` / `onS2CUnused71` | `on_unused_71` / `on_s2c_unused_71` |
| [`0x72`](#s2c-0x72-unused72) | `Unused72` (`unused_72`) | `unused` | `direct` | 0 | `onUnused72` / `onS2CUnused72` | `on_unused_72` / `on_s2c_unused_72` |
| [`0x8F`](#s2c-0x8f-pong) | `Pong` (`pong`) | `typed` | `motion` | 1 | `onPong` / `onS2CPong` | `on_pong` / `on_s2c_pong` |
| [`0xAD`](#s2c-0xad-unknownad) | `UnknownAd` (`unknown_ad`) | `size0` | `direct` | 1 | `onUnknownAd` / `onS2CUnknownAd` | `on_unknown_ad` / `on_s2c_unknown_ad` |
| [`0xAE`](#s2c-0xae-warden) | `Warden` (`warden`) | `typed` | `direct` | 1 | `onWarden` / `onS2CWarden` | `on_warden` / `on_s2c_warden` |
| [`0xAF`](#s2c-0xaf-compressioninfo) | `CompressionInfo` (`compression_info`) | `typed` | `direct` | 2 | `onCompressionInfo` / `onS2CCompressionInfo` | `on_compression_info` / `on_s2c_compression_info` |
| [`0xB0`](#s2c-0xb0-connectionterminated) | `ConnectionTerminated` (`connection_terminated`) | `typed` | `motion` | 0 | `onConnectionTerminated` / `onS2CConnectionTerminated` | `on_connection_terminated` / `on_s2c_connection_terminated` |
| [`0xB1`](#s2c-0xb1-unusedb1) | `UnusedB1` (`unused_b1`) | `size0` | `direct` | 0 | `onUnusedB1` / `onS2CUnusedB1` | `on_unused_b1` / `on_s2c_unused_b1` |
| [`0xB2`](#s2c-0xb2-gamelistentry) | `GameListEntry` (`game_list_entry`) | `typed` | `direct` | 3 | `onGameListEntry` / `onS2CGameListEntry` | `on_game_list_entry` / `on_s2c_game_list_entry` |
| [`0xB3`](#s2c-0xb3-savepart) | `SavePart` (`save_part`) | `typed` | `direct` | 3 | `onSavePart` / `onS2CSavePart` | `on_save_part` / `on_s2c_save_part` |
| [`0xB4`](#s2c-0xb4-systemerror) | `SystemError` (`system_error`) | `typed` | `direct` | 1 | `onSystemError` / `onS2CSystemError` | `on_system_error` / `on_s2c_system_error` |

### Native D2R 3.4 Extended S2C Frames (`0xE0`-`0xEC`)

Outside the classic 1.14d catalogue, native D2R sessions emit capability-gated events:

| Opcode | Constant | Capability / Specification |
| --- | --- | --- |
| `0xE0` | `TERROR_ZONE` | `CAP_TERROR_ZONES` (`d2r_terror_zone.toml`) |
| `0xE1` | `WARLOCK_STATE` | `CAP_WARLOCK` (`d2r_warlock_state.toml`) |
| `0xE2` | `WARLOCK_SKILL_SUCCESS` | `CAP_WARLOCK` (`d2r_warlock_skill_success.toml`) |
| `0xE3` | `MONSTER_STATUS` | `CAP_MONSTER_STATUS` (`d2r_monster_status.toml`, level + 6-bit immunities) |
| `0xE7` | `HIRELING_SPEEDS` | `CAP_HIRELING_SPEEDS` (`d2r_hireling_speeds.toml`) |
| `0xE8` | `DIFFICULTY_SCALING` | `CAP_DIFFICULTY_SCALING` (`d2r_difficulty_scaling.toml`) |
| `0xE9` | [`MOD_MANIFEST`](api-mod-protocol.md#0xe9-modmanifest-s2c) | `CAP_MOD_PROTOCOL` (`d2r_mod_manifest.toml`) |
| `0xEB` | [`MOD_REJECT`](api-mod-protocol.md#0xeb-modreject-s2c) | `CAP_MOD_PROTOCOL` (`d2r_mod_reject.toml`) |
| `0xEC` | [`MOD_MESSAGE`](api-mod-protocol.md#0xec-modmessage-bidirectional) | `CAP_MOD_PROTOCOL` (`d2r_mod_message.toml`, dynamic `u16` channel) |

### S2C 0x0B: GameHandshake

- **Opcode:** `0x0B` (`11`) | **Snake name:** `game_handshake` | **Status:** `typed` | **Owner:** `direct`
- **Rust SDK (`d2r-mod-sdk`):** struct `s2c::GameHandshake` | callback `on_game_handshake` / `on_s2c_game_handshake` | helper `send_game_handshake` / `send_s2c_game_handshake`
- **TypeScript SDK:** type `S2CGameHandshake` | callback `onGameHandshake` / `onS2CGameHandshake` | helper `sendGameHandshake` / `sendS2CGameHandshake`
- **Catalogue note:** The generic 6-byte unit message; sent at join, followed by 0x5F portal flags.

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `unit_type` | `u8` | `number` |
| `unit_id` | `u32` | `number` |

```text
[0] abi_ver: u8 = 1 | [1] dir: u8 = 1 (S2C) | [2] opcode: u8 = 0x0B
  [3] unit_type: u8
  [4..8] unit_id: u32 LE
Total size: 8 bytes (fixed little-endian)
```

### S2C 0x12: Unused12

- **Opcode:** `0x12` (`18`) | **Snake name:** `unused_12` | **Status:** `unused` | **Owner:** `direct`
- **Rust SDK (`d2r-mod-sdk`):** struct `s2c::Unused12` | callback `on_unused_12` / `on_s2c_unused_12` | helper `send_unused_12` / `send_s2c_unused_12`
- **TypeScript SDK:** type `S2CUnused12` | callback `onUnused12` / `onS2CUnused12` | helper `sendUnused12` / `sendS2CUnused12`
- **Catalogue note:** Unused: never sent, and the receiver ignores it.

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `unused` | `Vec<u8>` | `number[]` |

```text
[0] abi_ver: u8 = 1 | [1] dir: u8 = 1 (S2C) | [2] opcode: u8 = 0x12
  [3+] unused: u16 LE len + bytes
Total size: variable-length little-endian (header + fields above)
```

### S2C 0x13: Unused13

- **Opcode:** `0x13` (`19`) | **Snake name:** `unused_13` | **Status:** `unused` | **Owner:** `direct`
- **Rust SDK (`d2r-mod-sdk`):** struct `s2c::Unused13` | callback `on_unused_13` / `on_s2c_unused_13` | helper `send_unused_13` / `send_s2c_unused_13`
- **TypeScript SDK:** type `S2CUnused13` | callback `onUnused13` / `onS2CUnused13` | helper `sendUnused13` / `sendS2CUnused13`
- **Catalogue note:** Unused: never sent, and the receiver ignores it.

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `unused` | `Vec<u8>` | `number[]` |

```text
[0] abi_ver: u8 = 1 | [1] dir: u8 = 1 (S2C) | [2] opcode: u8 = 0x13
  [3+] unused: u16 LE len + bytes
Total size: variable-length little-endian (header + fields above)
```

### S2C 0x14: Unused14

- **Opcode:** `0x14` (`20`) | **Snake name:** `unused_14` | **Status:** `unused` | **Owner:** `direct`
- **Rust SDK (`d2r-mod-sdk`):** struct `s2c::Unused14` | callback `on_unused_14` / `on_s2c_unused_14` | helper `send_unused_14` / `send_s2c_unused_14`
- **TypeScript SDK:** type `S2CUnused14` | callback `onUnused14` / `onS2CUnused14` | helper `sendUnused14` / `sendS2CUnused14`
- **Catalogue note:** Unused: never sent, and the receiver ignores it.

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `unused` | `Vec<u8>` | `number[]` |

```text
[0] abi_ver: u8 = 1 | [1] dir: u8 = 1 (S2C) | [2] opcode: u8 = 0x14
  [3+] unused: u16 LE len + bytes
Total size: variable-length little-endian (header + fields above)
```

### S2C 0x24: Unused24

- **Opcode:** `0x24` (`36`) | **Snake name:** `unused_24` | **Status:** `unused` | **Owner:** `direct`
- **Rust SDK (`d2r-mod-sdk`):** struct `s2c::Unused24` | callback `on_unused_24` / `on_s2c_unused_24` | helper `send_unused_24` / `send_s2c_unused_24`
- **TypeScript SDK:** type `S2CUnused24` | callback `onUnused24` / `onS2CUnused24` | helper `sendUnused24` / `sendS2CUnused24`
- **Catalogue note:** Unused: never sent, and the receiver ignores it.

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `unused` | `Vec<u8>` | `number[]` |

```text
[0] abi_ver: u8 = 1 | [1] dir: u8 = 1 (S2C) | [2] opcode: u8 = 0x24
  [3+] unused: u16 LE len + bytes
Total size: variable-length little-endian (header + fields above)
```

### S2C 0x25: Unused25

- **Opcode:** `0x25` (`37`) | **Snake name:** `unused_25` | **Status:** `unused` | **Owner:** `direct`
- **Rust SDK (`d2r-mod-sdk`):** struct `s2c::Unused25` | callback `on_unused_25` / `on_s2c_unused_25` | helper `send_unused_25` / `send_s2c_unused_25`
- **TypeScript SDK:** type `S2CUnused25` | callback `onUnused25` / `onS2CUnused25` | helper `sendUnused25` / `sendS2CUnused25`
- **Catalogue note:** Unused: never sent, and the receiver ignores it.

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `unused` | `Vec<u8>` | `number[]` |

```text
[0] abi_ver: u8 = 1 | [1] dir: u8 = 1 (S2C) | [2] opcode: u8 = 0x25
  [3+] unused: u16 LE len + bytes
Total size: variable-length little-endian (header + fields above)
```

### S2C 0x45: Unused45

- **Opcode:** `0x45` (`69`) | **Snake name:** `unused_45` | **Status:** `unused` | **Owner:** `direct`
- **Rust SDK (`d2r-mod-sdk`):** struct `s2c::Unused45` | callback `on_unused_45` / `on_s2c_unused_45` | helper `send_unused_45` / `send_s2c_unused_45`
- **TypeScript SDK:** type `S2CUnused45` | callback `onUnused45` / `onS2CUnused45` | helper `sendUnused45` / `sendS2CUnused45`
- **Catalogue note:** Unused: never sent, and the receiver ignores it.

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `unused` | `Vec<u8>` | `number[]` |

```text
[0] abi_ver: u8 = 1 | [1] dir: u8 = 1 (S2C) | [2] opcode: u8 = 0x45
  [3+] unused: u16 LE len + bytes
Total size: variable-length little-endian (header + fields above)
```

### S2C 0x54: Unused54

- **Opcode:** `0x54` (`84`) | **Snake name:** `unused_54` | **Status:** `unused` | **Owner:** `direct`
- **Rust SDK (`d2r-mod-sdk`):** struct `s2c::Unused54` | callback `on_unused_54` / `on_s2c_unused_54` | helper `send_unused_54` / `send_s2c_unused_54`
- **TypeScript SDK:** type `S2CUnused54` | callback `onUnused54` / `onS2CUnused54` | helper `sendUnused54` / `sendS2CUnused54`
- **Catalogue note:** Unused: never sent, and the receiver ignores it.

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `unused` | `Vec<u8>` | `number[]` |

```text
[0] abi_ver: u8 = 1 | [1] dir: u8 = 1 (S2C) | [2] opcode: u8 = 0x54
  [3+] unused: u16 LE len + bytes
Total size: variable-length little-endian (header + fields above)
```

### S2C 0x66: Unused66

- **Opcode:** `0x66` (`102`) | **Snake name:** `unused_66` | **Status:** `unused` | **Owner:** `direct`
- **Rust SDK (`d2r-mod-sdk`):** struct `s2c::Unused66` | callback `on_unused_66` / `on_s2c_unused_66` | helper `send_unused_66` / `send_s2c_unused_66`
- **TypeScript SDK:** type `S2CUnused66` | callback `onUnused66` / `onS2CUnused66` | helper `sendUnused66` / `sendS2CUnused66`
- **Catalogue note:** Unused: never sent, and the receiver ignores it.

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `unused` | `Vec<u8>` | `number[]` |

```text
[0] abi_ver: u8 = 1 | [1] dir: u8 = 1 (S2C) | [2] opcode: u8 = 0x66
  [3+] unused: u16 LE len + bytes
Total size: variable-length little-endian (header + fields above)
```

### S2C 0x6E: Unused6e

- **Opcode:** `0x6E` (`110`) | **Snake name:** `unused_6e` | **Status:** `unused` | **Owner:** `direct`
- **Rust SDK (`d2r-mod-sdk`):** struct `s2c::Unused6e` | callback `on_unused_6e` / `on_s2c_unused_6e` | helper `send_unused_6e` / `send_s2c_unused_6e`
- **TypeScript SDK:** type `S2CUnused6e` | callback `onUnused6e` / `onS2CUnused6e` | helper `sendUnused6e` / `sendS2CUnused6e`
- **Catalogue note:** Unused: never sent, and the receiver ignores it.

*No payload fields (3-byte binary header only).*

```text
[0] abi_ver: u8 = 1 | [1] dir: u8 = 1 (S2C) | [2] opcode: u8 = 0x6E
Total size: 3 bytes (header only)
```

### S2C 0x6F: Unused6f

- **Opcode:** `0x6F` (`111`) | **Snake name:** `unused_6f` | **Status:** `unused` | **Owner:** `direct`
- **Rust SDK (`d2r-mod-sdk`):** struct `s2c::Unused6f` | callback `on_s2c_unused_6f` | helper `send_s2c_unused_6f`
- **TypeScript SDK:** type `S2CUnused6f` | callback `onS2CUnused6f` | helper `sendS2CUnused6f`
- **Catalogue note:** Unused: never sent, and the receiver ignores it.

*No payload fields (3-byte binary header only).*

```text
[0] abi_ver: u8 = 1 | [1] dir: u8 = 1 (S2C) | [2] opcode: u8 = 0x6F
Total size: 3 bytes (header only)
```

### S2C 0x70: Unused70

- **Opcode:** `0x70` (`112`) | **Snake name:** `unused_70` | **Status:** `unused` | **Owner:** `direct`
- **Rust SDK (`d2r-mod-sdk`):** struct `s2c::Unused70` | callback `on_unused_70` / `on_s2c_unused_70` | helper `send_unused_70` / `send_s2c_unused_70`
- **TypeScript SDK:** type `S2CUnused70` | callback `onUnused70` / `onS2CUnused70` | helper `sendUnused70` / `sendS2CUnused70`
- **Catalogue note:** Unused: never sent, and the receiver ignores it.

*No payload fields (3-byte binary header only).*

```text
[0] abi_ver: u8 = 1 | [1] dir: u8 = 1 (S2C) | [2] opcode: u8 = 0x70
Total size: 3 bytes (header only)
```

### S2C 0x71: Unused71

- **Opcode:** `0x71` (`113`) | **Snake name:** `unused_71` | **Status:** `unused` | **Owner:** `direct`
- **Rust SDK (`d2r-mod-sdk`):** struct `s2c::Unused71` | callback `on_unused_71` / `on_s2c_unused_71` | helper `send_unused_71` / `send_s2c_unused_71`
- **TypeScript SDK:** type `S2CUnused71` | callback `onUnused71` / `onS2CUnused71` | helper `sendUnused71` / `sendS2CUnused71`
- **Catalogue note:** Unused: never sent, and the receiver ignores it.

*No payload fields (3-byte binary header only).*

```text
[0] abi_ver: u8 = 1 | [1] dir: u8 = 1 (S2C) | [2] opcode: u8 = 0x71
Total size: 3 bytes (header only)
```

### S2C 0x72: Unused72

- **Opcode:** `0x72` (`114`) | **Snake name:** `unused_72` | **Status:** `unused` | **Owner:** `direct`
- **Rust SDK (`d2r-mod-sdk`):** struct `s2c::Unused72` | callback `on_unused_72` / `on_s2c_unused_72` | helper `send_unused_72` / `send_s2c_unused_72`
- **TypeScript SDK:** type `S2CUnused72` | callback `onUnused72` / `onS2CUnused72` | helper `sendUnused72` / `sendS2CUnused72`
- **Catalogue note:** Unused: never sent, and the receiver ignores it.

*No payload fields (3-byte binary header only).*

```text
[0] abi_ver: u8 = 1 | [1] dir: u8 = 1 (S2C) | [2] opcode: u8 = 0x72
Total size: 3 bytes (header only)
```

### S2C 0x8F: Pong

- **Opcode:** `0x8F` (`143`) | **Snake name:** `pong` | **Status:** `typed` | **Owner:** `motion`
- **Rust SDK (`d2r-mod-sdk`):** struct `s2c::Pong` | callback `on_pong` / `on_s2c_pong` | helper `send_pong` / `send_s2c_pong`
- **TypeScript SDK:** type `S2CPong` | callback `onPong` / `onS2CPong` | helper `sendPong` / `sendS2CPong`
- **Catalogue note:** The movement owner keeps the 32 bytes unread and writes zeros.

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `data` | `Vec<u8>` | `number[]` |

```text
[0] abi_ver: u8 = 1 | [1] dir: u8 = 1 (S2C) | [2] opcode: u8 = 0x8F
  [3+] data: u16 LE len + bytes
Total size: variable-length little-endian (header + fields above)
```

### S2C 0xAD: UnknownAd

- **Opcode:** `0xAD` (`173`) | **Snake name:** `unknown_ad` | **Status:** `size0` | **Owner:** `direct`
- **Rust SDK (`d2r-mod-sdk`):** struct `s2c::UnknownAd` | callback `on_unknown_ad` / `on_s2c_unknown_ad` | helper `send_unknown_ad` / `send_s2c_unknown_ad`
- **TypeScript SDK:** type `S2CUnknownAd` | callback `onUnknownAd` / `onS2CUnknownAd` | helper `sendUnknownAd` / `sendS2CUnknownAd`
- **Catalogue note:** Nine bytes: the id and eight bytes of unknown meaning. The width is 0, so the receiver cannot frame it; no sender sends it.

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `unknown` | `Vec<u8>` | `number[]` |

```text
[0] abi_ver: u8 = 1 | [1] dir: u8 = 1 (S2C) | [2] opcode: u8 = 0xAD
  [3+] unknown: u16 LE len + bytes
Total size: variable-length little-endian (header + fields above)
```

### S2C 0xAE: Warden

- **Opcode:** `0xAE` (`174`) | **Snake name:** `warden` | **Status:** `typed` | **Owner:** `direct`
- **Rust SDK (`d2r-mod-sdk`):** struct `s2c::Warden` | callback `on_warden` / `on_s2c_warden` | helper `send_warden` / `send_s2c_warden`
- **TypeScript SDK:** type `S2CWarden` | callback `onWarden` / `onS2CWarden` | helper `sendWarden` / `sendS2CWarden`
- **Catalogue note:** A size above 0x1FD counts as no data.

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `data` | `Vec<u8>` | `number[]` |

```text
[0] abi_ver: u8 = 1 | [1] dir: u8 = 1 (S2C) | [2] opcode: u8 = 0xAE
  [3+] data: u16 LE len + bytes
Total size: variable-length little-endian (header + fields above)
```

### S2C 0xAF: CompressionInfo

- **Opcode:** `0xAF` (`175`) | **Snake name:** `compression_info` | **Status:** `typed` | **Owner:** `direct`
- **Rust SDK (`d2r-mod-sdk`):** struct `s2c::CompressionInfo` | callback `on_compression_info` / `on_s2c_compression_info` | helper `send_compression_info` / `send_s2c_compression_info`
- **TypeScript SDK:** type `S2CCompressionInfo` | callback `onCompressionInfo` / `onS2CCompressionInfo` | helper `sendCompressionInfo` / `sendS2CCompressionInfo`
- **Catalogue note:** Frame length: `mode + 1` when `mode` is nonzero, else 2. The first message of every game connection, sent raw (no length prefix): `AF 01` turns compression on for every later server message (spec/d2gs/tcpip_session.md).

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `mode` | `u8` | `number` |
| `data` | `Vec<u8>` | `number[]` |

```text
[0] abi_ver: u8 = 1 | [1] dir: u8 = 1 (S2C) | [2] opcode: u8 = 0xAF
  [3] mode: u8
  [4+] data: u16 LE len + bytes
Total size: variable-length little-endian (header + fields above)
```

### S2C 0xB0: ConnectionTerminated

- **Opcode:** `0xB0` (`176`) | **Snake name:** `connection_terminated` | **Status:** `typed` | **Owner:** `motion`
- **Rust SDK (`d2r-mod-sdk`):** struct `s2c::ConnectionTerminated` | callback `on_connection_terminated` / `on_s2c_connection_terminated` | helper `send_connection_terminated` / `send_s2c_connection_terminated`
- **TypeScript SDK:** type `S2CConnectionTerminated` | callback `onConnectionTerminated` / `onS2CConnectionTerminated` | helper `sendConnectionTerminated` / `sendS2CConnectionTerminated`

*No payload fields (3-byte binary header only).*

```text
[0] abi_ver: u8 = 1 | [1] dir: u8 = 1 (S2C) | [2] opcode: u8 = 0xB0
Total size: 3 bytes (header only)
```

### S2C 0xB1: UnusedB1

- **Opcode:** `0xB1` (`177`) | **Snake name:** `unused_b1` | **Status:** `size0` | **Owner:** `direct`
- **Rust SDK (`d2r-mod-sdk`):** struct `s2c::UnusedB1` | callback `on_unused_b1` / `on_s2c_unused_b1` | helper `send_unused_b1` / `send_s2c_unused_b1`
- **TypeScript SDK:** type `S2CUnusedB1` | callback `onUnusedB1` / `onS2CUnusedB1` | helper `sendUnusedB1` / `sendS2CUnusedB1`
- **Catalogue note:** Width 0, never sent. The game list entry (53 bytes) is wire 0xB2.

*No payload fields (3-byte binary header only).*

```text
[0] abi_ver: u8 = 1 | [1] dir: u8 = 1 (S2C) | [2] opcode: u8 = 0xB1
Total size: 3 bytes (header only)
```

### S2C 0xB2: GameListEntry

- **Opcode:** `0xB2` (`178`) | **Snake name:** `game_list_entry` | **Status:** `typed` | **Owner:** `direct`
- **Rust SDK (`d2r-mod-sdk`):** struct `s2c::GameListEntry` | callback `on_game_list_entry` / `on_s2c_game_list_entry` | helper `send_game_list_entry` / `send_s2c_game_list_entry`
- **TypeScript SDK:** type `S2CGameListEntry` | callback `onGameListEntry` / `onS2CGameListEntry` | helper `sendGameListEntry` / `sendS2CGameListEntry`
- **Catalogue note:** The answer to C2S 0x6A: one game entry, then the terminator entry (game id 0xFFFF, count 0). `game_name` is zero-terminated; the bytes after the terminator are unset (any value).

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `game_name` | `Vec<u8>` | `number[]` |
| `client_count` | `u16` | `number` |
| `game_id` | `u16` | `number` |

```text
[0] abi_ver: u8 = 1 | [1] dir: u8 = 1 (S2C) | [2] opcode: u8 = 0xB2
  [3+] game_name: u16 LE len + bytes
  [var] client_count: u16 LE
  [var] game_id: u16 LE
Total size: variable-length little-endian (header + fields above)
```

### S2C 0xB3: SavePart

- **Opcode:** `0xB3` (`179`) | **Snake name:** `save_part` | **Status:** `typed` | **Owner:** `direct`
- **Rust SDK (`d2r-mod-sdk`):** struct `s2c::SavePart` | callback `on_save_part` / `on_s2c_save_part` | helper `send_save_part` / `send_s2c_save_part`
- **TypeScript SDK:** type `S2CSavePart` | callback `onSavePart` / `onS2CSavePart` | helper `sendSavePart` / `sendS2CSavePart`
- **Catalogue note:** The character save back to an open-game client (`d2_gs::open_game::return_parts`): parts of up to 255 bytes, `first_part` 1 on the first (the client restarts its buffer there), `save_size` the whole save on each. Sent on leave, at server shutdown and at the end of the last quest of acts 4 and 5.

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `first_part` | `u8` | `number` |
| `save_size` | `u32` | `number` |
| `data` | `Vec<u8>` | `number[]` |

```text
[0] abi_ver: u8 = 1 | [1] dir: u8 = 1 (S2C) | [2] opcode: u8 = 0xB3
  [3] first_part: u8
  [4..8] save_size: u32 LE
  [8+] data: u16 LE len + bytes
Total size: variable-length little-endian (header + fields above)
```

### S2C 0xB4: SystemError

- **Opcode:** `0xB4` (`180`) | **Snake name:** `system_error` | **Status:** `typed` | **Owner:** `direct`
- **Rust SDK (`d2r-mod-sdk`):** struct `s2c::SystemError` | callback `on_system_error` / `on_s2c_system_error` | helper `send_system_error` / `send_s2c_system_error`
- **TypeScript SDK:** type `S2CSystemError` | callback `onSystemError` / `onS2CSystemError` | helper `sendSystemError` / `sendS2CSystemError`
- **Catalogue note:** Named in `d2_gs::system_error::code`. Join refusals: 6 illegal join, 15 game full, 16 version mismatch. Codes, set by the save load checks (3 bad waypoint, 4 bad stats, 5 bad skills, 17/18 Nightmare/Hell locked, ...). A refused save gets the error after 0xAF, 0x01, 0x00 and 0x02, before any world data (a waypoint flags word of 0x103 gives code 3).

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `error_code` | `u32` | `number` |

```text
[0] abi_ver: u8 = 1 | [1] dir: u8 = 1 (S2C) | [2] opcode: u8 = 0xB4
  [3..7] error_code: u32 LE
Total size: 7 bytes (fixed little-endian)
```
