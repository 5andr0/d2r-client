"""Local TCP/IP Hell Diablo Clone harness (SoJ vendor sale + SuperUnique spawn).

Prepares a Hell-eligible hero save carrying a Stone of Jordan in the inventory
(either supplied via `--save` or generated with `d2hero`), hosts a local Hell
TCP/IP game (`D2R_TCPIP_AUTO_DIFFICULTY=2`), sells the Stone of Jordan to Akara
(`D2R_MOVE_VENDOR_SELL_PREFER=rin`), verifies the SoJ counter and Walk notice,
travels to a waypoint adjacent to a SuperUnique (default Frigid Highlands 111
for Eldritch), and verifies Diablo Clone admission.
"""
from __future__ import annotations

import argparse
import json
import re
import shutil
import sys
from pathlib import Path

from .common import base_env, run_logged, write_verdict

CLONE_ADMISSION_RE = re.compile(
    r"hunt diabloclone:\s*(?:unit|reached)\b|hunt diabloclone unit \d+\b|\bdiabloclone\s+\d+/|class[= ]333\b|monstats\s+333\b",
    re.IGNORECASE,
)
VENDOR_SELL_RIN_RE = re.compile(
    r'VendorSell item \d+ Some\((?:ItemCode\("rin"\)|"rin ")\)|merchant gold: sell item \d+ ItemCode\("rin"\).*-> Sold',
    re.IGNORECASE,
)
SOJ_NOTICE_RE = re.compile(r"Stones? of Jordan Sold|0x5a.*0x11|type=0x11", re.IGNORECASE)
WALK_NOTICE_RE = re.compile(r"realm clone: walk received|Diablo Walks the Earth", re.IGNORECASE)


def build_soj_hero_recipe(name: str = "CloneScout") -> dict[str, object]:
    """Return a minimal Hell-eligible level-99 character recipe with a Stone of Jordan in the bag."""
    return {
        "class": "Paladin",
        "name": name,
        "level": 99,
        "expansion": True,
        "hardcore": False,
        "quests": "all",
        "waypoints": "all",
        "difficulty": "hell",
        "act": 1,
        "attributes": {"strength": 156, "dexterity": 120},
        "skills": {"all": 1},
        "items": [
            {"where": "inventory", "unique": "The Stone of Jordan"},
            {"where": "inventory", "code": "tbk"},
            {"where": "inventory", "code": "ibk"},
        ],
        "gold": 100000,
        "stash_gold": 100000,
    }


def build_clone_steps(spawn_waypoint: int = 111) -> str:
    """Build `D2R_MOVE_STEPS` script: sell SoJ to Akara, then travel to trigger Diablo Clone."""
    lines = [
        "# Sell Stone of Jordan to Akara (class 148) in Hell TCP/IP to arm Diablo Clone.",
        "akara.go 500 VendorGo 148",
        "akara.talk 400 VendorTalk 148",
        "akara.menu 300 VendorMenu",
        "akara.trade 300 VendorChoose",
        "akara.store 500 VendorStore",
        "akara.sell 600 VendorSell",
        "akara.after_sell 1200 Shot",
        "akara.close 400 VendorClose",
        "akara.report 400 Report",
        "# Take town waypoint to Frigid Highlands (111) where Eldritch spawns right north of the waypoint.",
        "wp.nav 500 BossNav 0 6",
        "wp.press 400 WaypointPress",
        "wp.menu 400 AwaitWaypointMenu",
        f"wp.travel 400 WaypointTravel {spawn_waypoint}",
        f"wp.arrive 800 AwaitLevel {spawn_waypoint}",
        "clone.step1 600 GoFrom 0 -18",
        "clone.step2 1200 GoFrom 0 -30",
        "clone.hunt 1200 Hunt diabloclone 12",
        "clone.shot 600 Shot",
        "clone.report 500 Report",
        "clone.leave 500 Leave",
    ]
    return "\n".join(lines) + "\n"


def verify_clone_log(log_text: str) -> dict[str, object]:
    """Check vendor sale, Walk event receipt, and Diablo Clone monster admission."""
    sold_ring = bool(VENDOR_SELL_RIN_RE.search(log_text))
    soj_notice = bool(SOJ_NOTICE_RE.search(log_text))
    walk_received = bool(WALK_NOTICE_RE.search(log_text))
    clone_spawned = bool(CLONE_ADMISSION_RE.search(log_text))
    passed = bool(sold_ring and walk_received and clone_spawned)
    return {
        "passed": passed,
        "sold_ring": sold_ring,
        "soj_notice": soj_notice,
        "walk_received": walk_received,
        "clone_spawned": clone_spawned,
    }


def generate_soj_save(d2hero: Path, game_dir: Path, out_dir: Path, name: str) -> Path:
    """Invoke `d2hero gen` to synthesize a Hell save carrying a Stone of Jordan."""
    recipe_path = out_dir / f"{name}.recipe.json"
    save_path = out_dir / f"{name}.d2s"
    recipe_path.write_text(json.dumps(build_soj_hero_recipe(name), indent=2) + "\n", encoding="utf-8")
    rc = run_logged(
        [str(d2hero), "gen", "--game", str(game_dir), str(recipe_path), "-o", str(save_path)],
        out_dir / "d2hero.log",
        cwd=out_dir,
        env=base_env(),
        timeout_s=60,
    )
    if rc != 0 or not save_path.is_file():
        raise RuntimeError(f"d2hero failed (exit {rc}) creating {save_path}")
    return save_path


def run_diablo_clone(args: argparse.Namespace) -> int:
    out_dir = Path(args.out).resolve()
    saves_dir = out_dir / "1.14d-saves"
    frames_dir = out_dir / "frames"
    saves_dir.mkdir(parents=True, exist_ok=True)
    frames_dir.mkdir(parents=True, exist_ok=True)

    steps_path = out_dir / "steps.txt"
    steps_path.write_text(build_clone_steps(args.waypoint), encoding="utf-8")

    client = Path(args.client).resolve()
    argv = [str(client), "realm"]
    stdin_text = None
    env_extra: dict[str, str] = {
        "D2R_STABLE_PATH": "0",
        "D2R_WINDOW_SIZE": "1920x1080",
        "D2R_CLIENT_MOVE_SCRIPT": "steps",
        "D2R_MOVE_STEPS": str(steps_path),
        "D2R_CLIENT_MOVE_SCRIPT_DUMP": str(frames_dir),
        "D2R_MOVE_VENDOR_SELL_PREFER": "rin",
        "D2R_PACKET_HEADERS": "1",
        "D2R_CLIENT_MONSTER_ADMISSION": "1",
        "D2R_CLIENT_EXIT_AFTER_WORLD_S": str(args.cap),
    }

    if getattr(args, "server", None):
        hero_name = args.character
        argv.extend(["--server", args.server, "--credentials-stdin"])
        stdin_text = f"{args.account or ''}\n{args.password or ''}\n"
        env_extra["D2R_REALM_LOOP"] = str(out_dir / "loop")
        env_extra["D2R_REALM_LOOP_SINGLE"] = "1"
        env_extra["D2R_REALM_LOOP_CHAR"] = hero_name
        env_extra["D2R_REALM_LOOP_DIFFICULTY"] = "2"
    else:
        if args.save:
            src = Path(args.save).resolve()
            hero_name = src.stem
            shutil.copy2(src, saves_dir / src.name)
        else:
            if not args.d2hero or not args.classic_game:
                raise SystemExit("provide --server, or --save, or both --d2hero and --classic-game")
            hero_name = args.character
            save = generate_soj_save(Path(args.d2hero).resolve(), Path(args.classic_game).resolve(), out_dir, hero_name)
            shutil.copy2(save, saves_dir / save.name)
        if args.server_exe:
            argv.extend(["--server-exe", str(Path(args.server_exe).resolve())])
        if getattr(args, "server_data", None):
            argv.extend(["--server-data", args.server_data])
        if args.server_data_dir:
            argv.extend(["--server-data-dir", str(Path(args.server_data_dir).resolve())])
        env_extra["D2R_TCPIP_AUTO"] = f"host:{hero_name}:{args.port}"
        env_extra["D2R_TCPIP_AUTO_DIFFICULTY"] = "2"
        env_extra["D2R_TCPIP_AUTO_GAMES"] = "1"

    argv.append("--test-drivers")
    env = base_env(env_extra)
    log_path = out_dir / "client.log"
    rc = run_logged(argv, log_path, cwd=out_dir, env=env, stdin_text=stdin_text, timeout_s=args.cap + 60)
    verdict = verify_clone_log(log_path.read_text(encoding="utf-8", errors="replace"))
    verdict["exit_code"] = rc
    verdict["passed"] = bool(verdict["passed"] and rc == 0)
    write_verdict(out_dir / "verdict.json", verdict)
    print(f"diablo_clone: exit={rc} passed={verdict['passed']}")
    return 0 if verdict["passed"] else 1


def add_parser(subparsers: argparse._SubParsersAction) -> None:
    p = subparsers.add_parser("diablo-clone", help="Run local TCP/IP Hell Diablo Clone SoJ + spawn check")
    p.add_argument("--client", required=True, help="Path to d2r-client.exe")
    p.add_argument("--out", required=True, help="Output directory")
    p.add_argument("--save", help="Existing Hell .d2s save carrying a Stone of Jordan")
    p.add_argument("--d2hero", help="Path to d2hero.exe (used if --save is omitted)")
    p.add_argument("--classic-game", help="Classic 1.14d game data folder (used with --d2hero)")
    p.add_argument("--character", default="CloneScout", help="Generated character name")
    p.add_argument("--server", help="Optional local realm host (e.g. 127.0.0.1 for serve-realm --soj-threshold 1)")
    p.add_argument("--account", help="Realm account name (used with --server)")
    p.add_argument("--password", help="Realm password (used with --server)")
    p.add_argument("--server-exe", help="Path to d2-server.exe (for local TCP/IP)")
    p.add_argument("--server-data", choices=("legacy", "d2r"), help="Server table source for d2-server.exe")
    p.add_argument("--server-data-dir", help="Data directory for d2-server.exe")
    p.add_argument("--port", type=int, default=4000, help="Local TCP/IP host port")
    p.add_argument("--waypoint", type=int, default=111, help="Target waypoint level for SuperUnique replacement")
    p.add_argument("--cap", type=int, default=180, help="Timeout in seconds")
    p.set_defaults(func=run_diablo_clone)


if __name__ == "__main__":
    ap = argparse.ArgumentParser()
    add_parser(ap.add_subparsers(dest="cmd", required=True))
    ns = ap.parse_args(["diablo-clone", *sys.argv[1:]])
    raise SystemExit(ns.func(ns))
