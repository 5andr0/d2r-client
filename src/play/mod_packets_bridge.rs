//! Client-side zero-overhead 256-bit decoded packet hooks, native difficulty scaling routing,
//! `0xEC` corpse transport (`ragdoll-physics`) codec & state bridge, and [`ModWorldBridge`]
//! snapshot provider.
//!
//! Unsubscribed opcodes short-circuit via a single relaxed atomic bit test (`~1 ns`, zero locks,
//! zero allocations, zero JSON serialization). Subscribed opcodes convert through `d2_gs::mod_packets`
//! and dispatch `Allow` / `Block` / `Modify` verdicts across active mods.

use std::collections::{HashMap, VecDeque};
use std::io;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock, RwLock};

use d2_gs::d2gs::{Position, Session, WorldEvent};
use d2_gs::d2gs_messages::ClientMessage;
use d2_gs::d2r::{CAP_DIFFICULTY_SCALING, Profile};
use d2_gs::mod_packets;
use d2_gs::monsters::{MonsterPacket, ServerUnitId, UNIT_MONSTER, mode};
use d2_gs::movement::MoveCommand;
use d2_gs::skill_casts::CastCommand;
use d2_mod::{
    AtomicOpcodeMask, ModManager, ModNetSender, ModNetTarget, ModWorldBridge, OpcodeMask,
    PacketDirection, PacketVerdict, WorldUnitSnapshot,
};

use crate::monsters::{CorpsePresentation, MonsterRank, MonsterRegistry};
use crate::world::ClientWorld;

// ---------------------------------------------------------------------------
// 1. Zero-overhead 256-bit lock-free opcode masks & decoded packet interception
// ---------------------------------------------------------------------------

/// Result of running on-demand decoded S2C packet hooks on a received server frame.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum InterceptedPacket {
    /// Process the original S2C bytes unchanged.
    Allow,
    /// Suppress/drop the S2C frame completely.
    Block,
    /// Replace the S2C frame with newly encoded bytes from the mutated structured packet.
    Modify(Vec<u8>),
}

/// Result of running on-demand decoded C2S packet hooks on an outbound typed [`ClientMessage`].
#[derive(Clone, Debug, PartialEq)]
pub enum InterceptedClientMessage {
    /// Send the original C2S message unchanged.
    Allow,
    /// Suppress/drop the C2S message without writing to the socket.
    Block,
    /// Send the mutated [`ClientMessage`] returned by active mod packet hooks.
    Modify(ClientMessage),
}

/// Process-wide lock-free 256-bit masks for ~1 ns on-demand client packet hook checks.
static C2S_PACKET_MASK: AtomicOpcodeMask = AtomicOpcodeMask::new();
static S2C_PACKET_MASK: AtomicOpcodeMask = AtomicOpcodeMask::new();

/// Fast-path check (~1 ns relaxed atomic bit test) whether any active client mod hooks C2S `opcode`.
#[inline]
pub fn has_c2s_packet_hook(opcode: u8) -> bool {
    C2S_PACKET_MASK.contains(opcode)
}

/// Fast-path check (~1 ns relaxed atomic bit test) whether any active client mod hooks S2C `opcode`.
#[inline]
pub fn has_s2c_packet_hook(opcode: u8) -> bool {
    S2C_PACKET_MASK.contains(opcode)
}

/// Returns `true` if any C2S opcode bit is currently subscribed.
#[inline]
pub fn has_any_c2s_packet_hooks() -> bool {
    !C2S_PACKET_MASK.is_empty()
}

/// Returns `true` if any S2C opcode bit is currently subscribed.
#[inline]
pub fn has_any_s2c_packet_hooks() -> bool {
    !S2C_PACKET_MASK.is_empty()
}

/// Publishes the combined C2S and S2C 256-bit opcode masks from the active [`ModManager`].
pub fn store_packet_masks(c2s: OpcodeMask, s2c: OpcodeMask) {
    C2S_PACKET_MASK.store(c2s);
    S2C_PACKET_MASK.store(s2c);
}

/// Clears both process-wide 256-bit packet hook masks.
pub fn clear_packet_masks() {
    C2S_PACKET_MASK.store(OpcodeMask::EMPTY);
    S2C_PACKET_MASK.store(OpcodeMask::EMPTY);
}

/// On-demand S2C decoded packet hook against the process-wide client [`ModManager`].
///
/// Short-circuits in ~1 ns with zero allocations when `frame[0]` is not subscribed.
#[inline]
pub fn intercept_s2c_frame(peer_id: u32, frame: &[u8]) -> InterceptedPacket {
    let Some(&opcode) = frame.first() else {
        return InterceptedPacket::Allow;
    };
    if !has_s2c_packet_hook(opcode) {
        return InterceptedPacket::Allow;
    }
    intercept_s2c_frame_slow(peer_id, opcode, frame)
}

#[cold]
fn intercept_s2c_frame_slow(peer_id: u32, opcode: u8, frame: &[u8]) -> InterceptedPacket {
    let Ok((decoded_op, mut json)) = mod_packets::decode_s2c_frame_to_json(frame) else {
        return InterceptedPacket::Allow;
    };
    debug_assert_eq!(decoded_op, opcode);
    let verdict =
        crate::mods::dispatch_packet_hook(PacketDirection::S2C, peer_id, opcode, &mut json);
    finalize_s2c_verdict(opcode, verdict, &json)
}

/// Isolated-manager variant of [`intercept_s2c_frame`] for deterministic tests.
#[inline]
pub fn intercept_s2c_frame_with(
    manager: &mut ModManager,
    mask: &AtomicOpcodeMask,
    peer_id: u32,
    frame: &[u8],
) -> InterceptedPacket {
    let Some(&opcode) = frame.first() else {
        return InterceptedPacket::Allow;
    };
    if !mask.contains(opcode) {
        return InterceptedPacket::Allow;
    }
    let Ok((decoded_op, mut json)) = mod_packets::decode_s2c_frame_to_json(frame) else {
        return InterceptedPacket::Allow;
    };
    debug_assert_eq!(decoded_op, opcode);
    let verdict = manager.dispatch_packet(PacketDirection::S2C, peer_id, opcode, &mut json);
    finalize_s2c_verdict(opcode, verdict, &json)
}

fn finalize_s2c_verdict(
    opcode: u8,
    verdict: PacketVerdict,
    json: &serde_json::Value,
) -> InterceptedPacket {
    match verdict {
        PacketVerdict::Allow => InterceptedPacket::Allow,
        PacketVerdict::Block => InterceptedPacket::Block,
        PacketVerdict::Modify => match mod_packets::encode_s2c_bytes_from_json(json) {
            Ok((_, bytes)) => InterceptedPacket::Modify(bytes),
            Err(err) => {
                eprintln!(
                    "d2r-client mod-packets: invalid modified S2C 0x{opcode:02X} JSON ({err}); keeping original"
                );
                InterceptedPacket::Allow
            }
        },
    }
}

/// On-demand C2S decoded packet hook for a typed [`ClientMessage`] against the process-wide
/// client [`ModManager`].
///
/// Short-circuits in ~1 ns with zero allocations when `message.opcode()` is not subscribed.
#[inline]
pub fn intercept_c2s_message(peer_id: u32, message: &ClientMessage) -> InterceptedClientMessage {
    let opcode = message.opcode();
    if !has_c2s_packet_hook(opcode) {
        return InterceptedClientMessage::Allow;
    }
    intercept_c2s_message_slow(peer_id, opcode, message)
}

#[cold]
fn intercept_c2s_message_slow(
    peer_id: u32,
    opcode: u8,
    message: &ClientMessage,
) -> InterceptedClientMessage {
    let Ok(mut json) = mod_packets::encode_c2s_json(message) else {
        return InterceptedClientMessage::Allow;
    };
    let verdict =
        crate::mods::dispatch_packet_hook(PacketDirection::C2S, peer_id, opcode, &mut json);
    finalize_c2s_verdict(opcode, verdict, &json)
}

/// Isolated-manager variant of [`intercept_c2s_message`] for deterministic tests.
#[inline]
pub fn intercept_c2s_message_with(
    manager: &mut ModManager,
    mask: &AtomicOpcodeMask,
    peer_id: u32,
    message: &ClientMessage,
) -> InterceptedClientMessage {
    let opcode = message.opcode();
    if !mask.contains(opcode) {
        return InterceptedClientMessage::Allow;
    }
    let Ok(mut json) = mod_packets::encode_c2s_json(message) else {
        return InterceptedClientMessage::Allow;
    };
    let verdict = manager.dispatch_packet(PacketDirection::C2S, peer_id, opcode, &mut json);
    finalize_c2s_verdict(opcode, verdict, &json)
}

fn finalize_c2s_verdict(
    opcode: u8,
    verdict: PacketVerdict,
    json: &serde_json::Value,
) -> InterceptedClientMessage {
    match verdict {
        PacketVerdict::Allow => InterceptedClientMessage::Allow,
        PacketVerdict::Block => InterceptedClientMessage::Block,
        PacketVerdict::Modify => match mod_packets::decode_c2s_json(json) {
            Ok(mutated) => {
                if d2_gs::d2gs::CLIENT_NEVER_SEND.contains(&mutated.opcode()) {
                    eprintln!(
                        "d2r-client mod-packets: modified C2S 0x{opcode:02X} produced forbidden opcode 0x{:02X}; keeping original",
                        mutated.opcode()
                    );
                    InterceptedClientMessage::Allow
                } else {
                    InterceptedClientMessage::Modify(mutated)
                }
            }
            Err(err) => {
                eprintln!(
                    "d2r-client mod-packets: invalid modified C2S 0x{opcode:02X} JSON ({err}); keeping original"
                );
                InterceptedClientMessage::Allow
            }
        },
    }
}

/// Sends a typed [`ClientMessage`] through the lock-free C2S packet hook gate.
///
/// Returns `Ok(true)` if a packet was written to `session`, or `Ok(false)` if a mod returned
/// [`PacketVerdict::Block`].
#[inline]
pub fn send_c2s_message_hooked(
    session: &mut Session,
    peer_id: u32,
    message: &ClientMessage,
) -> io::Result<bool> {
    match intercept_c2s_message(peer_id, message) {
        InterceptedClientMessage::Allow => session.send_message(message).map(|()| true),
        InterceptedClientMessage::Block => Ok(false),
        InterceptedClientMessage::Modify(mutated) => session.send_message(&mutated).map(|()| true),
    }
}

/// Sends a [`MoveCommand`] through the lock-free C2S packet hook gate.
///
/// Unsubscribed movement opcodes hit a single relaxed atomic bit test and go straight to
/// [`Session::send_move`] with zero allocations.
#[inline]
pub fn send_move_hooked(
    session: &mut Session,
    peer_id: u32,
    command: &MoveCommand,
) -> io::Result<bool> {
    if !has_c2s_packet_hook(command.opcode()) {
        return session.send_move(command).map(|()| true);
    }
    let wrapped = ClientMessage::Move(*command);
    match intercept_c2s_message_slow(peer_id, command.opcode(), &wrapped) {
        InterceptedClientMessage::Allow => session.send_move(command).map(|()| true),
        InterceptedClientMessage::Block => Ok(false),
        InterceptedClientMessage::Modify(mutated) => session.send_message(&mutated).map(|()| true),
    }
}

/// Sends a [`CastCommand`] through the lock-free C2S packet hook gate.
///
/// Unsubscribed cast opcodes hit a single relaxed atomic bit test and go straight to
/// [`Session::send_cast`] with zero allocations.
#[inline]
pub fn send_cast_hooked(
    session: &mut Session,
    peer_id: u32,
    command: &CastCommand,
) -> io::Result<bool> {
    if !has_c2s_packet_hook(command.opcode()) {
        return session.send_cast(command).map(|()| true);
    }
    let wrapped = ClientMessage::Cast(*command);
    match intercept_c2s_message_slow(peer_id, command.opcode(), &wrapped) {
        InterceptedClientMessage::Allow => session.send_cast(command).map(|()| true),
        InterceptedClientMessage::Block => Ok(false),
        InterceptedClientMessage::Modify(mutated) => session.send_message(&mutated).map(|()| true),
    }
}

// ---------------------------------------------------------------------------
// 2. Native C2S 0xE8 difficulty scaling routing vs 1.14d chat fallback
// ---------------------------------------------------------------------------

/// Wire route selected for a player difficulty-scaling request (`/players 1..8` or automatic).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DifficultyScalingRoute {
    /// Native D2R C2S `0xE8` packet (`Session::send_difficulty_scaling`).
    NativePacket(Option<u8>),
    /// Legacy 1.14d fallback via C2S `0x15` `/players ...` chat command.
    LegacyChat,
}

/// Selects native C2S `0xE8` when `CAP_DIFFICULTY_SCALING` is negotiated on the active D2R
/// profile, or legacy C2S `0x15` `/players` chat on 1.14d servers.
#[inline]
pub fn route_difficulty_scaling(
    profile: Option<Profile>,
    custom: Option<u8>,
) -> DifficultyScalingRoute {
    if profile.is_some_and(|p| p.supports(CAP_DIFFICULTY_SCALING)) {
        DifficultyScalingRoute::NativePacket(custom)
    } else {
        DifficultyScalingRoute::LegacyChat
    }
}

// ---------------------------------------------------------------------------
// 3. Client 0xEC corpse transport codec & state bridge (`ragdoll-physics`)
// ---------------------------------------------------------------------------

/// Mod identifier owning the dynamic `0xEC` corpse transport channel.
pub const RAGDOLL_MOD_ID: &str = "ragdoll-physics";

/// S2C sub-opcode `0x01`: `[0x01][unit_id: u32 LE][impulse_kind: u8][flight_ticks: u16 LE]`.
pub const SUB_OP_CORPSE_AIRBORNE: u8 = 0x01;
/// S2C sub-opcode `0x02`: `[0x02][unit_id: u32 LE][x: i32 LE][y: i32 LE]`.
pub const SUB_OP_CORPSE_LANDED: u8 = 0x02;
/// C2S sub-opcode `0x03`: `[0x03][unit_id: u32 LE][target_x: i32 LE][target_y: i32 LE][flight_ticks: u16 LE]`.
pub const SUB_OP_REQUEST_CORPSE_TRANSPORT: u8 = 0x03;

/// Maximum client-requested flight duration (ticks) accepted by the server companion.
pub const MAX_CLIENT_FLIGHT_TICKS: u16 = 75;

const MAX_PENDING_CORPSE_EVENTS: usize = 512;

/// Impulse category carried by `0x01 CorpseAirborne`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum CorpseImpulseKind {
    Whirlwind = 1,
    Tornado = 2,
    Blast = 3,
}

impl CorpseImpulseKind {
    pub const fn from_wire(raw: u8) -> Option<Self> {
        match raw {
            1 => Some(Self::Whirlwind),
            2 => Some(Self::Tornado),
            3 => Some(Self::Blast),
            _ => None,
        }
    }

    pub const fn to_wire(self) -> u8 {
        self as u8
    }
}

/// Decoded S2C `0x01 CorpseAirborne` payload.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CorpseAirborneEvent {
    pub unit_id: u32,
    pub impulse_kind: CorpseImpulseKind,
    pub flight_ticks: u16,
}

/// Decoded S2C `0x02 CorpseLanded` payload.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CorpseLandedEvent {
    pub unit_id: u32,
    pub x: i32,
    pub y: i32,
}

/// Outbound C2S `0x03 RequestCorpseTransport` payload.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RequestCorpseTransport {
    pub unit_id: u32,
    pub target_x: i32,
    pub target_y: i32,
    pub flight_ticks: u16,
}

/// Decoded S2C message on the `ragdoll-physics` dynamic `0xEC` channel.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CorpseTransportS2c {
    Airborne(CorpseAirborneEvent),
    Landed(CorpseLandedEvent),
}

/// Encodes `0x01 CorpseAirborne` into its 8-byte wire payload.
pub fn encode_corpse_airborne(ev: CorpseAirborneEvent) -> [u8; 8] {
    let mut out = [0u8; 8];
    out[0] = SUB_OP_CORPSE_AIRBORNE;
    out[1..5].copy_from_slice(&ev.unit_id.to_le_bytes());
    out[5] = ev.impulse_kind.to_wire();
    out[6..8].copy_from_slice(&ev.flight_ticks.to_le_bytes());
    out
}

/// Encodes `0x02 CorpseLanded` into its 13-byte wire payload.
pub fn encode_corpse_landed(ev: CorpseLandedEvent) -> [u8; 13] {
    let mut out = [0u8; 13];
    out[0] = SUB_OP_CORPSE_LANDED;
    out[1..5].copy_from_slice(&ev.unit_id.to_le_bytes());
    out[5..9].copy_from_slice(&ev.x.to_le_bytes());
    out[9..13].copy_from_slice(&ev.y.to_le_bytes());
    out
}

/// Encodes `0x03 RequestCorpseTransport` into its 15-byte wire payload.
pub fn encode_request_corpse_transport(req: RequestCorpseTransport) -> [u8; 15] {
    let mut out = [0u8; 15];
    out[0] = SUB_OP_REQUEST_CORPSE_TRANSPORT;
    out[1..5].copy_from_slice(&req.unit_id.to_le_bytes());
    out[5..9].copy_from_slice(&req.target_x.to_le_bytes());
    out[9..13].copy_from_slice(&req.target_y.to_le_bytes());
    out[13..15].copy_from_slice(&req.flight_ticks.to_le_bytes());
    out
}

/// Decodes a `ragdoll-physics` S2C `0xEC` payload (`0x01 CorpseAirborne` or `0x02 CorpseLanded`).
pub fn decode_corpse_transport_s2c(payload: &[u8]) -> Result<CorpseTransportS2c, String> {
    let Some(&sub_op) = payload.first() else {
        return Err("empty ragdoll-physics 0xEC payload".to_owned());
    };
    match sub_op {
        SUB_OP_CORPSE_AIRBORNE => {
            if payload.len() != 8 {
                return Err(format!(
                    "CorpseAirborne (0x01) expects 8 bytes, got {}",
                    payload.len()
                ));
            }
            let unit_id = u32::from_le_bytes([payload[1], payload[2], payload[3], payload[4]]);
            let impulse_kind = CorpseImpulseKind::from_wire(payload[5])
                .ok_or_else(|| format!("unknown CorpseAirborne impulse_kind {}", payload[5]))?;
            let flight_ticks = u16::from_le_bytes([payload[6], payload[7]]);
            Ok(CorpseTransportS2c::Airborne(CorpseAirborneEvent {
                unit_id,
                impulse_kind,
                flight_ticks,
            }))
        }
        SUB_OP_CORPSE_LANDED => {
            if payload.len() != 13 {
                return Err(format!(
                    "CorpseLanded (0x02) expects 13 bytes, got {}",
                    payload.len()
                ));
            }
            let unit_id = u32::from_le_bytes([payload[1], payload[2], payload[3], payload[4]]);
            let x = i32::from_le_bytes([payload[5], payload[6], payload[7], payload[8]]);
            let y = i32::from_le_bytes([payload[9], payload[10], payload[11], payload[12]]);
            Ok(CorpseTransportS2c::Landed(CorpseLandedEvent {
                unit_id,
                x,
                y,
            }))
        }
        other => Err(format!(
            "unknown ragdoll-physics S2C sub-opcode 0x{other:02X}"
        )),
    }
}

/// Decodes a `0x03 RequestCorpseTransport` C2S payload.
pub fn decode_request_corpse_transport(payload: &[u8]) -> Result<RequestCorpseTransport, String> {
    if payload.len() != 15 {
        return Err(format!(
            "RequestCorpseTransport (0x03) expects 15 bytes, got {}",
            payload.len()
        ));
    }
    if payload[0] != SUB_OP_REQUEST_CORPSE_TRANSPORT {
        return Err(format!(
            "expected RequestCorpseTransport sub-opcode 0x03, got 0x{:02X}",
            payload[0]
        ));
    }
    let unit_id = u32::from_le_bytes([payload[1], payload[2], payload[3], payload[4]]);
    let target_x = i32::from_le_bytes([payload[5], payload[6], payload[7], payload[8]]);
    let target_y = i32::from_le_bytes([payload[9], payload[10], payload[11], payload[12]]);
    let flight_ticks = u16::from_le_bytes([payload[13], payload[14]]);
    Ok(RequestCorpseTransport {
        unit_id,
        target_x,
        target_y,
        flight_ticks,
    })
}

#[derive(Clone, Copy, Debug)]
struct AirborneRecord {
    event: CorpseAirborneEvent,
    /// Pre-airborne `CorpsePresentation::no_select` state, restored on landing so server
    /// `corpse_noselect` / `redeemed` flags are never cleared by ragdoll landing.
    saved_no_select: bool,
}

#[derive(Default)]
struct CorpseTransportInner {
    airborne: HashMap<u32, AirborneRecord>,
    pending_events: VecDeque<CorpseTransportS2c>,
}

/// Session-scoped client corpse transport store tracking airborne corpses, suppressing hover/click
/// while in flight, updating client corpse coordinates on landing, and publishing events for
/// `RagdollWorld` convergence.
pub struct ClientCorpseTransportStore {
    has_airborne: AtomicBool,
    revision: AtomicU64,
    inner: Mutex<CorpseTransportInner>,
}

impl Default for ClientCorpseTransportStore {
    fn default() -> Self {
        Self::new()
    }
}

impl ClientCorpseTransportStore {
    pub fn new() -> Self {
        Self {
            has_airborne: AtomicBool::new(false),
            revision: AtomicU64::new(0),
            inner: Mutex::new(CorpseTransportInner {
                airborne: HashMap::new(),
                pending_events: VecDeque::new(),
            }),
        }
    }

    /// Monotonic revision bumped whenever airborne membership or landing state changes.
    #[inline]
    pub fn revision(&self) -> u64 {
        self.revision.load(Ordering::Acquire)
    }

    /// Lock-free fast check: returns `false` immediately when no corpses are airborne.
    #[inline]
    pub fn has_any_airborne(&self) -> bool {
        self.has_airborne.load(Ordering::Relaxed)
    }

    /// Returns `true` if `unit_id` is currently marked airborne by S2C `0x01 CorpseAirborne`.
    #[inline]
    pub fn is_airborne(&self, unit_id: u32) -> bool {
        if !self.has_any_airborne() {
            return false;
        }
        self.inner
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .airborne
            .contains_key(&unit_id)
    }

    /// Returns the active [`CorpseAirborneEvent`] for `unit_id`, if currently airborne.
    pub fn airborne_event(&self, unit_id: u32) -> Option<CorpseAirborneEvent> {
        if !self.has_any_airborne() {
            return None;
        }
        self.inner
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .airborne
            .get(&unit_id)
            .map(|rec| rec.event)
    }

    /// Number of currently airborne corpses.
    pub fn airborne_count(&self) -> usize {
        if !self.has_any_airborne() {
            return 0;
        }
        self.inner
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .airborne
            .len()
    }

    /// Applies one decoded S2C corpse transport event to `world` and records it for consumers.
    pub fn apply_s2c(&self, world: &mut ClientWorld, event: CorpseTransportS2c) {
        match event {
            CorpseTransportS2c::Airborne(ev) => {
                let unit_id = ServerUnitId(ev.unit_id);
                let unit_info = world
                    .monsters
                    .get(unit_id)
                    .filter(|u| !u.alive())
                    .map(|u| (u.spawn, u.corpse_presentation));
                {
                    let mut st = self.inner.lock().unwrap_or_else(|e| e.into_inner());
                    let saved_no_select = st
                        .airborne
                        .get(&ev.unit_id)
                        .map(|existing| existing.saved_no_select)
                        .unwrap_or_else(|| unit_info.is_some_and(|(_, p)| p.no_select));
                    st.airborne.insert(
                        ev.unit_id,
                        AirborneRecord {
                            event: ev,
                            saved_no_select,
                        },
                    );
                    push_bounded_event(&mut st.pending_events, event);
                    self.has_airborne.store(true, Ordering::Release);
                }
                if let Some((spawn, pres)) = unit_info {
                    world.monsters.apply_corpse_presentation(
                        unit_id,
                        spawn,
                        CorpsePresentation {
                            hidden: pres.hidden,
                            no_select: true,
                        },
                    );
                }
                self.revision.fetch_add(1, Ordering::Release);
                emit_corpse_transport_hook(event);
            }
            CorpseTransportS2c::Landed(ev) => {
                let saved_no_select = {
                    let mut st = self.inner.lock().unwrap_or_else(|e| e.into_inner());
                    let prev = st
                        .airborne
                        .remove(&ev.unit_id)
                        .map_or(false, |rec| rec.saved_no_select);
                    self.has_airborne
                        .store(!st.airborne.is_empty(), Ordering::Release);
                    push_bounded_event(&mut st.pending_events, event);
                    prev
                };
                let unit_id = ServerUnitId(ev.unit_id);
                let dead_unit = world
                    .monsters
                    .get(unit_id)
                    .filter(|u| !u.alive())
                    .map(|u| (u.spawn, u.corpse_presentation));
                if let Some((spawn, pres)) = dead_unit {
                    let landed_pos = Position {
                        x: ev.x.clamp(0, i32::from(u16::MAX)) as u16,
                        y: ev.y.clamp(0, i32::from(u16::MAX)) as u16,
                    };
                    world.monsters.apply_position(unit_id, landed_pos);
                    world.monsters.apply_corpse_presentation(
                        unit_id,
                        spawn,
                        CorpsePresentation {
                            hidden: pres.hidden,
                            no_select: saved_no_select,
                        },
                    );
                }
                self.revision.fetch_add(1, Ordering::Release);
                emit_corpse_transport_hook(event);
            }
        }
    }

    /// Decodes a raw `ragdoll-physics` S2C `0xEC` payload and applies it to `world`.
    pub fn handle_s2c_payload(
        &self,
        world: &mut ClientWorld,
        payload: &[u8],
    ) -> Result<CorpseTransportS2c, String> {
        let event = decode_corpse_transport_s2c(payload)?;
        self.apply_s2c(world, event);
        Ok(event)
    }

    /// Drains all buffered [`CorpseTransportS2c`] events in FIFO order so `RagdollWorld` can
    /// apply airborne impulses and smoothly converge onto authoritative landed coordinates.
    pub fn drain_events(&self) -> Vec<CorpseTransportS2c> {
        let mut st = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        st.pending_events.drain(..).collect()
    }

    /// Removes `unit_id` from the airborne table (e.g. on `0x0A` removal or live respawn).
    #[inline]
    pub fn prune_unit(&self, unit_id: u32) {
        if !self.has_any_airborne() {
            return;
        }
        let mut st = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if st.airborne.remove(&unit_id).is_some() {
            self.has_airborne
                .store(!st.airborne.is_empty(), Ordering::Release);
            self.revision.fetch_add(1, Ordering::Release);
        }
    }

    /// Clears all airborne state and pending events (called on act change or session teardown).
    pub fn clear(&self) {
        let mut st = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if !st.airborne.is_empty() || !st.pending_events.is_empty() {
            st.airborne.clear();
            st.pending_events.clear();
            self.has_airborne.store(false, Ordering::Release);
            self.revision.fetch_add(1, Ordering::Release);
        }
    }
}

fn push_bounded_event(queue: &mut VecDeque<CorpseTransportS2c>, event: CorpseTransportS2c) {
    if queue.len() >= MAX_PENDING_CORPSE_EVENTS {
        queue.pop_front();
    }
    queue.push_back(event);
}

fn emit_corpse_transport_hook(event: CorpseTransportS2c) {
    if !d2_mod::has_global_hooks() {
        return;
    }
    let hooks = d2_mod::global_hooks();
    match event {
        CorpseTransportS2c::Airborne(ev) => {
            const HOOK_ID: &str = "mod:ragdoll-physics.corpse_airborne";
            if hooks.has_hooks(HOOK_ID) {
                let mut payload = serde_json::json!({
                    "unit_id": ev.unit_id,
                    "impulse_kind": ev.impulse_kind.to_wire(),
                    "flight_ticks": ev.flight_ticks,
                });
                let report = hooks.dispatch_json(HOOK_ID, &mut payload);
                crate::mods::record_dispatch_errors(&report);
            }
        }
        CorpseTransportS2c::Landed(ev) => {
            const HOOK_ID: &str = "mod:ragdoll-physics.corpse_landed";
            if hooks.has_hooks(HOOK_ID) {
                let mut payload = serde_json::json!({
                    "unit_id": ev.unit_id,
                    "x": ev.x,
                    "y": ev.y,
                });
                let report = hooks.dispatch_json(HOOK_ID, &mut payload);
                crate::mods::record_dispatch_errors(&report);
            }
        }
    }
}

/// Sends a C2S `0x03 RequestCorpseTransport` message on `sender`'s negotiated `ragdoll-physics`
/// `0xEC` channel.
pub fn request_corpse_transport_on(
    sender: &dyn ModNetSender,
    mut req: RequestCorpseTransport,
) -> Result<(), String> {
    let channel_id = sender
        .channel_for_mod(RAGDOLL_MOD_ID)
        .ok_or_else(|| format!("'{RAGDOLL_MOD_ID}' channel is not assigned in this session"))?;
    req.flight_ticks = req.flight_ticks.min(MAX_CLIENT_FLIGHT_TICKS);
    let payload = encode_request_corpse_transport(req);
    sender.send_mod_message(ModNetTarget::Server, channel_id, &payload)
}

/// Sends a C2S `0x03 RequestCorpseTransport` message via the process-wide [`crate::play::mod_net::global_sender`].
pub fn request_corpse_transport(req: RequestCorpseTransport) -> Result<(), String> {
    let sender = crate::play::mod_net::global_sender();
    request_corpse_transport_on(sender.as_ref(), req)
}

static GLOBAL_CORPSE_TRANSPORT: OnceLock<Arc<ClientCorpseTransportStore>> = OnceLock::new();

/// Process-wide client corpse transport store bound to the active game session.
pub fn global_corpse_transport() -> Arc<ClientCorpseTransportStore> {
    Arc::clone(GLOBAL_CORPSE_TRANSPORT.get_or_init(|| Arc::new(ClientCorpseTransportStore::new())))
}

/// Handles one inbound `ragdoll-physics` S2C `0xEC` payload on the process-wide store.
pub fn handle_ragdoll_s2c_payload(world: &mut ClientWorld, payload: &[u8]) {
    if let Err(err) = global_corpse_transport().handle_s2c_payload(world, payload) {
        eprintln!("d2r-client mod-net: invalid ragdoll-physics S2C payload: {err}");
    }
}

/// Drains buffered `CorpseAirborne` / `CorpseLanded` events from the process-wide store.
pub fn drain_corpse_transport_events() -> Vec<CorpseTransportS2c> {
    global_corpse_transport().drain_events()
}

/// Returns `true` if `unit_id` is currently airborne in the active client session
/// (either tracked by S2C `0x01 CorpseAirborne` or currently in flight inside `RagdollWorld`).
#[inline]
pub fn is_corpse_airborne(unit_id: u32) -> bool {
    global_corpse_transport().is_airborne(unit_id)
        || crate::mods::ragdoll_physics::is_corpse_airborne(u64::from(unit_id))
}

/// Keeps airborne corpse tracking aligned with world lifecycle events (`ActLoaded`, monster removal,
/// and live monster respawns). Fast-paths when no corpses are airborne.
#[inline]
pub fn observe_world_event(event: &WorldEvent) {
    let store = global_corpse_transport();
    match event {
        WorldEvent::ActLoaded { .. } | WorldEvent::UnloadComplete => {
            store.clear();
            global_world_bridge().clear();
        }
        WorldEvent::Monster(MonsterPacket::Removed { unit })
            if unit.unit_type == UNIT_MONSTER && store.has_any_airborne() =>
        {
            store.prune_unit(unit.id.0);
        }
        WorldEvent::Monster(MonsterPacket::Assign(assign))
            if assign.mode() != mode::DEAD
                && assign.mode() != mode::DEATH
                && store.has_any_airborne() =>
        {
            store.prune_unit(assign.id.0);
        }
        _ => {}
    }
}

// ---------------------------------------------------------------------------
// 4. Client-side ModWorldBridge snapshot provider
// ---------------------------------------------------------------------------

fn monster_rarity_code(rank: Option<MonsterRank>) -> u8 {
    match rank {
        Some(MonsterRank::Normal) | None => 0,
        Some(MonsterRank::Champion) => 1,
        Some(MonsterRank::Unique) => 2,
        Some(MonsterRank::SuperUnique) => 3,
        Some(MonsterRank::Minion) => 4,
    }
}

/// Builds a deterministic `Vec<WorldUnitSnapshot>` (sorted by `unit_id`) from the client's
/// live [`MonsterRegistry`] and [`ClientCorpseTransportStore`].
pub fn snapshot_monsters_and_corpses(
    monsters: &MonsterRegistry,
    transport: &ClientCorpseTransportStore,
) -> Vec<WorldUnitSnapshot> {
    let mut out: Vec<WorldUnitSnapshot> = monsters
        .units()
        .map(|u| {
            let alive = u.alive();
            let is_corpse = u.mode == mode::DEAD;
            WorldUnitSnapshot {
                unit_id: u.id.0,
                class_id: u.class.class.0,
                x: i32::from(u.position.x),
                y: i32::from(u.position.y),
                hp: if alive { i32::from(u.life.0) } else { 0 },
                alive,
                is_corpse,
                airborne: is_corpse && transport.is_airborne(u.id.0),
                rarity: monster_rarity_code(u.rank()),
            }
        })
        .collect();
    out.sort_by_key(|u| u.unit_id);
    out
}

/// Thread-safe client-side [`ModWorldBridge`] snapshot provider exposing live monsters and corpses
/// (including `airborne` state) to client mods via `query_monsters_and_corpses`.
pub struct ClientModWorldBridge {
    transport: Arc<ClientCorpseTransportStore>,
    snapshot: RwLock<Vec<WorldUnitSnapshot>>,
    last_monster_rev: AtomicU64,
    last_transport_rev: AtomicU64,
    initialized: AtomicBool,
}

impl ClientModWorldBridge {
    pub fn new(transport: Arc<ClientCorpseTransportStore>) -> Self {
        Self {
            transport,
            snapshot: RwLock::new(Vec::new()),
            last_monster_rev: AtomicU64::new(0),
            last_transport_rev: AtomicU64::new(0),
            initialized: AtomicBool::new(false),
        }
    }

    /// Refreshes the cached snapshot from `monsters` only when either the monster registry revision
    /// or the corpse transport revision has advanced.
    pub fn update_from_monsters(&self, monsters: &MonsterRegistry) {
        let m_rev = monsters.revision();
        let t_rev = self.transport.revision();
        if self.initialized.load(Ordering::Acquire)
            && self.last_monster_rev.load(Ordering::Relaxed) == m_rev
            && self.last_transport_rev.load(Ordering::Relaxed) == t_rev
        {
            return;
        }
        let next = snapshot_monsters_and_corpses(monsters, &self.transport);
        *self.snapshot.write().unwrap_or_else(|e| e.into_inner()) = next;
        self.last_monster_rev.store(m_rev, Ordering::Relaxed);
        self.last_transport_rev.store(t_rev, Ordering::Relaxed);
        self.initialized.store(true, Ordering::Release);
    }

    /// Clears the cached snapshot on act change or session teardown.
    pub fn clear(&self) {
        if !self.initialized.load(Ordering::Acquire) {
            return;
        }
        self.snapshot
            .write()
            .unwrap_or_else(|e| e.into_inner())
            .clear();
        self.initialized.store(false, Ordering::Release);
    }
}

impl ModWorldBridge for ClientModWorldBridge {
    fn query_monsters_and_corpses(&self) -> Result<Vec<WorldUnitSnapshot>, String> {
        Ok(self
            .snapshot
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone())
    }

    fn set_corpse_airborne(&self, _unit_id: u32, _airborne: bool) -> Result<bool, String> {
        Err(
            "client ModWorldBridge is read-only; corpse airborne state is server-authoritative"
                .to_owned(),
        )
    }

    fn land_corpse(
        &self,
        _unit_id: u32,
        _target_x: i32,
        _target_y: i32,
    ) -> Result<Option<(i32, i32)>, String> {
        Err(
            "client ModWorldBridge is read-only; send 0x03 RequestCorpseTransport to the server"
                .to_owned(),
        )
    }
}

static GLOBAL_WORLD_BRIDGE: OnceLock<Arc<ClientModWorldBridge>> = OnceLock::new();

/// Process-wide client [`ClientModWorldBridge`] installed on [`ModManager`].
pub fn global_world_bridge() -> Arc<ClientModWorldBridge> {
    Arc::clone(
        GLOBAL_WORLD_BRIDGE
            .get_or_init(|| Arc::new(ClientModWorldBridge::new(global_corpse_transport()))),
    )
}

/// Refreshes the process-wide client [`ModWorldBridge`] snapshot when active mods are present.
///
/// Unmodded sessions skip immediately with zero locks or allocations.
#[inline]
pub fn sync_world_snapshot(monsters: &MonsterRegistry) {
    if !crate::mods::has_active_mods() && !global_corpse_transport().has_any_airborne() {
        return;
    }
    global_world_bridge().update_from_monsters(monsters);
}

/// Clears session-scoped corpse transport state and cached world bridge snapshots on disconnect.
pub fn clear_session_bridge_state() {
    global_corpse_transport().clear();
    global_world_bridge().clear();
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Read;
    use std::net::TcpListener;
    use std::sync::atomic::AtomicUsize;
    use std::thread;
    use std::time::Duration;

    use d2_gs::d2gs_messages::ServerMessage;
    use d2_gs::d2r::{
        ALL_CAPABILITIES, REQUIRED_CAPABILITIES, decode_difficulty_scaling_request,
        negotiate_server,
    };
    use d2_gs::monsters::{Life128, MonsterAssign, MonsterClassId, MonsterPacket};
    use d2_gs::skill_casts::CastPacket;
    use d2_mod::{HookRegistry, ModContext, ModPlugin, ModResult, PluginMetadata};

    use crate::play::mod_net::{ClientModNetSender, ModNetSessionGuard};
    use crate::wire::Wire;
    use crate::wire::chat_input::PlayersScaling;

    struct PacketHookTestPlugin {
        id: &'static str,
        c2s_ops: OpcodeMask,
        s2c_ops: OpcodeMask,
        calls: Arc<AtomicUsize>,
        mode: HookBehavior,
    }

    #[derive(Clone, Copy)]
    enum HookBehavior {
        Allow,
        Block,
        ModifyWalkX(u16),
        ModifyHitLife(u8),
    }

    impl ModPlugin for PacketHookTestPlugin {
        fn metadata(&self) -> PluginMetadata {
            PluginMetadata::new(self.id, self.id, "1.0.0")
        }

        fn on_enable(&mut self, _ctx: &mut ModContext) -> ModResult<()> {
            Ok(())
        }

        fn subscribed_c2s_opcodes(&self) -> OpcodeMask {
            self.c2s_ops
        }

        fn subscribed_s2c_opcodes(&self) -> OpcodeMask {
            self.s2c_ops
        }

        fn on_packet(
            &mut self,
            _ctx: &mut ModContext,
            _dir: PacketDirection,
            _peer_id: u32,
            _opcode: u8,
            packet: &mut serde_json::Value,
        ) -> ModResult<PacketVerdict> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            match self.mode {
                HookBehavior::Allow => Ok(PacketVerdict::Allow),
                HookBehavior::Block => Ok(PacketVerdict::Block),
                HookBehavior::ModifyWalkX(new_x) => {
                    packet["Move"]["Walk"]["x"] = serde_json::json!(new_x);
                    Ok(PacketVerdict::Modify)
                }
                HookBehavior::ModifyHitLife(new_life) => {
                    packet["Cast"]["UnitHit"]["life"] = serde_json::json!(new_life);
                    Ok(PacketVerdict::Modify)
                }
            }
        }
    }

    #[test]
    fn atomic_mask_fast_path_bypasses_unsubscribed_opcodes_and_dispatches_allow_block_modify() {
        let hooks = Arc::new(HookRegistry::new());
        let mut manager = ModManager::new(hooks);
        let calls = Arc::new(AtomicUsize::new(0));

        // Subscribe only to C2S 0x01 (Walk) and S2C 0x0C (UnitHit).
        let c2s_ops = OpcodeMask::from_opcodes(&[0x01]);
        let s2c_ops = OpcodeMask::from_opcodes(&[0x0C]);
        manager
            .register_plugin(Box::new(PacketHookTestPlugin {
                id: "walk-mutator",
                c2s_ops,
                s2c_ops,
                calls: Arc::clone(&calls),
                mode: HookBehavior::ModifyWalkX(4444),
            }))
            .unwrap();
        manager.enable_mod("walk-mutator").unwrap();

        let c2s_mask = AtomicOpcodeMask::new();
        let s2c_mask = AtomicOpcodeMask::new();
        c2s_mask.store(manager.c2s_opcode_mask());
        s2c_mask.store(manager.s2c_opcode_mask());

        // 1. Unsubscribed C2S 0x03 (Run) must short-circuit with zero callback invocations.
        let run_msg = ClientMessage::Move(MoveCommand::Run(Position { x: 100, y: 200 }));
        assert_eq!(
            intercept_c2s_message_with(&mut manager, &c2s_mask, 7, &run_msg),
            InterceptedClientMessage::Allow
        );
        assert_eq!(calls.load(Ordering::SeqCst), 0);

        // 2. Subscribed C2S 0x01 (Walk) mutates x -> 4444 via Modify verdict.
        let walk_msg = ClientMessage::Move(MoveCommand::Walk(Position { x: 1234, y: 5678 }));
        let mutated = intercept_c2s_message_with(&mut manager, &c2s_mask, 7, &walk_msg);
        assert_eq!(
            mutated,
            InterceptedClientMessage::Modify(ClientMessage::Move(MoveCommand::Walk(Position {
                x: 4444,
                y: 5678,
            })))
        );
        assert_eq!(calls.load(Ordering::SeqCst), 1);

        // 3. Test Allow, Modify, and Block on S2C 0x0C (UnitHit) plus bypass on unsubscribed S2C.
        manager.disable_mod("walk-mutator").unwrap();
        let hit_frame = ServerMessage::Cast(CastPacket::UnitHit {
            unit_type: 1,
            unit_id: 99,
            message: 0x06,
            hit_class: 1,
            life: 64,
        })
        .encode();

        // Allow plugin
        manager
            .register_plugin(Box::new(PacketHookTestPlugin {
                id: "s2c-allow",
                c2s_ops: OpcodeMask::EMPTY,
                s2c_ops,
                calls: Arc::clone(&calls),
                mode: HookBehavior::Allow,
            }))
            .unwrap();
        manager.enable_mod("s2c-allow").unwrap();
        s2c_mask.store(manager.s2c_opcode_mask());
        assert_eq!(
            intercept_s2c_frame_with(&mut manager, &s2c_mask, 7, &hit_frame),
            InterceptedPacket::Allow
        );
        assert_eq!(calls.load(Ordering::SeqCst), 2);

        // Modify plugin
        manager.disable_mod("s2c-allow").unwrap();
        manager
            .register_plugin(Box::new(PacketHookTestPlugin {
                id: "s2c-modify",
                c2s_ops: OpcodeMask::EMPTY,
                s2c_ops,
                calls: Arc::clone(&calls),
                mode: HookBehavior::ModifyHitLife(19),
            }))
            .unwrap();
        manager.enable_mod("s2c-modify").unwrap();
        s2c_mask.store(manager.s2c_opcode_mask());
        match intercept_s2c_frame_with(&mut manager, &s2c_mask, 7, &hit_frame) {
            InterceptedPacket::Modify(bytes) => {
                let decoded = ServerMessage::decode(&bytes).unwrap();
                assert_eq!(
                    decoded,
                    ServerMessage::Cast(CastPacket::UnitHit {
                        unit_type: 1,
                        unit_id: 99,
                        message: 0x06,
                        hit_class: 1,
                        life: 19,
                    })
                );
            }
            other => panic!("expected Modify, got {other:?}"),
        }

        // Block plugin
        manager.disable_mod("s2c-modify").unwrap();
        manager
            .register_plugin(Box::new(PacketHookTestPlugin {
                id: "s2c-block",
                c2s_ops: OpcodeMask::EMPTY,
                s2c_ops,
                calls: Arc::clone(&calls),
                mode: HookBehavior::Block,
            }))
            .unwrap();
        manager.enable_mod("s2c-block").unwrap();
        s2c_mask.store(manager.s2c_opcode_mask());
        assert_eq!(
            intercept_s2c_frame_with(&mut manager, &s2c_mask, 7, &hit_frame),
            InterceptedPacket::Block
        );

        // Unsubscribed S2C opcode bypasses completely.
        let calls_before = calls.load(Ordering::SeqCst);
        let unsubscribed_s2c = [0x95u8, 0, 0, 0, 0];
        assert_eq!(
            intercept_s2c_frame_with(&mut manager, &s2c_mask, 7, &unsubscribed_s2c),
            InterceptedPacket::Allow
        );
        assert_eq!(calls.load(Ordering::SeqCst), calls_before);
    }

    #[test]
    fn corpse_transport_codec_roundtrips_all_sub_opcodes_and_rejects_malformed() {
        let airborne = CorpseAirborneEvent {
            unit_id: 0x1234_5678,
            impulse_kind: CorpseImpulseKind::Tornado,
            flight_ticks: 22,
        };
        let airborne_bytes = encode_corpse_airborne(airborne);
        assert_eq!(airborne_bytes.len(), 8);
        assert_eq!(airborne_bytes[0], SUB_OP_CORPSE_AIRBORNE);
        assert_eq!(
            decode_corpse_transport_s2c(&airborne_bytes).unwrap(),
            CorpseTransportS2c::Airborne(airborne)
        );

        let landed = CorpseLandedEvent {
            unit_id: 0x9988_7766,
            x: 5124,
            y: 4998,
        };
        let landed_bytes = encode_corpse_landed(landed);
        assert_eq!(landed_bytes.len(), 13);
        assert_eq!(landed_bytes[0], SUB_OP_CORPSE_LANDED);
        assert_eq!(
            decode_corpse_transport_s2c(&landed_bytes).unwrap(),
            CorpseTransportS2c::Landed(landed)
        );

        let req = RequestCorpseTransport {
            unit_id: 42,
            target_x: 5130,
            target_y: 5002,
            flight_ticks: 18,
        };
        let req_bytes = encode_request_corpse_transport(req);
        assert_eq!(req_bytes.len(), 15);
        assert_eq!(req_bytes[0], SUB_OP_REQUEST_CORPSE_TRANSPORT);
        assert_eq!(decode_request_corpse_transport(&req_bytes).unwrap(), req);

        // Malformed payloads are rejected cleanly.
        assert!(decode_corpse_transport_s2c(&[]).is_err());
        assert!(decode_corpse_transport_s2c(&[0x01, 1, 2]).is_err());
        assert!(decode_corpse_transport_s2c(&[0x01, 1, 0, 0, 0, 99, 10, 0]).is_err());
        assert!(decode_corpse_transport_s2c(&[0x02, 1, 0, 0, 0]).is_err());
        assert!(decode_corpse_transport_s2c(&[0x7F, 0, 0]).is_err());
        assert!(decode_request_corpse_transport(&[0x03, 1, 2, 3]).is_err());
        assert!(decode_request_corpse_transport(&[0x02; 15]).is_err());
    }

    fn spawn_monster_in_world(
        world: &mut ClientWorld,
        id: u32,
        class: u16,
        x: u16,
        y: u16,
        action: u8,
        life: u8,
    ) {
        let assign = MonsterAssign {
            id: ServerUnitId(id),
            class: MonsterClassId(class),
            position: Position { x, y },
            life: Life128(life),
            bits: vec![action & 0x0F],
        };
        world.monsters.apply(&MonsterPacket::Assign(assign));
    }

    #[test]
    fn corpse_airborne_suppresses_selection_and_landed_updates_coordinates_and_world_bridge() {
        let mut world = ClientWorld::new("Barbarian");
        // Living monster 10 and dead corpse 20 (mode::DEAD = 12).
        spawn_monster_in_world(&mut world, 10, 1, 5100, 5020, mode::NEUTRAL, 128);
        spawn_monster_in_world(&mut world, 20, 2, 5105, 5025, mode::DEAD, 0);
        // Corpse 30 is already no_select (e.g. redeemed / corpse_noselect) before going airborne.
        spawn_monster_in_world(&mut world, 30, 3, 5108, 5028, mode::DEAD, 0);
        let spawn30 = world.monsters.get(ServerUnitId(30)).unwrap().spawn;
        world.monsters.apply_corpse_presentation(
            ServerUnitId(30),
            spawn30,
            CorpsePresentation {
                hidden: false,
                no_select: true,
            },
        );

        let store = Arc::new(ClientCorpseTransportStore::new());
        let bridge = ClientModWorldBridge::new(Arc::clone(&store));

        assert!(
            world
                .monsters
                .get(ServerUnitId(20))
                .unwrap()
                .corpse_presentation
                .allows_selection()
        );

        // 1. S2C 0x01 CorpseAirborne marks corpse 20 airborne and suppresses hover/click.
        let airborne_payload = encode_corpse_airborne(CorpseAirborneEvent {
            unit_id: 20,
            impulse_kind: CorpseImpulseKind::Whirlwind,
            flight_ticks: 18,
        });
        store
            .handle_s2c_payload(&mut world, &airborne_payload)
            .unwrap();
        assert!(store.is_airborne(20));
        assert!(
            !world
                .monsters
                .get(ServerUnitId(20))
                .unwrap()
                .corpse_presentation
                .allows_selection(),
            "airborne corpse must suppress client hover/click selection"
        );

        // World bridge reports live monsters & corpses with airborne = true on corpse 20.
        bridge.update_from_monsters(&world.monsters);
        let snap = bridge.query_monsters_and_corpses().unwrap();
        assert_eq!(snap.len(), 3);
        let u10 = snap.iter().find(|u| u.unit_id == 10).unwrap();
        assert!(u10.alive && !u10.is_corpse && !u10.airborne && u10.hp == 128);
        let u20 = snap.iter().find(|u| u.unit_id == 20).unwrap();
        assert!(!u20.alive && u20.is_corpse && u20.airborne && u20.x == 5105 && u20.y == 5025);

        // 2. S2C 0x02 CorpseLanded updates local coordinates, clears airborne, restores selection.
        let landed_payload = encode_corpse_landed(CorpseLandedEvent {
            unit_id: 20,
            x: 5112,
            y: 5031,
        });
        store
            .handle_s2c_payload(&mut world, &landed_payload)
            .unwrap();
        assert!(!store.is_airborne(20));
        let corpse20 = world.monsters.get(ServerUnitId(20)).unwrap();
        assert_eq!(corpse20.position, Position { x: 5112, y: 5031 });
        assert!(
            corpse20.corpse_presentation.allows_selection(),
            "landed corpse must restore hover/click selection"
        );

        bridge.update_from_monsters(&world.monsters);
        let snap_after = bridge.query_monsters_and_corpses().unwrap();
        let u20_after = snap_after.iter().find(|u| u.unit_id == 20).unwrap();
        assert!(!u20_after.airborne && u20_after.x == 5112 && u20_after.y == 5031);

        // Events were buffered in arrival order for RagdollWorld convergence.
        let events = store.drain_events();
        assert_eq!(
            events,
            vec![
                CorpseTransportS2c::Airborne(CorpseAirborneEvent {
                    unit_id: 20,
                    impulse_kind: CorpseImpulseKind::Whirlwind,
                    flight_ticks: 18,
                }),
                CorpseTransportS2c::Landed(CorpseLandedEvent {
                    unit_id: 20,
                    x: 5112,
                    y: 5031,
                }),
            ]
        );
        assert!(store.drain_events().is_empty());

        // 3. Pre-existing no_select on corpse 30 is preserved across airborne -> landed.
        store
            .handle_s2c_payload(
                &mut world,
                &encode_corpse_airborne(CorpseAirborneEvent {
                    unit_id: 30,
                    impulse_kind: CorpseImpulseKind::Blast,
                    flight_ticks: 12,
                }),
            )
            .unwrap();
        store
            .handle_s2c_payload(
                &mut world,
                &encode_corpse_landed(CorpseLandedEvent {
                    unit_id: 30,
                    x: 5115,
                    y: 5033,
                }),
            )
            .unwrap();
        let corpse30 = world.monsters.get(ServerUnitId(30)).unwrap();
        assert_eq!(corpse30.position, Position { x: 5115, y: 5033 });
        assert!(
            !corpse30.corpse_presentation.allows_selection(),
            "pre-existing no_select must not be cleared on landing"
        );

        // 4. Outbound 0x03 RequestCorpseTransport routes via ModNetSender on ragdoll-physics channel
        //    and clamps flight_ticks to MAX_CLIENT_FLIGHT_TICKS.
        let hooks = Arc::new(HookRegistry::new());
        let mut manager = ModManager::new(hooks);
        let mut channels = d2_mod::ModChannelMap::new();
        channels.insert_exact(9, RAGDOLL_MOD_ID).unwrap();
        let (_guard, sender) = ModNetSessionGuard::activate_isolated(&mut manager, channels);

        request_corpse_transport_on(
            sender.as_ref(),
            RequestCorpseTransport {
                unit_id: 20,
                target_x: 5120,
                target_y: 5035,
                flight_ticks: 200,
            },
        )
        .unwrap();
        let outbound = sender.drain_outbound();
        assert_eq!(outbound.len(), 1);
        assert_eq!(outbound[0].channel_id, 9);
        let decoded_req = decode_request_corpse_transport(&outbound[0].payload).unwrap();
        assert_eq!(decoded_req.unit_id, 20);
        assert_eq!(decoded_req.target_x, 5120);
        assert_eq!(decoded_req.target_y, 5035);
        assert_eq!(decoded_req.flight_ticks, MAX_CLIENT_FLIGHT_TICKS);

        // Read-only client bridge refuses authoritative server mutations cleanly.
        assert!(bridge.set_corpse_airborne(20, true).is_err());
        assert!(bridge.land_corpse(20, 5120, 5035).is_err());
        let _ = ClientModNetSender::new();
    }

    #[test]
    fn difficulty_scaling_routes_native_e8_when_negotiated_and_chat_on_legacy() {
        let native_with_cap = Profile::new(95032, REQUIRED_CAPABILITIES | CAP_DIFFICULTY_SCALING);
        let native_without_cap = Profile::new(95032, REQUIRED_CAPABILITIES);

        // 1. Legacy 1.14d (profile = None) and profile without CAP_DIFFICULTY_SCALING use chat.
        assert_eq!(
            route_difficulty_scaling(None, PlayersScaling::Custom(8).custom_count()),
            DifficultyScalingRoute::LegacyChat
        );
        assert_eq!(
            route_difficulty_scaling(
                Some(native_without_cap),
                PlayersScaling::Custom(5).custom_count()
            ),
            DifficultyScalingRoute::LegacyChat
        );

        let world = ClientWorld::new("Sorceress");
        let mut wire = Wire::default();
        let chat_cmd = PlayersScaling::Custom(5).wire_chat_command();
        let chat_msg = wire.command(&chat_cmd, &world).unwrap();
        assert_eq!(chat_msg.opcode(), 0x15);

        // 2. Native D2R with CAP_DIFFICULTY_SCALING routes directly to Session::send_difficulty_scaling (0xE8).
        assert_eq!(
            route_difficulty_scaling(
                Some(native_with_cap),
                PlayersScaling::Custom(8).custom_count()
            ),
            DifficultyScalingRoute::NativePacket(Some(8))
        );
        assert_eq!(
            route_difficulty_scaling(Some(native_with_cap), PlayersScaling::Auto.custom_count()),
            DifficultyScalingRoute::NativePacket(None)
        );

        // Loopback Session check verifying exact C2S 0xE8 wire bytes written by Session::send_difficulty_scaling.
        let profile = Profile::new(95032, ALL_CAPABILITIES & !d2_gs::d2r::CAP_MOD_PROTOCOL);
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let server = thread::spawn(move || {
            use std::io::Write;
            let (mut sock, _) = listener.accept().unwrap();
            negotiate_server(&mut sock, profile).unwrap();
            // Send 0xAF compression greeting (uncompressed mode 0).
            sock.write_all(&[0xAF, 0x00]).unwrap();
            // Read client logon (0x68, 37 bytes).
            let mut logon_buf = [0u8; 37];
            sock.read_exact(&mut logon_buf).unwrap();
            // Reply with 0x01 GameFlags (8 bytes) + 0x00 Ready.
            sock.write_all(&[0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00])
                .unwrap();
            sock.flush().unwrap();
            // Read client 0x6B EnterGame, then send 0x02 LoadSuccess.
            let mut enter = [0u8; 1];
            sock.read_exact(&mut enter).unwrap();
            assert_eq!(enter[0], 0x6B);
            sock.write_all(&[0x02]).unwrap();
            sock.flush().unwrap();
            // Read the two 3-byte 0xE8 frames sent by the client.
            let mut frames = [0u8; 6];
            sock.read_exact(&mut frames).unwrap();
            frames
        });

        let logon = d2_gs::d2gs::GameLogon {
            game_hash: 1,
            game_token: 2,
            character_class: 1,
            locale: 0,
            character_name: "Sorceress",
        };
        let mut session =
            Session::connect_realm_d2r(addr, &logon, Duration::from_secs(3), profile).unwrap();
        match route_difficulty_scaling(session.d2r_profile(), PlayersScaling::Custom(8).custom_count()) {
            DifficultyScalingRoute::NativePacket(custom) => {
                session.send_difficulty_scaling(custom).unwrap();
            }
            DifficultyScalingRoute::LegacyChat => panic!("expected native 0xE8 route"),
        }
        match route_difficulty_scaling(session.d2r_profile(), PlayersScaling::Auto.custom_count()) {
            DifficultyScalingRoute::NativePacket(custom) => {
                session.send_difficulty_scaling(custom).unwrap();
            }
            DifficultyScalingRoute::LegacyChat => panic!("expected native 0xE8 route"),
        }
        let received = server.join().unwrap();
        assert_eq!(decode_difficulty_scaling_request(&received[0..3]).unwrap(), Some(8));
        assert_eq!(decode_difficulty_scaling_request(&received[3..6]).unwrap(), None);
    }
}
