"""d2-server.exe for the playtest packages (tcpip-package): the server root's canonical VPS build, its licences and
its revisions, as one verified stage next to the client build.

    python -I scripts/package_server.py fetch --out DIR [--rev SHA] [--vps HOST] [--server-root PATH]
    python3 -I scripts/package_server.py collect --out DIR [--server-root DIR] [--work DIR] [--cargo CMD] [--rev SHA]
    python -I scripts/package_server.py verify DIR [--rev SHA]

Every playtest ZIP includes the latest build of d2-server.exe beside d2r-client.exe, where the
client's TCP/IP game looks for it (`realm_ui::tcpip::Flags::config`: `d2-server.exe` beside the client). The server
root builds it on the VPS with `~/srvroot/release-win.sh [rev]` (default main of `~/srvroot/git/d2-server.git`; one run
at a time), which writes `~/srvroot/out/release/d2-server.exe`, the same bytes as `d2-server-<short sha>.exe`, and
`REVISION` ("<full sha> <UTC time>").

`collect` runs on the build host (Cargo and the crate sources are there). It reads that release folder, refuses it when
REVISION is malformed, names another revision than `--rev`, has no `d2-server-<short>.exe` of its revision or that copy
differs from `d2-server.exe` (a run in progress or a stale folder), or when REVISION changed while it read. It checks out
the revision and the d2-proto and casc-reader-rs revisions its Cargo.toml pins (the release script builds with those
siblings) in `--work` from the server root's mirrors, reads `cargo metadata` of package d2-server for the Windows
target and writes the stage:

    d2-server.exe                       the release build (bytes of the release folder)
    REVISION                            the release folder's REVISION, verbatim
    server-stage.json                   schema, revision, build time, exe size and sha256, sources, every file's sha256
    licenses/d2-server/README.txt       what d2-server.exe is, its licence, revisions and where its source is
    licenses/d2-server/LICENSE.txt      d2-server's LICENSE (AGPL-3.0-or-later) at the revision
    licenses/d2-server/notices/<repo>/  the root notices (NOTICE.md) of d2-server, d2-proto and casc-reader-rs
    licenses/d2-server/crates.txt       the crates of d2-server.exe (cargo metadata, normal edges)
    licenses/d2-server/crate-licences.txt  the licence texts of its third-party crates
    licenses/d2-server/standard-licences/  standard texts for crates without a licence file
    licenses/d2-server/MPL-2.0-SOURCE.txt  where the source of an MPL-2.0 crate is (only when one is linked)

Fail-closed like package_licences.py: a third-party GPL, AGPL or LGPL crate, a crate without a licence file whose
licence has no standard text, or an MPL-2.0 crate from a modified source stops the stage.

`fetch` runs on the Windows host: it copies this script, package_licences.py and licence-texts/ to the build host
(`~/d2/server-stage/tool`), runs `collect` there under a lock and downloads the stage into `--out` (replacing it), then
runs `verify`: the transferred exe's sha256 must be the one the build host recorded. `verify` (also the packager's
check, `scripts/package_playtest.py --server-stage`, default `<target-dir>/../d2-server-stage`) refuses a stage without
d2-server.exe, with an exe whose sha256 is not the stage's, with a REVISION that is not the stage's revision, another
revision than `--rev`, or a changed, missing or extra licence file.

The packager writes the revisions into d2r-realm.manifest (`server-sha256 <sha256>`, `source d2-server <sha>`,
`source d2-server/d2-proto <sha>`, `source d2-server/casc-reader-rs <sha>`): the launcher verifies the server's
digest and prints and logs the lines like the client's sources. BUILD.json and the sidecar record the stage.

Standard library only (Python 3.11+). Tests: python -I scripts/test_package_server.py
"""
from __future__ import annotations

import argparse
import hashlib
import importlib.util
import io
import json
import os
import re
import shlex
import shutil
import subprocess
import sys
import tarfile
import tomllib
from pathlib import Path

HERE = Path(__file__).resolve().parent
SCHEMA = "d2-server-stage/1"
EXE = "d2-server.exe"
REVISION = "REVISION"
STAGE_JSON = "server-stage.json"
LICENCE_DIR = "licenses/d2-server"
SERVER_REPO = "d2-server"
# The repositories d2-server's Cargo.toml pins by git and its committed .cargo/config.toml patches to siblings
# (release-win.sh checks them out at those pins). d2-proto is this project's; casc-reader-rs is the public MIT reader.
PINNED = ("d2-proto", "casc-reader-rs")
OWN = (SERVER_REPO, "d2-proto")
SOURCE_URL = "https://github.com/5andr0/"
REMOTE_BASE = "d2/server-stage"  # relative to the build host's home
REVISION_RE = re.compile(r"([0-9a-f]{40}) (\S+)")


def _load(name: str, path: Path):
    if name in sys.modules:
        return sys.modules[name]
    spec = importlib.util.spec_from_file_location(name, path)
    mod = importlib.util.module_from_spec(spec)
    sys.modules[name] = mod  # dataclasses look their module up
    spec.loader.exec_module(mod)
    return mod


PL = _load("package_licences", HERE / "package_licences.py")


class StageError(SystemExit):
    """A refused release folder or stage (the message names why)."""

    def __init__(self, message: str):
        super().__init__(f"package_server: {message}")


def sha(b: bytes) -> str:
    return hashlib.sha256(b).hexdigest()


def parse_revision(text: str) -> tuple[str, str]:
    """REVISION of release-win.sh: `<40 hex> <UTC time>` on one line."""
    m = REVISION_RE.fullmatch(text.strip())
    if not m:
        raise StageError(f"REVISION is not '<full sha> <UTC time>': {text.strip()[:120]!r}")
    return m.group(1), m.group(2)


def wants(rev: str, want: str | None) -> bool:
    """Whether revision `rev` is `want` (a full sha or a prefix of 7 or more hex digits); no `want` takes any."""
    return want is None or (len(want) >= 7 and rev.startswith(want.lower()))


# ---------------------------------------------------------------------------------------------------------------------
# The release folder (build host)
# ---------------------------------------------------------------------------------------------------------------------

def read_release(rel: Path, want: str | None = None) -> dict:
    """The release folder of release-win.sh: REVISION, d2-server.exe and its `d2-server-<short>.exe` copy, read
    consistently. Returns {revision, built_utc, revision_text, exe, copy}."""
    rf = rel / REVISION
    if not rf.is_file():
        raise StageError(f"{rf} is missing: run ~/srvroot/release-win.sh on the build host")
    before = rf.read_bytes()
    rev, utc = parse_revision(before.decode("utf-8", "replace"))
    if not wants(rev, want):
        raise StageError(f"the release build in {rel} is d2-server {rev}, not {want}: run ~/srvroot/release-win.sh {want} "
                         "first (one run at a time)")
    exe_path = rel / EXE
    if not exe_path.is_file():
        raise StageError(f"{exe_path} is missing although REVISION names {rev}")
    copies = sorted(p for p in rel.glob("d2-server-*.exe")
                    if len(p.stem) - len("d2-server-") >= 7 and rev.startswith(p.stem[len("d2-server-"):]))
    if not copies:
        raise StageError(f"no d2-server-<short>.exe of REVISION {rev[:12]} in {rel}: a release run is in progress or "
                         "the folder is stale; rerun release-win.sh")
    exe = exe_path.read_bytes()
    copy = copies[-1].read_bytes()
    if sha(copy) != sha(exe):
        raise StageError(f"{EXE} (sha256 {sha(exe)[:16]}) is not {copies[-1].name} (sha256 {sha(copy)[:16]}) of REVISION "
                         f"{rev[:12]}: a release run is in progress or the folder is mixed; rerun release-win.sh")
    if rf.read_bytes() != before:
        raise StageError(f"{rf} changed while it was read (a release run finished meanwhile); collect again")
    return {"revision": rev, "built_utc": utc, "revision_text": before, "exe": exe, "copy": copies[-1].name}


def cargo_pins(manifest: str) -> dict[str, str]:
    """The commit d2-server's Cargo.toml pins of each PINNED repository (every `rev =` of a repository must agree)."""
    doc = tomllib.loads(manifest)
    tables = [doc.get("workspace", {}).get("dependencies", {}), doc.get("dependencies", {})]
    pins: dict[str, set[str]] = {r: set() for r in PINNED}
    for spec in (s for t in tables for s in t.values()):
        if isinstance(spec, dict) and spec.get("git"):
            url = spec["git"].removesuffix(".git").rstrip("/")
            for repo in PINNED:
                if url == SOURCE_URL + repo and spec.get("rev"):
                    pins[repo].add(spec["rev"])
    out = {}
    for repo, revs in pins.items():
        if len(revs) != 1 or not re.fullmatch(r"[0-9a-f]{40}", next(iter(revs))):
            raise StageError(f"d2-server's Cargo.toml pins {repo} {sorted(revs) or 'nowhere'}; want one full commit")
        out[repo] = next(iter(revs))
    return out


def git(d: Path, *args: str) -> str:
    r = subprocess.run(["git", "-C", str(d), *args], capture_output=True, text=True)
    if r.returncode:
        raise StageError(f"git {' '.join(args)} in {d} failed: {r.stderr.strip()}")
    return r.stdout.strip()


def checkout(mirror: Path, d: Path, rev: str):
    """`d` at commit `rev` (detached, clean) from the bare `mirror`."""
    if not (d / ".git").exists():
        d.parent.mkdir(parents=True, exist_ok=True)
        git(d.parent, "clone", "-q", "--no-checkout", str(mirror), d.name)
    git(d, "fetch", "-q", "origin", "+refs/heads/*:refs/remotes/origin/*")
    git(d, "checkout", "-q", "--force", "--detach", rev)
    if git(d, "rev-parse", "HEAD") != rev or git(d, "status", "--porcelain", "--untracked-files=no"):
        raise StageError(f"{d} is not a clean checkout of {rev}")


# ---------------------------------------------------------------------------------------------------------------------
# Licences
# ---------------------------------------------------------------------------------------------------------------------

class ServerTree(PL.Tree):
    """The d2-server checkout and its patched siblings. d2-server and d2-proto are this project's crates; casc-reader-rs
    (patched by path, like in the client) is a third-party crate with its own MIT licence file."""

    def __init__(self, root: Path):
        self.root = root.resolve()
        self.repos = {r: self.root / r for r in OWN if (self.root / r).is_dir()}
        self.all = {r: self.root / r for r in (SERVER_REPO, *PINNED) if (self.root / r).is_dir()}


def licences(tree: ServerTree, meta: dict, record: dict) -> dict[str, bytes]:
    """The licences/d2-server/ files of d2-server.exe from `cargo metadata` of the d2-server workspace."""
    ws = tree.repos[SERVER_REPO]
    prog = PL.Program(EXE, SERVER_REPO, SERVER_REPO, ())
    st = PL.Stage()
    problems = []
    clarify = PL.clarify_rules(ws)
    checks = PL.lock_checksums(ws)
    pkgs = PL.closure(meta, SERVER_REPO)
    rows, blocks, standard_used, mpl = [], [], set(), []
    for p in pkgs:
        lic, clarified = PL.licence_of(p, clarify)
        kind = tree.kind(p)
        try:
            ids = PL.spdx_ids(PL.spdx_parse(lic)) if lic else []
        except ValueError as e:
            problems.append(str(e))
            ids = []
        if kind == "third-party" and any(PL.is_copyleft(i) for i in ids):
            problems.append(f"{EXE} links {p['name']} {p['version']} ({lic}): no GPL, AGPL or LGPL third-party crate "
                            "(the MIT goal)")
        if kind == "own":
            for i in ids:
                b = PL.base_id(i)
                if b != "AGPL-3.0":
                    if b in PL.STANDARD:
                        standard_used.add(b)
                    else:
                        problems.append(f"own crate {p['name']} names {i} without a standard text in {PL.TEXTS}")
        rows.append({"name": p["name"], "version": p["version"], "licence": lic or "(none declared)",
                     "clarified": clarified, "kind": kind, "source": source_label(tree, p),
                     "repository": p.get("repository") or "-", "proc_macro": PL.is_proc_macro(p)})
        if kind == "own":
            continue
        if any(PL.base_id(i) == "MPL-2.0" for i in ids):
            if p.get("source") != PL.REGISTRY:
                problems.append(f"MPL-2.0 crate {p['name']} {p['version']} is not the unmodified crates.io source; "
                                "maintainer review needed")
            mpl.append((p, lic))
        files = PL.licence_files(p, tree)
        head = f"===== {p['name']} {p['version']}"
        if files:
            pdir = Path(p["manifest_path"]).parent.resolve()
            for f in files:
                try:
                    shown = f.relative_to(pdir).as_posix()
                except ValueError:
                    shown = "../" * len(pdir.relative_to(f.parent).parts) + f.name
                blocks.append(f"{head} : {shown} =====\n{PL.text(f).rstrip()}\n")
            continue
        need = PL.standard_texts(PL.spdx_parse(lic)) if lic else None
        if need is None:
            problems.append(f"{p['name']} {p['version']} ships no licence file and its licence {lic or '(none)'} has no "
                            f"standard text in {PL.TEXTS}")
            continue
        standard_used.update(need)
        blocks.append(f"{head} : standard licence text, the crate ships no licence file =====\n"
                      f"Declared licence (Cargo.toml): {lic}\n"
                      f"Standard text: {', '.join('standard-licences/' + PL.STANDARD[i] for i in need)}\n"
                      f"Authors (Cargo.toml): {', '.join(p.get('authors') or []) or '-'}\n"
                      f"Repository: {p.get('repository') or '-'}\n")
    st.add(f"{LICENCE_DIR}/crates.txt", PL.crate_list(prog, rows, meta).replace("../LICENSE.txt", "LICENSE.txt")
           .replace("../crate-licences.txt", "crate-licences.txt").replace("../standard-licences/", "standard-licences/"))
    st.add(f"{LICENCE_DIR}/crate-licences.txt",
           "Licence texts of the third-party Rust crates linked into d2-server.exe (crates.txt lists them). Each crate\n"
           "is used under its own licence; for a crate under a choice of licences (\"MIT OR Apache-2.0\") every text it\n"
           "ships is reproduced.\n\n" + "\n".join(blocks))
    if mpl:
        standard_used.add("MPL-2.0")
        st.add(f"{LICENCE_DIR}/MPL-2.0-SOURCE.txt",
               "d2-server.exe statically links the crates below, which are Covered Software under the Mozilla Public\n"
               "License, version 2.0 (standard-licences/MPL-2.0.txt), unmodified as published on crates.io. As MPL-2.0\n"
               "section 3.2(a) requires, their Source Code Form is available from these locations at no charge:\n\n"
               + "".join(f"{p['name']} {p['version']} ({lic})\n  https://crates.io/crates/{p['name']}/{p['version']}\n"
                         f"  archive sha256 {checks.get((p['name'], p['version']), '?')}\n" for p, lic in mpl))
    for repo, d in sorted(tree.all.items()):
        for f in sorted(d.iterdir()):
            if f.is_file() and PL.ROOT_NOTICE_RE.match(f.name) and git(d, "ls-files", "--", f.name):
                st.add(f"{LICENCE_DIR}/notices/{repo}/{f.name}", PL.text(f))
    for i in sorted(standard_used):
        st.add(f"{LICENCE_DIR}/standard-licences/{PL.STANDARD[i]}", PL.text(PL.TEXTS / PL.STANDARD[i]))
    project = next((p.get("license") for p in pkgs if p["name"] == SERVER_REPO), None) or "?"
    st.add(f"{LICENCE_DIR}/LICENSE.txt", PL.text(ws / "LICENSE"))
    st.add(f"{LICENCE_DIR}/README.txt", readme(record, project, bool(mpl)))
    if problems:
        raise StageError("licences refused:\n  " + "\n  ".join(problems))
    return st.files


def source_label(tree: ServerTree, p: dict) -> str:
    """Where the crate's source of this build comes from; the patched siblings by repository and revision."""
    if p.get("source") is None:
        mp = Path(p["manifest_path"]).resolve()
        for repo, d in tree.all.items():
            if mp == d.resolve() or d.resolve() in mp.parents:
                rel = mp.parent.relative_to(d.resolve()).as_posix()
                return f"{repo} {rel}"
    return tree.source_label(p)


def readme(record: dict, project: str, mpl: bool) -> str:
    src = record["sources"]
    return (
        "d2-server.exe\n\n"
        f"The local Diablo II 1.14d game server that d2r-client.exe starts for a hosted TCP/IP game (Play-1.14d-TCPIP.cmd or\n"
        f"Play.cmd --tcpip). It is this project's program, licensed under {project} (LICENSE.txt), built by the server\n"
        "root's canonical Windows build (release-win.sh) from these revisions:\n"
        f"  d2-server {src[SERVER_REPO]}  ({SOURCE_URL}{SERVER_REPO})\n"
        + "".join(f"  {r} {src[r]}  ({SOURCE_URL}{r}, pinned by d2-server's Cargo.toml)\n" for r in PINNED)
        + f"Built {record['built_utc']}; SHA-256 {record['exe']['sha256']} ({record['exe']['bytes']} bytes).\n\n"
        "It statically links the Rust crates listed in crates.txt; each crate is used under its own licence\n"
        "(crate-licences.txt, standard-licences/). The sources it ports and their notices: notices/<repository>/.\n"
        + ("MPL-2.0 crates (unmodified) and where their source is: MPL-2.0-SOURCE.txt.\n" if mpl else "")
        + "\nGame data: none of Blizzard's files are part of this package. The server reads them at run time from your own\n"
        "Diablo II: Resurrected installation. Diablo and Blizzard Entertainment are trademarks of Blizzard\n"
        "Entertainment, Inc. This project is not affiliated with or endorsed by Blizzard Entertainment.\n")


# ---------------------------------------------------------------------------------------------------------------------
# The stage
# ---------------------------------------------------------------------------------------------------------------------

def write_stage(out: Path, release: dict, sources: dict[str, str], files: dict[str, bytes], crates: int) -> dict:
    """Writes the stage into `out` (its previous stage files are replaced) and returns its manifest."""
    if out.exists():
        for name in (EXE, REVISION, STAGE_JSON):
            (out / name).unlink(missing_ok=True)
        shutil.rmtree(out / "licenses", ignore_errors=True)
    out.mkdir(parents=True, exist_ok=True)
    (out / EXE).write_bytes(release["exe"])
    (out / REVISION).write_bytes(release["revision_text"])
    for k, v in files.items():
        p = out / k
        p.parent.mkdir(parents=True, exist_ok=True)
        p.write_bytes(v)
    manifest = {
        "schema": SCHEMA,
        "revision": release["revision"],
        "built_utc": release["built_utc"],
        "exe": {"name": EXE, "bytes": len(release["exe"]), "sha256": sha(release["exe"]), "release_copy": release["copy"]},
        "sources": sources,
        "crates": crates,
        "files": {k: sha(v) for k, v in sorted(files.items())},
    }
    (out / STAGE_JSON).write_text(json.dumps(manifest, indent=1, sort_keys=True) + "\n", encoding="utf-8")
    return manifest


def load_stage(stage: Path, want: str | None = None) -> tuple[dict, bytes, dict[str, bytes]]:
    """The stage's manifest, d2-server.exe and licence files; refuses an incomplete, changed or mismatched stage."""
    mf = stage / STAGE_JSON
    if not mf.is_file():
        raise StageError(f"no d2-server stage in {stage} ({STAGE_JSON} missing): fetch the server root's release build "
                         f"with `python -I scripts/package_server.py fetch --out {stage}`")
    manifest = json.loads(mf.read_text(encoding="utf-8"))
    if manifest.get("schema") != SCHEMA:
        raise StageError(f"{mf} has schema {manifest.get('schema')!r}, want {SCHEMA!r}")
    rev = manifest.get("revision", "")
    exe_path = stage / EXE
    if not exe_path.is_file():
        raise StageError(f"{exe_path} is missing: the package ships d2-server.exe (fetch the stage again)")
    rf = stage / REVISION
    if not rf.is_file():
        raise StageError(f"{rf} is missing (the release build's REVISION)")
    named, _utc = parse_revision(rf.read_text(encoding="utf-8", errors="replace"))
    if named != rev or manifest.get("sources", {}).get(SERVER_REPO) != rev:
        raise StageError(f"REVISION names d2-server {named[:12]} but the stage describes {rev[:12]}")
    exe = exe_path.read_bytes()
    want_sha = manifest.get("exe", {}).get("sha256")
    if sha(exe) != want_sha or len(exe) != manifest.get("exe", {}).get("bytes"):
        raise StageError(f"{exe_path} sha256 {sha(exe)} is not the release build of REVISION {rev[:12]} ({want_sha})")
    if not wants(rev, want):
        raise StageError(f"the stage holds d2-server {rev[:12]}, not the requested {want}")
    for r in PINNED:
        if not re.fullmatch(r"[0-9a-f]{40}", manifest.get("sources", {}).get(r) or ""):
            raise StageError(f"{mf} names no {r} revision")
    files = {}
    for k, want_file in manifest.get("files", {}).items():
        p = stage / k
        if not k.startswith(LICENCE_DIR + "/") or ".." in Path(k).parts or not p.is_file():
            raise StageError(f"stage file {k} is missing or outside {LICENCE_DIR}/")
        data = p.read_bytes()
        if sha(data) != want_file:
            raise StageError(f"stage file {k} changed (sha256 {sha(data)} != {want_file})")
        files[k] = data
    for need in ("LICENSE.txt", "README.txt", "crates.txt", "crate-licences.txt"):
        if f"{LICENCE_DIR}/{need}" not in files:
            raise StageError(f"the stage has no {LICENCE_DIR}/{need}")
    extra = sorted(f.relative_to(stage).as_posix() for f in (stage / "licenses").rglob("*")
                   if f.is_file() and f.relative_to(stage).as_posix() not in files)
    if extra:
        raise StageError(f"files in {stage} that {STAGE_JSON} does not list: {extra}")
    return manifest, exe, files


def manifest_lines(manifest: dict) -> list[str]:
    """d2r-realm.manifest lines of the server: its digest (the launcher verifies it) and its source revisions."""
    src = manifest["sources"]
    return [f"server-sha256 {manifest['exe']['sha256']}", f"source {SERVER_REPO} {src[SERVER_REPO]}",
            *(f"source {SERVER_REPO}/{r} {src[r]}" for r in PINNED)]


def build_record(stage: Path, manifest: dict) -> dict:
    """The BUILD.json / sidecar record of the shipped server."""
    return {"exe": EXE, "revision": manifest["revision"], "built_utc": manifest["built_utc"],
            "sha256": manifest["exe"]["sha256"], "bytes": manifest["exe"]["bytes"], "sources": manifest["sources"],
            "stage": str(stage), "stage_json_sha256": sha((stage / STAGE_JSON).read_bytes()),
            "licence_files": len(manifest["files"])}


# ---------------------------------------------------------------------------------------------------------------------
# Commands
# ---------------------------------------------------------------------------------------------------------------------

def metadata(cargo: list[str], ws: Path) -> dict:
    try:
        return PL.run_metadata(cargo, ws, ())
    except SystemExit:
        # the crate sources of this lock may not be in the cache yet
        r = subprocess.run([*cargo, "fetch", "--locked"], cwd=ws, capture_output=True, text=True)
        if r.returncode:
            raise StageError(f"cargo fetch --locked in {ws} failed:\n{r.stderr.strip()}")
        return PL.run_metadata(cargo, ws, ())


def collect(server_root: Path, work: Path, out: Path, cargo: list[str], want: str | None) -> dict:
    release = read_release(server_root / "out/release", want)
    rev = release["revision"]
    checkout(server_root / f"git/{SERVER_REPO}.git", work / SERVER_REPO, rev)
    pins = cargo_pins(PL.text(work / SERVER_REPO / "Cargo.toml"))
    for repo, pin in pins.items():
        checkout(server_root / f"git/{repo}.git", work / repo, pin)
    sources = {SERVER_REPO: rev, **pins}
    meta = metadata(cargo, work / SERVER_REPO)
    tree = ServerTree(work)
    record = {"sources": sources, "built_utc": release["built_utc"],
              "exe": {"sha256": sha(release["exe"]), "bytes": len(release["exe"])}}
    files = licences(tree, meta, record)
    again = read_release(server_root / "out/release", rev)
    if again["exe"] != release["exe"]:
        raise StageError("the release build changed while the stage was made; collect again")
    manifest = write_stage(out, release, sources, files, len(PL.closure(meta, SERVER_REPO)))
    print(f"package_server: d2-server {rev[:12]} built {release['built_utc']} sha256 {manifest['exe']['sha256']}; "
          f"{len(files)} licence files in {out}; sources {json.dumps(sources)}", file=sys.stderr)
    return manifest


def tool_tar() -> bytes:
    """This script, package_licences.py and licence-texts/ for the build host."""
    buf = io.BytesIO()
    with tarfile.open(fileobj=buf, mode="w") as t:
        for name in ("package_server.py", "package_licences.py"):
            t.add(HERE / name, arcname=name)
        for f in sorted((HERE / "licence-texts").iterdir()):
            t.add(f, arcname=f"licence-texts/{f.name}")
    return buf.getvalue()


def remote_command(server_root: str, want: str | None, remote_env: str = "") -> str:
    """The build host's shell command: collect under a lock, then the stage as a tar on stdout. `server_root` and
    `remote_env` (a shell script that sets up the toolchain, sourced first when given) are relative to the build
    host's home or absolute; they and `want` are plain tokens (no shell quoting needed)."""
    if not re.fullmatch(r"[A-Za-z0-9_./-]+", server_root):
        raise StageError("--server-root: use a plain path")
    if remote_env and not re.fullmatch(r"[A-Za-z0-9_./-]+", remote_env):
        raise StageError("--remote-env: use a plain path")
    if want is not None and not re.fullmatch(r"[0-9a-f]{7,40}", want):
        raise StageError("--rev: use a commit id (7 to 40 hex digits)")
    rev = f" --rev {want}" if want else ""
    setup = ""
    if remote_env:
        setup = f". \"{remote_env}\"; " if remote_env.startswith("/") else f". \"$HOME/{remote_env}\"; "
    return (f"set -e; {setup}B=\"$HOME/{REMOTE_BASE}\"; mkdir -p \"$B/tool\"; cd \"$B\"; "
            f"flock .lock sh -c 'tar -C tool -xf - && python3 -I tool/package_server.py collect --server-root {server_root} "
            f"--work work --out out --cargo \"cargo +1.99.1\"{rev} >&2 && tar -C out -cf - .'")


def fetch(out: Path, vps: str, server_root: str, want: str | None, remote_env: str = "") -> dict:
    if not vps or not re.fullmatch(r"(?:\w[\w.+-]*@)?\w[\w.-]*", vps):
        raise StageError("provide --vps or set D2_BUILD_HOST to an SSH host or user@host")
    r = subprocess.run(["ssh", vps, remote_command(server_root, want, remote_env)], input=tool_tar(), capture_output=True)
    if r.returncode:
        raise StageError(f"remote collection failed (exit {r.returncode})")
    tmp = out.with_name(out.name + ".part")
    shutil.rmtree(tmp, ignore_errors=True)
    tmp.mkdir(parents=True)
    with tarfile.open(fileobj=io.BytesIO(r.stdout)) as t:
        t.extractall(tmp, filter="data")
    manifest, _exe, _files = load_stage(tmp, want)
    shutil.rmtree(out, ignore_errors=True)
    tmp.replace(out)
    return manifest


def main(argv=None) -> int:
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    sub = ap.add_subparsers(dest="cmd", required=True)
    f = sub.add_parser("fetch", help="(host) collect on the build host, download and verify")
    f.add_argument("--out", type=Path, required=True, help="the stage folder (replaced), e.g. <target-dir>/../d2-server-stage")
    f.add_argument("--vps", default=os.environ.get("D2_BUILD_HOST", ""), help="SSH host (or set D2_BUILD_HOST)")
    f.add_argument("--remote-env", default=os.environ.get("D2_BUILD_HOST_ENV", ""),
                   help="toolchain setup script on the build host, relative to its home (or set D2_BUILD_HOST_ENV)")
    f.add_argument("--server-root", default="srvroot", help="the server root on the build host (relative to its home)")
    f.add_argument("--rev", help="require this d2-server revision (default: whatever the release build is)")
    c = sub.add_parser("collect", help="(build host) the stage of the release build")
    c.add_argument("--out", type=Path, required=True)
    c.add_argument("--server-root", type=Path, default=Path("srvroot"), help="relative to the home folder, or absolute")
    c.add_argument("--work", type=Path, required=True, help="checkouts of d2-server, d2-proto, casc-reader-rs")
    c.add_argument("--cargo", default="cargo")
    c.add_argument("--rev")
    v = sub.add_parser("verify")
    v.add_argument("stage", type=Path)
    v.add_argument("--rev")
    a = ap.parse_args(argv)
    if a.cmd == "collect":
        collect(Path.home() / a.server_root, a.work.resolve(), a.out.resolve(), shlex.split(a.cargo), a.rev)
        return 0
    if a.cmd == "fetch":
        manifest = fetch(a.out, a.vps, a.server_root, a.rev, a.remote_env)
    else:
        manifest, _exe, _files = load_stage(a.stage, a.rev)
    print(f"package_server: d2-server {manifest['revision']} built {manifest['built_utc']} sha256 {manifest['exe']['sha256']}"
          f" ({manifest['exe']['bytes']} bytes), {len(manifest['files'])} licence files ok")
    for line in manifest_lines(manifest):
        print(f"  {line}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
