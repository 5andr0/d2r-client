"""18-charm Sunder tooltip matrix GPU harness (item level off and on).

Runs the DX12 test `installed_sunder_tooltip_matrix_dx12` with `D2R_UI_DUMP_DIR`,
validates that all 18 Sunder charms were rendered for both `show_item_level=false`
and `show_item_level=true` (36 captures), and composes pure-Python PNG contact sheets.
"""
from __future__ import annotations

import argparse
import json
import sys
from pathlib import Path

from .common import (
    base_env,
    compose_contact_sheet,
    crop_rgba,
    encode_png_rgba,
    run_logged,
    write_verdict,
)

TEST_SELECTOR = "presentation::window::tooltip_cases_gpu::sunder_tooltip_matrix::installed_sunder_tooltip_matrix_dx12"


def build_contact_sheets(dump_dir: Path, out_dir: Path, *, margin: int = 8) -> dict[str, object]:
    """Validate `manifest.json` and build off, on, and side-by-side PNG contact sheets."""
    manifest_path = dump_dir / "manifest.json"
    manifest = json.loads(manifest_path.read_text(encoding="utf-8"))
    width = int(manifest["width"])
    height = int(manifest["height"])
    captures = manifest.get("captures", [])
    off_caps = [c for c in captures if not c.get("show_item_level")]
    on_caps = [c for c in captures if c.get("show_item_level")]
    if len(off_caps) != 18 or len(on_caps) != 18:
        raise ValueError(f"expected 18 off and 18 on captures, found {len(off_caps)} off and {len(on_caps)} on")

    def extract_tile(entry: dict[str, object]) -> tuple[int, int, bytes]:
        rgba = (dump_dir / str(entry["file"])).read_bytes()
        rx, ry, rw, rh = [float(v) for v in entry["rect"]]  # type: ignore[index]
        rect = (
            int(rx) - margin,
            int(ry) - margin,
            int(rx + rw) + margin,
            int(ry + rh) + margin,
        )
        return crop_rgba(rgba, width, height, rect)

    off_tiles = [extract_tile(c) for c in off_caps]
    on_tiles = [extract_tile(c) for c in on_caps]
    interleaved = []
    for off_tile, on_tile in zip(off_tiles, on_tiles):
        interleaved.append(off_tile)
        interleaved.append(on_tile)

    out_dir.mkdir(parents=True, exist_ok=True)
    written: dict[str, str] = {}
    for name, tiles, cols in (
        ("sunder-18-off.png", off_tiles, 6),
        ("sunder-18-on.png", on_tiles, 6),
        ("sunder-18-off-vs-on.png", interleaved, 6),
    ):
        sw, sh, buf = compose_contact_sheet(tiles, columns=cols)
        target = out_dir / name
        target.write_bytes(encode_png_rgba(sw, sh, buf))
        written[name] = str(target)

    # Confirm every "on" capture includes an Item Level row while "off" does not.
    level_diff_ok = all(
        any(line.startswith("Item Level:") for line in on_c["body"])
        and not any(line.startswith("Item Level:") for line in off_c["body"])
        for off_c, on_c in zip(off_caps, on_caps)
    )
    return {
        "charm_count": 18,
        "off_count": len(off_caps),
        "on_count": len(on_caps),
        "level_diff_ok": level_diff_ok,
        "sheets": written,
    }


def run_tooltip_matrix(args: argparse.Namespace) -> int:
    out_dir = Path(args.out).resolve()
    dump_dir = out_dir / "dump"
    sheets_dir = out_dir / "sheets"
    out_dir.mkdir(parents=True, exist_ok=True)

    test_exe = Path(args.test_exe).resolve()
    env = base_env(
        {
            "D2R_UI_DUMP_DIR": str(dump_dir),
            "RUST_MIN_STACK": "67108864",
        }
    )
    argv = [str(test_exe), "--ignored", "--exact", "--test-threads=1", "--nocapture", TEST_SELECTOR]
    log_path = out_dir / "test.log"
    rc = run_logged(argv, log_path, cwd=test_exe.parent, env=env, timeout_s=args.cap)

    verdict: dict[str, object] = {"exit_code": rc, "selector": TEST_SELECTOR}
    if rc == 0 and (dump_dir / "manifest.json").is_file():
        sheet_report = build_contact_sheets(dump_dir, sheets_dir)
        verdict.update(sheet_report)
        verdict["passed"] = bool(sheet_report["level_diff_ok"])
    else:
        verdict["passed"] = False
    write_verdict(out_dir / "verdict.json", verdict)
    print(f"tooltip_matrix: exit={rc} passed={verdict['passed']}")
    return 0 if verdict["passed"] else 1


def add_parser(subparsers: argparse._SubParsersAction) -> None:
    p = subparsers.add_parser("tooltip-matrix", help="Run 18-charm Sunder tooltip DX12 verification (off and on)")
    p.add_argument("--test-exe", required=True, help="Path to d2r_client test binary")
    p.add_argument("--out", required=True, help="Output directory for dump, sheets, and verdict.json")
    p.add_argument("--cap", type=int, default=180, help="Timeout in seconds")
    p.set_defaults(func=run_tooltip_matrix)


if __name__ == "__main__":
    ap = argparse.ArgumentParser()
    add_parser(ap.add_subparsers(dest="cmd", required=True))
    ns = ap.parse_args(["tooltip-matrix", *sys.argv[1:]])
    raise SystemExit(ns.func(ns))
