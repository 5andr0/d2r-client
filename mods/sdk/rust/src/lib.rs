//! Zero-dependency typed WebAssembly mod SDK generated from `d2-proto`.
//!
//! Use [`export_wasm_mod!`] in your `cdylib` crate to expose the required `d2r_mod_*`
//! Core Wasm ABI functions and wire them automatically into [`ModApp`].

pub mod abi;
pub mod json;
pub mod packets;
pub mod sdk;

use std::cell::RefCell;

pub use abi::{
    HookPhase, LogLevel, MAX_MOD_MESSAGE_PAYLOAD, MAX_MOD_PACKET_JSON, MOD_HANDSHAKE_OPCODE,
    MOD_MANIFEST_OPCODE, MOD_MESSAGE_OPCODE, MOD_REJECT_OPCODE, ModNetTarget, PacketDirection,
    PacketVerdictCode, UnitRarity, WorldUnitSnapshot, host_deregister_hook, host_dispatch_hook,
    host_get_mod_channel_id, host_land_corpse, host_log, host_query_monsters_and_corpses,
    host_read_asset, host_register_hook, host_send_mod_message, host_send_packet,
    host_set_corpse_airborne, host_set_packet_output, host_subscribe_packet,
};
pub use json::JsonValue;
pub use packets::{
    CastAt, CastHand, CastOn, CastRepeat, DecodedAssignBits, DecodedEar, DecodedItem,
    DecodedItemPosition, DecodedItemStat, DecodedNormalData, DecodedQualityData, DecodedSentStat,
    DecodedStateStat, DecodedUniqueInfo, DecodedUnitState, NpcMenuEntry, PacketCodec, Position,
    SkillLevel, UnitPosition, UnitUpdate, c2s, c2s_opcode, s2c, s2c_opcode,
};
pub use sdk::{ModApp, PacketContext, PacketVerdict};

thread_local! {
    static ACTIVE_APP: RefCell<Option<ModApp>> = const { RefCell::new(None) };
}

/// Decodes a NUL-terminated or fixed D2GS UTF-8 byte array (`Vec<u8>`) into a `String`.
pub fn decode_utf8_nul(raw: &[u8]) -> String {
    let end = raw.iter().position(|&b| b == 0).unwrap_or(raw.len());
    String::from_utf8_lossy(&raw[..end]).into_owned()
}

/// Logs an informational message through `d2r_host.log`.
pub fn log_info(message: &str) {
    host_log(LogLevel::Info, message);
}

/// Logs a warning message through `d2r_host.log`.
pub fn log_warn(message: &str) {
    host_log(LogLevel::Warn, message);
}

/// Logs an error message through `d2r_host.log`.
pub fn log_error(message: &str) {
    host_log(LogLevel::Error, message);
}

/// Logs a debug message through `d2r_host.log`.
pub fn log_debug(message: &str) {
    host_log(LogLevel::Debug, message);
}

/// Returns this mod's dynamically assigned non-zero `u16` channel ID, if assigned.
pub fn mod_channel_id() -> Option<u16> {
    host_get_mod_channel_id()
}

/// Sends an outbound `0xEC` mod-channel message (`channel_id = 0` uses this mod's assigned channel).
pub fn send_mod_message(target: ModNetTarget, payload: &[u8], channel_id: u16) -> i32 {
    host_send_mod_message(target, channel_id, payload)
}

/// Injects any typed C2S or S2C packet through `d2r_host.send_packet` (encoded via `d2-gs`).
pub fn send_packet<P: PacketCodec>(target: ModNetTarget, packet: &P) -> i32 {
    let json = packet.to_envelope_json().to_json_string();
    host_send_packet(target, P::OPCODE, json.as_bytes())
}

/// Convenience helper for sending a C2S `0x15` chat packet from UTF-8 `&str`.
pub fn send_chat_text(target: ModNetTarget, message: &str, chat_type: u8, recipient: &str) -> i32 {
    send_packet(
        target,
        &c2s::Chat {
            chat_type,
            language: 0,
            message: message.as_bytes().to_vec(),
            target: recipient.as_bytes().to_vec(),
            extra: Vec::new(),
        },
    )
}

/// Convenience helper for sending an S2C `0x26` chat packet from UTF-8 `&str`.
pub fn send_server_chat_text(
    target: ModNetTarget,
    sender_name: &str,
    message: &str,
    chat_type: u8,
    message_color: u8,
    name_color: u8,
) -> i32 {
    send_packet(
        target,
        &s2c::Chat {
            chat_type,
            language: 0,
            unit_type: 0,
            unit_id: 0,
            message_color,
            name_color,
            name: sender_name.as_bytes().to_vec(),
            message: message.as_bytes().to_vec(),
        },
    )
}

/// Queries all live monsters and corpses in the authoritative world on-demand.
pub fn query_monsters_and_corpses() -> Result<Vec<WorldUnitSnapshot>, String> {
    host_query_monsters_and_corpses()
}

/// Sets or clears the authoritative airborne state on a dead monster corpse.
pub fn set_corpse_airborne(unit_id: u32, airborne: bool) -> Result<bool, i32> {
    host_set_corpse_airborne(unit_id, airborne)
}

/// Lands an airborne corpse at the nearest walkable tile near `(target_x, target_y)`.
pub fn land_corpse(unit_id: u32, target_x: i32, target_y: i32) -> Result<(i32, i32), i64> {
    host_land_corpse(unit_id, target_x, target_y)
}

/// Runtime entry helpers called by the [`export_wasm_mod!`] macro.
pub mod __runtime {
    use super::*;

    pub fn alloc(len: i32) -> i32 {
        if len <= 0 {
            return 0;
        }
        let mut buf = Vec::<u8>::with_capacity(len as usize);
        let ptr = buf.as_mut_ptr();
        core::mem::forget(buf);
        ptr as i32
    }

    pub fn dealloc(ptr: i32, len: i32) {
        if ptr <= 0 || len <= 0 {
            return;
        }
        unsafe {
            let _ = Vec::from_raw_parts(ptr as *mut u8, 0, len as usize);
        }
    }

    pub fn init(setup: fn(&mut ModApp)) {
        let mut app = ModApp::new();
        setup(&mut app);
        ACTIVE_APP.with(|cell| {
            *cell.borrow_mut() = Some(app);
        });
    }

    pub fn shutdown(teardown: Option<fn(&mut ModApp)>) {
        ACTIVE_APP.with(|cell| {
            if let Some(mut app) = cell.borrow_mut().take()
                && let Some(cb) = teardown
            {
                cb(&mut app);
            }
        });
    }

    pub fn on_packet(dir: i32, opcode: u32, peer_id: u32, json_ptr: i32, json_len: i32) -> i32 {
        let Some(direction) = PacketDirection::from_abi(dir) else {
            return PacketVerdictCode::Allow as i32;
        };
        let Ok(op) = u8::try_from(opcode) else {
            return PacketVerdictCode::Allow as i32;
        };
        let bytes = if json_ptr > 0 && json_len > 0 {
            unsafe { core::slice::from_raw_parts(json_ptr as *const u8, json_len as usize) }
        } else {
            &[]
        };
        ACTIVE_APP.with(|cell| {
            if let Some(app) = cell.borrow_mut().as_mut() {
                app.dispatch_packet(direction, op, peer_id, bytes)
            } else {
                PacketVerdictCode::Allow as i32
            }
        })
    }

    pub fn on_net_message(
        sender_id: u32,
        channel_id: u32,
        payload_ptr: i32,
        payload_len: i32,
    ) -> i32 {
        let Ok(ch) = u16::try_from(channel_id) else {
            return -1;
        };
        let payload = if payload_ptr > 0 && payload_len > 0 {
            unsafe { core::slice::from_raw_parts(payload_ptr as *const u8, payload_len as usize) }
        } else {
            &[]
        };
        ACTIVE_APP.with(|cell| {
            if let Some(app) = cell.borrow_mut().as_mut() {
                app.dispatch_net_message(sender_id, ch, payload)
            } else {
                0
            }
        })
    }
}

/// Generates all required Core Wasm ABI exports (`d2r_mod_alloc`, `d2r_mod_dealloc`,
/// `d2r_mod_init`, `d2r_mod_shutdown`, `d2r_mod_on_packet`, `d2r_mod_on_net_message`)
/// and binds them to your `fn init(app: &mut ModApp)` entrypoint.
#[macro_export]
macro_rules! export_wasm_mod {
    ($init:path) => {
        $crate::export_wasm_mod!(@impl $init, None);
    };
    ($init:path, $shutdown:path) => {
        $crate::export_wasm_mod!(@impl $init, Some($shutdown));
    };
    (@impl $init:path, $shutdown:expr) => {
        #[unsafe(no_mangle)]
        pub extern "C" fn d2r_mod_alloc(len: i32) -> i32 {
            $crate::__runtime::alloc(len)
        }

        #[unsafe(no_mangle)]
        pub extern "C" fn d2r_mod_dealloc(ptr: i32, len: i32) {
            $crate::__runtime::dealloc(ptr, len)
        }

        #[unsafe(no_mangle)]
        pub extern "C" fn d2r_mod_init() {
            $crate::__runtime::init($init)
        }

        #[unsafe(no_mangle)]
        pub extern "C" fn d2r_mod_shutdown() {
            $crate::__runtime::shutdown($shutdown)
        }

        #[unsafe(no_mangle)]
        pub extern "C" fn d2r_mod_on_packet(
            dir: i32,
            opcode: u32,
            peer_id: u32,
            json_ptr: i32,
            json_len: i32,
        ) -> i32 {
            $crate::__runtime::on_packet(dir, opcode, peer_id, json_ptr, json_len)
        }

        #[unsafe(no_mangle)]
        pub extern "C" fn d2r_mod_on_net_message(
            sender_id: u32,
            channel_id: u32,
            payload_ptr: i32,
            payload_len: i32,
        ) -> i32 {
            $crate::__runtime::on_net_message(sender_id, channel_id, payload_ptr, payload_len)
        }
    };
}
