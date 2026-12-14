"""Disposable loopback gateway + server restart supervisor.

Manages two isolated epochs of a local `d2-gateway` + `d2-server serve-realm`
pair backed by a fresh persistent store directory:
1. Starts `d2-gateway` (ports 6112, 6113, 6380) and `d2-server` (port 4000) on loopback.
2. Launches the target test client with isolated environment directories and a fresh nonce.
3. Watches `<sync>/<nonce>.closed`: on arrival, gracefully stops `d2-server` first then
   `d2-gateway` via stdin EOF, verifies ports released and store file intact on disk,
   restarts both services against the exact same store path, waits for readiness, and
   exclusively creates empty `<sync>/<nonce>.reopened`.
4. Waits for the client test to finish, drains both services gracefully, and writes a verdict.
"""
from __future__ import annotations

import argparse
import json
import os
import secrets
import subprocess
import sys
import time
from dataclasses import dataclass
from pathlib import Path
from typing import Sequence

from .common import base_env, wait_port_state, write_verdict

DEFAULT_ENV_MAP = {
    "sync": "D2R_GATEWAY_SUPERVISOR_SYNC",
    "nonce": "D2R_GATEWAY_SUPERVISOR_NONCE",
    "out": "D2R_GATEWAY_SUPERVISOR_OUT",
}


@dataclass(frozen=True)
class ServicePorts:
    bncs: int = 6112
    mcp: int = 6113
    store: int = 6380
    game: int = 4000


def build_service_commands(
    gateway_exe: Path,
    server_exe: Path,
    data_dir: Path,
    database_path: Path,
    *,
    ports: ServicePorts = ServicePorts(),
    profile: str = "3.4",
    shared_stash: bool = False,
) -> tuple[list[str], list[str]]:
    """Build canonical loopback command vectors matching `tools/package/LocalRealm.ps1`."""
    data_arg = f"{data_dir}{os.sep}."
    gateway_argv = [str(gateway_exe)]
    server_argv = [str(server_exe), "serve-realm"]
    if profile == "3.4":
        gateway_argv.extend(["--profile", "3.4", "--server-exe", str(server_exe), "--data-dir", data_arg])
        server_argv.append("--d2r")
        if shared_stash:
            server_argv.append("--shared-stash")
    gateway_argv.extend(
        [
            "--database",
            str(database_path),
            "--bind",
            f"127.0.0.1:{ports.bncs}",
            "--mcp-bind",
            f"127.0.0.1:{ports.mcp}",
            "--store-bind",
            f"127.0.0.1:{ports.store}",
            "--game-port",
            str(ports.game),
            "--exit-on-input-end",
        ]
    )
    server_argv.extend(
        [
            "--data-dir",
            data_arg,
            "--store",
            f"127.0.0.1:{ports.store}",
            "--listen",
            f"127.0.0.1:{ports.game}",
            "--gsid",
            "1",
            "--game-id",
            "1",
            "--game-count",
            "100",
            "--game-slots",
            "4",
            "--seats",
            "8",
            "--live-world",
            "--write-saves",
            "--exit-on-input-end",
        ]
    )
    return gateway_argv, server_argv


class ManagedEpoch:
    """One epoch of loopback gateway + game-server child processes."""

    def __init__(
        self,
        epoch: int,
        gateway_argv: Sequence[str],
        server_argv: Sequence[str],
        logs_dir: Path,
        ports: ServicePorts,
        env: dict[str, str],
    ) -> None:
        self.epoch = epoch
        self.ports = ports
        logs_dir.mkdir(parents=True, exist_ok=True)
        self._gw_log = (logs_dir / f"gateway-epoch{epoch}.log").open("wb")
        self._srv_log = (logs_dir / f"server-epoch{epoch}.log").open("wb")
        self.gateway: subprocess.Popen[bytes] | None = None
        self.server: subprocess.Popen[bytes] | None = None
        try:
            self.gateway = subprocess.Popen(
                list(gateway_argv),
                stdin=subprocess.PIPE,
                stdout=self._gw_log,
                stderr=subprocess.STDOUT,
                env=env,
            )
            if not (
                wait_port_state("127.0.0.1", ports.store, listening=True, timeout_s=30.0)
                and wait_port_state("127.0.0.1", ports.bncs, listening=True, timeout_s=30.0)
            ):
                raise RuntimeError(f"epoch {epoch}: gateway did not bind loopback ports")
            self.server = subprocess.Popen(
                list(server_argv),
                stdin=subprocess.PIPE,
                stdout=self._srv_log,
                stderr=subprocess.STDOUT,
                env=env,
            )
            if not wait_port_state("127.0.0.1", ports.game, listening=True, timeout_s=45.0):
                raise RuntimeError(f"epoch {epoch}: server did not bind port {ports.game}")
        except Exception:
            self.stop(graceful=False)
            raise

    def stop(self, *, graceful: bool = True, timeout_s: float = 45.0) -> tuple[int | None, int | None]:
        """Stop server first, then gateway via stdin EOF, verifying ports are released."""
        srv_rc = self._stop_one(self.server, graceful=graceful, timeout_s=timeout_s)
        gw_rc = self._stop_one(self.gateway, graceful=graceful, timeout_s=timeout_s)
        self._srv_log.close()
        self._gw_log.close()
        if graceful:
            for port in (self.ports.game, self.ports.bncs, self.ports.mcp, self.ports.store):
                wait_port_state("127.0.0.1", port, listening=False, timeout_s=15.0)
        return gw_rc, srv_rc

    @staticmethod
    def _stop_one(proc: subprocess.Popen[bytes] | None, *, graceful: bool, timeout_s: float) -> int | None:
        if proc is None:
            return None
        if proc.poll() is not None:
            return proc.returncode
        if graceful and proc.stdin is not None:
            try:
                proc.stdin.close()
            except OSError:
                pass
            try:
                return proc.wait(timeout=timeout_s)
            except subprocess.TimeoutExpired:
                pass
        proc.kill()
        return proc.wait(timeout=10.0)


def prepare_isolated_workspace(root: Path) -> dict[str, Path]:
    """Create plain isolated directories required by loopback recovery tests."""
    folders = {name: root / name for name in ("sync", "tmp", "cache", "user", "local", "roam", "store", "logs")}
    for path in folders.values():
        path.mkdir(parents=True, exist_ok=True)
    return folders


def supervise_restart(
    *,
    client_argv: Sequence[str],
    gateway_argv: Sequence[str],
    server_argv: Sequence[str],
    work_root: Path,
    database_path: Path,
    ports: ServicePorts = ServicePorts(),
    env_map: dict[str, str] | None = None,
    extra_client_env: dict[str, str] | None = None,
    timeout_s: float = 420.0,
) -> dict[str, object]:
    """Run one client test across two supervised service epochs with a verified restart."""
    folders = prepare_isolated_workspace(work_root)
    nonce = secrets.token_hex(16)
    keys = {**DEFAULT_ENV_MAP, **(env_map or {})}
    closed_marker = folders["sync"] / f"{nonce}.closed"
    reopened_marker = folders["sync"] / f"{nonce}.reopened"

    svc_env = base_env({"TEMP": str(folders["tmp"]), "TMP": str(folders["tmp"])})
    client_out_dir = work_root / "out"
    client_env = base_env(
        {
            "TEMP": str(folders["tmp"]),
            "TMP": str(folders["tmp"]),
            "D2R_GAME_FILES": str(folders["cache"]),
            "USERPROFILE": str(folders["user"]),
            "HOME": str(folders["user"]),
            "LOCALAPPDATA": str(folders["local"]),
            "APPDATA": str(folders["roam"]),
            "RUST_MIN_STACK": "67108864",
            keys["sync"]: str(folders["sync"]),
            keys["nonce"]: nonce,
            keys["out"]: str(client_out_dir),
            **(extra_client_env or {}),
        }
    )

    epoch1 = ManagedEpoch(1, gateway_argv, server_argv, folders["logs"], ports, svc_env)
    epoch2: ManagedEpoch | None = None
    restarted = False
    store_bytes_before = 0
    store_bytes_after = 0
    epoch1_exits: tuple[int | None, int | None] = (None, None)
    epoch2_exits: tuple[int | None, int | None] = (None, None)
    client_log = folders["logs"] / "client.log"

    with client_log.open("wb") as clog:
        client = subprocess.Popen(
            list(client_argv),
            stdin=subprocess.DEVNULL,
            stdout=clog,
            stderr=subprocess.STDOUT,
            env=client_env,
        )
        deadline = time.monotonic() + timeout_s
        try:
            while time.monotonic() < deadline:
                if not restarted and closed_marker.is_file():
                    epoch1_exits = epoch1.stop(graceful=True)
                    if not database_path.is_file():
                        raise RuntimeError(f"store file missing after epoch 1 stop: {database_path}")
                    store_bytes_before = database_path.stat().st_size
                    epoch2 = ManagedEpoch(2, gateway_argv, server_argv, folders["logs"], ports, svc_env)
                    store_bytes_after = database_path.stat().st_size
                    with reopened_marker.open("xb"):
                        pass
                    restarted = True
                if client.poll() is not None:
                    break
                time.sleep(0.05)
            else:
                client.kill()
            client_rc = client.wait(timeout=15.0)
        finally:
            if not restarted:
                epoch1_exits = epoch1.stop(graceful=True)
            if epoch2 is not None:
                epoch2_exits = epoch2.stop(graceful=True)

    passed = (
        client_rc == 0
        and restarted
        and epoch1_exits == (0, 0)
        and epoch2_exits == (0, 0)
        and store_bytes_before > 0
        and store_bytes_after >= store_bytes_before
    )
    return {
        "passed": passed,
        "client_exit": client_rc,
        "restarted": restarted,
        "nonce": nonce,
        "epoch1_exits": list(epoch1_exits),
        "epoch2_exits": list(epoch2_exits),
        "store_bytes_before": store_bytes_before,
        "store_bytes_after": store_bytes_after,
    }


def run_gateway_restart(args: argparse.Namespace) -> int:
    out_dir = Path(args.out).resolve()
    out_dir.mkdir(parents=True, exist_ok=True)
    ports = ServicePorts(bncs=args.bncs_port, mcp=args.mcp_port, store=args.store_port, game=args.game_port)
    database_path = out_dir / "store" / "realm.redb"
    gateway_argv, server_argv = build_service_commands(
        Path(args.gateway).resolve(),
        Path(args.server).resolve(),
        Path(args.data_dir).resolve(),
        database_path,
        ports=ports,
        profile=args.profile,
        shared_stash=args.shared_stash,
    )
    env_map = json.loads(Path(args.env_map).read_text(encoding="utf-8")) if args.env_map else None
    extra_env = json.loads(Path(args.extra_env).read_text(encoding="utf-8")) if args.extra_env else None
    client_argv = [
        str(Path(args.test_exe).resolve()),
        "realm",
        "--ignored",
        "--exact",
        "--test-threads=1",
        "--nocapture",
        args.selector,
        "--",
        "--rust-gateway",
        "--d2r",
        "--realm-terror-zones",
    ]
    verdict = supervise_restart(
        client_argv=client_argv,
        gateway_argv=gateway_argv,
        server_argv=server_argv,
        work_root=out_dir,
        database_path=database_path,
        ports=ports,
        env_map=env_map,
        extra_client_env=extra_env,
        timeout_s=args.cap,
    )
    write_verdict(out_dir / "verdict.json", verdict)
    print(f"gateway_restart: client_exit={verdict['client_exit']} restarted={verdict['restarted']} passed={verdict['passed']}")
    return 0 if verdict["passed"] else 1


def add_parser(subparsers: argparse._SubParsersAction) -> None:
    p = subparsers.add_parser("gateway-restart", help="Run loopback gateway + server restart supervisor")
    p.add_argument("--test-exe", required=True, help="Path to d2r_client test binary")
    p.add_argument("--selector", required=True, help="Exact ignored test selector to supervise")
    p.add_argument("--gateway", required=True, help="Path to d2-gateway.exe")
    p.add_argument("--server", required=True, help="Path to d2-server.exe")
    p.add_argument("--data-dir", required=True, help="Path to D2R 95032 data directory")
    p.add_argument("--out", required=True, help="Fresh isolated work root directory")
    p.add_argument("--profile", default="3.4", choices=("3.4", "1.14d"), help="Gateway/server rules profile")
    p.add_argument("--shared-stash", action="store_true", help="Pass --shared-stash to serve-realm")
    p.add_argument("--bncs-port", type=int, default=6112)
    p.add_argument("--mcp-port", type=int, default=6113)
    p.add_argument("--store-port", type=int, default=6380)
    p.add_argument("--game-port", type=int, default=4000)
    p.add_argument("--env-map", help="Optional JSON file overriding sync/nonce/out env var names")
    p.add_argument("--extra-env", help="Optional JSON file of additional client test env vars")
    p.add_argument("--cap", type=int, default=420, help="Supervisor timeout in seconds")
    p.set_defaults(func=run_gateway_restart)


if __name__ == "__main__":
    ap = argparse.ArgumentParser()
    add_parser(ap.add_subparsers(dest="cmd", required=True))
    ns = ap.parse_args(["gateway-restart", *sys.argv[1:]])
    raise SystemExit(ns.func(ns))
