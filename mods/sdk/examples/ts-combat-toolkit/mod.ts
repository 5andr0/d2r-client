/**
 * Self-contained TypeScript example mod using `mods/sdk/ts`.
 *
 * Demonstrates:
 *  - Typed `onWalk` (`C2S 0x01`) with `PacketVerdict.modify(...)`
 *  - Typed `onUnitHit` (`S2C 0x0C`) with `queryMonstersAndCorpses()` + `sendModMessage()`
 *  - Typed `onChat` (`C2S 0x15`) intercepting slash commands with `PacketVerdict.block()`
 *    and replying through `sendServerChatText()` / `sendChat()`
 *  - Airborne corpse launch (`setCorpseAirborne`) and walkable-tile landing (`landCorpse`)
 */

import {
  D2RHostBridge,
  D2RMod,
  ModNetTarget,
  PacketVerdict,
  decodeUtf8,
  encodeUtf8,
  stringToByteArray,
} from "../../ts/sdk";

/** Custom mod-defined sub-opcodes multiplexed inside `0xEC` ModMessage payloads. */
const SUB_OP_HIT_BANNER = 0x01;
const SUB_OP_CORPSE_LANDED = 0x02;

export function registerCombatToolkit(host: D2RHostBridge): D2RMod {
  const mod = new D2RMod(host);
  const channelId = mod.getModChannelId();
  mod.logInfo(`combat-toolkit-ts initialized on dynamic 0xEC channel ${channelId}`);

  // 1. Intercept C2S Walk (0x01): snap odd walk targets to even subtiles via Modify.
  mod.onWalk((_ctx, pkt) => {
    const snappedX = pkt.x & ~1;
    const snappedY = pkt.y & ~1;
    if (snappedX !== pkt.x || snappedY !== pkt.y) {
      return PacketVerdict.modify({ x: snappedX, y: snappedY });
    }
    return PacketVerdict.allow();
  });

  // 2. Intercept S2C UnitHit (0x0C): notify peers over dynamic 0xEC channel when a unit drops low.
  mod.onUnitHit((_ctx, hit) => {
    if (hit.life === 0) {
      const units = mod.queryMonstersAndCorpses();
      const corpse = units.find((u) => u.unit_id === hit.unit_id && u.is_corpse);
      if (corpse) {
        // Pack custom sub-opcode + JSON payload into a single `0xEC` ModMessage frame.
        const body = encodeUtf8(
          JSON.stringify({ unitId: corpse.unit_id, classId: corpse.class_id, x: corpse.x, y: corpse.y }),
        );
        const frame = new Uint8Array(1 + body.length);
        frame[0] = SUB_OP_HIT_BANNER;
        frame.set(body, 1);
        mod.sendModMessage(ModNetTarget.broadcast(), frame, 0);
      }
    }
    return PacketVerdict.allow();
  });

  // 3. Intercept C2S Chat (0x15): handle `/corpses` and `/toss` commands locally and block wire echo.
  mod.onChat((ctx, chat) => {
    const text = decodeUtf8(chat.message).trim();
    if (text === "/corpses") {
      const units = mod.queryMonstersAndCorpses();
      const aliveCount = units.filter((u) => u.alive).length;
      const corpseCount = units.filter((u) => u.is_corpse).length;
      mod.sendServerChatText(
        ModNetTarget.player(ctx.peerId),
        "Toolkit",
        `Active monsters: ${aliveCount}, corpses: ${corpseCount}`,
      );
      return PacketVerdict.block();
    }

    if (text === "/toss") {
      const corpse = mod.queryMonstersAndCorpses().find((u) => u.is_corpse && !u.airborne);
      if (corpse && mod.setCorpseAirborne(corpse.unit_id, true)) {
        const landed = mod.landCorpse(corpse.unit_id, corpse.x + 4, corpse.y + 2);
        if (landed) {
          const payload = encodeUtf8(
            JSON.stringify({ unitId: corpse.unit_id, x: landed.x, y: landed.y }),
          );
          const frame = new Uint8Array(1 + payload.length);
          frame[0] = SUB_OP_CORPSE_LANDED;
          frame.set(payload, 1);
          mod.sendModMessage(ModNetTarget.broadcast(), frame, 0);
        }
      }
      return PacketVerdict.block();
    }

    if (text === "/hello") {
      // Example using the raw typed `sendChat` (C2S 0x15) helper directly.
      mod.sendChat(ModNetTarget.server(), {
        chat_type: 1,
        language: 0,
        message: stringToByteArray("Greetings from the typed Wasm SDK!"),
        target: [],
        extra: [],
      });
      return PacketVerdict.block();
    }

    return PacketVerdict.allow();
  });

  // 4. Handle inbound `0xEC` custom channel messages.
  mod.onNetMessage((senderId, chId, payload) => {
    if (payload.length === 0) return;
    const subOp = payload[0];
    const body = decodeUtf8(payload.subarray(1));
    mod.logDebug(`0xEC ch=${chId} from=${senderId} subOp=0x${subOp.toString(16)} body=${body}`);
  });

  return mod;
}
