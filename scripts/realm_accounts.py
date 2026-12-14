"""Live realm test account loading and MadWars endpoint resolution.

Standard library only so callers keep running under `python -I`.
Credentials stay out of git (defaulting to the local gitignored
`.workspace/realm-test-accounts.md` or environment overrides) and are never
echoed in diagnostics or `repr()`. Live realm tests target MadWars only;
dropped Asgard hosts are refused.
"""
from __future__ import annotations

import ipaddress
import json
import os
from pathlib import Path
import re
from typing import Iterable, Mapping
import urllib.error
import urllib.request

CLIENT = Path(__file__).resolve().parents[1]
MADWARS_ENDPOINT = "https://madwars.ru/api/classic/gateway-endpoint?transport=native"
ACCOUNTS_RELPATH = Path(".workspace") / "realm-test-accounts.md"
ACCOUNTS_FILE_ENV = "D2R_REALM_ACCOUNTS_FILE"
ACCOUNT_ENV = "D2R_REALM_ACCOUNT"
PASSWORD_ENV = "D2R_REALM_PASSWORD"
CHARACTER_ENV = "D2R_REALM_CHARACTER"
DROPPED_REALM_SUFFIXES = ("minimoo.eu", "asgardpvp.com")
MAX_ENDPOINT_BYTES = 65536

_KV_RE = re.compile(r"^\s*(?:[-*]\s+)?(account|password|character)\s*[:=]\s*(.*?)\s*$", re.IGNORECASE)
_BULLET_RE = re.compile(r"^\s*[-*]\s+(.+?)\s*$")
_TRAILING_NOTE_RE = re.compile(r"\s+\([^)]*\)\s*$")
_IPV4_RE = re.compile(r"^[0-9]{1,3}(?:\.[0-9]{1,3}){3}$")
_CONTROL_RE = re.compile(r"[\x00-\x1f\x7f]")


class RealmAccount:
    """Immutable realm credentials whose string representation never exposes secrets."""

    __slots__ = ("account", "password", "character")

    def __init__(self, account: str, password: str, character: str = "") -> None:
        object.__setattr__(self, "account", account)
        object.__setattr__(self, "password", password)
        object.__setattr__(self, "character", character)

    def __setattr__(self, name: str, value: object) -> None:
        raise AttributeError("RealmAccount is immutable")

    def __eq__(self, other: object) -> bool:
        if not isinstance(other, RealmAccount):
            return NotImplemented
        return (self.account, self.password, self.character) == (other.account, other.password, other.character)

    def __hash__(self) -> int:
        return hash((self.account, self.password, self.character))

    def __repr__(self) -> str:
        return "RealmAccount(account=<redacted>, password=<redacted>)"

    def __str__(self) -> str:
        return self.__repr__()


def is_dropped_realm_host(host: str) -> bool:
    """True when `host` targets the dropped Asgard realm."""
    norm = host.strip().rstrip(".").casefold()
    if not norm:
        return False
    if any(norm == suffix or norm.endswith("." + suffix) for suffix in DROPPED_REALM_SUFFIXES):
        return True
    return any("asgard" in label for label in norm.split("."))


def _clean_token(value: str) -> str:
    text = value.strip()
    if len(text) >= 2 and text[0] == text[-1] and text[0] in ("`", '"', "'"):
        text = text[1:-1].strip()
    return text


def _valid_secret(value: str) -> bool:
    return bool(value) and _CONTROL_RE.search(value) is None


def parse_accounts_text(text: str) -> list[RealmAccount]:
    """Parse accounts from a key-value profile or markdown bullet list (`- account / password`)."""
    accounts: list[RealmAccount] = []
    kv: dict[str, str] = {}

    def flush_kv() -> None:
        if "account" in kv and "password" in kv:
            acct, pwd, char = kv["account"], kv["password"], kv.get("character", "")
            if _valid_secret(acct) and _valid_secret(pwd) and _CONTROL_RE.search(char) is None:
                accounts.append(RealmAccount(acct, pwd, char))
        kv.clear()

    for raw in text.splitlines():
        stripped = raw.strip()
        if not stripped or stripped.startswith("#") or set(stripped) <= {"-", "*", "_"}:
            continue
        kv_match = _KV_RE.match(raw)
        if kv_match:
            key = kv_match.group(1).lower()
            val = _clean_token(kv_match.group(2))
            if key in kv:
                flush_kv()
            if val:
                kv[key] = val
            continue
        bullet_match = _BULLET_RE.match(raw)
        if bullet_match:
            flush_kv()
            body = bullet_match.group(1)
            if "://" in body:
                continue
            parts = re.split(r"\s+/\s+", body, maxsplit=1)
            if len(parts) != 2 and body.count("/") == 1:
                parts = body.split("/", 1)
            if len(parts) == 2:
                left = _clean_token(parts[0])
                right = _clean_token(_TRAILING_NOTE_RE.sub("", parts[1].strip()))
                if (
                    _valid_secret(left)
                    and _valid_secret(right)
                    and not any(ch.isspace() for ch in left)
                    and not any(ch.isspace() for ch in right)
                ):
                    accounts.append(RealmAccount(left, right))
    flush_kv()
    return accounts


def read_accounts(path: Path) -> list[RealmAccount]:
    """Read and parse all complete realm account entries from `path`."""
    return parse_accounts_text(Path(path).read_text(encoding="utf-8", errors="replace"))


def default_accounts_path(client_root: Path | None = None, env: Mapping[str, str] | None = None) -> Path:
    """Default local accounts file: `D2R_REALM_ACCOUNTS_FILE`, else `.workspace/realm-test-accounts.md`."""
    source = os.environ if env is None else env
    override = source.get(ACCOUNTS_FILE_ENV, "").strip()
    if override:
        return Path(override)
    return (client_root or CLIENT) / ACCOUNTS_RELPATH


def env_account(index: int = 0, env: Mapping[str, str] | None = None) -> RealmAccount | None:
    """Read an account override from environment variables, or None when unset."""
    if index < 0:
        raise ValueError("account index must be non-negative")
    source = os.environ if env is None else env
    slot = index + 1
    acct_i = source.get(f"{ACCOUNT_ENV}_{slot}", "").strip()
    pwd_i = source.get(f"{PASSWORD_ENV}_{slot}", "").strip()
    char_i = source.get(f"{CHARACTER_ENV}_{slot}", "").strip()
    if acct_i or pwd_i:
        if not (_valid_secret(acct_i) and _valid_secret(pwd_i)):
            raise ValueError(f"incomplete realm credentials in environment for entry {slot}")
        return RealmAccount(acct_i, pwd_i, char_i if _CONTROL_RE.search(char_i) is None else "")
    if index == 0:
        acct = source.get(ACCOUNT_ENV, "").strip()
        pwd = source.get(PASSWORD_ENV, "").strip()
        char = source.get(CHARACTER_ENV, "").strip()
        if acct or pwd:
            if not (_valid_secret(acct) and _valid_secret(pwd)):
                raise ValueError("incomplete realm credentials in environment")
            return RealmAccount(acct, pwd, char if _CONTROL_RE.search(char) is None else "")
    return None


def load_account(
    path: Path | None = None,
    *,
    index: int = 0,
    allow_env_override: bool = True,
    env: Mapping[str, str] | None = None,
    client_root: Path | None = None,
) -> RealmAccount:
    """Load one realm account from env overrides (when enabled) or an accounts/profile file."""
    if index < 0:
        raise ValueError("account index must be non-negative")
    if allow_env_override:
        override = env_account(index, env)
        if override is not None:
            return override
    target = Path(path) if path is not None else default_accounts_path(client_root, env)
    accounts = read_accounts(target)
    if index >= len(accounts):
        raise ValueError(f"realm accounts file has no complete entry at index {index + 1}")
    return accounts[index]


def load_pair(
    path: Path | None = None,
    *,
    allow_env_override: bool = True,
    env: Mapping[str, str] | None = None,
    client_root: Path | None = None,
    distinct: bool = True,
) -> tuple[RealmAccount, RealmAccount]:
    """Load two realm accounts for dual-client MadWars tests."""
    first = load_account(path, index=0, allow_env_override=allow_env_override, env=env, client_root=client_root)
    second = load_account(path, index=1, allow_env_override=allow_env_override, env=env, client_root=client_root)
    if distinct and first.account.casefold() == second.account.casefold():
        raise ValueError("two distinct realm accounts are required")
    return first, second


def redact_secrets(text: str, accounts: Iterable[RealmAccount]) -> str:
    """Replace any account or password values from `accounts` with `<redacted>`."""
    tokens = sorted(
        {tok for acct in accounts for tok in (acct.account, acct.password) if tok},
        key=len,
        reverse=True,
    )
    out = text
    for token in tokens:
        out = out.replace(token, "<redacted>")
    return out


def resolve_madwars_ipv4(
    endpoint: str = MADWARS_ENDPOINT,
    timeout: float = 10.0,
    opener=None,
) -> str:
    """Resolve the current MadWars Classic IPv4 address from its HTTPS gateway endpoint."""
    if not isinstance(endpoint, str) or not endpoint.startswith("https://"):
        raise ValueError("MadWars endpoint must use https://")
    req = urllib.request.Request(endpoint, headers={"User-Agent": "d2r-client"})
    fetch = opener or (lambda r: urllib.request.urlopen(r, timeout=timeout))
    try:
        with fetch(req) as resp:
            raw = resp.read(MAX_ENDPOINT_BYTES + 1)
    except (OSError, urllib.error.URLError) as exc:
        raise RuntimeError(f"MadWars endpoint lookup failed: {type(exc).__name__}") from None
    if len(raw) > MAX_ENDPOINT_BYTES:
        raise RuntimeError("MadWars endpoint response exceeded size limit")
    try:
        payload = json.loads(raw.decode("utf-8"))
    except (UnicodeDecodeError, json.JSONDecodeError):
        raise RuntimeError("MadWars endpoint returned invalid JSON") from None
    if not isinstance(payload, dict) or type(payload.get("schema")) is not int or payload["schema"] != 1:
        raise RuntimeError("MadWars endpoint returned unsupported schema")
    ipv4 = payload.get("ipv4")
    if not isinstance(ipv4, str) or not _IPV4_RE.fullmatch(ipv4):
        raise RuntimeError("MadWars endpoint returned invalid IPv4 address")
    try:
        parsed = str(ipaddress.IPv4Address(ipv4))
    except ValueError:
        raise RuntimeError("MadWars endpoint returned invalid IPv4 address") from None
    if parsed != ipv4 or is_dropped_realm_host(parsed):
        raise RuntimeError("MadWars endpoint returned non-canonical IPv4 address")
    return parsed
