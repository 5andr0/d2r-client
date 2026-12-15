"""The d2/ multi-repository layout: settings, sibling repositories and source revisions.

Shared by the release tooling of d2r-client (scripts/release_gate.py, scripts/package_playtest.py, tools/ci).
Standard library only, loaded by path (`importlib`), so the callers keep running under `python -I`.

The layout root holds d2r-client and its siblings. Override it with `D2R_LAYOUT_ROOT`.

Settings (each: command-line flag of the tool > environment variable > settings file > default):

    release_gate_dir    D2R_RELEASE_GATE_DIR    %LOCALAPPDATA%/d2r-client/release-gate
    playtest_share      D2R_PLAYTEST_SHARE      {layout_root}/dist  (package output folder)
    scratch_root        D2R_SCRATCH_ROOT        {playtest_share}    (a served folder that must not hold temp files)
    gpu_run             D2R_GPU_RUN_PY          host GPU runner script (required for GPU legs; no default)
    build_slots         D2R_BUILD_SLOTS_PY      optional host build slot wrapper (empty: build directly)
    target_dir          D2R_TARGET_DIR          {layout_root}/target
    companions          D2R_COMPANIONS          {layout_root}/companions
    gate_profile        D2R_GATE_PROFILE        release gate account profile

Settings file: `D2_SETTINGS`, else `<layout root>/d2.settings.json` (local, in no repository, like
`d2/.cargo/config.toml`): a JSON object of strings. Keys this module does not know belong to other tools.
`{name}` refers to another setting, to another key of the settings file or to `layout_root`.
"""
from __future__ import annotations

import json
import os
import re
import subprocess
import tomllib
from pathlib import Path

CLIENT = Path(__file__).resolve().parents[1]
# Our repositories, in dependency order. The forks live under forks/ (their own d2r branches).
REPOS = ("d2r-engine", "d2-proto", "d2r-client", "d2r-es", "d2-server", "d2r-wiki-internal", "dxbc-shader-translator",
         "casc-reader-rs")
# Casc-reader-rs (public, MIT) is the installed CASC storage reader. d2r-engine pins it by git
# rev; d2r-client builds the sibling checkout ../casc-reader-rs (committed .cargo/config.toml [patch]) at that pin.
CASC_READER_REPO = "casc-reader-rs"
CODE_REPOS = ("d2r-engine", "d2-proto", "d2r-client", "d2r-es", "d2-server", CASC_READER_REPO)
# The public GPL source of the shipped dxbc-shader-translator.exe (tools/translator_source.py). d2r-client pins it in
# translator-source.toml, not in Cargo.toml: the translator is a separate program, built in its own workspace.
TRANSLATOR_REPO = "dxbc-shader-translator"
TRANSLATOR_PIN = "translator-source.toml"
# The translator program. Builds before the rename (2026-12-14) named it d2r-shader-translator.exe; tools that stage an
# older job's client next to a translator use the name that client starts (translator_exe_for).
TRANSLATOR_EXE = "dxbc-shader-translator.exe"
OLD_TRANSLATOR_EXE = "d2r-shader-translator.exe"


def translator_exe_for(client_exe: Path) -> str:
    """The translator file name a client program starts next to itself: the old name when the client embeds it."""
    return OLD_TRANSLATOR_EXE if b"d2r-shader-translator" in client_exe.read_bytes() else TRANSLATOR_EXE


FORKS = ("wgpu", "iridia", "primase-naga", "rusty_alloc")
OWNER = "5andr0"
GITHUB_HTTPS = f"https://github.com/{OWNER}/"
# What each code repository builds against (manifest pins; d2r-client pins d2-proto once it uses it).
CONSUMES = {
    "d2r-client": ("d2r-engine", "d2-proto", CASC_READER_REPO),
    "d2r-es": ("d2r-engine", "d2-proto", CASC_READER_REPO),
    "d2-server": ("d2-proto",),
    "d2r-engine": ("d2-proto", CASC_READER_REPO),
    "d2-proto": (),
    CASC_READER_REPO: (),
}

LOCAL_APP_DATA = Path(os.environ.get("LOCALAPPDATA") or Path.home() / "AppData/Local")
DEFAULTS = {
    "release_gate_dir": (LOCAL_APP_DATA / "d2r-client/release-gate").as_posix(),
    "playtest_share": "{layout_root}/dist",
    "scratch_root": "{playtest_share}",
    "gpu_run": "",
    "build_slots": "",
    "target_dir": "{layout_root}/target",
    "companions": "{layout_root}/companions",
    "gate_profile": (Path.home() / ".config/d2r-client/gate-profile.txt").as_posix(),
}
ENV = {
    "release_gate_dir": "D2R_RELEASE_GATE_DIR",
    "playtest_share": "D2R_PLAYTEST_SHARE",
    "scratch_root": "D2R_SCRATCH_ROOT",
    "gpu_run": "D2R_GPU_RUN_PY",
    "build_slots": "D2R_BUILD_SLOTS_PY",
    "target_dir": "D2R_TARGET_DIR",
    "companions": "D2R_COMPANIONS",
    "gate_profile": "D2R_GATE_PROFILE",
}


def layout_root() -> Path:
    env = os.environ.get("D2R_LAYOUT_ROOT")
    return Path(env) if env else CLIENT.parent


def settings_file(root: Path | None = None) -> Path:
    env = os.environ.get("D2_SETTINGS")
    return Path(env) if env else (root or layout_root()) / "d2.settings.json"


def _file_settings(root: Path | None = None) -> dict:
    p = settings_file(root)
    try:
        data = json.loads(p.read_text(encoding="utf-8"))
    except FileNotFoundError:
        return {}
    except (OSError, ValueError):
        raise SystemExit("d2layout: cannot read settings as UTF-8 JSON (D2_SETTINGS or d2.settings.json)") from None
    if not isinstance(data, dict):
        raise SystemExit("d2layout: settings must be a JSON object")
    return data


def setting(name: str, root: Path | None = None, _depth: int = 0) -> str:
    """The value of a setting (environment > settings file > default), with `{other}` references expanded."""
    if name == "layout_root":
        return (root or layout_root()).as_posix()
    if name not in DEFAULTS:
        # A reference may name another key of the settings file (one this module does not use itself).
        raw = _file_settings(root).get(name) if _depth else None
        if raw is None:
            if _depth:
                raise SystemExit("d2layout: unknown setting reference")
            raise KeyError(name)
    else:
        raw = os.environ.get(ENV[name]) or _file_settings(root).get(name) or DEFAULTS[name]
    if not isinstance(raw, str):
        raise SystemExit(f"d2layout: {name} must be a string")
    if _depth > 8:
        raise SystemExit(f"d2layout: settings reference loop at {name}")
    return re.sub(r"\{([a-z_]+)\}", lambda m: setting(m[1], root, _depth + 1), str(raw))


def path(name: str, root: Path | None = None) -> Path:
    return Path(setting(name, root))


def all_settings(root: Path | None = None) -> dict[str, str]:
    return {"layout_root": setting("layout_root", root), **{k: setting(k, root) for k in DEFAULTS}}


# ----------------------------------------------------------------------------------------------------------------
# git
# ----------------------------------------------------------------------------------------------------------------
def git(repo: Path, *args: str, check: bool = True) -> str:
    r = subprocess.run(["git", "-C", str(repo), *args], capture_output=True, text=True, encoding="utf-8", errors="replace")
    if check and r.returncode:
        raise RuntimeError(f"git -C {repo} {' '.join(args)}: {r.stderr.strip()}")
    return r.stdout.strip()


def is_repo(p: Path) -> bool:
    return (p / ".git").exists()


def head(repo: Path) -> str | None:
    return git(repo, "rev-parse", "HEAD", check=False) or None if is_repo(repo) else None


def dirty(repo: Path) -> list[str]:
    """Tracked changes (untracked files do not change a build of the commit)."""
    out = git(repo, "status", "--porcelain", "--untracked-files=no", check=False)
    return [line for line in out.splitlines() if line.strip()]


def present(root: Path | None = None) -> dict[str, Path]:
    root = root or layout_root()
    return {name: root / name for name in REPOS if is_repo(root / name)}


# ----------------------------------------------------------------------------------------------------------------
# pins
# ----------------------------------------------------------------------------------------------------------------
GIT_URL_RE = re.compile(r"^(?:https://github\.com/|git@github(?:-[A-Za-z0-9_]+)?:|ssh://git@github\.com/)"
                        + re.escape(OWNER) + r"/([A-Za-z0-9_.-]+?)(?:\.git)?/?$")
LOCK_SOURCE_RE = re.compile(r"^git\+https://github\.com/" + re.escape(OWNER) + r"/([A-Za-z0-9_.-]+?)(?:\.git)?(?:\?[^#]*)?#([0-9a-f]{40})$")


def _dep_tables(doc: dict):
    for t in ("dependencies", "dev-dependencies", "build-dependencies"):
        yield t, doc.get(t) or {}
    for target, tdoc in (doc.get("target") or {}).items():
        for t in ("dependencies", "dev-dependencies", "build-dependencies"):
            yield f"target.{target}.{t}", (tdoc or {}).get(t) or {}
    ws = doc.get("workspace") or {}
    yield "workspace.dependencies", ws.get("dependencies") or {}


def manifest_pins(text: str) -> dict[str, dict[str, str]]:
    """{repo: {crate: rev}} for every git dependency on one of our repositories (`git = ...5andr0/<repo>`)."""
    doc = tomllib.loads(text)
    out: dict[str, dict[str, str]] = {}
    for _table, deps in _dep_tables(doc):
        for key, spec in deps.items():
            if not isinstance(spec, dict) or "git" not in spec:
                continue
            m = GIT_URL_RE.match(spec["git"])
            if not m or m[1] not in CODE_REPOS:
                continue
            rev = spec.get("rev") or spec.get("tag") or spec.get("branch") or "HEAD"
            out.setdefault(m[1], {})[spec.get("package", key)] = rev
    return out


def tracked_files(repo: Path, name: str, rev: str | None = None) -> list[str]:
    """Repository-relative paths of the tracked files called `name` (the index, or `rev`'s tree), the root one
    first. A consumer pins our repositories in every member manifest (d2r-client: the root package,
    crates/d2r-bestiary-view and tools/d2r-realm), not only in its root Cargo.toml."""
    listing = git(repo, "ls-tree", "-r", "--name-only", rev) if rev else git(repo, "ls-files")
    found = [f for f in listing.splitlines() if f == name or f.endswith("/" + name)]
    return sorted(found, key=lambda f: (f.count("/"), f))


def repo_pins(repo: Path, rev: str | None = None) -> dict[str, str]:
    """{our repository: pinned rev} from a checkout's Cargo.toml (working tree, or `rev`'s blob).
    Raises when one repository is pinned at two revisions."""
    text = git(repo, "show", f"{rev}:Cargo.toml") if rev else (repo / "Cargo.toml").read_text(encoding="utf-8")
    pins = {}
    for name, crates in manifest_pins(text).items():
        revs = sorted(set(crates.values()))
        if len(revs) != 1:
            raise ValueError(f"{repo.name}: {name} pinned at several revisions: {crates}")
        pins[name] = revs[0]
    return pins


SIBLING_PATH_RE = re.compile(r'path\s*=\s*"\.\./(' + "|".join(map(re.escape, CODE_REPOS)) + r')(?:/|")')


def translator_pin(repo: Path, rev: str | None = None) -> str | None:
    """The dxbc-shader-translator commit a client revision ships its translator from (translator-source.toml)."""
    if rev:
        text = git(repo, "show", f"{rev}:{TRANSLATOR_PIN}", check=False)
    else:
        f = repo / TRANSLATOR_PIN
        text = f.read_text(encoding="utf-8") if f.is_file() else ""
    if not text:
        return None
    pin = tomllib.loads(text).get("translator", {}).get("rev", "")
    if not re.fullmatch(r"[0-9a-f]{40}", pin):
        raise SystemExit(f"d2layout: {repo / TRANSLATOR_PIN}: [translator] rev must be a full commit id, got {pin!r}")
    return pin


def path_siblings(repo: Path, rev: str | None = None) -> set[str]:
    """Our repositories a checkout builds from its sibling folder (`path = "../<repo>/..."` in its Cargo.toml or
    committed .cargo/config.toml, the `[patch]` of the layout). The others it consumes come from their pins."""
    text = ""
    for f in ("Cargo.toml", ".cargo/config.toml"):
        try:
            text += "\n" + (git(repo, "show", f"{rev}:{f}") if rev else (repo / f).read_text(encoding="utf-8"))
        except (OSError, RuntimeError):
            pass
    text = "\n".join(line.split("#", 1)[0] for line in text.splitlines())
    return set(SIBLING_PATH_RE.findall(text)) - {repo.name}


def lock_git_sources(text: str) -> dict[str, str]:
    """{repository: commit} of every git package of ours (forks and repositories) in a Cargo.lock."""
    doc = tomllib.loads(text)
    out: dict[str, set[str]] = {}
    for pkg in doc.get("package", []):
        m = LOCK_SOURCE_RE.match(pkg.get("source", ""))
        if m:
            out.setdefault(m[1], set()).add(m[2])
    flat = {}
    for name, revs in out.items():
        if len(revs) != 1:
            raise ValueError(f"Cargo.lock: {name} resolved at several commits: {sorted(revs)}")
        flat[name] = revs.pop()
    return flat


def fork_pins(repo: Path, rev: str | None = None) -> dict[str, str]:
    """{fork: commit} from a checkout's Cargo.lock (only the 5andr0 git packages that are not our repositories)."""
    try:
        text = git(repo, "show", f"{rev}:Cargo.lock") if rev else (repo / "Cargo.lock").read_text(encoding="utf-8")
    except (OSError, RuntimeError):
        return {}
    return {k: v for k, v in sorted(lock_git_sources(text).items()) if k not in REPOS}


# ----------------------------------------------------------------------------------------------------------------
# source revisions of a build
# ----------------------------------------------------------------------------------------------------------------
def sources(primary: str = "d2r-client", root: Path | None = None) -> dict:
    """The revisions a build of `primary` in this layout is made of.

    {"primary": name, "repos": {name: {"head": sha, "dirty": bool, "pin": rev|None, "pin_matches": bool|None}},
     "forks": {fork: sha}, "problems": [text]}
    The sibling checkouts are what the committed `[patch]` builds against, so a consumed repository whose HEAD is
    not its pin (or a dirty tree) is a problem the release tools refuse on.
    """
    root = root or layout_root()
    prim = root / primary
    if not is_repo(prim):
        raise SystemExit(f"d2layout: {prim} is not a checkout")
    pins = repo_pins(prim)
    patched = path_siblings(prim)
    # A repository the primary consumes only through a patched sibling (casc-reader-rs, pinned by d2r-engine) has the
    # sibling's pin; the primary's own pin wins.
    for sib in sorted(patched):
        if is_repo(root / sib):
            for name, rev in repo_pins(root / sib).items():
                pins.setdefault(name, rev)
    repos = {primary: {"head": head(prim), "dirty": bool(dirty(prim)), "pin": None, "pin_matches": None}}
    problems = [f"{primary} has tracked changes"] if repos[primary]["dirty"] else []
    for name in CONSUMES.get(primary, ()):
        pin = pins.get(name)
        if pin is None:
            continue  # not consumed (yet)
        sib = root / name
        if name not in patched:
            # Cargo fetches it at the pin (no path patch): the sibling checkout, if any, is not a build input.
            full_pin = (git(sib, "rev-parse", "--verify", "-q", pin + "^{commit}", check=False) if is_repo(sib) else "") or pin
            repos[name] = {"head": full_pin, "dirty": False, "pin": full_pin, "pin_matches": True, "via": "git"}
            if not re.fullmatch(r"[0-9a-f]{40}", full_pin):
                problems.append(f"{primary} pins {name} at {pin!r}, not a full commit (fetch {name} or pin a full SHA)")
            continue
        if not is_repo(sib):
            problems.append(f"{name} is pinned at {pin[:12]} but {sib} is missing")
            repos[name] = {"head": None, "dirty": False, "pin": pin, "pin_matches": False}
            continue
        h = head(sib)
        full_pin = git(sib, "rev-parse", "--verify", "-q", pin + "^{commit}", check=False) or pin
        entry = {"head": h, "dirty": bool(dirty(sib)), "pin": full_pin, "pin_matches": h == full_pin}
        if not entry["pin_matches"]:
            changed = build_relevant_changes(sib, full_pin, h)
            entry["pin_equivalent"] = changed == []
            if changed is None:
                problems.append(f"{name} HEAD {str(h)[:12]} is not the pinned {full_pin[:12]} of {primary} "
                                f"(the pin is not in {sib}: fetch it)")
            elif changed:
                problems.append(f"{name} HEAD {str(h)[:12]} is not the pinned {full_pin[:12]} of {primary}; "
                                f"build inputs differ: {', '.join(changed[:6])}{' ...' if len(changed) > 6 else ''}")
        repos[name] = entry
        if entry["dirty"]:
            problems.append(f"{name} has tracked changes")
    tpin = translator_pin(prim) if primary == "d2r-client" else None
    if tpin:
        # The release builds (CI, release_gate.py) build the translator from this checkout at the pin.
        sib = root / TRANSLATOR_REPO
        if not is_repo(sib):
            problems.append(f"{TRANSLATOR_REPO} is pinned at {tpin[:12]} ({TRANSLATOR_PIN}) but {sib} is missing")
            repos[TRANSLATOR_REPO] = {"head": tpin, "dirty": False, "pin": tpin, "pin_matches": False, "via": "translator-pin"}
        else:
            h = head(sib)
            entry = {"head": h, "dirty": bool(dirty(sib)), "pin": tpin, "pin_matches": h == tpin, "via": "translator-pin"}
            if h != tpin:
                problems.append(f"{TRANSLATOR_REPO} HEAD {str(h)[:12]} is not the pinned {tpin[:12]} ({TRANSLATOR_PIN})")
            if entry["dirty"]:
                problems.append(f"{TRANSLATOR_REPO} has tracked changes")
            repos[TRANSLATOR_REPO] = entry
    forks, by_repo = {}, {}
    for name in repos:
        # A repository Cargo fetches at its pin resolves through the primary's Cargo.lock, not its own.
        by_repo[name] = fork_pins(root / name) if is_repo(root / name) and repos[name].get("via") != "git" else {}
    for name, fp in by_repo.items():
        for fork, sha in fp.items():
            if forks.get(fork, sha) != sha:
                problems.append(f"fork {fork} resolves to {forks[fork][:12]} and {sha[:12]} ({name}) in one build")
            forks.setdefault(fork, sha)
    return {"primary": primary, "repos": repos, "forks": dict(sorted(forks.items())), "forks_by_repo": by_repo,
            "problems": problems}


# A consumer builds a sibling's crates with its own cwd, so Cargo never reads the sibling's .cargo/; documentation
# and repository metadata do not reach a binary either.
NOT_BUILD_INPUT_RE = re.compile(r"(?:^|/)(?:[^/]*\.md|LICENSE[^/]*|\.gitignore|\.gitattributes)$|^(?:docs|\.cargo)/")


def build_relevant_changes(repo: Path, a: str, b: str) -> list[str] | None:
    """Files that differ between two commits and can change a consumer's build (None: a commit is missing)."""
    r = subprocess.run(["git", "-C", str(repo), "diff", "--name-only", a, b], capture_output=True, text=True)
    if r.returncode:
        return None
    return [f for f in r.stdout.split() if not NOT_BUILD_INPUT_RE.search(f)]


def manifest_lines(src: dict) -> list[str]:
    """`source <name> <sha>` lines for d2r-realm.manifest (the primary's own line is `revision`)."""
    lines = [f"source {name} {e['head']}" for name, e in src["repos"].items() if name != src["primary"] and e.get("head")]
    lines += [f"source fork/{name} {sha}" for name, sha in src["forks"].items()]
    return lines


def flat(src: dict) -> dict[str, str]:
    """{name: sha} of every source (repositories by name, forks as fork/<name>)."""
    out = {name: e["head"] for name, e in src["repos"].items() if e.get("head")}
    out |= {f"fork/{k}": v for k, v in src["forks"].items()}
    return out

