"""CPU tests for scripts/native_deps_guard.py.

A small clean fixture tree (structured-zstd called directly, XXH3-64 from twox-hash, BLAKE3 not used at all, no build-time C) must pass. Each fixture diff then
reintroduces one native piece the way a lane pick could and must fail with exactly its rule; harmless
variants must stay clean. No path is allowlisted: the former dev-only oracle's content under tools/ fails too.
Finally the checkout holding this script must be clean.

    python -I scripts/test_native_deps_guard.py
"""
import importlib.util
import json
import os
import shutil
import sys
import tempfile
from pathlib import Path

HERE = Path(os.path.dirname(os.path.abspath(__file__)))
spec = importlib.util.spec_from_file_location("native_deps_guard", HERE / "native_deps_guard.py")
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
members = ["crates/d2r-assets", "crates/d2r-map"]

[workspace.dependencies]
serde = "=1.0.229"
structured-zstd = { version = "=0.4.4", default-features = false, features = ["std"] }
twox-hash = { version = "=2.1.5", default-features = false, features = ["std", "xxhash3_64"] }

[patch.crates-io]
wgpu-hal = { path = ".patched/wgpu-hal-30.0.1-1fd5d3d85c40" }
"""
ASSETS_TOML = """[package]
name = "d2r-assets"
version = "0.1.0"

[dependencies]
serde.workspace = true
structured-zstd.workspace = true
"""
MAP_TOML = """[package]
name = "d2r-map"
version = "0.1.0"

[dependencies]
twox-hash.workspace = true
structured-zstd = { workspace = true }
"""
LOCK = """version = 4

[[package]]
name = "structured-zstd"
version = "0.4.4"
source = "registry+https://github.com/rust-lang/crates.io-index"
"""
CLIENT_TOML = """[package]
name = "d2r-client"
version = "0.1.0"

[dependencies]
d2r-assets = { path = "../d2r-engine/crates/d2r-assets" }
rusty_alloc-api = { version = "=2.7.0", optional = true }

[target.'cfg(windows)'.dependencies]
windows = "=0.62.2"

[patch.crates-io]
wgpu-hal = { path = "../d2r-engine/.patched/wgpu-hal-30.0.1-1fd5d3d85c40" }
"""
CLIENT_BUILD = """fn main() {
    // Link-only: a bigger main-thread stack. No compiler runs here.
    println!("cargo:rustc-link-arg-bins=/STACK:16777216,4096");
}
"""
GR2_RS = """// The former `d2r_bitknit_decode` C ABI is gone; this mention in a comment is fine.
pub fn bitknit(input: &[u8], expected: usize) -> Vec<u8> { crate::bitknit::decode(input, expected).unwrap() }
// libzstd wrote the older caches (`zstd::encode_all` once); structured-zstd reads them: comments are not code.
use structured_zstd::decoding::{ContentChecksum, StreamingDecoder};
pub fn unpack(bytes: &[u8]) -> Vec<u8> {
    let (mut plain, zstd_level, libzstd_note) = (Vec::new(), 3, "zstd");
    let mut frames = StreamingDecoder::new(bytes);
    frames.decoder_mut().set_content_checksum(ContentChecksum::Verify);
    std::io::Read::read_to_end(&mut frames, &mut plain).unwrap();
    let _ = (zstd_level, libzstd_note);
    plain
}
"""
HAL_EDITS = json.dumps({"schema": "d2r-hash-bound-authored-edits132-v1", "package": "wgpu-hal", "version": "30.0.1", "edits": [
    {"path": "Cargo.toml", "spans": [{"byte_offset": 1, "delete_bytes": 0,
                                      "insert_utf8": '\n[dependencies.structured-zstd]\nversion = "=0.4.4"\ndefault-features = false\n'}]},
    {"path": "src/dx12/shader_compilation.rs", "spans": [{"byte_offset": 2, "delete_bytes": 0,
                                                          "insert_utf8": "fn enc(b: &[u8]) -> Vec<u8> {\n    structured_zstd::encoding::compress_slice_to_vec(b, L)\n}\n"}]}]})
TOOL_TOML = """[package]
name = "parity-tool"
version = "0.1.0"

[workspace]

[dependencies]
libzstd = { package = "zstd", version = "=0.14.5" }
blake3 = "=1.8.7"

[build-dependencies]
cc = "=1.2.57"
"""
TOOL_LOCK = LOCK + """
[[package]]
name = "zstd-sys"
version = "2.2.0+zstd.1.6.0"
source = "registry+https://github.com/rust-lang/crates.io-index"
"""
TOOL_BUILD = """fn main() { cc::Build::new().cpp(true).file("oracle/oracle.cpp").compile("o"); }
"""

BASE = {
    "d2r-engine/Cargo.toml": ENGINE_TOML,
    "d2r-engine/Cargo.lock": LOCK,
    "d2r-engine/crates/d2r-assets/Cargo.toml": ASSETS_TOML,
    "d2r-engine/crates/d2r-assets/src/gr2.rs": GR2_RS,
    "d2r-engine/crates/d2r-assets/codec/PYBG3-LICENSE": "MIT\n",
    "d2r-engine/crates/d2r-map/Cargo.toml": MAP_TOML,
    "d2r-engine/tools/iridia-source-bootstrap/wgpu-hal-30.0.1.edits.json": HAL_EDITS,
    "d2r-engine/.patched/wgpu-hal-30.0.1-x/src/lib.rs": "pub fn old(b: &[u8]) -> Vec<u8> { zstd::decode_all(b).unwrap() }\n",
    "d2r-engine/.patched/wgpu-hal-30.0.1-x/Cargo.toml": "[package]\nname = \"wgpu-hal\"\n[build-dependencies]\ncc = \"1\"\n",
    "d2r-engine/target/release/build/blake3-1/out/Cargo.lock": TOOL_LOCK,
    "d2r-client/Cargo.toml": CLIENT_TOML,
    "d2r-client/Cargo.lock": LOCK + '\n[[package]]\nname = "rusty_alloc"\nversion = "2.7.0"\nsource = "registry+https://github.com/rust-lang/crates.io-index"\n',
    "d2r-client/build.rs": CLIENT_BUILD,
}


def edit(old, new):
    return lambda text: (text.replace(old, new, 1) if old in text else (_ for _ in ()).throw(AssertionError(f"fixture lacks {old!r}")))


def append(extra):
    return lambda text: text + extra


# (name, {path: transform or new text or None to delete}, expected sorted rule list)
DIFFS = [
    ("clean", {}, []),
    ("registry zstd in a lock", {"d2r-engine/Cargo.lock": append(
        '\n[[package]]\nname = "zstd"\nversion = "0.14.5"\nsource = "registry+https://github.com/rust-lang/crates.io-index"\n')},
     ["lock-crate"]),
    ("zstd-sys + zstd-safe in a lock", {"d2r-client/Cargo.lock": append(
        '\n[[package]]\nname = "zstd-sys"\nversion = "2.2.0"\nsource = "registry+x"\n'
        '\n[[package]]\nname = "zstd-safe"\nversion = "8.4.0"\nsource = "registry+x"\n')},
     ["lock-crate", "lock-crate"]),
    ("zstandard in a lock", {"d2r-engine/Cargo.lock": append('\n[[package]]\nname = "zstandard"\nversion = "0.1.0"\nsource = "registry+x"\n')},
     ["lock-crate"]),
    ("a path crate named zstd in a lock is a stand-in too", {"d2r-engine/Cargo.lock": append('\n[[package]]\nname = "zstd"\nversion = "0.1.0"\n')},
     ["lock-crate"]),
    ("workspace zstd back to libzstd", {"d2r-engine/Cargo.toml": edit(
        'structured-zstd = { version = "=0.4.4", default-features = false, features = ["std"] }', 'zstd = { version = "=0.14.5", default-features = false }')},
     ["manifest-crate"]),
    ("crate pins zstd directly", {"d2r-engine/crates/d2r-map/Cargo.toml": edit("structured-zstd = { workspace = true }", 'zstd = "=0.14.5"')},
     ["manifest-crate"]),
    # zstd-standin requires direct calls to structured_zstd and rejects stand-ins for `zstd`.
    ("the d2r-zstd workspace key comes back", {
        "d2r-engine/Cargo.toml": edit('serde = "=1.0.229"\n', 'serde = "=1.0.229"\nzstd = { package = "d2r-zstd", path = "crates/d2r-zstd" }\n'),
        "d2r-engine/crates/d2r-assets/Cargo.toml": append("zstd.workspace = true\n")},
     ["zstd-standin", "zstd-standin"]),
    ("structured-zstd renamed to the zstd key", {"d2r-engine/crates/d2r-map/Cargo.toml": edit(
        "structured-zstd = { workspace = true }", 'zstd = { package = "structured-zstd", version = "=0.4.4" }')},
     ["zstd-standin"]),
    ("d2r-zstd under another key", {"d2r-client/Cargo.toml": append('\n[dependencies.z]\npackage = "d2r-zstd"\npath = "../d2r-engine/crates/d2r-zstd"\n')},
     ["zstd-standin"]),
    ("the d2r-zstd crate and its lock entry come back", {
        "d2r-engine/crates/d2r-zstd/Cargo.toml": '[package]\nname = "d2r-zstd"\nversion = "0.1.0"\n\n[dependencies]\nstructured-zstd = { version = "=0.4.4" }\n',
        "d2r-engine/Cargo.lock": append('\n[[package]]\nname = "d2r-zstd"\nversion = "0.1.0"\ndependencies = ["structured-zstd"]\n')},
     ["zstd-standin", "zstd-standin"]),
    ("a crate of ours named zstd", {"d2r-engine/crates/zstd/Cargo.toml": '[package]\nname = "zstd"\nversion = "0.13.99"\n'},
     ["zstd-standin"]),
    # zstd-path: Rust code writes structured_zstd::..., never a zstd:: path.
    ("a zstd:: call in Rust", {"d2r-engine/crates/d2r-assets/src/gr2.rs": append("pub fn old(b: &[u8]) -> Vec<u8> { zstd::decode_all(b).unwrap() }\n")},
     ["zstd-path"]),
    ("use zstd, use ::zstd and extern crate zstd", {"d2r-engine/crates/d2r-map/src/lib.rs":
        "extern crate zstd;\nuse ::zstd as z;\nuse zstd::stream::read::Decoder;\n"},
     ["zstd-path", "zstd-path", "zstd-path"]),
    ("structured_zstd::, libzstd_*, zstd_* names and comments are fine", {"d2r-engine/crates/d2r-map/src/lib.rs":
        "// zstd::bulk was the old API\nmod zstd_compat {}\nfn f() { let _ = structured_zstd::encoding::CompressionLevel::from_level(5); libzstd_sample(4); }\n"},
     []),
    ("a patch inserts a zstd:: call", {"d2r-engine/tools/iridia-source-bootstrap/wgpu-hal-30.0.1.edits.json": edit(
        "structured_zstd::encoding::compress_slice_to_vec(b, L)", "zstd::bulk::compress(b, L).unwrap()")},
     ["zstd-path"]),
    ("a patch inserts [dependencies.zstd]", {"d2r-engine/tools/iridia-source-bootstrap/wgpu-hal-30.0.1.edits.json": edit(
        "[dependencies.structured-zstd]", "[dependencies.zstd]")},
     ["zstd-standin"]),
    ("a patch inserts a d2r-zstd rename", {"d2r-engine/tools/iridia-source-bootstrap/wgpu-hal-30.0.1.edits.json": edit(
        "[dependencies.structured-zstd]", '[dependencies.z]\\npackage = \\"d2r-zstd\\"')},
     ["zstd-standin"]),
    ("a dev tool may not alias libzstd as zstd (no allowlist)", {"d2r-engine/tools/parity-tool/src/main.rs":
        "use libzstd as zstd;\nfn f(b: &[u8]) { zstd::decode_all(b).unwrap(); }\n"},
     ["zstd-path"]),
    ("renamed zstd-sys in a target table", {"d2r-client/Cargo.toml": edit('windows = "=0.62.2"\n', 'windows = "=0.62.2"\nzs = { package = "zstd-sys", version = "2" }\n')},
     ["manifest-crate"]),
    ("zstandard as a dev-dependency", {"d2r-engine/crates/d2r-assets/Cargo.toml": append('\n[dev-dependencies]\nzstandard = "0.1"\n')},
     ["manifest-crate"]),
    ("cc build-dependency comes back", {"d2r-engine/crates/d2r-assets/Cargo.toml": append('\n[build-dependencies]\ncc = "=1.2.57"\n')},
     ["cc-build-dep"]),
    ("cc build-dependency through the workspace", {
        "d2r-engine/Cargo.toml": edit('serde = "=1.0.229"\n', 'serde = "=1.0.229"\ncc = "=1.2.57"\n'),
        "d2r-engine/crates/d2r-assets/Cargo.toml": append('\n[build-dependencies]\ncc.workspace = true\n')},
     ["cc-build-dep", "cc-build-dep"]),
    ("cmake as a target build-dependency", {"d2r-client/Cargo.toml": append("\n[target.'cfg(windows)'.build-dependencies]\ncmake = \"0.1\"\n")},
     ["cc-build-dep"]),
    ("cc as a normal dependency is not a build tool use", {"d2r-client/Cargo.toml": edit('windows = "=0.62.2"', 'windows = "=0.62.2"\ncc = "1"')},
     []),
    ("build.rs compiles C++ again", {
        "d2r-engine/crates/d2r-assets/build.rs": 'fn main() {\n    cc::Build::new().cpp(true).file("codec/x.cpp").compile("x");\n}\n'},
     ["build-script-c"]),
    ("build.rs runs cl.exe", {"d2r-client/build.rs": append('fn x() { std::process::Command::new("cl.exe").arg("/c").status().unwrap(); }\n')},
     ["build-script-c"]),
    ("custom build script path", {
        "d2r-engine/crates/d2r-map/Cargo.toml": edit('version = "0.1.0"', 'version = "0.1.0"\nbuild = "tools/gen.rs"'),
        "d2r-engine/crates/d2r-map/tools/gen.rs": "fn main() { cmake::build(\"lib\"); }\n"},
     ["build-script-c"]),
    ("a rustc version probe is fine", {"d2r-client/build.rs": append('fn v() { std::process::Command::new("rustc").arg("-vV"); }\n')},
     []),
    ("bitknit.cpp comes back", {"d2r-engine/crates/d2r-assets/codec/bitknit.cpp":
        'extern "C" int d2r_bitknit_decode(const unsigned char* i, size_t n, unsigned char* o, size_t e) noexcept { return 0; }\n'},
     ["bitknit-cpp", "bitknit-cpp"]),
    ("d2r_bitknit_decode extern in Rust", {"d2r-engine/crates/d2r-assets/src/gr2.rs": append(
        'unsafe extern "C" {\n    fn d2r_bitknit_decode(input: *const u8, size: usize, output: *mut u8, expected: usize) -> i32;\n}\n')},
     ["bitknit-cpp"]),
    # BLAKE3 not used at all; registry blake3 still rejected (blake3-registry); lblake3 is a denied crate.
    ("workspace blake3 back to the registry crate", {"d2r-engine/Cargo.toml": edit('twox-hash = { version = "=2.1.5", default-features = false, features = ["std", "xxhash3_64"] }', 'blake3 = { version = "1.8.7", features = ["pure"] }')},
     ["blake3-registry"]),
    ("a crate pins registry blake3", {"d2r-engine/crates/d2r-map/Cargo.toml": edit("twox-hash.workspace = true", 'blake3 = { version = "1.8.7", features = ["pure"] }')},
     ["blake3-registry"]),
    ("registry blake3 renamed", {"d2r-client/Cargo.toml": append('\n[dependencies.b3]\npackage = "blake3"\nversion = "1.8"\n')},
     ["blake3-registry"]),
    ("registry blake3 back in a lock", {"d2r-client/Cargo.lock": append(
        '\n[[package]]\nname = "blake3"\nversion = "1.8.8"\nsource = "registry+https://github.com/rust-lang/crates.io-index"\n')},
     ["blake3-registry"]),
    ("a blake3 patch comes back", {"d2r-client/Cargo.toml": append('blake3 = { path = "../vendor/blake3-1.8.7" }\n')},
     ["blake3-registry"]),
    ("the old blake3 shim comes back by path", {"d2r-engine/crates/d2r-map/Cargo.toml": edit("twox-hash.workspace = true", 'blake3 = { version = "1.8.99", path = "../blake3-lblake3", default-features = false }')},
     ["blake3-registry"]),
    ("lblake3 comes back at the workspace", {"d2r-engine/Cargo.toml": edit('twox-hash = { version = "=2.1.5", default-features = false, features = ["std", "xxhash3_64"] }', 'twox-hash = { version = "=2.1.5", default-features = false, features = ["std", "xxhash3_64"] }\nlblake3 = { version = "=0.3.0", default-features = false, features = ["std"] }')},
     ["manifest-crate"]),
    ("lblake3 comes back in a crate", {"d2r-engine/crates/d2r-map/Cargo.toml": edit("twox-hash.workspace = true", 'lblake3 = { version = "=0.3.0", default-features = false }')},
     ["manifest-crate"]),
    ("lblake3 renamed in the client", {"d2r-client/Cargo.toml": append('\n[dependencies.lb]\npackage = "lblake3"\nversion = "=0.3.0"\n')},
     ["manifest-crate"]),
    ("lblake3 back in a lock", {"d2r-es/Cargo.lock": '\n[[package]]\nname = "lblake3"\nversion = "0.3.0"\nsource = "registry+https://github.com/rust-lang/crates.io-index"\n'},
     ["lock-crate"]),
    ("twox-hash in another crate is fine", {"d2r-client/Cargo.toml": append('\n[dev-dependencies]\ntwox-hash = { version = "=2.1.5", default-features = false, features = ["xxhash3_64"] }\n')},
     []),
    ("rotaryengine in a lock", {"d2r-engine/Cargo.lock": append('\n[[package]]\nname = "rotaryengine"\nversion = "0.1.15"\nsource = "registry+x"\n')},
     ["lock-crate"]),
    ("mimalloc comes back in the client", {
        "d2r-client/Cargo.toml": edit('rusty_alloc-api = { version = "=2.7.0", optional = true }', 'mimalloc = { version = "=0.1.52", default-features = false, optional = true }'),
        "d2r-client/Cargo.lock": append('\n[[package]]\nname = "mimalloc"\nversion = "0.1.52"\nsource = "registry+x"\n'
                                        '\n[[package]]\nname = "libmimalloc-sys"\nversion = "0.1.49"\nsource = "registry+x"\n')},
     ["lock-crate", "lock-crate", "manifest-crate"]),
    ("libmimalloc-sys renamed in an engine crate", {"d2r-engine/crates/d2r-map/Cargo.toml": append(
        "\n[target.'cfg(windows)'.dependencies]\nmi = { package = \"libmimalloc-sys\", version = \"0.1\" }\n")},
     ["manifest-crate"]),
    ("a dev tool may not hold libzstd, registry blake3, cc and C++ (no allowlist)", {
        "d2r-engine/tools/parity-tool/Cargo.toml": TOOL_TOML,
        "d2r-engine/tools/parity-tool/Cargo.lock": TOOL_LOCK,
        "d2r-engine/tools/parity-tool/build.rs": TOOL_BUILD,
        "d2r-engine/tools/parity-tool/oracle/oracle.cpp": 'extern "C" int oracle_decode();\n',
        "d2r-engine/tools/parity-tool/src/main.rs": 'unsafe extern "C" { fn d2r_bitknit_decode(); }\n'},
     ["manifest-crate", "blake3-registry", "cc-build-dep", "build-script-c", "lock-crate", "bitknit-cpp"]),
    ("d2r-server workspace is checked too", {
        "d2r-server/Cargo.toml": '[package]\nname = "d2r-server"\nversion = "0.1.0"\n[workspace]\n[dependencies]\nstormlib-rs = "=0.0.3"\nzstd = "0.13"\n'},
     ["manifest-crate"]),
]


def materialize(root: Path, diff: dict) -> None:
    for rel, text in BASE.items():
        p = root / rel
        p.parent.mkdir(parents=True, exist_ok=True)
        p.write_text(text, encoding="utf-8")
    for rel, change in diff.items():
        p = root / rel
        if change is None:
            p.unlink()
            continue
        old = p.read_text(encoding="utf-8") if p.exists() else ""
        new = change(old) if callable(change) else change
        p.parent.mkdir(parents=True, exist_ok=True)
        p.write_text(new, encoding="utf-8")


def main():
    check("no path is allowlisted", g.ALLOW, ())
    for name, diff, want in DIFFS:
        d = Path(tempfile.mkdtemp(prefix="ndg-"))
        try:
            materialize(d, diff)
            got = g.check(d)
            check(name, sorted(x["rule"] for x in got), sorted(want))
            if sorted(x["rule"] for x in got) != sorted(want):
                for x in got:
                    print(f"     {x}")
        finally:
            shutil.rmtree(d, ignore_errors=True)
    # The layout holding this checkout (d2r-client and its sibling workspaces) must be clean; a lone clone checks itself.
    layout = HERE.parents[1]
    repo = layout if (layout / "d2r-engine" / "Cargo.toml").is_file() else HERE.parent
    got = g.check(repo)
    check(f"this checkout is clean ({repo}, workspaces {g.tops(repo)})", [(x["rule"], x["path"]) for x in got], [])


main()
print(f"{'FAILED ' + str(len(fails)) if fails else 'all passed'}")
sys.exit(1 if fails else 0)
