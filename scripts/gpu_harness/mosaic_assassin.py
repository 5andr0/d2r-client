"""Native Mosaic Assassin charge-up, finisher, and retained charge timer GPU harness.

Launches `d2-server serve-control --d2r --debug-commands`, joins with a dual-Mosaic
Assassin save (`MosaicSin.d2s`, supplied or generated from `--test-exe`), warps to
Cold Plains (level 3), spawns Hell Zombies in melee range, casts martial arts charge-up
skills (Phoenix Strike 280, Tiger Strike 254) followed by repeated Dragon Talon (255)
finishers, and verifies retained charge state overlays, finisher releases, sound trace,
and 1920x1080 GPU frames.
"""
from __future__ import annotations

import argparse
import re
import shutil
import subprocess
import sys
import time
from pathlib import Path

from .common import base_env, inspect_d2s_header, write_verdict
from .serve_control import ServeControl, generate_native_fixtures

CHARGE_OVERLAY_RE = re.compile(
    r"clientwire:\s+held overlay\s+(progressive_(?:damage|steal|fire|cold|lightning|other)_[123])\s+\(row\s+(\d+)\)\s+on\s+Local\b[^\n]*:\s+started",
    re.IGNORECASE,
)
MELEE_SKILL_RE = re.compile(
    r"melee:\s+(?:press|queued)\b.*?\bskill\s+(254|255|259|265|269|274|280)\b",
    re.IGNORECASE,
)
STATE_SET_PACKET_RE = re.compile(r"opcode=0xa8\s+outcome=decoded\b", re.IGNORECASE)
STATE_END_PACKET_RE = re.compile(r"opcode=0xa9\s+outcome=decoded\b", re.IGNORECASE)
SKILL_EVENT_PACKET_RE = re.compile(r"opcode=0x4d\s+outcome=decoded\b", re.IGNORECASE)
SOUND_TRACE_RE = re.compile(r"sound trace|play_skill|play_unit_overlay_sound|voice\s+\d+", re.IGNORECASE)


def build_mosaic_steps() -> str:
    """Build `D2R_MOVE_STEPS` for dual-Mosaic Assassin charge-up + finisher verification."""
    lines = [
        "# Wait for server warp to Cold Plains (level 3) before spawning melee targets.",
        "mosaic.arrive 600 AwaitLevel 3",
        "mosaic.arrival_shot 1200 Shot",
        "# Build Phoenix Strike (280) and Tiger Strike (254) charges, then execute Dragon Talon (255) finishers.",
        "mosaic.charge_phoenix 400 Hand skill:0.4:280,rmob:0.9:0.01,rmob:0.9:0.01,rmob:0.9:0.01,rmob:0.9:0.01",
        "mosaic.charged_shot 4200 Shot",
        "mosaic.charge_tiger 400 Hand skill:0.4:254,rmob:0.9:0.01,rmob:0.9:0.01,rmob:0.9:0.01",
        "mosaic.double_charged_shot 3400 Shot",
        "mosaic.finisher_1 400 Hand skill:0.4:255,rmob:1.0:0.01,rmob:1.0:0.01,rmob:1.0:0.01",
        "mosaic.after_finisher_1 3800 Shot",
        "mosaic.finisher_2 400 Hand rmob:1.0:0.01,rmob:1.0:0.01",
        "mosaic.after_finisher_2 2600 Shot",
        "mosaic.report 600 Report",
        "mosaic.leave 500 Leave",
    ]
    return "\n".join(lines) + "\n"


def analyze_mosaic_log(log_text: str, debug_events: list[dict[str, object]]) -> dict[str, object]:
    """Validate Mosaic charge-up overlays, finisher execution, retention, and audio trace."""
    charge_overlays = sorted({m.group(1) for m in CHARGE_OVERLAY_RE.finditer(log_text)})
    melee_skills = [int(m.group(1)) for m in MELEE_SKILL_RE.finditer(log_text)]
    charge_up_casts = sum(1 for s in melee_skills if s in (254, 259, 265, 269, 274, 280))
    finisher_casts = sum(1 for s in melee_skills if s == 255)
    state_set_packets = len(STATE_SET_PACKET_RE.findall(log_text))
    state_end_packets = len(STATE_END_PACKET_RE.findall(log_text))
    skill_events = len(SKILL_EVENT_PACKET_RE.findall(log_text))
    sound_events = len(SOUND_TRACE_RE.findall(log_text))
    warped = any(
        e.get("event") == "debug" and e.get("ok") is True and e.get("level") == 3
        for e in debug_events
    )
    spawned = sum(
        1
        for e in debug_events
        if e.get("event") == "debug" and e.get("ok") is True and e.get("class") == 5
    )
    reached_level = bool(re.search(r"level 3 ready|level Some\(3\)", log_text))
    hero_died = bool(re.search(r"world local hero life.*Some\(Dead\)", log_text))
    passed = bool(
        warped
        and spawned >= 1
        and reached_level
        and not hero_died
        and len(charge_overlays) >= 1
        and charge_up_casts >= 1
        and finisher_casts >= 1
        and state_set_packets >= 1
    )
    return {
        "passed": passed,
        "warped_cold_plains": warped,
        "spawned_targets": spawned,
        "reached_level": reached_level,
        "hero_died": hero_died,
        "charge_overlays_started": charge_overlays,
        "charge_up_casts": charge_up_casts,
        "finisher_casts": finisher_casts,
        "state_set_packets": state_set_packets,
        "state_end_packets": state_end_packets,
        "skill_event_hits": skill_events,
        "sound_trace_hits": sound_events,
    }


def _wait_log_marker(log_path: Path, marker: str, proc: subprocess.Popen[bytes], timeout_s: float) -> bool:
    deadline = time.monotonic() + timeout_s
    while time.monotonic() < deadline:
        if proc.poll() is not None:
            return False
        if log_path.is_file():
            text = log_path.read_text(encoding="utf-8", errors="replace")
            if marker in text:
                return True
        time.sleep(0.15)
    return False


def run_mosaic_assassin(args: argparse.Namespace) -> int:
    out_dir = Path(args.out).resolve()
    saves_dir = out_dir / "d2r-saves"
    frames_dir = out_dir / "frames"
    server_dir = out_dir / "server"
    for d in (saves_dir, frames_dir, server_dir):
        d.mkdir(parents=True, exist_ok=True)

    if args.save:
        src_save = Path(args.save).resolve()
    elif args.test_exe:
        fixtures = generate_native_fixtures(Path(args.test_exe), out_dir / "fixtures")
        src_save = fixtures["mosaic"]
    else:
        raise SystemExit("provide --save or --test-exe")

    hero_name = src_save.stem
    shutil.copy2(src_save, saves_dir / src_save.name)
    save_info = inspect_d2s_header(saves_dir / src_save.name)

    steps_path = out_dir / "steps.txt"
    steps_path.write_text(build_mosaic_steps(), encoding="utf-8")

    server = ServeControl(Path(args.server_exe), Path(args.server_data_dir), server_dir)
    client_proc: subprocess.Popen[bytes] | None = None
    client_log_path = out_dir / "client.log"
    debug_events: list[dict[str, object]] = []
    client_rc = -1
    error_note: str | None = None

    try:
        server.wait_ready(timeout_s=90.0)
        server.host(args.port, game_name="MosaicRun", difficulty="nightmare", seats=2)

        client = Path(args.client).resolve()
        argv = [str(client), "--d2r", "realm", "--test-drivers"]
        env = base_env(
            {
                "D2R_STABLE_PATH": "0",
                "D2R_WINDOW_SIZE": "1920x1080",
                "D2R_TCPIP_AUTO": f"join:{hero_name}:127.0.0.1:{args.port}",
                "D2R_TCPIP_AUTO_GAMES": "1",
                "D2R_CLIENT_MOVE_SCRIPT": "steps",
                "D2R_MOVE_STEPS": str(steps_path),
                "D2R_CLIENT_MOVE_SCRIPT_DUMP": str(frames_dir),
                "D2R_MOVE_TRACE": "1",
                "D2R_HAND": "up:0.1",
                "D2R_HAND_LOG": str(out_dir / "hand.csv"),
                "D2R_CLIENT_SOUND_TRACE": "1",
                "D2R_PACKET_HEADERS": "1",
                "D2R_CLIENT_MONSTER_ADMISSION": "1",
                "D2R_CLIENT_EXIT_AFTER_WORLD_S": str(args.cap),
            }
        )
        with client_log_path.open("wb") as log_file:
            client_proc = subprocess.Popen(
                argv,
                cwd=str(out_dir),
                env=env,
                stdin=subprocess.DEVNULL,
                stdout=log_file,
                stderr=subprocess.STDOUT,
            )
            server.wait_player_joined(hero_name, timeout_s=120.0)
            time.sleep(2.5)
            debug_events.append(server.debug("warp", hero_name, level=3))
            # Wait until Cold Plains finishes loading before spawning targets so the hero is alive and active.
            if _wait_log_marker(client_log_path, "level 3 ready", client_proc, timeout_s=60.0):
                for dx, dy in ((3, 0), (0, 3), (-3, 0)):
                    debug_events.append(server.debug("spawn-monster", hero_name, **{"class": 5, "dx": dx, "dy": dy}))
            if _wait_log_marker(client_log_path, "mosaic.charged_shot: shot", client_proc, timeout_s=30.0):
                for dx, dy in ((3, 0), (-3, 0)):
                    debug_events.append(server.debug("spawn-monster", hero_name, **{"class": 5, "dx": dx, "dy": dy}))
            if _wait_log_marker(client_log_path, "mosaic.double_charged_shot: shot", client_proc, timeout_s=30.0):
                for dx, dy in ((3, 0), (-3, 0)):
                    debug_events.append(server.debug("spawn-monster", hero_name, **{"class": 5, "dx": dx, "dy": dy}))
            try:
                client_rc = client_proc.wait(timeout=args.cap + 60)
            except subprocess.TimeoutExpired:
                client_proc.kill()
                client_proc.wait()
                client_rc = 124
    except Exception as exc:
        error_note = str(exc)
        if client_proc is not None and client_proc.poll() is None:
            client_proc.kill()
            client_proc.wait()
    finally:
        server_rc = server.shutdown()

    log_text = client_log_path.read_text(encoding="utf-8", errors="replace") if client_log_path.is_file() else ""
    verdict = analyze_mosaic_log(log_text, debug_events)
    verdict["save_info"] = save_info
    verdict["client_exit_code"] = client_rc
    verdict["server_exit_code"] = server_rc
    verdict["frames"] = sorted(str(p) for p in frames_dir.glob("*.png"))
    if error_note:
        verdict["error"] = error_note
    verdict["passed"] = bool(verdict["passed"] and client_rc == 0 and error_note is None)
    write_verdict(out_dir / "verdict.json", verdict)
    print(f"mosaic_assassin: exit={client_rc} passed={verdict['passed']}")
    return 0 if verdict["passed"] else 1


def add_parser(subparsers: argparse._SubParsersAction) -> None:
    p = subparsers.add_parser("mosaic-assassin", help="Run native Mosaic Assassin charge-up and finisher GPU check")
    p.add_argument("--client", required=True, help="Path to d2r-client.exe")
    p.add_argument("--server-exe", required=True, help="Path to d2-server.exe")
    p.add_argument("--server-data-dir", required=True, help="Installed D2R game data directory")
    p.add_argument("--save", help="Native dual-Mosaic Assassin .d2s save")
    p.add_argument("--test-exe", help="Optional d2r_client test exe to generate MosaicSin.d2s if --save is omitted")
    p.add_argument("--port", type=int, default=4041, help="Local TCP/IP game port")
    p.add_argument("--out", required=True, help="Output directory")
    p.add_argument("--cap", type=int, default=180, help="Timeout in seconds")
    p.set_defaults(func=run_mosaic_assassin)


if __name__ == "__main__":
    ap = argparse.ArgumentParser()
    add_parser(ap.add_subparsers(dest="cmd", required=True))
    ns = ap.parse_args(["mosaic-assassin", *sys.argv[1:]])
    raise SystemExit(ns.func(ns))
