"""CPU tests for the d2-server.exe of the playtest packages (tcpip-package): scripts/package_server.py (the release
folder, the Cargo.toml pins, the licences of a synthetic d2-server layout, the stage and its refusals, the manifest lines,
the build host command) and the packager's use of it (scripts/package_playtest.py: d2-server.exe and licenses/d2-server/
in the package entries, the versioned TCP/IP presets).

    python -I scripts/test_package_server.py
"""
import contextlib
import hashlib
import importlib.util
import io
import json
import os
import re
import shutil
import subprocess
import sys
import tarfile
import tempfile
import zipfile
from pathlib import Path
from unittest.mock import patch

HERE = Path(__file__).resolve().parent
fails = []


def load(name):
    spec = importlib.util.spec_from_file_location(name, HERE / f"{name}.py")
    mod = importlib.util.module_from_spec(spec)
    sys.modules[name] = mod  # dataclasses look their module up
    spec.loader.exec_module(mod)
    return mod


def check(name, got, want):
    ok = got == want
    print(("ok   " if ok else "FAIL ") + f"{name}: {got!r}"[:200] + ("" if ok else f" (want {want!r})"))
    if not ok:
        fails.append(name)


def refused(name, fn, needle):
    try:
        fn()
        check(name, "accepted", f"refused with {needle!r}")
    except SystemExit as e:
        check(name, needle in str(e), True)
        if needle not in str(e):
            print(f"     message: {e}")
        return str(e)


def sha(b):
    return hashlib.sha256(b).hexdigest()


def write(p: Path, data):
    p.parent.mkdir(parents=True, exist_ok=True)
    p.write_bytes(data.encode() if isinstance(data, str) else data)


def git(d: Path, *args):
    subprocess.run(["git", "-C", str(d), "-c", "user.name=t", "-c", "user.email=t@t", "-c", "core.autocrlf=false",
                    *args], check=True, capture_output=True)


PL = load("package_licences")
PS = load("package_server")
PP = load("package_playtest")
REG = PL.REGISTRY
REV = "fb4d41d5b86017f5ffbfb8837a620f1082007d79"
PROTO = "89f10498fc9f5355e5cafecaf16fa4c14d2747d0"
CASC = "ada365cbdb53d823afef0359b4d26d12a4d2f8d2"
EXE = b"MZ d2-server test exe"

# --- REVISION ---
check("revision parsed", PS.parse_revision(f"{REV} 2026-12-12T05:40:38+00:00\n"), (REV, "2026-12-12T05:40:38+00:00"))
refused("revision: short sha", lambda: PS.parse_revision("fb4d41d5 2026-12-12T05:40:38+00:00"), "REVISION is not")
refused("revision: no time", lambda: PS.parse_revision(REV), "REVISION is not")
check("wants: prefix, full, none, too short", [PS.wants(REV, w) for w in ("fb4d41d", REV, None, "fb4d", "0123456")],
      [True, True, True, False, False])


# --- the release folder of release-win.sh ---
def release(d: Path, revision=f"{REV} 2026-12-12T05:40:38+00:00\n", exe=EXE, copy=EXE, copy_name=f"d2-server-{REV[:8]}.exe"):
    shutil.rmtree(d, ignore_errors=True)
    d.mkdir(parents=True)
    if revision is not None:
        write(d / "REVISION", revision)
    if exe is not None:
        write(d / "d2-server.exe", exe)
    if copy is not None:
        write(d / copy_name, copy)
    return d


with tempfile.TemporaryDirectory() as t:
    rel = Path(t) / "release"
    r = PS.read_release(release(rel))
    check("release: revision, time, exe, copy", (r["revision"], r["built_utc"], r["exe"], r["copy"]),
          (REV, "2026-12-12T05:40:38+00:00", EXE, f"d2-server-{REV[:8]}.exe"))
    check("release: REVISION verbatim", r["revision_text"], f"{REV} 2026-12-12T05:40:38+00:00\n".encode())
    check("release: wanted revision", PS.read_release(release(rel), REV[:9])["revision"], REV)
    # an older copy of another revision next to the current one is ignored
    release(rel)
    write(rel / "d2-server-0ed86546.exe", b"older")
    check("release: other copies ignored", PS.read_release(rel)["copy"], f"d2-server-{REV[:8]}.exe")
    refused("release: no REVISION", lambda: PS.read_release(release(rel, revision=None)), "REVISION is missing")
    refused("release: bad REVISION", lambda: PS.read_release(release(rel, revision="main\n")), "REVISION is not")
    refused("release: other revision", lambda: PS.read_release(release(rel), "0ed86546"), "run ~/srvroot/release-win.sh 0ed86546")
    refused("release: no exe", lambda: PS.read_release(release(rel, exe=None)), "d2-server.exe is missing")
    refused("release: no copy of the revision", lambda: PS.read_release(release(rel, copy_name="d2-server-0ed86546.exe")),
            "no d2-server-<short>.exe of REVISION")
    refused("release: copy differs (mid-run)", lambda: PS.read_release(release(rel, copy=b"MZ other")),
            "is not d2-server-fb4d41d5.exe")

# --- Cargo.toml pins ---
TOML = f"""[package]
name = "d2-server"
license = "AGPL-3.0-or-later"
[workspace.dependencies]
d2-gs = {{ git = "https://github.com/5andr0/d2-proto", rev = "{PROTO}", default-features = false }}
d2-bits = {{ git = "https://github.com/5andr0/d2-proto", rev = "{PROTO}" }}
casc-reader = {{ git = "https://github.com/5andr0/casc-reader-rs", rev = "{CASC}" }}
ctrlc = "=3.5.2"
[dependencies]
d2-gs = {{ workspace = true }}
casc-reader = {{ workspace = true }}
"""
check("pins from the workspace table", PS.cargo_pins(TOML), {"d2-proto": PROTO, "casc-reader-rs": CASC})
refused("pins: two d2-proto revisions", lambda: PS.cargo_pins(TOML.replace(f'd2-bits = {{ git = "https://github.com/5andr0/d2-proto", rev = "{PROTO}"',
                                                                           f'd2-bits = {{ git = "https://github.com/5andr0/d2-proto", rev = "{CASC}"')),
        "pins d2-proto")
refused("pins: no casc-reader-rs", lambda: PS.cargo_pins(TOML.replace("casc-reader-rs", "other")), "pins casc-reader-rs nowhere")


# --- licences of a synthetic d2-server layout ---
def layout(root: Path) -> dict:
    s, p, c = root / "d2-server", root / "d2-proto", root / "casc-reader-rs"
    write(s / "LICENSE", "GNU AFFERO GENERAL PUBLIC LICENSE\nVersion 3\n")
    write(s / "NOTICE.md", "# Notices\nRedivivus MIT\n")
    write(s / "PROVENANCE.md", "not a notice\n")
    write(s / "Cargo.toml", TOML)
    write(s / "deny.toml", "[[licenses.clarify]]\ncrate = \"oddlic\"\nexpression = \"MIT\"\nlicense-files = []\n")
    write(s / "Cargo.lock", "version = 4\n")
    write(s / "crates/d2-server-game/Cargo.toml", "[package]\nname = \"d2-server-game\"\n")
    write(p / "LICENSE", "GNU AFFERO GENERAL PUBLIC LICENSE\n")
    write(p / "NOTICE.md", "# d2-proto notices\n")
    write(p / "crates/d2-gs/Cargo.toml", "[package]\nname = \"d2-gs\"\n")
    write(c / "LICENSE", "MIT License\n\nCopyright (c) casc-reader-rs\n")
    write(c / "NOTICE.md", "# casc-reader notices\n")
    write(c / "Cargo.toml", "[package]\nname = \"casc-reader\"\n")
    for d in (s, p, c):
        git(d, "init", "-q")
        git(d, "add", "-A")
        git(d, "commit", "-q", "-m", "init")
    reg = root / "registry"
    write(reg / "ctrlc-3.5.2/LICENSE-MIT", "MIT License\n\nCopyright (c) ctrlc\n")
    write(reg / "ctrlc-3.5.2/LICENSE-APACHE", "Apache License 2.0\n")
    write(reg / "ctrlc-3.5.2/Cargo.toml", "")
    for d in ("nofile-0.1.0", "oddlic-1.0.0", "gplcrate-1.0.0", "devonly-1.0.0"):
        write(reg / d / "Cargo.toml", "")

    def pkg(name, version, licence, manifest, source=None, **kw):
        return {"id": f"{source or 'path'}#{name}@{version}", "name": name, "version": version, "license": licence,
                "license_file": None, "manifest_path": str(manifest), "source": source,
                "repository": f"https://example.org/{name}", "authors": ["A"], "targets": [{"kind": kw.get("kind", ["lib"])}]}

    P = {
        "d2-server": pkg("d2-server", "0.1.0", "AGPL-3.0-or-later", s / "Cargo.toml", kind=["bin"]),
        "d2-server-game": pkg("d2-server-game", "0.1.0", "AGPL-3.0-or-later", s / "crates/d2-server-game/Cargo.toml"),
        "d2-gs": pkg("d2-gs", "0.1.0", "AGPL-3.0-or-later", p / "crates/d2-gs/Cargo.toml"),
        "casc-reader": pkg("casc-reader", "0.1.0", "MIT", c / "Cargo.toml"),
        "ctrlc": pkg("ctrlc", "3.5.2", "MIT OR Apache-2.0", reg / "ctrlc-3.5.2/Cargo.toml", REG),
        "nofile": pkg("nofile", "0.1.0", "MIT", reg / "nofile-0.1.0/Cargo.toml", REG),
        "oddlic": pkg("oddlic", "1.0.0", "", reg / "oddlic-1.0.0/Cargo.toml", REG),
        "gplcrate": pkg("gplcrate", "1.0.0", "GPL-3.0-only", reg / "gplcrate-1.0.0/Cargo.toml", REG),
        "devonly": pkg("devonly", "1.0.0", "GPL-3.0-only", reg / "devonly-1.0.0/Cargo.toml", REG),
    }

    def meta(edges):
        nodes = {}
        for a, b, kind in edges:
            nodes.setdefault(P[a]["id"], []).append({"name": b, "pkg": P[b]["id"], "dep_kinds": [{"kind": kind, "target": None}]})
        names = {x for a, b, _k in edges for x in (a, b)} | {"d2-server", "d2-server-game"}
        return {"packages": [P[n] for n in sorted(names)], "workspace_members": [P["d2-server"]["id"], P["d2-server-game"]["id"]],
                "workspace_root": str(s),
                "resolve": {"root": None, "nodes": [{"id": P[n]["id"], "deps": nodes.get(P[n]["id"], [])} for n in sorted(names)]}}

    edges = [("d2-server", x, None) for x in ("d2-server-game", "d2-gs", "casc-reader", "ctrlc", "nofile", "oddlic")]
    edges += [("d2-server", "devonly", "dev")]
    return {"ok": meta(edges), "gpl": meta(edges + [("d2-server-game", "gplcrate", None)])}


RECORD = {"sources": {"d2-server": REV, "d2-proto": PROTO, "casc-reader-rs": CASC}, "built_utc": "2026-12-12T05:40:38+00:00",
          "exe": {"sha256": sha(EXE), "bytes": len(EXE)}}

with tempfile.TemporaryDirectory() as t:
    root = Path(t)
    metas = layout(root)
    tree = PS.ServerTree(root)
    files = PS.licences(tree, metas["ok"], RECORD)
    D = PS.LICENCE_DIR
    check("licence files", sorted(files), sorted(f"{D}/{n}" for n in (
        "LICENSE.txt", "README.txt", "crates.txt", "crate-licences.txt", "standard-licences/MIT.txt",
        "notices/d2-server/NOTICE.md", "notices/d2-proto/NOTICE.md", "notices/casc-reader-rs/NOTICE.md")))
    tx = {k: v.decode() for k, v in files.items()}
    check("licence: d2-server's LICENSE", tx[f"{D}/LICENSE.txt"], "GNU AFFERO GENERAL PUBLIC LICENSE\nVersion 3\n")
    readme = tx[f"{D}/README.txt"]
    check("readme: licence, revisions, digest", (
        "licensed under AGPL-3.0-or-later" in readme, f"d2-server {REV}" in readme, f"d2-proto {PROTO}" in readme,
        f"casc-reader-rs {CASC}" in readme, f"SHA-256 {sha(EXE)}" in readme, "Play.cmd --tcpip" in readme), (True,) * 6)
    crates = tx[f"{D}/crates.txt"]
    check("crates: own crates by repository", ("d2-gs 0.1.0 | AGPL-3.0-or-later | https://example.org/d2-gs | d2-proto crates/d2-gs | own" in crates,
                                              "d2-server-game 0.1.0 | AGPL-3.0-or-later | https://example.org/d2-server-game | d2-server crates/d2-server-game | own" in crates),
          (True, True))
    check("crates: casc-reader is third-party from the sibling", "casc-reader 0.1.0 | MIT | https://example.org/casc-reader | casc-reader-rs .\n" in crates, True)
    check("crates: clarified licence", "oddlic 1.0.0 | MIT | https://example.org/oddlic | crates.io | clarified" in crates, True)
    check("crates: dev dependency not listed", "devonly" in crates, False)
    check("crates: header points into the folder", ("../" in crates.split("\n\n")[0], "crate-licences.txt" in crates), (False, True))
    cl = tx[f"{D}/crate-licences.txt"]
    check("crate texts: both ctrlc files, casc-reader's LICENSE, standard stanza", (
        "===== ctrlc 3.5.2 : LICENSE-APACHE" in cl, "===== ctrlc 3.5.2 : LICENSE-MIT" in cl,
        "===== casc-reader 0.1.0 : LICENSE =====\nMIT License" in cl,
        "===== nofile 0.1.0 : standard licence text" in cl, "===== d2-gs" in cl), (True, True, True, True, False))
    check("notices: PROVENANCE.md is not a notice", any("PROVENANCE" in f for f in files), False)
    refused("licences: a GPL third-party crate", lambda: PS.licences(tree, metas["gpl"], RECORD), "gplcrate 1.0.0 (GPL-3.0-only)")
    check("licences deterministic", PS.licences(PS.ServerTree(root), metas["ok"], RECORD) == files, True)

    # --- the stage ---
    rel = release(root / "release")
    rel_r = PS.read_release(rel)
    stage = root / "stage"
    write(stage / "licenses/d2-server/stale.txt", "old stage")
    m = PS.write_stage(stage, rel_r, RECORD["sources"], files, 7)
    check("stage: stale files replaced", (stage / "licenses/d2-server/stale.txt").exists(), False)
    got, exe, lic = PS.load_stage(stage)
    check("stage: round trip", (got == m, exe == EXE, lic == files, got["revision"], got["exe"]["release_copy"]),
          (True, True, True, REV, f"d2-server-{REV[:8]}.exe"))
    check("stage: wanted revision", PS.load_stage(stage, REV[:8])[0]["revision"], REV)
    # CI verifies a local stage without a build host. Only fetch needs SSH.
    with patch.dict(os.environ, {}, clear=True), patch.object(subprocess, "run") as ssh:
        check("verify without VPS", PS.main(["verify", str(stage), "--rev", REV]), 0)
        fetch_args = ["fetch", "--out", str(root / "download")]
        refused("fetch requires host", lambda: PS.main(fetch_args), "D2_BUILD_HOST")
        for invalid in ("  ", "-option", "bad host"):
            os.environ["D2_BUILD_HOST"] = invalid
            refused("fetch refuses invalid host", lambda: PS.main(fetch_args), "--vps")
        check("no SSH without host", ssh.call_count, 0)
        os.environ["D2_BUILD_HOST"] = "env.invalid"
        archive = io.BytesIO()
        with tarfile.open(fileobj=archive, mode="w") as tar:
            tar.add(stage, arcname=".")
        ssh.return_value = subprocess.CompletedProcess([], 0, archive.getvalue(), b"")
        check("fetch with env", PS.main(fetch_args), 0)
        check("env destination", ssh.call_args.args[0][:2], ["ssh", "env.invalid"])
        ssh.return_value = subprocess.CompletedProcess([], 19, b"", b"private diagnostic")
        with contextlib.redirect_stderr(io.StringIO()) as stderr:
            failure = refused("fetch fails cleanly", lambda: PS.main([*fetch_args, "--vps", "user@private.invalid"]), "exit 19")
        check("argument wins", ssh.call_args.args[0][:2], ["ssh", "user@private.invalid"])
        check("no host or remote stderr", "private" in (failure or "") + stderr.getvalue(), False)
        check("failed fetch preserves stage", PS.load_stage(root / "download")[0] == m, True)
    lines = PS.manifest_lines(m)
    check("manifest lines", lines, [f"server-sha256 {sha(EXE)}", f"source d2-server {REV}", f"source d2-server/d2-proto {PROTO}",
                                    f"source d2-server/casc-reader-rs {CASC}"])
    # the launcher's parse_manifest accepts these names and revisions (tools/d2r-realm/src/launch.rs)
    check("manifest lines fit the launcher", all(re.fullmatch(r"source [A-Za-z0-9._/-]+ [0-9a-f]{7,64}", line) for line in lines[1:])
          and re.fullmatch(r"server-sha256 [0-9a-f]{64}", lines[0]) is not None, True)
    rec = PS.build_record(stage, m)
    check("build record", (rec["revision"], rec["sha256"], rec["sources"]["d2-proto"], rec["licence_files"]), (REV, sha(EXE), PROTO, 8))

    def broken(name, change, needle, want=None):
        bad = root / f"bad-{name}"
        shutil.rmtree(bad, ignore_errors=True)
        shutil.copytree(stage, bad)
        change(bad)
        refused(f"stage refused: {name}", lambda: PS.load_stage(bad, want), needle)

    refused("stage refused: no stage", lambda: PS.load_stage(root / "nowhere"), "package_server.py fetch --out")
    broken("no exe", lambda d: (d / "d2-server.exe").unlink(), "d2-server.exe is missing")
    broken("exe changed", lambda d: write(d / "d2-server.exe", b"MZ d2-server other"), "is not the release build of REVISION")
    broken("REVISION of another build", lambda d: write(d / "REVISION", f"{'0' * 40} 2026-12-12T06:00:00+00:00\n"),
           "REVISION names d2-server 000000000000")
    broken("no REVISION", lambda d: (d / "REVISION").unlink(), "REVISION is missing")
    broken("other wanted revision", lambda d: None, "not the requested 0ed86546", want="0ed86546")
    broken("licence changed", lambda d: write(d / f"{D}/LICENSE.txt", "MIT\n"), "changed")
    broken("licence missing", lambda d: (d / f"{D}/crates.txt").unlink(), "missing")
    broken("extra licence file", lambda d: write(d / f"{D}/extra.txt", "x"), "does not list")
    broken("other schema", lambda d: write(d / PS.STAGE_JSON, json.dumps(dict(m, schema="x"))), "schema")

    # --- the packager: d2-server.exe at the ZIP root, its licences, the TCP/IP preset ---
    buf = io.BytesIO()
    with zipfile.ZipFile(buf, "w") as z:
        z.writestr("Play.cmd", "@echo off\r\n")
        z.writestr("d2-server.exe", b"old template server")
        z.writestr("licenses/README.txt", "old")
    presets = PP.realm_presets()
    for profile, flags in (("1.14d", "--tcpip"), ("3.4", "--tcpip --d2r --shared-stash")):
        name = f"Play-{profile}-TCPIP.cmd"
        check(f"{name} selects the expected TCP/IP mode",
              f'call "%~dp0Play.cmd" {flags}\r\n'.encode() in presets[name], True)
    check("packager replaces a template d2-server.exe", "d2-server.exe" in PP.REPLACED, True)
    # the DXC pair of a real template is checked against pinned hashes; this template has none
    dxc, PP.dxc_entries = PP.dxc_entries, lambda tz: {}
    try:
        out = PP.package_entries(zipfile.ZipFile(buf), {"d2-server.exe": exe, "d2r-realm.manifest": b"m"}, lic)
    finally:
        PP.dxc_entries = dxc
    names = dict(out)
    check("package: the stage's d2-server.exe replaces the template's", names.get("d2-server.exe"), EXE)
    check("package: licenses/d2-server/ from the stage", sorted(n for n in names if n.startswith("licenses/")), sorted(files))

# --- the build host command and the tool upload ---
cmd = PS.remote_command("srvroot", "fb4d41d5", "tools/env.sh")
check("remote: setup, lock, collect, tar", (cmd.startswith('set -e; . "$HOME/tools/env.sh"; '), "flock .lock" in cmd,
                                            "collect --server-root srvroot" in cmd, "--rev fb4d41d5" in cmd,
                                            "tar -C out -cf - ." in cmd), (True,) * 5)
check("remote: absolute setup script", PS.remote_command("srvroot", None, "/opt/env.sh").startswith('set -e; . "/opt/env.sh"; '), True)
check("remote: no setup script", PS.remote_command("srvroot", None).startswith('set -e; B='), True)
refused("remote: setup shell characters refused", lambda: PS.remote_command("srvroot", None, "env.sh; rm -rf ~"), "use a plain path")
refused("remote: shell characters refused", lambda: PS.remote_command("srvroot; rm -rf ~", None), "use a plain path")
refused("remote: bad revision refused", lambda: PS.remote_command("srvroot", "main"), "use a commit id")
with tarfile.open(fileobj=io.BytesIO(PS.tool_tar())) as tf:
    tn = tf.getnames()
check("tool upload", ("package_server.py" in tn, "package_licences.py" in tn, "licence-texts/MIT.txt" in tn), (True, True, True))

print(f"\n{len(fails)} failed" if fails else "\nall passed")
sys.exit(1 if fails else 0)
