/**
 * Native AssemblyScript example mod compiling directly to Core `wasm32`:
 *
 *   asc assemblyscript_mod.ts -o mod.wasm --optimize --runtime minimal --exportRuntime
 */

import {
  C2S,
  LOG_INFO,
  PACKET_DIR_C2S,
  PACKET_DIR_S2C,
  S2C,
  TARGET_BROADCAST,
  VERDICT_ALLOW,
  VERDICT_BLOCK,
  d2r_mod_alloc,
  d2r_mod_dealloc,
  host_get_mod_channel_id,
  landCorpse,
  logMessage,
  queryMonstersAndCorpsesJson,
  readUtf8,
  sendModMessageUtf8,
  setCorpseAirborne,
  subscribePacket,
} from "../../ts/assemblyscript/d2r_host";

export { d2r_mod_alloc, d2r_mod_dealloc };

export function d2r_mod_init(): void {
  const channel = host_get_mod_channel_id();
  logMessage(LOG_INFO, "AssemblyScript combat-toolkit online on channel " + channel.toString());
  subscribePacket(PACKET_DIR_C2S, C2S.Walk);
  subscribePacket(PACKET_DIR_C2S, C2S.Chat);
  subscribePacket(PACKET_DIR_S2C, S2C.UnitHit);
}

export function d2r_mod_on_packet(
  dir: i32,
  opcode: u32,
  _peerId: u32,
  jsonPtr: i32,
  jsonLen: i32,
): i32 {
  const json = readUtf8(jsonPtr, jsonLen);
  if (dir == PACKET_DIR_S2C && opcode == S2C.UnitHit) {
    if (json.includes("\"life\":0")) {
      const snapshot = queryMonstersAndCorpsesJson();
      sendModMessageUtf8(TARGET_BROADCAST, 0, 0, snapshot);
    }
    return VERDICT_ALLOW;
  }
  if (dir == PACKET_DIR_C2S && opcode == C2S.Chat) {
    if (json.includes("[47,98,108,111,99,107]")) {
      // "/block" in ASCII bytes
      return VERDICT_BLOCK;
    }
  }
  return VERDICT_ALLOW;
}

export function d2r_mod_on_net_message(
  senderId: u32,
  _channelId: u32,
  payloadPtr: i32,
  payloadLen: i32,
): i32 {
  const text = readUtf8(payloadPtr, payloadLen);
  logMessage(LOG_INFO, "0xEC from " + senderId.toString() + ": " + text);
  // Example corpse transport call signature check (no-op unless a valid dead unit ID is passed).
  if (text == "land:0") {
    if (setCorpseAirborne(0, true)) {
      landCorpse(0, 100, 100);
    }
  }
  return 0;
}
