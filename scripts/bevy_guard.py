"""Bevy guard (nobevy 1209): Bevy stays out of the product workspaces for good.

    python -I scripts/bevy_guard.py [--worktree DIR] [--json OUT]

Product workspaces must not depend on Bevy or its component crates. The engine uses glam, wgpu, naga, rayon
and std directly. The guard checks the engine, client, server, protocol and Evil Survivors workspaces as they
stand in the selected worktree.

  bevy-lock      A Cargo.lock (also a nested `*.Cargo.lock`) lists a package named `bevy`
                 or `bevy_*`, from any source.
  bevy-manifest  A Cargo.toml of ours declares `bevy` / `bevy_*` (any dependency table, also target-specific and
                 [workspace.dependencies]; a `package = "..."` rename counts by the real crate name), patches it
                 ([patch.*]), names it in a feature (`bevy/...`, `dep:bevy`, `bevy_render?/...`) or in a
                 [profile.*.package.bevy*] override.
  bevy-patch     The patched-crate tooling carries a Bevy crate again: a `bevy*.edits.json` file, or a package named
                 `bevy` / `bevy_*` in `dependencies.json`.
  bevy-path      A Rust source of ours, or Rust text an authored patch inserts, uses a `bevy::` / `bevy_*::` path or
                 `use bevy...` / `extern crate bevy...` (word boundary; `//` comment lines are ignored, so prose that
                 names Bevy is fine).

Generated or third-party trees (`.patched`, `.native-deps`, `target`, `.git`, `node_modules`) are skipped.
`rust_bevy_paths` also checks single added Rust lines for a Bevy path. Exit codes: 0 clean, 1 violations, 2 usage error.
"""
from __future__ import annotations

import argparse
import json
import os
import re
import sys
import tomllib
from pathlib import Path

# d2r-server is the monorepo name of d2-server (kept for old trees).
WORKSPACES = ("d2r-engine", "d2r-client", "d2r-server", "d2-server", "d2-proto", "d2r-es")
SKIP_DIRS = {"target", ".patched", ".native-deps", ".git", "node_modules"}
DEP_TABLES = ("dependencies", "dev-dependencies", "build-dependencies")
CRATE_RE = re.compile(r"^bevy(?:_[A-Za-z0-9_]+)?$")
# `bevy::x`, `bevy_render::x`, `::bevy::x`; `use bevy`, `use bevy_ecs::...`, `extern crate bevy`.
PATH_RE = re.compile(
    r"(?<![A-Za-z0-9_])bevy(?:_[A-Za-z0-9_]+)?::"
    r"|(?<![A-Za-z0-9_])(?:use|extern\s+crate)\s+(?:::)?bevy(?:_[A-Za-z0-9_]+)?\b"
)


def is_bevy(name: str) -> bool:
    return bool(CRATE_RE.match(str(name)))


def rel(root: Path, p: Path) -> str:
    return p.relative_to(root).as_posix()


def walk(root: Path, top: str):
    base = root / top
    if not base.is_dir():
        return
    for dirpath, dirnames, filenames in os.walk(base):
        dirnames[:] = sorted(d for d in dirnames if d not in SKIP_DIRS)
        for f in sorted(filenames):
            yield Path(dirpath) / f


def load_toml(p: Path) -> tuple[dict | None, str | None]:
    try:
        return tomllib.loads(p.read_text(encoding="utf-8", errors="replace")), None
    except (OSError, tomllib.TOMLDecodeError) as e:
        return None, str(e)


def dep_entries(doc: dict):
    """(table label, dependency key, spec) of every dependency declaration in a manifest."""
    for t in DEP_TABLES:
        for k, v in (doc.get(t) or {}).items():
            yield t, k, v
    for target, tdoc in (doc.get("target") or {}).items():
        for t in DEP_TABLES:
            for k, v in ((tdoc or {}).get(t) or {}).items():
                yield f"target.{target}.{t}", k, v
    for k, v in ((doc.get("workspace") or {}).get("dependencies") or {}).items():
        yield "workspace.dependencies", k, v


def crate_name(key: str, spec) -> str:
    return spec.get("package", key) if isinstance(spec, dict) else key


def rust_bevy_paths(text: str):
    """(line, match) of each Bevy path / `use bevy` in Rust text, skipping `//` comment lines."""
    for m in PATH_RE.finditer(text):
        start = text.rfind("\n", 0, m.start()) + 1
        if text[start:m.start()].lstrip().startswith("//"):
            continue
        yield text.count("\n", 0, m.start()) + 1, m.group(0)


def manifest_violations(doc: dict):
    """(rule, detail) of every Bevy entry in one parsed Cargo.toml."""
    for table, key, spec in dep_entries(doc):
        if is_bevy(key) or is_bevy(crate_name(key, spec)):
            yield "bevy-manifest", f"[{table}] {key} -> {crate_name(key, spec)}"
    for src, patches in (doc.get("patch") or {}).items():
        for key, spec in (patches or {}).items():
            if is_bevy(key) or is_bevy(crate_name(key, spec)):
                yield "bevy-manifest", f"[patch.{src}] {key}"
    for feat, enables in (doc.get("features") or {}).items():
        for e in enables if isinstance(enables, list) else []:
            dep = str(e).removeprefix("dep:").partition("/")[0].rstrip("?")
            if is_bevy(dep):
                yield "bevy-manifest", f"[features] {feat} enables {e}"
    for prof, pdoc in (doc.get("profile") or {}).items():
        for key in ((pdoc or {}).get("package") or {}):
            if is_bevy(key):
                yield "bevy-manifest", f"[profile.{prof}.package.{key}]"
    pkg = doc.get("package")
    if isinstance(pkg, dict) and is_bevy(pkg.get("name", "")):
        yield "bevy-manifest", f"package {pkg.get('name')}"


def tops(root: Path) -> list[str]:
    """The workspaces of a tree: the WORKSPACES folders under a layout root, or the tree itself when it is one
    repository checkout (`""`), so a lone clone is never checked as an empty tree."""
    found = [top for top in WORKSPACES if (Path(root) / top).is_dir()]
    if not found and (Path(root) / "Cargo.toml").is_file():
        return [""]
    return found


def check(root: Path) -> list[dict]:
    root = Path(root)
    out: list[dict] = []

    def v(rule: str, path: str, detail: str) -> None:
        out.append({"rule": rule, "path": path, "detail": detail})

    for top in tops(root):
        for p in walk(root, top):
            r, name = rel(root, p), p.name
            if name == "Cargo.lock" or name.endswith(".Cargo.lock"):
                doc, err = load_toml(p)
                if doc is None:
                    v("bevy-lock", r, f"unreadable lockfile: {err}")
                    continue
                for pkg in doc.get("package", []):
                    if is_bevy(pkg.get("name", "")):
                        v("bevy-lock", r, f"{pkg['name']} {pkg.get('version', '')} ({pkg.get('source', 'path')})")
            elif name == "Cargo.toml":
                doc, err = load_toml(p)
                if doc is None:
                    v("bevy-manifest", r, f"unreadable manifest: {err}")
                    continue
                for rule, detail in manifest_violations(doc):
                    v(rule, r, detail)
            elif name == "dependencies.json":
                try:
                    pkgs = json.loads(p.read_text(encoding="utf-8")).get("packages", [])
                except (OSError, ValueError, AttributeError):
                    pkgs = []
                for pkg in pkgs if isinstance(pkgs, list) else []:
                    if isinstance(pkg, dict) and is_bevy(pkg.get("name", "")):
                        v("bevy-patch", r, f"patched package {pkg['name']} {pkg.get('version', '')}")
            if name.endswith(".edits.json"):
                if name.startswith("bevy"):
                    v("bevy-patch", r, "authored patch of a Bevy crate")
                try:
                    edits = json.loads(p.read_text(encoding="utf-8")).get("edits", [])
                except (OSError, ValueError, AttributeError):
                    edits = []
                for e in edits if isinstance(edits, list) else []:
                    target = str(e.get("path", "")) if isinstance(e, dict) else ""
                    for i, span in enumerate((e.get("spans") if isinstance(e, dict) else None) or []):
                        ins = span.get("insert_utf8", "") if isinstance(span, dict) else ""
                        if target.endswith(".rs") and isinstance(ins, str):
                            for line, m in rust_bevy_paths(ins):
                                v("bevy-path", f"{r}:{target}#span{i}:{line}", m)
            if p.suffix == ".rs":
                try:
                    text = p.read_text(encoding="utf-8", errors="replace")
                except OSError:
                    continue
                if "bevy" in text:
                    for line, m in rust_bevy_paths(text):
                        v("bevy-path", f"{r}:{line}", f"{m} (Bevy is removed: use glam / wgpu / std directly)")
    return out


def report(violations: list[dict], header: str = "== bevy") -> None:
    print(f"{header}: {len(violations)} violation(s)")
    for x in violations:
        print(f" !! {x['rule']}: {x['path']}: {x['detail']}")


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    # Default: the layout root holding this repository and its siblings.
    ap.add_argument("--worktree", default=str(Path(__file__).resolve().parents[2]))
    ap.add_argument("--json", help="also write the violations as JSON")
    a = ap.parse_args()
    root = Path(a.worktree)
    if not root.is_dir():
        print(f"bevy_guard: {root} is not a directory")
        return 2
    vs = check(root)
    print(f"{Path(__file__).stem}: checked {root} workspaces {tops(root) or 'NONE'}")
    report(vs)
    if a.json:
        Path(a.json).write_text(json.dumps(vs, indent=2) + "\n", encoding="utf-8")
    return 1 if vs else 0


if __name__ == "__main__":
    sys.exit(main())
