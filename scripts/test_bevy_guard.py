"""CPU tests for scripts/bevy_guard.py.

A small clean fixture tree (glam and wgpu directly, prose that names Bevy) must pass. Each fixture change then brings
one Bevy piece back the way a lane pick could and must fail with exactly its rule. The line check
(`rust_bevy_paths` over added lines) is checked on synthetic lines. Finally the checkout holding this script must be
clean.

    python -I scripts/test_bevy_guard.py
"""
import importlib.util
import json
import os
import shutil
import sys
import tempfile
from pathlib import Path

HERE = Path(os.path.dirname(os.path.abspath(__file__)))
spec = importlib.util.spec_from_file_location("bevy_guard", HERE / "bevy_guard.py")
g = importlib.util.module_from_spec(spec)
spec.loader.exec_module(g)
fails = []


def check(name, got, want):
    ok = got == want
    print(("ok   " if ok else "FAIL ") + f"{name}: {got!r}" + ("" if ok else f" (want {want!r})"))
    if not ok:
        fails.append(name)


ENGINE_TOML = """[workspace]
resolver = "3"
members = ["crates/d2r-render"]

[workspace.dependencies]
glam = { version = "=0.33.12", features = ["bytemuck"] }
wgpu = { version = "=30.0.1", default-features = false, features = ["std"] }

[patch.crates-io]
wgpu = { path = ".patched/wgpu-30.0.1-9fbbba4dc9f8" }

[profile.dev.package.wgpu]
incremental = false
"""
RENDER_TOML = """[package]
name = "d2r-render"
version = "0.1.0"

[dependencies]
glam.workspace = true
wgpu = { workspace = true, optional = true }

[features]
gpu = ["dep:wgpu"]
"""
RENDER_RS = """//! Original-asset renderer on direct wgpu (Bevy was removed; `bevy::` paths are refused by the guard).
use glam::{Mat4, Vec3};
// The old bevy::math::Mat4 is glam::Mat4.
pub fn m() -> Mat4 { Mat4::from_translation(Vec3::ZERO) }
#[test]
fn names() { assert!(!\"bevy_render\".is_empty()); let my_bevy_thing = 1; let _ = my_bevy_thing; }
"""
LOCK = """version = 4

[[package]]
name = "glam"
version = "0.33.12"
source = "registry+https://github.com/rust-lang/crates.io-index"

[[package]]
name = "d2r-render"
version = "0.1.0"
"""
DEPS_JSON = {"schema": "d2r-source-bootstrap-dependencies-v1", "packages": [{"name": "wgpu", "version": "30.0.1"}]}
EDITS_JSON = {"edits": [{"path": "src/lib.rs", "spans": [{"insert_utf8": "use wgpu_types::Features;\n"}]}]}


def tree(base: Path) -> Path:
    files = {
        "d2r-engine/Cargo.toml": ENGINE_TOML,
        "d2r-engine/Cargo.lock": LOCK,
        "d2r-engine/crates/d2r-render/Cargo.toml": RENDER_TOML,
        "d2r-engine/crates/d2r-render/src/lib.rs": RENDER_RS,
        "d2r-engine/tools/iridia-source-bootstrap/dependencies.json": json.dumps(DEPS_JSON),
        "d2r-engine/tools/iridia-source-bootstrap/wgpu-30.0.1.edits.json": json.dumps(EDITS_JSON),
        "d2r-engine/tools/example/nested.Cargo.lock": LOCK,
        # Generated and third-party trees are skipped.
        "d2r-engine/.patched/bevy_render-0.20.1-x/src/lib.rs": "pub use bevy_ecs::prelude::*;\n",
        "d2r-engine/target/debug/build/x/out/gen.rs": "use bevy::prelude::*;\n",
        "d2r-es/Cargo.toml": "[workspace]\nmembers = []\n",
    }
    for k, v in files.items():
        p = base / k
        p.parent.mkdir(parents=True, exist_ok=True)
        p.write_text(v, encoding="utf-8")
    return base


def rules(root: Path):
    return sorted({v["rule"] for v in g.check(root)})


def variant(name, path, edit, want):
    with tempfile.TemporaryDirectory() as d:
        root = tree(Path(d))
        p = root / path
        p.parent.mkdir(parents=True, exist_ok=True)
        old = p.read_text(encoding="utf-8") if p.exists() else ""
        p.write_text(edit(old), encoding="utf-8")
        check(name, rules(root), want)


with tempfile.TemporaryDirectory() as d:
    check("clean fixture", g.check(tree(Path(d))), [])

E, R = "d2r-engine/Cargo.toml", "d2r-engine/crates/d2r-render/Cargo.toml"
RS = "d2r-engine/crates/d2r-render/src/lib.rs"
BOOT = "d2r-engine/tools/iridia-source-bootstrap/"
variant("workspace bevy dependency", E, lambda s: s.replace('[patch.crates-io]', 'bevy = { version = "=0.20.1", default-features = false }\n\n[patch.crates-io]'), ["bevy-manifest"])
variant("crate bevy dependency", R, lambda s: s.replace("glam.workspace = true", "glam.workspace = true\nbevy.workspace = true"), ["bevy-manifest"])
variant("renamed bevy_ecs dependency", R, lambda s: s.replace("glam.workspace = true", 'glam.workspace = true\necs = { package = "bevy_ecs", version = "=0.20.1" }'), ["bevy-manifest"])
variant("target-specific bevy_math", R, lambda s: s + '\n[target.\'cfg(windows)\'.dependencies]\nbevy_math = "=0.20.1"\n', ["bevy-manifest"])
variant("bevy_render patch", E, lambda s: s.replace('[patch.crates-io]\n', '[patch.crates-io]\nbevy_render = { path = ".patched/bevy_render-0.20.1-5d9d9899f1ac" }\n'), ["bevy-manifest"])
variant("feature enables bevy", R, lambda s: s.replace('gpu = ["dep:wgpu"]', 'gpu = ["dep:wgpu", "bevy/bevy_render"]'), ["bevy-manifest"])
variant("feature dep:bevy_asset", R, lambda s: s.replace('gpu = ["dep:wgpu"]', 'gpu = ["dep:wgpu", "dep:bevy_asset"]'), ["bevy-manifest"])
variant("profile override", E, lambda s: s + "\n[profile.iter.package.bevy_render]\nincremental = false\n", ["bevy-manifest"])
variant("lock lists bevy_render", "d2r-engine/Cargo.lock", lambda s: s + '\n[[package]]\nname = "bevy_render"\nversion = "0.20.1"\n', ["bevy-lock"])
variant("nested *.Cargo.lock lists bevy", "d2r-engine/tools/example/nested.Cargo.lock", lambda s: s + '\n[[package]]\nname = "bevy"\nversion = "0.20.1"\n', ["bevy-lock"])
variant("client lock lists bevy_app", "d2r-client/Cargo.lock", lambda s: LOCK + '\n[[package]]\nname = "bevy_app"\nversion = "0.20.1"\n', ["bevy-lock"])
variant("dependencies.json bevy_render", BOOT + "dependencies.json", lambda s: json.dumps({**DEPS_JSON, "packages": DEPS_JSON["packages"] + [{"name": "bevy_render", "version": "0.20.1"}]}), ["bevy-patch"])
variant("bevy edits file", BOOT + "bevy_render-0.20.1.edits.json", lambda s: json.dumps({"edits": []}), ["bevy-patch"])
variant("edits insert bevy path", BOOT + "wgpu-30.0.1.edits.json", lambda s: json.dumps({"edits": [{"path": "src/lib.rs", "spans": [{"insert_utf8": "fn f(d: &bevy_render::renderer::RenderDevice) {}\n"}]}]}), ["bevy-path"])
variant("bevy:: math path", RS, lambda s: s + "pub fn q() -> bevy::math::Quat { bevy::math::Quat::IDENTITY }\n", ["bevy-path"])
variant("use bevy::prelude", RS, lambda s: "use bevy::prelude::*;\n" + s, ["bevy-path"])
variant("use bevy_tasks", RS, lambda s: "use bevy_tasks::block_on;\n" + s, ["bevy-path"])
variant("extern crate bevy", RS, lambda s: "extern crate bevy;\n" + s, ["bevy-path"])
variant("leading ::bevy path", RS, lambda s: s + "fn t() { ::bevy::tasks::block_on(async {}); }\n", ["bevy-path"])
variant("ES viewer path", "d2r-es/crates/d2r-es-viewer/src/bin/map-viewer/x.rs", lambda s: "use bevy::math::{Mat4, Vec3};\n", ["bevy-path"])

# Added lines are checked line by line.
lines = ["use glam::Mat4;", "// was bevy::math::Mat4", "let v = bevy::math::Vec3::ZERO;", "let s = \"bevy_render\";", "use bevy_ecs::prelude::*;"]
check("hunk lines", [l for l in lines if any(True for _ in g.rust_bevy_paths(l))], [lines[2], lines[4]])

# This checkout is clean.
vs = g.check(HERE.parent)
check("checkout is clean", [f"{v['rule']} {v['path']}" for v in vs], [])

if fails:
    print(f"{len(fails)} failure(s): {fails}")
    sys.exit(1)
print("all bevy guard checks passed")
