"""Scripted Blood Moor walk harness for grass sway and SMAA T2x flicker checks.

Drives `d2r-client realm --test-drivers` out of Act I town into open Blood Moor
grass in daylight (`D2R_CLOCK_START=day,0.5`), executes alternating still and
cursor-sweep phases via `hand.rs`'s `up` and `sweep` segments, and evaluates
grass-trace monotonicity and A-B-A back-jump flicker ratios.
"""
from __future__ import annotations

import argparse
import sys
from pathlib import Path

from .common import (
    base_env,
    check_grass_time_monotonic,
    count_aba_backjumps,
    parse_present_trace,
    run_logged,
    summarize_frame_times,
    write_verdict,
)

DEFAULT_PHASES = (("still", 8.0), ("sweep", 12.0), ("still", 6.0), ("sweep", 8.0))
AA_ENV_MAP = {"off": "0", "smaa-1x": "2", "smaa-t2x": "3"}


def build_hand_script(
    phases: tuple[tuple[str, float], ...] = DEFAULT_PHASES,
    *,
    record: bool = True,
    walk_out_s: float = 45.0,
    deep_s: float = 8.0,
) -> str:
    """Build the `D2R_REALM_LOOP_G1` / `D2R_HAND` script for a Blood Moor grass run."""
    segments = [
        "up:2.5",
        f"level:{walk_out_s:g}:2",
        f"deep:{deep_s:g}:2",
        "up:2.0",
    ]
    if record:
        segments.append("rec:0.5")
    for kind, secs in phases:
        if kind == "still":
            segments.append(f"up:{secs:g}")
        elif kind in ("move", "sweep"):
            segments.append(f"sweep:{secs:g}")
        else:
            raise ValueError(f"unsupported grass phase {kind!r}")
    if record:
        segments.append("rec:0.5")
    segments.append("saveexit:1.5")
    return ",".join(segments)


def parse_phases(spec: str) -> tuple[tuple[str, float], ...]:
    """Parse `still:8,sweep:12,still:6,sweep:8` into typed `(kind, seconds)` pairs."""
    out: list[tuple[str, float]] = []
    for item in spec.split(","):
        token = item.strip()
        if not token:
            continue
        kind, sep, secs_raw = token.partition(":")
        if not sep:
            raise ValueError(f"expected kind:seconds, got {token!r}")
        secs = float(secs_raw)
        if secs <= 0:
            raise ValueError(f"phase duration must be positive, got {secs}")
        out.append((kind.strip().lower(), secs))
    if not out:
        raise ValueError("at least one phase is required")
    return tuple(out)


def analyze_run(log_path: Path, raw_gray_frames: list[bytes] | None = None) -> dict[str, object]:
    """Summarize grass monotonicity, present frame pacing, and optional A-B-A flicker counts."""
    text = log_path.read_text(encoding="utf-8", errors="replace")
    grass = check_grass_time_monotonic(text)
    present = summarize_frame_times(parse_present_trace(text))
    reached_script_end = "hand: script over" in text or "hand: SaveExit chose=Ok(())" in text
    grass_ok = bool(grass["samples"] > 0 and grass["monotonic"])
    verdict: dict[str, object] = {
        "script_completed": reached_script_end,
        "grass_trace": grass,
        "present_trace": present,
    }
    if raw_gray_frames is not None:
        aba = count_aba_backjumps(raw_gray_frames)
        verdict["aba"] = aba
        verdict["passed"] = bool(reached_script_end and grass_ok and aba["backjumps"] == 0)
    else:
        verdict["passed"] = bool(reached_script_end and grass_ok)
    return verdict


def run_blood_moor_walk(args: argparse.Namespace) -> int:
    out_dir = Path(args.out).resolve()
    out_dir.mkdir(parents=True, exist_ok=True)
    phases = parse_phases(args.phases)
    script = build_hand_script(phases, record=not args.no_record, walk_out_s=args.walk_out_s, deep_s=args.deep_s)
    env = base_env(
        {
            "D2R_WINDOW_SIZE": "1920x1080",
            "D2R_CLOCK_START": "day,0.5",
            "D2R_GRASS_TRACE": "1",
            "D2R_CLIENT_PRESENT_TRACE": "1",
            "D2R_ANTIALIASING": AA_ENV_MAP[args.aa],
            "D2R_VSYNC": "0",
            "D2R_REALM_LOOP": str(out_dir / "loop"),
            "D2R_REALM_LOOP_SINGLE": "1",
            "D2R_REALM_LOOP_CHAR": args.character,
            "D2R_REALM_LOOP_G1": script,
            "D2R_HAND_LOG": str(out_dir / "hand.csv"),
            "D2R_CLIENT_EXIT_AFTER_WORLD_S": str(args.cap),
        }
    )
    if args.frame_dump:
        dump_dir = out_dir / "frames"
        dump_dir.mkdir(parents=True, exist_ok=True)
        env["D2R_CLIENT_FRAME_DUMP_DIR"] = str(dump_dir)

    argv = [str(Path(args.client).resolve()), "realm"]
    stdin_text = None
    if args.tcpip:
        env.pop("D2R_REALM_LOOP", None)
        env.pop("D2R_REALM_LOOP_SINGLE", None)
        env.pop("D2R_REALM_LOOP_CHAR", None)
        env.pop("D2R_REALM_LOOP_G1", None)
        env["D2R_STABLE_PATH"] = "0"
        env["D2R_TCPIP_AUTO"] = f"host:{args.character}:{args.port}"
        env["D2R_TCPIP_AUTO_GAMES"] = "1"
        env["D2R_HAND"] = script
        if args.save:
            saves_dir = out_dir / "1.14d-saves"
            saves_dir.mkdir(parents=True, exist_ok=True)
            import shutil

            src = Path(args.save).resolve()
            shutil.copy2(src, saves_dir / src.name)
        if args.server_exe:
            argv.extend(["--server-exe", str(Path(args.server_exe).resolve())])
        if args.server_data_dir:
            argv.extend(["--server-data-dir", str(Path(args.server_data_dir).resolve())])
    else:
        if not args.server:
            raise SystemExit("--server is required unless --tcpip is set")
        argv.extend(["--server", args.server, "--credentials-stdin"])
        account = args.account or ""
        password = args.password or ""
        stdin_text = f"{account}\n{password}\n"
    argv.append("--test-drivers")

    log_path = out_dir / "client.log"
    run_cwd = out_dir if args.tcpip else Path(args.client).resolve().parent
    rc = run_logged(argv, log_path, cwd=run_cwd, env=env, stdin_text=stdin_text, timeout_s=args.cap + 60)
    verdict = analyze_run(log_path)
    verdict["exit_code"] = rc
    verdict["aa"] = args.aa
    verdict["script"] = script
    verdict["passed"] = bool(verdict["passed"] and rc == 0)
    write_verdict(out_dir / "verdict.json", verdict)
    print(f"blood_moor_walk: exit={rc} passed={verdict['passed']} grass_samples={verdict['grass_trace']['samples']}")
    return 0 if verdict["passed"] else 1


def add_parser(subparsers: argparse._SubParsersAction) -> None:
    p = subparsers.add_parser("blood-moor-walk", help="Run scripted Blood Moor walk for grass sway/flicker checks")
    p.add_argument("--client", required=True, help="Path to d2r-client.exe")
    p.add_argument("--out", required=True, help="Output directory for logs, frames, and verdict.json")
    p.add_argument("--character", required=True, help="Character name to select")
    p.add_argument("--server", help="Realm host (omit when using --tcpip)")
    p.add_argument("--account", help="Realm account name")
    p.add_argument("--password", help="Realm password (or pass via wrapper)")
    p.add_argument("--tcpip", action="store_true", help="Host a local TCP/IP game instead of connecting to a realm")
    p.add_argument("--save", help="Optional .d2s save to stage into 1.14d-saves (for --tcpip)")
    p.add_argument("--port", type=int, default=4000, help="Local TCP/IP host port")
    p.add_argument("--server-exe", help="Path to d2-server.exe (for --tcpip)")
    p.add_argument("--server-data-dir", help="Data directory for d2-server.exe (for --tcpip)")
    p.add_argument("--aa", default="smaa-t2x", choices=("smaa-t2x", "smaa-1x", "off"), help="Antialiasing mode")
    p.add_argument("--phases", default="still:8,sweep:12,still:6,sweep:8", help="Comma-separated still/sweep phases")
    p.add_argument("--walk-out-s", type=float, default=45.0, help="Timeout seconds for walking out to Blood Moor")
    p.add_argument("--deep-s", type=float, default=8.0, help="Seconds walking deeper into open grass")
    p.add_argument("--no-record", action="store_true", help="Skip toggling the in-window video recorder")
    p.add_argument("--frame-dump", action="store_true", help="Dump every presented frame to out/frames")
    p.add_argument("--cap", type=int, default=180, help="Run cap in seconds")
    p.set_defaults(func=run_blood_moor_walk)


if __name__ == "__main__":
    ap = argparse.ArgumentParser()
    add_parser(ap.add_subparsers(dest="cmd", required=True))
    ns = ap.parse_args(["blood-moor-walk", *sys.argv[1:]])
    raise SystemExit(ns.func(ns))
