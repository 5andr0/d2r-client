"""CPU tests for the translator source guard (tools/translator_source.py): check, match, write_pin and the
rust-toolchain.toml comparison, on two throwaway git repositories (an engine and its public export).

    python -I scripts/test_translator_source.py
"""
import importlib.util
import json
import subprocess
import sys
import tempfile
from pathlib import Path

HERE = Path(__file__).resolve().parent
fails = []


def load(name, path):
    spec = importlib.util.spec_from_file_location(name, path)
    mod = importlib.util.module_from_spec(spec)
    sys.modules[name] = mod
    spec.loader.exec_module(mod)
    return mod


def check(name, got, want):
    ok = got == want
    print(("ok   " if ok else "FAIL ") + f"{name}: {got!r}" + ("" if ok else f" (want {want!r})"))
    if not ok:
        fails.append(name)


TS = load("translator_source", HERE.parent / "tools/translator_source.py")
ID = ["-c", "user.name=t", "-c", "user.email=t@users.noreply.github.com", "-c", "commit.gpgsign=false"]


def git(repo, *args):
    return subprocess.run(["git", *ID, "-C", str(repo), *args], check=True, capture_output=True, text=True).stdout.strip()


def write(root, files):
    for rel, text in files.items():
        p = root / rel
        p.parent.mkdir(parents=True, exist_ok=True)
        p.write_text(text, encoding="utf-8", newline="\n")


def commit(repo, msg):
    git(repo, "add", "-A")
    git(repo, "commit", "-q", "-m", msg)
    return git(repo, "rev-parse", "HEAD")


TOOLCHAIN = '[toolchain]\nchannel = "1.99.1"\n'
ROOT = '[workspace]\n\n[patch.crates-io]\niridia = { git = "https://github.com/5andr0/iridia", rev = "aa" }\n'


def manifest(name, lic):
    return f'[package]\nname = "{name}"\n{lic}\n\n[features]\ndefault = ["renderer"]\n'


with tempfile.TemporaryDirectory() as tmp:
    engine, public = Path(tmp, "engine"), Path(tmp, "public")
    for r in (engine, public):
        r.mkdir()
        git(r, "init", "-q", "-b", "main")
    files = {"Cargo.toml": ROOT, "rust-toolchain.toml": TOOLCHAIN}
    for pkg in TS.PACKAGES:
        files[f"{pkg}/Cargo.toml"] = manifest(pkg.rsplit("/", 1)[-1], 'license.workspace = true')
        files[f"{pkg}/src/lib.rs"] = f"// {pkg}\n"
    write(engine, files)
    e1 = commit(engine, "engine 1")
    listed = sorted(f for f in files if TS.package_of(f))
    write(public, {"Cargo.toml": ROOT, "rust-toolchain.toml": TOOLCHAIN,
                   "SOURCE.json": json.dumps({"schema": TS.SCHEMA, "files": listed})})

    def export(rev, msg):
        TS.main(["export", "--engine", str(engine), "--engine-rev", rev, "--public", str(public)])
        return commit(public, msg)

    p1 = export(e1, "export 1")
    check("export 1 matches engine 1", TS.check(engine, e1, public, p1), [])
    check("public manifest licence and empty defaults",
          (public / "crates/d2r-shader-iridia/Cargo.toml").read_text(encoding="utf-8").splitlines()[2:6],
          ['license = "AGPL-3.0-or-later"', "", "[features]", "default = []"])

    write(engine, {"crates/d2r-shader-client/src/lib.rs": "// changed\n"})
    e2 = commit(engine, "engine 2")
    problems = TS.check(engine, e2, public, p1)
    check("engine 2 diverges from export 1", any("crates/d2r-shader-client/src/lib.rs" in p for p in problems), True)
    check("no export of engine 2 yet", TS.match(engine, e2, public, "main"), None)
    p2 = export(e2, "export 2")
    check("match finds export 2", TS.match(engine, e2, public, "main"), p2)
    check("match still finds export 1 for engine 1", TS.match(engine, e1, public, "main"), p1)

    write(engine, {"rust-toolchain.toml": '[toolchain]\nchannel = "1.99.2"\n'})
    e3 = commit(engine, "engine 3 toolchain")
    check("toolchain drift is reported", TS.check(engine, e3, public, p2),
          ['rust-toolchain.toml channel: engine 1.99.2 != public 1.99.1'])

    check("audit accepts an exact toolchain", [f for f in TS.audit(public, None) if "toolchain" in f], [])
    write(public, {"rust-toolchain.toml": '[toolchain]\nchannel = "stable"\n'})
    commit(public, "moving channel")
    check("audit refuses a moving toolchain channel", [f for f in TS.audit(public, None) if "toolchain" in f],
          ["rust-toolchain.toml: channel 'stable' is not an exact release (x.y.z)"])

    client = Path(tmp, "client")
    client.mkdir()
    pin = ('# comment rev = "keep"\n[translator]\nrepository = "https://github.com/5andr0/dxbc-shader-translator"\n'
           f'rev = "{p1}"\nengine_rev = "{e1}"\n')
    write(client, {TS.PIN_FILE: pin})
    TS.write_pin(client, p2, e2)
    check("write_pin moves rev and engine_rev only", (client / TS.PIN_FILE).read_text(encoding="utf-8"),
          pin.replace(p1, p2).replace(e1, e2))
    check("read_pin reads the new pin", TS.read_pin(client)["rev"], p2)

print(f"{len(fails)} failure(s)" if fails else "all ok")
sys.exit(1 if fails else 0)
