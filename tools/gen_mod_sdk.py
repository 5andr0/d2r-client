#!/usr/bin/env python3
"""Deterministic Typed Wasm Mod SDK generator for d2r-client.

Reads the live protocol catalogue and Wasm host ABI directly from `d2-proto`:
  - `spec/d2gs/catalogue.toml` (all C2S and S2C D2GS packet definitions)
  - `spec/d2gs/d2r_mod_message.toml` and `spec/d2gs/d2r_mod_manifest.toml` (0xEC / 0xE9 limits)
  - `crates/d2-gs/src/d2gs_messages.rs` (exact serde struct fields and enum variants)
  - `crates/d2-gs/src/movement.rs` and `crates/d2-gs/src/skill_casts.rs` (owner-coded serde layouts)
  - `crates/d2-mod/src/wasm_host.rs` and `crates/d2-mod/src/net.rs` (d2r_host imports & exports)

Generates:
  - `mods/sdk/ts/abi.ts`
  - `mods/sdk/ts/packets.ts`
  - `mods/sdk/ts/sdk.ts`
  - `mods/sdk/ts/assemblyscript/d2r_host.ts`
  - `mods/sdk/rust/src/abi.rs`
  - `mods/sdk/rust/src/packets.rs`
  - `mods/sdk/rust/src/sdk.rs`

Usage:
  python tools/gen_mod_sdk.py            # Regenerate all SDK files
  python tools/gen_mod_sdk.py --check    # Verify generated files are up-to-date
  python tools/gen_mod_sdk.py --test     # Run generator self-tests and schema checks
"""
from __future__ import annotations

import argparse
import difflib
import json
import os
import re
import subprocess
import sys
import tomllib
import unittest
from dataclasses import dataclass
from pathlib import Path
from typing import Any

REPO_ROOT = Path(__file__).resolve().parents[1]

EXPECTED_HOST_IMPORTS: tuple[tuple[str, tuple[tuple[str, str], ...], str], ...] = (
    (
        "register_hook",
        (("name_ptr", "i32"), ("name_len", "i32"), ("phase", "i32"), ("priority", "i32"), ("callback_id", "u32")),
        "i64",
    ),
    ("deregister_hook", (("handle_id", "i64"),), "i32"),
    ("log", (("level", "i32"), ("ptr", "i32"), ("len", "i32")), "void"),
    ("read_asset", (("path_ptr", "i32"), ("path_len", "i32"), ("out_ptr", "i32"), ("out_cap", "i32")), "i32"),
    (
        "dispatch_hook",
        (
            ("name_ptr", "i32"),
            ("name_len", "i32"),
            ("payload_ptr", "i32"),
            ("payload_len", "i32"),
            ("out_ptr", "i32"),
            ("out_cap", "i32"),
        ),
        "i32",
    ),
    (
        "send_mod_message",
        (
            ("target_kind", "i32"),
            ("target_id", "u32"),
            ("channel_id", "u32"),
            ("payload_ptr", "i32"),
            ("payload_len", "i32"),
        ),
        "i32",
    ),
    ("get_mod_channel_id", (), "i32"),
    ("subscribe_packet", (("dir", "i32"), ("opcode", "u32")), "i32"),
    ("set_packet_output", (("ptr", "i32"), ("len", "i32")), "i32"),
    (
        "send_packet",
        (
            ("target_kind", "i32"),
            ("target_id", "u32"),
            ("opcode", "u32"),
            ("json_ptr", "i32"),
            ("json_len", "i32"),
        ),
        "i32",
    ),
    ("query_monsters_and_corpses", (("out_ptr", "i32"), ("out_cap", "i32")), "i32"),
    ("set_corpse_airborne", (("unit_id", "u32"), ("airborne", "i32")), "i32"),
    ("land_corpse", (("unit_id", "u32"), ("target_x", "i32"), ("target_y", "i32")), "i64"),
)

EXPECTED_GUEST_EXPORTS: tuple[tuple[str, str, bool], ...] = (
    ("memory", "linear memory", True),
    ("d2r_mod_alloc", "(len: i32) -> i32", True),
    ("d2r_mod_dealloc", "(ptr: i32, len: i32)", False),
    ("d2r_mod_init", "()", True),
    ("d2r_mod_shutdown", "()", False),
    ("d2r_mod_invoke", "(callback_id: u32, payload_ptr: i32, payload_len: i32) -> i64", False),
    ("d2r_mod_on_net_message", "(sender_id: u32, channel_id: u32, payload_ptr: i32, payload_len: i32) -> i32", False),
    ("d2r_mod_on_packet", "(dir: i32, opcode: u32, peer_id: u32, json_ptr: i32, json_len: i32) -> i32", False),
)


@dataclass(frozen=True)
class FieldSpec:
    name: str
    rust_type: str


HOST_DECODED_S2C_FIELDS: dict[int, FieldSpec] = {
    0x9C: FieldSpec("decoded", "Option<DecodedItem>"),
    0x9D: FieldSpec("decoded", "Option<DecodedItem>"),
    0xAC: FieldSpec("decoded", "Option<DecodedAssignBits>"),
    0xA8: FieldSpec("decoded_stats", "Option<Vec<DecodedStateStat>>"),
    0xAA: FieldSpec("decoded_states", "Option<Vec<DecodedUnitState>>"),
}

EXPECTED_HOST_DECODED_TYPES: tuple[str, ...] = (
    "DecodedItemPosition",
    "DecodedEar",
    "DecodedNormalData",
    "DecodedQualityData",
    "DecodedItemStat",
    "DecodedItem",
    "DecodedUniqueInfo",
    "DecodedSentStat",
    "DecodedAssignBits",
    "DecodedStateStat",
    "DecodedUnitState",
)


@dataclass(frozen=True)
class EnvelopeSpec:
    kind: str
    # Supported kinds matching `d2_gs::mod_packets` serde JSON representation:
    # - "direct": {"<Variant>": {fields...}}
    # - "move_struct": {"Move": {"<SubVariant>": {fields...}}}
    # - "move_unit": {"Move": "<SubVariant>"}
    # - "c2s_cast_point": {"Cast": {"hand": h, "repeat": r, "target": {"Point": {"x": x, "y": y}}, "stand": false}}
    # - "c2s_cast_unit": {"Cast": {"hand": h, "repeat": r, "target": {"Unit": {"unit_type": t, "unit_id": i}}, "stand": s}}
    # - "s2c_cast_struct": {"Cast": {"<SubVariant>": {fields...}}}
    # - "s2c_cast_queued": {"Cast": {"<SubVariant>": {"queued": bool, fields...}}}
    # - "s2c_motion_updates": {"Motion": {"UnitUpdates": [...]}}
    # - "s2c_motion_corpse": {"Motion": {"Corpse": {"player_message": bool, "assign": bool, "owner": u32, "corpse": u32}}}
    # - "s2c_motion_struct": {"Motion": {"<SubVariant>": {fields...}}}
    # - "s2c_motion_unit": {"Motion": "<SubVariant>"}
    outer_variant: str
    inner_variant: str | None = None
    fixed_bool_field: tuple[str, bool] | None = None
    cast_hand: str | None = None
    cast_repeat: str | None = None
    cast_stand: bool = False


@dataclass(frozen=True)
class PacketSpec:
    direction: str  # "c2s" or "s2c"
    opcode: int
    snake_name: str
    pascal_name: str
    status: str  # "typed", "unused", "size0"
    owner: str | None
    note: str
    fields: tuple[FieldSpec, ...]
    envelope: EnvelopeSpec


@dataclass(frozen=True)
class AbiConstants:
    mod_manifest_opcode: int
    mod_handshake_opcode: int
    mod_reject_opcode: int
    mod_message_opcode: int
    max_mod_message_payload: int
    max_mod_packet_json: int
    world_unit_fields: tuple[FieldSpec, ...]


@dataclass(frozen=True)
class ProtocolModel:
    c2s: tuple[PacketSpec, ...]
    s2c: tuple[PacketSpec, ...]
    elements: dict[str, tuple[FieldSpec, ...]]
    abi: AbiConstants


def to_pascal(snake: str) -> str:
    return "".join(part.capitalize() for part in snake.split("_"))


def to_camel(snake: str) -> str:
    parts = snake.split("_")
    return parts[0] + "".join(part.capitalize() for part in parts[1:])


def resolve_d2_proto(explicit: str | None = None) -> Path:
    candidates: list[Path] = []
    if explicit:
        candidates.append(Path(explicit))
    env_proto = os.environ.get("D2R_PROTO_DIR")
    if env_proto:
        candidates.append(Path(env_proto))
    env_root = os.environ.get("D2R_LAYOUT_ROOT")
    if env_root:
        candidates.append(Path(env_root) / "d2-proto")
    candidates.append(REPO_ROOT.parent / "d2-proto")
    try:
        common = subprocess.check_output(
            ["git", "-C", str(REPO_ROOT), "rev-parse", "--git-common-dir"],
            stderr=subprocess.DEVNULL,
            text=True,
        ).strip()
        if common:
            common_path = Path(common)
            if not common_path.is_absolute():
                common_path = (REPO_ROOT / common_path).resolve()
            candidates.append(common_path.parent.parent / "d2-proto")
    except (OSError, subprocess.SubprocessError):
        pass

    for candidate in candidates:
        resolved = candidate.resolve()
        if (resolved / "spec" / "d2gs" / "catalogue.toml").is_file():
            return resolved
    searched = ", ".join(str(c) for c in candidates)
    raise FileNotFoundError(
        f"Could not locate sibling d2-proto repository (checked: {searched}). "
        "Pass --d2-proto <PATH> or set D2R_PROTO_DIR."
    )


def _parse_rust_structs(section: str) -> dict[str, tuple[FieldSpec, ...]]:
    structs: dict[str, tuple[FieldSpec, ...]] = {}
    for match in re.finditer(r"pub struct (\w+)\s*\{([^}]*)\}", section, re.S):
        name = match.group(1)
        body = match.group(2)
        fields = tuple(
            FieldSpec(fname, ftype.strip())
            for fname, ftype in re.findall(r"pub\s+(\w+):\s+([^,\n]+),", body)
        )
        structs[name] = fields
    return structs


def _verify_wasm_host_abi(proto_dir: Path) -> AbiConstants:
    wasm_host_rs = (proto_dir / "crates" / "d2-mod" / "src" / "wasm_host.rs").read_text(encoding="utf-8")
    net_rs = (proto_dir / "crates" / "d2-mod" / "src" / "net.rs").read_text(encoding="utf-8")
    mod_msg_toml = tomllib.loads((proto_dir / "spec" / "d2gs" / "d2r_mod_message.toml").read_text(encoding="utf-8"))
    mod_manifest_toml = tomllib.loads(
        (proto_dir / "spec" / "d2gs" / "d2r_mod_manifest.toml").read_text(encoding="utf-8")
    )
    mod_handshake_toml = tomllib.loads(
        (proto_dir / "spec" / "d2gs" / "d2r_mod_handshake.toml").read_text(encoding="utf-8")
    )
    mod_reject_toml = tomllib.loads((proto_dir / "spec" / "d2gs" / "d2r_mod_reject.toml").read_text(encoding="utf-8"))

    # Verify all 13 `d2r_host` imports are linked in `wasm_host.rs`
    linked_imports = re.findall(r'\.func_wrap\(\s*"d2r_host",\s*"(\w+)"', wasm_host_rs)
    expected_names = [name for name, _, _ in EXPECTED_HOST_IMPORTS]
    if linked_imports != expected_names:
        raise ValueError(
            f"d2r_host import mismatch with wasm_host.rs:\n"
            f"  expected: {expected_names}\n"
            f"  found:    {linked_imports}"
        )

    # Verify all guest exports referenced in `wasm_host.rs`
    for export_name, _, _ in EXPECTED_GUEST_EXPORTS:
        if f'"{export_name}"' not in wasm_host_rs:
            raise ValueError(f"Guest export '{export_name}' not found in wasm_host.rs")

    # Verify PacketDirection, PacketVerdict, ModNetTarget ABI discriminants
    for needle in (
        "C2S = 0",
        "S2C = 1",
        "Allow = 0",
        "Block = 1",
        "Modify = 2",
        "0 => Some(Self::Player(target_id))",
        "1 => Some(Self::Broadcast)",
        "2 => Some(Self::Server)",
    ):
        if needle not in net_rs:
            raise ValueError(f"Expected ABI invariant '{needle}' missing from crates/d2-mod/src/net.rs")

    msg_match = re.search(r"pub const MAX_MOD_MESSAGE_PAYLOAD:\s*usize\s*=\s*([^;]+);", net_rs)
    pkt_match = re.search(r"pub const MAX_MOD_PACKET_JSON:\s*usize\s*=\s*([^;]+);", net_rs)
    if not msg_match or not pkt_match:
        raise ValueError("Could not parse MAX_MOD_MESSAGE_PAYLOAD / MAX_MOD_PACKET_JSON from net.rs")

    def eval_const_expr(expr: str) -> int:
        if not re.fullmatch(r"[\d\s_*+]+", expr):
            raise ValueError(f"Unexpected constant expression: {expr!r}")
        return int(eval(expr.replace("_", ""), {"__builtins__": {}}, {}))

    max_mod_msg = eval_const_expr(msg_match.group(1))
    max_mod_pkt = eval_const_expr(pkt_match.group(1))

    # Cross-check with d2r_mod_message.toml
    toml_msg_op = int(mod_msg_toml["types"]["header"]["seq"][0]["contents"][0])
    toml_msg_max = int(mod_msg_toml["types"]["header"]["seq"][2]["valid"]["max"])
    if toml_msg_max != max_mod_msg:
        raise ValueError(f"MAX_MOD_MESSAGE_PAYLOAD mismatch: net.rs={max_mod_msg} vs toml={toml_msg_max}")

    toml_manifest_op = int(mod_manifest_toml["types"]["header"]["seq"][0]["contents"][0])
    toml_handshake_op = int(mod_handshake_toml["types"]["header"]["seq"][0]["contents"][0])
    toml_reject_op = int(mod_reject_toml["types"]["header"]["seq"][0]["contents"][0])

    # Parse WorldUnitSnapshot fields directly from net.rs
    world_structs = _parse_rust_structs(net_rs)
    if "WorldUnitSnapshot" not in world_structs:
        raise ValueError("WorldUnitSnapshot struct not found in crates/d2-mod/src/net.rs")

    return AbiConstants(
        mod_manifest_opcode=toml_manifest_op,
        mod_handshake_opcode=toml_handshake_op,
        mod_reject_opcode=toml_reject_op,
        mod_message_opcode=toml_msg_op,
        max_mod_message_payload=max_mod_msg,
        max_mod_packet_json=max_mod_pkt,
        world_unit_fields=world_structs["WorldUnitSnapshot"],
    )


def _c2s_owner_spec(entry: dict[str, Any], movement_rs: str, skill_casts_rs: str) -> tuple[tuple[FieldSpec, ...], EnvelopeSpec]:
    op = int(entry["op"])
    owner = entry["owner"]
    if owner == "move":
        move_map: dict[int, tuple[tuple[FieldSpec, ...], EnvelopeSpec]] = {
            0x01: (
                (FieldSpec("x", "u16"), FieldSpec("y", "u16")),
                EnvelopeSpec("move_struct", "Move", "Walk"),
            ),
            0x02: (
                (FieldSpec("unit_type", "u32"), FieldSpec("unit_id", "u32")),
                EnvelopeSpec("move_struct", "Move", "WalkToUnit"),
            ),
            0x03: (
                (FieldSpec("x", "u16"), FieldSpec("y", "u16")),
                EnvelopeSpec("move_struct", "Move", "Run"),
            ),
            0x04: (
                (FieldSpec("unit_type", "u32"), FieldSpec("unit_id", "u32")),
                EnvelopeSpec("move_struct", "Move", "RunToUnit"),
            ),
            0x41: ((), EnvelopeSpec("move_unit", "Move", "Resurrect")),
            0x4B: (
                (FieldSpec("unit_type", "u32"), FieldSpec("unit_id", "u32")),
                EnvelopeSpec("move_struct", "Move", "RequestReassign"),
            ),
            0x5F: (
                (FieldSpec("x", "u16"), FieldSpec("y", "u16")),
                EnvelopeSpec("move_struct", "Move", "UpdatePlayerPos"),
            ),
            0x6D: (
                (FieldSpec("tick", "u32"), FieldSpec("delay", "u32")),
                EnvelopeSpec("move_struct", "Move", "Ping"),
            ),
        }
        if op not in move_map:
            raise ValueError(f"Unhandled C2S move owner opcode 0x{op:02X}")
        fields, env = move_map[op]
        if env.inner_variant and env.inner_variant not in movement_rs:
            raise ValueError(f"MoveCommand::{env.inner_variant} missing from movement.rs")
        return fields, env

    if owner == "cast":
        point_fields = (FieldSpec("x", "u16"), FieldSpec("y", "u16"))
        unit_fields = (FieldSpec("unit_type", "u32"), FieldSpec("unit_id", "u32"))
        cast_map: dict[int, tuple[tuple[FieldSpec, ...], EnvelopeSpec]] = {
            0x05: (point_fields, EnvelopeSpec("c2s_cast_point", "Cast", None, None, "Left", "Press", False)),
            0x08: (point_fields, EnvelopeSpec("c2s_cast_point", "Cast", None, None, "Left", "Held", False)),
            0x0C: (point_fields, EnvelopeSpec("c2s_cast_point", "Cast", None, None, "Right", "Press", False)),
            0x0F: (point_fields, EnvelopeSpec("c2s_cast_point", "Cast", None, None, "Right", "Held", False)),
            0x06: (unit_fields, EnvelopeSpec("c2s_cast_unit", "Cast", None, None, "Left", "Press", False)),
            0x07: (unit_fields, EnvelopeSpec("c2s_cast_unit", "Cast", None, None, "Left", "Press", True)),
            0x09: (unit_fields, EnvelopeSpec("c2s_cast_unit", "Cast", None, None, "Left", "Held", False)),
            0x0A: (unit_fields, EnvelopeSpec("c2s_cast_unit", "Cast", None, None, "Left", "Held", True)),
            0x0D: (unit_fields, EnvelopeSpec("c2s_cast_unit", "Cast", None, None, "Right", "Press", False)),
            0x0E: (unit_fields, EnvelopeSpec("c2s_cast_unit", "Cast", None, None, "Right", "Press", True)),
            0x10: (unit_fields, EnvelopeSpec("c2s_cast_unit", "Cast", None, None, "Right", "Held", False)),
            0x11: (unit_fields, EnvelopeSpec("c2s_cast_unit", "Cast", None, None, "Right", "Held", True)),
        }
        if op not in cast_map:
            raise ValueError(f"Unhandled C2S cast owner opcode 0x{op:02X}")
        if "pub struct CastCommand" not in skill_casts_rs:
            raise ValueError("CastCommand struct missing from skill_casts.rs")
        return cast_map[op]

    raise ValueError(f"Unknown C2S owner '{owner}' for opcode 0x{op:02X}")


def _s2c_owner_spec(entry: dict[str, Any], movement_rs: str, skill_casts_rs: str) -> tuple[tuple[FieldSpec, ...], EnvelopeSpec]:
    op = int(entry["op"])
    owner = entry["owner"]
    if owner == "cast":
        cast_map: dict[int, tuple[tuple[FieldSpec, ...], EnvelopeSpec]] = {
            0x0C: (
                (
                    FieldSpec("unit_type", "u8"),
                    FieldSpec("unit_id", "u32"),
                    FieldSpec("message", "u8"),
                    FieldSpec("hit_class", "u8"),
                    FieldSpec("life", "u8"),
                ),
                EnvelopeSpec("s2c_cast_struct", "Cast", "UnitHit"),
            ),
            0x0D: (
                (
                    FieldSpec("unit_type", "u8"),
                    FieldSpec("unit_id", "u32"),
                    FieldSpec("hit_class", "u8"),
                    FieldSpec("x", "u16"),
                    FieldSpec("y", "u16"),
                    FieldSpec("hit_type", "u8"),
                    FieldSpec("life", "u8"),
                ),
                EnvelopeSpec("s2c_cast_struct", "Cast", "PlayerHit"),
            ),
            0x0E: (
                (
                    FieldSpec("unit_type", "u8"),
                    FieldSpec("unit_id", "u32"),
                    FieldSpec("message", "u8"),
                    FieldSpec("targetable", "bool"),
                    FieldSpec("anim_mode", "u32"),
                ),
                EnvelopeSpec("s2c_cast_struct", "Cast", "ObjectState"),
            ),
            0x10: (
                (
                    FieldSpec("unit_type", "u8"),
                    FieldSpec("unit_id", "u32"),
                    FieldSpec("flags", "u8"),
                    FieldSpec("target_type", "u8"),
                    FieldSpec("target_id", "u32"),
                    FieldSpec("x", "u16"),
                    FieldSpec("y", "u16"),
                ),
                EnvelopeSpec("s2c_cast_struct", "Cast", "ToTarget"),
            ),
            0x11: (
                (
                    FieldSpec("unit_type", "u8"),
                    FieldSpec("unit_id", "u32"),
                    FieldSpec("overlay", "u16"),
                ),
                EnvelopeSpec("s2c_cast_struct", "Cast", "Overlay"),
            ),
            0x4C: (
                (
                    FieldSpec("unit_type", "u8"),
                    FieldSpec("unit_id", "u32"),
                    FieldSpec("skill", "u16"),
                    FieldSpec("level", "u8"),
                    FieldSpec("target_type", "u8"),
                    FieldSpec("target_id", "u32"),
                    FieldSpec("item_effect", "u16"),
                ),
                EnvelopeSpec("s2c_cast_queued", "Cast", "OnUnit", ("queued", False)),
            ),
            0x99: (
                (
                    FieldSpec("unit_type", "u8"),
                    FieldSpec("unit_id", "u32"),
                    FieldSpec("skill", "u16"),
                    FieldSpec("level", "u8"),
                    FieldSpec("target_type", "u8"),
                    FieldSpec("target_id", "u32"),
                    FieldSpec("item_effect", "u16"),
                ),
                EnvelopeSpec("s2c_cast_queued", "Cast", "OnUnit", ("queued", True)),
            ),
            0x4D: (
                (
                    FieldSpec("unit_type", "u8"),
                    FieldSpec("unit_id", "u32"),
                    FieldSpec("skill", "u32"),
                    FieldSpec("level", "u8"),
                    FieldSpec("x", "u16"),
                    FieldSpec("y", "u16"),
                    FieldSpec("item_effect", "u16"),
                ),
                EnvelopeSpec("s2c_cast_queued", "Cast", "AtPoint", ("queued", False)),
            ),
            0x9A: (
                (
                    FieldSpec("unit_type", "u8"),
                    FieldSpec("unit_id", "u32"),
                    FieldSpec("skill", "u32"),
                    FieldSpec("level", "u8"),
                    FieldSpec("x", "u16"),
                    FieldSpec("y", "u16"),
                    FieldSpec("item_effect", "u16"),
                ),
                EnvelopeSpec("s2c_cast_queued", "Cast", "AtPoint", ("queued", True)),
            ),
        }
        if op not in cast_map:
            raise ValueError(f"Unhandled S2C cast owner opcode 0x{op:02X}")
        fields, env = cast_map[op]
        if env.inner_variant and env.inner_variant not in skill_casts_rs:
            raise ValueError(f"CastPacket::{env.inner_variant} missing from skill_casts.rs")
        return fields, env

    if owner == "motion":
        motion_map: dict[int, tuple[tuple[FieldSpec, ...], EnvelopeSpec]] = {
            0x16: (
                (FieldSpec("units", "Vec<UnitUpdate>"),),
                EnvelopeSpec("s2c_motion_updates", "Motion", "UnitUpdates"),
            ),
            0x74: (
                (FieldSpec("assign", "bool"), FieldSpec("owner", "u32"), FieldSpec("corpse", "u32")),
                EnvelopeSpec("s2c_motion_corpse", "Motion", "Corpse", ("player_message", True)),
            ),
            0x8E: (
                (FieldSpec("assign", "bool"), FieldSpec("owner", "u32"), FieldSpec("corpse", "u32")),
                EnvelopeSpec("s2c_motion_corpse", "Motion", "Corpse", ("player_message", False)),
            ),
            0x8F: (
                (FieldSpec("module", "u32"),),
                EnvelopeSpec("s2c_motion_struct", "Motion", "Pong"),
            ),
            0xB0: ((), EnvelopeSpec("s2c_motion_unit", "Motion", "Terminated")),
        }
        if op not in motion_map:
            raise ValueError(f"Unhandled S2C motion owner opcode 0x{op:02X}")
        fields, env = motion_map[op]
        if env.inner_variant and env.inner_variant not in movement_rs:
            raise ValueError(f"ServerMotion::{env.inner_variant} missing from movement.rs")
        return fields, env

    raise ValueError(f"Unknown S2C owner '{owner}' for opcode 0x{op:02X}")


def _verify_host_decoded_types(proto_dir: Path) -> None:
    mod_packets_rs = (proto_dir / "crates" / "d2-gs" / "src" / "mod_packets.rs").read_text(encoding="utf-8")
    for symbol in (
        "pub trait ModPacketTables",
        "pub fn decode_s2c_frame_to_json_with_tables",
        "pub fn encode_s2c_bytes_from_json_with_tables",
    ):
        if symbol not in mod_packets_rs:
            raise ValueError(f"Expected host bitstream codec symbol '{symbol}' missing from mod_packets.rs")
    for type_name in EXPECTED_HOST_DECODED_TYPES:
        if f"pub struct {type_name}" not in mod_packets_rs and f"pub enum {type_name}" not in mod_packets_rs:
            raise ValueError(f"Expected host-decoded type '{type_name}' missing from mod_packets.rs")


def load_protocol(proto_dir: Path) -> ProtocolModel:
    abi = _verify_wasm_host_abi(proto_dir)
    _verify_host_decoded_types(proto_dir)
    catalogue = tomllib.loads((proto_dir / "spec" / "d2gs" / "catalogue.toml").read_text(encoding="utf-8"))
    d2gs_rs = (proto_dir / "crates" / "d2-gs" / "src" / "d2gs_messages.rs").read_text(encoding="utf-8")
    movement_rs = (proto_dir / "crates" / "d2-gs" / "src" / "movement.rs").read_text(encoding="utf-8")
    skill_casts_rs = (proto_dir / "crates" / "d2-gs" / "src" / "skill_casts.rs").read_text(encoding="utf-8")

    s2c_mod = d2gs_rs[d2gs_rs.index("pub mod s2c {") : d2gs_rs.index("pub enum ServerMessage {")]
    c2s_mod = d2gs_rs[d2gs_rs.index("pub mod c2s {") : d2gs_rs.index("pub enum ClientMessage {")]
    s2c_enum_body = re.search(r"pub enum ServerMessage \{([^}]+)\}", d2gs_rs, re.S)
    c2s_enum_body = re.search(r"pub enum ClientMessage \{([^}]+)\}", d2gs_rs, re.S)
    if not s2c_enum_body or not c2s_enum_body:
        raise ValueError("Failed to locate ServerMessage / ClientMessage in d2gs_messages.rs")

    s2c_enum_variants = dict(re.findall(r"^\s+(\w+)\(([^)]+)\),", s2c_enum_body.group(1), re.M))
    c2s_enum_variants = dict(re.findall(r"^\s+(\w+)\(([^)]+)\),", c2s_enum_body.group(1), re.M))
    s2c_structs = _parse_rust_structs(s2c_mod)
    c2s_structs = _parse_rust_structs(c2s_mod)

    elements: dict[str, tuple[FieldSpec, ...]] = {}
    for elem_snake in sorted(catalogue["elements"].keys()):
        elem_pascal = to_pascal(elem_snake)
        if elem_pascal not in s2c_structs:
            raise ValueError(f"Element struct {elem_pascal} missing from d2gs_messages.rs")
        elements[elem_pascal] = s2c_structs[elem_pascal]

    c2s_packets: list[PacketSpec] = []
    for entry in sorted(catalogue["c2s"], key=lambda m: int(m["op"])):
        op = int(entry["op"])
        snake = str(entry["name"])
        pascal = to_pascal(snake)
        status = str(entry.get("status", "typed"))
        owner = entry.get("owner")
        note = str(entry.get("note", "")).strip()
        if owner is None:
            if pascal not in c2s_structs:
                raise ValueError(f"C2S struct c2s::{pascal} missing from d2gs_messages.rs")
            if c2s_enum_variants.get(pascal) != f"c2s::{pascal}":
                raise ValueError(f"ClientMessage::{pascal} missing or mismatched in d2gs_messages.rs")
            fields = c2s_structs[pascal]
            envelope = EnvelopeSpec("direct", pascal)
        else:
            fields, envelope = _c2s_owner_spec(entry, movement_rs, skill_casts_rs)
        c2s_packets.append(
            PacketSpec(
                direction="c2s",
                opcode=op,
                snake_name=snake,
                pascal_name=pascal,
                status=status,
                owner=owner,
                note=note,
                fields=fields,
                envelope=envelope,
            )
        )

    s2c_packets: list[PacketSpec] = []
    for entry in sorted(catalogue["s2c"], key=lambda m: int(m["op"])):
        op = int(entry["op"])
        snake = str(entry["name"])
        pascal = to_pascal(snake)
        status = str(entry.get("status", "typed"))
        owner = entry.get("owner")
        note = str(entry.get("note", "")).strip()
        if owner is None:
            if pascal not in s2c_structs:
                raise ValueError(f"S2C struct s2c::{pascal} missing from d2gs_messages.rs")
            if s2c_enum_variants.get(pascal) != f"s2c::{pascal}":
                raise ValueError(f"ServerMessage::{pascal} missing or mismatched in d2gs_messages.rs")
            fields = s2c_structs[pascal]
            envelope = EnvelopeSpec("direct", pascal)
        else:
            fields, envelope = _s2c_owner_spec(entry, movement_rs, skill_casts_rs)
        if op in HOST_DECODED_S2C_FIELDS:
            fields = (*fields, HOST_DECODED_S2C_FIELDS[op])
        s2c_packets.append(
            PacketSpec(
                direction="s2c",
                opcode=op,
                snake_name=snake,
                pascal_name=pascal,
                status=status,
                owner=owner,
                note=note,
                fields=fields,
                envelope=envelope,
            )
        )

    return ProtocolModel(
        c2s=tuple(c2s_packets),
        s2c=tuple(s2c_packets),
        elements=elements,
        abi=abi,
    )


def rust_to_ts_type(rust_type: str) -> str:
    scalar = {
        "u8": "number",
        "u16": "number",
        "u32": "number",
        "i8": "number",
        "i16": "number",
        "i32": "number",
        "i64": "number",
        "bool": "boolean",
        "String": "string",
    }
    if rust_type in scalar:
        return scalar[rust_type]
    opt_m = re.fullmatch(r"Option<(.+)>", rust_type)
    if opt_m:
        return rust_to_ts_type(opt_m.group(1))
    m = re.fullmatch(r"Vec<(.+)>", rust_type)
    if m:
        inner = m.group(1)
        return f"{rust_to_ts_type(inner)}[]"
    return rust_type


def is_option_rust_type(rust_type: str) -> bool:
    return rust_type.startswith("Option<") and rust_type.endswith(">")


def ts_field_decl(field: FieldSpec) -> str:
    opt = "?" if is_option_rust_type(field.rust_type) else ""
    return f"  {field.name}{opt}: {rust_to_ts_type(field.rust_type)};"


def rust_to_as_type(rust_type: str) -> str:
    return {
        "i32": "i32",
        "u32": "u32",
        "i64": "i64",
        "void": "void",
    }[rust_type]


def sanitize_doc(text: str) -> str:
    return text.replace("*/", "* /").replace("\r\n", " ").replace("\n", " ").strip()


def _packet_type_name(pkt: PacketSpec) -> str:
    prefix = "C2S" if pkt.direction == "c2s" else "S2C"
    return f"{prefix}{pkt.pascal_name}"


def _colliding_names(model: ProtocolModel) -> set[str]:
    return {p.snake_name for p in model.c2s} & {p.snake_name for p in model.s2c}


# ---------------------------------------------------------------------------
# TypeScript Generators
# ---------------------------------------------------------------------------


def render_ts_abi(model: ProtocolModel) -> str:
    abi = model.abi
    lines: list[str] = [
        "// @generated by `python tools/gen_mod_sdk.py` from `d2-proto`; do not edit manually.",
        "",
        "/** Core Wasm host import module name linked by `d2-mod` (`wasmi`). */",
        'export const D2R_HOST_MODULE = "d2r_host" as const;',
        "",
        f"/** Native D2R ModManifest handshake opcode (`0x{abi.mod_manifest_opcode:02X}`). */",
        f"export const MOD_MANIFEST_OPCODE = 0x{abi.mod_manifest_opcode:02X} as const;",
        f"/** Native D2R ModHandshake opcode (`0x{abi.mod_handshake_opcode:02X}`). */",
        f"export const MOD_HANDSHAKE_OPCODE = 0x{abi.mod_handshake_opcode:02X} as const;",
        f"/** Native D2R ModReject opcode (`0x{abi.mod_reject_opcode:02X}`). */",
        f"export const MOD_REJECT_OPCODE = 0x{abi.mod_reject_opcode:02X} as const;",
        f"/** Bidirectional custom mod-channel frame opcode (`0x{abi.mod_message_opcode:02X}`). */",
        f"export const MOD_MESSAGE_OPCODE = 0x{abi.mod_message_opcode:02X} as const;",
        "",
        "/** Maximum payload bytes carried by a single `0xEC` ModMessage frame (16 KiB). */",
        f"export const MAX_MOD_MESSAGE_PAYLOAD = {abi.max_mod_message_payload} as const;",
        "/** Maximum UTF-8 JSON bytes accepted for decoded packet mutation or injection (64 KiB). */",
        f"export const MAX_MOD_PACKET_JSON = {abi.max_mod_packet_json} as const;",
        "",
        "/** Wire direction for on-demand decoded D2GS packet hooks. */",
        "export enum PacketDirection {",
        "  C2S = 0,",
        "  S2C = 1,",
        "}",
        "",
        "/** Numeric verdict returned by `d2r_mod_on_packet`. */",
        "export enum PacketVerdictCode {",
        "  /** Forward/process unchanged (zero re-deserialization on the Wasm boundary). */",
        "  Allow = 0,",
        "  /** Suppress/drop the packet completely. */",
        "  Block = 1,",
        "  /** Replace the packet with JSON passed to `set_packet_output`. */",
        "  Modify = 2,",
        "}",
        "",
        "/** Recipient selector for `send_mod_message` and `send_packet`. */",
        "export enum ModNetTargetKind {",
        "  /** Server -> single player identified by live unit ID (`targetId`). */",
        "  Player = 0,",
        "  /** Server -> broadcast to every in-game player (`targetId = 0`). */",
        "  Broadcast = 1,",
        "  /** Client -> server (`targetId = 0`). */",
        "  Server = 2,",
        "}",
        "",
        "/** Execution phase within a single engine/data hook dispatch. */",
        "export enum HookPhase {",
        "  Before = 0,",
        "  Replace = 1,",
        "  After = 2,",
        "}",
        "",
        "/** Severity level for `d2r_host.log`. */",
        "export enum LogLevel {",
        "  Error = 0,",
        "  Warn = 1,",
        "  Info = 2,",
        "  Debug = 3,",
        "}",
        "",
        "/** Monster rarity values reported in `WorldUnitSnapshot.rarity`. */",
        "export enum UnitRarity {",
        "  Normal = 0,",
        "  Champion = 1,",
        "  Unique = 2,",
        "  SuperUnique = 3,",
        "  Minion = 4,",
        "}",
        "",
        "/** On-demand snapshot of a live monster or corpse returned by `query_monsters_and_corpses`. */",
        "export interface WorldUnitSnapshot {",
    ]
    for field in abi.world_unit_fields:
        lines.append(f"  {field.name}: {rust_to_ts_type(field.rust_type)};")
    lines.extend(
        [
            "}",
            "",
            "/** Landed walkable tile coordinate returned by `land_corpse`. */",
            "export interface TileCoord {",
            "  x: number;",
            "  y: number;",
            "}",
            "",
            "/** Low-level Core Wasm imports exposed by the host under module `\"d2r_host\"`. */",
            "export interface D2RHostImports {",
        ]
    )
    for name, params, ret in EXPECTED_HOST_IMPORTS:
        ts_params = ", ".join(f"{to_camel(p)}: {'bigint' if t == 'i64' else 'number'}" for p, t in params)
        ts_ret = "void" if ret == "void" else ("bigint" if ret == "i64" else "number")
        lines.append(f"  {name}({ts_params}): {ts_ret};")
    lines.extend(
        [
            "}",
            "",
            "/** Required and optional guest exports recognized by `d2-mod`. */",
            "export interface D2RModGuestExports {",
            "  memory: WebAssembly.Memory;",
            "  d2r_mod_alloc(len: number): number;",
            "  d2r_mod_dealloc?(ptr: number, len: number): void;",
            "  d2r_mod_init(): void;",
            "  d2r_mod_shutdown?(): void;",
            "  d2r_mod_invoke?(callbackId: number, payloadPtr: number, payloadLen: number): bigint;",
            "  d2r_mod_on_net_message?(senderId: number, channelId: number, payloadPtr: number, payloadLen: number): number;",
            "  d2r_mod_on_packet?(dir: number, opcode: number, peerId: number, jsonPtr: number, jsonLen: number): number;",
            "}",
            "",
            "/** High-level host bridge abstraction implemented by Wasm linear-memory adapters or test harnesses. */",
            "export interface D2RHostBridge {",
            "  registerHook(hookId: string, phase: HookPhase, priority: number, callbackId: number): bigint;",
            "  deregisterHook(handleId: bigint): boolean;",
            "  log(level: LogLevel, message: string): void;",
            "  readAsset(virtualPath: string): Uint8Array | null;",
            "  dispatchHook(hookId: string, payloadJson: string): string | null;",
            "  sendModMessage(targetKind: ModNetTargetKind, targetId: number, channelId: number, payload: Uint8Array): number;",
            "  getModChannelId(): number;",
            "  subscribePacket(dir: PacketDirection, opcode: number): number;",
            "  setPacketOutput(json: string): number;",
            "  sendPacket(targetKind: ModNetTargetKind, targetId: number, opcode: number, json: string): number;",
            "  queryMonstersAndCorpsesJson(): string | null;",
            "  setCorpseAirborne(unitId: number, airborne: boolean): number;",
            "  landCorpse(unitId: number, targetX: number, targetY: number): TileCoord | null;",
            "}",
            "",
            "/** Encode a JavaScript string to UTF-8 bytes without requiring DOM globals. */",
            "export function encodeUtf8(text: string): Uint8Array {",
            "  const out: number[] = [];",
            "  for (let i = 0; i < text.length; i++) {",
            "    let cp = text.charCodeAt(i);",
            "    if (cp >= 0xd800 && cp <= 0xdbff && i + 1 < text.length) {",
            "      const low = text.charCodeAt(i + 1);",
            "      if (low >= 0xdc00 && low <= 0xdfff) {",
            "        cp = 0x10000 + ((cp - 0xd800) << 10) + (low - 0xdc00);",
            "        i++;",
            "      }",
            "    }",
            "    if (cp < 0x80) {",
            "      out.push(cp);",
            "    } else if (cp < 0x800) {",
            "      out.push(0xc0 | (cp >> 6), 0x80 | (cp & 0x3f));",
            "    } else if (cp < 0x10000) {",
            "      out.push(0xe0 | (cp >> 12), 0x80 | ((cp >> 6) & 0x3f), 0x80 | (cp & 0x3f));",
            "    } else {",
            "      out.push(",
            "        0xf0 | (cp >> 18),",
            "        0x80 | ((cp >> 12) & 0x3f),",
            "        0x80 | ((cp >> 6) & 0x3f),",
            "        0x80 | (cp & 0x3f),",
            "      );",
            "    }",
            "  }",
            "  return new Uint8Array(out);",
            "}",
            "",
            "/** Decode UTF-8 bytes (or a `number[]` byte array from a D2GS packet) to a string (stopping at NUL). */",
            "export function decodeUtf8(bytes: Uint8Array | readonly number[]): string {",
            "  let end = bytes.length;",
            "  for (let i = 0; i < bytes.length; i++) {",
            "    if (bytes[i] === 0) {",
            "      end = i;",
            "      break;",
            "    }",
            "  }",
            "  let out = \"\";",
            "  for (let i = 0; i < end; ) {",
            "    const b0 = bytes[i++] & 0xff;",
            "    if (b0 < 0x80) {",
            "      out += String.fromCharCode(b0);",
            "    } else if ((b0 & 0xe0) === 0xc0 && i < end) {",
            "      const b1 = bytes[i++] & 0x3f;",
            "      out += String.fromCharCode(((b0 & 0x1f) << 6) | b1);",
            "    } else if ((b0 & 0xf0) === 0xe0 && i + 1 < end) {",
            "      const b1 = bytes[i++] & 0x3f;",
            "      const b2 = bytes[i++] & 0x3f;",
            "      out += String.fromCharCode(((b0 & 0x0f) << 12) | (b1 << 6) | b2);",
            "    } else if ((b0 & 0xf8) === 0xf0 && i + 2 < end) {",
            "      const b1 = bytes[i++] & 0x3f;",
            "      const b2 = bytes[i++] & 0x3f;",
            "      const b3 = bytes[i++] & 0x3f;",
            "      const cp = (((b0 & 0x07) << 18) | (b1 << 12) | (b2 << 6) | b3) - 0x10000;",
            "      out += String.fromCharCode(0xd800 + (cp >> 10), 0xdc00 + (cp & 0x3ff));",
            "    } else {",
            "      out += \"\\ufffd\";",
            "    }",
            "  }",
            "  return out;",
            "}",
            "",
            "/** Convert a string to a plain `number[]` byte array for `d2-gs` serde JSON `Vec<u8>` fields. */",
            "export function stringToByteArray(text: string): number[] {",
            "  return Array.from(encodeUtf8(text));",
            "}",
            "",
            "/** Unpack the `i64` return value of `d2r_host.land_corpse` (`(x << 32) | y`, or `< 0` on error). */",
            "export function unpackLandCorpseResult(packed: bigint): TileCoord | null {",
            "  if (packed < 0n) {",
            "    return null;",
            "  }",
            "  const x = Number((packed >> 32n) & 0x7fff_ffffn);",
            "  const yRaw = Number(packed & 0xffff_ffffn);",
            "  const y = yRaw | 0;",
            "  return { x, y };",
            "}",
            "",
        ]
    )
    return "\n".join(lines)


def _ts_encode_envelope_case(pkt: PacketSpec) -> str:
    env = pkt.envelope
    op = f"0x{pkt.opcode:02X}"
    if env.kind == "direct":
        return f'    case {op}: return {{ {env.outer_variant}: packet }};'
    if env.kind == "move_struct":
        return f'    case {op}: return {{ Move: {{ {env.inner_variant}: packet }} }};'
    if env.kind == "move_unit":
        return f'    case {op}: return {{ Move: "{env.inner_variant}" }};'
    if env.kind == "c2s_cast_point":
        return (
            f'    case {op}: return {{ Cast: {{ hand: "{env.cast_hand}", repeat: "{env.cast_repeat}", '
            f"target: {{ Point: {{ x: packet.x, y: packet.y }} }}, stand: false }} }};"
        )
    if env.kind == "c2s_cast_unit":
        stand = "true" if env.cast_stand else "false"
        return (
            f'    case {op}: return {{ Cast: {{ hand: "{env.cast_hand}", repeat: "{env.cast_repeat}", '
            f"target: {{ Unit: {{ unit_type: packet.unit_type, unit_id: packet.unit_id }} }}, stand: {stand} }} }};"
        )
    if env.kind == "s2c_cast_struct":
        return f'    case {op}: return {{ Cast: {{ {env.inner_variant}: packet }} }};'
    if env.kind == "s2c_cast_queued":
        assert env.fixed_bool_field is not None
        fname, fval = env.fixed_bool_field
        bstr = "true" if fval else "false"
        return f'    case {op}: return {{ Cast: {{ {env.inner_variant}: {{ {fname}: {bstr}, ...packet }} }} }};'
    if env.kind == "s2c_motion_updates":
        return f'    case {op}: return {{ Motion: {{ UnitUpdates: packet.units }} }};'
    if env.kind == "s2c_motion_corpse":
        assert env.fixed_bool_field is not None
        fname, fval = env.fixed_bool_field
        bstr = "true" if fval else "false"
        return (
            f'    case {op}: return {{ Motion: {{ Corpse: {{ {fname}: {bstr}, '
            f"assign: packet.assign, owner: packet.owner, corpse: packet.corpse }} }} }};"
        )
    if env.kind == "s2c_motion_struct":
        return f'    case {op}: return {{ Motion: {{ {env.inner_variant}: packet }} }};'
    if env.kind == "s2c_motion_unit":
        return f'    case {op}: return {{ Motion: "{env.inner_variant}" }};'
    raise ValueError(f"Unsupported envelope kind: {env.kind}")


def _ts_decode_envelope_case(pkt: PacketSpec) -> str:
    env = pkt.envelope
    op = f"0x{pkt.opcode:02X}"
    if env.kind == "direct":
        return f"    case {op}: return raw.{env.outer_variant};"
    if env.kind == "move_struct":
        return f"    case {op}: return raw.Move.{env.inner_variant};"
    if env.kind == "move_unit":
        return f"    case {op}: return {{}};"
    if env.kind == "c2s_cast_point":
        return f"    case {op}: return {{ x: raw.Cast.target.Point.x, y: raw.Cast.target.Point.y }};"
    if env.kind == "c2s_cast_unit":
        return (
            f"    case {op}: return {{ unit_type: raw.Cast.target.Unit.unit_type, "
            f"unit_id: raw.Cast.target.Unit.unit_id }};"
        )
    if env.kind == "s2c_cast_struct":
        return f"    case {op}: return raw.Cast.{env.inner_variant};"
    if env.kind == "s2c_cast_queued":
        assert env.fixed_bool_field is not None
        fname, _ = env.fixed_bool_field
        return f"    case {op}: {{ const {{ {fname}: _flag, ...rest }} = raw.Cast.{env.inner_variant}; return rest; }}"
    if env.kind == "s2c_motion_updates":
        return f"    case {op}: return {{ units: raw.Motion.UnitUpdates }};"
    if env.kind == "s2c_motion_corpse":
        return (
            f"    case {op}: return {{ assign: raw.Motion.Corpse.assign, "
            f"owner: raw.Motion.Corpse.owner, corpse: raw.Motion.Corpse.corpse }};"
        )
    if env.kind == "s2c_motion_struct":
        return f"    case {op}: return raw.Motion.{env.inner_variant};"
    if env.kind == "s2c_motion_unit":
        return f"    case {op}: return {{}};"
    raise ValueError(f"Unsupported envelope kind: {env.kind}")


def render_ts_packets(model: ProtocolModel) -> str:
    c2s_typed = sum(1 for p in model.c2s if p.status == "typed")
    s2c_typed = sum(1 for p in model.s2c if p.status == "typed")
    lines: list[str] = [
        "// @generated by `python tools/gen_mod_sdk.py` from `d2-proto`; do not edit manually.",
        f"// Coverage: {c2s_typed} typed ({len(model.c2s)} total) C2S packets, "
        f"{s2c_typed} typed ({len(model.s2c)} total) S2C packets.",
        "",
        "/** Act subtile position used by movement and unit update packets. */",
        "export interface Position {",
        "  x: number;",
        "  y: number;",
        "}",
        "",
        "/** Hand selected for a client skill cast (`CastCommand.hand`). */",
        'export type CastHand = "Left" | "Right";',
        "",
        "/** Press vs held-repeat state for a client skill cast (`CastCommand.repeat`). */",
        'export type CastRepeat = "Press" | "Held";',
        "",
        "/** Convenience payload for multi-opcode `onCastAt` handlers (`0x05`, `0x08`, `0x0C`, `0x0F`). */",
        "export interface C2SCastAt {",
        "  hand: CastHand;",
        "  repeat: CastRepeat;",
        "  x: number;",
        "  y: number;",
        "}",
        "",
        "/** Convenience payload for multi-opcode `onCastOn` handlers (`0x06`..`0x11`). */",
        "export interface C2SCastOn {",
        "  hand: CastHand;",
        "  repeat: CastRepeat;",
        "  stand: boolean;",
        "  unit_type: number;",
        "  unit_id: number;",
        "}",
        "",
        "/** One record inside S2C `0x16` (`ServerMotion::UnitUpdates`). */",
        "export interface UnitUpdate {",
        "  unit_type: number;",
        "  unit_id: number;",
        "  position: Position;",
        "}",
        "",
        "// ---------------------------------------------------------------------------",
        "// Host-decoded .txt bitstream payloads (S2C 0x9C/0x9D, 0xAC, 0xA8, 0xAA)",
        "// ---------------------------------------------------------------------------",
        "",
        "/** Decoded item position (`ground` for modes 3/5, `stored` otherwise). */",
        "export type DecodedItemPosition =",
        '  | { kind: "ground"; x: number; y: number }',
        '  | { kind: "stored"; body_loc: number; x: number; y: number; page: number };',
        "",
        "/** Decoded player ear metadata on compact or extended ear items. */",
        "export interface DecodedEar {",
        "  class: number;",
        "  level: number;",
        "  name: string;",
        "}",
        "",
        "/** Decoded normal-quality item subtype payload (charm affix, monster body part, or scroll/book). */",
        "export interface DecodedNormalData {",
        "  charm?: [boolean, number];",
        "  body_part?: number;",
        "  scroll?: number;",
        "}",
        "",
        "/** Decoded item quality-specific payload for S2C `0x9C` / `0x9D`. */",
        "export type DecodedQualityData =",
        '  | { kind: "low"; index: number }',
        '  | ({ kind: "normal" } & DecodedNormalData)',
        '  | { kind: "superior"; index: number }',
        '  | { kind: "magic"; prefix?: number; suffix?: number }',
        '  | { kind: "set"; row?: number }',
        '  | { kind: "rare"; name1?: number; name2?: number; affixes: (number | null)[] }',
        '  | { kind: "unique"; row?: number }',
        '  | { kind: "crafted"; name1?: number; name2?: number; affixes: (number | null)[] }',
        '  | { kind: "tempered"; name1?: number; name2?: number };',
        "",
        "/** One decoded item stat (`value` has `Save Add` already subtracted). */",
        "export interface DecodedItemStat {",
        "  id: number;",
        "  param: number;",
        "  value: number;",
        "}",
        "",
        "/** Full host-decoded representation of S2C `0x9C` (`ItemWorld`) or `0x9D` (`ItemOwned`) bitstreams. */",
        "export interface DecodedItem {",
        "  id: number;",
        "  action: number;",
        "  code?: string;",
        "  flags: number;",
        "  format: number;",
        "  mode: number;",
        "  position: DecodedItemPosition;",
        "  n_socketed?: number;",
        "  ilvl?: number;",
        "  quality?: number;",
        "  gfx?: number;",
        "  auto_affix?: number;",
        "  quality_data?: DecodedQualityData;",
        "  runeword?: number;",
        "  ear?: DecodedEar;",
        "  personal_name?: string;",
        "  defense?: number;",
        "  durability?: number;",
        "  max_durability?: number;",
        "  quantity?: number;",
        "  gold?: number;",
        "  quest_difficulty?: number;",
        "  sockets?: number;",
        "  set_mask?: number;",
        "  stats: DecodedItemStat[];",
        "  set_stats?: DecodedItemStat[][];",
        "  runeword_stats?: DecodedItemStat[];",
        "}",
        "",
        "/** Decoded unique/champion/superunique monster metadata from S2C `0xAC` (`AssignNpc`). */",
        "export interface DecodedUniqueInfo {",
        "  champion: boolean;",
        "  unique: boolean;",
        "  superunique: boolean;",
        "  minion: boolean;",
        "  ghostly: boolean;",
        "  superunique_id?: number;",
        "  umods: number[];",
        "  name_seed: number;",
        "  hireling_owner?: number;",
        "}",
        "",
        "/** One decoded `SEND_OTHER` monster stat from S2C `0xAC` (`AssignNpc`). */",
        "export interface DecodedSentStat {",
        "  stat: number;",
        "  param: number;",
        "  value: number;",
        "}",
        "",
        "/** Host-decoded S2C `0xAC` (`AssignNpc`) tail bitstream. */",
        "export interface DecodedAssignBits {",
        "  mode: number;",
        "  components?: number[];",
        "  unique?: DecodedUniqueInfo;",
        "  stored_owner?: number;",
        "  stats: DecodedSentStat[];",
        "  padding_bits: number;",
        "}",
        "",
        "/** One host-decoded stat entry from S2C `0xA8` (`SetState`) or `0xAA` (`AddState`). */",
        "export interface DecodedStateStat {",
        "  stat: number;",
        "  param: number;",
        "  value: number;",
        "}",
        "",
        "/** One host-decoded state entry inside S2C `0xAA` (`AddState`). */",
        "export interface DecodedUnitState {",
        "  state: number;",
        "  stats?: DecodedStateStat[];",
        "}",
        "",
    ]

    for elem_name, fields in sorted(model.elements.items()):
        lines.append(f"/** Catalogue list element `{elem_name}`. */")
        lines.append(f"export interface {elem_name} {{")
        for f in fields:
            lines.append(f"  {f.name}: {rust_to_ts_type(f.rust_type)};")
        lines.append("}")
        lines.append("")

    # Opcode constants
    lines.append("/** Client-to-server D2GS opcodes (`0x00..=0xFF`). */")
    lines.append("export const C2S_OPCODE = {")
    for pkt in model.c2s:
        lines.append(f"  {pkt.pascal_name}: 0x{pkt.opcode:02X},")
    lines.append("} as const;")
    lines.append("export type C2SOpcode = (typeof C2S_OPCODE)[keyof typeof C2S_OPCODE];")
    lines.append("")

    lines.append("/** Server-to-client D2GS opcodes (`0x00..=0xFF`). */")
    lines.append("export const S2C_OPCODE = {")
    for pkt in model.s2c:
        lines.append(f"  {pkt.pascal_name}: 0x{pkt.opcode:02X},")
    lines.append("} as const;")
    lines.append("export type S2COpcode = (typeof S2C_OPCODE)[keyof typeof S2C_OPCODE];")
    lines.append("")

    # C2S interfaces
    lines.append("// ---------------------------------------------------------------------------")
    lines.append("// Client-to-Server (C2S) packet interfaces")
    lines.append("// ---------------------------------------------------------------------------")
    lines.append("")
    for pkt in model.c2s:
        tname = _packet_type_name(pkt)
        doc = f"C2S `0x{pkt.opcode:02X}` `{pkt.snake_name}` ({pkt.status})."
        if pkt.note:
            doc += f" {sanitize_doc(pkt.note)}"
        lines.append(f"/** {doc} */")
        lines.append(f"export interface {tname} {{")
        for f in pkt.fields:
            lines.append(ts_field_decl(f))
        lines.append("}")
        lines.append("")

    # S2C interfaces
    lines.append("// ---------------------------------------------------------------------------")
    lines.append("// Server-to-Client (S2C) packet interfaces")
    lines.append("// ---------------------------------------------------------------------------")
    lines.append("")
    for pkt in model.s2c:
        tname = _packet_type_name(pkt)
        doc = f"S2C `0x{pkt.opcode:02X}` `{pkt.snake_name}` ({pkt.status})."
        if pkt.note:
            doc += f" {sanitize_doc(pkt.note)}"
        lines.append(f"/** {doc} */")
        lines.append(f"export interface {tname} {{")
        for f in pkt.fields:
            lines.append(ts_field_decl(f))
        lines.append("}")
        lines.append("")

    # Opcode -> interface maps
    lines.append("/** Map from C2S opcode to its typed packet interface. */")
    lines.append("export interface C2SPacketMap {")
    for pkt in model.c2s:
        lines.append(f"  [C2S_OPCODE.{pkt.pascal_name}]: {_packet_type_name(pkt)};")
    lines.append("}")
    lines.append("")

    lines.append("/** Map from S2C opcode to its typed packet interface. */")
    lines.append("export interface S2CPacketMap {")
    for pkt in model.s2c:
        lines.append(f"  [S2C_OPCODE.{pkt.pascal_name}]: {_packet_type_name(pkt)};")
    lines.append("}")
    lines.append("")

    # Envelope encoders / decoders matching `d2_gs::mod_packets` serde JSON representation 100%
    lines.append("/** Wrap a flat typed C2S packet object in the exact `d2_gs::ClientMessage` serde JSON envelope. */")
    lines.append("export function encodeC2SEnvelope<K extends C2SOpcode>(opcode: K, packet: C2SPacketMap[K]): unknown {")
    lines.append("  // eslint-disable-next-line @typescript-eslint/no-explicit-any")
    lines.append("  const p = packet as any;")
    lines.append("  switch (opcode) {")
    for pkt in model.c2s:
        lines.append(_ts_encode_envelope_case(pkt).replace("packet", "p"))
    lines.append('    default: throw new Error(`Unsupported C2S opcode 0x${Number(opcode).toString(16)}`);')
    lines.append("  }")
    lines.append("}")
    lines.append("")

    lines.append("/** Unwrap a `d2_gs::ClientMessage` serde JSON object into the flat typed C2S packet interface. */")
    lines.append("export function decodeC2SEnvelope<K extends C2SOpcode>(opcode: K, envelope: unknown): C2SPacketMap[K] {")
    lines.append("  // eslint-disable-next-line @typescript-eslint/no-explicit-any")
    lines.append("  const raw = envelope as any;")
    lines.append("  switch (opcode) {")
    for pkt in model.c2s:
        lines.append(_ts_decode_envelope_case(pkt))
    lines.append('    default: throw new Error(`Unsupported C2S opcode 0x${Number(opcode).toString(16)}`);')
    lines.append("  }")
    lines.append("}")
    lines.append("")

    lines.append("/** Wrap a flat typed S2C packet object in the exact `d2_gs::ServerMessage` serde JSON envelope. */")
    lines.append("export function encodeS2CEnvelope<K extends S2COpcode>(opcode: K, packet: S2CPacketMap[K]): unknown {")
    lines.append("  // eslint-disable-next-line @typescript-eslint/no-explicit-any")
    lines.append("  const p = packet as any;")
    lines.append("  switch (opcode) {")
    for pkt in model.s2c:
        lines.append(_ts_encode_envelope_case(pkt).replace("packet", "p"))
    lines.append('    default: throw new Error(`Unsupported S2C opcode 0x${Number(opcode).toString(16)}`);')
    lines.append("  }")
    lines.append("}")
    lines.append("")

    lines.append("/** Unwrap a `d2_gs::ServerMessage` serde JSON object into the flat typed S2C packet interface. */")
    lines.append("export function decodeS2CEnvelope<K extends S2COpcode>(opcode: K, envelope: unknown): S2CPacketMap[K] {")
    lines.append("  // eslint-disable-next-line @typescript-eslint/no-explicit-any")
    lines.append("  const raw = envelope as any;")
    lines.append("  switch (opcode) {")
    for pkt in model.s2c:
        lines.append(_ts_decode_envelope_case(pkt))
    lines.append('    default: throw new Error(`Unsupported S2C opcode 0x${Number(opcode).toString(16)}`);')
    lines.append("  }")
    lines.append("}")
    lines.append("")
    return "\n".join(lines)


def render_ts_sdk(model: ProtocolModel) -> str:
    collisions = _colliding_names(model)
    lines: list[str] = [
        "// @generated by `python tools/gen_mod_sdk.py` from `d2-proto`; do not edit manually.",
        "",
        "import {",
        "  D2RHostBridge,",
        "  HookPhase,",
        "  LogLevel,",
        "  ModNetTargetKind,",
        "  PacketDirection,",
        "  PacketVerdictCode,",
        "  TileCoord,",
        "  WorldUnitSnapshot,",
        "  decodeUtf8,",
        "  encodeUtf8,",
        "  stringToByteArray,",
        '} from "./abi";',
        "import {",
        "  C2S_OPCODE,",
        "  C2SCastAt,",
        "  C2SCastOn,",
        "  C2SOpcode,",
        "  C2SPacketMap,",
        "  CastHand,",
        "  CastRepeat,",
        "  S2C_OPCODE,",
        "  S2COpcode,",
        "  S2CPacketMap,",
        "  decodeC2SEnvelope,",
        "  decodeS2CEnvelope,",
        "  encodeC2SEnvelope,",
        "  encodeS2CEnvelope,",
        '} from "./packets";',
        "",
        'export * from "./abi";',
        'export * from "./packets";',
        "",
        "/** Target descriptor for outbound `0xEC` mod messages and injected D2GS packets. */",
        "export interface ModNetTarget {",
        "  readonly kind: ModNetTargetKind;",
        "  readonly targetId: number;",
        "}",
        "",
        "export const ModNetTarget = {",
        "  /** Server -> single player identified by that player's live unit ID. */",
        "  player(unitId: number): ModNetTarget {",
        "    return { kind: ModNetTargetKind.Player, targetId: unitId >>> 0 };",
        "  },",
        "  /** Server -> broadcast to every in-game player. */",
        "  broadcast(): ModNetTarget {",
        "    return { kind: ModNetTargetKind.Broadcast, targetId: 0 };",
        "  },",
        "  /** Client -> server. */",
        "  server(): ModNetTarget {",
        "    return { kind: ModNetTargetKind.Server, targetId: 0 };",
        "  },",
        "} as const;",
        "",
        "/** Typed verdict returned by every `on*` packet callback. */",
        "export type PacketVerdict<T> =",
        "  | { readonly code: PacketVerdictCode.Allow }",
        "  | { readonly code: PacketVerdictCode.Block }",
        "  | { readonly code: PacketVerdictCode.Modify; readonly packet: T };",
        "",
        "export const PacketVerdict = {",
        "  /** Forward the packet unchanged (zero re-deserialization on the Wasm boundary). */",
        "  allow<T = never>(): PacketVerdict<T> {",
        "    return { code: PacketVerdictCode.Allow };",
        "  },",
        "  /** Suppress/drop the packet completely. */",
        "  block<T = never>(): PacketVerdict<T> {",
        "    return { code: PacketVerdictCode.Block };",
        "  },",
        "  /** Replace the packet with mutated fields and re-encode via `d2-gs`. */",
        "  modify<T>(packet: T): PacketVerdict<T> {",
        "    return { code: PacketVerdictCode.Modify, packet };",
        "  },",
        "} as const;",
        "",
        "/** Metadata passed alongside every decoded packet callback. */",
        "export interface PacketContext {",
        "  readonly direction: PacketDirection;",
        "  readonly opcode: number;",
        "  readonly peerId: number;",
        "}",
        "",
        "export type PacketHandler<T> = (ctx: PacketContext, packet: T) => PacketVerdict<T>;",
        "export type NetMessageHandler = (senderId: number, channelId: number, payload: Uint8Array) => void;",
        "",
        "type RawPacketHandler = (ctx: PacketContext, envelope: unknown) => PacketVerdict<unknown>;",
        "",
        "function castPointOpcode(hand: CastHand, repeat: CastRepeat): C2SOpcode {",
        '  if (hand === "Left") {',
        '    return repeat === "Press" ? C2S_OPCODE.LeftSkillAt : C2S_OPCODE.LeftSkillAtHeld;',
        "  }",
        '  return repeat === "Press" ? C2S_OPCODE.RightSkillAt : C2S_OPCODE.RightSkillAtHeld;',
        "}",
        "",
        "function castUnitOpcode(hand: CastHand, repeat: CastRepeat, stand: boolean): C2SOpcode {",
        '  if (hand === "Left") {',
        '    if (repeat === "Press") return stand ? C2S_OPCODE.LeftSkillOnStand : C2S_OPCODE.LeftSkillOn;',
        "    return stand ? C2S_OPCODE.LeftSkillOnStandHeld : C2S_OPCODE.LeftSkillOnHeld;",
        "  }",
        '  if (repeat === "Press") return stand ? C2S_OPCODE.RightSkillOnStand : C2S_OPCODE.RightSkillOn;',
        "  return stand ? C2S_OPCODE.RightSkillOnStandHeld : C2S_OPCODE.RightSkillOnHeld;",
        "}",
        "",
        "/** High-level typed Wasm mod runtime wrapping all `d2r_host` calls and D2GS packets. */",
        "export class D2RMod {",
        "  private readonly host: D2RHostBridge;",
        "  private readonly c2sHandlers = new Map<number, RawPacketHandler[]>();",
        "  private readonly s2cHandlers = new Map<number, RawPacketHandler[]>();",
        "  private readonly netHandlers: NetMessageHandler[] = [];",
        "",
        "  constructor(host: D2RHostBridge) {",
        "    this.host = host;",
        "  }",
        "",
        "  // -------------------------------------------------------------------------",
        "  // Logging, Assets, and Engine/Data Hooks",
        "  // -------------------------------------------------------------------------",
        "",
        "  log(level: LogLevel, message: string): void { this.host.log(level, message); }",
        "  logError(message: string): void { this.host.log(LogLevel.Error, message); }",
        "  logWarn(message: string): void { this.host.log(LogLevel.Warn, message); }",
        "  logInfo(message: string): void { this.host.log(LogLevel.Info, message); }",
        "  logDebug(message: string): void { this.host.log(LogLevel.Debug, message); }",
        "  readAsset(virtualPath: string): Uint8Array | null { return this.host.readAsset(virtualPath); }",
        "  registerHook(hookId: string, phase: HookPhase, priority: number, callbackId: number): bigint {",
        "    return this.host.registerHook(hookId, phase, priority, callbackId);",
        "  }",
        "  deregisterHook(handleId: bigint): boolean { return this.host.deregisterHook(handleId); }",
        "  dispatchHook(hookId: string, payloadJson: string): string | null {",
        "    return this.host.dispatchHook(hookId, payloadJson);",
        "  }",
        "",
        "  // -------------------------------------------------------------------------",
        "  // Dynamic `0xEC` Mod Channels",
        "  // -------------------------------------------------------------------------",
        "",
        "  /** Returns this mod's dynamically assigned non-zero `u16` channel ID (`0` if unassigned). */",
        "  getModChannelId(): number {",
        "    return this.host.getModChannelId();",
        "  }",
        "",
        "  /** Sends a raw binary payload on `0xEC` (`channelId = 0` uses this mod's assigned channel). */",
        "  sendModMessage(target: ModNetTarget, payload: Uint8Array, channelId = 0): number {",
        "    return this.host.sendModMessage(target.kind, target.targetId, channelId, payload);",
        "  }",
        "",
        "  /** Sends a UTF-8 JSON payload on `0xEC` (`channelId = 0` uses this mod's assigned channel). */",
        "  sendModJson(target: ModNetTarget, value: unknown, channelId = 0): number {",
        "    return this.sendModMessage(target, encodeUtf8(JSON.stringify(value)), channelId);",
        "  }",
        "",
        "  /** Registers a handler for inbound `0xEC` mod-channel messages. */",
        "  onNetMessage(handler: NetMessageHandler): void {",
        "    this.netHandlers.push(handler);",
        "  }",
        "",
        "  /** Registers a typed JSON handler for inbound `0xEC` mod-channel messages. */",
        "  onNetJson<T>(handler: (senderId: number, channelId: number, value: T) => void): void {",
        "    this.onNetMessage((senderId, channelId, payload) => {",
        "      handler(senderId, channelId, JSON.parse(decodeUtf8(payload)) as T);",
        "    });",
        "  }",
        "",
        "  // -------------------------------------------------------------------------",
        "  // Authoritative World Queries & Corpse Transport",
        "  // -------------------------------------------------------------------------",
        "",
        "  /** Queries all live monsters and corpses in the authoritative game world on-demand. */",
        "  queryMonstersAndCorpses(): WorldUnitSnapshot[] {",
        "    const raw = this.host.queryMonstersAndCorpsesJson();",
        "    if (raw === null || raw.length === 0) {",
        "      return [];",
        "    }",
        "    return JSON.parse(raw) as WorldUnitSnapshot[];",
        "  }",
        "",
        "  /** Sets or clears the authoritative airborne state on a dead monster corpse. */",
        "  setCorpseAirborne(unitId: number, airborne: boolean): boolean {",
        "    return this.host.setCorpseAirborne(unitId >>> 0, airborne) > 0;",
        "  }",
        "",
        "  /** Snaps an airborne corpse to the nearest walkable tile near `(targetX, targetY)`. */",
        "  landCorpse(unitId: number, targetX: number, targetY: number): TileCoord | null {",
        "    return this.host.landCorpse(unitId >>> 0, targetX | 0, targetY | 0);",
        "  }",
        "",
        "  // -------------------------------------------------------------------------",
        "  // Core Generic Packet Subscription, Injection, and Guest Entry Dispatch",
        "  // -------------------------------------------------------------------------",
        "",
        "  onC2SPacket<K extends C2SOpcode>(opcode: K, handler: PacketHandler<C2SPacketMap[K]>): void {",
        "    let list = this.c2sHandlers.get(opcode);",
        "    if (!list) {",
        "      list = [];",
        "      this.c2sHandlers.set(opcode, list);",
        "      this.host.subscribePacket(PacketDirection.C2S, opcode);",
        "    }",
        "    list.push((ctx, envelope) => {",
        "      const decoded = decodeC2SEnvelope(opcode, envelope);",
        "      const verdict = handler(ctx, decoded);",
        "      if (verdict.code === PacketVerdictCode.Modify) {",
        "        return PacketVerdict.modify(encodeC2SEnvelope(opcode, verdict.packet));",
        "      }",
        "      return verdict;",
        "    });",
        "  }",
        "",
        "  onS2CPacket<K extends S2COpcode>(opcode: K, handler: PacketHandler<S2CPacketMap[K]>): void {",
        "    let list = this.s2cHandlers.get(opcode);",
        "    if (!list) {",
        "      list = [];",
        "      this.s2cHandlers.set(opcode, list);",
        "      this.host.subscribePacket(PacketDirection.S2C, opcode);",
        "    }",
        "    list.push((ctx, envelope) => {",
        "      const decoded = decodeS2CEnvelope(opcode, envelope);",
        "      const verdict = handler(ctx, decoded);",
        "      if (verdict.code === PacketVerdictCode.Modify) {",
        "        return PacketVerdict.modify(encodeS2CEnvelope(opcode, verdict.packet));",
        "      }",
        "      return verdict;",
        "    });",
        "  }",
        "",
        "  sendC2SPacket<K extends C2SOpcode>(target: ModNetTarget, opcode: K, packet: C2SPacketMap[K]): number {",
        "    const json = JSON.stringify(encodeC2SEnvelope(opcode, packet));",
        "    return this.host.sendPacket(target.kind, target.targetId, opcode, json);",
        "  }",
        "",
        "  sendS2CPacket<K extends S2COpcode>(target: ModNetTarget, opcode: K, packet: S2CPacketMap[K]): number {",
        "    const json = JSON.stringify(encodeS2CEnvelope(opcode, packet));",
        "    return this.host.sendPacket(target.kind, target.targetId, opcode, json);",
        "  }",
        "",
        "  /** Entry point to wire directly from exported `d2r_mod_on_packet`. */",
        "  handlePacket(dir: PacketDirection, opcode: number, peerId: number, jsonText: string): PacketVerdictCode {",
        "    const table = dir === PacketDirection.C2S ? this.c2sHandlers : this.s2cHandlers;",
        "    const handlers = table.get(opcode);",
        "    if (!handlers || handlers.length === 0) {",
        "      return PacketVerdictCode.Allow;",
        "    }",
        "    let current: unknown = JSON.parse(jsonText);",
        "    let modified = false;",
        "    const ctx: PacketContext = { direction: dir, opcode, peerId };",
        "    for (const handler of handlers) {",
        "      const verdict = handler(ctx, current);",
        "      if (verdict.code === PacketVerdictCode.Block) {",
        "        return PacketVerdictCode.Block;",
        "      }",
        "      if (verdict.code === PacketVerdictCode.Modify) {",
        "        current = verdict.packet;",
        "        modified = true;",
        "      }",
        "    }",
        "    if (modified) {",
        "      this.host.setPacketOutput(JSON.stringify(current));",
        "      return PacketVerdictCode.Modify;",
        "    }",
        "    return PacketVerdictCode.Allow;",
        "  }",
        "",
        "  /** Entry point to wire directly from exported `d2r_mod_on_net_message`. */",
        "  handleNetMessage(senderId: number, channelId: number, payload: Uint8Array): number {",
        "    for (const handler of this.netHandlers) {",
        "      handler(senderId, channelId, payload);",
        "    }",
        "    return 0;",
        "  }",
        "",
        "  // -------------------------------------------------------------------------",
        "  // Ergonomic High-Level Helpers (Multi-Opcode Casts & UTF-8 Chat)",
        "  // -------------------------------------------------------------------------",
        "",
        "  /** Subscribe to all four C2S point-cast opcodes (`0x05`, `0x08`, `0x0C`, `0x0F`). */",
        "  onCastAt(handler: PacketHandler<C2SCastAt>): void {",
        "    const specs: ReadonlyArray<readonly [C2SOpcode, CastHand, CastRepeat]> = [",
        '      [C2S_OPCODE.LeftSkillAt, "Left", "Press"],',
        '      [C2S_OPCODE.LeftSkillAtHeld, "Left", "Held"],',
        '      [C2S_OPCODE.RightSkillAt, "Right", "Press"],',
        '      [C2S_OPCODE.RightSkillAtHeld, "Right", "Held"],',
        "    ];",
        "    for (const [op, hand, repeat] of specs) {",
        "      this.onC2SPacket(op, (ctx, pkt) => {",
        "        const res = handler(ctx, { hand, repeat, x: pkt.x, y: pkt.y });",
        "        if (res.code === PacketVerdictCode.Modify) {",
        "          return PacketVerdict.modify({ x: res.packet.x, y: res.packet.y });",
        "        }",
        "        return res.code === PacketVerdictCode.Block ? PacketVerdict.block() : PacketVerdict.allow();",
        "      });",
        "    }",
        "  }",
        "",
        "  /** Subscribe to all eight C2S unit-cast opcodes (`0x06`, `0x07`, `0x09`, `0x0A`, `0x0D`, `0x0E`, `0x10`, `0x11`). */",
        "  onCastOn(handler: PacketHandler<C2SCastOn>): void {",
        "    const specs: ReadonlyArray<readonly [C2SOpcode, CastHand, CastRepeat, boolean]> = [",
        '      [C2S_OPCODE.LeftSkillOn, "Left", "Press", false],',
        '      [C2S_OPCODE.LeftSkillOnStand, "Left", "Press", true],',
        '      [C2S_OPCODE.LeftSkillOnHeld, "Left", "Held", false],',
        '      [C2S_OPCODE.LeftSkillOnStandHeld, "Left", "Held", true],',
        '      [C2S_OPCODE.RightSkillOn, "Right", "Press", false],',
        '      [C2S_OPCODE.RightSkillOnStand, "Right", "Press", true],',
        '      [C2S_OPCODE.RightSkillOnHeld, "Right", "Held", false],',
        '      [C2S_OPCODE.RightSkillOnStandHeld, "Right", "Held", true],',
        "    ];",
        "    for (const [op, hand, repeat, stand] of specs) {",
        "      this.onC2SPacket(op, (ctx, pkt) => {",
        "        const res = handler(ctx, { hand, repeat, stand, unit_type: pkt.unit_type, unit_id: pkt.unit_id });",
        "        if (res.code === PacketVerdictCode.Modify) {",
        "          return PacketVerdict.modify({ unit_type: res.packet.unit_type, unit_id: res.packet.unit_id });",
        "        }",
        "        return res.code === PacketVerdictCode.Block ? PacketVerdict.block() : PacketVerdict.allow();",
        "      });",
        "    }",
        "  }",
        "",
        "  /** Inject a C2S point cast (`0x05`/`0x08`/`0x0C`/`0x0F`). */",
        "  sendCastAt(target: ModNetTarget, cast: C2SCastAt): number {",
        "    const op = castPointOpcode(cast.hand, cast.repeat);",
        "    return this.sendC2SPacket(target, op, { x: cast.x, y: cast.y });",
        "  }",
        "",
        "  /** Inject a C2S unit cast (`0x06`..`0x11`). */",
        "  sendCastOn(target: ModNetTarget, cast: C2SCastOn): number {",
        "    const op = castUnitOpcode(cast.hand, cast.repeat, cast.stand);",
        "    return this.sendC2SPacket(target, op, { unit_type: cast.unit_type, unit_id: cast.unit_id });",
        "  }",
        "",
        "  /** Convenience wrapper for C2S `0x15` chat using JS strings instead of raw UTF-8 byte arrays. */",
        '  sendChatText(target: ModNetTarget, message: string, chatType = 1, recipient = ""): number {',
        "    return this.sendC2SChat(target, {",
        "      chat_type: chatType,",
        "      language: 0,",
        "      message: stringToByteArray(message),",
        "      target: recipient.length > 0 ? stringToByteArray(recipient) : [],",
        "      extra: [],",
        "    });",
        "  }",
        "",
        "  /** Convenience wrapper for S2C `0x26` chat broadcast/reply using JS strings. */",
        "  sendServerChatText(",
        "    target: ModNetTarget,",
        "    senderName: string,",
        "    message: string,",
        "    chatType = 1,",
        "    messageColor = 0,",
        "    nameColor = 0,",
        "  ): number {",
        "    return this.sendS2CChat(target, {",
        "      chat_type: chatType,",
        "      language: 0,",
        "      unit_type: 0,",
        "      unit_id: 0,",
        "      message_color: messageColor,",
        "      name_color: nameColor,",
        "      name: stringToByteArray(senderName),",
        "      message: stringToByteArray(message),",
        "    });",
        "  }",
        "",
        "  // -------------------------------------------------------------------------",
        "  // Auto-Generated Per-Opcode C2S Callbacks & `send*` Helpers",
        "  // -------------------------------------------------------------------------",
        "",
    ]

    for pkt in model.c2s:
        p = pkt.pascal_name
        t = _packet_type_name(pkt)
        lines.append(f"  /** Subscribe to C2S `0x{pkt.opcode:02X}` `{pkt.snake_name}`. */")
        lines.append(f"  onC2S{p}(handler: PacketHandler<C2SPacketMap[typeof C2S_OPCODE.{p}]>): void {{")
        lines.append(f"    this.onC2SPacket(C2S_OPCODE.{p}, handler);")
        lines.append("  }")
        if pkt.snake_name not in collisions or pkt.snake_name in ("chat", "quest_log"):
            lines.append(f"  /** Alias for `onC2S{p}` (C2S `0x{pkt.opcode:02X}`). */")
            lines.append(f"  on{p}(handler: PacketHandler<C2SPacketMap[typeof C2S_OPCODE.{p}]>): void {{")
            lines.append(f"    this.onC2S{p}(handler);")
            lines.append("  }")
        lines.append(f"  /** Send typed C2S `0x{pkt.opcode:02X}` `{pkt.snake_name}` via `d2-gs`. */")
        lines.append(f"  sendC2S{p}(target: ModNetTarget, packet: C2SPacketMap[typeof C2S_OPCODE.{p}]): number {{")
        lines.append(f"    return this.sendC2SPacket(target, C2S_OPCODE.{p}, packet);")
        lines.append("  }")
        if pkt.snake_name not in collisions or pkt.snake_name in ("chat", "quest_log"):
            lines.append(f"  /** Alias for `sendC2S{p}` (C2S `0x{pkt.opcode:02X}`). */")
            lines.append(f"  send{p}(target: ModNetTarget, packet: C2SPacketMap[typeof C2S_OPCODE.{p}]): number {{")
            lines.append(f"    return this.sendC2S{p}(target, packet);")
            lines.append("  }")
        _ = t

    lines.extend(
        [
            "",
            "  // -------------------------------------------------------------------------",
            "  // Auto-Generated Per-Opcode S2C Callbacks & `send*` Helpers",
            "  // -------------------------------------------------------------------------",
            "",
        ]
    )

    for pkt in model.s2c:
        p = pkt.pascal_name
        lines.append(f"  /** Subscribe to S2C `0x{pkt.opcode:02X}` `{pkt.snake_name}`. */")
        lines.append(f"  onS2C{p}(handler: PacketHandler<S2CPacketMap[typeof S2C_OPCODE.{p}]>): void {{")
        lines.append(f"    this.onS2CPacket(S2C_OPCODE.{p}, handler);")
        lines.append("  }")
        if pkt.snake_name not in collisions:
            lines.append(f"  /** Alias for `onS2C{p}` (S2C `0x{pkt.opcode:02X}`). */")
            lines.append(f"  on{p}(handler: PacketHandler<S2CPacketMap[typeof S2C_OPCODE.{p}]>): void {{")
            lines.append(f"    this.onS2C{p}(handler);")
            lines.append("  }")
        lines.append(f"  /** Send typed S2C `0x{pkt.opcode:02X}` `{pkt.snake_name}` via `d2-gs`. */")
        lines.append(f"  sendS2C{p}(target: ModNetTarget, packet: S2CPacketMap[typeof S2C_OPCODE.{p}]): number {{")
        lines.append(f"    return this.sendS2CPacket(target, S2C_OPCODE.{p}, packet);")
        lines.append("  }")
        if pkt.snake_name not in collisions:
            lines.append(f"  /** Alias for `sendS2C{p}` (S2C `0x{pkt.opcode:02X}`). */")
            lines.append(f"  send{p}(target: ModNetTarget, packet: S2CPacketMap[typeof S2C_OPCODE.{p}]): number {{")
            lines.append(f"    return this.sendS2C{p}(target, packet);")
            lines.append("  }")

    lines.append("}")
    lines.append("")
    return "\n".join(lines)


def render_assemblyscript_host(model: ProtocolModel) -> str:
    abi = model.abi
    lines: list[str] = [
        "// @generated by `python tools/gen_mod_sdk.py` from `d2-proto`; do not edit manually.",
        "// Native AssemblyScript Core Wasm bindings (`d2r_host` imports + linear-memory exports).",
        "// Compile a mod importing this file with:",
        "//   asc mod.ts -o mod.wasm --optimize --runtime minimal --exportRuntime",
        "",
        "export const PACKET_DIR_C2S: i32 = 0;",
        "export const PACKET_DIR_S2C: i32 = 1;",
        "",
        "export const VERDICT_ALLOW: i32 = 0;",
        "export const VERDICT_BLOCK: i32 = 1;",
        "export const VERDICT_MODIFY: i32 = 2;",
        "",
        "export const TARGET_PLAYER: i32 = 0;",
        "export const TARGET_BROADCAST: i32 = 1;",
        "export const TARGET_SERVER: i32 = 2;",
        "",
        "export const PHASE_BEFORE: i32 = 0;",
        "export const PHASE_REPLACE: i32 = 1;",
        "export const PHASE_AFTER: i32 = 2;",
        "",
        "export const LOG_ERROR: i32 = 0;",
        "export const LOG_WARN: i32 = 1;",
        "export const LOG_INFO: i32 = 2;",
        "export const LOG_DEBUG: i32 = 3;",
        "",
        f"export const MOD_MESSAGE_OPCODE: u32 = 0x{abi.mod_message_opcode:02X};",
        f"export const MAX_MOD_MESSAGE_PAYLOAD: i32 = {abi.max_mod_message_payload};",
        f"export const MAX_MOD_PACKET_JSON: i32 = {abi.max_mod_packet_json};",
        "",
        "// ---------------------------------------------------------------------------",
        "// D2GS Opcode Constants",
        "// ---------------------------------------------------------------------------",
        "",
        "export namespace C2S {",
    ]
    for pkt in model.c2s:
        lines.append(f"  export const {pkt.pascal_name}: u32 = 0x{pkt.opcode:02X};")
    lines.append("}")
    lines.append("")
    lines.append("export namespace S2C {")
    for pkt in model.s2c:
        lines.append(f"  export const {pkt.pascal_name}: u32 = 0x{pkt.opcode:02X};")
    lines.append("}")
    lines.append("")
    lines.extend(
        [
            "// ---------------------------------------------------------------------------",
            "// Host-Decoded .txt Bitstream JSON Fields (S2C 0x9C/0x9D, 0xAC, 0xA8, 0xAA)",
            "// ---------------------------------------------------------------------------",
            "// When the host has game .txt tables loaded, inbound S2C JSON envelopes carry",
            "// named decoded fields alongside raw wire bytes, and returning VERDICT_MODIFY",
            "// re-encodes those decoded fields back into exact wire bitstreams:",
            "//   - 0x9C ItemWorld / 0x9D ItemOwned -> `decoded` (DecodedItem + stats[])",
            "//   - 0xAC AssignNpc                  -> `decoded` (DecodedAssignBits)",
            "//   - 0xA8 SetState                   -> `decoded_stats` (DecodedStateStat[])",
            "//   - 0xAA AddState                   -> `decoded_states` (DecodedUnitState[])",
            "",
            "export namespace HostDecodedField {",
            '  export const ItemWorld: string = "decoded";',
            '  export const ItemOwned: string = "decoded";',
            '  export const AssignNpc: string = "decoded";',
            '  export const SetState: string = "decoded_stats";',
            '  export const AddState: string = "decoded_states";',
            "}",
            "",
            "export function isHostDecodedS2cOpcode(opcode: u32): bool {",
            "  return (",
            "    opcode == S2C.ItemWorld ||",
            "    opcode == S2C.ItemOwned ||",
            "    opcode == S2C.AssignNpc ||",
            "    opcode == S2C.SetState ||",
            "    opcode == S2C.AddState",
            "  );",
            "}",
            "",
        ]
    )
    lines.append("// ---------------------------------------------------------------------------")
    lines.append("// Raw `d2r_host` Core Wasm Imports")
    lines.append("// ---------------------------------------------------------------------------")
    lines.append("")
    for name, params, ret in EXPECTED_HOST_IMPORTS:
        as_params = ", ".join(f"{to_camel(p)}: {rust_to_as_type(t)}" for p, t in params)
        as_ret = rust_to_as_type(ret)
        lines.append(f'@external("d2r_host", "{name}")')
        lines.append(f"export declare function host_{name}({as_params}): {as_ret};")
        lines.append("")

    lines.extend(
        [
            "// ---------------------------------------------------------------------------",
            "// Guest Allocator Exports Required by `d2-mod`",
            "// ---------------------------------------------------------------------------",
            "",
            "export function d2r_mod_alloc(len: i32): i32 {",
            "  if (len <= 0) return 0;",
            "  return changetype<i32>(heap.alloc(<usize>len));",
            "}",
            "",
            "export function d2r_mod_dealloc(ptr: i32, _len: i32): void {",
            "  if (ptr > 0) heap.free(<usize>ptr);",
            "}",
            "",
            "// ---------------------------------------------------------------------------",
            "// Safe AssemblyScript Convenience Wrappers",
            "// ---------------------------------------------------------------------------",
            "",
            "export function readUtf8(ptr: i32, len: i32): string {",
            "  if (ptr <= 0 || len <= 0) return \"\";",
            "  return String.UTF8.decodeUnsafe(<usize>ptr, <usize>len, false);",
            "}",
            "",
            "export function logMessage(level: i32, message: string): void {",
            "  const buf = String.UTF8.encode(message, false);",
            "  host_log(level, changetype<i32>(buf), buf.byteLength);",
            "}",
            "",
            "export function subscribePacket(dir: i32, opcode: u32): i32 {",
            "  return host_subscribe_packet(dir, opcode);",
            "}",
            "",
            "export function setPacketOutputJson(json: string): i32 {",
            "  const buf = String.UTF8.encode(json, false);",
            "  return host_set_packet_output(changetype<i32>(buf), buf.byteLength);",
            "}",
            "",
            "export function sendPacketJson(targetKind: i32, targetId: u32, opcode: u32, json: string): i32 {",
            "  const buf = String.UTF8.encode(json, false);",
            "  return host_send_packet(targetKind, targetId, opcode, changetype<i32>(buf), buf.byteLength);",
            "}",
            "",
            "export function sendModMessageBytes(targetKind: i32, targetId: u32, channelId: u32, payload: Uint8Array): i32 {",
            "  return host_send_mod_message(targetKind, targetId, channelId, changetype<i32>(payload.dataStart), payload.byteLength);",
            "}",
            "",
            "export function sendModMessageUtf8(targetKind: i32, targetId: u32, channelId: u32, text: string): i32 {",
            "  const buf = String.UTF8.encode(text, false);",
            "  return host_send_mod_message(targetKind, targetId, channelId, changetype<i32>(buf), buf.byteLength);",
            "}",
            "",
            "export function queryMonstersAndCorpsesJson(): string {",
            "  const needed = host_query_monsters_and_corpses(0, 0);",
            "  if (needed <= 0) return \"[]\";",
            "  const buf = new ArrayBuffer(needed);",
            "  const written = host_query_monsters_and_corpses(changetype<i32>(buf), needed);",
            "  if (written <= 0) return \"[]\";",
            "  return String.UTF8.decodeUnsafe(changetype<usize>(buf), <usize>written, false);",
            "}",
            "",
            "export function setCorpseAirborne(unitId: u32, airborne: bool): bool {",
            "  return host_set_corpse_airborne(unitId, airborne ? 1 : 0) > 0;",
            "}",
            "",
            "export function landCorpse(unitId: u32, targetX: i32, targetY: i32): i64 {",
            "  return host_land_corpse(unitId, targetX, targetY);",
            "}",
            "",
        ]
    )
    return "\n".join(lines)


# ---------------------------------------------------------------------------
# Rust `wasm32` Zero-Dependency SDK Generators
# ---------------------------------------------------------------------------


def render_rust_abi(model: ProtocolModel) -> str:
    abi = model.abi
    lines: list[str] = [
        "//! @generated by `python tools/gen_mod_sdk.py` from `d2-proto`; do not edit manually.",
        "//!",
        "//! Low-level Core Wasm `d2r_host` imports and safe Rust hostcall wrappers.",
        "",
        "use crate::json::{JsonValue, get_bool, get_i32, get_u16, get_u32, get_u8};",
        "",
        f"pub const MOD_MANIFEST_OPCODE: u8 = 0x{abi.mod_manifest_opcode:02X};",
        f"pub const MOD_HANDSHAKE_OPCODE: u8 = 0x{abi.mod_handshake_opcode:02X};",
        f"pub const MOD_REJECT_OPCODE: u8 = 0x{abi.mod_reject_opcode:02X};",
        f"pub const MOD_MESSAGE_OPCODE: u8 = 0x{abi.mod_message_opcode:02X};",
        "",
        f"pub const MAX_MOD_MESSAGE_PAYLOAD: usize = {abi.max_mod_message_payload};",
        f"pub const MAX_MOD_PACKET_JSON: usize = {abi.max_mod_packet_json};",
        "",
        "#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]",
        "#[repr(i32)]",
        "pub enum PacketDirection {",
        "    C2S = 0,",
        "    S2C = 1,",
        "}",
        "",
        "impl PacketDirection {",
        "    pub const fn from_abi(value: i32) -> Option<Self> {",
        "        match value {",
        "            0 => Some(Self::C2S),",
        "            1 => Some(Self::S2C),",
        "            _ => None,",
        "        }",
        "    }",
        "}",
        "",
        "#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]",
        "#[repr(i32)]",
        "pub enum PacketVerdictCode {",
        "    Allow = 0,",
        "    Block = 1,",
        "    Modify = 2,",
        "}",
        "",
        "#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]",
        "pub enum ModNetTarget {",
        "    /// Server -> single player identified by that player's live unit ID.",
        "    Player(u32),",
        "    /// Server -> broadcast to every in-game player.",
        "    Broadcast,",
        "    /// Client -> server.",
        "    Server,",
        "}",
        "",
        "impl ModNetTarget {",
        "    pub const fn to_abi(self) -> (i32, u32) {",
        "        match self {",
        "            Self::Player(id) => (0, id),",
        "            Self::Broadcast => (1, 0),",
        "            Self::Server => (2, 0),",
        "        }",
        "    }",
        "}",
        "",
        "#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]",
        "#[repr(i32)]",
        "pub enum HookPhase {",
        "    Before = 0,",
        "    Replace = 1,",
        "    After = 2,",
        "}",
        "",
        "#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]",
        "#[repr(i32)]",
        "pub enum LogLevel {",
        "    Error = 0,",
        "    Warn = 1,",
        "    Info = 2,",
        "    Debug = 3,",
        "}",
        "",
        "#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]",
        "#[repr(u8)]",
        "pub enum UnitRarity {",
        "    Normal = 0,",
        "    Champion = 1,",
        "    Unique = 2,",
        "    SuperUnique = 3,",
        "    Minion = 4,",
        "}",
        "",
        "/// Authoritative snapshot of a live monster or corpse returned by `query_monsters_and_corpses`.",
        "#[derive(Clone, Debug, Default, PartialEq, Eq)]",
        "pub struct WorldUnitSnapshot {",
    ]
    for f in abi.world_unit_fields:
        lines.append(f"    pub {f.name}: {f.rust_type},")
    lines.extend(
        [
            "}",
            "",
            "impl WorldUnitSnapshot {",
            "    pub fn from_json(value: &JsonValue) -> Result<Self, String> {",
            "        let obj = value.as_object().ok_or_else(|| \"expected WorldUnitSnapshot object\".to_owned())?;",
            "        Ok(Self {",
        ]
    )
    for f in abi.world_unit_fields:
        getter = {
            "u8": "get_u8",
            "u16": "get_u16",
            "u32": "get_u32",
            "i32": "get_i32",
            "bool": "get_bool",
        }[f.rust_type]
        lines.append(f'            {f.name}: {getter}(obj, "{f.name}")?,')
    lines.extend(
        [
            "        })",
            "    }",
            "}",
            "",
            "#[cfg(target_arch = \"wasm32\")]",
            "#[link(wasm_import_module = \"d2r_host\")]",
            "unsafe extern \"C\" {",
        ]
    )
    for name, params, ret in EXPECTED_HOST_IMPORTS:
        r_params = ", ".join(f"{p}: {t}" for p, t in params)
        r_ret = "" if ret == "void" else f" -> {ret}"
        lines.append(f"    fn {name}({r_params}){r_ret};")
    lines.append("}")
    lines.append("")
    lines.append("#[cfg(not(target_arch = \"wasm32\"))]")
    lines.append("mod host_stubs {")
    for name, params, ret in EXPECTED_HOST_IMPORTS:
        r_params = ", ".join(f"_{p}: {t}" for p, t in params)
        r_ret = "" if ret == "void" else f" -> {ret}"
        body = "" if ret == "void" else (" -1" if name in ("read_asset", "dispatch_hook", "query_monsters_and_corpses", "land_corpse") else " 0")
        lines.append(f"    pub unsafe fn {name}({r_params}){r_ret} {{{body} }}")
    lines.append("}")
    lines.append("#[cfg(not(target_arch = \"wasm32\"))]")
    lines.append("use host_stubs::*;")
    lines.extend(
        [
            "",
            "pub fn host_register_hook(hook_id: &str, phase: HookPhase, priority: i32, callback_id: u32) -> i64 {",
            "    unsafe { register_hook(hook_id.as_ptr() as i32, hook_id.len() as i32, phase as i32, priority, callback_id) }",
            "}",
            "",
            "pub fn host_deregister_hook(handle_id: i64) -> bool {",
            "    unsafe { deregister_hook(handle_id) != 0 }",
            "}",
            "",
            "pub fn host_log(level: LogLevel, message: &str) {",
            "    unsafe { log(level as i32, message.as_ptr() as i32, message.len() as i32) }",
            "}",
            "",
            "pub fn host_read_asset(virtual_path: &str) -> Option<Vec<u8>> {",
            "    let len = unsafe { read_asset(virtual_path.as_ptr() as i32, virtual_path.len() as i32, 0, 0) };",
            "    if len < 0 {",
            "        return None;",
            "    }",
            "    let mut buf = vec![0u8; len as usize];",
            "    let written = unsafe {",
            "        read_asset(virtual_path.as_ptr() as i32, virtual_path.len() as i32, buf.as_mut_ptr() as i32, len)",
            "    };",
            "    if written < 0 {",
            "        return None;",
            "    }",
            "    buf.truncate(written as usize);",
            "    Some(buf)",
            "}",
            "",
            "pub fn host_dispatch_hook(hook_id: &str, payload_json: &[u8]) -> Option<Vec<u8>> {",
            "    let len = unsafe {",
            "        dispatch_hook(",
            "            hook_id.as_ptr() as i32,",
            "            hook_id.len() as i32,",
            "            payload_json.as_ptr() as i32,",
            "            payload_json.len() as i32,",
            "            0,",
            "            0,",
            "        )",
            "    };",
            "    if len < 0 {",
            "        return None;",
            "    }",
            "    let mut buf = vec![0u8; len as usize];",
            "    let written = unsafe {",
            "        dispatch_hook(",
            "            hook_id.as_ptr() as i32,",
            "            hook_id.len() as i32,",
            "            payload_json.as_ptr() as i32,",
            "            payload_json.len() as i32,",
            "            buf.as_mut_ptr() as i32,",
            "            len,",
            "        )",
            "    };",
            "    if written < 0 {",
            "        return None;",
            "    }",
            "    buf.truncate(written as usize);",
            "    Some(buf)",
            "}",
            "",
            "pub fn host_send_mod_message(target: ModNetTarget, channel_id: u16, payload: &[u8]) -> i32 {",
            "    let (kind, target_id) = target.to_abi();",
            "    unsafe {",
            "        send_mod_message(kind, target_id, u32::from(channel_id), payload.as_ptr() as i32, payload.len() as i32)",
            "    }",
            "}",
            "",
            "pub fn host_get_mod_channel_id() -> Option<u16> {",
            "    let raw = unsafe { get_mod_channel_id() };",
            "    if raw > 0 && raw <= i32::from(u16::MAX) { Some(raw as u16) } else { None }",
            "}",
            "",
            "pub fn host_subscribe_packet(dir: PacketDirection, opcode: u8) -> i32 {",
            "    unsafe { subscribe_packet(dir as i32, u32::from(opcode)) }",
            "}",
            "",
            "pub fn host_set_packet_output(json: &[u8]) -> i32 {",
            "    unsafe { set_packet_output(json.as_ptr() as i32, json.len() as i32) }",
            "}",
            "",
            "pub fn host_send_packet(target: ModNetTarget, opcode: u8, json: &[u8]) -> i32 {",
            "    let (kind, target_id) = target.to_abi();",
            "    unsafe { send_packet(kind, target_id, u32::from(opcode), json.as_ptr() as i32, json.len() as i32) }",
            "}",
            "",
            "pub fn host_query_monsters_and_corpses() -> Result<Vec<WorldUnitSnapshot>, String> {",
            "    let len = unsafe { query_monsters_and_corpses(0, 0) };",
            "    if len < 0 {",
            "        return Err(format!(\"query_monsters_and_corpses failed with code {len}\"));",
            "    }",
            "    if len == 0 {",
            "        return Ok(Vec::new());",
            "    }",
            "    let mut buf = vec![0u8; len as usize];",
            "    let written = unsafe { query_monsters_and_corpses(buf.as_mut_ptr() as i32, len) };",
            "    if written < 0 {",
            "        return Err(format!(\"query_monsters_and_corpses read failed with code {written}\"));",
            "    }",
            "    buf.truncate(written as usize);",
            "    let text = core::str::from_utf8(&buf).map_err(|e| format!(\"invalid UTF-8 world snapshot: {e}\"))?;",
            "    let val = JsonValue::parse(text)?;",
            "    let arr = val.as_array().ok_or_else(|| \"expected JSON array of WorldUnitSnapshot\".to_owned())?;",
            "    arr.iter().map(WorldUnitSnapshot::from_json).collect()",
            "}",
            "",
            "pub fn host_set_corpse_airborne(unit_id: u32, airborne: bool) -> Result<bool, i32> {",
            "    let rc = unsafe { set_corpse_airborne(unit_id, i32::from(airborne)) };",
            "    if rc < 0 { Err(rc) } else { Ok(rc != 0) }",
            "}",
            "",
            "pub fn host_land_corpse(unit_id: u32, target_x: i32, target_y: i32) -> Result<(i32, i32), i64> {",
            "    let packed = unsafe { land_corpse(unit_id, target_x, target_y) };",
            "    if packed < 0 {",
            "        return Err(packed);",
            "    }",
            "    let lx = ((packed >> 32) & 0x7FFF_FFFF) as i32;",
            "    let ly = (packed & 0xFFFF_FFFF) as u32 as i32;",
            "    Ok((lx, ly))",
            "}",
            "",
        ]
    )
    return "\n".join(lines)


def _rust_field_encode_expr(fname: str, rtype: str) -> str:
    if rtype in ("u8", "u16", "u32"):
        return f"JsonValue::from_u64(u64::from(self.{fname}))"
    if rtype in ("i8", "i16", "i32"):
        return f"JsonValue::from_i64(i64::from(self.{fname}))"
    if rtype == "bool":
        return f"JsonValue::Bool(self.{fname})"
    if rtype == "Vec<u8>":
        return f"JsonValue::Array(self.{fname}.iter().map(|&v| JsonValue::from_u64(u64::from(v))).collect())"
    if rtype == "Vec<u16>":
        return f"JsonValue::Array(self.{fname}.iter().map(|&v| JsonValue::from_u64(u64::from(v))).collect())"
    if rtype == "Vec<u32>":
        return f"JsonValue::Array(self.{fname}.iter().map(|&v| JsonValue::from_u64(u64::from(v))).collect())"
    m = re.fullmatch(r"Vec<(\w+)>", rtype)
    if m:
        return f"JsonValue::Array(self.{fname}.iter().map(|v| v.to_json()).collect())"
    return f"self.{fname}.to_json()"


def _rust_field_encode_stmt(fname: str, rtype: str, target_vec: str = "body") -> str:
    opt_vec_m = re.fullmatch(r"Option<Vec<(\w+)>>", rtype)
    if opt_vec_m:
        return (
            f'if let Some(ref items) = self.{fname} {{ '
            f'{target_vec}.push(("{fname}".to_owned(), JsonValue::Array(items.iter().map(|v| v.to_json()).collect()))); }}'
        )
    opt_m = re.fullmatch(r"Option<(\w+)>", rtype)
    if opt_m:
        return (
            f'if let Some(ref val) = self.{fname} {{ '
            f'{target_vec}.push(("{fname}".to_owned(), val.to_json())); }}'
        )
    return f'{target_vec}.push(("{fname}".to_owned(), {_rust_field_encode_expr(fname, rtype)}));'


def _rust_field_decode_expr(fname: str, rtype: str, obj_var: str = "obj") -> str:
    scalar_fn = {
        "u8": "get_u8",
        "u16": "get_u16",
        "u32": "get_u32",
        "i8": "get_i8",
        "i16": "get_i16",
        "i32": "get_i32",
        "i64": "get_i64",
        "bool": "get_bool",
        "Vec<u8>": "get_vec_u8",
        "Vec<u16>": "get_vec_u16",
        "Vec<u32>": "get_vec_u32",
    }
    if rtype in scalar_fn:
        return f'{scalar_fn[rtype]}({obj_var}, "{fname}")?'
    opt_vec_m = re.fullmatch(r"Option<Vec<(\w+)>>", rtype)
    if opt_vec_m:
        inner = opt_vec_m.group(1)
        return f'get_opt_vec_obj({obj_var}, "{fname}", super::{inner}::from_json)?'
    opt_m = re.fullmatch(r"Option<(\w+)>", rtype)
    if opt_m:
        inner = opt_m.group(1)
        return f'get_opt_obj({obj_var}, "{fname}", super::{inner}::from_json)?'
    m = re.fullmatch(r"Vec<(\w+)>", rtype)
    if m:
        inner = m.group(1)
        return f'get_vec_obj({obj_var}, "{fname}", super::{inner}::from_json)?'
    return f'super::{rtype}::from_json(get_field({obj_var}, "{fname}")?)?'


def _render_rust_packet_codec(pkt: PacketSpec) -> list[str]:
    env = pkt.envelope
    lines: list[str] = []
    lines.append(f"    impl PacketCodec for {pkt.pascal_name} {{")
    lines.append(f"        const OPCODE: u8 = 0x{pkt.opcode:02X};")
    dir_ident = "PacketDirection::C2S" if pkt.direction == "c2s" else "PacketDirection::S2C"
    lines.append(f"        const DIRECTION: PacketDirection = {dir_ident};")
    lines.append("")

    # to_envelope_json
    lines.append("        fn to_envelope_json(&self) -> JsonValue {")
    if env.kind == "direct":
        if not pkt.fields:
            lines.append(f'            JsonValue::Object(vec![("{env.outer_variant}".to_owned(), JsonValue::Object(Vec::new()))])')
        else:
            lines.append(f"            let mut body = Vec::with_capacity({len(pkt.fields)});")
            for f in pkt.fields:
                lines.append(f"            {_rust_field_encode_stmt(f.name, f.rust_type)}")
            lines.append(f'            JsonValue::Object(vec![("{env.outer_variant}".to_owned(), JsonValue::Object(body))])')
    elif env.kind == "move_struct":
        lines.append(f"            let mut body = Vec::with_capacity({len(pkt.fields)});")
        for f in pkt.fields:
            lines.append(f'            body.push(("{f.name}".to_owned(), {_rust_field_encode_expr(f.name, f.rust_type)}));')
        lines.append(
            f'            JsonValue::Object(vec![("Move".to_owned(), '
            f'JsonValue::Object(vec![("{env.inner_variant}".to_owned(), JsonValue::Object(body))]))])'
        )
    elif env.kind == "move_unit":
        lines.append(f'            JsonValue::Object(vec![("Move".to_owned(), JsonValue::String("{env.inner_variant}".to_owned()))])')
    elif env.kind == "c2s_cast_point":
        lines.append(
            f'            let point = JsonValue::Object(vec![("x".to_owned(), JsonValue::from_u64(u64::from(self.x))), '
            f'("y".to_owned(), JsonValue::from_u64(u64::from(self.y)))]);'
        )
        lines.append('            let target = JsonValue::Object(vec![("Point".to_owned(), point)]);')
        lines.append("            let body = JsonValue::Object(vec![")
        lines.append(f'                ("hand".to_owned(), JsonValue::String("{env.cast_hand}".to_owned())),')
        lines.append(f'                ("repeat".to_owned(), JsonValue::String("{env.cast_repeat}".to_owned())),')
        lines.append('                ("target".to_owned(), target),')
        lines.append('                ("stand".to_owned(), JsonValue::Bool(false)),')
        lines.append("            ]);")
        lines.append('            JsonValue::Object(vec![("Cast".to_owned(), body)])')
    elif env.kind == "c2s_cast_unit":
        stand = "true" if env.cast_stand else "false"
        lines.append(
            '            let unit = JsonValue::Object(vec![("unit_type".to_owned(), JsonValue::from_u64(u64::from(self.unit_type))), '
            '("unit_id".to_owned(), JsonValue::from_u64(u64::from(self.unit_id)))]);'
        )
        lines.append('            let target = JsonValue::Object(vec![("Unit".to_owned(), unit)]);')
        lines.append("            let body = JsonValue::Object(vec![")
        lines.append(f'                ("hand".to_owned(), JsonValue::String("{env.cast_hand}".to_owned())),')
        lines.append(f'                ("repeat".to_owned(), JsonValue::String("{env.cast_repeat}".to_owned())),')
        lines.append('                ("target".to_owned(), target),')
        lines.append(f'                ("stand".to_owned(), JsonValue::Bool({stand})),')
        lines.append("            ]);")
        lines.append('            JsonValue::Object(vec![("Cast".to_owned(), body)])')
    elif env.kind == "s2c_cast_struct":
        lines.append(f"            let mut body = Vec::with_capacity({len(pkt.fields)});")
        for f in pkt.fields:
            lines.append(f'            body.push(("{f.name}".to_owned(), {_rust_field_encode_expr(f.name, f.rust_type)}));')
        lines.append(
            f'            JsonValue::Object(vec![("Cast".to_owned(), '
            f'JsonValue::Object(vec![("{env.inner_variant}".to_owned(), JsonValue::Object(body))]))])'
        )
    elif env.kind == "s2c_cast_queued":
        assert env.fixed_bool_field is not None
        fname, fval = env.fixed_bool_field
        bstr = "true" if fval else "false"
        lines.append(f"            let mut body = Vec::with_capacity({len(pkt.fields) + 1});")
        lines.append(f'            body.push(("{fname}".to_owned(), JsonValue::Bool({bstr})));')
        for f in pkt.fields:
            lines.append(f'            body.push(("{f.name}".to_owned(), {_rust_field_encode_expr(f.name, f.rust_type)}));')
        lines.append(
            f'            JsonValue::Object(vec![("Cast".to_owned(), '
            f'JsonValue::Object(vec![("{env.inner_variant}".to_owned(), JsonValue::Object(body))]))])'
        )
    elif env.kind == "s2c_motion_updates":
        lines.append("            let list = JsonValue::Array(self.units.iter().map(|u| u.to_json()).collect());")
        lines.append('            JsonValue::Object(vec![("Motion".to_owned(), JsonValue::Object(vec![("UnitUpdates".to_owned(), list)]))])')
    elif env.kind == "s2c_motion_corpse":
        assert env.fixed_bool_field is not None
        fname, fval = env.fixed_bool_field
        bstr = "true" if fval else "false"
        lines.append("            let body = JsonValue::Object(vec![")
        lines.append(f'                ("{fname}".to_owned(), JsonValue::Bool({bstr})),')
        lines.append('                ("assign".to_owned(), JsonValue::Bool(self.assign)),')
        lines.append('                ("owner".to_owned(), JsonValue::from_u64(u64::from(self.owner))),')
        lines.append('                ("corpse".to_owned(), JsonValue::from_u64(u64::from(self.corpse))),')
        lines.append("            ]);")
        lines.append('            JsonValue::Object(vec![("Motion".to_owned(), JsonValue::Object(vec![("Corpse".to_owned(), body)]))])')
    elif env.kind == "s2c_motion_struct":
        lines.append(f"            let mut body = Vec::with_capacity({len(pkt.fields)});")
        for f in pkt.fields:
            lines.append(f'            body.push(("{f.name}".to_owned(), {_rust_field_encode_expr(f.name, f.rust_type)}));')
        lines.append(
            f'            JsonValue::Object(vec![("Motion".to_owned(), '
            f'JsonValue::Object(vec![("{env.inner_variant}".to_owned(), JsonValue::Object(body))]))])'
        )
    elif env.kind == "s2c_motion_unit":
        lines.append(f'            JsonValue::Object(vec![("Motion".to_owned(), JsonValue::String("{env.inner_variant}".to_owned()))])')
    else:
        raise ValueError(f"Unsupported Rust envelope kind: {env.kind}")
    lines.append("        }")
    lines.append("")

    # from_envelope_json
    lines.append("        fn from_envelope_json(value: &JsonValue) -> Result<Self, String> {")
    if env.kind == "direct":
        lines.append(f'            let obj = get_nested_object(value, &["{env.outer_variant}"])?;')
        if not pkt.fields:
            lines.append("            let _ = obj;")
            lines.append("            Ok(Self {})")
        else:
            lines.append("            Ok(Self {")
            for f in pkt.fields:
                lines.append(f"                {f.name}: {_rust_field_decode_expr(f.name, f.rust_type)},")
            lines.append("            })")
    elif env.kind == "move_struct":
        lines.append(f'            let obj = get_nested_object(value, &["Move", "{env.inner_variant}"])?;')
        lines.append("            Ok(Self {")
        for f in pkt.fields:
            lines.append(f"                {f.name}: {_rust_field_decode_expr(f.name, f.rust_type)},")
        lines.append("            })")
    elif env.kind == "move_unit":
        lines.append('            let root = value.as_object().ok_or_else(|| "expected Move envelope object".to_owned())?;')
        lines.append(f'            match get_field(root, "Move")?.as_str() {{')
        lines.append(f'                Some("{env.inner_variant}") => Ok(Self {{}}),')
        lines.append(f'                _ => Err("expected Move::{env.inner_variant}".to_owned()),')
        lines.append("            }")
    elif env.kind == "c2s_cast_point":
        lines.append('            let obj = get_nested_object(value, &["Cast", "target", "Point"])?;')
        lines.append('            Ok(Self { x: get_u16(obj, "x")?, y: get_u16(obj, "y")? })')
    elif env.kind == "c2s_cast_unit":
        lines.append('            let obj = get_nested_object(value, &["Cast", "target", "Unit"])?;')
        lines.append('            Ok(Self { unit_type: get_u32(obj, "unit_type")?, unit_id: get_u32(obj, "unit_id")? })')
    elif env.kind in ("s2c_cast_struct", "s2c_cast_queued"):
        lines.append(f'            let obj = get_nested_object(value, &["Cast", "{env.inner_variant}"])?;')
        lines.append("            Ok(Self {")
        for f in pkt.fields:
            lines.append(f"                {f.name}: {_rust_field_decode_expr(f.name, f.rust_type)},")
        lines.append("            })")
    elif env.kind == "s2c_motion_updates":
        lines.append('            let motion = get_nested_object(value, &["Motion"])?;')
        lines.append('            Ok(Self { units: get_vec_obj(motion, "UnitUpdates", super::UnitUpdate::from_json)? })')
    elif env.kind == "s2c_motion_corpse":
        lines.append('            let obj = get_nested_object(value, &["Motion", "Corpse"])?;')
        lines.append('            Ok(Self { assign: get_bool(obj, "assign")?, owner: get_u32(obj, "owner")?, corpse: get_u32(obj, "corpse")? })')
    elif env.kind == "s2c_motion_struct":
        lines.append(f'            let obj = get_nested_object(value, &["Motion", "{env.inner_variant}"])?;')
        lines.append("            Ok(Self {")
        for f in pkt.fields:
            lines.append(f"                {f.name}: {_rust_field_decode_expr(f.name, f.rust_type)},")
        lines.append("            })")
    elif env.kind == "s2c_motion_unit":
        lines.append('            let root = value.as_object().ok_or_else(|| "expected Motion envelope object".to_owned())?;')
        lines.append(f'            match get_field(root, "Motion")?.as_str() {{')
        lines.append(f'                Some("{env.inner_variant}") => Ok(Self {{}}),')
        lines.append(f'                _ => Err("expected Motion::{env.inner_variant}".to_owned()),')
        lines.append("            }")
    lines.append("        }")
    lines.append("    }")
    return lines


def _render_rust_host_decoded_types() -> list[str]:
    return [
        "// ---------------------------------------------------------------------------",
        "// Host-decoded .txt bitstream payloads (S2C 0x9C/0x9D, 0xAC, 0xA8, 0xAA)",
        "// ---------------------------------------------------------------------------",
        "",
        "/// Decoded item position (`Ground` for modes 3/5, `Stored` otherwise).",
        "#[derive(Clone, Copy, Debug, PartialEq, Eq)]",
        "pub enum DecodedItemPosition {",
        "    Ground { x: u16, y: u16 },",
        "    Stored { body_loc: u8, x: u8, y: u8, page: u8 },",
        "}",
        "",
        "impl Default for DecodedItemPosition {",
        "    fn default() -> Self {",
        "        Self::Stored { body_loc: 0, x: 0, y: 0, page: 0 }",
        "    }",
        "}",
        "",
        "impl DecodedItemPosition {",
        "    pub fn to_json(&self) -> JsonValue {",
        "        match *self {",
        "            Self::Ground { x, y } => JsonValue::Object(vec![",
        '                ("kind".to_owned(), JsonValue::String("ground".to_owned())),',
        '                ("x".to_owned(), JsonValue::from_u64(u64::from(x))),',
        '                ("y".to_owned(), JsonValue::from_u64(u64::from(y))),',
        "            ]),",
        "            Self::Stored { body_loc, x, y, page } => JsonValue::Object(vec![",
        '                ("kind".to_owned(), JsonValue::String("stored".to_owned())),',
        '                ("body_loc".to_owned(), JsonValue::from_u64(u64::from(body_loc))),',
        '                ("x".to_owned(), JsonValue::from_u64(u64::from(x))),',
        '                ("y".to_owned(), JsonValue::from_u64(u64::from(y))),',
        '                ("page".to_owned(), JsonValue::from_u64(u64::from(page))),',
        "            ]),",
        "        }",
        "    }",
        "",
        "    pub fn from_json(value: &JsonValue) -> Result<Self, String> {",
        '        let obj = value.as_object().ok_or_else(|| "expected DecodedItemPosition object".to_owned())?;',
        '        match get_string(obj, "kind")?.as_str() {',
        '            "ground" => Ok(Self::Ground { x: get_u16(obj, "x")?, y: get_u16(obj, "y")? }),',
        '            "stored" => Ok(Self::Stored {',
        '                body_loc: get_u8(obj, "body_loc")?,',
        '                x: get_u8(obj, "x")?,',
        '                y: get_u8(obj, "y")?,',
        '                page: get_u8(obj, "page")?,',
        "            }),",
        '            other => Err(format!("unknown DecodedItemPosition kind \'{other}\'")),',
        "        }",
        "    }",
        "}",
        "",
        "/// Decoded player ear metadata on compact or extended ear items.",
        "#[derive(Clone, Debug, Default, PartialEq, Eq)]",
        "pub struct DecodedEar {",
        "    pub class: u8,",
        "    pub level: u8,",
        "    pub name: String,",
        "}",
        "",
        "impl DecodedEar {",
        "    pub fn to_json(&self) -> JsonValue {",
        "        JsonValue::Object(vec![",
        '            ("class".to_owned(), JsonValue::from_u64(u64::from(self.class))),',
        '            ("level".to_owned(), JsonValue::from_u64(u64::from(self.level))),',
        '            ("name".to_owned(), JsonValue::String(self.name.clone())),',
        "        ])",
        "    }",
        "",
        "    pub fn from_json(value: &JsonValue) -> Result<Self, String> {",
        '        let obj = value.as_object().ok_or_else(|| "expected DecodedEar object".to_owned())?;',
        "        Ok(Self {",
        '            class: get_u8(obj, "class")?,',
        '            level: get_u8(obj, "level")?,',
        '            name: get_string(obj, "name")?,',
        "        })",
        "    }",
        "}",
        "",
        "/// Decoded normal-quality item subtype payload (charm affix, monster body part, or scroll/book).",
        "#[derive(Clone, Debug, Default, PartialEq, Eq)]",
        "pub struct DecodedNormalData {",
        "    pub charm: Option<(bool, u16)>,",
        "    pub body_part: Option<u16>,",
        "    pub scroll: Option<u8>,",
        "}",
        "",
        "impl DecodedNormalData {",
        "    pub fn push_fields(&self, out: &mut Vec<(String, JsonValue)>) {",
        "        if let Some((prefix, affix)) = self.charm {",
        '            out.push(("charm".to_owned(), JsonValue::Array(vec![JsonValue::Bool(prefix), JsonValue::from_u64(u64::from(affix))])));',
        "        }",
        "        if let Some(v) = self.body_part {",
        '            out.push(("body_part".to_owned(), JsonValue::from_u64(u64::from(v))));',
        "        }",
        "        if let Some(v) = self.scroll {",
        '            out.push(("scroll".to_owned(), JsonValue::from_u64(u64::from(v))));',
        "        }",
        "    }",
        "",
        "    pub fn from_obj(obj: &[(String, JsonValue)]) -> Result<Self, String> {",
        '        let charm = match get_opt_field(obj, "charm") {',
        "            None => None,",
        "            Some(v) => {",
        '                let arr = v.as_array().ok_or_else(|| "expected [bool, u16] array for charm".to_owned())?;',
        "                if arr.len() != 2 {",
        '                    return Err("expected 2 elements for charm".to_owned());',
        "                }",
        '                let prefix = arr[0].as_bool().ok_or_else(|| "expected bool for charm[0]".to_owned())?;',
        '                let affix_u64 = arr[1].as_u64().ok_or_else(|| "expected u16 for charm[1]".to_owned())?;',
        '                let affix = u16::try_from(affix_u64).map_err(|_| "charm[1] out of u16 range".to_owned())?;',
        "                Some((prefix, affix))",
        "            }",
        "        };",
        "        Ok(Self {",
        "            charm,",
        '            body_part: get_opt_u16(obj, "body_part")?,',
        '            scroll: get_opt_u8(obj, "scroll")?,',
        "        })",
        "    }",
        "}",
        "",
        "fn encode_rare_affixes(affixes: &[Option<u16>; 6]) -> JsonValue {",
        "    JsonValue::Array(",
        "        affixes",
        "            .iter()",
        "            .map(|a| match a {",
        "                Some(v) => JsonValue::from_u64(u64::from(*v)),",
        "                None => JsonValue::Null,",
        "            })",
        "            .collect(),",
        "    )",
        "}",
        "",
        "fn decode_rare_affixes(obj: &[(String, JsonValue)]) -> Result<[Option<u16>; 6], String> {",
        '    let arr = get_field(obj, "affixes")?.as_array().ok_or_else(|| "expected array for affixes".to_owned())?;',
        "    if arr.len() != 6 {",
        '        return Err(format!("expected 6 rare affixes, got {}", arr.len()));',
        "    }",
        "    let mut out = [None; 6];",
        "    for (slot, item) in out.iter_mut().zip(arr.iter()) {",
        "        *slot = match item {",
        "            JsonValue::Null => None,",
        "            v => {",
        '                let n = v.as_u64().ok_or_else(|| "expected u16 or null in affixes".to_owned())?;',
        '                Some(u16::try_from(n).map_err(|_| "affix out of u16 range".to_owned())?)',
        "            }",
        "        };",
        "    }",
        "    Ok(out)",
        "}",
        "",
        "/// Decoded item quality-specific payload for S2C `0x9C` / `0x9D`.",
        "#[derive(Clone, Debug, PartialEq, Eq)]",
        "pub enum DecodedQualityData {",
        "    Low { index: u8 },",
        "    Normal(DecodedNormalData),",
        "    Superior { index: u8 },",
        "    Magic { prefix: Option<u16>, suffix: Option<u16> },",
        "    Set { row: Option<u16> },",
        "    Rare { name1: Option<u8>, name2: Option<u8>, affixes: [Option<u16>; 6] },",
        "    Unique { row: Option<u16> },",
        "    Crafted { name1: Option<u8>, name2: Option<u8>, affixes: [Option<u16>; 6] },",
        "    Tempered { name1: Option<u8>, name2: Option<u8> },",
        "}",
        "",
        "impl DecodedQualityData {",
        "    pub fn to_json(&self) -> JsonValue {",
        "        let mut out = Vec::new();",
        "        match self {",
        "            Self::Low { index } => {",
        '                out.push(("kind".to_owned(), JsonValue::String("low".to_owned())));',
        '                out.push(("index".to_owned(), JsonValue::from_u64(u64::from(*index))));',
        "            }",
        "            Self::Normal(n) => {",
        '                out.push(("kind".to_owned(), JsonValue::String("normal".to_owned())));',
        "                n.push_fields(&mut out);",
        "            }",
        "            Self::Superior { index } => {",
        '                out.push(("kind".to_owned(), JsonValue::String("superior".to_owned())));',
        '                out.push(("index".to_owned(), JsonValue::from_u64(u64::from(*index))));',
        "            }",
        "            Self::Magic { prefix, suffix } => {",
        '                out.push(("kind".to_owned(), JsonValue::String("magic".to_owned())));',
        '                if let Some(v) = prefix { out.push(("prefix".to_owned(), JsonValue::from_u64(u64::from(*v)))); }',
        '                if let Some(v) = suffix { out.push(("suffix".to_owned(), JsonValue::from_u64(u64::from(*v)))); }',
        "            }",
        "            Self::Set { row } => {",
        '                out.push(("kind".to_owned(), JsonValue::String("set".to_owned())));',
        '                if let Some(v) = row { out.push(("row".to_owned(), JsonValue::from_u64(u64::from(*v)))); }',
        "            }",
        "            Self::Rare { name1, name2, affixes } => {",
        '                out.push(("kind".to_owned(), JsonValue::String("rare".to_owned())));',
        '                if let Some(v) = name1 { out.push(("name1".to_owned(), JsonValue::from_u64(u64::from(*v)))); }',
        '                if let Some(v) = name2 { out.push(("name2".to_owned(), JsonValue::from_u64(u64::from(*v)))); }',
        '                out.push(("affixes".to_owned(), encode_rare_affixes(affixes)));',
        "            }",
        "            Self::Unique { row } => {",
        '                out.push(("kind".to_owned(), JsonValue::String("unique".to_owned())));',
        '                if let Some(v) = row { out.push(("row".to_owned(), JsonValue::from_u64(u64::from(*v)))); }',
        "            }",
        "            Self::Crafted { name1, name2, affixes } => {",
        '                out.push(("kind".to_owned(), JsonValue::String("crafted".to_owned())));',
        '                if let Some(v) = name1 { out.push(("name1".to_owned(), JsonValue::from_u64(u64::from(*v)))); }',
        '                if let Some(v) = name2 { out.push(("name2".to_owned(), JsonValue::from_u64(u64::from(*v)))); }',
        '                out.push(("affixes".to_owned(), encode_rare_affixes(affixes)));',
        "            }",
        "            Self::Tempered { name1, name2 } => {",
        '                out.push(("kind".to_owned(), JsonValue::String("tempered".to_owned())));',
        '                if let Some(v) = name1 { out.push(("name1".to_owned(), JsonValue::from_u64(u64::from(*v)))); }',
        '                if let Some(v) = name2 { out.push(("name2".to_owned(), JsonValue::from_u64(u64::from(*v)))); }',
        "            }",
        "        }",
        "        JsonValue::Object(out)",
        "    }",
        "",
        "    pub fn from_json(value: &JsonValue) -> Result<Self, String> {",
        '        let obj = value.as_object().ok_or_else(|| "expected DecodedQualityData object".to_owned())?;',
        '        match get_string(obj, "kind")?.as_str() {',
        '            "low" => Ok(Self::Low { index: get_u8(obj, "index")? }),',
        '            "normal" => Ok(Self::Normal(DecodedNormalData::from_obj(obj)?)),',
        '            "superior" => Ok(Self::Superior { index: get_u8(obj, "index")? }),',
        '            "magic" => Ok(Self::Magic { prefix: get_opt_u16(obj, "prefix")?, suffix: get_opt_u16(obj, "suffix")? }),',
        '            "set" => Ok(Self::Set { row: get_opt_u16(obj, "row")? }),',
        '            "rare" => Ok(Self::Rare {',
        '                name1: get_opt_u8(obj, "name1")?,',
        '                name2: get_opt_u8(obj, "name2")?,',
        "                affixes: decode_rare_affixes(obj)?,",
        "            }),",
        '            "unique" => Ok(Self::Unique { row: get_opt_u16(obj, "row")? }),',
        '            "crafted" => Ok(Self::Crafted {',
        '                name1: get_opt_u8(obj, "name1")?,',
        '                name2: get_opt_u8(obj, "name2")?,',
        "                affixes: decode_rare_affixes(obj)?,",
        "            }),",
        '            "tempered" => Ok(Self::Tempered { name1: get_opt_u8(obj, "name1")?, name2: get_opt_u8(obj, "name2")? }),',
        '            other => Err(format!("unknown DecodedQualityData kind \'{other}\'")),',
        "        }",
        "    }",
        "}",
        "",
        "/// One decoded item stat (`value` has `Save Add` already subtracted).",
        "#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]",
        "pub struct DecodedItemStat {",
        "    pub id: u16,",
        "    pub param: u32,",
        "    pub value: i64,",
        "}",
        "",
        "impl DecodedItemStat {",
        "    pub fn to_json(&self) -> JsonValue {",
        "        JsonValue::Object(vec![",
        '            ("id".to_owned(), JsonValue::from_u64(u64::from(self.id))),',
        '            ("param".to_owned(), JsonValue::from_u64(u64::from(self.param))),',
        '            ("value".to_owned(), JsonValue::from_i64(self.value)),',
        "        ])",
        "    }",
        "",
        "    pub fn from_json(value: &JsonValue) -> Result<Self, String> {",
        '        let obj = value.as_object().ok_or_else(|| "expected DecodedItemStat object".to_owned())?;',
        "        Ok(Self {",
        '            id: get_u16(obj, "id")?,',
        '            param: get_opt_u32(obj, "param")?.unwrap_or(0),',
        '            value: get_i64(obj, "value")?,',
        "        })",
        "    }",
        "}",
        "",
        "/// Full host-decoded representation of a S2C `0x9C` (`ItemWorld`) or `0x9D` (`ItemOwned`) bitstream.",
        "#[derive(Clone, Debug, Default, PartialEq, Eq)]",
        "pub struct DecodedItem {",
        "    pub id: u32,",
        "    pub action: u8,",
        "    pub code: Option<String>,",
        "    pub flags: u32,",
        "    pub format: u16,",
        "    pub mode: u8,",
        "    pub position: DecodedItemPosition,",
        "    pub n_socketed: Option<u8>,",
        "    pub ilvl: Option<u8>,",
        "    pub quality: Option<u8>,",
        "    pub gfx: Option<u8>,",
        "    pub auto_affix: Option<u16>,",
        "    pub quality_data: Option<DecodedQualityData>,",
        "    pub runeword: Option<u16>,",
        "    pub ear: Option<DecodedEar>,",
        "    pub personal_name: Option<String>,",
        "    pub defense: Option<i64>,",
        "    pub durability: Option<i64>,",
        "    pub max_durability: Option<i64>,",
        "    pub quantity: Option<u16>,",
        "    pub gold: Option<u32>,",
        "    pub quest_difficulty: Option<i64>,",
        "    pub sockets: Option<u32>,",
        "    pub set_mask: Option<u8>,",
        "    pub stats: Vec<DecodedItemStat>,",
        "    pub set_stats: Vec<Vec<DecodedItemStat>>,",
        "    pub runeword_stats: Vec<DecodedItemStat>,",
        "}",
        "",
        "impl DecodedItem {",
        "    pub fn to_json(&self) -> JsonValue {",
        "        let mut out = vec![",
        '            ("id".to_owned(), JsonValue::from_u64(u64::from(self.id))),',
        '            ("action".to_owned(), JsonValue::from_u64(u64::from(self.action))),',
        '            ("flags".to_owned(), JsonValue::from_u64(u64::from(self.flags))),',
        '            ("format".to_owned(), JsonValue::from_u64(u64::from(self.format))),',
        '            ("mode".to_owned(), JsonValue::from_u64(u64::from(self.mode))),',
        '            ("position".to_owned(), self.position.to_json()),',
        "        ];",
        '        if let Some(ref v) = self.code { out.push(("code".to_owned(), JsonValue::String(v.clone()))); }',
        '        if let Some(v) = self.n_socketed { out.push(("n_socketed".to_owned(), JsonValue::from_u64(u64::from(v)))); }',
        '        if let Some(v) = self.ilvl { out.push(("ilvl".to_owned(), JsonValue::from_u64(u64::from(v)))); }',
        '        if let Some(v) = self.quality { out.push(("quality".to_owned(), JsonValue::from_u64(u64::from(v)))); }',
        '        if let Some(v) = self.gfx { out.push(("gfx".to_owned(), JsonValue::from_u64(u64::from(v)))); }',
        '        if let Some(v) = self.auto_affix { out.push(("auto_affix".to_owned(), JsonValue::from_u64(u64::from(v)))); }',
        '        if let Some(ref v) = self.quality_data { out.push(("quality_data".to_owned(), v.to_json())); }',
        '        if let Some(v) = self.runeword { out.push(("runeword".to_owned(), JsonValue::from_u64(u64::from(v)))); }',
        '        if let Some(ref v) = self.ear { out.push(("ear".to_owned(), v.to_json())); }',
        '        if let Some(ref v) = self.personal_name { out.push(("personal_name".to_owned(), JsonValue::String(v.clone()))); }',
        '        if let Some(v) = self.defense { out.push(("defense".to_owned(), JsonValue::from_i64(v))); }',
        '        if let Some(v) = self.durability { out.push(("durability".to_owned(), JsonValue::from_i64(v))); }',
        '        if let Some(v) = self.max_durability { out.push(("max_durability".to_owned(), JsonValue::from_i64(v))); }',
        '        if let Some(v) = self.quantity { out.push(("quantity".to_owned(), JsonValue::from_u64(u64::from(v)))); }',
        '        if let Some(v) = self.gold { out.push(("gold".to_owned(), JsonValue::from_u64(u64::from(v)))); }',
        '        if let Some(v) = self.quest_difficulty { out.push(("quest_difficulty".to_owned(), JsonValue::from_i64(v))); }',
        '        if let Some(v) = self.sockets { out.push(("sockets".to_owned(), JsonValue::from_u64(u64::from(v)))); }',
        '        if let Some(v) = self.set_mask { out.push(("set_mask".to_owned(), JsonValue::from_u64(u64::from(v)))); }',
        '        out.push(("stats".to_owned(), JsonValue::Array(self.stats.iter().map(|s| s.to_json()).collect())));',
        "        if !self.set_stats.is_empty() {",
        "            let lists = self.set_stats.iter().map(|list| JsonValue::Array(list.iter().map(|s| s.to_json()).collect())).collect();",
        '            out.push(("set_stats".to_owned(), JsonValue::Array(lists)));',
        "        }",
        "        if !self.runeword_stats.is_empty() {",
        '            out.push(("runeword_stats".to_owned(), JsonValue::Array(self.runeword_stats.iter().map(|s| s.to_json()).collect())));',
        "        }",
        "        JsonValue::Object(out)",
        "    }",
        "",
        "    pub fn from_json(value: &JsonValue) -> Result<Self, String> {",
        '        let obj = value.as_object().ok_or_else(|| "expected DecodedItem object".to_owned())?;',
        '        let set_stats = match get_opt_field(obj, "set_stats") {',
        "            None => Vec::new(),",
        "            Some(v) => {",
        '                let outer = v.as_array().ok_or_else(|| "expected array for set_stats".to_owned())?;',
        "                let mut parsed = Vec::with_capacity(outer.len());",
        "                for entry in outer {",
        '                    let inner = entry.as_array().ok_or_else(|| "expected nested array in set_stats".to_owned())?;',
        "                    let mut group = Vec::with_capacity(inner.len());",
        "                    for stat in inner {",
        "                        group.push(DecodedItemStat::from_json(stat)?);",
        "                    }",
        "                    parsed.push(group);",
        "                }",
        "                parsed",
        "            }",
        "        };",
        "        Ok(Self {",
        '            id: get_u32(obj, "id")?,',
        '            action: get_u8(obj, "action")?,',
        '            code: get_opt_string(obj, "code")?,',
        '            flags: get_u32(obj, "flags")?,',
        '            format: get_opt_u16(obj, "format")?.unwrap_or(101),',
        '            mode: get_u8(obj, "mode")?,',
        '            position: DecodedItemPosition::from_json(get_field(obj, "position")?)?,',
        '            n_socketed: get_opt_u8(obj, "n_socketed")?,',
        '            ilvl: get_opt_u8(obj, "ilvl")?,',
        '            quality: get_opt_u8(obj, "quality")?,',
        '            gfx: get_opt_u8(obj, "gfx")?,',
        '            auto_affix: get_opt_u16(obj, "auto_affix")?,',
        '            quality_data: get_opt_obj(obj, "quality_data", DecodedQualityData::from_json)?,',
        '            runeword: get_opt_u16(obj, "runeword")?,',
        '            ear: get_opt_obj(obj, "ear", DecodedEar::from_json)?,',
        '            personal_name: get_opt_string(obj, "personal_name")?,',
        '            defense: get_opt_i64(obj, "defense")?,',
        '            durability: get_opt_i64(obj, "durability")?,',
        '            max_durability: get_opt_i64(obj, "max_durability")?,',
        '            quantity: get_opt_u16(obj, "quantity")?,',
        '            gold: get_opt_u32(obj, "gold")?,',
        '            quest_difficulty: get_opt_i64(obj, "quest_difficulty")?,',
        '            sockets: get_opt_u32(obj, "sockets")?,',
        '            set_mask: get_opt_u8(obj, "set_mask")?,',
        '            stats: get_opt_vec_obj(obj, "stats", DecodedItemStat::from_json)?.unwrap_or_default(),',
        "            set_stats,",
        '            runeword_stats: get_opt_vec_obj(obj, "runeword_stats", DecodedItemStat::from_json)?.unwrap_or_default(),',
        "        })",
        "    }",
        "}",
        "",
        "/// Decoded unique/champion/superunique monster metadata from S2C `0xAC` (`AssignNpc`).",
        "#[derive(Clone, Debug, Default, PartialEq, Eq)]",
        "pub struct DecodedUniqueInfo {",
        "    pub champion: bool,",
        "    pub unique: bool,",
        "    pub superunique: bool,",
        "    pub minion: bool,",
        "    pub ghostly: bool,",
        "    pub superunique_id: Option<u16>,",
        "    pub umods: Vec<u8>,",
        "    pub name_seed: u16,",
        "    pub hireling_owner: Option<u32>,",
        "}",
        "",
        "impl DecodedUniqueInfo {",
        "    pub fn to_json(&self) -> JsonValue {",
        "        let mut out = vec![",
        '            ("champion".to_owned(), JsonValue::Bool(self.champion)),',
        '            ("unique".to_owned(), JsonValue::Bool(self.unique)),',
        '            ("superunique".to_owned(), JsonValue::Bool(self.superunique)),',
        '            ("minion".to_owned(), JsonValue::Bool(self.minion)),',
        '            ("ghostly".to_owned(), JsonValue::Bool(self.ghostly)),',
        '            ("umods".to_owned(), JsonValue::Array(self.umods.iter().map(|&v| JsonValue::from_u64(u64::from(v))).collect())),',
        '            ("name_seed".to_owned(), JsonValue::from_u64(u64::from(self.name_seed))),',
        "        ];",
        '        if let Some(v) = self.superunique_id { out.push(("superunique_id".to_owned(), JsonValue::from_u64(u64::from(v)))); }',
        '        if let Some(v) = self.hireling_owner { out.push(("hireling_owner".to_owned(), JsonValue::from_u64(u64::from(v)))); }',
        "        JsonValue::Object(out)",
        "    }",
        "",
        "    pub fn from_json(value: &JsonValue) -> Result<Self, String> {",
        '        let obj = value.as_object().ok_or_else(|| "expected DecodedUniqueInfo object".to_owned())?;',
        "        Ok(Self {",
        '            champion: get_bool(obj, "champion")?,',
        '            unique: get_bool(obj, "unique")?,',
        '            superunique: get_bool(obj, "superunique")?,',
        '            minion: get_bool(obj, "minion")?,',
        '            ghostly: get_bool(obj, "ghostly")?,',
        '            superunique_id: get_opt_u16(obj, "superunique_id")?,',
        '            umods: if get_opt_field(obj, "umods").is_some() { get_vec_u8(obj, "umods")? } else { Vec::new() },',
        '            name_seed: get_u16(obj, "name_seed")?,',
        '            hireling_owner: get_opt_u32(obj, "hireling_owner")?,',
        "        })",
        "    }",
        "}",
        "",
        "/// One decoded `SEND_OTHER` monster stat from S2C `0xAC` (`AssignNpc`).",
        "#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]",
        "pub struct DecodedSentStat {",
        "    pub stat: u16,",
        "    pub param: u32,",
        "    pub value: u32,",
        "}",
        "",
        "impl DecodedSentStat {",
        "    pub fn to_json(&self) -> JsonValue {",
        "        JsonValue::Object(vec![",
        '            ("stat".to_owned(), JsonValue::from_u64(u64::from(self.stat))),',
        '            ("param".to_owned(), JsonValue::from_u64(u64::from(self.param))),',
        '            ("value".to_owned(), JsonValue::from_u64(u64::from(self.value))),',
        "        ])",
        "    }",
        "",
        "    pub fn from_json(value: &JsonValue) -> Result<Self, String> {",
        '        let obj = value.as_object().ok_or_else(|| "expected DecodedSentStat object".to_owned())?;',
        "        Ok(Self {",
        '            stat: get_u16(obj, "stat")?,',
        '            param: get_opt_u32(obj, "param")?.unwrap_or(0),',
        '            value: get_u32(obj, "value")?,',
        "        })",
        "    }",
        "}",
        "",
        "/// Host-decoded S2C `0xAC` (`AssignNpc`) tail bitstream.",
        "#[derive(Clone, Debug, Default, PartialEq, Eq)]",
        "pub struct DecodedAssignBits {",
        "    pub mode: u8,",
        "    pub components: Option<[u8; 16]>,",
        "    pub unique: Option<DecodedUniqueInfo>,",
        "    pub stored_owner: Option<u32>,",
        "    pub stats: Vec<DecodedSentStat>,",
        "    pub padding_bits: u32,",
        "}",
        "",
        "impl DecodedAssignBits {",
        "    pub fn to_json(&self) -> JsonValue {",
        "        let mut out = vec![",
        '            ("mode".to_owned(), JsonValue::from_u64(u64::from(self.mode))),',
        '            ("stats".to_owned(), JsonValue::Array(self.stats.iter().map(|s| s.to_json()).collect())),',
        '            ("padding_bits".to_owned(), JsonValue::from_u64(u64::from(self.padding_bits))),',
        "        ];",
        "        if let Some(comp) = self.components {",
        '            out.push(("components".to_owned(), JsonValue::Array(comp.iter().map(|&v| JsonValue::from_u64(u64::from(v))).collect())));',
        "        }",
        '        if let Some(ref u) = self.unique { out.push(("unique".to_owned(), u.to_json())); }',
        '        if let Some(v) = self.stored_owner { out.push(("stored_owner".to_owned(), JsonValue::from_u64(u64::from(v)))); }',
        "        JsonValue::Object(out)",
        "    }",
        "",
        "    pub fn from_json(value: &JsonValue) -> Result<Self, String> {",
        '        let obj = value.as_object().ok_or_else(|| "expected DecodedAssignBits object".to_owned())?;',
        '        let components = match get_opt_field(obj, "components") {',
        "            None => None,",
        "            Some(_) => {",
        '                let raw = get_vec_u8(obj, "components")?;',
        "                if raw.len() != 16 {",
        '                    return Err(format!("expected 16 components, got {}", raw.len()));',
        "                }",
        "                let mut arr = [0u8; 16];",
        "                arr.copy_from_slice(&raw);",
        "                Some(arr)",
        "            }",
        "        };",
        "        Ok(Self {",
        '            mode: get_u8(obj, "mode")?,',
        "            components,",
        '            unique: get_opt_obj(obj, "unique", DecodedUniqueInfo::from_json)?,',
        '            stored_owner: get_opt_u32(obj, "stored_owner")?,',
        '            stats: get_opt_vec_obj(obj, "stats", DecodedSentStat::from_json)?.unwrap_or_default(),',
        '            padding_bits: get_opt_u32(obj, "padding_bits")?.unwrap_or(0),',
        "        })",
        "    }",
        "}",
        "",
        "/// One host-decoded stat entry from S2C `0xA8` (`SetState`) or `0xAA` (`AddState`).",
        "#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]",
        "pub struct DecodedStateStat {",
        "    pub stat: u16,",
        "    pub param: u32,",
        "    pub value: i32,",
        "}",
        "",
        "impl DecodedStateStat {",
        "    pub fn to_json(&self) -> JsonValue {",
        "        JsonValue::Object(vec![",
        '            ("stat".to_owned(), JsonValue::from_u64(u64::from(self.stat))),',
        '            ("param".to_owned(), JsonValue::from_u64(u64::from(self.param))),',
        '            ("value".to_owned(), JsonValue::from_i64(i64::from(self.value))),',
        "        ])",
        "    }",
        "",
        "    pub fn from_json(value: &JsonValue) -> Result<Self, String> {",
        '        let obj = value.as_object().ok_or_else(|| "expected DecodedStateStat object".to_owned())?;',
        "        Ok(Self {",
        '            stat: get_u16(obj, "stat")?,',
        '            param: get_opt_u32(obj, "param")?.unwrap_or(0),',
        '            value: get_i32(obj, "value")?,',
        "        })",
        "    }",
        "}",
        "",
        "/// One host-decoded state entry inside S2C `0xAA` (`AddState`).",
        "#[derive(Clone, Debug, Default, PartialEq, Eq)]",
        "pub struct DecodedUnitState {",
        "    pub state: u8,",
        "    pub stats: Option<Vec<DecodedStateStat>>,",
        "}",
        "",
        "impl DecodedUnitState {",
        "    pub fn to_json(&self) -> JsonValue {",
        '        let mut out = vec![("state".to_owned(), JsonValue::from_u64(u64::from(self.state)))];',
        "        if let Some(ref stats) = self.stats {",
        '            out.push(("stats".to_owned(), JsonValue::Array(stats.iter().map(|s| s.to_json()).collect())));',
        "        }",
        "        JsonValue::Object(out)",
        "    }",
        "",
        "    pub fn from_json(value: &JsonValue) -> Result<Self, String> {",
        '        let obj = value.as_object().ok_or_else(|| "expected DecodedUnitState object".to_owned())?;',
        "        Ok(Self {",
        '            state: get_u8(obj, "state")?,',
        '            stats: get_opt_vec_obj(obj, "stats", DecodedStateStat::from_json)?,',
        "        })",
        "    }",
        "}",
        "",
    ]


def render_rust_packets(model: ProtocolModel) -> str:
    c2s_typed = sum(1 for p in model.c2s if p.status == "typed")
    s2c_typed = sum(1 for p in model.s2c if p.status == "typed")
    lines: list[str] = [
        "//! @generated by `python tools/gen_mod_sdk.py` from `d2-proto`; do not edit manually.",
        f"//! Coverage: {c2s_typed} typed ({len(model.c2s)} total) C2S packets, "
        f"{s2c_typed} typed ({len(model.s2c)} total) S2C packets.",
        "#![allow(dead_code, clippy::all)]",
        "",
        "use crate::abi::PacketDirection;",
        "use crate::json::{",
        "    JsonValue, get_bool, get_field, get_i16, get_i32, get_i64, get_i8, get_nested_object,",
        "    get_opt_field, get_opt_i64, get_opt_obj, get_opt_string, get_opt_u16, get_opt_u32,",
        "    get_opt_u8, get_opt_vec_obj, get_string, get_u16, get_u32, get_u8, get_vec_obj,",
        "    get_vec_u16, get_vec_u32, get_vec_u8,",
        "};",
        "",
        "/// Trait implemented by every generated C2S and S2C packet struct.",
        "pub trait PacketCodec: Sized {",
        "    const OPCODE: u8;",
        "    const DIRECTION: PacketDirection;",
        "    fn to_envelope_json(&self) -> JsonValue;",
        "    fn from_envelope_json(value: &JsonValue) -> Result<Self, String>;",
        "}",
        "",
        "#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]",
        "pub struct Position {",
        "    pub x: u16,",
        "    pub y: u16,",
        "}",
        "",
        "impl Position {",
        "    pub fn to_json(&self) -> JsonValue {",
        '        JsonValue::Object(vec![("x".to_owned(), JsonValue::from_u64(u64::from(self.x))), ("y".to_owned(), JsonValue::from_u64(u64::from(self.y)))])',
        "    }",
        "    pub fn from_json(value: &JsonValue) -> Result<Self, String> {",
        '        let obj = value.as_object().ok_or_else(|| "expected Position object".to_owned())?;',
        '        Ok(Self { x: get_u16(obj, "x")?, y: get_u16(obj, "y")? })',
        "    }",
        "}",
        "",
        "#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]",
        "pub enum CastHand {",
        "    Left,",
        "    Right,",
        "}",
        "",
        "#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]",
        "pub enum CastRepeat {",
        "    Press,",
        "    Held,",
        "}",
        "",
        "#[derive(Clone, Copy, Debug, PartialEq, Eq)]",
        "pub struct CastAt {",
        "    pub hand: CastHand,",
        "    pub repeat: CastRepeat,",
        "    pub x: u16,",
        "    pub y: u16,",
        "}",
        "",
        "#[derive(Clone, Copy, Debug, PartialEq, Eq)]",
        "pub struct CastOn {",
        "    pub hand: CastHand,",
        "    pub repeat: CastRepeat,",
        "    pub stand: bool,",
        "    pub unit_type: u32,",
        "    pub unit_id: u32,",
        "}",
        "",
        "#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]",
        "pub struct UnitUpdate {",
        "    pub unit_type: u8,",
        "    pub unit_id: u32,",
        "    pub position: Position,",
        "}",
        "",
        "impl UnitUpdate {",
        "    pub fn to_json(&self) -> JsonValue {",
        "        JsonValue::Object(vec![",
        '            ("unit_type".to_owned(), JsonValue::from_u64(u64::from(self.unit_type))),',
        '            ("unit_id".to_owned(), JsonValue::from_u64(u64::from(self.unit_id))),',
        '            ("position".to_owned(), self.position.to_json()),',
        "        ])",
        "    }",
        "    pub fn from_json(value: &JsonValue) -> Result<Self, String> {",
        '        let obj = value.as_object().ok_or_else(|| "expected UnitUpdate object".to_owned())?;',
        "        Ok(Self {",
        '            unit_type: get_u8(obj, "unit_type")?,',
        '            unit_id: get_u32(obj, "unit_id")?,',
        '            position: Position::from_json(get_field(obj, "position")?)?,',
        "        })",
        "    }",
        "}",
        "",
    ]
    lines.extend(_render_rust_host_decoded_types())

    for elem_name, fields in sorted(model.elements.items()):
        lines.append("#[derive(Clone, Debug, Default, PartialEq, Eq)]")
        lines.append(f"pub struct {elem_name} {{")
        for f in fields:
            lines.append(f"    pub {f.name}: {f.rust_type},")
        lines.append("}")
        lines.append(f"impl {elem_name} {{")
        lines.append("    pub fn to_json(&self) -> JsonValue {")
        lines.append(f"        let mut out = Vec::with_capacity({len(fields)});")
        for f in fields:
            lines.append(f'        out.push(("{f.name}".to_owned(), {_rust_field_encode_expr(f.name, f.rust_type)}));')
        lines.append("        JsonValue::Object(out)")
        lines.append("    }")
        lines.append("    pub fn from_json(value: &JsonValue) -> Result<Self, String> {")
        lines.append(f'        let obj = value.as_object().ok_or_else(|| "expected {elem_name} object".to_owned())?;')
        lines.append("        Ok(Self {")
        for f in fields:
            lines.append(f"            {f.name}: {_rust_field_decode_expr(f.name, f.rust_type)},")
        lines.append("        })")
        lines.append("    }")
        lines.append("}")
        lines.append("")

    # Opcode modules
    lines.append("pub mod c2s_opcode {")
    for pkt in model.c2s:
        lines.append(f"    pub const {pkt.snake_name.upper()}: u8 = 0x{pkt.opcode:02X};")
    lines.append("}")
    lines.append("")
    lines.append("pub mod s2c_opcode {")
    for pkt in model.s2c:
        lines.append(f"    pub const {pkt.snake_name.upper()}: u8 = 0x{pkt.opcode:02X};")
    lines.append("}")
    lines.append("")

    # C2S module
    lines.append("pub mod c2s {")
    lines.append("    use super::*;")
    lines.append("")
    for pkt in model.c2s:
        doc = f"C2S `0x{pkt.opcode:02X}` `{pkt.snake_name}` ({pkt.status})."
        if pkt.note:
            doc += f" {sanitize_doc(pkt.note)}"
        lines.append(f"    /// {doc}")
        lines.append("    #[derive(Clone, Debug, Default, PartialEq, Eq)]")
        lines.append(f"    pub struct {pkt.pascal_name} {{")
        for f in pkt.fields:
            lines.append(f"        pub {f.name}: {f.rust_type},")
        lines.append("    }")
        lines.extend(_render_rust_packet_codec(pkt))
        lines.append("")
    lines.append("}")
    lines.append("")

    # S2C module
    lines.append("pub mod s2c {")
    lines.append("    use super::*;")
    lines.append("")
    for pkt in model.s2c:
        doc = f"S2C `0x{pkt.opcode:02X}` `{pkt.snake_name}` ({pkt.status})."
        if pkt.note:
            doc += f" {sanitize_doc(pkt.note)}"
        lines.append(f"    /// {doc}")
        lines.append("    #[derive(Clone, Debug, Default, PartialEq, Eq)]")
        lines.append(f"    pub struct {pkt.pascal_name} {{")
        for f in pkt.fields:
            lines.append(f"        pub {f.name}: {f.rust_type},")
        lines.append("    }")
        lines.extend(_render_rust_packet_codec(pkt))
        lines.append("")
    lines.append("}")
    lines.append("")
    return "\n".join(lines)


def render_rust_sdk(model: ProtocolModel) -> str:
    collisions = _colliding_names(model)
    lines: list[str] = [
        "//! @generated by `python tools/gen_mod_sdk.py` from `d2-proto`; do not edit manually.",
        "#![allow(dead_code, clippy::all)]",
        "",
        "use std::collections::BTreeMap;",
        "",
        "use crate::abi::{",
        "    HookPhase, LogLevel, ModNetTarget, PacketDirection, PacketVerdictCode, WorldUnitSnapshot,",
        "    host_deregister_hook, host_dispatch_hook, host_get_mod_channel_id, host_land_corpse,",
        "    host_log, host_query_monsters_and_corpses, host_read_asset, host_register_hook,",
        "    host_send_mod_message, host_send_packet, host_set_corpse_airborne, host_set_packet_output,",
        "    host_subscribe_packet,",
        "};",
        "use crate::json::JsonValue;",
        "use crate::packets::{CastAt, CastHand, CastOn, CastRepeat, PacketCodec, c2s, s2c};",
        "",
        "/// Typed verdict returned by every per-opcode packet callback.",
        "#[derive(Clone, Debug, PartialEq, Eq)]",
        "pub enum PacketVerdict<T> {",
        "    /// Forward/process the packet unchanged.",
        "    Allow,",
        "    /// Suppress/drop the packet completely.",
        "    Block,",
        "    /// Replace the packet with mutated fields and re-encode via `d2-gs`.",
        "    Modify(T),",
        "}",
        "",
        "/// Metadata passed alongside every decoded packet callback.",
        "#[derive(Clone, Copy, Debug, PartialEq, Eq)]",
        "pub struct PacketContext {",
        "    pub direction: PacketDirection,",
        "    pub opcode: u8,",
        "    pub peer_id: u32,",
        "}",
        "",
        "type RawPacketHandler = Box<dyn FnMut(PacketContext, &JsonValue) -> PacketVerdict<JsonValue>>;",
        "type NetMessageHandler = Box<dyn FnMut(u32, u16, &[u8])>;",
        "",
        "/// Stateful typed mod runtime managing packet subscriptions, `0xEC` handlers, and host calls.",
        "#[derive(Default)]",
        "pub struct ModApp {",
        "    c2s_handlers: BTreeMap<u8, Vec<RawPacketHandler>>,",
        "    s2c_handlers: BTreeMap<u8, Vec<RawPacketHandler>>,",
        "    net_handlers: Vec<NetMessageHandler>,",
        "}",
        "",
        "impl ModApp {",
        "    pub fn new() -> Self {",
        "        Self::default()",
        "    }",
        "",
        "    // -------------------------------------------------------------------------",
        "    // Logging, Assets, Engine Hooks, Dynamic `0xEC` Channels, and World Queries",
        "    // -------------------------------------------------------------------------",
        "",
        "    pub fn log(&self, level: LogLevel, message: &str) { host_log(level, message); }",
        "    pub fn log_error(&self, message: &str) { host_log(LogLevel::Error, message); }",
        "    pub fn log_warn(&self, message: &str) { host_log(LogLevel::Warn, message); }",
        "    pub fn log_info(&self, message: &str) { host_log(LogLevel::Info, message); }",
        "    pub fn log_debug(&self, message: &str) { host_log(LogLevel::Debug, message); }",
        "    pub fn read_asset(&self, virtual_path: &str) -> Option<Vec<u8>> { host_read_asset(virtual_path) }",
        "    pub fn register_hook(&self, hook_id: &str, phase: HookPhase, priority: i32, callback_id: u32) -> i64 {",
        "        host_register_hook(hook_id, phase, priority, callback_id)",
        "    }",
        "    pub fn deregister_hook(&self, handle_id: i64) -> bool { host_deregister_hook(handle_id) }",
        "    pub fn dispatch_hook(&self, hook_id: &str, payload_json: &[u8]) -> Option<Vec<u8>> {",
        "        host_dispatch_hook(hook_id, payload_json)",
        "    }",
        "",
        "    pub fn mod_channel_id(&self) -> Option<u16> { host_get_mod_channel_id() }",
        "",
        "    /// Sends a raw `0xEC` mod-channel message (`channel_id = 0` uses this mod's assigned channel).",
        "    pub fn send_mod_message(&self, target: ModNetTarget, payload: &[u8], channel_id: u16) -> i32 {",
        "        host_send_mod_message(target, channel_id, payload)",
        "    }",
        "",
        "    /// Registers a callback for inbound `0xEC` mod-channel messages.",
        "    pub fn on_net_message<F>(&mut self, handler: F)",
        "    where",
        "        F: FnMut(u32, u16, &[u8]) + 'static,",
        "    {",
        "        self.net_handlers.push(Box::new(handler));",
        "    }",
        "",
        "    pub fn query_monsters_and_corpses(&self) -> Result<Vec<WorldUnitSnapshot>, String> {",
        "        host_query_monsters_and_corpses()",
        "    }",
        "",
        "    pub fn set_corpse_airborne(&self, unit_id: u32, airborne: bool) -> Result<bool, i32> {",
        "        host_set_corpse_airborne(unit_id, airborne)",
        "    }",
        "",
        "    pub fn land_corpse(&self, unit_id: u32, target_x: i32, target_y: i32) -> Result<(i32, i32), i64> {",
        "        host_land_corpse(unit_id, target_x, target_y)",
        "    }",
        "",
        "    // -------------------------------------------------------------------------",
        "    // Generic Packet Subscription, Injection, and ABI Dispatch",
        "    // -------------------------------------------------------------------------",
        "",
        "    pub fn on_packet<P, F>(&mut self, mut handler: F)",
        "    where",
        "        P: PacketCodec + 'static,",
        "        F: FnMut(PacketContext, P) -> PacketVerdict<P> + 'static,",
        "    {",
        "        let map = match P::DIRECTION {",
        "            PacketDirection::C2S => &mut self.c2s_handlers,",
        "            PacketDirection::S2C => &mut self.s2c_handlers,",
        "        };",
        "        let list = map.entry(P::OPCODE).or_insert_with(|| {",
        "            let _ = host_subscribe_packet(P::DIRECTION, P::OPCODE);",
        "            Vec::new()",
        "        });",
        "        list.push(Box::new(move |ctx, envelope| match P::from_envelope_json(envelope) {",
        "            Ok(pkt) => match handler(ctx, pkt) {",
        "                PacketVerdict::Allow => PacketVerdict::Allow,",
        "                PacketVerdict::Block => PacketVerdict::Block,",
        "                PacketVerdict::Modify(updated) => PacketVerdict::Modify(updated.to_envelope_json()),",
        "            },",
        "            Err(err) => {",
        '                host_log(LogLevel::Error, &format!("packet decode error (0x{:02X}): {err}", ctx.opcode));',
        "                PacketVerdict::Allow",
        "            }",
        "        }));",
        "    }",
        "",
        "    pub fn send_packet<P: PacketCodec>(&self, target: ModNetTarget, packet: &P) -> i32 {",
        "        let json = packet.to_envelope_json().to_json_string();",
        "        host_send_packet(target, P::OPCODE, json.as_bytes())",
        "    }",
        "",
        "    /// Dispatches an incoming `d2r_mod_on_packet` call from the host.",
        "    pub fn dispatch_packet(&mut self, dir: PacketDirection, opcode: u8, peer_id: u32, json_bytes: &[u8]) -> i32 {",
        "        let handlers = match dir {",
        "            PacketDirection::C2S => self.c2s_handlers.get_mut(&opcode),",
        "            PacketDirection::S2C => self.s2c_handlers.get_mut(&opcode),",
        "        };",
        "        let Some(handlers) = handlers else {",
        "            return PacketVerdictCode::Allow as i32;",
        "        };",
        "        let Ok(text) = core::str::from_utf8(json_bytes) else {",
        "            return PacketVerdictCode::Allow as i32;",
        "        };",
        "        let Ok(mut current) = JsonValue::parse(text) else {",
        "            return PacketVerdictCode::Allow as i32;",
        "        };",
        "        let ctx = PacketContext { direction: dir, opcode, peer_id };",
        "        let mut modified = false;",
        "        for handler in handlers.iter_mut() {",
        "            match handler(ctx, &current) {",
        "                PacketVerdict::Allow => {}",
        "                PacketVerdict::Block => return PacketVerdictCode::Block as i32,",
        "                PacketVerdict::Modify(next) => {",
        "                    current = next;",
        "                    modified = true;",
        "                }",
        "            }",
        "        }",
        "        if modified {",
        "            let out = current.to_json_string();",
        "            let _ = host_set_packet_output(out.as_bytes());",
        "            return PacketVerdictCode::Modify as i32;",
        "        }",
        "        PacketVerdictCode::Allow as i32",
        "    }",
        "",
        "    /// Dispatches an incoming `d2r_mod_on_net_message` call from the host.",
        "    pub fn dispatch_net_message(&mut self, sender_id: u32, channel_id: u16, payload: &[u8]) -> i32 {",
        "        for handler in self.net_handlers.iter_mut() {",
        "            handler(sender_id, channel_id, payload);",
        "        }",
        "        0",
        "    }",
        "",
        "    // -------------------------------------------------------------------------",
        "    // Ergonomic Multi-Opcode Cast & UTF-8 Chat Helpers",
        "    // -------------------------------------------------------------------------",
        "",
        "    pub fn on_cast_at<F>(&mut self, handler: F)",
        "    where",
        "        F: FnMut(PacketContext, CastAt) -> PacketVerdict<CastAt> + Clone + 'static,",
        "    {",
        "        let mut h1 = handler.clone();",
        "        self.on_c2s_left_skill_at(move |ctx, p| match h1(ctx, CastAt { hand: CastHand::Left, repeat: CastRepeat::Press, x: p.x, y: p.y }) {",
        "            PacketVerdict::Allow => PacketVerdict::Allow,",
        "            PacketVerdict::Block => PacketVerdict::Block,",
        "            PacketVerdict::Modify(v) => PacketVerdict::Modify(c2s::LeftSkillAt { x: v.x, y: v.y }),",
        "        });",
        "        let mut h2 = handler.clone();",
        "        self.on_c2s_left_skill_at_held(move |ctx, p| match h2(ctx, CastAt { hand: CastHand::Left, repeat: CastRepeat::Held, x: p.x, y: p.y }) {",
        "            PacketVerdict::Allow => PacketVerdict::Allow,",
        "            PacketVerdict::Block => PacketVerdict::Block,",
        "            PacketVerdict::Modify(v) => PacketVerdict::Modify(c2s::LeftSkillAtHeld { x: v.x, y: v.y }),",
        "        });",
        "        let mut h3 = handler.clone();",
        "        self.on_c2s_right_skill_at(move |ctx, p| match h3(ctx, CastAt { hand: CastHand::Right, repeat: CastRepeat::Press, x: p.x, y: p.y }) {",
        "            PacketVerdict::Allow => PacketVerdict::Allow,",
        "            PacketVerdict::Block => PacketVerdict::Block,",
        "            PacketVerdict::Modify(v) => PacketVerdict::Modify(c2s::RightSkillAt { x: v.x, y: v.y }),",
        "        });",
        "        let mut h4 = handler;",
        "        self.on_c2s_right_skill_at_held(move |ctx, p| match h4(ctx, CastAt { hand: CastHand::Right, repeat: CastRepeat::Held, x: p.x, y: p.y }) {",
        "            PacketVerdict::Allow => PacketVerdict::Allow,",
        "            PacketVerdict::Block => PacketVerdict::Block,",
        "            PacketVerdict::Modify(v) => PacketVerdict::Modify(c2s::RightSkillAtHeld { x: v.x, y: v.y }),",
        "        });",
        "    }",
        "",
        "    pub fn send_cast_at(&self, target: ModNetTarget, cast: CastAt) -> i32 {",
        "        match (cast.hand, cast.repeat) {",
        "            (CastHand::Left, CastRepeat::Press) => self.send_c2s_left_skill_at(target, &c2s::LeftSkillAt { x: cast.x, y: cast.y }),",
        "            (CastHand::Left, CastRepeat::Held) => self.send_c2s_left_skill_at_held(target, &c2s::LeftSkillAtHeld { x: cast.x, y: cast.y }),",
        "            (CastHand::Right, CastRepeat::Press) => self.send_c2s_right_skill_at(target, &c2s::RightSkillAt { x: cast.x, y: cast.y }),",
        "            (CastHand::Right, CastRepeat::Held) => self.send_c2s_right_skill_at_held(target, &c2s::RightSkillAtHeld { x: cast.x, y: cast.y }),",
        "        }",
        "    }",
        "",
        "    pub fn send_cast_on(&self, target: ModNetTarget, cast: CastOn) -> i32 {",
        "        match (cast.hand, cast.repeat, cast.stand) {",
        "            (CastHand::Left, CastRepeat::Press, false) => self.send_c2s_left_skill_on(target, &c2s::LeftSkillOn { unit_type: cast.unit_type, unit_id: cast.unit_id }),",
        "            (CastHand::Left, CastRepeat::Press, true) => self.send_c2s_left_skill_on_stand(target, &c2s::LeftSkillOnStand { unit_type: cast.unit_type, unit_id: cast.unit_id }),",
        "            (CastHand::Left, CastRepeat::Held, false) => self.send_c2s_left_skill_on_held(target, &c2s::LeftSkillOnHeld { unit_type: cast.unit_type, unit_id: cast.unit_id }),",
        "            (CastHand::Left, CastRepeat::Held, true) => self.send_c2s_left_skill_on_stand_held(target, &c2s::LeftSkillOnStandHeld { unit_type: cast.unit_type, unit_id: cast.unit_id }),",
        "            (CastHand::Right, CastRepeat::Press, false) => self.send_c2s_right_skill_on(target, &c2s::RightSkillOn { unit_type: cast.unit_type, unit_id: cast.unit_id }),",
        "            (CastHand::Right, CastRepeat::Press, true) => self.send_c2s_right_skill_on_stand(target, &c2s::RightSkillOnStand { unit_type: cast.unit_type, unit_id: cast.unit_id }),",
        "            (CastHand::Right, CastRepeat::Held, false) => self.send_c2s_right_skill_on_held(target, &c2s::RightSkillOnHeld { unit_type: cast.unit_type, unit_id: cast.unit_id }),",
        "            (CastHand::Right, CastRepeat::Held, true) => self.send_c2s_right_skill_on_stand_held(target, &c2s::RightSkillOnStandHeld { unit_type: cast.unit_type, unit_id: cast.unit_id }),",
        "        }",
        "    }",
        "",
        "    /// Convenience wrapper for C2S `0x15` chat using `&str`.",
        "    pub fn send_chat_text(&self, target: ModNetTarget, message: &str, chat_type: u8, recipient: &str) -> i32 {",
        "        self.send_c2s_chat(target, &c2s::Chat {",
        "            chat_type,",
        "            language: 0,",
        "            message: message.as_bytes().to_vec(),",
        "            target: recipient.as_bytes().to_vec(),",
        "            extra: Vec::new(),",
        "        })",
        "    }",
        "",
        "    /// Convenience wrapper for S2C `0x26` server chat using `&str`.",
        "    pub fn send_server_chat_text(",
        "        &self,",
        "        target: ModNetTarget,",
        "        sender_name: &str,",
        "        message: &str,",
        "        chat_type: u8,",
        "        message_color: u8,",
        "        name_color: u8,",
        "    ) -> i32 {",
        "        self.send_s2c_chat(target, &s2c::Chat {",
        "            chat_type,",
        "            language: 0,",
        "            unit_type: 0,",
        "            unit_id: 0,",
        "            message_color,",
        "            name_color,",
        "            name: sender_name.as_bytes().to_vec(),",
        "            message: message.as_bytes().to_vec(),",
        "        })",
        "    }",
        "",
        "    // -------------------------------------------------------------------------",
        "    // Auto-Generated Per-Opcode C2S Callbacks & `send_*` Helpers",
        "    // -------------------------------------------------------------------------",
        "",
    ]

    for pkt in model.c2s:
        s = pkt.snake_name
        p = pkt.pascal_name
        lines.append(f"    pub fn on_c2s_{s}<F>(&mut self, handler: F) where F: FnMut(PacketContext, c2s::{p}) -> PacketVerdict<c2s::{p}> + 'static {{")
        lines.append(f"        self.on_packet::<c2s::{p}, _>(handler);")
        lines.append("    }")
        if s not in collisions or s in ("chat", "quest_log"):
            lines.append(f"    pub fn on_{s}<F>(&mut self, handler: F) where F: FnMut(PacketContext, c2s::{p}) -> PacketVerdict<c2s::{p}> + 'static {{")
            lines.append(f"        self.on_c2s_{s}(handler);")
            lines.append("    }")
        lines.append(f"    pub fn send_c2s_{s}(&self, target: ModNetTarget, packet: &c2s::{p}) -> i32 {{")
        lines.append("        self.send_packet(target, packet)")
        lines.append("    }")
        if s not in collisions or s in ("chat", "quest_log"):
            lines.append(f"    pub fn send_{s}(&self, target: ModNetTarget, packet: &c2s::{p}) -> i32 {{")
            lines.append(f"        self.send_c2s_{s}(target, packet)")
            lines.append("    }")

    lines.extend(
        [
            "",
            "    // -------------------------------------------------------------------------",
            "    // Auto-Generated Per-Opcode S2C Callbacks & `send_*` Helpers",
            "    // -------------------------------------------------------------------------",
            "",
        ]
    )

    for pkt in model.s2c:
        s = pkt.snake_name
        p = pkt.pascal_name
        lines.append(f"    pub fn on_s2c_{s}<F>(&mut self, handler: F) where F: FnMut(PacketContext, s2c::{p}) -> PacketVerdict<s2c::{p}> + 'static {{")
        lines.append(f"        self.on_packet::<s2c::{p}, _>(handler);")
        lines.append("    }")
        if s not in collisions:
            lines.append(f"    pub fn on_{s}<F>(&mut self, handler: F) where F: FnMut(PacketContext, s2c::{p}) -> PacketVerdict<s2c::{p}> + 'static {{")
            lines.append(f"        self.on_s2c_{s}(handler);")
            lines.append("    }")
        lines.append(f"    pub fn send_s2c_{s}(&self, target: ModNetTarget, packet: &s2c::{p}) -> i32 {{")
        lines.append("        self.send_packet(target, packet)")
        lines.append("    }")
        if s not in collisions:
            lines.append(f"    pub fn send_{s}(&self, target: ModNetTarget, packet: &s2c::{p}) -> i32 {{")
            lines.append(f"        self.send_s2c_{s}(target, packet)")
            lines.append("    }")

    lines.append("}")
    lines.append("")
    return "\n".join(lines)


def build_outputs(model: ProtocolModel) -> dict[Path, str]:
    return {
        Path("mods/sdk/ts/abi.ts"): render_ts_abi(model),
        Path("mods/sdk/ts/packets.ts"): render_ts_packets(model),
        Path("mods/sdk/ts/sdk.ts"): render_ts_sdk(model),
        Path("mods/sdk/ts/assemblyscript/d2r_host.ts"): render_assemblyscript_host(model),
        Path("mods/sdk/rust/src/abi.rs"): render_rust_abi(model),
        Path("mods/sdk/rust/src/packets.rs"): render_rust_packets(model),
        Path("mods/sdk/rust/src/sdk.rs"): render_rust_sdk(model),
    }


def write_or_check(root: Path, outputs: dict[Path, str], check: bool) -> int:
    stale: list[str] = []
    for rel_path, content in sorted(outputs.items()):
        full_path = root / rel_path
        expected_bytes = content.encode("utf-8")
        if check:
            if not full_path.is_file():
                stale.append(f"MISSING: {rel_path.as_posix()}")
                continue
            actual_bytes = full_path.read_bytes()
            if actual_bytes != expected_bytes:
                diff = "".join(
                    difflib.unified_diff(
                        actual_bytes.decode("utf-8", errors="replace").splitlines(keepends=True)[:40],
                        content.splitlines(keepends=True)[:40],
                        fromfile=f"a/{rel_path.as_posix()}",
                        tofile=f"b/{rel_path.as_posix()}",
                    )
                )
                stale.append(f"DIFF: {rel_path.as_posix()}\n{diff}")
        else:
            full_path.parent.mkdir(parents=True, exist_ok=True)
            with open(full_path, "wb") as fh:
                fh.write(expected_bytes)
    if check:
        if stale:
            sys.stderr.write("Generated SDK files are out of date:\n" + "\n".join(stale) + "\n")
            return 1
        print(f"OK: {len(outputs)} generated SDK files match d2-proto byte-for-byte.")
    else:
        print(f"Generated {len(outputs)} SDK files under mods/sdk/.")
    return 0


# ---------------------------------------------------------------------------
# Built-in Unit Tests (`python tools/gen_mod_sdk.py --test`)
# ---------------------------------------------------------------------------


class ModSdkGeneratorTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls) -> None:
        cls.proto_dir = resolve_d2_proto()
        cls.model = load_protocol(cls.proto_dir)
        cls.outputs = build_outputs(cls.model)

    def test_packet_counts_match_catalogue(self) -> None:
        c2s_typed = [p for p in self.model.c2s if p.status == "typed"]
        s2c_typed = [p for p in self.model.s2c if p.status == "typed"]
        self.assertEqual(len(c2s_typed), 96)
        self.assertEqual(len(s2c_typed), 130)
        self.assertEqual(len(self.model.c2s), 103)
        self.assertEqual(len(self.model.s2c), 146)

    def test_opcodes_are_unique_and_sorted(self) -> None:
        c2s_ops = [p.opcode for p in self.model.c2s]
        s2c_ops = [p.opcode for p in self.model.s2c]
        self.assertEqual(c2s_ops, sorted(set(c2s_ops)))
        self.assertEqual(s2c_ops, sorted(set(s2c_ops)))

    def test_generator_is_byte_for_byte_deterministic(self) -> None:
        model2 = load_protocol(self.proto_dir)
        outputs2 = build_outputs(model2)
        self.assertEqual(self.outputs, outputs2)

    def test_abi_constants_and_world_snapshot_match_d2_proto(self) -> None:
        abi = self.model.abi
        self.assertEqual(abi.mod_manifest_opcode, 0xE9)
        self.assertEqual(abi.mod_handshake_opcode, 0xEA)
        self.assertEqual(abi.mod_reject_opcode, 0xEB)
        self.assertEqual(abi.mod_message_opcode, 0xEC)
        self.assertEqual(abi.max_mod_message_payload, 16 * 1024)
        self.assertEqual(abi.max_mod_packet_json, 64 * 1024)
        field_names = [f.name for f in abi.world_unit_fields]
        self.assertEqual(
            field_names,
            ["unit_id", "class_id", "x", "y", "hp", "alive", "is_corpse", "airborne", "rarity"],
        )

    def test_owner_coded_envelopes_match_mod_packets(self) -> None:
        by_c2s = {p.opcode: p for p in self.model.c2s}
        by_s2c = {p.opcode: p for p in self.model.s2c}

        self.assertEqual(by_c2s[0x01].envelope, EnvelopeSpec("move_struct", "Move", "Walk"))
        self.assertEqual(by_c2s[0x41].envelope, EnvelopeSpec("move_unit", "Move", "Resurrect"))
        self.assertEqual(
            by_c2s[0x05].envelope,
            EnvelopeSpec("c2s_cast_point", "Cast", None, None, "Left", "Press", False),
        )
        self.assertEqual(
            by_c2s[0x11].envelope,
            EnvelopeSpec("c2s_cast_unit", "Cast", None, None, "Right", "Held", True),
        )
        self.assertEqual(by_c2s[0x15].envelope, EnvelopeSpec("direct", "Chat"))
        self.assertEqual(by_s2c[0x0C].envelope, EnvelopeSpec("s2c_cast_struct", "Cast", "UnitHit"))
        self.assertEqual(
            by_s2c[0x0E].fields,
            (
                FieldSpec("unit_type", "u8"),
                FieldSpec("unit_id", "u32"),
                FieldSpec("message", "u8"),
                FieldSpec("targetable", "bool"),
                FieldSpec("anim_mode", "u32"),
            ),
        )
        self.assertEqual(by_s2c[0x16].envelope, EnvelopeSpec("s2c_motion_updates", "Motion", "UnitUpdates"))
        self.assertEqual(
            by_s2c[0x74].envelope,
            EnvelopeSpec("s2c_motion_corpse", "Motion", "Corpse", ("player_message", True)),
        )
        self.assertEqual(
            by_s2c[0x8E].envelope,
            EnvelopeSpec("s2c_motion_corpse", "Motion", "Corpse", ("player_message", False)),
        )
        self.assertEqual(by_s2c[0xB0].envelope, EnvelopeSpec("s2c_motion_unit", "Motion", "Terminated"))
        self.assertEqual(by_s2c[0xAC].envelope, EnvelopeSpec("direct", "AssignNpc"))

    def test_generated_ts_and_rust_expose_all_opcodes_and_helpers(self) -> None:
        ts_sdk = self.outputs[Path("mods/sdk/ts/sdk.ts")]
        ts_packets = self.outputs[Path("mods/sdk/ts/packets.ts")]
        rs_sdk = self.outputs[Path("mods/sdk/rust/src/sdk.rs")]
        rs_packets = self.outputs[Path("mods/sdk/rust/src/packets.rs")]

        for symbol in (
            "onWalk(",
            "onRun(",
            "onCastAt(",
            "onUnitHit(",
            "onAssignNpc(",
            "onChat(",
            "sendChat(",
            "sendWalk(",
            "sendModMessage(",
            "queryMonstersAndCorpses(",
            "setCorpseAirborne(",
            "landCorpse(",
        ):
            self.assertIn(symbol, ts_sdk, f"Missing TS SDK helper: {symbol}")

        for symbol in (
            "fn on_walk",
            "fn on_run",
            "fn on_cast_at",
            "fn on_unit_hit",
            "fn on_assign_npc",
            "fn on_chat",
            "fn send_chat",
            "fn send_walk",
            "fn send_mod_message",
            "fn query_monsters_and_corpses",
            "fn set_corpse_airborne",
            "fn land_corpse",
        ):
            self.assertIn(symbol, rs_sdk, f"Missing Rust SDK helper: {symbol}")

        for pkt in self.model.c2s:
            self.assertIn(f"interface C2S{pkt.pascal_name} {{", ts_packets)
            self.assertIn(f"pub struct {pkt.pascal_name} {{", rs_packets)
        for pkt in self.model.s2c:
            self.assertIn(f"interface S2C{pkt.pascal_name} {{", ts_packets)
            self.assertIn(f"pub struct {pkt.pascal_name} {{", rs_packets)

    def test_generated_files_use_lf_and_no_trailing_cr(self) -> None:
        for rel, content in self.outputs.items():
            self.assertNotIn("\r", content, f"CR found in {rel}")
            self.assertTrue(content.endswith("\n"), f"Missing trailing newline in {rel}")

    def test_all_host_imports_present_in_ts_as_and_rust(self) -> None:
        ts_abi = self.outputs[Path("mods/sdk/ts/abi.ts")]
        as_host = self.outputs[Path("mods/sdk/ts/assemblyscript/d2r_host.ts")]
        rs_abi = self.outputs[Path("mods/sdk/rust/src/abi.rs")]
        for name, _, _ in EXPECTED_HOST_IMPORTS:
            self.assertIn(f"  {name}(", ts_abi, f"Missing TS ABI import: {name}")
            self.assertIn(f'@external("d2r_host", "{name}")', as_host, f"Missing AS import: {name}")
            self.assertIn(f"    fn {name}(", rs_abi, f"Missing Rust extern import: {name}")

    def test_every_packet_field_present_in_generated_ts_and_rust(self) -> None:
        ts_packets = self.outputs[Path("mods/sdk/ts/packets.ts")]
        rs_packets = self.outputs[Path("mods/sdk/rust/src/packets.rs")]
        for pkt in (*self.model.c2s, *self.model.s2c):
            for field in pkt.fields:
                self.assertIn(ts_field_decl(field), ts_packets)
                self.assertIn(f"        pub {field.name}: {field.rust_type},", rs_packets)

    def test_host_decoded_bitstream_types_and_fields_present(self) -> None:
        ts_packets = self.outputs[Path("mods/sdk/ts/packets.ts")]
        as_host = self.outputs[Path("mods/sdk/ts/assemblyscript/d2r_host.ts")]
        rs_packets = self.outputs[Path("mods/sdk/rust/src/packets.rs")]

        for type_name in EXPECTED_HOST_DECODED_TYPES:
            self.assertIn(type_name, ts_packets, f"Missing TS decoded type: {type_name}")
            self.assertIn(type_name, rs_packets, f"Missing Rust decoded type: {type_name}")

        for needle in (
            "export namespace HostDecodedField {",
            "export function isHostDecodedS2cOpcode(",
            'ItemWorld: string = "decoded"',
            'SetState: string = "decoded_stats"',
            'AddState: string = "decoded_states"',
        ):
            self.assertIn(needle, as_host, f"Missing AssemblyScript decoded schema symbol: {needle}")

        by_s2c = {p.opcode: p for p in self.model.s2c}
        self.assertIn(FieldSpec("decoded", "Option<DecodedItem>"), by_s2c[0x9C].fields)
        self.assertIn(FieldSpec("decoded", "Option<DecodedItem>"), by_s2c[0x9D].fields)
        self.assertIn(FieldSpec("decoded", "Option<DecodedAssignBits>"), by_s2c[0xAC].fields)
        self.assertIn(FieldSpec("decoded_stats", "Option<Vec<DecodedStateStat>>"), by_s2c[0xA8].fields)
        self.assertIn(FieldSpec("decoded_states", "Option<Vec<DecodedUnitState>>"), by_s2c[0xAA].fields)


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description="Generate or verify Typed Wasm Mod SDK from d2-proto.")
    parser.add_argument("--d2-proto", help="Path to sibling d2-proto checkout (auto-detected by default).")
    parser.add_argument("--check", action="store_true", help="Verify generated files match d2-proto.")
    parser.add_argument("--test", action="store_true", help="Run built-in unit tests.")
    args = parser.parse_args(argv)

    if args.d2_proto:
        os.environ["D2R_PROTO_DIR"] = args.d2_proto

    exit_code = 0
    if args.check or not args.test:
        proto_dir = resolve_d2_proto(args.d2_proto)
        model = load_protocol(proto_dir)
        outputs = build_outputs(model)
        exit_code = write_or_check(REPO_ROOT, outputs, check=args.check)
        if exit_code != 0:
            return exit_code

    if args.test:
        suite = unittest.defaultTestLoader.loadTestsFromTestCase(ModSdkGeneratorTests)
        result = unittest.TextTestRunner(verbosity=2).run(suite)
        return 0 if result.wasSuccessful() else 1

    return exit_code


if __name__ == "__main__":
    raise SystemExit(main())
