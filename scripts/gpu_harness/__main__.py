"""Unified CLI for d2r-client GPU verification harnesses.

Usage:
    python -I -m scripts.gpu_harness <subcommand> [options...]
"""
from __future__ import annotations

import argparse
import sys

from . import (
    blood_moor_walk,
    chronicle_portal,
    colossal_jewels,
    colossal_summit,
    diablo_clone,
    gateway_restart,
    heavy_armor_drift,
    mosaic_assassin,
    realm_char_create,
    tooltip_matrix,
    warlock_lifecycle,
)


def build_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(prog="gpu_harness", description="Public-safe GPU verification harness suite")
    subparsers = parser.add_subparsers(dest="command", required=True)
    for module in (
        blood_moor_walk,
        realm_char_create,
        tooltip_matrix,
        diablo_clone,
        gateway_restart,
        chronicle_portal,
        heavy_armor_drift,
        warlock_lifecycle,
        mosaic_assassin,
        colossal_summit,
        colossal_jewels,
    ):
        module.add_parser(subparsers)
    return parser


def main(argv: list[str] | None = None) -> int:
    parser = build_parser()
    args = parser.parse_args(argv)
    return int(args.func(args))


if __name__ == "__main__":
    raise SystemExit(main(sys.argv[1:]))
