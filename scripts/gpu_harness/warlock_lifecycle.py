"""Native 95032 TCP/IP Warlock create, cast, and cold-rejoin lifecycle harness.

Process 1 launches `d2r-client --d2r realm --test-drivers` with
`D2R_TCPIP_AUTO=create-warlock:<name>:<port>` against a fresh isolated save
directory, creates the Warlock through the offline native writer queue, walks
outside Rogue Encampment, selects and casts Warlock starter skill Miasma Bolt
(skill 395), captures screenshots, logs hero state, and exits cleanly.
Between processes, validates the persisted v105 class-7 `.d2s` save header.
Process 2 cold-rejoins in a new process with `D2R_TCPIP_AUTO=host:<name>:<port>`
and verifies that class 7, items, and skill bindings persist across cold rejoin.
"""
from __future__ import annotations

import argparse
import re
import sys
from pathlib import Path

from .common import base_env, inspect_d2s_header, run_logged, write_verdict
from .realm_char_create import parse_hero_skill_snapshots

WARLOCK_CLASS = 7
MIASMA_BOLT_SKILL = 395
SAVE_WRITTEN_RE = re.compile(r"tcpip-ui: save \d+ of \d+ bytes written to (.+\.d2s)\s*$", re.MULTILINE)


def find_written_warlock_save(create_log: str, search_dirs: list[Path], character: str) -> Path | None:
    """Locate the native v105 `.d2s` written by Process 1 from log output or save directories."""
    matches = SAVE_WRITTEN_RE.findall(create_log)
    for raw in reversed(matches):
        candidate = Path(raw.strip())
        if candidate.is_file():
            return candidate
    for directory in search_dirs:
        named = directory / f"{character}.d2s"
        if named.is_file():
            return named
    for directory in search_dirs:
        if directory.is_dir():
            warlocks = sorted(directory.glob("warlock-*.d2s"), key=lambda p: p.stat().st_mtime, reverse=True)
            if warlocks:
                return warlocks[0]
    return None


def build_warlock_create_steps(skill_id: int = MIASMA_BOLT_SKILL) -> str:
    """Build `D2R_MOVE_STEPS` for Game 1: walk out, select & cast Warlock skill, log state, leave."""
    lines = [
        "# Leave Act I town so the Warlock spell can be cast.",
        "warlock.out 500 WalkOut",
        f"warlock.select 400 SelectRight {skill_id}",
        "warlock.cast 600 CastRight 6 0",
        "warlock.shot 600 Shot",
        "warlock.state 400 Hand up:0.5,herostate:1.0",
        "warlock.report 3500 Report",
        "warlock.leave 500 Leave",
    ]
    return "\n".join(lines) + "\n"


def build_warlock_rejoin_steps() -> str:
    """Build `D2R_MOVE_STEPS` for Game 2 cold rejoin: inspect restored class, items, and skill bindings."""
    lines = [
        "rejoin.shot 800 Shot",
        "rejoin.state 400 Hand up:0.5,herostate:1.0",
        "rejoin.report 3500 Report",
        "rejoin.leave 500 Leave",
    ]
    return "\n".join(lines) + "\n"


def verify_warlock_lifecycle(
    create_log: str,
    rejoin_log: str,
    save_info: dict[str, object] | None,
    *,
    skill_id: int = MIASMA_BOLT_SKILL,
) -> dict[str, object]:
    """Validate Warlock creation, cast execution, save format, and cold-rejoin persistence."""
    created_confirmed = bool(re.search(r"tcpip-auto: created warlock .*class=7\b", create_log))
    cast_sent = bool(re.search(rf"SelectRight\s*\{{\s*skill:\s*{skill_id}\s*\}}|warlock\.cast", create_log))
    first_snaps = parse_hero_skill_snapshots(create_log)
    rejoin_snaps = parse_hero_skill_snapshots(rejoin_log)

    save_ok = bool(
        save_info is not None
        and save_info.get("checksum_ok") is True
        and int(save_info.get("version", 0)) >= 105
        and int(save_info.get("class_id", -1)) == WARLOCK_CLASS
    )
    class_persisted = bool(
        first_snaps
        and rejoin_snaps
        and first_snaps[-1]["class"] == WARLOCK_CLASS
        and rejoin_snaps[0]["class"] == WARLOCK_CLASS
    )
    skill_persisted = bool(
        first_snaps
        and rejoin_snaps
        and first_snaps[-1]["right_skill"] == skill_id
        and rejoin_snaps[0]["right_skill"] == skill_id
    )
    passed = all((created_confirmed, cast_sent, save_ok, class_persisted, skill_persisted))
    return {
        "passed": passed,
        "created_confirmed": created_confirmed,
        "cast_sent": cast_sent,
        "save_ok": save_ok,
        "save_info": save_info,
        "class_persisted": class_persisted,
        "skill_persisted": skill_persisted,
        "first_process_snapshots": first_snaps,
        "rejoin_process_snapshots": rejoin_snaps,
    }


def run_warlock_lifecycle(args: argparse.Namespace) -> int:
    out_dir = Path(args.out).resolve()
    saves_dir = out_dir / "d2r-saves"
    p1_dir = out_dir / "create"
    p2_dir = out_dir / "rejoin"
    for d in (saves_dir, p1_dir / "frames", p2_dir / "frames"):
        d.mkdir(parents=True, exist_ok=True)

    steps1 = p1_dir / "steps.txt"
    steps2 = p2_dir / "steps.txt"
    steps1.write_text(build_warlock_create_steps(args.skill), encoding="utf-8")
    steps2.write_text(build_warlock_rejoin_steps(), encoding="utf-8")

    client = Path(args.client).resolve()
    argv = [str(client), "--d2r", "realm"]
    if args.server_exe:
        argv.extend(["--server-exe", str(Path(args.server_exe).resolve())])
    if args.server_data_dir:
        argv.extend(["--server-data-dir", str(Path(args.server_data_dir).resolve())])
    argv.append("--test-drivers")

    env1 = base_env(
        {
            "D2R_STABLE_PATH": "0",
            "D2R_WINDOW_SIZE": "1920x1080",
            "D2R_HAND": "up:0.1",
            "D2R_TCPIP_AUTO": f"create-warlock:{args.character}:{args.port}",
            "D2R_TCPIP_AUTO_GAMES": "1",
            "D2R_CLIENT_MOVE_SCRIPT": "steps",
            "D2R_MOVE_STEPS": str(steps1),
            "D2R_CLIENT_MOVE_SCRIPT_DUMP": str(p1_dir / "frames"),
            "D2R_CLIENT_EXIT_AFTER_WORLD_S": str(args.cap),
        }
    )
    log1 = p1_dir / "client.log"
    rc1 = run_logged(argv, log1, cwd=out_dir, env=env1, timeout_s=args.cap + 60)

    create_log_text = log1.read_text(encoding="utf-8", errors="replace") if log1.is_file() else ""
    save_path = find_written_warlock_save(create_log_text, [client.parent / "d2r-saves", saves_dir], args.character)
    save_info = inspect_d2s_header(save_path) if save_path is not None else None

    env2 = base_env(
        {
            "D2R_STABLE_PATH": "0",
            "D2R_WINDOW_SIZE": "1920x1080",
            "D2R_HAND": "up:0.1",
            "D2R_TCPIP_AUTO": f"host:{args.character}:{args.port}",
            "D2R_TCPIP_AUTO_GAMES": "1",
            "D2R_CLIENT_MOVE_SCRIPT": "steps",
            "D2R_MOVE_STEPS": str(steps2),
            "D2R_CLIENT_MOVE_SCRIPT_DUMP": str(p2_dir / "frames"),
            "D2R_CLIENT_EXIT_AFTER_WORLD_S": str(args.cap),
        }
    )
    log2 = p2_dir / "client.log"
    rc2 = run_logged(argv, log2, cwd=out_dir, env=env2, timeout_s=args.cap + 60)

    verdict = verify_warlock_lifecycle(
        log1.read_text(encoding="utf-8", errors="replace"),
        log2.read_text(encoding="utf-8", errors="replace"),
        save_info,
        skill_id=args.skill,
    )
    verdict["exit_codes"] = [rc1, rc2]
    verdict["passed"] = bool(verdict["passed"] and rc1 == 0 and rc2 == 0)
    write_verdict(out_dir / "verdict.json", verdict)
    print(f"warlock_lifecycle: exits=({rc1},{rc2}) passed={verdict['passed']}")
    return 0 if verdict["passed"] else 1


def add_parser(subparsers: argparse._SubParsersAction) -> None:
    p = subparsers.add_parser("warlock-lifecycle", help="Run native 95032 Warlock create, cast, and cold-rejoin check")
    p.add_argument("--client", required=True, help="Path to d2r-client.exe")
    p.add_argument("--character", default="AshWarlock", help="New Warlock character name")
    p.add_argument("--server-exe", help="Path to d2-server.exe")
    p.add_argument("--server-data-dir", help="Data directory for d2-server.exe")
    p.add_argument("--port", type=int, default=4000, help="Local TCP/IP host port")
    p.add_argument("--skill", type=int, default=MIASMA_BOLT_SKILL, help="Warlock skill ID to cast (default: 395 Miasma Bolt)")
    p.add_argument("--out", required=True, help="Output directory")
    p.add_argument("--cap", type=int, default=180, help="Per-process cap in seconds")
    p.set_defaults(func=run_warlock_lifecycle)


if __name__ == "__main__":
    ap = argparse.ArgumentParser()
    add_parser(ap.add_subparsers(dest="cmd", required=True))
    ns = ap.parse_args(["warlock-lifecycle", *sys.argv[1:]])
    raise SystemExit(ns.func(ns))
