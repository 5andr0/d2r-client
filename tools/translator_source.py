#!/usr/bin/env python3
"""translator_source: the public source of dxbc-shader-translator.exe.

    python tools/translator_source.py export --engine DIR --engine-rev REV --public DIR [--depinfo FILE]
    python tools/translator_source.py check [--engine DIR] [--engine-rev REV] [--public DIR] [--public-rev REV]
    python tools/translator_source.py audit --public DIR [--since REV] [--rules FILE]
    python tools/translator_source.py pin [--client DIR]
    python tools/translator_source.py match --engine-rev REV [--engine DIR] [--public DIR] [--ref REF]

The shipped translator is AGPL-3.0-or-later combined with third-party GPL-3.0-or-later crates (Section 13 of both
licences), so it is built from the public repository and revision pinned in d2r-client `translator-source.toml`. The
translator crates are developed in d2r-engine (crates/d2r-shader, crates/d2r-shader-client, crates/d2r-shader-iridia,
crates/dxbc-shader-translator, tools/iridia-terrain); the public repository carries the files of those packages that
the translator build compiles, exported from one engine revision:

- every exported file is the engine file byte for byte, except the package manifests (`Cargo.toml` of the five
  packages): their `license` line takes the public repository's licence (MIT for d2r-shader and d2r-shader-client,
  AGPL-3.0-or-later for the three translator packages) and `default` features are empty (the defaults name the
  renderer's in-process paths, which are not part of the public tree);
- `SOURCE.json` in the public repository records the engine revision, the git tree id of each package directory at
  that revision and the exported file list.

export   writes the exported files and SOURCE.json into the public checkout (its root files, README, NOTICES and
         licences stay as they are) and removes package files that left the export. The file list is the previous
         SOURCE.json list, or, with --depinfo, the engine paths of a translator build's dep-info file
         (`target/<triple>/<profile>/dxbc-shader-translator.d`) plus each package's Cargo.toml (and Cargo.lock and
         build.rs where present).
check    the divergence guard: the engine revision (default: d2r-client's d2r-engine pin) must have exactly the package
         trees recorded in the public revision's SOURCE.json (default: the translator-source.toml pin), every
         exported file must equal its transformed engine file, the public tree must hold no other package file, and
         the fork pins of the public workspace ([patch.crates-io]) and its rust-toolchain.toml channel must be the
         engine's. Exit 1 with the differences. Engine changes in these packages need a new export and a new public
         commit (then pin it). Packaging (scripts/package_playtest.py) fails on a divergence.
audit    checks HEAD plus trees, messages and identities of commits since --since (default: all reachable history).
         Requires an untracked UTF-8 TOML file (default: d2r-client/.workspace/translator-audit.toml) with just
         terms = ['example-host', 'Users/example-profile', '/home/example-account', 'example-handle', 'example-mail@']
         Supply actual private terms locally. Matching uses literal substrings, ignoring case and treating runs of
         slash or backslash as one separator. Commits must carry a noreply identity and rust-toolchain.toml must
         name an exact release (x.y.z). Exit 1 lists redacted findings. Always review the diff as well.
pin      prints the translator-source.toml pin.
match    prints the newest public commit on REF (default refs/remotes/origin/main: pushed commits only) that is the
         translator source of the engine revision; exit 1 when there is none (export, audit and push first).
         An engine pin bump moves translator-source.toml with it.

Standard library only. Audited content comes from git objects. Only audit reads the operator rules.
"""
from __future__ import annotations

import argparse
import json
import re
import subprocess
import sys
import tomllib
from pathlib import Path

HERE = Path(__file__).resolve().parent
SCHEMA = "dxbc-shader-translator-source/1"
DEFAULT_RULES = HERE.parent / ".workspace" / "translator-audit.toml"
PIN_FILE = "translator-source.toml"
# The engine packages of the translator closure and the licence line each manifest carries in the public repository.
PACKAGES = {
    "crates/d2r-shader": "license.workspace = true",
    "crates/d2r-shader-client": "license.workspace = true",
    "crates/d2r-shader-iridia": 'license = "AGPL-3.0-or-later"',
    "crates/dxbc-shader-translator": 'license = "AGPL-3.0-or-later"',
    "tools/iridia-terrain": 'license = "AGPL-3.0-or-later"',
}
# The forks the translator closure takes from the engine's [patch.crates-io] block.
FORK_CRATES = ("iridia", "iridia-dxbc", "iridia-ir", "naga", "naga-types", "primase-naga")


def git(repo: Path, *args: str, binary: bool = False, check: bool = True):
    r = subprocess.run(["git", "-C", str(repo), *args], capture_output=True)
    if check and r.returncode:
        raise SystemExit(f"translator_source: git {' '.join(args)} in {repo}: {r.stderr.decode(errors='replace').strip()}")
    if r.returncode:
        return None
    return r.stdout if binary else r.stdout.decode("utf-8").strip()


def blob(repo: Path, rev: str, path: str) -> bytes | None:
    return git(repo, "show", f"{rev}:{path}", binary=True, check=False)


def tree_id(repo: Path, rev: str, path: str) -> str | None:
    return git(repo, "rev-parse", "--verify", "-q", f"{rev}:{path}", check=False)


def ls_tree(repo: Path, rev: str, path: str) -> list[str]:
    out = git(repo, "ls-tree", "-r", "--name-only", rev, "--", path + "/", check=False) or ""
    return [l for l in out.splitlines() if l]


def package_of(path: str) -> str | None:
    return next((p for p in PACKAGES if path.startswith(p + "/")), None)


def transform(path: str, data: bytes) -> bytes:
    """The public form of an exported engine file (only the five package manifests change)."""
    pkg = package_of(path)
    if pkg is None or path != f"{pkg}/Cargo.toml":
        return data
    text = data.decode("utf-8")
    out, table, licence_done = [], None, False
    for line in text.splitlines(keepends=True):
        s = line.strip()
        if s.startswith("["):
            table = s
        if table == "[package]" and re.match(r"^license(\.workspace)?\s*=", s):
            if licence_done:
                raise SystemExit(f"translator_source: {path}: two license lines")
            eol = "\r\n" if line.endswith("\r\n") else "\n"
            line, licence_done = PACKAGES[pkg] + eol, True
        elif table == "[features]" and re.match(r"^default\s*=\s*\[[^\]]*\]\s*$", s):
            eol = "\r\n" if line.endswith("\r\n") else "\n"
            line = "default = []" + eol
        out.append(line)
    if not licence_done:
        raise SystemExit(f"translator_source: {path}: no license line in [package]")
    return "".join(out).encode("utf-8")


def depinfo_files(depinfo: Path) -> list[str]:
    """Engine-relative paths of the package files in a translator dep-info file."""
    text = depinfo.read_text(encoding="utf-8")
    deps = text.split(": ", 1)[1].split() if ": " in text else []
    out = set()
    for d in deps:
        m = re.search(r"/d2r-engine/(.+)$", d.replace("\\", "/"))
        if not m:
            continue
        parts = []
        for seg in m.group(1).split("/"):
            if seg == "..":
                parts.pop()
            elif seg != ".":
                parts.append(seg)
        p = "/".join(parts)
        if package_of(p):
            out.add(p)
    return sorted(out)


def file_list(engine: Path, rev: str, base: list[str]) -> list[str]:
    files = set(base)
    for pkg in PACKAGES:
        for name in ("Cargo.toml", "Cargo.lock", "build.rs"):
            if blob(engine, rev, f"{pkg}/{name}") is not None:
                files.add(f"{pkg}/{name}")
    # Directories in dep-info are build-script watch entries, not files.
    return sorted(f for f in files if git(engine, "cat-file", "-t", f"{rev}:{f}", check=False) == "blob")


def read_source_json(public: Path, rev: str | None) -> dict:
    data = blob(public, rev, "SOURCE.json") if rev else (public / "SOURCE.json").read_bytes() if (public / "SOURCE.json").is_file() else None
    if data is None:
        return {}
    doc = json.loads(data)
    if doc.get("schema") != SCHEMA:
        raise SystemExit(f"translator_source: SOURCE.json schema {doc.get('schema')!r}, want {SCHEMA!r}")
    return doc


def fork_lines(manifest: str) -> dict[str, str]:
    """{crate: normalized inline table} of the [patch.crates-io] entries for the translator's forks."""
    out, table = {}, None
    for line in manifest.splitlines():
        s = line.split("#", 1)[0].strip()
        if s.startswith("["):
            table = s
            continue
        m = re.match(r'^([A-Za-z0-9_-]+)\s*=\s*(\{.*\})$', s)
        if table == "[patch.crates-io]" and m and m.group(1) in FORK_CRATES:
            out[m.group(1)] = re.sub(r"\s+", "", m.group(2))
    return out


def cmd_export(a) -> int:
    engine, public = Path(a.engine), Path(a.public)
    rev = git(engine, "rev-parse", "--verify", f"{a.engine_rev}^{{commit}}")
    if a.depinfo:
        base = depinfo_files(Path(a.depinfo))
    else:
        base = read_source_json(public, None).get("files") or []
        if not base:
            raise SystemExit("translator_source: no SOURCE.json file list in the public checkout; pass --depinfo")
    files = file_list(engine, rev, base)
    missing = [f for f in base if f not in files]
    if missing:
        raise SystemExit(f"translator_source: listed files missing at engine {rev[:12]}: {missing}")
    for f in files:
        dest = public / f
        dest.parent.mkdir(parents=True, exist_ok=True)
        dest.write_bytes(transform(f, blob(engine, rev, f)))
    gone = []
    for pkg in PACKAGES:
        d = public / pkg
        for p in sorted(d.rglob("*")) if d.is_dir() else []:
            rel = p.relative_to(public).as_posix()
            if p.is_file() and rel not in files:
                p.unlink()
                gone.append(rel)
    doc = {
        "schema": SCHEMA,
        "about": "The package files of this repository are exported from the d2r-engine repository at "
                 "engine_revision: byte for byte, except each package Cargo.toml (licence line, empty default "
                 "features). trees are the git tree ids of the package directories at that revision.",
        "engine_revision": rev,
        "trees": {p: tree_id(engine, rev, p) for p in PACKAGES},
        "files": files,
    }
    (public / "SOURCE.json").write_text(json.dumps(doc, indent=1) + "\n", encoding="utf-8", newline="\n")
    print(f"translator_source: exported {len(files)} files of engine {rev[:12]} into {public}"
          + (f"; removed {len(gone)}: {gone}" if gone else ""))
    unlisted = sorted(f for p in PACKAGES for f in ls_tree(engine, rev, p)
                      if f not in files and f.endswith(".rs") and "/src/" in f and not f.endswith("_tests.rs"))
    if unlisted and not a.depinfo:
        print(f"translator_source: note: {len(unlisted)} engine .rs files are not exported (not compiled into the "
              "translator, or new: rerun with --depinfo of a fresh translator build)")
    return 0


# Publication audit patterns (case-insensitive). Generic test paths (a made-up user folder) stay allowed.
AUDIT_PATTERNS = {
    "executable address": r"\b0x14[0-9a-f]{7}\b|\bsub_[0-9a-f]{6,}\b|\b(?:FUN|DAT|LAB)_[0-9a-f]{6,}\b",
    "disassembly / recovered code": r"disassembl|decompil|ghidra|\bida pro\b|hex-rays|recovered[ -]code|x64dbg|"
                                    r"reverse[- ]engineer(?:ed|ing)? (?:the )?(?:exe|binary|executable)",
    "private path": r"[A-Za-z]:[\\/]+b[\\/]|\bd2rvs-runs\b|source[\\/]+repos[\\/]+d2",
    "host": r"192\.168\.\d|\b10(?:\.\d{1,3}){3}\b|\b172\.(?:1[6-9]|2\d|3[01])(?:\.\d{1,3}){2}\b",
    "private wiki": r"wiki/Private|visibility:\s*private|d2r-wiki-internal|publish:\s*false",
    "AI attribution": r"co-authored-by|generated with \[?claude|anthropic|\bclaude\b|chatgpt|copilot",
}
BINARY_SUFFIXES = {".dxbc", ".cso", ".fxc", ".spv", ".dxil", ".bin", ".exe", ".dll", ".pdb", ".zip", ".gr2", ".dc6",
                   ".texture", ".model", ".d2s", ".mpq", ".casc"}
# Licence texts are third-party documents: only the private-data patterns apply to them.
LICENCE_FILE_PATTERNS = ("private path", "host", "private wiki", "private term")
# The root .gitignore names the local assistant instruction files so they never enter the repository. Exactly
# these ignore lines are not attribution; every other pattern still applies to them.
AGENT_FILE_IGNORE_LINE = re.compile(r"/?(?:AGENTS|CLAUDE|GEMINI)\.md|/?\.claude/?")


def verified_test_hash_lines(text: str) -> set[int]:
    """Recognize the iridia-dxbc test checksum in the historical patched-crate manifest."""
    path = "tests/disassembly.rs"
    digest = "f2823c56967c1666fe956ce9c00c7711ce89ef50db4dbb76746497924fe8ab79"
    occurrences = 0

    def unique_object(pairs):
        nonlocal occurrences
        obj = dict(pairs)
        if len(obj) != len(pairs):
            raise ValueError("duplicate key")
        occurrences += path in obj
        return obj

    try:
        doc = json.loads(text, object_pairs_hook=unique_object)
        if doc["schema"] != "dxbc-shader-translator-patched-crates-v1":
            return set()
        package, = (p for p in doc["packages"] if p["name"] == "iridia-dxbc")
        if package["version"] != "0.5.0":
            return set()
        # A matching line elsewhere in the document must never inherit the exception.
        verified = sum(package[key].get(path) == digest for key in ("base_files", "postimage_files"))
        if occurrences != verified:
            return set()
    except (ValueError, KeyError, TypeError, AttributeError, RecursionError):
        return set()
    pair = f'"{path}": "{digest}"'
    return {n for n, line in enumerate(text.splitlines(), 1) if line.strip(" \t") in (pair, pair + ",")}


def private_pattern(path: Path) -> re.Pattern:
    """Keep operator data outside the index. A standalone file outside any checkout works too."""
    path = path.resolve(strict=True)
    if any((p / ".git").exists() for p in path.parents):
        if git(path.parent, "--literal-pathspecs", "ls-files", "-z", "--", path.name, binary=True):
            raise ValueError("tracked audit rules")
    doc = tomllib.loads(path.read_text(encoding="utf-8-sig"))
    terms = doc.get("terms")
    if (set(doc) != {"terms"} or not isinstance(terms, list) or not terms
            or any(not isinstance(t, str) or not t.strip() or len(t.splitlines()) != 1
                   or t != t.strip() or "\0" in t for t in terms)):
        raise ValueError("invalid audit rules")
    return re.compile("|".join(r"[\\/]+".join(map(re.escape, re.split(r"[\\/]+", t))) for t in terms), re.I)


def audit(public: Path, since: str | None, rules: Path = DEFAULT_RULES) -> list[str]:
    # Neither exception text nor matching strings, paths or identities are safe to print.
    pats = {k: re.compile(v, re.I) for k, v in AUDIT_PATTERNS.items()}
    out = []
    try:
        pats["private term"] = private_pattern(rules)
    except (OSError, ValueError, RuntimeError, SystemExit, re.error, OverflowError):
        out.append("publication blocked: provide a valid untracked --rules file with nonempty terms")
    try:
        head = git(public, "rev-parse", "--verify", "HEAD^{commit}")
        channel = toolchain(public, head, original=True)
        if not isinstance(channel, str) or not re.fullmatch(r"\d+\.\d+\.\d+", channel):
            private = pats.get("private term")
            label = " 'stable'" if channel == "stable" and not (private and private.search(channel)) else ""
            out.append(f"rust-toolchain.toml: channel{label} is not an exact release (x.y.z)")
        if "private term" in pats:
            out.extend(audit_history(public, head, since, pats))
    except (OSError, ValueError, AttributeError, RuntimeError, SystemExit):
        out.append("publication blocked: cannot read repository, revision range or toolchain")
    return out


def audit_history(public: Path, head: str, since: str | None, pats: dict) -> list[str]:
    out = []
    seen = set()

    def scan(where, text, licence=False, verified_test_hash=False, agent_ignore=False):
        for key, rx in pats.items():
            if verified_test_hash and key == "disassembly / recovered code":
                continue
            if agent_ignore and key == "AI attribution":
                continue
            if (not licence or key in LICENCE_FILE_PATTERNS) and rx.search(text):
                out.append(f"{where}: {key}")

    def tree(rev):
        # The index may differ from the commit. Object IDs locate findings without exposing filenames.
        entries = git(public, "--no-replace-objects", "ls-tree", "-rz", "--full-tree", rev, binary=True)
        for entry in filter(None, entries.split(b"\0")):
            meta, name = entry.decode("utf-8").split("\t", 1)
            _, kind, oid = meta.split()
            if (name, oid) in seen:
                continue
            seen.add((name, oid))
            where = f"commit {rev[:12]} object {oid[:12]}"
            scan(where + " path", name)
            if kind != "blob" or Path(name).suffix.lower() in BINARY_SUFFIXES:
                out.append(f"{where}: binary or compiled file")
                continue
            data = git(public, "--no-replace-objects", "cat-file", "blob", oid, binary=True)
            if b"\0" in data:
                out.append(f"{where}: binary or compiled file")
                continue
            licence = name.startswith("licences/") or name in ("LICENSE", "LICENSE-MIT")
            text = data.decode("utf-8")
            verified = verified_test_hash_lines(text) if name == "patches/dependencies.json" else set()
            for n, line in enumerate(text.splitlines(), 1):
                scan(f"{where} line {n}", line, licence, verified_test_hash=n in verified,
                     agent_ignore=name == ".gitignore" and AGENT_FILE_IGNORE_LINE.fullmatch(line) is not None)

    if git(public, "rev-parse", "--is-shallow-repository") != "false":
        return ["publication blocked: complete history required"]
    revisions = head
    if since is not None:
        base = git(public, "rev-parse", "--verify", "--end-of-options", f"{since}^{{commit}}")
        revisions = f"{base}..{head}"
    tree(head)
    log = git(public, "--no-replace-objects", "log", "--no-show-signature", "--no-notes", "-z",
              "--format=%H%x00%an%x00%ae%x00%cn%x00%ce%x00%B", revisions, binary=True)
    fields = log.decode("utf-8").split("\0")
    for i in range(0, len(fields) - 1, 6):
        sha, author, ae, committer, ce, body = fields[i:i + 6]
        if not re.fullmatch(r"[0-9a-f]{40}|[0-9a-f]{64}", sha):
            raise ValueError("invalid log record")
        where = f"commit {sha[:12]}"
        for role, name, email in (("author", author, ae), ("committer", committer, ce)):
            if not re.fullmatch(r"[^@\s]+@users\.noreply\.github\.com", email):
                out.append(f"{where}: {role} identity is not a noreply address")
            scan(f"{where} {role}", f"{name} <{email}>")
        scan(f"{where} message", body)
        if sha != head:
            tree(sha)
    return out


def cmd_audit(a) -> int:
    findings = audit(Path(a.public), a.since, a.rules)
    if findings:
        print(f"translator_source: audit: {len(findings)} finding(s):\n  " + "\n  ".join(findings))
        return 1
    print("translator_source: audit: clean (HEAD and selected history)")
    return 0


def client_dir(a) -> Path:
    return Path(a.client) if getattr(a, "client", None) else HERE.parent


def read_pin(client: Path, rev: str | None = None) -> dict:
    data = blob(client, rev, PIN_FILE) if rev else (client / PIN_FILE).read_bytes() if (client / PIN_FILE).is_file() else None
    if data is None:
        return {}
    doc = tomllib.loads(data.decode("utf-8")).get("translator", {})
    if not re.fullmatch(r"[0-9a-f]{40}", doc.get("rev", "")):
        raise SystemExit(f"translator_source: {PIN_FILE}: [translator] rev must be a full commit id")
    return doc


def engine_pin(client: Path) -> str | None:
    text = (client / "Cargo.toml").read_text(encoding="utf-8")
    owner = read_pin(client).get("repository", "").removesuffix("/dxbc-shader-translator")
    revs = set(re.findall(r'git\s*=\s*"' + re.escape(owner) + r'/d2r-engine"\s*,\s*rev\s*=\s*"([0-9a-f]{40})"', text))
    return revs.pop() if len(revs) == 1 else None


def check(engine: Path, engine_rev: str, public: Path, public_rev: str) -> list[str]:
    problems = []
    erev = git(engine, "rev-parse", "--verify", "-q", f"{engine_rev}^{{commit}}", check=False)
    prev = git(public, "rev-parse", "--verify", "-q", f"{public_rev}^{{commit}}", check=False)
    if not erev:
        return [f"engine revision {engine_rev} is not in {engine}"]
    if not prev:
        return [f"public revision {public_rev} is not in {public} (fetch it)"]
    doc = read_source_json(public, prev)
    if not doc:
        return [f"public revision {prev[:12]} has no SOURCE.json"]
    for pkg in PACKAGES:
        want, got = doc.get("trees", {}).get(pkg), tree_id(engine, erev, pkg)
        if want != got:
            base = doc.get("engine_revision", "")
            changed = git(engine, "diff", "--name-only", base, erev, "--", pkg, check=False) if base else None
            problems.append(f"engine {erev[:12]} {pkg} differs from the export of engine {base[:12]}"
                            + (f": {', '.join((changed or '').split()[:8])}" if changed else ""))
    files = doc.get("files", [])
    for f in files:
        e, p = blob(engine, erev, f), blob(public, prev, f)
        if e is None:
            problems.append(f"{f}: not in engine {erev[:12]}")
        elif p is None:
            problems.append(f"{f}: not in public {prev[:12]}")
        elif transform(f, e) != p:
            problems.append(f"{f}: public {prev[:12]} differs from engine {erev[:12]}")
    extra = sorted(f for pkg in PACKAGES for f in ls_tree(public, prev, pkg) if f not in files)
    if extra:
        problems.append(f"public {prev[:12]} has package files outside SOURCE.json: {extra}")
    ef = fork_lines((blob(engine, erev, "Cargo.toml") or b"").decode("utf-8"))
    pf = fork_lines((blob(public, prev, "Cargo.toml") or b"").decode("utf-8"))
    for c in FORK_CRATES:
        if ef.get(c) != pf.get(c):
            problems.append(f"fork pin {c}: engine {ef.get(c)} != public {pf.get(c)}")
    et, pt = toolchain(engine, erev), toolchain(public, prev)
    if et != pt:
        problems.append(f"rust-toolchain.toml channel: engine {et} != public {pt}")
    return problems


def toolchain(repo: Path, rev: str, *, original: bool = False) -> str | None:
    """The [toolchain] channel of rust-toolchain.toml at rev (None when the file or the channel is missing)."""
    data = (git(repo, "--no-replace-objects", "show", f"{rev}:rust-toolchain.toml", binary=True, check=False)
            if original else blob(repo, rev, "rust-toolchain.toml"))
    if data is None:
        return None
    return tomllib.loads(data.decode("utf-8")).get("toolchain", {}).get("channel")


def match(engine: Path, engine_rev: str, public: Path, ref: str = "refs/remotes/origin/main", limit: int = 200) -> str | None:
    """The newest commit of the public repository's first-parent history of ref that passes check() for engine_rev."""
    erev = git(engine, "rev-parse", "--verify", "-q", f"{engine_rev}^{{commit}}", check=False)
    if not erev:
        return None
    trees = {p: tree_id(engine, erev, p) for p in PACKAGES}
    revs = (git(public, "rev-list", "--first-parent", f"--max-count={limit}", ref, check=False) or "").split()
    for rev in revs:
        try:
            doc = read_source_json(public, rev)
        except (SystemExit, ValueError):
            continue
        if doc.get("trees") == trees and not check(engine, erev, public, rev):
            return rev
    return None


def write_pin(client: Path, rev: str, engine_rev: str) -> None:
    """Sets rev and engine_rev of translator-source.toml (the rest of the file stays as it is)."""
    f = client / PIN_FILE
    text = f.read_text(encoding="utf-8")
    for key, value in (("rev", rev), ("engine_rev", engine_rev)):
        text, n = re.subn(rf'(?m)^({key}\s*=\s*")[0-9a-f]{{40}}(")', rf"\g<1>{value}\g<2>", text)
        if n != 1:
            raise SystemExit(f"translator_source: {f}: expected one {key} line, found {n}")
    f.write_text(text, encoding="utf-8", newline="")


def cmd_check(a) -> int:
    client = client_dir(a)
    layout = client.parent
    engine = Path(a.engine) if a.engine else layout / "d2r-engine"
    public = Path(a.public) if a.public else layout / "dxbc-shader-translator"
    engine_rev = a.engine_rev or engine_pin(client)
    public_rev = a.public_rev or read_pin(client).get("rev")
    if not engine_rev or not public_rev:
        raise SystemExit("translator_source: no engine or translator pin (pass --engine-rev / --public-rev)")
    problems = check(engine, engine_rev, public, public_rev)
    if problems:
        print(f"translator_source: DIVERGED: public {public_rev[:12]} is not the translator source of engine "
              f"{engine_rev[:12]}:\n  " + "\n  ".join(problems))
        return 1
    print(f"translator_source: ok: public {public_rev[:12]} = translator sources of engine {engine_rev[:12]}")
    return 0


def cmd_match(a) -> int:
    layout = client_dir(a).parent
    engine = Path(a.engine) if a.engine else layout / "d2r-engine"
    public = Path(a.public) if a.public else layout / "dxbc-shader-translator"
    rev = match(engine, a.engine_rev, public, a.ref)
    if not rev:
        print(f"translator_source: no commit on {a.ref} of {public} is the translator source of engine {a.engine_rev} "
              "(export, audit and push one first)")
        return 1
    print(rev)
    return 0


def cmd_pin(a) -> int:
    print(json.dumps(read_pin(client_dir(a)), indent=1))
    return 0


def main(argv=None) -> int:
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    sub = ap.add_subparsers(dest="cmd", required=True)
    e = sub.add_parser("export")
    e.add_argument("--engine", required=True)
    e.add_argument("--engine-rev", required=True)
    e.add_argument("--public", required=True)
    e.add_argument("--depinfo")
    c = sub.add_parser("check")
    for k in ("--engine", "--engine-rev", "--public", "--public-rev", "--client"):
        c.add_argument(k)
    au = sub.add_parser("audit")
    au.add_argument("--public", required=True)
    au.add_argument("--since")
    au.add_argument("--rules", type=Path, default=DEFAULT_RULES, help="untracked operator TOML (see main help)")
    p = sub.add_parser("pin")
    p.add_argument("--client")
    m = sub.add_parser("match")
    m.add_argument("--engine-rev", required=True)
    for k in ("--engine", "--public", "--client"):
        m.add_argument(k)
    m.add_argument("--ref", default="refs/remotes/origin/main")
    a = ap.parse_args(argv)
    return {"export": cmd_export, "check": cmd_check, "audit": cmd_audit, "pin": cmd_pin, "match": cmd_match}[a.cmd](a)


if __name__ == "__main__":
    sys.exit(main())
