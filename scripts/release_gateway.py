"""Offline gateway input checks shared by the Windows release gate and packager."""
from __future__ import annotations

import hashlib
import importlib.util
from pathlib import Path
import re
import stat


HERE = Path(__file__).resolve().parent
_spec = importlib.util.spec_from_file_location("release_privacy", HERE / "release_privacy.py")
privacy = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(privacy)

PIN = HERE.parent / "tools/ci/gateway.rev"
EXE = "d2-gateway.exe"
NOTICE = "gateway-NOTICE.md"
# Reviewed d2-gateway NOTICE.md (LF). A changed notice requires a separate review.
NOTICE_SHA256 = "fff00e6a6979f45a417bbe9c7e4af9261ff528be272af6b4d59bf96b889db86d"


def regular(path: Path) -> bytes:
    """Read only one exact name. Never follow a runtime junction or a linked file."""
    path = path.absolute()
    for entry, directory in ((path.parent, True), (path, False)):
        info = entry.lstat()
        if (getattr(info, "st_file_attributes", 0) & stat.FILE_ATTRIBUTE_REPARSE_POINT
                or not (stat.S_ISDIR(info.st_mode) if directory else stat.S_ISREG(info.st_mode) and info.st_nlink == 1)
                or not any(p.name == entry.name for p in entry.parent.iterdir())):
            raise ValueError("Invalid gateway input path")
    return path.read_bytes()


def validate(rev: str, digest: str) -> None:
    if (not isinstance(rev, str) or not re.fullmatch("[0-9a-f]{40}", rev) or rev == "0" * 40
            or not isinstance(digest, str) or not re.fullmatch("[0-9a-f]{64}", digest)):
        raise ValueError("Expected full gateway revision and SHA-256")


def check_build(build: dict, rev: str, digest: str) -> None:
    """Hosted builds record both files. VPS builds may use separately supplied companions."""
    revisions = build.get("revisions") if isinstance(build, dict) else None
    if not isinstance(revisions, dict):
        raise ValueError("Missing build revisions")
    if not ({"sha256", "d2_server", "server_release"} & build.keys() or "d2-gateway" in revisions):
        return
    hashes = build.get("sha256")
    if (revisions.get("d2-gateway") != rev or not isinstance(hashes, dict)
            or hashes.get("runtime/" + EXE) != digest or hashes.get("runtime/" + NOTICE) != NOTICE_SHA256):
        raise ValueError("Gateway differs from component build")


def load(companions: Path, rev: str, digest: str, *, client: Path | None = None) -> dict[str, bytes]:
    """Take a single checked snapshot. Only the two named files may enter the package."""
    validate(rev, digest)
    try:
        # --worktree can select a different checkout from the release scripts.
        pins = {PIN}
        if client is not None:
            pins.add(client / "tools/ci/gateway.rev")
        if any(regular(path) != (rev + "\n").encode("ascii") for path in pins):
            raise ValueError("Gateway revision differs from tools/ci/gateway.rev")
        notice = regular(companions / NOTICE)
        exe = regular(companions / EXE)
    except OSError:
        raise ValueError("Missing or unreadable gateway input") from None
    if hashlib.sha256(notice).hexdigest() != NOTICE_SHA256:
        raise ValueError("Unreviewed gateway notice")
    if hashlib.sha256(exe).hexdigest() != digest:
        raise ValueError("Gateway SHA-256 mismatch")
    offset = int.from_bytes(exe[60:64], "little")
    if (exe[:2] != b"MZ" or offset < 64 or exe[offset:offset + 6] != b"PE\0\0\x64\x86"
            or exe[offset + 24:offset + 26] != b"\x0b\x02"):
        raise ValueError("Expected an x64 PE32+ gateway")
    privacy.check_binary(EXE, exe)
    return {EXE: exe, NOTICE: notice}
