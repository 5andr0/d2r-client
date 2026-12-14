"""Heavy-armor vs light-armor movement drift harness on local TCP/IP d2-server.

Synthesizes (via `d2hero`) or loads two identical characters differing only in
armor weight:
- Heavy outfit: Full Plate Mail (`plt`) + Tower Shield (`tow`).
- Light outfit: Quilted Armor (`qui`) + Buckler (`buc`).

For each character, runs a local TCP/IP game that walks/runs out for 5 seconds,
stops, opens the Character screen (`char`), and exits cleanly while recording
`D2R_HAND_LOG`. Verifies:
1. Post-stop hero-vs-server drift is within `max_drift_subtiles` (default 1.0)
   for both outfits, including while the Character screen is open.
2. Effective run speed in heavy armor is strictly lower than in light armor.
"""
from __future__ import annotations

import argparse
import json
import shutil
import sys
from pathlib import Path

from .common import (
    base_env,
    measure_post_stop_drift,
    measure_segment_speed,
    parse_hand_log,
    run_logged,
    write_verdict,
)


def build_drift_hero_recipe(name: str, *, heavy: bool) -> dict[str, object]:
    """Return a `d2hero` recipe for heavy (plate + tower shield) or light (quilted + buckler) gear."""
    torso_code = "plt" if heavy else "qui"
    shield_code = "tow" if heavy else "buc"
    return {
        "class": "Paladin",
        "name": name,
        "level": 50,
        "expansion": True,
        "hardcore": False,
        "quests": "all",
        "waypoints": "all",
        "difficulty": "normal",
        "act": 1,
        "attributes": {"strength": 120, "dexterity": 80},
        "skills": {"all": 1},
        "items": [
            {"slot": "torso", "code": torso_code},
            {"slot": "shield", "code": shield_code},
        ],
        "gold": 10000,
        "stash_gold": 10000,
    }


def build_drift_hand_script(*, run_s: float = 5.0, angle: float = 0.0) -> str:
    """Walk out to Blood Moor, run for `run_s` seconds, stop, open Character screen, Save & Exit.

    Segment indices:
      0: up:2.0
      1: level:45:2 (leave town into Blood Moor)
      2: up:1.0 (settle)
      3: hold:{run_s}:{angle}:0.35 (timed run leg)
      4: up:2.0 (stop and verify hero == server)
      5: char:2.0 (open Character screen and hold)
      6: saveexit:1.5
    """
    return f"up:2.0,level:45:2,up:1.0,hold:{run_s:g}:{angle:g}:0.35,up:2.0,char:2.0,saveexit:1.5"


def analyze_drift_pair(
    heavy_csv: Path,
    light_csv: Path,
    *,
    run_segment: int = 3,
    stop_segments: tuple[int, ...] = (4, 5),
    char_segment: int = 5,
    settle_ms: int = 1200,
    max_drift_subtiles: float = 1.0,
) -> dict[str, object]:
    """Compare heavy and light `D2R_HAND_LOG` CSVs for post-stop drift and speed penalty."""
    if not heavy_csv.is_file() or not light_csv.is_file():
        return {
            "passed": False,
            "drift_ok": False,
            "speed_ok": False,
            "max_drift_limit": max_drift_subtiles,
            "missing_logs": [str(p) for p in (heavy_csv, light_csv) if not p.is_file()],
        }
    heavy_samples = parse_hand_log(heavy_csv)
    light_samples = parse_hand_log(light_csv)
    heavy_speed = measure_segment_speed(heavy_samples, run_segment)
    light_speed = measure_segment_speed(light_samples, run_segment)
    heavy_drift = measure_post_stop_drift(heavy_samples, stop_segments, settle_ms=settle_ms)
    light_drift = measure_post_stop_drift(light_samples, stop_segments, settle_ms=settle_ms)
    heavy_char_drift = measure_post_stop_drift(heavy_samples, (char_segment,), settle_ms=0)
    light_char_drift = measure_post_stop_drift(light_samples, (char_segment,), settle_ms=0)

    drift_ok = (
        heavy_drift["samples"] > 0
        and light_drift["samples"] > 0
        and heavy_char_drift["samples"] > 0
        and light_char_drift["samples"] > 0
        and float(heavy_drift["max_drift"]) <= max_drift_subtiles
        and float(light_drift["max_drift"]) <= max_drift_subtiles
        and float(heavy_char_drift["max_drift"]) <= max_drift_subtiles
        and float(light_char_drift["max_drift"]) <= max_drift_subtiles
    )
    speed_ok = (
        heavy_speed["samples"] >= 2
        and light_speed["samples"] >= 2
        and float(heavy_speed["speed_subtiles_per_s"]) > 0.0
        and float(heavy_speed["speed_subtiles_per_s"]) < float(light_speed["speed_subtiles_per_s"])
    )
    return {
        "passed": bool(drift_ok and speed_ok),
        "drift_ok": drift_ok,
        "speed_ok": speed_ok,
        "max_drift_limit": max_drift_subtiles,
        "heavy": {"speed": heavy_speed, "drift": heavy_drift, "char_screen_drift": heavy_char_drift},
        "light": {"speed": light_speed, "drift": light_drift, "char_screen_drift": light_char_drift},
    }


def _generate_save(d2hero: Path, game_dir: Path, out_dir: Path, name: str, *, heavy: bool) -> Path:
    recipe = out_dir / f"{name}.recipe.json"
    save = out_dir / f"{name}.d2s"
    recipe.write_text(json.dumps(build_drift_hero_recipe(name, heavy=heavy), indent=2) + "\n", encoding="utf-8")
    rc = run_logged(
        [str(d2hero), "gen", "--game", str(game_dir), str(recipe), "-o", str(save)],
        out_dir / f"d2hero-{name}.log",
        cwd=out_dir,
        env=base_env(),
        timeout_s=60,
    )
    if rc != 0 or not save.is_file():
        raise RuntimeError(f"d2hero failed (exit {rc}) creating {save}")
    return save


def _run_one(
    *,
    client: Path,
    server_exe: Path | None,
    server_data_dir: Path | None,
    save_path: Path,
    port: int,
    run_dir: Path,
    script: str,
    cap: int,
) -> tuple[int, Path]:
    saves_dir = run_dir / "1.14d-saves"
    saves_dir.mkdir(parents=True, exist_ok=True)
    shutil.copy2(save_path, saves_dir / save_path.name)
    hand_csv = run_dir / "hand.csv"
    argv = [str(client), "realm"]
    if server_exe:
        argv.extend(["--server-exe", str(server_exe)])
    if server_data_dir:
        argv.extend(["--server-data-dir", str(server_data_dir)])
    argv.append("--test-drivers")
    env = base_env(
        {
            "D2R_STABLE_PATH": "0",
            "D2R_WINDOW_SIZE": "1920x1080",
            "D2R_TCPIP_AUTO": f"host:{save_path.stem}:{port}",
            "D2R_TCPIP_AUTO_GAMES": "1",
            "D2R_HAND": script,
            "D2R_HAND_LOG": str(hand_csv),
            "D2R_HAND_DUMP": str(run_dir / "frames"),
            "D2R_HAND_DUMP_SEGS": "4+5",
            "D2R_HAND_DUMP_UI": "1",
            "D2R_CLIENT_EXIT_AFTER_WORLD_S": str(cap),
        }
    )
    rc = run_logged(argv, run_dir / "client.log", cwd=run_dir, env=env, timeout_s=cap + 60)
    return rc, hand_csv


def run_heavy_armor_drift(args: argparse.Namespace) -> int:
    out_dir = Path(args.out).resolve()
    out_dir.mkdir(parents=True, exist_ok=True)
    if args.heavy_save and args.light_save:
        heavy_save = Path(args.heavy_save).resolve()
        light_save = Path(args.light_save).resolve()
    else:
        if not args.d2hero or not args.classic_game:
            raise SystemExit("provide --heavy-save/--light-save or both --d2hero and --classic-game")
        d2hero = Path(args.d2hero).resolve()
        game_dir = Path(args.classic_game).resolve()
        heavy_save = _generate_save(d2hero, game_dir, out_dir, "HeavyDrift", heavy=True)
        light_save = _generate_save(d2hero, game_dir, out_dir, "LightDrift", heavy=False)

    script = build_drift_hand_script(run_s=args.run_s, angle=args.angle)
    client = Path(args.client).resolve()
    server_exe = Path(args.server_exe).resolve() if args.server_exe else None
    server_data_dir = Path(args.server_data_dir).resolve() if args.server_data_dir else None

    rc_heavy, heavy_csv = _run_one(
        client=client,
        server_exe=server_exe,
        server_data_dir=server_data_dir,
        save_path=heavy_save,
        port=args.port,
        run_dir=out_dir / "heavy",
        script=script,
        cap=args.cap,
    )
    rc_light, light_csv = _run_one(
        client=client,
        server_exe=server_exe,
        server_data_dir=server_data_dir,
        save_path=light_save,
        port=args.port,
        run_dir=out_dir / "light",
        script=script,
        cap=args.cap,
    )
    verdict = analyze_drift_pair(heavy_csv, light_csv, max_drift_subtiles=args.max_drift)
    verdict["exit_codes"] = {"heavy": rc_heavy, "light": rc_light}
    verdict["passed"] = bool(verdict["passed"] and rc_heavy == 0 and rc_light == 0)
    write_verdict(out_dir / "verdict.json", verdict)
    print(f"heavy_armor_drift: exits=({rc_heavy},{rc_light}) passed={verdict['passed']}")
    return 0 if verdict["passed"] else 1


def add_parser(subparsers: argparse._SubParsersAction) -> None:
    p = subparsers.add_parser("heavy-armor-drift", help="Compare heavy vs light armor movement drift and speed")
    p.add_argument("--client", required=True, help="Path to d2r-client.exe")
    p.add_argument("--out", required=True, help="Output directory")
    p.add_argument("--heavy-save", help="Existing .d2s wearing plate + tower shield")
    p.add_argument("--light-save", help="Existing .d2s wearing light armor + buckler")
    p.add_argument("--d2hero", help="Path to d2hero.exe (if saves are not supplied)")
    p.add_argument("--classic-game", help="Classic 1.14d data dir (with --d2hero)")
    p.add_argument("--server-exe", help="Path to d2-server.exe")
    p.add_argument("--server-data-dir", help="Data directory for d2-server.exe")
    p.add_argument("--port", type=int, default=4000, help="Local TCP/IP host port")
    p.add_argument("--run-s", type=float, default=5.0, help="Duration of timed run leg in seconds")
    p.add_argument("--angle", type=float, default=0.0, help="Screen angle in degrees for timed run leg")
    p.add_argument("--max-drift", type=float, default=1.0, help="Maximum allowed post-stop drift in subtiles")
    p.add_argument("--cap", type=int, default=180, help="Per-run cap in seconds")
    p.set_defaults(func=run_heavy_armor_drift)


if __name__ == "__main__":
    ap = argparse.ArgumentParser()
    add_parser(ap.add_subparsers(dest="cmd", required=True))
    ns = ap.parse_args(["heavy-armor-drift", *sys.argv[1:]])
    raise SystemExit(ns.func(ns))
