# Showcase Mods & SDK Examples

The repository ships bundled showcase mods and copy-pasteable SDK examples demonstrating all
three tiers of the modding system.

## `ragdoll-physics`

> **Credits & Original Inspiration:** Full credit goes to **4Spartah**, creator of the original
> [D2R Ragdoll Physics Mod](https://www.nexusmods.com/diablo2resurrected/mods/1402) on Nexus Mods.
> Our bundled `ragdoll-physics` showcase is an independent, clean-room implementation inspired by
> 4Spartah's original plugin.

Bundled Tier 3 client presentation showcase (`mods/ragdoll-physics/`, implementation in `src/mods/ragdoll_physics.rs`):

- **Original Mod Credit:** **4Spartah** — [D2R Ragdoll Physics Mod (Nexus Mods #1402)](https://www.nexusmods.com/diablo2resurrected/mods/1402)
- **Author:** `Idea by 4Spartah`

- **Manifest ID:** `ragdoll-physics` (`version = "0.1.0"`, `target = "client"`, `enabled = false`)
- **Environment override:** `D2R_RAGDOLL_PHYSICS` (`1`/`true`/`yes`, `0`/`false`/`no`, or float scale `0.1..=3.0`)
- **Realm & 1.14d safety:** 100% client-side visual presentation on classic realms; optionally
  upgrades to authoritative corpse transport over dynamic `0xEC` sub-opcodes (`0x01`/`0x02`/`0x03`)
  when connected to a modded D2R server (see [Corpse Transport Walkthrough](api-mod-protocol.md#corpse-transport-walkthrough)).

### Reusable Inter-Mod Physics Hooks

When `ragdoll-physics` is enabled, any Rust or Wasm mod can emit impulses, vortices, or live
config overrides through `d2r_host.dispatch_hook`:

| Constant | Custom Hook ID | Payload Summary |
| --- | --- | --- |
| `HOOK_IMPULSE` | `mod:physics.impulse` | `origin: [x,y,z]`, `direction?`, `radius`, `strength`, `upward_lift?`, `torque?`, `ttl_s?` |
| `HOOK_VORTEX` | `mod:physics.vortex` | `id?`, `origin: [x,y,z]`, `velocity?`, `radius`, `swirl_strength`, `inward_pull?`, `upward_lift?`, `remaining_s`, `owner_unit?` |
| `HOOK_CONFIG` | `mod:physics.config` | Live-patch `gravity`, `impulse_scale`, `air_damping`, `ground_restitution`, `ground_friction`, `wall_restitution`, `max_corpse_drift_hd`, `hit_recoil_scale`, `prop_reaction_scale`, `wind_strength` |
| `HOOK_CORPSE_LANDING` | `mod:physics.corpse_landing` | `unit_id: u64`, `world_x: f32`, `world_y: f32` (converge airborne corpse onto server landing tile) |

## `maphack`

Bundled Tier 2 WebAssembly automap showcase (`mods/maphack/mod.toml`, `mods/maphack/src/lib.rs`, `mods/maphack/client.wasm`):

- **Manifest ID:** `maphack` (`version = "0.1.0"`, `side = "client"`, `client_only = true`, `enabled = false`)
- **Author:** `Dr0`
- **Wasm binary:** `client.wasm` (zero external crate dependencies)

### Features Implemented Inside WebAssembly

1. Full automap reveal (`reveal_map = true`) while enabled; cleanly clears when disabled.
2. 6-tier color-coded monster rarity crosses plus labeled Boss (`star`) and SuperUnique (`diamond`) markers.
3. Synchronous A* collision-grid pathing via `dispatch_hook("mod:automap.find_path", ...)` with
   directional arrows, destination markers, and polylines toward quest goals, level exits, and waypoints.

### Rebuilding `mods/maphack/client.wasm`

```bash
rustc --edition 2024 --target wasm32-unknown-unknown --crate-type cdylib \
    -C opt-level=s -C panic=abort mods/maphack/src/lib.rs -o mods/maphack/client.wasm
```

See [Automap & World API](api-automap-and-world.md) for full payload schemas and color tables.

## TypeScript and AssemblyScript Example

Lives under `mods/sdk/examples/ts-combat-toolkit/` (`mod.ts`, `assemblyscript_mod.ts`, `mod.toml`):

- **Manifest ID:** `combat-toolkit-ts` (`version = "0.1.0"`, `wasm_module = "mod.wasm"`, `required = false`)
- **Demonstrates:**
  - `mod.onWalk` (`C2S 0x01`) with `PacketVerdict.modify(...)` snapping coordinates to even subtiles
  - `mod.onUnitHit` (`S2C 0x0C`) querying `queryMonstersAndCorpses()` and broadcasting on `0xEC`
  - `mod.onChat` (`C2S 0x15`) intercepting `/corpses`, `/toss`, `/hello` with `PacketVerdict.block()`
  - `setCorpseAirborne` + `landCorpse` + custom `0xEC` sub-opcodes (`0x01`, `0x02`)

```bash
asc mods/sdk/examples/ts-combat-toolkit/assemblyscript_mod.ts \
    -o mods/sdk/examples/ts-combat-toolkit/mod.wasm \
    --optimize --runtime minimal --exportRuntime
```

## Rust `wasm32` Example

Lives under `mods/sdk/examples/rust-combat-toolkit/` (`Cargo.toml`, `mod.toml`, `src/lib.rs`):

- **Manifest ID:** `combat-toolkit-rust` (`version = "0.1.0"`, `wasm_module = "mod.wasm"`, `required = false`)
- **Demonstrates:** Zero-dependency `d2r-mod-sdk` + `export_wasm_mod!(init)` with typed `on_walk`,
  `on_unit_hit`, `on_chat`, `send_server_chat_text`, `query_monsters_and_corpses`,
  `set_corpse_airborne`, `land_corpse`, and `send_mod_message`.

```bash
cargo build --manifest-path mods/sdk/examples/rust-combat-toolkit/Cargo.toml \
    --target wasm32-unknown-unknown --release
```
