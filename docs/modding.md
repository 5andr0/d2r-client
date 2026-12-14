# Mod System Architecture & Developer Guide

The mod system (`d2r-mod` in `d2r-engine`, wired into `d2r-assets` and `d2r-client`) provides three
composable tiers that share a single deterministic callback registry (`HookRegistry`):

1. **Data-Driven Patches (`mod.toml`)** — declarative keyed patches for Excel `.txt` tables, JSON
   config/string files, raw asset overrides, and custom WGSL shader slots.
2. **WebAssembly Plugins (`wasmi`)** — sandboxed Core Wasm modules for arbitrary code logic (such
   as programmatic item-table transforms, custom loot rules, and dynamic hook registration) with
   fuel metering and memory bounds.
3. **Native Rust `ModPlugin` Crates** — compiled-in toggleable plugins or workspace crates with
   zero-serialization hook dispatch and full engine/rendering access.

All three tiers register onto the **exact same hooks** and run in deterministic order so multiple
mods compose cleanly instead of clobbering one another.

---

## Installing & Loading Mods

By default, `d2r-client` looks for `<mod-dir>/mod.toml` packages under:

- CLI flag: `--mods-dir <PATH>` (or `--mods-dir=<PATH>`)
- Environment override: `D2R_MODS_DIR=<PATH>`
- Default user directory: `<config_root>/mods` (e.g. `%LOCALAPPDATA%\D2RES\mods` on Windows)

Pass `--no-mods` (or set `D2R_NO_MODS=1`) to disable mod loading completely. When no mods are
installed or enabled, `d2r_mod::has_global_hooks()` short-circuits via a single relaxed atomic load
so unmodded runs pay zero serialization and zero allocation overhead.

---

## Tier 1: Data-Driven Patches (`mod.toml`)

Whole-file replacements break mod compatibility whenever two mods edit different rows or columns of
`weapons.txt` or `item-names.json`. Instead, `mod.toml` patches target individual keys:

```toml
id = "better-axes"
name = "Better Axes"
version = "0.1.0"
description = "Buffs Hand Axe damage and renames it"
load_order = 100
enabled = true
dependencies = []
conflicts = []

# Keyed TSV Excel table patch: merges cleanly with other mods editing different columns or rows
[[data_patches.tables]]
table = "weapons"
key_column = "code"
row_key = "hax"
column = "maxdam"
op = "mul"         # set | add | mul | append | remove_row | insert_row
number = 1.5

# Insert a brand-new row without touching existing rows
[[data_patches.tables]]
table = "weapons"
op = "insert_row"
[data_patches.tables.cells]
name = "Runic Hatchet"
code = "rhx"
mindam = "12"
maxdam = "24"

# Keyed JSON patch for D2R string arrays (matches by Key field, resilient to index shifts)
[[data_patches.json]]
path = "data/local/lng/strings/item-names.json"
match_key = "hax"
field = "enUS"
op = "append"      # set | merge | remove | append
value = " (Modded)"

# RFC 6901 JSON Pointer patch for layout/config JSON files
[[data_patches.json]]
path = "data/global/ui/layouts/hud.json"
pointer = "/scale"
op = "set"
value = 1.1

# Optional custom WGSL shader slot override
[[shader_overrides]]
slot = "world/terrain"
wgsl_path = "shaders/terrain.wgsl"
```

### Merge Semantics & Conflict Logging

- **Different rows or different columns** of the same `.txt` table (or different JSON pointers/keys)
  merge automatically without conflicts.
- **Same-cell edits** execute in resolved topological + `(load_order, id)` order:
  - `add`, `mul`, and `append` compose on top of prior mods' values (logged as `Composed`).
  - `set` replaces prior mods' values deterministically by load order (logged as `Override`).
- `ModManager::patch_log()` records every cross-mod cell interaction for diagnostics.
- Dependencies, conflicts, and dependency cycles are validated before any mod is enabled.

---

## Tier 2: WebAssembly Plugins (`wasmi`)

Attach a compiled Core Wasm module in `mod.toml`:

```toml
id = "dynamic-loot-rebalance"
name = "Dynamic Loot Rebalance"
version = "0.1.0"
wasm_module = "mod.wasm"
```

A single `mod.toml` may combine `data_patches`, `wasm_module`, and `builtin_plugin`.

### Core Wasm ABI

Guest modules compile to standard `wasm32-unknown-unknown` (Rust, C, Zig, AssemblyScript, etc.)
with no WASI or JIT assumptions.

#### Host Imports (module `"d2r_host"`)

| Import | Signature | Behavior |
| --- | --- | --- |
| `register_hook` | `(name_ptr: i32, name_len: i32, phase: i32, priority: i32, callback_id: u32) -> i64` | Registers `callback_id` on any hook by string ID (`phase`: `0=Before, 1=Replace, 2=After`). Returns positive handle ID or negative error. |
| `deregister_hook` | `(handle_id: i64) -> i32` | Removes a handle owned by this mod (`1` removed, `0` not found/not owned). |
| `log` | `(level: i32, ptr: i32, len: i32)` | Emits a log line (`0=Error, 1=Warn, 2=Info, 3=Debug`). |
| `read_asset` | `(path_ptr: i32, path_len: i32, out_ptr: i32, out_cap: i32) -> i32` | Reads base unhooked game asset bytes. Pass `out_cap = 0` to query required byte length. |

#### Guest Exports

| Export | Signature | Requirement |
| --- | --- | --- |
| `memory` | Linear memory | Required |
| `d2r_mod_alloc` | `(len: i32) -> i32` | Required; allocates `len` bytes for host-written payloads |
| `d2r_mod_dealloc` | `(ptr: i32, len: i32)` | Optional; releases input/output buffers after invocation |
| `d2r_mod_init` | `()` | Required; called on enable (register hooks here) |
| `d2r_mod_shutdown` | `()` | Optional; called before disabling/deregistering hooks |
| `d2r_mod_invoke` | `(callback_id: u32, ptr: i32, len: i32) -> i64` | Required when registering hooks; receives UTF-8 JSON payload |

#### `d2r_mod_invoke` Return Value Encoding (`i64`)

- `0`: Payload unchanged, `HookFlow::Continue`.
- `-1`: Payload unchanged, `HookFlow::Cancel` (short-circuits remaining hooks).
- `< -1`: Guest error code (isolated to this mod; downstream mods still run).
- `> 0`: Mutated JSON buffer in guest memory:
  - Upper 32 bits: `out_ptr` (`u32`)
  - Lower 32 bits: `(cancel_bit << 31) | (out_len & 0x7FFF_FFFF)`

### Why `wasmi` & Its Capabilities / Limits

`wasmi` is a pure-Rust, MIT/Apache-2.0 WebAssembly interpreter (no LLVM, no JIT W^X memory pages,
tiny binary footprint, deterministic cross-platform execution on Windows, Linux, and macOS).
We enable `portable-dispatch` (flat loop dispatch) so guest loops execute in O(1) native stack
space on `x86_64-pc-windows-msvc` without depending on LLVM sibling tail-call elimination.

What works cleanly with `wasmi`:
- Full Core WebAssembly 1.0 + standard proposals (mutable globals, sign-ext, bulk memory,
  multi-value, saturating float-to-int, tail calls, reference types).
- Dynamic hook registration/deregistration on every engine/client hook, including reading and
  mutating parsed Excel `.txt` tables (`table.parse_tsv`), JSON configs (`asset.parse_json`),
  tooltips (`item.tooltip_build`), loot filters (`loot.evaluate`), and custom shaders
  (`shader.resolve_wgsl`).
- Built-in **fuel metering** (`WasmLimits::fuel_per_call`, default 5M fuel) and **linear memory
  caps** (`WasmLimits::max_memory_bytes`, default 16 MiB): an infinite loop traps cleanly with
  `OutOfFuel` instead of freezing the game, and failure is isolated per plugin.

Practical limits of `wasmi` (interpreter vs JIT):
- **CPU throughput:** Interpreted Wasm is ~10–30x slower than native Rust/JIT. It is ideal for
  load-time table/JSON transforms, item tooltips, loot evaluation, UI events, and occasional game
  events, but **avoid heavy per-frame inner loops** on `lifecycle.frame_tick` or per-vertex
  rendering work (use Tier 3 native Rust `ModPlugin` or WGSL shaders for hot paths).
- **Sandboxing:** Guests have no direct filesystem, socket, OS thread, or GPU handles; all host
  interaction goes through explicit hostcalls (`d2r_host`).
- **Component Model / WASI:** Not enabled; the compact Core Wasm ABI above keeps the runtime lean
  and remains forward-compatible if an optional JIT backend is ever added behind the same ABI.

---

## Tier 3: Native Rust `ModPlugin` Crates

Implement `d2r_mod::ModPlugin` for zero-serialization hooks, hot-path gameplay/rendering code, or
bundled toggleable plugins:

```rust
use d2r_mod::{HookFlow, ModContext, ModPlugin, ModResult, Phase, PluginMetadata, TableParseTsv};

pub struct CustomBalancePlugin;

impl ModPlugin for CustomBalancePlugin {
    fn metadata(&self) -> PluginMetadata {
        PluginMetadata::new("custom-balance", "Custom Balance", "0.1.0")
    }

    fn on_enable(&mut self, ctx: &mut ModContext) -> ModResult<()> {
        ctx.register_hook::<TableParseTsv, _>(Phase::After, 0, |payload| {
            if payload.table_name == "weapons" {
                if let Some(row) = payload.table.find_row_index("code", "hax") {
                    payload.table.set_cell(row, "maxdam", "12");
                }
            }
            HookFlow::Continue
        });
        Ok(())
    }
}
```

Compiled-in plugins can register factories in `BuiltinPluginRegistry` so users toggle them on/off
by `builtin_plugin = "<name>"` in `mod.toml` with zero runtime overhead when disabled.

---

## Adding New Hooks in 1 Line (`define_hooks!`)

Use `d2r_mod::define_hooks!` in any engine or client crate to add new hookable points without
writing per-function callback registries:

```rust
use d2r_mod::define_hooks;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SkillCastPayload {
    pub skill_id: u16,
    pub mana_cost: i32,
}

define_hooks! {
    pub struct SkillCast => "skill.cast" : SkillCastPayload;
}
```

Then dispatch in one line at the call site:

```rust
d2r_mod::global_hooks().dispatch::<SkillCast>(&mut payload);
```

Both native Rust plugins (`ctx.register_hook::<SkillCast, _>(...)`) and `wasmi` guests
(`register_hook("skill.cast", ...)`) work automatically on the new hook.

### Built-In Hook Catalog

| Hook ID | Rust Marker | Purpose |
| --- | --- | --- |
| `asset.read_raw` | `AssetReadRaw` | Inspect or replace raw bytes of any loaded `data/...` file |
| `asset.parse_json` | `AssetParseJson` | Mutate parsed JSON configs, layouts, entities, and strings |
| `table.parse_tsv` | `TableParseTsv` | Mutate parsed D2 Excel `.txt` tables (`weapons.txt`, `armor.txt`, `misc.txt`, `skills.txt`, etc.) |
| `localization.resolve` | `LocalizationResolve` | Intercept or override resolved localization strings |
| `lifecycle.startup` | `LifecycleStartup` | Fired after mod initialization at startup |
| `lifecycle.shutdown` | `LifecycleShutdown` | Fired before active mods are disabled at exit |
| `lifecycle.world_enter` | `LifecycleWorldEnter` | Fired when entering a game world / area |
| `lifecycle.world_leave` | `LifecycleWorldLeave` | Fired when leaving a game world / area |
| `lifecycle.frame_tick` | `LifecycleFrameTick` | Per-frame tick hook (prefer native Rust for heavy work) |
| `item.tooltip_build` | `ItemTooltipBuild` | Inspect, append, or modify item tooltip lines |
| `loot.evaluate` | `LootEvaluate` | Override loot visibility, highlight color, and drop sound cue |
| `shader.resolve_wgsl` | `ShaderResolveWgsl` | Supply or override WGSL source for named shader slots |

---

## Client vs. Server Scope (`d2-server` Parity Note)

The game server (`d2-server`, legacy 1.14d rules) owns authoritative combat, resource balances,
drops, and hit outcomes. Client-side table hooks (`table.parse_tsv`, `asset.parse_json`,
`item.tooltip_build`, `loot.evaluate`, `shader.resolve_wgsl`) control client presentation,
tooltips, audio/visual overrides, and offline/presentation tables. Because `d2r-mod` has zero
graphics or client dependencies, `d2-server` can adopt the exact same `d2r-mod` crate and
`table.parse_tsv` / gameplay hooks in its own repository to keep server and client mods in lockstep.
