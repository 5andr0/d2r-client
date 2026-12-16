/**
 * Self-contained TypeScript example mod using the mandatory binary `mods/sdk/ts`.
 *
 * Demonstrates:
 *  - Typed `onWalk` (`C2S 0x01`) with binary `PacketVerdict.modify(...)`
 *  - Typed `onS2CItemWorld` (`S2C 0x9C`) reading host-decoded binary `DecodedItem` stats
 *  - Typed `onUnitHit` (`S2C 0x0C`) with binary 24-byte `queryMonstersAndCorpses()` + binary `0xEC` framing
 *  - Typed `onChat` (`C2S 0x15`) intercepting slash commands with `PacketVerdict.block()`
 *    and replying through `sendServerChatText()` / `sendChat()`
 *  - Airborne corpse launch (`setCorpseAirborne`) and walkable-tile landing (`landCorpse`)
 */

import {
  BinReader,
  BinWriter,
  D2RHostBridge,
  D2RMod,
  ModNetTarget,
  PacketVerdict,
  decodeUtf8,
  stringToByteArray,
} from "../../ts/sdk";

/** Custom mod-defined binary sub-opcodes multiplexed inside `0xEC` ModMessage payloads. */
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

  // 2. Intercept S2C ItemWorld (0x9C): inspect decoded item stats directly from binary ABI v1.
  mod.onS2CItemWorld((_ctx, itemPkt) => {
    const decoded = itemPkt.decoded;
    if (decoded && decoded.code) {
      mod.logDebug(
        `ground item id=${decoded.id} code=${decoded.code} ilvl=${decoded.ilvl ?? 0} stats=${decoded.stats.length}`,
      );
    }
    return PacketVerdict.allow();
  });

  // 3. Intercept S2C UnitHit (0x0C): query binary 24-byte WorldUnits and broadcast on 0xEC.
  mod.onUnitHit((_ctx, hit) => {
    if (hit.life === 0) {
      const units = mod.queryMonstersAndCorpses();
      const corpse = units.find((u) => u.unit_id === hit.unit_id && u.is_corpse);
      if (corpse) {
        const w = new BinWriter(15);
        w.writeU8(SUB_OP_HIT_BANNER);
        w.writeU32(corpse.unit_id);
        w.writeU16(corpse.class_id);
        w.writeI32(corpse.x);
        w.writeI32(corpse.y);
        mod.sendModMessage(ModNetTarget.broadcast(), w.toBytes(), 0);
      }
    }
    return PacketVerdict.allow();
  });

  // 4. Intercept C2S Chat (0x15): handle `/corpses` and `/toss` commands locally and block wire echo.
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
          const w = new BinWriter(13);
          w.writeU8(SUB_OP_CORPSE_LANDED);
          w.writeU32(corpse.unit_id);
          w.writeI32(landed.x);
          w.writeI32(landed.y);
          mod.sendModMessage(ModNetTarget.broadcast(), w.toBytes(), 0);
        }
      }
      return PacketVerdict.block();
    }

    if (text === "/hello") {
      mod.sendChat(ModNetTarget.server(), {
        chat_type: 1,
        language: 0,
        message: stringToByteArray("Greetings from the binary Wasm SDK!"),
        target: [],
        extra: [],
      });
      return PacketVerdict.block();
    }

    return PacketVerdict.allow();
  });

  // 5. Handle inbound binary `0xEC` custom channel messages.
  mod.onNetMessage((senderId, chId, payload) => {
    if (payload.length === 0) return;
    const r = new BinReader(payload);
    const subOp = r.readU8();
    if (subOp === SUB_OP_CORPSE_LANDED && r.remaining >= 12) {
      const unitId = r.readU32();
      const x = r.readI32();
      const y = r.readI32();
      mod.logDebug(`0xEC ch=${chId} from=${senderId} landed unit=${unitId} at (${x}, ${y})`);
    } else {
      mod.logDebug(`0xEC ch=${chId} from=${senderId} subOp=0x${subOp.toString(16)} len=${payload.length}`);
    }
  });

  return mod;
}
