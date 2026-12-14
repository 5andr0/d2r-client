"""Shared utilities for GPU harness drivers (standard library only).

Provides clean environment construction, log-redirected process execution,
pure-Python PNG encoding and contact-sheet composition, present-trace timing
statistics, movement drift/speed analysis, A-B-A back-jump flicker metrics,
grass-trace monotonicity checks, and basic .d2s header validation.
"""
from __future__ import annotations

import csv
import json
import math
import os
import re
import socket
import statistics
import struct
import subprocess
import time
import zlib
from dataclasses import dataclass
from pathlib import Path
from typing import Iterable, Sequence

KEEP_ENV_PREFIXES = ()
KEEP_ENV_EXACT = (
    "PATH",
    "SYSTEMROOT",
    "WINDIR",
    "SYSTEMDRIVE",
    "COMSPEC",
    "PATHEXT",
    "NUMBER_OF_PROCESSORS",
    "PROCESSOR_ARCHITECTURE",
    "USERPROFILE",
    "HOMEDRIVE",
    "HOMEPATH",
    "LOCALAPPDATA",
    "APPDATA",
    "TEMP",
    "TMP",
    "D2R_STOP_FILE",
    "D2R_GAME",
    "D2R_GAME_FILES",
    "D2R_GAME_FILES_OFFLINE",
    "D2R_CLASSIC_DIR",
    "D2R_PREPARED_DIR",
)


def base_env(extra: dict[str, str] | None = None, *, inherit_d2r: bool = False) -> dict[str, str]:
    """Return a clean environment dictionary with optional overrides."""
    if inherit_d2r:
        env = dict(os.environ)
    else:
        keep_upper = {k.upper() for k in KEEP_ENV_EXACT}
        env = {k: v for k, v in os.environ.items() if k.upper() in keep_upper}
    if extra:
        for k, v in extra.items():
            if v is None:
                env.pop(k, None)
            else:
                env[k] = str(v)
    return env


def run_logged(
    argv: Sequence[str],
    log_path: Path,
    *,
    cwd: Path | None = None,
    env: dict[str, str] | None = None,
    stdin_text: str | None = None,
    timeout_s: float = 240.0,
) -> int:
    """Run a subprocess with stdout+stderr redirected to `log_path`."""
    log_path.parent.mkdir(parents=True, exist_ok=True)
    stdin_bytes = stdin_text.encode("utf-8") if stdin_text is not None else None
    with log_path.open("wb") as log:
        proc = subprocess.Popen(
            list(argv),
            cwd=str(cwd) if cwd else None,
            env=env,
            stdin=subprocess.PIPE if stdin_bytes is not None else subprocess.DEVNULL,
            stdout=log,
            stderr=subprocess.STDOUT,
        )
        try:
            proc.communicate(input=stdin_bytes, timeout=timeout_s)
        except subprocess.TimeoutExpired:
            proc.kill()
            proc.communicate()
            return 124
        return proc.returncode


def wait_port_state(host: str, port: int, *, listening: bool, timeout_s: float) -> bool:
    """Wait until `(host, port)` is accepting TCP connections (`listening=True`) or closed (`False`)."""
    deadline = time.monotonic() + timeout_s
    while time.monotonic() < deadline:
        sock = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
        sock.settimeout(0.25)
        try:
            ok = sock.connect_ex((host, port)) == 0
        except OSError:
            ok = False
        finally:
            sock.close()
        if ok == listening:
            return True
        time.sleep(0.1)
    return False


# ---------------------------------------------------------------------------
# Pure-Python PNG encoder & contact sheet composer (RGBA8)
# ---------------------------------------------------------------------------

def _png_chunk(tag: bytes, payload: bytes) -> bytes:
    crc = zlib.crc32(tag + payload) & 0xFFFFFFFF
    return struct.pack(">I", len(payload)) + tag + payload + struct.pack(">I", crc)


def encode_png_rgba(width: int, height: int, rgba: bytes | bytearray | memoryview) -> bytes:
    """Encode a tightly packed RGBA8 buffer into PNG bytes."""
    expected = width * height * 4
    if width <= 0 or height <= 0 or len(rgba) != expected:
        raise ValueError(f"invalid RGBA buffer: {width}x{height} expected {expected} bytes, got {len(rgba)}")
    stride = width * 4
    view = memoryview(rgba)
    raw = bytearray((stride + 1) * height)
    dst = 0
    for y in range(height):
        raw[dst] = 0  # filter type None
        dst += 1
        row_start = y * stride
        raw[dst : dst + stride] = view[row_start : row_start + stride]
        dst += stride
    ihdr = struct.pack(">IIBBBBB", width, height, 8, 6, 0, 0, 0)
    idat = zlib.compress(bytes(raw), level=6)
    return b"\x89PNG\r\n\x1a\n" + _png_chunk(b"IHDR", ihdr) + _png_chunk(b"IDAT", idat) + _png_chunk(b"IEND", b"")


def crop_rgba(
    rgba: bytes | memoryview,
    width: int,
    height: int,
    rect: tuple[int, int, int, int],
) -> tuple[int, int, bytes]:
    """Crop `(x0, y0, x1, y1)` clamped to `(width, height)` from an RGBA8 buffer."""
    x0 = max(0, min(width, rect[0]))
    y0 = max(0, min(height, rect[1]))
    x1 = max(x0, min(width, rect[2]))
    y1 = max(y0, min(height, rect[3]))
    cw, ch = x1 - x0, y1 - y0
    if cw <= 0 or ch <= 0:
        raise ValueError(f"empty crop rectangle {rect} within {width}x{height}")
    out = bytearray(cw * ch * 4)
    view = memoryview(rgba)
    for row in range(ch):
        src_off = ((y0 + row) * width + x0) * 4
        dst_off = row * cw * 4
        out[dst_off : dst_off + cw * 4] = view[src_off : src_off + cw * 4]
    return cw, ch, bytes(out)


def compose_contact_sheet(
    tiles: Sequence[tuple[int, int, bytes]],
    columns: int,
    *,
    padding: int = 12,
    background: tuple[int, int, int, int] = (24, 24, 28, 255),
) -> tuple[int, int, bytes]:
    """Pack RGBA8 tiles into a uniform grid contact sheet."""
    if not tiles:
        raise ValueError("cannot build a contact sheet with zero tiles")
    if columns <= 0:
        raise ValueError("columns must be positive")
    cell_w = max(w for w, _, _ in tiles)
    cell_h = max(h for _, h, _ in tiles)
    rows = (len(tiles) + columns - 1) // columns
    sheet_w = padding + columns * (cell_w + padding)
    sheet_h = padding + rows * (cell_h + padding)
    bg_pixel = bytes(background)
    canvas = bytearray(bg_pixel * (sheet_w * sheet_h))
    for idx, (tw, th, buf) in enumerate(tiles):
        r, c = divmod(idx, columns)
        ox = padding + c * (cell_w + padding) + (cell_w - tw) // 2
        oy = padding + r * (cell_h + padding)
        view = memoryview(buf)
        for y in range(th):
            dst_off = ((oy + y) * sheet_w + ox) * 4
            src_off = y * tw * 4
            canvas[dst_off : dst_off + tw * 4] = view[src_off : src_off + tw * 4]
    return sheet_w, sheet_h, bytes(canvas)


# ---------------------------------------------------------------------------
# Present-trace timing & switching cost
# ---------------------------------------------------------------------------

PRESENT_RE = re.compile(r"d2r-client present:\s+t_us=(\d+)\s+dt_us=(\d+)")


@dataclass(frozen=True)
class PresentSample:
    t_us: int
    dt_us: int


def parse_present_trace(text: str) -> list[PresentSample]:
    """Extract `(t_us, dt_us)` samples from `D2R_CLIENT_PRESENT_TRACE=1` output."""
    return [PresentSample(int(m.group(1)), int(m.group(2))) for m in PRESENT_RE.finditer(text)]


def summarize_frame_times(samples: Sequence[PresentSample]) -> dict[str, float | int]:
    """Compute summary frame-time metrics in milliseconds."""
    if not samples:
        return {"count": 0, "median_ms": 0.0, "p95_ms": 0.0, "max_ms": 0.0}
    dts = sorted(s.dt_us / 1000.0 for s in samples)
    p95_idx = min(len(dts) - 1, int(math.ceil(0.95 * len(dts))) - 1)
    return {
        "count": len(dts),
        "median_ms": round(statistics.median(dts), 3),
        "p95_ms": round(dts[p95_idx], 3),
        "max_ms": round(dts[-1], 3),
    }


def window_frame_times(
    samples: Sequence[PresentSample],
    center_ms: float,
    half_window_ms: float = 500.0,
) -> list[PresentSample]:
    """Filter present samples within `[center_ms - half_window_ms, center_ms + half_window_ms]`."""
    lo_us = int((center_ms - half_window_ms) * 1000.0)
    hi_us = int((center_ms + half_window_ms) * 1000.0)
    return [s for s in samples if lo_us <= s.t_us <= hi_us]


# ---------------------------------------------------------------------------
# Grass trace monotonicity & A-B-A flicker analysis
# ---------------------------------------------------------------------------

GRASS_TIME_RE = re.compile(
    r"grass trace(?::[^\n]*\b(?:time|wind_time|t)=([0-9]+(?:\.[0-9]+)?)|\s+s\s+([0-9]+(?:\.[0-9]+)?)\s+cb10\.2w\s+[0-9]+(?:\.[0-9]+)?)"
)


def _world_session_slice(text: str) -> str:
    """Restrict trace checks to the active in-world window when frontend-to-world transitions are logged."""
    start = text.find("world scene ready")
    if start == -1:
        return text
    end_candidates = [
        idx
        for marker in ("hand: SaveExit", "hand: script over", "returned to the character select")
        if (idx := text.find(marker, start)) != -1
    ]
    end = min(end_candidates) if end_candidates else len(text)
    return text[start:end]


def check_grass_time_monotonic(text: str, tolerance: float = 1e-6) -> dict[str, object]:
    """Verify that logged grass simulation timestamps never move backward."""
    scope = _world_session_slice(text)
    values = [float(m.group(1) or m.group(2)) for m in GRASS_TIME_RE.finditer(scope)]
    regressions = []
    for i in range(1, len(values)):
        if values[i] + tolerance < values[i - 1]:
            regressions.append({"index": i, "prev": values[i - 1], "curr": values[i]})
    return {
        "samples": len(values),
        "monotonic": len(regressions) == 0,
        "regressions": regressions,
    }


def compute_aba_ratios(frames: Sequence[bytes | Sequence[int]]) -> tuple[list[float], list[float], list[float]]:
    """Compute consecutive frame diffs `d1`, skip-one diffs `d2`, and A-B-A ratios `d2 / mean(d1)`."""
    n = len(frames)
    if n < 3:
        return [], [], []
    d1: list[float] = []
    d2: list[float] = []
    for i in range(1, n):
        cur = frames[i]
        prev = frames[i - 1]
        if len(cur) != len(prev) or not cur:
            raise ValueError("all frames must have the same non-zero byte length")
        d1.append(sum(abs(a - b) for a, b in zip(cur, prev)) / len(cur))
        if i >= 2:
            prev2 = frames[i - 2]
            d2.append(sum(abs(a - b) for a, b in zip(cur, prev2)) / len(cur))
    ratios = [
        d2[i] / max(0.5 * (d1[i] + d1[i + 1]), 1e-6)
        for i in range(len(d2))
    ]
    return d1, d2, ratios


def count_aba_backjumps(
    frames: Sequence[bytes | Sequence[int]],
    *,
    ratio_threshold: float = 0.8,
    min_step: float = 0.01,
) -> dict[str, object]:
    """Count A-B-A back-jump frames where `ratio < ratio_threshold` on non-duplicate triplets."""
    d1, d2, ratios = compute_aba_ratios(frames)
    active = [
        ratios[i]
        for i in range(len(ratios))
        if d1[i] > min_step and d1[i + 1] > min_step
    ]
    backjumps = sum(1 for r in active if r < ratio_threshold)
    exact_repeats = sum(1 for step in d1 if step < min_step)
    return {
        "frames": len(frames),
        "active_triplets": len(active),
        "exact_repeats": exact_repeats,
        "backjumps": backjumps,
        "median_ratio": round(statistics.median(active), 4) if active else 0.0,
    }


# ---------------------------------------------------------------------------
# Hand CSV drift & run-speed analysis
# ---------------------------------------------------------------------------

@dataclass(frozen=True)
class HandSample:
    ms: int
    segment: int
    down: int
    hero_x: float
    hero_y: float
    server_x: float
    server_y: float

    @property
    def drift(self) -> float:
        return math.hypot(self.hero_x - self.server_x, self.hero_y - self.server_y)


def parse_hand_log(path: Path) -> list[HandSample]:
    """Parse a `D2R_HAND_LOG` CSV file into `HandSample` records."""
    samples: list[HandSample] = []
    with path.open("r", encoding="utf-8", newline="") as handle:
        reader = csv.DictReader(handle)
        for row in reader:
            try:
                samples.append(
                    HandSample(
                        ms=int(row["ms"]),
                        segment=int(row["segment"]),
                        down=int(row["down"]),
                        hero_x=float(row["hero_x"]),
                        hero_y=float(row["hero_y"]),
                        server_x=float(row["server_x"]),
                        server_y=float(row["server_y"]),
                    )
                )
            except (KeyError, TypeError, ValueError):
                continue
    return samples


def measure_segment_speed(samples: Sequence[HandSample], segment: int) -> dict[str, float | int]:
    """Compute total path distance, net displacement, and subtiles/sec over one hand segment."""
    seg = [s for s in samples if s.segment == segment]
    if len(seg) < 2:
        return {"samples": len(seg), "duration_s": 0.0, "distance": 0.0, "net_displacement": 0.0, "speed_subtiles_per_s": 0.0}
    dt_s = max((seg[-1].ms - seg[0].ms) / 1000.0, 1e-6)
    dist = 0.0
    for a, b in zip(seg, seg[1:]):
        dist += math.hypot(b.server_x - a.server_x, b.server_y - a.server_y)
    net = math.hypot(seg[-1].server_x - seg[0].server_x, seg[-1].server_y - seg[0].server_y)
    return {
        "samples": len(seg),
        "duration_s": round(dt_s, 3),
        "distance": round(dist, 3),
        "net_displacement": round(net, 3),
        "speed_subtiles_per_s": round(dist / dt_s, 3),
    }


def measure_post_stop_drift(samples: Sequence[HandSample], stop_segments: Iterable[int], settle_ms: int = 400) -> dict[str, float | int]:
    """Measure hero-vs-server position drift after the hero stops moving."""
    wanted = set(stop_segments)
    seg = [s for s in samples if s.segment in wanted]
    if not seg:
        return {"samples": 0, "max_drift": float("inf"), "final_drift": float("inf")}
    t0 = seg[0].ms + settle_ms
    settled = [s for s in seg if s.ms >= t0] or [seg[-1]]
    drifts = [s.drift for s in settled]
    return {
        "samples": len(settled),
        "max_drift": round(max(drifts), 4),
        "final_drift": round(settled[-1].drift, 4),
    }


# ---------------------------------------------------------------------------
# Minimal .d2s save header inspection
# ---------------------------------------------------------------------------

def inspect_d2s_header(path: Path) -> dict[str, object]:
    """Read and validate the common header fields of a v96 or v105 .d2s character save."""
    data = path.read_bytes()
    if len(data) < 64:
        raise ValueError(f"{path.name}: save shorter than 64 bytes ({len(data)})")
    magic, version, file_size, checksum = struct.unpack_from("<4I", data, 0)
    if magic != 0xAA55AA55:
        raise ValueError(f"{path.name}: bad magic {magic:#010x}")
    if file_size != len(data):
        raise ValueError(f"{path.name}: size header {file_size} != actual {len(data)}")
    calc = 0
    for i, byte in enumerate(data):
        calc = ((calc << 1) + (calc >> 31) + (0 if 12 <= i < 16 else byte)) & 0xFFFFFFFF
    checksum_ok = calc == checksum
    if version >= 104:
        # D2R v104+ drops the 16-byte legacy name field from the fixed header, shifting class/level back by 16 bytes.
        class_id = data[24]
        level = data[27]
    else:
        class_id = data[40]
        level = data[43]
    return {
        "path": str(path),
        "version": version,
        "size": file_size,
        "checksum_ok": checksum_ok,
        "class_id": class_id,
        "level": level,
    }


def write_verdict(path: Path, payload: dict[str, object]) -> None:
    """Persist a structured JSON verdict with stable formatting."""
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(json.dumps(payload, indent=2, sort_keys=True) + "\n", encoding="utf-8")
