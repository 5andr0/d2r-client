//! Self-contained Rust `wasm32-unknown-unknown` example mod using the binary `d2r-mod-sdk`.
//!
//! Build (with the `wasm32-unknown-unknown` target installed):
//! ```text
//! cargo build --manifest-path mods/sdk/examples/rust-combat-toolkit/Cargo.toml \
//!     --target wasm32-unknown-unknown --release
//! ```

use d2r_mod_sdk::{
    ModApp, ModNetTarget, PacketVerdict, decode_utf8_nul, export_wasm_mod, land_corpse, log_debug,
    log_info, mod_channel_id, query_monsters_and_corpses, send_chat_text, send_mod_message,
    send_server_chat_text, set_corpse_airborne,
};

const SUB_OP_HIT_BANNER: u8 = 0x01;
const SUB_OP_CORPSE_LANDED: u8 = 0x02;

fn init(app: &mut ModApp) {
    let channel = mod_channel_id().unwrap_or(0);
    log_info(&format!(
        "combat-toolkit-rust initialized on dynamic 0xEC channel {channel}"
    ));

    // 1. Typed C2S Walk (0x01): snap odd targets to even subtiles via binary PacketVerdict::Modify.
    app.on_walk(|_ctx, mut walk| {
        let snapped_x = walk.x & !1;
        let snapped_y = walk.y & !1;
        if snapped_x != walk.x || snapped_y != walk.y {
            walk.x = snapped_x;
            walk.y = snapped_y;
            PacketVerdict::Modify(walk)
        } else {
            PacketVerdict::Allow
        }
    });

    // 2. Typed S2C ItemWorld (0x9C): inspect host-decoded item stats directly from binary ABI v1.
    app.on_s2c_item_world(|_ctx, item_pkt| {
        if let Some(ref item) = item_pkt.decoded
            && let Some(ref code) = item.code
        {
            log_debug(&format!(
                "ground item id={} code={code} ilvl={:?} quality={:?} stats={}",
                item.id,
                item.ilvl,
                item.quality,
                item.stats.len()
            ));
        }
        PacketVerdict::Allow
    });

    // 3. Typed S2C UnitHit (0x0C): inspect kills, query 24-byte binary WorldUnits, broadcast on 0xEC.
    app.on_unit_hit(|_ctx, hit| {
        if hit.life == 0
            && let Ok(units) = query_monsters_and_corpses()
            && let Some(corpse) = units.iter().find(|u| u.unit_id == hit.unit_id && u.is_corpse)
        {
            let mut frame = Vec::with_capacity(13);
            frame.push(SUB_OP_HIT_BANNER);
            frame.extend_from_slice(&corpse.unit_id.to_le_bytes());
            frame.extend_from_slice(&corpse.x.to_le_bytes());
            frame.extend_from_slice(&corpse.y.to_le_bytes());
            let _ = send_mod_message(ModNetTarget::Broadcast, &frame, 0);
        }
        PacketVerdict::Allow
    });

    // 4. Typed C2S Chat (0x15): handle slash commands cleanly and block raw chat echo.
    app.on_chat(|ctx, chat| {
        let msg = decode_utf8_nul(&chat.message);
        let text = msg.trim();
        if text == "/corpses" {
            if let Ok(units) = query_monsters_and_corpses() {
                let alive = units.iter().filter(|u| u.alive).count();
                let corpses = units.iter().filter(|u| u.is_corpse).count();
                let _ = send_server_chat_text(
                    ModNetTarget::Player(ctx.peer_id),
                    "Toolkit",
                    &format!("Active monsters: {alive}, corpses: {corpses}"),
                    1,
                    0,
                    0,
                );
            }
            return PacketVerdict::Block;
        }

        if text == "/toss" {
            if let Ok(units) = query_monsters_and_corpses()
                && let Some(corpse) = units.iter().find(|u| u.is_corpse && !u.airborne)
                && set_corpse_airborne(corpse.unit_id, true) == Ok(true)
                && let Ok((lx, ly)) = land_corpse(corpse.unit_id, corpse.x + 4, corpse.y + 2)
            {
                let mut frame = Vec::with_capacity(13);
                frame.push(SUB_OP_CORPSE_LANDED);
                frame.extend_from_slice(&corpse.unit_id.to_le_bytes());
                frame.extend_from_slice(&lx.to_le_bytes());
                frame.extend_from_slice(&ly.to_le_bytes());
                let _ = send_mod_message(ModNetTarget::Broadcast, &frame, 0);
            }
            return PacketVerdict::Block;
        }

        if text == "/hello" {
            let _ = send_chat_text(
                ModNetTarget::Server,
                "Greetings from d2r-mod-sdk!",
                1,
                "",
            );
            return PacketVerdict::Block;
        }

        PacketVerdict::Allow
    });

    // 5. Inbound dynamic `0xEC` mod-channel messages.
    app.on_net_message(|sender_id, channel_id, payload| {
        if let Some((&sub_op, rest)) = payload.split_first() {
            log_debug(&format!(
                "0xEC ch={channel_id} from={sender_id} sub_op=0x{sub_op:02X} len={}",
                rest.len()
            ));
        }
    });
}

export_wasm_mod!(init);
