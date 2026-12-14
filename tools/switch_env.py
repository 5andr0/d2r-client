"""Translate switch names at the process boundary, preserving the command and values.

Run a standalone engine test or tool with either spelling using
    python -I tools/switch_env.py -- <executable> [arguments...]
Use --canonical before -- for a binary whose readers have migrated to clean names.
"""
from __future__ import annotations

from collections.abc import Mapping
import os
from pathlib import Path
import re
import subprocess
import sys


def parse_aliases(text: str) -> dict[str, str]:
    aliases = {}
    seen = set()
    for number, line in enumerate(text.splitlines(), 1):
        if not re.fullmatch(r"[A-Z][A-Z0-9_]* [A-Z][A-Z0-9_]*", line):
            raise ValueError(f"invalid switch alias on line {number}")
        old, clean = line.split()
        if old == clean or old in seen or clean in seen:
            raise ValueError(f"ambiguous switch alias on line {number}")
        seen.update((old, clean))
        aliases[old] = clean
    if not aliases:
        raise ValueError("empty switch alias table")
    return aliases


ALIASES = parse_aliases(Path(__file__).with_name("switch_aliases.txt").read_text(encoding="ascii"))
LEGACY = {clean: old for old, clean in ALIASES.items()}


def environment(layer: Mapping[str, str], *, canonical: bool = False, windows: bool = os.name == "nt") -> dict[str, str]:
    """Normalize each layer separately before applying overrides. A present clean key wins."""
    out = {}
    overrides = {}
    for key, value in layer.items():
        name = key.upper() if windows and key.isascii() else key
        if name in LEGACY:
            overrides[name if canonical else LEGACY[name]] = value
        elif name in ALIASES:
            out[ALIASES[name] if canonical else name] = value
        else:
            out[key] = value
    out.update(overrides)
    return out


def main(args: list[str]) -> int:
    canonical = args[:1] == ["--canonical"]
    if canonical:
        args = args[1:]
    if len(args) < 2 or args[0] != "--":
        raise SystemExit("usage: switch_env.py [--canonical] -- <executable> [arguments...]")
    return subprocess.run(args[1:], env=environment(os.environ, canonical=canonical)).returncode


if __name__ == "__main__":
    raise SystemExit(main(sys.argv[1:]))
