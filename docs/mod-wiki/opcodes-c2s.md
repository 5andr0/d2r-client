# C2S Opcodes Reference

Auto-generated reference for all **96 typed (103 total)** Client-to-Server (C2S)
D2GS packets (`PacketDirection::C2S = 0`), organized by subsystem and extracted
directly from `d2-proto/spec/d2gs/catalogue.toml`, `d2gs_messages.rs`, `movement.rs`, and `skill_casts.rs`.

## Subsystem Jump Table

| Subsystem | Opcodes | Description |
| --- | --- | --- |
| [Movement](#subsystem-movement) | **15** | Walking, running, entity interaction, door closing, resurrection, stamina, and position updates. |
| [Skills and Combat](#subsystem-skills-and-combat) | **19** | Left/right skill casts (point & unit, held & Shift-stand), skill selection, stat/skill points, hotkeys, and weapon switch. |
| [Items and Inventory](#subsystem-items-and-inventory) | **27** | Item pickup/drop, inventory/belt/body/cube transfers, socketing, identification, stacking, and gold drops. |
| [NPC, Vendor and Trade](#subsystem-npc-vendor-and-trade) | **14** | NPC dialogs, buying/selling, Cain identify, repair, gambling, trade/UI buttons, and mercenary hiring/resurrection. |
| [Party and Chat](#subsystem-party-and-chat) | **5** | Chat messages, overhead text, character voice phrases, squelch/hostile toggles, and party actions. |
| [Quests and Waypoints](#subsystem-quests-and-waypoints) | **5** | Quest logs, quest messages, town portal actions, and waypoint travel. |
| [D2R 3.4 Native](#subsystem-d2r-34-native) | **18** | Session lifecycle, reserved/diagnostic frames, and native D2R 3.4 C2S extensions (0xE8, 0xEA, 0xEC). |

## Subsystem: Movement

Walking, running, entity interaction, door closing, resurrection, stamina, and position updates.

| Opcode | Packet Name | Status | Owner | Fields | TS Callback | Rust Callback |
| --- | --- | --- | --- | --- | --- | --- |
| [`0x01`](#c2s-0x01-walk) | `Walk` (`walk`) | `typed` | `move` | 2 | `onWalk` / `onC2SWalk` | `on_walk` / `on_c2s_walk` |
| [`0x02`](#c2s-0x02-walktounit) | `WalkToUnit` (`walk_to_unit`) | `typed` | `move` | 2 | `onWalkToUnit` / `onC2SWalkToUnit` | `on_walk_to_unit` / `on_c2s_walk_to_unit` |
| [`0x03`](#c2s-0x03-run) | `Run` (`run`) | `typed` | `move` | 2 | `onRun` / `onC2SRun` | `on_run` / `on_c2s_run` |
| [`0x04`](#c2s-0x04-runtounit) | `RunToUnit` (`run_to_unit`) | `typed` | `move` | 2 | `onRunToUnit` / `onC2SRunToUnit` | `on_run_to_unit` / `on_c2s_run_to_unit` |
| [`0x13`](#c2s-0x13-interact) | `Interact` (`interact`) | `typed` | `direct` | 2 | `onInteract` / `onC2SInteract` | `on_interact` / `on_c2s_interact` |
| [`0x2D`](#c2s-0x2d-unselectobject) | `UnselectObject` (`unselect_object`) | `typed` | `direct` | 0 | `onUnselectObject` / `onC2SUnselectObject` | `on_unselect_object` / `on_c2s_unselect_object` |
| [`0x3D`](#c2s-0x3d-closedoor) | `CloseDoor` (`close_door`) | `typed` | `direct` | 1 | `onCloseDoor` / `onC2SCloseDoor` | `on_close_door` / `on_c2s_close_door` |
| [`0x41`](#c2s-0x41-resurrect) | `Resurrect` (`resurrect`) | `typed` | `move` | 0 | `onResurrect` / `onC2SResurrect` | `on_resurrect` / `on_c2s_resurrect` |
| [`0x47`](#c2s-0x47-movemerc) | `MoveMerc` (`move_merc`) | `typed` | `direct` | 3 | `onMoveMerc` / `onC2SMoveMerc` | `on_move_merc` / `on_c2s_move_merc` |
| [`0x48`](#c2s-0x48-turnoffbusystate) | `TurnOffBusyState` (`turn_off_busy_state`) | `typed` | `direct` | 0 | `onTurnOffBusyState` / `onC2STurnOffBusyState` | `on_turn_off_busy_state` / `on_c2s_turn_off_busy_state` |
| [`0x4B`](#c2s-0x4b-requestreassign) | `RequestReassign` (`request_reassign`) | `typed` | `move` | 2 | `onRequestReassign` / `onC2SRequestReassign` | `on_request_reassign` / `on_c2s_request_reassign` |
| [`0x53`](#c2s-0x53-staminaon) | `StaminaOn` (`stamina_on`) | `typed` | `direct` | 0 | `onStaminaOn` / `onC2SStaminaOn` | `on_stamina_on` / `on_c2s_stamina_on` |
| [`0x54`](#c2s-0x54-staminaoff) | `StaminaOff` (`stamina_off`) | `typed` | `direct` | 0 | `onStaminaOff` / `onC2SStaminaOff` | `on_stamina_off` / `on_c2s_stamina_off` |
| [`0x59`](#c2s-0x59-makeentitymove) | `MakeEntityMove` (`make_entity_move`) | `typed` | `direct` | 4 | `onMakeEntityMove` / `onC2SMakeEntityMove` | `on_make_entity_move` / `on_c2s_make_entity_move` |
| [`0x5F`](#c2s-0x5f-updateplayerpos) | `UpdatePlayerPos` (`update_player_pos`) | `typed` | `move` | 2 | `onUpdatePlayerPos` / `onC2SUpdatePlayerPos` | `on_update_player_pos` / `on_c2s_update_player_pos` |

### C2S 0x01: Walk

- **Opcode:** `0x01` (`1`) | **Snake name:** `walk` | **Status:** `typed` | **Owner:** `move`
- **TypeScript SDK:** type `C2SWalk` | callback `onWalk` / `onC2SWalk` | helper `sendWalk` / `sendC2SWalk`
- **Rust SDK (`d2r-mod-sdk`):** struct `c2s::Walk` | callback `on_walk` / `on_c2s_walk` | helper `send_walk` / `send_c2s_walk`

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `x` | `u16` | `number` |
| `y` | `u16` | `number` |

```json
{"Move": {"Walk": {"x": 0, "y": 0}}}
```

### C2S 0x02: WalkToUnit

- **Opcode:** `0x02` (`2`) | **Snake name:** `walk_to_unit` | **Status:** `typed` | **Owner:** `move`
- **TypeScript SDK:** type `C2SWalkToUnit` | callback `onWalkToUnit` / `onC2SWalkToUnit` | helper `sendWalkToUnit` / `sendC2SWalkToUnit`
- **Rust SDK (`d2r-mod-sdk`):** struct `c2s::WalkToUnit` | callback `on_walk_to_unit` / `on_c2s_walk_to_unit` | helper `send_walk_to_unit` / `send_c2s_walk_to_unit`

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `unit_type` | `u32` | `number` |
| `unit_id` | `u32` | `number` |

```json
{"Move": {"WalkToUnit": {"unit_type": 0, "unit_id": 0}}}
```

### C2S 0x03: Run

- **Opcode:** `0x03` (`3`) | **Snake name:** `run` | **Status:** `typed` | **Owner:** `move`
- **TypeScript SDK:** type `C2SRun` | callback `onRun` / `onC2SRun` | helper `sendRun` / `sendC2SRun`
- **Rust SDK (`d2r-mod-sdk`):** struct `c2s::Run` | callback `on_run` / `on_c2s_run` | helper `send_run` / `send_c2s_run`

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `x` | `u16` | `number` |
| `y` | `u16` | `number` |

```json
{"Move": {"Run": {"x": 0, "y": 0}}}
```

### C2S 0x04: RunToUnit

- **Opcode:** `0x04` (`4`) | **Snake name:** `run_to_unit` | **Status:** `typed` | **Owner:** `move`
- **TypeScript SDK:** type `C2SRunToUnit` | callback `onRunToUnit` / `onC2SRunToUnit` | helper `sendRunToUnit` / `sendC2SRunToUnit`
- **Rust SDK (`d2r-mod-sdk`):** struct `c2s::RunToUnit` | callback `on_run_to_unit` / `on_c2s_run_to_unit` | helper `send_run_to_unit` / `send_c2s_run_to_unit`

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `unit_type` | `u32` | `number` |
| `unit_id` | `u32` | `number` |

```json
{"Move": {"RunToUnit": {"unit_type": 0, "unit_id": 0}}}
```

### C2S 0x13: Interact

- **Opcode:** `0x13` (`19`) | **Snake name:** `interact` | **Status:** `typed` | **Owner:** `direct`
- **TypeScript SDK:** type `C2SInteract` | callback `onInteract` / `onC2SInteract` | helper `sendInteract` / `sendC2SInteract`
- **Rust SDK (`d2r-mod-sdk`):** struct `c2s::Interact` | callback `on_interact` / `on_c2s_interact` | helper `send_interact` / `send_c2s_interact`

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `unit_type` | `u32` | `number` |
| `unit_id` | `u32` | `number` |

```json
{"Interact": {"unit_type": 0, "unit_id": 0}}
```

### C2S 0x2D: UnselectObject

- **Opcode:** `0x2D` (`45`) | **Snake name:** `unselect_object` | **Status:** `typed` | **Owner:** `direct`
- **TypeScript SDK:** type `C2SUnselectObject` | callback `onUnselectObject` / `onC2SUnselectObject` | helper `sendUnselectObject` / `sendC2SUnselectObject`
- **Rust SDK (`d2r-mod-sdk`):** struct `c2s::UnselectObject` | callback `on_unselect_object` / `on_c2s_unselect_object` | helper `send_unselect_object` / `send_c2s_unselect_object`
- **Catalogue note:** Refused: a realm game server ignores it and keeps the client (1.10 dropped it). Do not send it.

*No payload fields (empty packet body).*

```json
{"UnselectObject": {}}
```

### C2S 0x3D: CloseDoor

- **Opcode:** `0x3D` (`61`) | **Snake name:** `close_door` | **Status:** `typed` | **Owner:** `direct`
- **TypeScript SDK:** type `C2SCloseDoor` | callback `onCloseDoor` / `onC2SCloseDoor` | helper `sendCloseDoor` / `sendC2SCloseDoor`
- **Rust SDK (`d2r-mod-sdk`):** struct `c2s::CloseDoor` | callback `on_close_door` / `on_c2s_close_door` | helper `send_close_door` / `send_c2s_close_door`

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `door_id` | `u32` | `number` |

```json
{"CloseDoor": {"door_id": 0}}
```

### C2S 0x41: Resurrect

- **Opcode:** `0x41` (`65`) | **Snake name:** `resurrect` | **Status:** `typed` | **Owner:** `move`
- **TypeScript SDK:** type `C2SResurrect` | callback `onResurrect` / `onC2SResurrect` | helper `sendResurrect` / `sendC2SResurrect`
- **Rust SDK (`d2r-mod-sdk`):** struct `c2s::Resurrect` | callback `on_resurrect` / `on_c2s_resurrect` | helper `send_resurrect` / `send_c2s_resurrect`

*No payload fields (empty packet body).*

```json
{"Move": "Resurrect"}
```

### C2S 0x47: MoveMerc

- **Opcode:** `0x47` (`71`) | **Snake name:** `move_merc` | **Status:** `typed` | **Owner:** `direct`
- **TypeScript SDK:** type `C2SMoveMerc` | callback `onMoveMerc` / `onC2SMoveMerc` | helper `sendMoveMerc` / `sendC2SMoveMerc`
- **Rust SDK (`d2r-mod-sdk`):** struct `c2s::MoveMerc` | callback `on_move_merc` / `on_c2s_move_merc` | helper `send_move_merc` / `send_c2s_move_merc`

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `merc_id` | `u32` | `number` |
| `x` | `u32` | `number` |
| `y` | `u32` | `number` |

```json
{"MoveMerc": {"merc_id": 0, "x": 0, "y": 0}}
```

### C2S 0x48: TurnOffBusyState

- **Opcode:** `0x48` (`72`) | **Snake name:** `turn_off_busy_state` | **Status:** `typed` | **Owner:** `direct`
- **TypeScript SDK:** type `C2STurnOffBusyState` | callback `onTurnOffBusyState` / `onC2STurnOffBusyState` | helper `sendTurnOffBusyState` / `sendC2STurnOffBusyState`
- **Rust SDK (`d2r-mod-sdk`):** struct `c2s::TurnOffBusyState` | callback `on_turn_off_busy_state` / `on_c2s_turn_off_busy_state` | helper `send_turn_off_busy_state` / `send_c2s_turn_off_busy_state`

*No payload fields (empty packet body).*

```json
{"TurnOffBusyState": {}}
```

### C2S 0x4B: RequestReassign

- **Opcode:** `0x4B` (`75`) | **Snake name:** `request_reassign` | **Status:** `typed` | **Owner:** `move`
- **TypeScript SDK:** type `C2SRequestReassign` | callback `onRequestReassign` / `onC2SRequestReassign` | helper `sendRequestReassign` / `sendC2SRequestReassign`
- **Rust SDK (`d2r-mod-sdk`):** struct `c2s::RequestReassign` | callback `on_request_reassign` / `on_c2s_request_reassign` | helper `send_request_reassign` / `send_c2s_request_reassign`

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `unit_type` | `u32` | `number` |
| `unit_id` | `u32` | `number` |

```json
{"Move": {"RequestReassign": {"unit_type": 0, "unit_id": 0}}}
```

### C2S 0x53: StaminaOn

- **Opcode:** `0x53` (`83`) | **Snake name:** `stamina_on` | **Status:** `typed` | **Owner:** `direct`
- **TypeScript SDK:** type `C2SStaminaOn` | callback `onStaminaOn` / `onC2SStaminaOn` | helper `sendStaminaOn` / `sendC2SStaminaOn`
- **Rust SDK (`d2r-mod-sdk`):** struct `c2s::StaminaOn` | callback `on_stamina_on` / `on_c2s_stamina_on` | helper `send_stamina_on` / `send_c2s_stamina_on`

*No payload fields (empty packet body).*

```json
{"StaminaOn": {}}
```

### C2S 0x54: StaminaOff

- **Opcode:** `0x54` (`84`) | **Snake name:** `stamina_off` | **Status:** `typed` | **Owner:** `direct`
- **TypeScript SDK:** type `C2SStaminaOff` | callback `onStaminaOff` / `onC2SStaminaOff` | helper `sendStaminaOff` / `sendC2SStaminaOff`
- **Rust SDK (`d2r-mod-sdk`):** struct `c2s::StaminaOff` | callback `on_stamina_off` / `on_c2s_stamina_off` | helper `send_stamina_off` / `send_c2s_stamina_off`

*No payload fields (empty packet body).*

```json
{"StaminaOff": {}}
```

### C2S 0x59: MakeEntityMove

- **Opcode:** `0x59` (`89`) | **Snake name:** `make_entity_move` | **Status:** `typed` | **Owner:** `direct`
- **TypeScript SDK:** type `C2SMakeEntityMove` | callback `onMakeEntityMove` / `onC2SMakeEntityMove` | helper `sendMakeEntityMove` / `sendC2SMakeEntityMove`
- **Rust SDK (`d2r-mod-sdk`):** struct `c2s::MakeEntityMove` | callback `on_make_entity_move` / `on_c2s_make_entity_move` | helper `send_make_entity_move` / `send_c2s_make_entity_move`

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `unit_type` | `u32` | `number` |
| `unit_id` | `u32` | `number` |
| `x` | `u32` | `number` |
| `y` | `u32` | `number` |

```json
{"MakeEntityMove": {"unit_type": 0, "unit_id": 0, "x": 0, "y": 0}}
```

### C2S 0x5F: UpdatePlayerPos

- **Opcode:** `0x5F` (`95`) | **Snake name:** `update_player_pos` | **Status:** `typed` | **Owner:** `move`
- **TypeScript SDK:** type `C2SUpdatePlayerPos` | callback `onUpdatePlayerPos` / `onC2SUpdatePlayerPos` | helper `sendUpdatePlayerPos` / `sendC2SUpdatePlayerPos`
- **Rust SDK (`d2r-mod-sdk`):** struct `c2s::UpdatePlayerPos` | callback `on_update_player_pos` / `on_c2s_update_player_pos` | helper `send_update_player_pos` / `send_c2s_update_player_pos`
- **Catalogue note:** The 5-byte width places `y` at 0x03.

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `x` | `u16` | `number` |
| `y` | `u16` | `number` |

```json
{"Move": {"UpdatePlayerPos": {"x": 0, "y": 0}}}
```


## Subsystem: Skills and Combat

Left/right skill casts (point & unit, held & Shift-stand), skill selection, stat/skill points, hotkeys, and weapon switch.

| Opcode | Packet Name | Status | Owner | Fields | TS Callback | Rust Callback |
| --- | --- | --- | --- | --- | --- | --- |
| [`0x05`](#c2s-0x05-leftskillat) | `LeftSkillAt` (`left_skill_at`) | `typed` | `cast` | 2 | `onLeftSkillAt` / `onC2SLeftSkillAt` | `on_left_skill_at` / `on_c2s_left_skill_at` |
| [`0x06`](#c2s-0x06-leftskillon) | `LeftSkillOn` (`left_skill_on`) | `typed` | `cast` | 2 | `onLeftSkillOn` / `onC2SLeftSkillOn` | `on_left_skill_on` / `on_c2s_left_skill_on` |
| [`0x07`](#c2s-0x07-leftskillonstand) | `LeftSkillOnStand` (`left_skill_on_stand`) | `typed` | `cast` | 2 | `onLeftSkillOnStand` / `onC2SLeftSkillOnStand` | `on_left_skill_on_stand` / `on_c2s_left_skill_on_stand` |
| [`0x08`](#c2s-0x08-leftskillatheld) | `LeftSkillAtHeld` (`left_skill_at_held`) | `typed` | `cast` | 2 | `onLeftSkillAtHeld` / `onC2SLeftSkillAtHeld` | `on_left_skill_at_held` / `on_c2s_left_skill_at_held` |
| [`0x09`](#c2s-0x09-leftskillonheld) | `LeftSkillOnHeld` (`left_skill_on_held`) | `typed` | `cast` | 2 | `onLeftSkillOnHeld` / `onC2SLeftSkillOnHeld` | `on_left_skill_on_held` / `on_c2s_left_skill_on_held` |
| [`0x0A`](#c2s-0x0a-leftskillonstandheld) | `LeftSkillOnStandHeld` (`left_skill_on_stand_held`) | `typed` | `cast` | 2 | `onLeftSkillOnStandHeld` / `onC2SLeftSkillOnStandHeld` | `on_left_skill_on_stand_held` / `on_c2s_left_skill_on_stand_held` |
| [`0x0B`](#c2s-0x0b-skillsignal0b) | `SkillSignal0b` (`skill_signal_0b`) | `typed` | `direct` | 0 | `onSkillSignal0b` / `onC2SSkillSignal0b` | `on_skill_signal_0b` / `on_c2s_skill_signal_0b` |
| [`0x0C`](#c2s-0x0c-rightskillat) | `RightSkillAt` (`right_skill_at`) | `typed` | `cast` | 2 | `onRightSkillAt` / `onC2SRightSkillAt` | `on_right_skill_at` / `on_c2s_right_skill_at` |
| [`0x0D`](#c2s-0x0d-rightskillon) | `RightSkillOn` (`right_skill_on`) | `typed` | `cast` | 2 | `onRightSkillOn` / `onC2SRightSkillOn` | `on_right_skill_on` / `on_c2s_right_skill_on` |
| [`0x0E`](#c2s-0x0e-rightskillonstand) | `RightSkillOnStand` (`right_skill_on_stand`) | `typed` | `cast` | 2 | `onRightSkillOnStand` / `onC2SRightSkillOnStand` | `on_right_skill_on_stand` / `on_c2s_right_skill_on_stand` |
| [`0x0F`](#c2s-0x0f-rightskillatheld) | `RightSkillAtHeld` (`right_skill_at_held`) | `typed` | `cast` | 2 | `onRightSkillAtHeld` / `onC2SRightSkillAtHeld` | `on_right_skill_at_held` / `on_c2s_right_skill_at_held` |
| [`0x10`](#c2s-0x10-rightskillonheld) | `RightSkillOnHeld` (`right_skill_on_held`) | `typed` | `cast` | 2 | `onRightSkillOnHeld` / `onC2SRightSkillOnHeld` | `on_right_skill_on_held` / `on_c2s_right_skill_on_held` |
| [`0x11`](#c2s-0x11-rightskillonstandheld) | `RightSkillOnStandHeld` (`right_skill_on_stand_held`) | `typed` | `cast` | 2 | `onRightSkillOnStandHeld` / `onC2SRightSkillOnStandHeld` | `on_right_skill_on_stand_held` / `on_c2s_right_skill_on_stand_held` |
| [`0x12`](#c2s-0x12-skillsignal12) | `SkillSignal12` (`skill_signal_12`) | `typed` | `direct` | 0 | `onSkillSignal12` / `onC2SSkillSignal12` | `on_skill_signal_12` / `on_c2s_skill_signal_12` |
| [`0x3A`](#c2s-0x3a-statpoint) | `StatPoint` (`stat_point`) | `typed` | `direct` | 1 | `onStatPoint` / `onC2SStatPoint` | `on_stat_point` / `on_c2s_stat_point` |
| [`0x3B`](#c2s-0x3b-skillpoint) | `SkillPoint` (`skill_point`) | `typed` | `direct` | 1 | `onSkillPoint` / `onC2SSkillPoint` | `on_skill_point` / `on_c2s_skill_point` |
| [`0x3C`](#c2s-0x3c-selectskill) | `SelectSkill` (`select_skill`) | `typed` | `direct` | 3 | `onSelectSkill` / `onC2SSelectSkill` | `on_select_skill` / `on_c2s_select_skill` |
| [`0x51`](#c2s-0x51-bindhotkey) | `BindHotkey` (`bind_hotkey`) | `typed` | `direct` | 4 | `onBindHotkey` / `onC2SBindHotkey` | `on_bind_hotkey` / `on_c2s_bind_hotkey` |
| [`0x60`](#c2s-0x60-switchequip) | `SwitchEquip` (`switch_equip`) | `typed` | `direct` | 0 | `onSwitchEquip` / `onC2SSwitchEquip` | `on_switch_equip` / `on_c2s_switch_equip` |

### C2S 0x05: LeftSkillAt

- **Opcode:** `0x05` (`5`) | **Snake name:** `left_skill_at` | **Status:** `typed` | **Owner:** `cast`
- **TypeScript SDK:** type `C2SLeftSkillAt` | callback `onLeftSkillAt` / `onC2SLeftSkillAt` | helper `sendLeftSkillAt` / `sendC2SLeftSkillAt`
- **Rust SDK (`d2r-mod-sdk`):** struct `c2s::LeftSkillAt` | callback `on_left_skill_at` / `on_c2s_left_skill_at` | helper `send_left_skill_at` / `send_c2s_left_skill_at`

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `x` | `u16` | `number` |
| `y` | `u16` | `number` |

```json
{"Cast": {"hand": "Left", "repeat": "Press", "target": {"Point": {"x": 0, "y": 0}}, "stand": false}}
```

### C2S 0x06: LeftSkillOn

- **Opcode:** `0x06` (`6`) | **Snake name:** `left_skill_on` | **Status:** `typed` | **Owner:** `cast`
- **TypeScript SDK:** type `C2SLeftSkillOn` | callback `onLeftSkillOn` / `onC2SLeftSkillOn` | helper `sendLeftSkillOn` / `sendC2SLeftSkillOn`
- **Rust SDK (`d2r-mod-sdk`):** struct `c2s::LeftSkillOn` | callback `on_left_skill_on` / `on_c2s_left_skill_on` | helper `send_left_skill_on` / `send_c2s_left_skill_on`

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `unit_type` | `u32` | `number` |
| `unit_id` | `u32` | `number` |

```json
{"Cast": {"hand": "Left", "repeat": "Press", "target": {"Unit": {"unit_type": 0, "unit_id": 0}}, "stand": false}}
```

### C2S 0x07: LeftSkillOnStand

- **Opcode:** `0x07` (`7`) | **Snake name:** `left_skill_on_stand` | **Status:** `typed` | **Owner:** `cast`
- **TypeScript SDK:** type `C2SLeftSkillOnStand` | callback `onLeftSkillOnStand` / `onC2SLeftSkillOnStand` | helper `sendLeftSkillOnStand` / `sendC2SLeftSkillOnStand`
- **Rust SDK (`d2r-mod-sdk`):** struct `c2s::LeftSkillOnStand` | callback `on_left_skill_on_stand` / `on_c2s_left_skill_on_stand` | helper `send_left_skill_on_stand` / `send_c2s_left_skill_on_stand`

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `unit_type` | `u32` | `number` |
| `unit_id` | `u32` | `number` |

```json
{"Cast": {"hand": "Left", "repeat": "Press", "target": {"Unit": {"unit_type": 0, "unit_id": 0}}, "stand": true}}
```

### C2S 0x08: LeftSkillAtHeld

- **Opcode:** `0x08` (`8`) | **Snake name:** `left_skill_at_held` | **Status:** `typed` | **Owner:** `cast`
- **TypeScript SDK:** type `C2SLeftSkillAtHeld` | callback `onLeftSkillAtHeld` / `onC2SLeftSkillAtHeld` | helper `sendLeftSkillAtHeld` / `sendC2SLeftSkillAtHeld`
- **Rust SDK (`d2r-mod-sdk`):** struct `c2s::LeftSkillAtHeld` | callback `on_left_skill_at_held` / `on_c2s_left_skill_at_held` | helper `send_left_skill_at_held` / `send_c2s_left_skill_at_held`

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `x` | `u16` | `number` |
| `y` | `u16` | `number` |

```json
{"Cast": {"hand": "Left", "repeat": "Held", "target": {"Point": {"x": 0, "y": 0}}, "stand": false}}
```

### C2S 0x09: LeftSkillOnHeld

- **Opcode:** `0x09` (`9`) | **Snake name:** `left_skill_on_held` | **Status:** `typed` | **Owner:** `cast`
- **TypeScript SDK:** type `C2SLeftSkillOnHeld` | callback `onLeftSkillOnHeld` / `onC2SLeftSkillOnHeld` | helper `sendLeftSkillOnHeld` / `sendC2SLeftSkillOnHeld`
- **Rust SDK (`d2r-mod-sdk`):** struct `c2s::LeftSkillOnHeld` | callback `on_left_skill_on_held` / `on_c2s_left_skill_on_held` | helper `send_left_skill_on_held` / `send_c2s_left_skill_on_held`

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `unit_type` | `u32` | `number` |
| `unit_id` | `u32` | `number` |

```json
{"Cast": {"hand": "Left", "repeat": "Held", "target": {"Unit": {"unit_type": 0, "unit_id": 0}}, "stand": false}}
```

### C2S 0x0A: LeftSkillOnStandHeld

- **Opcode:** `0x0A` (`10`) | **Snake name:** `left_skill_on_stand_held` | **Status:** `typed` | **Owner:** `cast`
- **TypeScript SDK:** type `C2SLeftSkillOnStandHeld` | callback `onLeftSkillOnStandHeld` / `onC2SLeftSkillOnStandHeld` | helper `sendLeftSkillOnStandHeld` / `sendC2SLeftSkillOnStandHeld`
- **Rust SDK (`d2r-mod-sdk`):** struct `c2s::LeftSkillOnStandHeld` | callback `on_left_skill_on_stand_held` / `on_c2s_left_skill_on_stand_held` | helper `send_left_skill_on_stand_held` / `send_c2s_left_skill_on_stand_held`

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `unit_type` | `u32` | `number` |
| `unit_id` | `u32` | `number` |

```json
{"Cast": {"hand": "Left", "repeat": "Held", "target": {"Unit": {"unit_type": 0, "unit_id": 0}}, "stand": true}}
```

### C2S 0x0B: SkillSignal0b

- **Opcode:** `0x0B` (`11`) | **Snake name:** `skill_signal_0b` | **Status:** `typed` | **Owner:** `direct`
- **TypeScript SDK:** type `C2SSkillSignal0b` | callback `onSkillSignal0b` / `onC2SSkillSignal0b` | helper `sendSkillSignal0b` / `sendC2SSkillSignal0b`
- **Rust SDK (`d2r-mod-sdk`):** struct `c2s::SkillSignal0b` | callback `on_skill_signal_0b` / `on_c2s_skill_signal_0b` | helper `send_skill_signal_0b` / `send_c2s_skill_signal_0b`
- **Catalogue note:** No fields (MephisTools SKILLUNK1).

*No payload fields (empty packet body).*

```json
{"SkillSignal0b": {}}
```

### C2S 0x0C: RightSkillAt

- **Opcode:** `0x0C` (`12`) | **Snake name:** `right_skill_at` | **Status:** `typed` | **Owner:** `cast`
- **TypeScript SDK:** type `C2SRightSkillAt` | callback `onRightSkillAt` / `onC2SRightSkillAt` | helper `sendRightSkillAt` / `sendC2SRightSkillAt`
- **Rust SDK (`d2r-mod-sdk`):** struct `c2s::RightSkillAt` | callback `on_right_skill_at` / `on_c2s_right_skill_at` | helper `send_right_skill_at` / `send_c2s_right_skill_at`

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `x` | `u16` | `number` |
| `y` | `u16` | `number` |

```json
{"Cast": {"hand": "Right", "repeat": "Press", "target": {"Point": {"x": 0, "y": 0}}, "stand": false}}
```

### C2S 0x0D: RightSkillOn

- **Opcode:** `0x0D` (`13`) | **Snake name:** `right_skill_on` | **Status:** `typed` | **Owner:** `cast`
- **TypeScript SDK:** type `C2SRightSkillOn` | callback `onRightSkillOn` / `onC2SRightSkillOn` | helper `sendRightSkillOn` / `sendC2SRightSkillOn`
- **Rust SDK (`d2r-mod-sdk`):** struct `c2s::RightSkillOn` | callback `on_right_skill_on` / `on_c2s_right_skill_on` | helper `send_right_skill_on` / `send_c2s_right_skill_on`

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `unit_type` | `u32` | `number` |
| `unit_id` | `u32` | `number` |

```json
{"Cast": {"hand": "Right", "repeat": "Press", "target": {"Unit": {"unit_type": 0, "unit_id": 0}}, "stand": false}}
```

### C2S 0x0E: RightSkillOnStand

- **Opcode:** `0x0E` (`14`) | **Snake name:** `right_skill_on_stand` | **Status:** `typed` | **Owner:** `cast`
- **TypeScript SDK:** type `C2SRightSkillOnStand` | callback `onRightSkillOnStand` / `onC2SRightSkillOnStand` | helper `sendRightSkillOnStand` / `sendC2SRightSkillOnStand`
- **Rust SDK (`d2r-mod-sdk`):** struct `c2s::RightSkillOnStand` | callback `on_right_skill_on_stand` / `on_c2s_right_skill_on_stand` | helper `send_right_skill_on_stand` / `send_c2s_right_skill_on_stand`

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `unit_type` | `u32` | `number` |
| `unit_id` | `u32` | `number` |

```json
{"Cast": {"hand": "Right", "repeat": "Press", "target": {"Unit": {"unit_type": 0, "unit_id": 0}}, "stand": true}}
```

### C2S 0x0F: RightSkillAtHeld

- **Opcode:** `0x0F` (`15`) | **Snake name:** `right_skill_at_held` | **Status:** `typed` | **Owner:** `cast`
- **TypeScript SDK:** type `C2SRightSkillAtHeld` | callback `onRightSkillAtHeld` / `onC2SRightSkillAtHeld` | helper `sendRightSkillAtHeld` / `sendC2SRightSkillAtHeld`
- **Rust SDK (`d2r-mod-sdk`):** struct `c2s::RightSkillAtHeld` | callback `on_right_skill_at_held` / `on_c2s_right_skill_at_held` | helper `send_right_skill_at_held` / `send_c2s_right_skill_at_held`

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `x` | `u16` | `number` |
| `y` | `u16` | `number` |

```json
{"Cast": {"hand": "Right", "repeat": "Held", "target": {"Point": {"x": 0, "y": 0}}, "stand": false}}
```

### C2S 0x10: RightSkillOnHeld

- **Opcode:** `0x10` (`16`) | **Snake name:** `right_skill_on_held` | **Status:** `typed` | **Owner:** `cast`
- **TypeScript SDK:** type `C2SRightSkillOnHeld` | callback `onRightSkillOnHeld` / `onC2SRightSkillOnHeld` | helper `sendRightSkillOnHeld` / `sendC2SRightSkillOnHeld`
- **Rust SDK (`d2r-mod-sdk`):** struct `c2s::RightSkillOnHeld` | callback `on_right_skill_on_held` / `on_c2s_right_skill_on_held` | helper `send_right_skill_on_held` / `send_c2s_right_skill_on_held`

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `unit_type` | `u32` | `number` |
| `unit_id` | `u32` | `number` |

```json
{"Cast": {"hand": "Right", "repeat": "Held", "target": {"Unit": {"unit_type": 0, "unit_id": 0}}, "stand": false}}
```

### C2S 0x11: RightSkillOnStandHeld

- **Opcode:** `0x11` (`17`) | **Snake name:** `right_skill_on_stand_held` | **Status:** `typed` | **Owner:** `cast`
- **TypeScript SDK:** type `C2SRightSkillOnStandHeld` | callback `onRightSkillOnStandHeld` / `onC2SRightSkillOnStandHeld` | helper `sendRightSkillOnStandHeld` / `sendC2SRightSkillOnStandHeld`
- **Rust SDK (`d2r-mod-sdk`):** struct `c2s::RightSkillOnStandHeld` | callback `on_right_skill_on_stand_held` / `on_c2s_right_skill_on_stand_held` | helper `send_right_skill_on_stand_held` / `send_c2s_right_skill_on_stand_held`

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `unit_type` | `u32` | `number` |
| `unit_id` | `u32` | `number` |

```json
{"Cast": {"hand": "Right", "repeat": "Held", "target": {"Unit": {"unit_type": 0, "unit_id": 0}}, "stand": true}}
```

### C2S 0x12: SkillSignal12

- **Opcode:** `0x12` (`18`) | **Snake name:** `skill_signal_12` | **Status:** `typed` | **Owner:** `direct`
- **TypeScript SDK:** type `C2SSkillSignal12` | callback `onSkillSignal12` / `onC2SSkillSignal12` | helper `sendSkillSignal12` / `sendC2SSkillSignal12`
- **Rust SDK (`d2r-mod-sdk`):** struct `c2s::SkillSignal12` | callback `on_skill_signal_12` / `on_c2s_skill_signal_12` | helper `send_skill_signal_12` / `send_c2s_skill_signal_12`
- **Catalogue note:** No fields (MephisTools SKILLUNK2).

*No payload fields (empty packet body).*

```json
{"SkillSignal12": {}}
```

### C2S 0x3A: StatPoint

- **Opcode:** `0x3A` (`58`) | **Snake name:** `stat_point` | **Status:** `typed` | **Owner:** `direct`
- **TypeScript SDK:** type `C2SStatPoint` | callback `onStatPoint` / `onC2SStatPoint` | helper `sendStatPoint` / `sendC2SStatPoint`
- **Rust SDK (`d2r-mod-sdk`):** struct `c2s::StatPoint` | callback `on_stat_point` / `on_c2s_stat_point` | helper `send_stat_point` / `send_c2s_stat_point`

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `stat` | `u16` | `number` |

```json
{"StatPoint": {"stat": 0}}
```

### C2S 0x3B: SkillPoint

- **Opcode:** `0x3B` (`59`) | **Snake name:** `skill_point` | **Status:** `typed` | **Owner:** `direct`
- **TypeScript SDK:** type `C2SSkillPoint` | callback `onSkillPoint` / `onC2SSkillPoint` | helper `sendSkillPoint` / `sendC2SSkillPoint`
- **Rust SDK (`d2r-mod-sdk`):** struct `c2s::SkillPoint` | callback `on_skill_point` / `on_c2s_skill_point` | helper `send_skill_point` / `send_c2s_skill_point`

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `skill` | `u16` | `number` |

```json
{"SkillPoint": {"skill": 0}}
```

### C2S 0x3C: SelectSkill

- **Opcode:** `0x3C` (`60`) | **Snake name:** `select_skill` | **Status:** `typed` | **Owner:** `direct`
- **TypeScript SDK:** type `C2SSelectSkill` | callback `onSelectSkill` / `onC2SSelectSkill` | helper `sendSelectSkill` / `sendC2SSelectSkill`
- **Rust SDK (`d2r-mod-sdk`):** struct `c2s::SelectSkill` | callback `on_select_skill` / `on_c2s_select_skill` | helper `send_select_skill` / `send_c2s_select_skill`
- **Catalogue note:** The 9-byte width places the flags at 0x05.

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `skill` | `u16` | `number` |
| `hand` | `u16` | `number` |
| `source` | `u32` | `number` |

```json
{"SelectSkill": {"skill": 0, "hand": 0, "source": 0}}
```

### C2S 0x51: BindHotkey

- **Opcode:** `0x51` (`81`) | **Snake name:** `bind_hotkey` | **Status:** `typed` | **Owner:** `direct`
- **TypeScript SDK:** type `C2SBindHotkey` | callback `onBindHotkey` / `onC2SBindHotkey` | helper `sendBindHotkey` / `sendC2SBindHotkey`
- **Rust SDK (`d2r-mod-sdk`):** struct `c2s::BindHotkey` | callback `on_bind_hotkey` / `on_c2s_bind_hotkey` | helper `send_bind_hotkey` / `send_c2s_bind_hotkey`
- **Catalogue note:** The u32 at 0x01: skill bits 0-14, left hand bit 15, hotkey from bit 16 (below 16; 0xFFFF clears).

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `skill` | `u16` | `number` |
| `left` | `bool` | `boolean` |
| `hotkey` | `u16` | `number` |
| `item_id` | `u32` | `number` |

```json
{"BindHotkey": {"skill": 0, "left": false, "hotkey": 0, "item_id": 0}}
```

### C2S 0x60: SwitchEquip

- **Opcode:** `0x60` (`96`) | **Snake name:** `switch_equip` | **Status:** `typed` | **Owner:** `direct`
- **TypeScript SDK:** type `C2SSwitchEquip` | callback `onSwitchEquip` / `onC2SSwitchEquip` | helper `sendSwitchEquip` / `sendC2SSwitchEquip`
- **Rust SDK (`d2r-mod-sdk`):** struct `c2s::SwitchEquip` | callback `on_switch_equip` / `on_c2s_switch_equip` | helper `send_switch_equip` / `send_c2s_switch_equip`

*No payload fields (empty packet body).*

```json
{"SwitchEquip": {}}
```


## Subsystem: Items and Inventory

Item pickup/drop, inventory/belt/body/cube transfers, socketing, identification, stacking, and gold drops.

| Opcode | Packet Name | Status | Owner | Fields | TS Callback | Rust Callback |
| --- | --- | --- | --- | --- | --- | --- |
| [`0x16`](#c2s-0x16-pickupitem) | `PickupItem` (`pickup_item`) | `typed` | `direct` | 3 | `onPickupItem` / `onC2SPickupItem` | `on_pickup_item` / `on_c2s_pickup_item` |
| [`0x17`](#c2s-0x17-dropitem) | `DropItem` (`drop_item`) | `typed` | `direct` | 1 | `onDropItem` / `onC2SDropItem` | `on_drop_item` / `on_c2s_drop_item` |
| [`0x18`](#c2s-0x18-itemtobuffer) | `ItemToBuffer` (`item_to_buffer`) | `typed` | `direct` | 4 | `onItemToBuffer` / `onC2SItemToBuffer` | `on_item_to_buffer` / `on_c2s_item_to_buffer` |
| [`0x19`](#c2s-0x19-pickupbufferitem) | `PickupBufferItem` (`pickup_buffer_item`) | `typed` | `direct` | 1 | `onPickupBufferItem` / `onC2SPickupBufferItem` | `on_pickup_buffer_item` / `on_c2s_pickup_buffer_item` |
| [`0x1A`](#c2s-0x1a-itemtobody) | `ItemToBody` (`item_to_body`) | `typed` | `direct` | 2 | `onItemToBody` / `onC2SItemToBody` | `on_item_to_body` / `on_c2s_item_to_body` |
| [`0x1B`](#c2s-0x1b-swaptwohanded) | `SwapTwoHanded` (`swap_two_handed`) | `typed` | `direct` | 2 | `onSwapTwoHanded` / `onC2SSwapTwoHanded` | `on_swap_two_handed` / `on_c2s_swap_two_handed` |
| [`0x1C`](#c2s-0x1c-pickupbodyitem) | `PickupBodyItem` (`pickup_body_item`) | `typed` | `direct` | 1 | `onPickupBodyItem` / `onC2SPickupBodyItem` | `on_pickup_body_item` / `on_c2s_pickup_body_item` |
| [`0x1D`](#c2s-0x1d-switchbodyitem) | `SwitchBodyItem` (`switch_body_item`) | `typed` | `direct` | 2 | `onSwitchBodyItem` / `onC2SSwitchBodyItem` | `on_switch_body_item` / `on_c2s_switch_body_item` |
| [`0x1E`](#c2s-0x1e-switchbodyitem2) | `SwitchBodyItem2` (`switch_body_item_2`) | `typed` | `direct` | 2 | `onSwitchBodyItem2` / `onC2SSwitchBodyItem2` | `on_switch_body_item_2` / `on_c2s_switch_body_item_2` |
| [`0x1F`](#c2s-0x1f-switchinventoryitem) | `SwitchInventoryItem` (`switch_inventory_item`) | `typed` | `direct` | 4 | `onSwitchInventoryItem` / `onC2SSwitchInventoryItem` | `on_switch_inventory_item` / `on_c2s_switch_inventory_item` |
| [`0x20`](#c2s-0x20-useitem) | `UseItem` (`use_item`) | `typed` | `direct` | 3 | `onUseItem` / `onC2SUseItem` | `on_use_item` / `on_c2s_use_item` |
| [`0x21`](#c2s-0x21-stackitem) | `StackItem` (`stack_item`) | `typed` | `direct` | 2 | `onStackItem` / `onC2SStackItem` | `on_stack_item` / `on_c2s_stack_item` |
| [`0x22`](#c2s-0x22-unstackitem) | `UnstackItem` (`unstack_item`) | `typed` | `direct` | 1 | `onUnstackItem` / `onC2SUnstackItem` | `on_unstack_item` / `on_c2s_unstack_item` |
| [`0x23`](#c2s-0x23-itemtobelt) | `ItemToBelt` (`item_to_belt`) | `typed` | `direct` | 2 | `onItemToBelt` / `onC2SItemToBelt` | `on_item_to_belt` / `on_c2s_item_to_belt` |
| [`0x24`](#c2s-0x24-removebeltitem) | `RemoveBeltItem` (`remove_belt_item`) | `typed` | `direct` | 1 | `onRemoveBeltItem` / `onC2SRemoveBeltItem` | `on_remove_belt_item` / `on_c2s_remove_belt_item` |
| [`0x25`](#c2s-0x25-switchbeltitem) | `SwitchBeltItem` (`switch_belt_item`) | `typed` | `direct` | 2 | `onSwitchBeltItem` / `onC2SSwitchBeltItem` | `on_switch_belt_item` / `on_c2s_switch_belt_item` |
| [`0x26`](#c2s-0x26-usebeltitem) | `UseBeltItem` (`use_belt_item`) | `typed` | `direct` | 3 | `onUseBeltItem` / `onC2SUseBeltItem` | `on_use_belt_item` / `on_c2s_use_belt_item` |
| [`0x27`](#c2s-0x27-identifyitem) | `IdentifyItem` (`identify_item`) | `typed` | `direct` | 2 | `onIdentifyItem` / `onC2SIdentifyItem` | `on_identify_item` / `on_c2s_identify_item` |
| [`0x28`](#c2s-0x28-insertsocket) | `InsertSocket` (`insert_socket`) | `typed` | `direct` | 2 | `onInsertSocket` / `onC2SInsertSocket` | `on_insert_socket` / `on_c2s_insert_socket` |
| [`0x29`](#c2s-0x29-scrolltotome) | `ScrollToTome` (`scroll_to_tome`) | `typed` | `direct` | 2 | `onScrollToTome` / `onC2SScrollToTome` | `on_scroll_to_tome` / `on_c2s_scroll_to_tome` |
| [`0x2A`](#c2s-0x2a-itemtocube) | `ItemToCube` (`item_to_cube`) | `typed` | `direct` | 2 | `onItemToCube` / `onC2SItemToCube` | `on_item_to_cube` / `on_c2s_item_to_cube` |
| [`0x3E`](#c2s-0x3e-updateitemstat) | `UpdateItemStat` (`update_item_stat`) | `typed` | `direct` | 1 | `onUpdateItemStat` / `onC2SUpdateItemStat` | `on_update_item_stat` / `on_c2s_update_item_stat` |
| [`0x44`](#c2s-0x44-anvilslot) | `AnvilSlot` (`anvil_slot`) | `typed` | `direct` | 5 | `onAnvilSlot` / `onC2SAnvilSlot` | `on_anvil_slot` / `on_c2s_anvil_slot` |
| [`0x4C`](#c2s-0x4c-transmogrify) | `Transmogrify` (`transmogrify`) | `typed` | `direct` | 1 | `onTransmogrify` / `onC2STransmogrify` | `on_transmogrify` / `on_c2s_transmogrify` |
| [`0x50`](#c2s-0x50-dropgold) | `DropGold` (`drop_gold`) | `typed` | `direct` | 2 | `onDropGold` / `onC2SDropGold` | `on_drop_gold` / `on_c2s_drop_gold` |
| [`0x61`](#c2s-0x61-droppickupmercitem) | `DropPickupMercItem` (`drop_pickup_merc_item`) | `typed` | `direct` | 1 | `onDropPickupMercItem` / `onC2SDropPickupMercItem` | `on_drop_pickup_merc_item` / `on_c2s_drop_pickup_merc_item` |
| [`0x63`](#c2s-0x63-shiftclicktobelt) | `ShiftClickToBelt` (`shift_click_to_belt`) | `typed` | `direct` | 1 | `onShiftClickToBelt` / `onC2SShiftClickToBelt` | `on_shift_click_to_belt` / `on_c2s_shift_click_to_belt` |

### C2S 0x16: PickupItem

- **Opcode:** `0x16` (`22`) | **Snake name:** `pickup_item` | **Status:** `typed` | **Owner:** `direct`
- **TypeScript SDK:** type `C2SPickupItem` | callback `onPickupItem` / `onC2SPickupItem` | helper `sendPickupItem` / `sendC2SPickupItem`
- **Rust SDK (`d2r-mod-sdk`):** struct `c2s::PickupItem` | callback `on_pickup_item` / `on_c2s_pickup_item` | helper `send_pickup_item` / `send_c2s_pickup_item`

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `unit_type` | `u32` | `number` |
| `unit_id` | `u32` | `number` |
| `to_cursor` | `u32` | `number` |

```json
{"PickupItem": {"unit_type": 0, "unit_id": 0, "to_cursor": 0}}
```

### C2S 0x17: DropItem

- **Opcode:** `0x17` (`23`) | **Snake name:** `drop_item` | **Status:** `typed` | **Owner:** `direct`
- **TypeScript SDK:** type `C2SDropItem` | callback `onDropItem` / `onC2SDropItem` | helper `sendDropItem` / `sendC2SDropItem`
- **Rust SDK (`d2r-mod-sdk`):** struct `c2s::DropItem` | callback `on_drop_item` / `on_c2s_drop_item` | helper `send_drop_item` / `send_c2s_drop_item`

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `item_id` | `u32` | `number` |

```json
{"DropItem": {"item_id": 0}}
```

### C2S 0x18: ItemToBuffer

- **Opcode:** `0x18` (`24`) | **Snake name:** `item_to_buffer` | **Status:** `typed` | **Owner:** `direct`
- **TypeScript SDK:** type `C2SItemToBuffer` | callback `onItemToBuffer` / `onC2SItemToBuffer` | helper `sendItemToBuffer` / `sendC2SItemToBuffer`
- **Rust SDK (`d2r-mod-sdk`):** struct `c2s::ItemToBuffer` | callback `on_item_to_buffer` / `on_c2s_item_to_buffer` | helper `send_item_to_buffer` / `send_c2s_item_to_buffer`

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `item_id` | `u32` | `number` |
| `x` | `u32` | `number` |
| `y` | `u32` | `number` |
| `page` | `u32` | `number` |

```json
{"ItemToBuffer": {"item_id": 0, "x": 0, "y": 0, "page": 0}}
```

### C2S 0x19: PickupBufferItem

- **Opcode:** `0x19` (`25`) | **Snake name:** `pickup_buffer_item` | **Status:** `typed` | **Owner:** `direct`
- **TypeScript SDK:** type `C2SPickupBufferItem` | callback `onPickupBufferItem` / `onC2SPickupBufferItem` | helper `sendPickupBufferItem` / `sendC2SPickupBufferItem`
- **Rust SDK (`d2r-mod-sdk`):** struct `c2s::PickupBufferItem` | callback `on_pickup_buffer_item` / `on_c2s_pickup_buffer_item` | helper `send_pickup_buffer_item` / `send_c2s_pickup_buffer_item`

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `item_id` | `u32` | `number` |

```json
{"PickupBufferItem": {"item_id": 0}}
```

### C2S 0x1A: ItemToBody

- **Opcode:** `0x1A` (`26`) | **Snake name:** `item_to_body` | **Status:** `typed` | **Owner:** `direct`
- **TypeScript SDK:** type `C2SItemToBody` | callback `onItemToBody` / `onC2SItemToBody` | helper `sendItemToBody` / `sendC2SItemToBody`
- **Rust SDK (`d2r-mod-sdk`):** struct `c2s::ItemToBody` | callback `on_item_to_body` / `on_c2s_item_to_body` | helper `send_item_to_body` / `send_c2s_item_to_body`

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `item_id` | `u32` | `number` |
| `body_loc` | `u32` | `number` |

```json
{"ItemToBody": {"item_id": 0, "body_loc": 0}}
```

### C2S 0x1B: SwapTwoHanded

- **Opcode:** `0x1B` (`27`) | **Snake name:** `swap_two_handed` | **Status:** `typed` | **Owner:** `direct`
- **TypeScript SDK:** type `C2SSwapTwoHanded` | callback `onSwapTwoHanded` / `onC2SSwapTwoHanded` | helper `sendSwapTwoHanded` / `sendC2SSwapTwoHanded`
- **Rust SDK (`d2r-mod-sdk`):** struct `c2s::SwapTwoHanded` | callback `on_swap_two_handed` / `on_c2s_swap_two_handed` | helper `send_swap_two_handed` / `send_c2s_swap_two_handed`

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `item_id` | `u32` | `number` |
| `body_loc` | `u32` | `number` |

```json
{"SwapTwoHanded": {"item_id": 0, "body_loc": 0}}
```

### C2S 0x1C: PickupBodyItem

- **Opcode:** `0x1C` (`28`) | **Snake name:** `pickup_body_item` | **Status:** `typed` | **Owner:** `direct`
- **TypeScript SDK:** type `C2SPickupBodyItem` | callback `onPickupBodyItem` / `onC2SPickupBodyItem` | helper `sendPickupBodyItem` / `sendC2SPickupBodyItem`
- **Rust SDK (`d2r-mod-sdk`):** struct `c2s::PickupBodyItem` | callback `on_pickup_body_item` / `on_c2s_pickup_body_item` | helper `send_pickup_body_item` / `send_c2s_pickup_body_item`

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `body_loc` | `u16` | `number` |

```json
{"PickupBodyItem": {"body_loc": 0}}
```

### C2S 0x1D: SwitchBodyItem

- **Opcode:** `0x1D` (`29`) | **Snake name:** `switch_body_item` | **Status:** `typed` | **Owner:** `direct`
- **TypeScript SDK:** type `C2SSwitchBodyItem` | callback `onSwitchBodyItem` / `onC2SSwitchBodyItem` | helper `sendSwitchBodyItem` / `sendC2SSwitchBodyItem`
- **Rust SDK (`d2r-mod-sdk`):** struct `c2s::SwitchBodyItem` | callback `on_switch_body_item` / `on_c2s_switch_body_item` | helper `send_switch_body_item` / `send_c2s_switch_body_item`

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `item_id` | `u32` | `number` |
| `body_loc` | `u32` | `number` |

```json
{"SwitchBodyItem": {"item_id": 0, "body_loc": 0}}
```

### C2S 0x1E: SwitchBodyItem2

- **Opcode:** `0x1E` (`30`) | **Snake name:** `switch_body_item_2` | **Status:** `typed` | **Owner:** `direct`
- **TypeScript SDK:** type `C2SSwitchBodyItem2` | callback `onSwitchBodyItem2` / `onC2SSwitchBodyItem2` | helper `sendSwitchBodyItem2` / `sendC2SSwitchBodyItem2`
- **Rust SDK (`d2r-mod-sdk`):** struct `c2s::SwitchBodyItem2` | callback `on_switch_body_item_2` / `on_c2s_switch_body_item_2` | helper `send_switch_body_item_2` / `send_c2s_switch_body_item_2`

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `item_id` | `u32` | `number` |
| `body_loc` | `u32` | `number` |

```json
{"SwitchBodyItem2": {"item_id": 0, "body_loc": 0}}
```

### C2S 0x1F: SwitchInventoryItem

- **Opcode:** `0x1F` (`31`) | **Snake name:** `switch_inventory_item` | **Status:** `typed` | **Owner:** `direct`
- **TypeScript SDK:** type `C2SSwitchInventoryItem` | callback `onSwitchInventoryItem` / `onC2SSwitchInventoryItem` | helper `sendSwitchInventoryItem` / `sendC2SSwitchInventoryItem`
- **Rust SDK (`d2r-mod-sdk`):** struct `c2s::SwitchInventoryItem` | callback `on_switch_inventory_item` / `on_c2s_switch_inventory_item` | helper `send_switch_inventory_item` / `send_c2s_switch_inventory_item`

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `cursor_item_id` | `u32` | `number` |
| `item_id` | `u32` | `number` |
| `x` | `u32` | `number` |
| `y` | `u32` | `number` |

```json
{"SwitchInventoryItem": {"cursor_item_id": 0, "item_id": 0, "x": 0, "y": 0}}
```

### C2S 0x20: UseItem

- **Opcode:** `0x20` (`32`) | **Snake name:** `use_item` | **Status:** `typed` | **Owner:** `direct`
- **TypeScript SDK:** type `C2SUseItem` | callback `onUseItem` / `onC2SUseItem` | helper `sendUseItem` / `sendC2SUseItem`
- **Rust SDK (`d2r-mod-sdk`):** struct `c2s::UseItem` | callback `on_use_item` / `on_c2s_use_item` | helper `send_use_item` / `send_c2s_use_item`

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `item_id` | `u32` | `number` |
| `x` | `u32` | `number` |
| `y` | `u32` | `number` |

```json
{"UseItem": {"item_id": 0, "x": 0, "y": 0}}
```

### C2S 0x21: StackItem

- **Opcode:** `0x21` (`33`) | **Snake name:** `stack_item` | **Status:** `typed` | **Owner:** `direct`
- **TypeScript SDK:** type `C2SStackItem` | callback `onStackItem` / `onC2SStackItem` | helper `sendStackItem` / `sendC2SStackItem`
- **Rust SDK (`d2r-mod-sdk`):** struct `c2s::StackItem` | callback `on_stack_item` / `on_c2s_stack_item` | helper `send_stack_item` / `send_c2s_stack_item`

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `cursor_item_id` | `u32` | `number` |
| `item_id` | `u32` | `number` |

```json
{"StackItem": {"cursor_item_id": 0, "item_id": 0}}
```

### C2S 0x22: UnstackItem

- **Opcode:** `0x22` (`34`) | **Snake name:** `unstack_item` | **Status:** `typed` | **Owner:** `direct`
- **TypeScript SDK:** type `C2SUnstackItem` | callback `onUnstackItem` / `onC2SUnstackItem` | helper `sendUnstackItem` / `sendC2SUnstackItem`
- **Rust SDK (`d2r-mod-sdk`):** struct `c2s::UnstackItem` | callback `on_unstack_item` / `on_c2s_unstack_item` | helper `send_unstack_item` / `send_c2s_unstack_item`

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `item_id` | `u32` | `number` |

```json
{"UnstackItem": {"item_id": 0}}
```

### C2S 0x23: ItemToBelt

- **Opcode:** `0x23` (`35`) | **Snake name:** `item_to_belt` | **Status:** `typed` | **Owner:** `direct`
- **TypeScript SDK:** type `C2SItemToBelt` | callback `onItemToBelt` / `onC2SItemToBelt` | helper `sendItemToBelt` / `sendC2SItemToBelt`
- **Rust SDK (`d2r-mod-sdk`):** struct `c2s::ItemToBelt` | callback `on_item_to_belt` / `on_c2s_item_to_belt` | helper `send_item_to_belt` / `send_c2s_item_to_belt`

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `cursor_item_id` | `u32` | `number` |
| `slot` | `u32` | `number` |

```json
{"ItemToBelt": {"cursor_item_id": 0, "slot": 0}}
```

### C2S 0x24: RemoveBeltItem

- **Opcode:** `0x24` (`36`) | **Snake name:** `remove_belt_item` | **Status:** `typed` | **Owner:** `direct`
- **TypeScript SDK:** type `C2SRemoveBeltItem` | callback `onRemoveBeltItem` / `onC2SRemoveBeltItem` | helper `sendRemoveBeltItem` / `sendC2SRemoveBeltItem`
- **Rust SDK (`d2r-mod-sdk`):** struct `c2s::RemoveBeltItem` | callback `on_remove_belt_item` / `on_c2s_remove_belt_item` | helper `send_remove_belt_item` / `send_c2s_remove_belt_item`

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `item_id` | `u32` | `number` |

```json
{"RemoveBeltItem": {"item_id": 0}}
```

### C2S 0x25: SwitchBeltItem

- **Opcode:** `0x25` (`37`) | **Snake name:** `switch_belt_item` | **Status:** `typed` | **Owner:** `direct`
- **TypeScript SDK:** type `C2SSwitchBeltItem` | callback `onSwitchBeltItem` / `onC2SSwitchBeltItem` | helper `sendSwitchBeltItem` / `sendC2SSwitchBeltItem`
- **Rust SDK (`d2r-mod-sdk`):** struct `c2s::SwitchBeltItem` | callback `on_switch_belt_item` / `on_c2s_switch_belt_item` | helper `send_switch_belt_item` / `send_c2s_switch_belt_item`

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `cursor_item_id` | `u32` | `number` |
| `item_id` | `u32` | `number` |

```json
{"SwitchBeltItem": {"cursor_item_id": 0, "item_id": 0}}
```

### C2S 0x26: UseBeltItem

- **Opcode:** `0x26` (`38`) | **Snake name:** `use_belt_item` | **Status:** `typed` | **Owner:** `direct`
- **TypeScript SDK:** type `C2SUseBeltItem` | callback `onUseBeltItem` / `onC2SUseBeltItem` | helper `sendUseBeltItem` / `sendC2SUseBeltItem`
- **Rust SDK (`d2r-mod-sdk`):** struct `c2s::UseBeltItem` | callback `on_use_belt_item` / `on_c2s_use_belt_item` | helper `send_use_belt_item` / `send_c2s_use_belt_item`
- **Catalogue note:** The client writes 0 at 0x09; the server reads `item_id` and `on_merc` only.

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `item_id` | `u32` | `number` |
| `on_merc` | `u32` | `number` |
| `zero_09` | `u32` | `number` |

```json
{"UseBeltItem": {"item_id": 0, "on_merc": 0, "zero_09": 0}}
```

### C2S 0x27: IdentifyItem

- **Opcode:** `0x27` (`39`) | **Snake name:** `identify_item` | **Status:** `typed` | **Owner:** `direct`
- **TypeScript SDK:** type `C2SIdentifyItem` | callback `onIdentifyItem` / `onC2SIdentifyItem` | helper `sendIdentifyItem` / `sendC2SIdentifyItem`
- **Rust SDK (`d2r-mod-sdk`):** struct `c2s::IdentifyItem` | callback `on_identify_item` / `on_c2s_identify_item` | helper `send_identify_item` / `send_c2s_identify_item`

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `item_id` | `u32` | `number` |
| `tool_id` | `u32` | `number` |

```json
{"IdentifyItem": {"item_id": 0, "tool_id": 0}}
```

### C2S 0x28: InsertSocket

- **Opcode:** `0x28` (`40`) | **Snake name:** `insert_socket` | **Status:** `typed` | **Owner:** `direct`
- **TypeScript SDK:** type `C2SInsertSocket` | callback `onInsertSocket` / `onC2SInsertSocket` | helper `sendInsertSocket` / `sendC2SInsertSocket`
- **Rust SDK (`d2r-mod-sdk`):** struct `c2s::InsertSocket` | callback `on_insert_socket` / `on_c2s_insert_socket` | helper `send_insert_socket` / `send_c2s_insert_socket`

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `cursor_item_id` | `u32` | `number` |
| `item_id` | `u32` | `number` |

```json
{"InsertSocket": {"cursor_item_id": 0, "item_id": 0}}
```

### C2S 0x29: ScrollToTome

- **Opcode:** `0x29` (`41`) | **Snake name:** `scroll_to_tome` | **Status:** `typed` | **Owner:** `direct`
- **TypeScript SDK:** type `C2SScrollToTome` | callback `onScrollToTome` / `onC2SScrollToTome` | helper `sendScrollToTome` / `sendC2SScrollToTome`
- **Rust SDK (`d2r-mod-sdk`):** struct `c2s::ScrollToTome` | callback `on_scroll_to_tome` / `on_c2s_scroll_to_tome` | helper `send_scroll_to_tome` / `send_c2s_scroll_to_tome`

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `scroll_id` | `u32` | `number` |
| `tome_id` | `u32` | `number` |

```json
{"ScrollToTome": {"scroll_id": 0, "tome_id": 0}}
```

### C2S 0x2A: ItemToCube

- **Opcode:** `0x2A` (`42`) | **Snake name:** `item_to_cube` | **Status:** `typed` | **Owner:** `direct`
- **TypeScript SDK:** type `C2SItemToCube` | callback `onItemToCube` / `onC2SItemToCube` | helper `sendItemToCube` / `sendC2SItemToCube`
- **Rust SDK (`d2r-mod-sdk`):** struct `c2s::ItemToCube` | callback `on_item_to_cube` / `on_c2s_item_to_cube` | helper `send_item_to_cube` / `send_c2s_item_to_cube`

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `item_id` | `u32` | `number` |
| `cube_id` | `u32` | `number` |

```json
{"ItemToCube": {"item_id": 0, "cube_id": 0}}
```

### C2S 0x3E: UpdateItemStat

- **Opcode:** `0x3E` (`62`) | **Snake name:** `update_item_stat` | **Status:** `typed` | **Owner:** `direct`
- **TypeScript SDK:** type `C2SUpdateItemStat` | callback `onUpdateItemStat` / `onC2SUpdateItemStat` | helper `sendUpdateItemStat` / `sendC2SUpdateItemStat`
- **Rust SDK (`d2r-mod-sdk`):** struct `c2s::UpdateItemStat` | callback `on_update_item_stat` / `on_c2s_update_item_stat` | helper `send_update_item_stat` / `send_c2s_update_item_stat`

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `item_id` | `u32` | `number` |

```json
{"UpdateItemStat": {"item_id": 0}}
```

### C2S 0x44: AnvilSlot

- **Opcode:** `0x44` (`68`) | **Snake name:** `anvil_slot` | **Status:** `typed` | **Owner:** `direct`
- **TypeScript SDK:** type `C2SAnvilSlot` | callback `onAnvilSlot` / `onC2SAnvilSlot` | helper `sendAnvilSlot` / `sendC2SAnvilSlot`
- **Rust SDK (`d2r-mod-sdk`):** struct `c2s::AnvilSlot` | callback `on_anvil_slot` / `on_c2s_anvil_slot` | helper `send_anvil_slot` / `send_c2s_anvil_slot`
- **Catalogue note:** The client writes `state` 2 or 3 as a u32 (0x0F is its zero high half); the server reads `anvil_id`, `item_id` and the low 16 bits of `state`, not `player_id`.

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `player_id` | `u32` | `number` |
| `anvil_id` | `u32` | `number` |
| `item_id` | `u32` | `number` |
| `state` | `u16` | `number` |
| `zero_0f` | `u16` | `number` |

```json
{"AnvilSlot": {"player_id": 0, "anvil_id": 0, "item_id": 0, "state": 0, "zero_0f": 0}}
```

### C2S 0x4C: Transmogrify

- **Opcode:** `0x4C` (`76`) | **Snake name:** `transmogrify` | **Status:** `typed` | **Owner:** `direct`
- **TypeScript SDK:** type `C2STransmogrify` | callback `onTransmogrify` / `onC2STransmogrify` | helper `sendTransmogrify` / `sendC2STransmogrify`
- **Rust SDK (`d2r-mod-sdk`):** struct `c2s::Transmogrify` | callback `on_transmogrify` / `on_c2s_transmogrify` | helper `send_transmogrify` / `send_c2s_transmogrify`

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `item_id` | `u32` | `number` |

```json
{"Transmogrify": {"item_id": 0}}
```

### C2S 0x50: DropGold

- **Opcode:** `0x50` (`80`) | **Snake name:** `drop_gold` | **Status:** `typed` | **Owner:** `direct`
- **TypeScript SDK:** type `C2SDropGold` | callback `onDropGold` / `onC2SDropGold` | helper `sendDropGold` / `sendC2SDropGold`
- **Rust SDK (`d2r-mod-sdk`):** struct `c2s::DropGold` | callback `on_drop_gold` / `on_c2s_drop_gold` | helper `send_drop_gold` / `send_c2s_drop_gold`

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `unit_id` | `u32` | `number` |
| `gold` | `u32` | `number` |

```json
{"DropGold": {"unit_id": 0, "gold": 0}}
```

### C2S 0x61: DropPickupMercItem

- **Opcode:** `0x61` (`97`) | **Snake name:** `drop_pickup_merc_item` | **Status:** `typed` | **Owner:** `direct`
- **TypeScript SDK:** type `C2SDropPickupMercItem` | callback `onDropPickupMercItem` / `onC2SDropPickupMercItem` | helper `sendDropPickupMercItem` / `sendC2SDropPickupMercItem`
- **Rust SDK (`d2r-mod-sdk`):** struct `c2s::DropPickupMercItem` | callback `on_drop_pickup_merc_item` / `on_c2s_drop_pickup_merc_item` | helper `send_drop_pickup_merc_item` / `send_c2s_drop_pickup_merc_item`

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `body_loc` | `u16` | `number` |

```json
{"DropPickupMercItem": {"body_loc": 0}}
```

### C2S 0x63: ShiftClickToBelt

- **Opcode:** `0x63` (`99`) | **Snake name:** `shift_click_to_belt` | **Status:** `typed` | **Owner:** `direct`
- **TypeScript SDK:** type `C2SShiftClickToBelt` | callback `onShiftClickToBelt` / `onC2SShiftClickToBelt` | helper `sendShiftClickToBelt` / `sendC2SShiftClickToBelt`
- **Rust SDK (`d2r-mod-sdk`):** struct `c2s::ShiftClickToBelt` | callback `on_shift_click_to_belt` / `on_c2s_shift_click_to_belt` | helper `send_shift_click_to_belt` / `send_c2s_shift_click_to_belt`

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `item_id` | `u32` | `number` |

```json
{"ShiftClickToBelt": {"item_id": 0}}
```


## Subsystem: NPC, Vendor and Trade

NPC dialogs, buying/selling, Cain identify, repair, gambling, trade/UI buttons, and mercenary hiring/resurrection.

| Opcode | Packet Name | Status | Owner | Fields | TS Callback | Rust Callback |
| --- | --- | --- | --- | --- | --- | --- |
| [`0x2F`](#c2s-0x2f-npcinit) | `NpcInit` (`npc_init`) | `typed` | `direct` | 2 | `onNpcInit` / `onC2SNpcInit` | `on_npc_init` / `on_c2s_npc_init` |
| [`0x30`](#c2s-0x30-npccancel) | `NpcCancel` (`npc_cancel`) | `typed` | `direct` | 2 | `onNpcCancel` / `onC2SNpcCancel` | `on_npc_cancel` / `on_c2s_npc_cancel` |
| [`0x32`](#c2s-0x32-npcbuy) | `NpcBuy` (`npc_buy`) | `typed` | `direct` | 6 | `onNpcBuy` / `onC2SNpcBuy` | `on_npc_buy` / `on_c2s_npc_buy` |
| [`0x33`](#c2s-0x33-npcsell) | `NpcSell` (`npc_sell`) | `typed` | `direct` | 5 | `onNpcSell` / `onC2SNpcSell` | `on_npc_sell` / `on_c2s_npc_sell` |
| [`0x34`](#c2s-0x34-cainidentify) | `CainIdentify` (`cain_identify`) | `typed` | `direct` | 1 | `onCainIdentify` / `onC2SCainIdentify` | `on_cain_identify` / `on_c2s_cain_identify` |
| [`0x35`](#c2s-0x35-repair) | `Repair` (`repair`) | `typed` | `direct` | 4 | `onRepair` / `onC2SRepair` | `on_repair` / `on_c2s_repair` |
| [`0x36`](#c2s-0x36-hire) | `Hire` (`hire`) | `typed` | `direct` | 2 | `onHire` / `onC2SHire` | `on_hire` / `on_c2s_hire` |
| [`0x37`](#c2s-0x37-gambleidentify) | `GambleIdentify` (`gamble_identify`) | `typed` | `direct` | 1 | `onGambleIdentify` / `onC2SGambleIdentify` | `on_gamble_identify` / `on_c2s_gamble_identify` |
| [`0x38`](#c2s-0x38-npctrade) | `NpcTrade` (`npc_trade`) | `typed` | `direct` | 3 | `onNpcTrade` / `onC2SNpcTrade` | `on_npc_trade` / `on_c2s_npc_trade` |
| [`0x39`](#c2s-0x39-buyhealth) | `BuyHealth` (`buy_health`) | `typed` | `direct` | 1 | `onBuyHealth` / `onC2SBuyHealth` | `on_buy_health` / `on_c2s_buy_health` |
| [`0x46`](#c2s-0x46-mercinteract) | `MercInteract` (`merc_interact`) | `typed` | `direct` | 3 | `onMercInteract` / `onC2SMercInteract` | `on_merc_interact` / `on_c2s_merc_interact` |
| [`0x4D`](#c2s-0x4d-playnpcmessage) | `PlayNpcMessage` (`play_npc_message`) | `typed` | `direct` | 1 | `onPlayNpcMessage` / `onC2SPlayNpcMessage` | `on_play_npc_message` / `on_c2s_play_npc_message` |
| [`0x4F`](#c2s-0x4f-uibutton) | `UiButton` (`ui_button`) | `typed` | `direct` | 3 | `onUiButton` / `onC2SUiButton` | `on_ui_button` / `on_c2s_ui_button` |
| [`0x62`](#c2s-0x62-resurrectmerc) | `ResurrectMerc` (`resurrect_merc`) | `typed` | `direct` | 1 | `onResurrectMerc` / `onC2SResurrectMerc` | `on_resurrect_merc` / `on_c2s_resurrect_merc` |

### C2S 0x2F: NpcInit

- **Opcode:** `0x2F` (`47`) | **Snake name:** `npc_init` | **Status:** `typed` | **Owner:** `direct`
- **TypeScript SDK:** type `C2SNpcInit` | callback `onNpcInit` / `onC2SNpcInit` | helper `sendNpcInit` / `sendC2SNpcInit`
- **Rust SDK (`d2r-mod-sdk`):** struct `c2s::NpcInit` | callback `on_npc_init` / `on_c2s_npc_init` | helper `send_npc_init` / `send_c2s_npc_init`

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `unit_type` | `u32` | `number` |
| `unit_id` | `u32` | `number` |

```json
{"NpcInit": {"unit_type": 0, "unit_id": 0}}
```

### C2S 0x30: NpcCancel

- **Opcode:** `0x30` (`48`) | **Snake name:** `npc_cancel` | **Status:** `typed` | **Owner:** `direct`
- **TypeScript SDK:** type `C2SNpcCancel` | callback `onNpcCancel` / `onC2SNpcCancel` | helper `sendNpcCancel` / `sendC2SNpcCancel`
- **Rust SDK (`d2r-mod-sdk`):** struct `c2s::NpcCancel` | callback `on_npc_cancel` / `on_c2s_npc_cancel` | helper `send_npc_cancel` / `send_c2s_npc_cancel`
- **Catalogue note:** The client writes the unit type (1, monster) at 0x01; the server ignores it and looks up a monster by `unit_id`.

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `unit_type` | `u32` | `number` |
| `unit_id` | `u32` | `number` |

```json
{"NpcCancel": {"unit_type": 0, "unit_id": 0}}
```

### C2S 0x32: NpcBuy

- **Opcode:** `0x32` (`50`) | **Snake name:** `npc_buy` | **Status:** `typed` | **Owner:** `direct`
- **TypeScript SDK:** type `C2SNpcBuy` | callback `onNpcBuy` / `onC2SNpcBuy` | helper `sendNpcBuy` / `sendC2SNpcBuy`
- **Rust SDK (`d2r-mod-sdk`):** struct `c2s::NpcBuy` | callback `on_npc_buy` / `on_c2s_npc_buy` | helper `send_npc_buy` / `send_c2s_npc_buy`

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `npc_id` | `u32` | `number` |
| `item_id` | `u32` | `number` |
| `transaction_type` | `u16` | `number` |
| `item_mode` | `u16` | `number` |
| `multibuy` | `bool` | `boolean` |
| `cost` | `u32` | `number` |

```json
{"NpcBuy": {"npc_id": 0, "item_id": 0, "transaction_type": 0, "item_mode": 0, "multibuy": false, "cost": 0}}
```

### C2S 0x33: NpcSell

- **Opcode:** `0x33` (`51`) | **Snake name:** `npc_sell` | **Status:** `typed` | **Owner:** `direct`
- **TypeScript SDK:** type `C2SNpcSell` | callback `onNpcSell` / `onC2SNpcSell` | helper `sendNpcSell` / `sendC2SNpcSell`
- **Rust SDK (`d2r-mod-sdk`):** struct `c2s::NpcSell` | callback `on_npc_sell` / `on_c2s_npc_sell` | helper `send_npc_sell` / `send_c2s_npc_sell`
- **Catalogue note:** The client writes the item's mode as a u32 at 0x09 (0x0B is its zero high half) and its computed price at 0x0D; the server checks `item_mode` against the item and ignores `cost`.

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `npc_id` | `u32` | `number` |
| `item_id` | `u32` | `number` |
| `item_mode` | `u16` | `number` |
| `zero_0b` | `u16` | `number` |
| `cost` | `u32` | `number` |

```json
{"NpcSell": {"npc_id": 0, "item_id": 0, "item_mode": 0, "zero_0b": 0, "cost": 0}}
```

### C2S 0x34: CainIdentify

- **Opcode:** `0x34` (`52`) | **Snake name:** `cain_identify` | **Status:** `typed` | **Owner:** `direct`
- **TypeScript SDK:** type `C2SCainIdentify` | callback `onCainIdentify` / `onC2SCainIdentify` | helper `sendCainIdentify` / `sendC2SCainIdentify`
- **Rust SDK (`d2r-mod-sdk`):** struct `c2s::CainIdentify` | callback `on_cain_identify` / `on_c2s_cain_identify` | helper `send_cain_identify` / `send_c2s_cain_identify`

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `npc_id` | `u32` | `number` |

```json
{"CainIdentify": {"npc_id": 0}}
```

### C2S 0x35: Repair

- **Opcode:** `0x35` (`53`) | **Snake name:** `repair` | **Status:** `typed` | **Owner:** `direct`
- **TypeScript SDK:** type `C2SRepair` | callback `onRepair` / `onC2SRepair` | helper `sendRepair` / `sendC2SRepair`
- **Rust SDK (`d2r-mod-sdk`):** struct `c2s::Repair` | callback `on_repair` / `on_c2s_repair` | helper `send_repair` / `send_c2s_repair`
- **Catalogue note:** Bit 31 of `repair_flags` repairs everything (the client sends 0x80000000 from the repair-all button); the server only tests the sign. The server never reads 0x09.

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `npc_id` | `u32` | `number` |
| `item_id` | `u32` | `number` |
| `unused_09` | `u32` | `number` |
| `repair_flags` | `u32` | `number` |

```json
{"Repair": {"npc_id": 0, "item_id": 0, "unused_09": 0, "repair_flags": 0}}
```

### C2S 0x36: Hire

- **Opcode:** `0x36` (`54`) | **Snake name:** `hire` | **Status:** `typed` | **Owner:** `direct`
- **TypeScript SDK:** type `C2SHire` | callback `onHire` / `onC2SHire` | helper `sendHire` / `sendC2SHire`
- **Rust SDK (`d2r-mod-sdk`):** struct `c2s::Hire` | callback `on_hire` / `on_c2s_hire` | helper `send_hire` / `send_c2s_hire`
- **Catalogue note:** `hireling_id` is the name id of a `0x4E` hire-list row. The client writes it as a u32 widened from u16; the server reads the u16 at 5.

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `npc_id` | `u32` | `number` |
| `hireling_id` | `u32` | `number` |

```json
{"Hire": {"npc_id": 0, "hireling_id": 0}}
```

### C2S 0x37: GambleIdentify

- **Opcode:** `0x37` (`55`) | **Snake name:** `gamble_identify` | **Status:** `typed` | **Owner:** `direct`
- **TypeScript SDK:** type `C2SGambleIdentify` | callback `onGambleIdentify` / `onC2SGambleIdentify` | helper `sendGambleIdentify` / `sendC2SGambleIdentify`
- **Rust SDK (`d2r-mod-sdk`):** struct `c2s::GambleIdentify` | callback `on_gamble_identify` / `on_c2s_gamble_identify` | helper `send_gamble_identify` / `send_c2s_gamble_identify`

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `item_id` | `u32` | `number` |

```json
{"GambleIdentify": {"item_id": 0}}
```

### C2S 0x38: NpcTrade

- **Opcode:** `0x38` (`56`) | **Snake name:** `npc_trade` | **Status:** `typed` | **Owner:** `direct`
- **TypeScript SDK:** type `C2SNpcTrade` | callback `onNpcTrade` / `onC2SNpcTrade` | helper `sendNpcTrade` / `sendC2SNpcTrade`
- **Rust SDK (`d2r-mod-sdk`):** struct `c2s::NpcTrade` | callback `on_npc_trade` / `on_c2s_npc_trade` | helper `send_npc_trade` / `send_c2s_npc_trade`

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `action` | `u32` | `number` |
| `npc_id` | `u32` | `number` |
| `item_id` | `u32` | `number` |

```json
{"NpcTrade": {"action": 0, "npc_id": 0, "item_id": 0}}
```

### C2S 0x39: BuyHealth

- **Opcode:** `0x39` (`57`) | **Snake name:** `buy_health` | **Status:** `typed` | **Owner:** `direct`
- **TypeScript SDK:** type `C2SBuyHealth` | callback `onBuyHealth` / `onC2SBuyHealth` | helper `sendBuyHealth` / `sendC2SBuyHealth`
- **Rust SDK (`d2r-mod-sdk`):** struct `c2s::BuyHealth` | callback `on_buy_health` / `on_c2s_buy_health` | helper `send_buy_health` / `send_c2s_buy_health`
- **Catalogue note:** In 1.10 it heals for gold from `npc_id` and the server drops the client that sends it; a 1.14d realm game server refuses it and keeps the client. The client never sends it. Do not send it.

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `npc_id` | `u32` | `number` |

```json
{"BuyHealth": {"npc_id": 0}}
```

### C2S 0x46: MercInteract

- **Opcode:** `0x46` (`70`) | **Snake name:** `merc_interact` | **Status:** `typed` | **Owner:** `direct`
- **TypeScript SDK:** type `C2SMercInteract` | callback `onMercInteract` / `onC2SMercInteract` | helper `sendMercInteract` / `sendC2SMercInteract`
- **Rust SDK (`d2r-mod-sdk`):** struct `c2s::MercInteract` | callback `on_merc_interact` / `on_c2s_merc_interact` | helper `send_merc_interact` / `send_c2s_merc_interact`

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `merc_id` | `u32` | `number` |
| `unit_id` | `u32` | `number` |
| `unit_type` | `u32` | `number` |

```json
{"MercInteract": {"merc_id": 0, "unit_id": 0, "unit_type": 0}}
```

### C2S 0x4D: PlayNpcMessage

- **Opcode:** `0x4D` (`77`) | **Snake name:** `play_npc_message` | **Status:** `typed` | **Owner:** `direct`
- **TypeScript SDK:** type `C2SPlayNpcMessage` | callback `onPlayNpcMessage` / `onC2SPlayNpcMessage` | helper `sendPlayNpcMessage` / `sendC2SPlayNpcMessage`
- **Rust SDK (`d2r-mod-sdk`):** struct `c2s::PlayNpcMessage` | callback `on_play_npc_message` / `on_c2s_play_npc_message` | helper `send_play_npc_message` / `send_c2s_play_npc_message`

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `monstats` | `u16` | `number` |

```json
{"PlayNpcMessage": {"monstats": 0}}
```

### C2S 0x4F: UiButton

- **Opcode:** `0x4F` (`79`) | **Snake name:** `ui_button` | **Status:** `typed` | **Owner:** `direct`
- **TypeScript SDK:** type `C2SUiButton` | callback `onUiButton` / `onC2SUiButton` | helper `sendUiButton` / `sendC2SUiButton`
- **Rust SDK (`d2r-mod-sdk`):** struct `c2s::UiButton` | callback `on_ui_button` / `on_c2s_ui_button` | helper `send_ui_button` / `send_c2s_ui_button`
- **Catalogue note:** One 32-bit parameter (the gold of buttons 8, 19 and 20), sent as its high half then its low half, so it is not a little-endian u32. Buttons: 2 cancel, 3 accept a trade request, 4 accept the trade, 7 green check (un-accept), 8 gold in trade, 18 close stash, 19 stash withdraw, 20 stash deposit, 23 close cube, 24 transmute.

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `button` | `u16` | `number` |
| `param_high` | `u16` | `number` |
| `param_low` | `u16` | `number` |

```json
{"UiButton": {"button": 0, "param_high": 0, "param_low": 0}}
```

### C2S 0x62: ResurrectMerc

- **Opcode:** `0x62` (`98`) | **Snake name:** `resurrect_merc` | **Status:** `typed` | **Owner:** `direct`
- **TypeScript SDK:** type `C2SResurrectMerc` | callback `onResurrectMerc` / `onC2SResurrectMerc` | helper `sendResurrectMerc` / `sendC2SResurrectMerc`
- **Rust SDK (`d2r-mod-sdk`):** struct `c2s::ResurrectMerc` | callback `on_resurrect_merc` / `on_c2s_resurrect_merc` | helper `send_resurrect_merc` / `send_c2s_resurrect_merc`

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `npc_id` | `u32` | `number` |

```json
{"ResurrectMerc": {"npc_id": 0}}
```


## Subsystem: Party and Chat

Chat messages, overhead text, character voice phrases, squelch/hostile toggles, and party actions.

| Opcode | Packet Name | Status | Owner | Fields | TS Callback | Rust Callback |
| --- | --- | --- | --- | --- | --- | --- |
| [`0x14`](#c2s-0x14-overheadmessage) | `OverheadMessage` (`overhead_message`) | `typed` | `direct` | 5 | `onOverheadMessage` / `onC2SOverheadMessage` | `on_overhead_message` / `on_c2s_overhead_message` |
| [`0x15`](#c2s-0x15-chat) | `Chat` (`chat`) | `typed` | `direct` | 5 | `onChat` / `onC2SChat` | `on_chat` / `on_c2s_chat` |
| [`0x3F`](#c2s-0x3f-characterphrase) | `CharacterPhrase` (`character_phrase`) | `typed` | `direct` | 1 | `onCharacterPhrase` / `onC2SCharacterPhrase` | `on_character_phrase` / `on_c2s_character_phrase` |
| [`0x5D`](#c2s-0x5d-squelchhostile) | `SquelchHostile` (`squelch_hostile`) | `typed` | `direct` | 3 | `onSquelchHostile` / `onC2SSquelchHostile` | `on_squelch_hostile` / `on_c2s_squelch_hostile` |
| [`0x5E`](#c2s-0x5e-party) | `Party` (`party`) | `typed` | `direct` | 2 | `onParty` / `onC2SParty` | `on_party` / `on_c2s_party` |

### C2S 0x14: OverheadMessage

- **Opcode:** `0x14` (`20`) | **Snake name:** `overhead_message` | **Status:** `typed` | **Owner:** `direct`
- **TypeScript SDK:** type `C2SOverheadMessage` | callback `onOverheadMessage` / `onC2SOverheadMessage` | helper `sendOverheadMessage` / `sendC2SOverheadMessage`
- **Rust SDK (`d2r-mod-sdk`):** struct `c2s::OverheadMessage` | callback `on_overhead_message` / `on_c2s_overhead_message` | helper `send_overhead_message` / `send_c2s_overhead_message`
- **Catalogue note:** Two texts, then a count byte and that many bytes (the sizer).

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `chat_type` | `u8` | `number` |
| `language` | `u8` | `number` |
| `message` | `Vec<u8>` | `number[]` |
| `target` | `Vec<u8>` | `number[]` |
| `extra` | `Vec<u8>` | `number[]` |

```json
{"OverheadMessage": {"chat_type": 0, "language": 0, "message": [], "target": [], "extra": []}}
```

### C2S 0x15: Chat

- **Opcode:** `0x15` (`21`) | **Snake name:** `chat` | **Status:** `typed` | **Owner:** `direct`
- **TypeScript SDK:** type `C2SChat` | callback `onChat` / `onC2SChat` | helper `sendChat` / `sendC2SChat`
- **Rust SDK (`d2r-mod-sdk`):** struct `c2s::Chat` | callback `on_chat` / `on_c2s_chat` | helper `send_chat` / `send_c2s_chat`
- **Catalogue note:** Two texts (message, whisper target), then a count byte and that many bytes (the sizer).

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `chat_type` | `u8` | `number` |
| `language` | `u8` | `number` |
| `message` | `Vec<u8>` | `number[]` |
| `target` | `Vec<u8>` | `number[]` |
| `extra` | `Vec<u8>` | `number[]` |

```json
{"Chat": {"chat_type": 0, "language": 0, "message": [], "target": [], "extra": []}}
```

### C2S 0x3F: CharacterPhrase

- **Opcode:** `0x3F` (`63`) | **Snake name:** `character_phrase` | **Status:** `typed` | **Owner:** `direct`
- **TypeScript SDK:** type `C2SCharacterPhrase` | callback `onCharacterPhrase` / `onC2SCharacterPhrase` | helper `sendCharacterPhrase` / `sendC2SCharacterPhrase`
- **Rust SDK (`d2r-mod-sdk`):** struct `c2s::CharacterPhrase` | callback `on_character_phrase` / `on_c2s_character_phrase` | helper `send_character_phrase` / `send_c2s_character_phrase`

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `sound` | `u16` | `number` |

```json
{"CharacterPhrase": {"sound": 0}}
```

### C2S 0x5D: SquelchHostile

- **Opcode:** `0x5D` (`93`) | **Snake name:** `squelch_hostile` | **Status:** `typed` | **Owner:** `direct`
- **TypeScript SDK:** type `C2SSquelchHostile` | callback `onSquelchHostile` / `onC2SSquelchHostile` | helper `sendSquelchHostile` / `sendC2SSquelchHostile`
- **Rust SDK (`d2r-mod-sdk`):** struct `c2s::SquelchHostile` | callback `on_squelch_hostile` / `on_c2s_squelch_hostile` | helper `send_squelch_hostile` / `send_c2s_squelch_hostile`

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `relation` | `u8` | `number` |
| `toggle` | `u8` | `number` |
| `player_id` | `u32` | `number` |

```json
{"SquelchHostile": {"relation": 0, "toggle": 0, "player_id": 0}}
```

### C2S 0x5E: Party

- **Opcode:** `0x5E` (`94`) | **Snake name:** `party` | **Status:** `typed` | **Owner:** `direct`
- **TypeScript SDK:** type `C2SParty` | callback `onParty` / `onC2SParty` | helper `sendParty` / `sendC2SParty`
- **Rust SDK (`d2r-mod-sdk`):** struct `c2s::Party` | callback `on_party` / `on_c2s_party` | helper `send_party` / `send_c2s_party`

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `action` | `u8` | `number` |
| `player_id` | `u32` | `number` |

```json
{"Party": {"action": 0, "player_id": 0}}
```


## Subsystem: Quests and Waypoints

Quest logs, quest messages, town portal actions, and waypoint travel.

| Opcode | Packet Name | Status | Owner | Fields | TS Callback | Rust Callback |
| --- | --- | --- | --- | --- | --- | --- |
| [`0x31`](#c2s-0x31-questmessage) | `QuestMessage` (`quest_message`) | `typed` | `direct` | 2 | `onQuestMessage` / `onC2SQuestMessage` | `on_quest_message` / `on_c2s_quest_message` |
| [`0x40`](#c2s-0x40-questlog) | `QuestLog` (`quest_log`) | `typed` | `direct` | 0 | `onQuestLog` / `onC2SQuestLog` | `on_quest_log` / `on_c2s_quest_log` |
| [`0x45`](#c2s-0x45-changeportal) | `ChangePortal` (`change_portal`) | `typed` | `direct` | 2 | `onChangePortal` / `onC2SChangePortal` | `on_change_portal` / `on_c2s_change_portal` |
| [`0x49`](#c2s-0x49-waypoint) | `Waypoint` (`waypoint`) | `typed` | `direct` | 2 | `onWaypoint` / `onC2SWaypoint` | `on_waypoint` / `on_c2s_waypoint` |
| [`0x58`](#c2s-0x58-closequest) | `CloseQuest` (`close_quest`) | `typed` | `direct` | 1 | `onCloseQuest` / `onC2SCloseQuest` | `on_close_quest` / `on_c2s_close_quest` |

### C2S 0x31: QuestMessage

- **Opcode:** `0x31` (`49`) | **Snake name:** `quest_message` | **Status:** `typed` | **Owner:** `direct`
- **TypeScript SDK:** type `C2SQuestMessage` | callback `onQuestMessage` / `onC2SQuestMessage` | helper `sendQuestMessage` / `sendC2SQuestMessage`
- **Rust SDK (`d2r-mod-sdk`):** struct `c2s::QuestMessage` | callback `on_quest_message` / `on_c2s_quest_message` | helper `send_quest_message` / `send_c2s_quest_message`
- **Catalogue note:** `message` is a string id from the NPC's `0x27` menu, written as a u32; the server reads the u16 at 5.

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `npc_id` | `u32` | `number` |
| `message` | `u32` | `number` |

```json
{"QuestMessage": {"npc_id": 0, "message": 0}}
```

### C2S 0x40: QuestLog

- **Opcode:** `0x40` (`64`) | **Snake name:** `quest_log` | **Status:** `typed` | **Owner:** `direct`
- **TypeScript SDK:** type `C2SQuestLog` | callback `onQuestLog` / `onC2SQuestLog` | helper `sendQuestLog` / `sendC2SQuestLog`
- **Rust SDK (`d2r-mod-sdk`):** struct `c2s::QuestLog` | callback `on_quest_log` / `on_c2s_quest_log` | helper `send_quest_log` / `send_c2s_quest_log`

*No payload fields (empty packet body).*

```json
{"QuestLog": {}}
```

### C2S 0x45: ChangePortal

- **Opcode:** `0x45` (`69`) | **Snake name:** `change_portal` | **Status:** `typed` | **Owner:** `direct`
- **TypeScript SDK:** type `C2SChangePortal` | callback `onChangePortal` / `onC2SChangePortal` | helper `sendChangePortal` / `sendC2SChangePortal`
- **Rust SDK (`d2r-mod-sdk`):** struct `c2s::ChangePortal` | callback `on_change_portal` / `on_c2s_change_portal` | helper `send_change_portal` / `send_c2s_change_portal`
- **Catalogue note:** In 1.10 it relocates a town portal. Refused: a realm game server ignores it and keeps the client (1.10 dropped it). Do not send it.

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `portal_id` | `u32` | `number` |
| `area` | `u32` | `number` |

```json
{"ChangePortal": {"portal_id": 0, "area": 0}}
```

### C2S 0x49: Waypoint

- **Opcode:** `0x49` (`73`) | **Snake name:** `waypoint` | **Status:** `typed` | **Owner:** `direct`
- **TypeScript SDK:** type `C2SWaypoint` | callback `onWaypoint` / `onC2SWaypoint` | helper `sendWaypoint` / `sendC2SWaypoint`
- **Rust SDK (`d2r-mod-sdk`):** struct `c2s::Waypoint` | callback `on_waypoint` / `on_c2s_waypoint` | helper `send_waypoint` / `send_c2s_waypoint`

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `waypoint_id` | `u32` | `number` |
| `area` | `u32` | `number` |

```json
{"Waypoint": {"waypoint_id": 0, "area": 0}}
```

### C2S 0x58: CloseQuest

- **Opcode:** `0x58` (`88`) | **Snake name:** `close_quest` | **Status:** `typed` | **Owner:** `direct`
- **TypeScript SDK:** type `C2SCloseQuest` | callback `onCloseQuest` / `onC2SCloseQuest` | helper `sendCloseQuest` / `sendC2SCloseQuest`
- **Rust SDK (`d2r-mod-sdk`):** struct `c2s::CloseQuest` | callback `on_close_quest` / `on_c2s_close_quest` | helper `send_close_quest` / `send_c2s_close_quest`

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `quest` | `u16` | `number` |

```json
{"CloseQuest": {"quest": 0}}
```


## Subsystem: D2R 3.4 Native

Session lifecycle, reserved/diagnostic frames, and native D2R 3.4 C2S extensions (0xE8, 0xEA, 0xEC).

| Opcode | Packet Name | Status | Owner | Fields | TS Callback | Rust Callback |
| --- | --- | --- | --- | --- | --- | --- |
| [`0x2E`](#c2s-0x2e-unused2e) | `Unused2e` (`unused_2e`) | `unused` | `direct` | 1 | `onUnused2e` / `onC2SUnused2e` | `on_unused_2e` / `on_c2s_unused_2e` |
| [`0x42`](#c2s-0x42-unused42) | `Unused42` (`unused_42`) | `unused` | `direct` | 0 | `onUnused42` / `onC2SUnused42` | `on_unused_42` / `on_c2s_unused_42` |
| [`0x43`](#c2s-0x43-unused43) | `Unused43` (`unused_43`) | `unused` | `direct` | 0 | `onUnused43` / `onC2SUnused43` | `on_unused_43` / `on_c2s_unused_43` |
| [`0x52`](#c2s-0x52-unused52) | `Unused52` (`unused_52`) | `unused` | `direct` | 1 | `onUnused52` / `onC2SUnused52` | `on_unused_52` / `on_c2s_unused_52` |
| [`0x64`](#c2s-0x64-unknown64) | `Unknown64` (`unknown_64`) | `size0` | `direct` | 1 | `onUnknown64` / `onC2SUnknown64` | `on_unknown_64` / `on_c2s_unknown_64` |
| [`0x65`](#c2s-0x65-unknown65) | `Unknown65` (`unknown_65`) | `size0` | `direct` | 1 | `onUnknown65` / `onC2SUnknown65` | `on_unknown_65` / `on_c2s_unknown_65` |
| [`0x66`](#c2s-0x66-wardenreply) | `WardenReply` (`warden_reply`) | `typed` | `direct` | 1 | `onWardenReply` / `onC2SWardenReply` | `on_warden_reply` / `on_c2s_warden_reply` |
| [`0x67`](#c2s-0x67-newgame) | `NewGame` (`new_game`) | `typed` | `direct` | 11 | `onNewGame` / `onC2SNewGame` | `on_new_game` / `on_c2s_new_game` |
| [`0x68`](#c2s-0x68-joingame) | `JoinGame` (`join_game`) | `typed` | `direct` | 8 | `onJoinGame` / `onC2SJoinGame` | `on_join_game` / `on_c2s_join_game` |
| [`0x69`](#c2s-0x69-endgame) | `EndGame` (`end_game`) | `typed` | `direct` | 0 | `onEndGame` / `onC2SEndGame` | `on_end_game` / `on_c2s_end_game` |
| [`0x6A`](#c2s-0x6a-joinlist) | `JoinList` (`join_list`) | `typed` | `direct` | 0 | `onJoinList` / `onC2SJoinList` | `on_join_list` / `on_c2s_join_list` |
| [`0x6B`](#c2s-0x6b-joinact) | `JoinAct` (`join_act`) | `typed` | `direct` | 0 | `onJoinAct` / `onC2SJoinAct` | `on_join_act` / `on_c2s_join_act` |
| [`0x6C`](#c2s-0x6c-saveupload) | `SaveUpload` (`save_upload`) | `typed` | `direct` | 3 | `onSaveUpload` / `onC2SSaveUpload` | `on_save_upload` / `on_c2s_save_upload` |
| [`0x6D`](#c2s-0x6d-ping) | `Ping` (`ping`) | `typed` | `move` | 2 | `onPing` / `onC2SPing` | `on_ping` / `on_c2s_ping` |
| [`0x6E`](#c2s-0x6e-disconnect) | `Disconnect` (`disconnect`) | `typed` | `direct` | 0 | `onDisconnect` / `onC2SDisconnect` | `on_disconnect` / `on_c2s_disconnect` |
| [`0x6F`](#c2s-0x6f-unused6f) | `Unused6f` (`unused_6f`) | `size0` | `direct` | 0 | `onC2SUnused6f` | `on_c2s_unused_6f` |
| [`0x70`](#c2s-0x70-requestdisconnect) | `RequestDisconnect` (`request_disconnect`) | `typed` | `direct` | 0 | `onRequestDisconnect` / `onC2SRequestDisconnect` | `on_request_disconnect` / `on_c2s_request_disconnect` |
| [`0xFF`](#c2s-0xff-admin) | `Admin` (`admin`) | `typed` | `direct` | 2 | `onAdmin` / `onC2SAdmin` | `on_admin` / `on_c2s_admin` |

### Native D2R 3.4 Extended C2S Frames (`0xE8`, `0xEA`, `0xEC`)

Outside the classic 1.14d catalogue, native D2R sessions (`CAP_MOD_PROTOCOL` / `CAP_DIFFICULTY_SCALING`) also exchange:

| Opcode | Name | Specification |
| --- | --- | --- |
| `0xE8` | `DifficultyScaling` request | `d2-proto/spec/d2gs/d2r_difficulty_scaling.toml` (`CAP_DIFFICULTY_SCALING`) |
| `0xEA` | [`ModHandshake`](api-mod-protocol.md#0xea-modhandshake-c2s) | `d2-proto/spec/d2gs/d2r_mod_handshake.toml` (`CAP_MOD_PROTOCOL`) |
| `0xEC` | [`ModMessage`](api-mod-protocol.md#0xec-modmessage-bidirectional) | `d2-proto/spec/d2gs/d2r_mod_message.toml` (`u16` dynamic channel, up to 16 KiB) |

### C2S 0x2E: Unused2e

- **Opcode:** `0x2E` (`46`) | **Snake name:** `unused_2e` | **Status:** `unused` | **Owner:** `direct`
- **TypeScript SDK:** type `C2SUnused2e` | callback `onUnused2e` / `onC2SUnused2e` | helper `sendUnused2e` / `sendC2SUnused2e`
- **Rust SDK (`d2r-mod-sdk`):** struct `c2s::Unused2e` | callback `on_unused_2e` / `on_c2s_unused_2e` | helper `send_unused_2e` / `send_c2s_unused_2e`
- **Catalogue note:** Ignored by the server (as 0x42, 0x43); the client never sends it.

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `unused` | `Vec<u8>` | `number[]` |

```json
{"Unused2e": {"unused": []}}
```

### C2S 0x42: Unused42

- **Opcode:** `0x42` (`66`) | **Snake name:** `unused_42` | **Status:** `unused` | **Owner:** `direct`
- **TypeScript SDK:** type `C2SUnused42` | callback `onUnused42` / `onC2SUnused42` | helper `sendUnused42` / `sendC2SUnused42`
- **Rust SDK (`d2r-mod-sdk`):** struct `c2s::Unused42` | callback `on_unused_42` / `on_c2s_unused_42` | helper `send_unused_42` / `send_c2s_unused_42`
- **Catalogue note:** Ignored by the server (as 0x2E); the client never sends it.

*No payload fields (empty packet body).*

```json
{"Unused42": {}}
```

### C2S 0x43: Unused43

- **Opcode:** `0x43` (`67`) | **Snake name:** `unused_43` | **Status:** `unused` | **Owner:** `direct`
- **TypeScript SDK:** type `C2SUnused43` | callback `onUnused43` / `onC2SUnused43` | helper `sendUnused43` / `sendC2SUnused43`
- **Rust SDK (`d2r-mod-sdk`):** struct `c2s::Unused43` | callback `on_unused_43` / `on_c2s_unused_43` | helper `send_unused_43` / `send_c2s_unused_43`
- **Catalogue note:** Ignored by the server, as 0x42.

*No payload fields (empty packet body).*

```json
{"Unused43": {}}
```

### C2S 0x52: Unused52

- **Opcode:** `0x52` (`82`) | **Snake name:** `unused_52` | **Status:** `unused` | **Owner:** `direct`
- **TypeScript SDK:** type `C2SUnused52` | callback `onUnused52` / `onC2SUnused52` | helper `sendUnused52` / `sendC2SUnused52`
- **Rust SDK (`d2r-mod-sdk`):** struct `c2s::Unused52` | callback `on_unused_52` / `on_c2s_unused_52` | helper `send_unused_52` / `send_c2s_unused_52`
- **Catalogue note:** Refused: a realm game server ignores it and keeps the client (as 0x2C, 0x2D); the client never sends it.

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `unused` | `Vec<u8>` | `number[]` |

```json
{"Unused52": {"unused": []}}
```

### C2S 0x64: Unknown64

- **Opcode:** `0x64` (`100`) | **Snake name:** `unknown_64` | **Status:** `size0` | **Owner:** `direct`
- **TypeScript SDK:** type `C2SUnknown64` | callback `onUnknown64` / `onC2SUnknown64` | helper `sendUnknown64` / `sendC2SUnknown64`
- **Rust SDK (`d2r-mod-sdk`):** struct `c2s::Unknown64` | callback `on_unknown_64` / `on_c2s_unknown_64` | helper `send_unknown_64` / `send_c2s_unknown_64`
- **Catalogue note:** 9 bytes in older versions; now width 0.

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `unknown` | `Vec<u32>` | `number[]` |

```json
{"Unknown64": {"unknown": []}}
```

### C2S 0x65: Unknown65

- **Opcode:** `0x65` (`101`) | **Snake name:** `unknown_65` | **Status:** `size0` | **Owner:** `direct`
- **TypeScript SDK:** type `C2SUnknown65` | callback `onUnknown65` / `onC2SUnknown65` | helper `sendUnknown65` / `sendC2SUnknown65`
- **Rust SDK (`d2r-mod-sdk`):** struct `c2s::Unknown65` | callback `on_unknown_65` / `on_c2s_unknown_65` | helper `send_unknown_65` / `send_c2s_unknown_65`
- **Catalogue note:** 17 bytes in older versions; now width 0.

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `unknown` | `Vec<u32>` | `number[]` |

```json
{"Unknown65": {"unknown": []}}
```

### C2S 0x66: WardenReply

- **Opcode:** `0x66` (`102`) | **Snake name:** `warden_reply` | **Status:** `typed` | **Owner:** `direct`
- **TypeScript SDK:** type `C2SWardenReply` | callback `onWardenReply` / `onC2SWardenReply` | helper `sendWardenReply` / `sendC2SWardenReply`
- **Rust SDK (`d2r-mod-sdk`):** struct `c2s::WardenReply` | callback `on_warden_reply` / `on_c2s_warden_reply` | helper `send_warden_reply` / `send_c2s_warden_reply`
- **Catalogue note:** A size above 0x1FD counts as no data. The server ignores 0x66.

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `data` | `Vec<u8>` | `number[]` |

```json
{"WardenReply": {"data": []}}
```

### C2S 0x67: NewGame

- **Opcode:** `0x67` (`103`) | **Snake name:** `new_game` | **Status:** `typed` | **Owner:** `direct`
- **TypeScript SDK:** type `C2SNewGame` | callback `onNewGame` / `onC2SNewGame` | helper `sendNewGame` / `sendC2SNewGame`
- **Rust SDK (`d2r-mod-sdk`):** struct `c2s::NewGame` | callback `on_new_game` / `on_c2s_new_game` | helper `send_new_game` / `send_c2s_new_game`
- **Catalogue note:** Classic ignores the game-create bytes at 0x2B and 0x2C. After native D2RX layout 2 negotiation, 0x2B requests Terror Zones (0 off, 1 on subject to eligibility). Other native values are invalid. 0x2C remains unused.

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `game_name` | `Vec<u8>` | `number[]` |
| `game_type` | `u8` | `number` |
| `class_id` | `u8` | `number` |
| `template` | `i8` | `number` |
| `difficulty` | `i8` | `number` |
| `client_name` | `Vec<u8>` | `number[]` |
| `arena` | `i16` | `number` |
| `game_flags` | `u32` | `number` |
| `unused_2b` | `i8` | `number` |
| `unused_2c` | `i8` | `number` |
| `locale` | `i8` | `number` |

```json
{"NewGame": {"game_name": [], "game_type": 0, "class_id": 0, "template": 0, "difficulty": 0, "client_name": [], "arena": 0, "game_flags": 0, "unused_2b": 0, "unused_2c": 0, "locale": 0}}
```

### C2S 0x68: JoinGame

- **Opcode:** `0x68` (`104`) | **Snake name:** `join_game` | **Status:** `typed` | **Owner:** `direct`
- **TypeScript SDK:** type `C2SJoinGame` | callback `onJoinGame` / `onC2SJoinGame` | helper `sendJoinGame` / `sendC2SJoinGame`
- **Rust SDK (`d2r-mod-sdk`):** struct `c2s::JoinGame` | callback `on_join_game` / `on_c2s_join_game` | helper `send_join_game` / `send_c2s_join_game`
- **Catalogue note:** `join_constant` is always 0x91A519B6; `product_constant` is 0xED5FCC50 (expansion) or 0x2185EDD6 (classic), not checked by the server; `version` 0x0E. An open (TCP/IP) game has `game_id` 1 and is followed at once by the 0x6C save parts (`d2_gs::open_game::join_request`).

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `token` | `u32` | `number` |
| `game_id` | `u16` | `number` |
| `class_id` | `u8` | `number` |
| `version` | `u32` | `number` |
| `product_constant` | `u32` | `number` |
| `join_constant` | `u32` | `number` |
| `locale` | `u8` | `number` |
| `client_name` | `Vec<u8>` | `number[]` |

```json
{"JoinGame": {"token": 0, "game_id": 0, "class_id": 0, "version": 0, "product_constant": 0, "join_constant": 0, "locale": 0, "client_name": []}}
```

### C2S 0x69: EndGame

- **Opcode:** `0x69` (`105`) | **Snake name:** `end_game` | **Status:** `typed` | **Owner:** `direct`
- **TypeScript SDK:** type `C2SEndGame` | callback `onEndGame` / `onC2SEndGame` | helper `sendEndGame` / `sendC2SEndGame`
- **Rust SDK (`d2r-mod-sdk`):** struct `c2s::EndGame` | callback `on_end_game` / `on_c2s_end_game` | helper `send_end_game` / `send_c2s_end_game`

*No payload fields (empty packet body).*

```json
{"EndGame": {}}
```

### C2S 0x6A: JoinList

- **Opcode:** `0x6A` (`106`) | **Snake name:** `join_list` | **Status:** `typed` | **Owner:** `direct`
- **TypeScript SDK:** type `C2SJoinList` | callback `onJoinList` / `onC2SJoinList` | helper `sendJoinList` / `sendC2SJoinList`
- **Rust SDK (`d2r-mod-sdk`):** struct `c2s::JoinList` | callback `on_join_list` / `on_c2s_join_list` | helper `send_join_list` / `send_c2s_join_list`
- **Catalogue note:** Answered with S2C 0xB2 game list entries, also during a game. The TCP/IP join of the game client does not send it.

*No payload fields (empty packet body).*

```json
{"JoinList": {}}
```

### C2S 0x6B: JoinAct

- **Opcode:** `0x6B` (`107`) | **Snake name:** `join_act` | **Status:** `typed` | **Owner:** `direct`
- **TypeScript SDK:** type `C2SJoinAct` | callback `onJoinAct` / `onC2SJoinAct` | helper `sendJoinAct` / `sendC2SJoinAct`
- **Rust SDK (`d2r-mod-sdk`):** struct `c2s::JoinAct` | callback `on_join_act` / `on_c2s_join_act` | helper `send_join_act` / `send_c2s_join_act`
- **Catalogue note:** Enter the game environment (MephisTools ENTERGAMEENVIRONMENT).

*No payload fields (empty packet body).*

```json
{"JoinAct": {}}
```

### C2S 0x6C: SaveUpload

- **Opcode:** `0x6C` (`108`) | **Snake name:** `save_upload` | **Status:** `typed` | **Owner:** `direct`
- **TypeScript SDK:** type `C2SSaveUpload` | callback `onSaveUpload` / `onC2SSaveUpload` | helper `sendSaveUpload` / `sendC2SSaveUpload`
- **Rust SDK (`d2r-mod-sdk`):** struct `c2s::SaveUpload` | callback `on_save_upload` / `on_c2s_save_upload` | helper `send_save_upload` / `send_c2s_save_upload`
- **Catalogue note:** The frame is `part_size` + 7 bytes: `part_size` bytes of data from 0x06, then one trailing byte. The client sends 255-byte parts and leaves the trailer unset (any value); the server ignores it. An open-game client sends its save right after 0x68: full parts, then always a last part of `save_size` mod 255 bytes (possibly empty); the server refuses a save of 0x2000 bytes or more (`d2_gs::open_game`).

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `save_size` | `u32` | `number` |
| `data` | `Vec<u8>` | `number[]` |
| `pad_trailer` | `u8` | `number` |

```json
{"SaveUpload": {"save_size": 0, "data": [], "pad_trailer": 0}}
```

### C2S 0x6D: Ping

- **Opcode:** `0x6D` (`109`) | **Snake name:** `ping` | **Status:** `typed` | **Owner:** `move`
- **TypeScript SDK:** type `C2SPing` | callback `onPing` / `onC2SPing` | helper `sendPing` / `sendC2SPing`
- **Rust SDK (`d2r-mod-sdk`):** struct `c2s::Ping` | callback `on_ping` / `on_c2s_ping` | helper `send_ping` / `send_c2s_ping`
- **Catalogue note:** The movement owner writes 0 as the Warden u32.

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `tick` | `u32` | `number` |
| `delay` | `u32` | `number` |

```json
{"Move": {"Ping": {"tick": 0, "delay": 0}}}
```

### C2S 0x6E: Disconnect

- **Opcode:** `0x6E` (`110`) | **Snake name:** `disconnect` | **Status:** `typed` | **Owner:** `direct`
- **TypeScript SDK:** type `C2SDisconnect` | callback `onDisconnect` / `onC2SDisconnect` | helper `sendDisconnect` / `sendC2SDisconnect`
- **Rust SDK (`d2r-mod-sdk`):** struct `c2s::Disconnect` | callback `on_disconnect` / `on_c2s_disconnect` | helper `send_disconnect` / `send_c2s_disconnect`
- **Catalogue note:** The server accepts it without effect for every client id: it neither disconnects anyone nor drops the sender.

*No payload fields (empty packet body).*

```json
{"Disconnect": {}}
```

### C2S 0x6F: Unused6f

- **Opcode:** `0x6F` (`111`) | **Snake name:** `unused_6f` | **Status:** `size0` | **Owner:** `direct`
- **TypeScript SDK:** type `C2SUnused6f` | callback `onC2SUnused6f` | helper `sendC2SUnused6f`
- **Rust SDK (`d2r-mod-sdk`):** struct `c2s::Unused6f` | callback `on_c2s_unused_6f` | helper `send_c2s_unused_6f`
- **Catalogue note:** Width 0 in the client size table; the system switch sends it to its default case.

*No payload fields (empty packet body).*

```json
{"Unused6f": {}}
```

### C2S 0x70: RequestDisconnect

- **Opcode:** `0x70` (`112`) | **Snake name:** `request_disconnect` | **Status:** `typed` | **Owner:** `direct`
- **TypeScript SDK:** type `C2SRequestDisconnect` | callback `onRequestDisconnect` / `onC2SRequestDisconnect` | helper `sendRequestDisconnect` / `sendC2SRequestDisconnect`
- **Rust SDK (`d2r-mod-sdk`):** struct `c2s::RequestDisconnect` | callback `on_request_disconnect` / `on_c2s_request_disconnect` | helper `send_request_disconnect` / `send_c2s_request_disconnect`
- **Catalogue note:** Requests a disconnect: a server attached to a realm then saves and disconnects the client; a server without a realm ignores it.

*No payload fields (empty packet body).*

```json
{"RequestDisconnect": {}}
```

### C2S 0xFF: Admin

- **Opcode:** `0xFF` (`255`) | **Snake name:** `admin` | **Status:** `typed` | **Owner:** `direct`
- **TypeScript SDK:** type `C2SAdmin` | callback `onAdmin` / `onC2SAdmin` | helper `sendAdmin` / `sendC2SAdmin`
- **Rust SDK (`d2r-mod-sdk`):** struct `c2s::Admin` | callback `on_admin` / `on_c2s_admin` | helper `send_admin` / `send_c2s_admin`
- **Catalogue note:** 16 bytes on the admin queue, accepted only from an address the server's admin address check allows. `subcommand`: 0x01 server info, 0xFA connect, 0xFB disconnect, 0xFC client IP, 0xFD game info; the server reads no other byte.

| Field | Rust Type | TypeScript Type |
| --- | --- | --- |
| `subcommand` | `u8` | `number` |
| `unused` | `Vec<u8>` | `number[]` |

```json
{"Admin": {"subcommand": 0, "unused": []}}
```
