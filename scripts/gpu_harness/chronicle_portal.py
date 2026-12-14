"""Chronicle town portal route harness (native TCP/IP with shared stash).

Drives an eligible Chronicle owner out of town, records at 1080p60 (`Rec`),
casts a default Town Portal, enables the Runeword Chronicle portal reward
(`ChronicleReward runeword on`), recasts to show the Chronicle portal,
disables the reward (`ChronicleReward runeword off`), recasts to verify the
default portal returns, and measures frame-time switching cost from
`D2R_CLIENT_PRESENT_TRACE=1`.
"""
from __future__ import annotations

import argparse
import re
import shutil
import sys
from pathlib import Path

from .common import (
    base_env,
    parse_present_trace,
    run_logged,
    summarize_frame_times,
    window_frame_times,
    write_verdict,
)

REWARD_LOG_RE = re.compile(
    r"chronicle reward kind=(\w+)\s+enabled=(true|false)\s+gen=(\d+)\s+mask_before=(0x[0-9a-f]+)\s+mask_after=(0x[0-9a-f]+)\s+t_ms=(\d+)",
    re.IGNORECASE,
)


def build_chronicle_portal_steps(*, record: bool = True) -> str:
    """Build `D2R_MOVE_STEPS` route for default -> Chronicle -> default Town Portal verification."""
    lines = [
        "# Leave Rogue Encampment so Town Portal can be cast.",
        "portal.out 500 WalkOut",
    ]
    if record:
        lines.append("portal.rec_on 400 Rec")
    lines.extend(
        [
            "portal.default_cast 600 TownPortal",
            "portal.default_shot 1200 Shot",
            "portal.enable 600 ChronicleReward runeword on",
            "portal.enable_hold 1000 Report",
            "portal.chronicle_cast 600 TownPortal",
            "portal.chronicle_shot 1200 Shot",
            "portal.disable 600 ChronicleReward runeword off",
            "portal.disable_hold 1000 Report",
            "portal.restore_cast 600 TownPortal",
            "portal.restore_shot 1200 Shot",
        ]
    )
    if record:
        lines.append("portal.rec_off 400 Rec")
    lines.append("portal.leave 500 Leave")
    return "\n".join(lines) + "\n"


def parse_reward_toggles(log_text: str) -> list[dict[str, object]]:
    """Parse `chronicle reward ...` lines emitted by `Move::ChronicleReward`."""
    events: list[dict[str, object]] = []
    for match in REWARD_LOG_RE.finditer(log_text):
        events.append(
            {
                "kind": match.group(1),
                "enabled": match.group(2).lower() == "true",
                "generation": int(match.group(3)),
                "mask_before": int(match.group(4), 16),
                "mask_after": int(match.group(5), 16),
                "t_ms": int(match.group(6)),
            }
        )
    return events


def analyze_chronicle_portal_log(log_text: str) -> dict[str, object]:
    """Validate enable/disable transitions and summarize switching frame-time cost."""
    toggles = parse_reward_toggles(log_text)
    samples = parse_present_trace(log_text)
    overall = summarize_frame_times(samples)
    switch_windows = []
    for event in toggles:
        win = window_frame_times(samples, float(event["t_ms"]), half_window_ms=500.0)
        switch_windows.append(
            {
                "kind": event["kind"],
                "enabled": event["enabled"],
                "t_ms": event["t_ms"],
                "frame_times": summarize_frame_times(win),
            }
        )
    has_enable = any(e["kind"].lower() == "runeword" and e["enabled"] is True for e in toggles)
    has_disable = any(e["kind"].lower() == "runeword" and e["enabled"] is False for e in toggles)
    portal_casts = len(re.findall(r"portal\.(?:default|chronicle|restore)_cast", log_text))
    passed = bool(has_enable and has_disable and portal_casts >= 3)
    return {
        "passed": passed,
        "has_enable": has_enable,
        "has_disable": has_disable,
        "portal_casts": portal_casts,
        "toggles": toggles,
        "overall_frame_times": overall,
        "switch_frame_times": switch_windows,
    }


def run_chronicle_portal(args: argparse.Namespace) -> int:
    out_dir = Path(args.out).resolve()
    saves_dir = out_dir / "saves"
    frames_dir = out_dir / "frames"
    saves_dir.mkdir(parents=True, exist_ok=True)
    frames_dir.mkdir(parents=True, exist_ok=True)

    src_save = Path(args.save).resolve()
    shutil.copy2(src_save, saves_dir / src_save.name)
    if args.shared_stash_file:
        stash_src = Path(args.shared_stash_file).resolve()
        shutil.copy2(stash_src, saves_dir / stash_src.name)

    steps_path = out_dir / "steps.txt"
    steps_path.write_text(build_chronicle_portal_steps(record=not args.no_record), encoding="utf-8")

    client = Path(args.client).resolve()
    argv = [str(client), "--d2r", "--shared-stash", "realm"]
    if args.server_exe:
        argv.extend(["--server-exe", str(Path(args.server_exe).resolve())])
    if args.server_data_dir:
        argv.extend(["--server-data-dir", str(Path(args.server_data_dir).resolve())])
    argv.append("--test-drivers")

    env = base_env(
        {
            "D2R_WINDOW_SIZE": "1920x1080",
            "D2R_SAVE_DIR": str(saves_dir),
            "D2R_TCPIP_AUTO": f"host:{src_save.stem}:{args.port}",
            "D2R_TCPIP_AUTO_GAMES": "1",
            "D2R_CLIENT_MOVE_SCRIPT": "steps",
            "D2R_MOVE_STEPS": str(steps_path),
            "D2R_CLIENT_MOVE_SCRIPT_DUMP": str(frames_dir),
            "D2R_CLIENT_PRESENT_TRACE": "1",
            "D2R_CLIENT_EXIT_AFTER_WORLD_S": str(args.cap),
        }
    )
    log_path = out_dir / "client.log"
    rc = run_logged(argv, log_path, cwd=client.parent, env=env, timeout_s=args.cap + 60)
    verdict = analyze_chronicle_portal_log(log_path.read_text(encoding="utf-8", errors="replace"))
    verdict["exit_code"] = rc
    verdict["passed"] = bool(verdict["passed"] and rc == 0)
    write_verdict(out_dir / "verdict.json", verdict)
    print(f"chronicle_portal: exit={rc} passed={verdict['passed']}")
    return 0 if verdict["passed"] else 1


def add_parser(subparsers: argparse._SubParsersAction) -> None:
    p = subparsers.add_parser("chronicle-portal", help="Run native TCP/IP Chronicle town portal toggle route")
    p.add_argument("--client", required=True, help="Path to d2r-client.exe")
    p.add_argument("--save", required=True, help="Native v105 .d2s character save carrying a Town Portal tome/scroll")
    p.add_argument("--shared-stash-file", help="Optional Chronicle-eligible SharedStashSoftCoreV2.d2i file")
    p.add_argument("--server-exe", help="Path to d2-server.exe")
    p.add_argument("--server-data-dir", help="Data directory for d2-server.exe")
    p.add_argument("--port", type=int, default=4000, help="Local TCP/IP host port")
    p.add_argument("--no-record", action="store_true", help="Skip 1080p60 recorder toggle")
    p.add_argument("--out", required=True, help="Output directory")
    p.add_argument("--cap", type=int, default=180, help="Timeout in seconds")
    p.set_defaults(func=run_chronicle_portal)


if __name__ == "__main__":
    ap = argparse.ArgumentParser()
    add_parser(ap.add_subparsers(dest="cmd", required=True))
    ns = ap.parse_args(["chronicle-portal", *sys.argv[1:]])
    raise SystemExit(ns.func(ns))
