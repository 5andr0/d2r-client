# Typed Wasm Mod SDK & Developer Guide

This guide covers the **Auto-Generated Typed Wasm Mod SDK** for building gameplay, networking, and
world-interaction mods in **TypeScript / AssemblyScript**, **Rust**, **C / C++**, **Go (TinyGo)**,
**C# (Wasm)**, or any other language that compiles to Core WebAssembly (`wasm32`).

For Tier 1 data patches (`mod.toml` TSV/JSON/shader overrides) and Tier 3 native Rust plugins, see
[`docs/modding.md`](modding.md).

---

## Architecture: The 2-Layer Wasm Mod Model

The modding runtime in `d2-proto` (`d2-mod` + `d2-gs`) uses a clean two-layer design so that:

- **Unmodded gameplay and unsubscribed packets pay ~1 ns** (a single relaxed atomic bit test on a
  256-bit opcode mask — zero allocations, zero JSON serialization, zero Wasm calls).
- **Mod authors never fight raw bit-aligned D2GS wire bytes** — every decoded packet crosses the
  Wasm boundary as structured JSON encoded/decoded through `d2-gs`'s official codec.
- **No WASI or JIT is required** — every mod is a portable Core `wasm32` module executed inside
  `wasmi` with strict per-call fuel budgets and memory limits.

```text
┌──────────────────────────────────────────────────────────────────────────┐
│ Layer 2: Auto-Generated Typed SDKs (`tools/gen_mod_sdk.py`)              │
│   • TypeScript / AssemblyScript: `mods/sdk/ts/`                          │
│   • Zero-dependency Rust wasm32: `mods/sdk/rust/` (`d2r-mod-sdk`)        │
│   • Typed `onWalk` / `onUnitHit` / `onChat` / `send*` / `PacketVerdict`  │
│   • Auto-subscribes opcodes + unwraps/rewraps `d2-gs` serde envelopes    │
├──────────────────────────────────────────────────────────────────────────┤
│ Layer 1: Portable Core Wasm ABI (`d2-mod::wasm_host`)                    │
│   • 13 Host imports in module `"d2r_host"`                               │
│   • 8 Guest exports (`memory`, `d2r_mod_alloc`, `d2r_mod_init`,          │
│     `d2r_mod_on_packet`, `d2r_mod_on_net_message`, `d2r_mod_invoke`, …)  │
│   • Callable directly from C, C++, TinyGo, Zig, C# Wasm, AssemblyScript  │
└──────────────────────────────────────────────────────────────────────────┘
```

All generated SDK files under [`mods/sdk/`](../mods/sdk/) are produced deterministically from
`d2-proto` (`spec/d2gs/catalogue.toml`, `d2r_mod_*.toml`, `d2gs_messages.rs`, `movement.rs`,
`skill_casts.rs`, `wasm_host.rs`, and `net.rs`), covering all **96 typed (103 total) C2S** and
**130 typed (146 total) S2C** D2GS packets.

---

## Quickstart & Mod Package Layout

Every Wasm mod lives in its own folder under your mods directory (`mods/<mod-id>/`):

```text
mods/combat-toolkit/
├── mod.toml       # Manifest (id, version, wasm_module, optional [hooks])
└── mod.wasm       # Compiled Core wasm32 module
```

Minimal `mod.toml`:

```toml
id = "combat-toolkit"
name = "Combat Toolkit"
version = "0.1.0"
min_version = "0.1.0"    # Minimum peer version checked during 0xE9/0xEA/0xEB handshake
required = false         # Set true if clients must have this mod to join the server
wasm_module = "mod.wasm"

# Optional declarative opcode subscriptions (also merged with dynamic subscribe_packet calls)
[hooks]
c2s_opcodes = [0x01, 0x15]   # C2S Walk, C2S Chat
s2c_opcodes = [0x0C]         # S2C UnitHit
```

Complete working examples live under:

- **TypeScript / AssemblyScript**: [`mods/sdk/examples/ts-combat-toolkit/`](../mods/sdk/examples/ts-combat-toolkit/)
- **Rust (`wasm32`)**: [`mods/sdk/examples/rust-combat-toolkit/`](../mods/sdk/examples/rust-combat-toolkit/)

---

## 1. On-Demand 256-Bit Opcode Subscription (`Allow` / `Block` / `Modify`)

The host maintains two lock-free 256-bit masks (`AtomicOpcodeMask`, one for C2S and one for S2C).
When a packet arrives on the wire, the host checks `mask.contains(opcode)` first:

- If **bit is 0**: the packet skips JSON conversion and Wasm completely.
- If **bit is 1**: the host decodes the packet via `d2-gs`, passes UTF-8 JSON into
  `d2r_mod_on_packet(dir, opcode, peer_id, json_ptr, json_len)`, and applies your verdict:
  - `0` (**`Allow`**): forward unchanged (zero re-deserialization on the Wasm boundary).
  - `1` (**`Block`**): drop/suppress the packet completely.
  - `2` (**`Modify`**): read mutated JSON previously written via `d2r_host.set_packet_output`,
    deserialize into `d2-gs`, and re-encode bit-aligned wire bytes.

Calling any typed `on*` method in the SDK automatically calls `d2r_host.subscribe_packet(dir, opcode)`
for you during `d2r_mod_init()`.

### TypeScript (`mods/sdk/ts/sdk.ts`)

```ts
import { D2RMod, PacketVerdict } from "../../ts/sdk";

export function setup(mod: D2RMod): void {
  // C2S 0x01 Walk: auto-subscribes C2S 0x01 and snaps odd coordinates to even subtiles.
  mod.onWalk((_ctx, walk) => {
    const x = walk.x & ~1;
    const y = walk.y & ~1;
    if (x !== walk.x || y !== walk.y) {
      return PacketVerdict.modify({ x, y });
    }
    return PacketVerdict.allow();
  });

  // S2C 0x0C UnitHit: auto-subscribes S2C 0x0C and logs low-HP hits.
  mod.onUnitHit((ctx, hit) => {
    if (hit.life <= 16) {
      mod.logInfo(`Unit ${hit.unit_id} nearly dead (life=${hit.life}/128, peer=${ctx.peerId})`);
    }
    return PacketVerdict.allow();
  });

  // C2S 0x05/0x08/0x0C/0x0F point casts (multi-opcode helper).
  mod.onCastAt((_ctx, cast) => {
    if (cast.hand === "Right" && cast.x === 0 && cast.y === 0) {
      return PacketVerdict.block();
    }
    return PacketVerdict.allow();
  });
}
```

### Rust (`mods/sdk/rust`, `d2r-mod-sdk`)

```rust
use d2r_mod_sdk::{ModApp, PacketVerdict, export_wasm_mod, log_info};

fn init(app: &mut ModApp) {
    // C2S 0x01 Walk
    app.on_walk(|_ctx, mut walk| {
        let (x, y) = (walk.x & !1, walk.y & !1);
        if (x, y) != (walk.x, walk.y) {
            walk.x = x;
            walk.y = y;
            PacketVerdict::Modify(walk)
        } else {
            PacketVerdict::Allow
        }
    });

    // S2C 0x0C UnitHit
    app.on_unit_hit(|ctx, hit| {
        if hit.life <= 16 {
            log_info(&format!("Unit {} nearly dead (life={}/128, peer={})", hit.unit_id, hit.life, ctx.peer_id));
        }
        PacketVerdict::Allow
    });
}

export_wasm_mod!(init);
```

### C / C++ / TinyGo / C# (Layer 1 Raw ABI)

Any language that targets `wasm32` can import `"d2r_host"` directly without the TypeScript or Rust
wrappers. Here is the exact same `C2S 0x01 Walk` subscription in C (compiled with
`clang --target=wasm32 -nostdlib -Wl,--no-entry -Wl,--export-all`):

```c
#include <stdint.h>

__attribute__((import_module("d2r_host"), import_name("subscribe_packet")))
extern int32_t d2r_subscribe_packet(int32_t dir, uint32_t opcode);

__attribute__((import_module("d2r_host"), import_name("set_packet_output")))
extern int32_t d2r_set_packet_output(int32_t ptr, int32_t len);

// Exported guest hooks:
void d2r_mod_init(void) {
    d2r_subscribe_packet(0 /* C2S */, 0x01 /* Walk */);
}

int32_t d2r_mod_on_packet(int32_t dir, uint32_t opcode, uint32_t peer_id,
                          int32_t json_ptr, int32_t json_len) {
    if (dir == 0 && opcode == 0x01) {
        const char mutated[] = "{\"Move\":{\"Walk\":{\"x\":1200,\"y\":3400}}}";
        d2r_set_packet_output((int32_t)(uintptr_t)mutated, (int32_t)(sizeof(mutated) - 1));
        return 2; // PacketVerdict::Modify
    }
    return 0; // PacketVerdict::Allow
}
```

### Exact `d2-gs` Serde JSON Envelope Shapes

Layer 2 SDKs unwrap and re-wrap these envelopes automatically. If you talk directly to Layer 1 from
C, C++, TinyGo, C#, or AssemblyScript, note the exact `serde_json` representations used by
`d2_gs::mod_packets`:

| Direction & Packet | Opcode | Exact Wire JSON Envelope (`d2_gs::mod_packets`) |
| --- | --- | --- |
| Direct C2S (`Chat`) | `0x15` | `{"Chat":{"chat_type":1,"language":0,"message":[72,105],"target":[],"extra":[]}}` |
| Direct S2C (`AssignNpc`) | `0xAC` | `{"AssignNpc":{"unit_id":42,"class_id":10,"x":100,"y":200,"life":128,"bits":[...]}}` |
| Owner C2S `Move` (`Walk`) | `0x01` | `{"Move":{"Walk":{"x":1234,"y":5678}}}` |
| Owner C2S `Move` (`Resurrect`) | `0x41` | `{"Move":"Resurrect"}` |
| Owner C2S `Cast` (`LeftSkillAt`) | `0x05` | `{"Cast":{"hand":"Left","repeat":"Press","target":{"Point":{"x":100,"y":200}},"stand":false}}` |
| Owner S2C `Cast` (`UnitHit`) | `0x0C` | `{"Cast":{"UnitHit":{"unit_type":1,"unit_id":99,"message":6,"hit_class":1,"life":64}}}` |
| Owner S2C `Cast` (`ObjectState`) | `0x0E` | `{"Cast":{"ObjectState":{"unit_type":2,"unit_id":5,"message":0,"targetable":true,"anim_mode":1}}}` |
| Owner S2C `Cast` (`SkillOnUnit`) | `0x4C` | `{"Cast":{"OnUnit":{"queued":false,"unit_type":0,"unit_id":1,"skill":36,"level":1,"target_type":1,"target_id":99,"item_effect":0}}}` |
| Owner S2C `Motion` (`UnitPositions`) | `0x16` | `{"Motion":{"UnitUpdates":[{"unit_type":1,"unit_id":9,"position":{"x":50,"y":60}}]}}` |
| Owner S2C `Motion` (`CorpseAssign`) | `0x8E` | `{"Motion":{"Corpse":{"player_message":false,"assign":true,"owner":1,"corpse":77}}}` |
| Owner S2C `Motion` (`Terminated`) | `0xB0` | `{"Motion":"Terminated"}` |

> **Tip on text fields:** D2GS packet text fields (`Chat.name`, `Chat.message`, `OverheadMessage.message`,
> etc.) are raw UTF-8/ASCII byte arrays (`number[]` in TS, `Vec<u8>` in Rust) to preserve lossless
> 1.14d byte round-tripping. Use `decodeUtf8` / `stringToByteArray` (TS) or `decode_utf8_nul` (Rust),
> or call `sendChatText` / `sendServerChatText`.

---

## 2. Sending Typed Packets Without Fighting Bit Alignment

Calling `d2r_host.send_packet(target_kind, target_id, opcode, json_ptr, json_len)` hands your
structured JSON to the host, which deserializes it into `ClientMessage` or `ServerMessage` and
encodes the exact bit-aligned D2GS wire frame via `d2-gs`.

Recipients (`ModNetTarget`):

| Target | `target_kind` | `target_id` | Direction |
| --- | --- | --- | --- |
| `Player(unit_id)` | `0` | live player `unit_id` | Server -> single client |
| `Broadcast` | `1` | `0` | Server -> all connected clients |
| `Server` | `2` | `0` | Client -> server |

### TypeScript

```ts
import { D2RMod, ModNetTarget, PacketVerdict, decodeUtf8, stringToByteArray } from "../../ts/sdk";

export function setupCommands(mod: D2RMod): void {
  mod.onChat((ctx, chat) => {
    const text = decodeUtf8(chat.message).trim();
    if (text === "/where") {
      // Reply directly to the sending player with a server S2C 0x26 chat packet:
      mod.sendServerChatText(ModNetTarget.player(ctx.peerId), "Server", "You are in Sanctuary.");
      return PacketVerdict.block();
    }
    if (text === "/nudge") {
      // Inject a typed C2S 0x01 Walk packet:
      mod.sendWalk(ModNetTarget.server(), { x: 5120, y: 5120 });
      return PacketVerdict.block();
    }
    if (text === "/rawchat") {
      // Or call the raw generated `sendChat` (C2S 0x15) directly:
      mod.sendChat(ModNetTarget.server(), {
        chat_type: 1,
        language: 0,
        message: stringToByteArray("Hello via typed sendChat!"),
        target: [],
        extra: [],
      });
      return PacketVerdict.block();
    }
    return PacketVerdict.allow();
  });
}
```

### Rust

```rust
use d2r_mod_sdk::{
    ModApp, ModNetTarget, PacketVerdict, c2s, decode_utf8_nul, send_chat_text, send_packet,
    send_server_chat_text,
};

fn register_commands(app: &mut ModApp) {
    app.on_chat(|ctx, chat| {
        let msg = decode_utf8_nul(&chat.message);
        match msg.trim() {
            "/where" => {
                let _ = send_server_chat_text(
                    ModNetTarget::Player(ctx.peer_id),
                    "Server",
                    "You are in Sanctuary.",
                    1,
                    0,
                    0,
                );
                PacketVerdict::Block
            }
            "/nudge" => {
                let _ = send_packet(ModNetTarget::Server, &c2s::Walk { x: 5120, y: 5120 });
                PacketVerdict::Block
            }
            "/hi" => {
                let _ = send_chat_text(ModNetTarget::Server, "Hello via d2r-mod-sdk!", 1, "");
                PacketVerdict::Block
            }
            _ => PacketVerdict::Allow,
        }
    });
}
```

---

## 3. Dynamic `u16` `ModMessage` (`0xEC`) Channels & Custom Sub-Opcodes

Mods **never hardcode global protocol opcodes**. During the native D2R handshake (`0xE9` -> `0xEA` -> `0xEB`):

1. The server sends **`ModManifest` (`0xE9`)**, dynamically assigning every active server mod a
   session-scoped non-zero `u16` channel ID (`1..=65535`) together with its `mod_id`, `min_version`,
   and `required` flag.
2. The client replies with **`ModHandshake` (`0xEA`)** reporting its installed matching mod versions.
3. The server validates SemVer constraints and replies with **`ModReject` (`0xEB`)** (`accepted = true`
   or structured missing/outdated diagnostics).
4. Once in-game, both sides send arbitrary binary or JSON payloads (up to **16 KiB** per frame) on
   wire opcode **`0xEC` (`ModMessage`)**: `[0xEC][channel_id: u16 LE][length: u16 LE][payload]`.

When calling `send_mod_message`, passing **`channel_id = 0`** automatically sends on your own mod's
assigned session channel (you can also read the numeric ID with `get_mod_channel_id()`). To multiplex
multiple custom message types inside your mod, prefix the payload with your own 1-byte or 2-byte
sub-opcode!

### TypeScript (`0xEC` Custom Sub-Opcodes)

```ts
const SUB_OP_PING = 0x01;
const SUB_OP_PONG = 0x02;

export function setupChannel(mod: D2RMod): void {
  // Send a binary sub-opcode frame on this mod's dynamic channel (channelId = 0):
  const ping = new Uint8Array([SUB_OP_PING, 0x2A, 0x00]);
  mod.sendModMessage(ModNetTarget.server(), ping, 0);

  // Receive inbound 0xEC frames routed exclusively to this mod's channel:
  mod.onNetMessage((senderId, _channelId, payload) => {
    if (payload.length === 0) return;
    const subOp = payload[0];
    if (subOp === SUB_OP_PING) {
      const pong = new Uint8Array([SUB_OP_PONG, ...payload.subarray(1)]);
      mod.sendModMessage(ModNetTarget.player(senderId), pong, 0);
    }
  });
}
```

### Rust (`0xEC` Custom Sub-Opcodes)

```rust
const SUB_OP_PING: u8 = 0x01;
const SUB_OP_PONG: u8 = 0x02;

fn setup_channel(app: &mut d2r_mod_sdk::ModApp) {
    app.on_net_message(|sender_id, _channel_id, payload| {
        if let Some((&SUB_OP_PING, rest)) = payload.split_first() {
            let mut reply = Vec::with_capacity(1 + rest.len());
            reply.push(SUB_OP_PONG);
            reply.extend_from_slice(rest);
            let _ = d2r_mod_sdk::send_mod_message(
                d2r_mod_sdk::ModNetTarget::Player(sender_id),
                &reply,
                0, // 0 => use this mod's dynamically assigned session channel
            );
        }
    });
}
```

### Go (TinyGo) Layer 1 Example (`0xEC` Host Import)

```go
package main

import "unsafe"

//go:wasmimport d2r_host send_mod_message
func hostSendModMessage(targetKind int32, targetId uint32, channelId uint32, ptr int32, length int32) int32

func sendCustomSubOp(playerID uint32, subOp byte, body []byte) int32 {
	frame := append([]byte{subOp}, body...)
	ptr := int32(uintptr(unsafe.Pointer(&frame[0])))
	return hostSendModMessage(0 /* Player */, playerID, 0 /* own channel */, ptr, int32(len(frame)))
}
```

---

## 4. World Queries & Airborne / Landed Corpse Transport

Server-side mods can inspect all live monsters and corpses on-demand and coordinate physics or
telekinetic corpse displacement cleanly with the server's collision map:

- **`query_monsters_and_corpses`** returns a UTF-8 JSON array of `WorldUnitSnapshot`:
  - `unit_id: u32`, `class_id: u16`, `x: i32`, `y: i32`, `hp: i32`
  - `alive: bool`, `is_corpse: bool`, `airborne: bool`
  - `rarity: u8` (`0` Normal, `1` Champion, `2` Unique, `3` SuperUnique/Boss, `4` Minion)
- **`set_corpse_airborne(unit_id, airborne)`** marks a dead monster corpse as in-transport (`true`)
  or grounded (`false`), preventing duplicate corpse skills while a corpse is mid-flight.
- **`land_corpse(unit_id, target_x, target_y)`** snaps `(target_x, target_y)` to the nearest valid
  walkable tile, updates the corpse's authoritative server coordinates, clears `airborne = false`,
  and returns the final landed `(x, y)` packed into `i64`:
  - `>= 0`: `x = (ret >> 32) & 0x7FFF_FFFF`, `y = (ret & 0xFFFF_FFFF) as i32`
  - `< 0`: error (`-1` unit not found / not a corpse, `-2` no world bridge, `-3` bridge error)

### TypeScript

```ts
export function flingNearestCorpse(mod: D2RMod, dx: number, dy: number): void {
  const corpse = mod.queryMonstersAndCorpses().find((u) => u.is_corpse && !u.airborne);
  if (!corpse) return;

  if (mod.setCorpseAirborne(corpse.unit_id, true)) {
    const landed = mod.landCorpse(corpse.unit_id, corpse.x + dx, corpse.y + dy);
    if (landed) {
      mod.sendModJson(ModNetTarget.broadcast(), {
        op: "corpse_landed",
        unitId: corpse.unit_id,
        x: landed.x,
        y: landed.y,
      });
    }
  }
}
```

### Rust

```rust
use d2r_mod_sdk::{
    ModNetTarget, land_corpse, query_monsters_and_corpses, send_mod_message, set_corpse_airborne,
};

pub fn fling_nearest_corpse(dx: i32, dy: i32) {
    let Ok(units) = query_monsters_and_corpses() else { return };
    let Some(corpse) = units.iter().find(|u| u.is_corpse && !u.airborne) else { return };

    if set_corpse_airborne(corpse.unit_id, true) == Ok(true)
        && let Ok((lx, ly)) = land_corpse(corpse.unit_id, corpse.x + dx, corpse.y + dy)
    {
        let mut msg = Vec::with_capacity(13);
        msg.push(0x02); // custom sub-opcode: corpse_landed
        msg.extend_from_slice(&corpse.unit_id.to_le_bytes());
        msg.extend_from_slice(&lx.to_le_bytes());
        msg.extend_from_slice(&ly.to_le_bytes());
        let _ = send_mod_message(ModNetTarget::Broadcast, &msg, 0);
    }
}
```

---

## Complete Core Wasm ABI Reference (Layer 1)

### Host Imports (module `"d2r_host"`)

| Import | Signature | Return Values & Error Codes |
| --- | --- | --- |
| `register_hook` | `(name_ptr: i32, name_len: i32, phase: i32, priority: i32, callback_id: u32) -> i64` | Positive handle ID; `-1` bad memory/UTF-8, `-2` bad phase (`0=Before, 1=Replace, 2=After`) |
| `deregister_hook` | `(handle_id: i64) -> i32` | `1` removed, `0` not found / not owned |
| `log` | `(level: i32, ptr: i32, len: i32)` | `level`: `0=Error, 1=Warn, 2=Info, 3=Debug` (max 8192 bytes) |
| `read_asset` | `(path_ptr: i32, path_len: i32, out_ptr: i32, out_cap: i32) -> i32` | `out_cap=0` queries length; else bytes written (`-1` missing, `-2` buffer too small, `-3` bad memory) |
| `dispatch_hook` | `(name_ptr: i32, name_len: i32, payload_ptr: i32, payload_len: i32, out_ptr: i32, out_cap: i32) -> i32` | Emits `"mod:<ns>.<event>"`; `out_cap=0` queries length (`-1` bad mem, `-2` small buf, `-3` write err, `-4` non-custom hook ID, `-5` depth > 8) |
| `send_mod_message` | `(target_kind: i32, target_id: u32, channel_id: u32, payload_ptr: i32, payload_len: i32) -> i32` | `0` ok; `-1` bad memory/length (> 16 KiB), `-2` bad target/channel, `-3` no net sender, `-4` send failed |
| `get_mod_channel_id` | `() -> i32` | Assigned session channel ID (`1..=65535`), or `0` if unassigned |
| `subscribe_packet` | `(dir: i32, opcode: u32) -> i32` | `dir`: `0=C2S, 1=S2C`, `opcode`: `0..=255`; `0` ok, `-1` invalid argument |
| `set_packet_output` | `(ptr: i32, len: i32) -> i32` | Supplies mutated JSON (max 64 KiB) before returning `2` (`Modify`); `0` ok, `-1` invalid memory/length |
| `send_packet` | `(target_kind: i32, target_id: u32, opcode: u32, json_ptr: i32, json_len: i32) -> i32` | `0` ok; `-1` bad memory/length (> 64 KiB), `-2` bad target/opcode, `-3` no net sender, `-4` encode/send failed |
| `query_monsters_and_corpses` | `(out_ptr: i32, out_cap: i32) -> i32` | `out_cap=0` queries JSON byte length; else writes JSON array (`-1` no bridge/query err, `-2` small buf, `-3` write err) |
| `set_corpse_airborne` | `(unit_id: u32, airborne: i32) -> i32` | `1` updated, `0` not a dead monster corpse, `-2` no world bridge, `-3` bridge error |
| `land_corpse` | `(unit_id: u32, target_x: i32, target_y: i32) -> i64` | `>= 0`: `((x & 0x7FFF_FFFF) << 32) \| (y & 0xFFFF_FFFF)`; `-1` not a corpse, `-2` no bridge, `-3` error |

### Guest Exports

| Export | Signature | Requirement |
| --- | --- | --- |
| `memory` | Linear memory | Required (max 16 MiB default) |
| `d2r_mod_alloc` | `(len: i32) -> i32` | Required; allocates `len` bytes for host-written buffers |
| `d2r_mod_dealloc` | `(ptr: i32, len: i32)` | Optional; frees host-allocated input/output buffers |
| `d2r_mod_init` | `()` | Required; called once on enable (`init_fuel = 10_000_000`) |
| `d2r_mod_shutdown` | `()` | Optional; called on disable (`cleanup_fuel = 250_000`) |
| `d2r_mod_invoke` | `(callback_id: u32, payload_ptr: i32, payload_len: i32) -> i64` | Required if using `register_hook` (`fuel_per_call = 5_000_000`) |
| `d2r_mod_on_net_message` | `(sender_id: u32, channel_id: u32, payload_ptr: i32, payload_len: i32) -> i32` | Optional; inbound `0xEC` mod messages (`>= 0` ok, `< 0` error) |
| `d2r_mod_on_packet` | `(dir: i32, opcode: u32, peer_id: u32, json_ptr: i32, json_len: i32) -> i32` | Optional; subscribed packets (`0=Allow, 1=Block, 2=Modify`) |

---

## Toolchain Quick Reference

| Language | Recommended Build Command | SDK Entry Point |
| --- | --- | --- |
| **AssemblyScript / TS** | `asc assemblyscript_mod.ts -o mod.wasm --optimize --runtime minimal --exportRuntime` | `mods/sdk/ts/assemblyscript/d2r_host.ts` + `mods/sdk/ts/sdk.ts` |
| **Rust** | `cargo build --target wasm32-unknown-unknown --release` | `mods/sdk/rust` (`d2r-mod-sdk`, zero dependencies) |
| **C / C++ (Clang)** | `clang --target=wasm32 -O2 -nostdlib -Wl,--no-entry -Wl,--export-dynamic mod.c -o mod.wasm` | Layer 1 `"d2r_host"` imports |
| **Go (TinyGo)** | `tinygo build -target=wasm-unknown -no-debug -o mod.wasm .` | `//go:wasmimport d2r_host ...` |
| **C# (.NET / Wasm)** | NativeAOT-LLVM / Wasm target with `[DllImport("d2r_host")]` & `[UnmanagedCallersOnly]` | Layer 1 `"d2r_host"` imports |

---

## Regenerating & Verifying the SDK

Whenever `d2-proto`'s `spec/d2gs/catalogue.toml`, `d2gs_messages.rs`, or `wasm_host.rs` changes,
regenerate and validate the SDK deterministically with Python 3 (standard library only):

```bash
# Regenerate all TypeScript, AssemblyScript, and Rust SDK files
python tools/gen_mod_sdk.py

# Verify generated files match d2-proto byte-for-byte (CI check)
python tools/gen_mod_sdk.py --check

# Run generator self-tests (determinism, ABI invariants, full opcode/field coverage)
python tools/gen_mod_sdk.py --test
```

Pass `--d2-proto <PATH>` or set `D2R_PROTO_DIR` if your `d2-proto` checkout is not a direct sibling
of `d2r-client`.
