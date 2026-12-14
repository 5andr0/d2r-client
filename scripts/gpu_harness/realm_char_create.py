"""Two-process realm character-creation harness.

Process 1 creates a new classic realm character via `D2R_REALM_LOOP_CREATE`,
captures the Act I campfire Character Select, enters Game 1, logs initial
left/right HUD skills, switches the right skill, and exits cleanly.
Process 2 starts a fresh process, rejoins with the same character, and verifies
that the Act I scene and chosen right skill persist without local resubmission.
"""
from __future__ import annotations

import argparse
import re
import sys
from pathlib import Path

from .common import base_env, run_logged, write_verdict

HERO_STATE_RE = re.compile(
    r"HeroState[^\n]*class=Some\((\d+)\)\s+left_skill=(Some\((\d+)\)|None)\s+right_skill=(Some\((\d+)\)|None)"
)


def parse_hero_skill_snapshots(log_text: str) -> list[dict[str, int | None]]:
    """Extract `(class, left_skill, right_skill)` snapshots logged by `herostate`."""
    snapshots: list[dict[str, int | None]] = []
    for match in HERO_STATE_RE.finditer(log_text):
        snapshots.append(
            {
                "class": int(match.group(1)),
                "left_skill": int(match.group(3)) if match.group(3) is not None else None,
                "right_skill": int(match.group(5)) if match.group(5) is not None else None,
            }
        )
    return snapshots


def build_create_game_script(new_right_skill: int) -> str:
    """First-join script: log default skills, change right skill, log again, then Save and Exit."""
    return f"up:2.5,herostate:1.0,skill:1.5:{new_right_skill},up:1.5,herostate:1.0,saveexit:1.5"


def build_rejoin_game_script() -> str:
    """Second-process rejoin script: log restored skills without changing them, then Save and Exit."""
    return "up:2.5,herostate:1.0,saveexit:1.5"


def verify_two_process_logs(
    create_log: str,
    rejoin_log: str,
    *,
    expected_class: int,
    expected_right_skill: int,
    create_dir: Path,
    rejoin_dir: Path,
) -> dict[str, object]:
    """Validate character creation, default hands, skill switch, and cold-rejoin persistence."""
    first = parse_hero_skill_snapshots(create_log)
    second = parse_hero_skill_snapshots(rejoin_log)
    created_confirmed = "REALM_LOOP: created character visible" in create_log or "01-select-initial" in create_log
    select_shot = (create_dir / "01-select-initial.png").is_file()
    rejoin_shot = (rejoin_dir / "01-select-initial.png").is_file()

    default_left_attack = bool(first and first[0]["left_skill"] == 0)
    default_right_present = bool(first and first[0]["right_skill"] is not None)
    switched_right = bool(len(first) >= 2 and first[-1]["right_skill"] == expected_right_skill)
    restored_right = bool(second and second[0]["right_skill"] == expected_right_skill)
    class_ok = bool(first and second and first[0]["class"] == expected_class and second[0]["class"] == expected_class)

    passed = all(
        (
            created_confirmed,
            select_shot,
            rejoin_shot,
            default_left_attack,
            default_right_present,
            switched_right,
            restored_right,
            class_ok,
        )
    )
    return {
        "passed": passed,
        "created_confirmed": created_confirmed,
        "select_shot": select_shot,
        "rejoin_shot": rejoin_shot,
        "default_left_attack": default_left_attack,
        "default_right_present": default_right_present,
        "switched_right": switched_right,
        "restored_right": restored_right,
        "class_ok": class_ok,
        "first_process_snapshots": first,
        "rejoin_process_snapshots": second,
    }


def run_realm_char_create(args: argparse.Namespace) -> int:
    out_dir = Path(args.out).resolve()
    p1_dir = out_dir / "create"
    p2_dir = out_dir / "rejoin"
    p1_dir.mkdir(parents=True, exist_ok=True)
    p2_dir.mkdir(parents=True, exist_ok=True)

    stdin_text = f"{args.account}\n{args.password}\n"
    client = Path(args.client).resolve()
    argv = [str(client), "realm", "--server", args.server, "--credentials-stdin", "--test-drivers"]

    env1 = base_env(
        {
            "D2R_WINDOW_SIZE": "1920x1080",
            "D2R_REALM_LOOP": str(p1_dir),
            "D2R_REALM_LOOP_SINGLE": "1",
            "D2R_REALM_LOOP_CREATE": f"{args.hero_class}:{args.character}",
            "D2R_REALM_LOOP_CHAR": args.character,
            "D2R_REALM_LOOP_G1": build_create_game_script(args.switch_skill),
            "D2R_HAND_DUMP": str(p1_dir / "hud"),
            "D2R_HAND_DUMP_UI": "1",
            "D2R_CLIENT_EXIT_AFTER_WORLD_S": str(args.cap),
        }
    )
    log1 = p1_dir / "client.log"
    rc1 = run_logged(argv, log1, cwd=client.parent, env=env1, stdin_text=stdin_text, timeout_s=args.cap + 60)

    env2 = base_env(
        {
            "D2R_WINDOW_SIZE": "1920x1080",
            "D2R_REALM_LOOP": str(p2_dir),
            "D2R_REALM_LOOP_SINGLE": "1",
            "D2R_REALM_LOOP_CHAR": args.character,
            "D2R_REALM_LOOP_G1": build_rejoin_game_script(),
            "D2R_HAND_DUMP": str(p2_dir / "hud"),
            "D2R_HAND_DUMP_UI": "1",
            "D2R_CLIENT_EXIT_AFTER_WORLD_S": str(args.cap),
        }
    )
    log2 = p2_dir / "client.log"
    rc2 = run_logged(argv, log2, cwd=client.parent, env=env2, stdin_text=stdin_text, timeout_s=args.cap + 60)

    class_map = {
        "0": 0, "amazon": 0, "ama": 0,
        "1": 1, "sorceress": 1, "sor": 1,
        "2": 2, "necromancer": 2, "nec": 2,
        "3": 3, "paladin": 3, "pal": 3,
        "4": 4, "barbarian": 4, "bar": 4,
        "5": 5, "druid": 5, "dru": 5,
        "6": 6, "assassin": 6, "ass": 6,
    }
    expected_class = class_map[args.hero_class.lower()]
    verdict = verify_two_process_logs(
        log1.read_text(encoding="utf-8", errors="replace"),
        log2.read_text(encoding="utf-8", errors="replace"),
        expected_class=expected_class,
        expected_right_skill=args.switch_skill,
        create_dir=p1_dir,
        rejoin_dir=p2_dir,
    )
    verdict["exit_codes"] = [rc1, rc2]
    verdict["passed"] = bool(verdict["passed"] and rc1 == 0 and rc2 == 0)
    write_verdict(out_dir / "verdict.json", verdict)
    print(f"realm_char_create: exits=({rc1},{rc2}) passed={verdict['passed']}")
    return 0 if verdict["passed"] else 1


def add_parser(subparsers: argparse._SubParsersAction) -> None:
    p = subparsers.add_parser("realm-char-create", help="Two-process realm character creation and skill-persistence check")
    p.add_argument("--client", required=True, help="Path to d2r-client.exe")
    p.add_argument("--server", required=True, help="Realm server host")
    p.add_argument("--account", required=True, help="Realm account name")
    p.add_argument("--password", required=True, help="Realm password")
    p.add_argument("--character", required=True, help="New character name")
    p.add_argument("--hero-class", default="sorceress", help="Classic class name or id (default: sorceress)")
    p.add_argument("--switch-skill", type=int, default=0, help="Right-hand skill ID to switch to before rejoin (default: 0 Attack)")
    p.add_argument("--out", required=True, help="Output directory")
    p.add_argument("--cap", type=int, default=180, help="Per-process cap in seconds")
    p.set_defaults(func=run_realm_char_create)


if __name__ == "__main__":
    ap = argparse.ArgumentParser()
    add_parser(ap.add_subparsers(dest="cmd", required=True))
    ns = ap.parse_args(["realm-char-create", *sys.argv[1:]])
    raise SystemExit(ns.func(ns))
