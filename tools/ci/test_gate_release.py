"""Offline tests: python -I -B tools/ci/test_gate_release.py. No builds, executables or GPU."""
import contextlib
import io
import json
import os
from pathlib import Path
import struct
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch
import zipfile

sys.path.insert(0, str(Path(__file__).resolve().parent))
import gate_release as ci
import component_inventory
from test_component_inventory import (ComponentFixture, GATEWAY_REV, pe, synthetic_classic_save,
                                      synthetic_d2r_save, write)
from test_licence_inventory import LINKED_FORKS, changed_fork, install_reviewed_inputs

VERSION = "1.2.3-rc.1+build.03"
CLIENT, SERVER = "a" * 40, "b" * 40
BUILT = "2026-12-12T05:40:38Z"
sha = ci.package.sha


def changed_save(original, name="Hero"):
    data = bytearray(original)
    if name == "Hero":
        data[-1] ^= 1
    else:
        data[20:36] = name.encode().ljust(16, b"\0")
    struct.pack_into("<I", data, 12, ci.package.save_checksum(data))
    return bytes(data)


class ReleaseTests(ComponentFixture, unittest.TestCase):
    def setUp(self):
        install_reviewed_inputs(self)
        self.enterContext(contextlib.redirect_stdout(io.StringIO()))
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        runner = Path(temp.name).resolve()
        self.root = runner / "fresh job"
        self.base = self.root / "components"
        self.dist = self.root / "dist"
        self.env = dict(VERSION=VERSION, GITHUB_REF_NAME="v" + VERSION, GITHUB_SHA=CLIENT, SERVER_REV=SERVER,
                        GITHUB_RUN_ID="42", SERVER_TAG="v1.2.3", SERVER_SHA256="e" * 64,
                        GITHUB_WORKSPACE=str(runner), D2R_GATE_HOST="gate.invalid", D2R_GATE_PROFILE=str(runner / "profile"),
                        D2R_GPU_RUN_PY=str(runner / "gpu_run.py"), D2R_RELEASE_SAVES=str(runner / "saves"))
        self.enterContext(patch.dict(os.environ, self.env, clear=True))
        for key in ("D2R_GATE_PROFILE", "D2R_GPU_RUN_PY"):
            Path(self.env[key]).touch()
        self.saves = runner / "saves"
        classic_pins = {}
        d2r_pins = {}
        for i, name in enumerate(("Hero", "Alpha", "Bravo", "Charlie", "Delta", "Echo", "Foxtrot")):
            data = synthetic_classic_save(name, i)
            write(self.saves / ci.roster.CLASSIC_DIR / f"{name}.d2s", data)
            classic_pins[f"{name}.d2s"] = sha(data)
        for i, name in enumerate(("Hero", "Alpha", "Bravo", "Charlie", "Delta", "Echo", "MosaicSin", "TestWarlock")):
            data = synthetic_d2r_save(name, i)
            write(self.saves / ci.roster.D2R_DIR / f"{name}.d2s", data)
            d2r_pins[f"{name}.d2s"] = sha(data)
        self.enterContext(patch.object(ci.roster, "CLASSIC_SAVE_SHA256", classic_pins))
        self.enterContext(patch.object(ci.roster, "D2R_SAVE_SHA256", d2r_pins))
        self.packaged_pins = ci.roster.archive_hashes()
        repos = {"d2r-client": {"head": CLIENT, "pin": None}}
        for i, name in enumerate(sorted(ci.REPOS - repos.keys()), 1):
            repos[name] = {"head": str(i) * 40, "pin": str(i) * 40, "pin_matches": True}
        self.src = {"primary": "d2r-client", "repos": repos, "forks": LINKED_FORKS | {"unlinked": "2" * 40},
                    "problems": []}
        self.sources = ci.layout.flat(self.src)
        self.enterContext(patch.object(ci.layout, "sources", return_value=self.src))
        self.status = {}
        self.real_git = ci.layout.git
        self.git = self.enterContext(patch.object(ci.layout, "git", side_effect=self.git_command))
        self.tag = ""
        self.run = self.enterContext(patch.object(ci.subprocess, "run", side_effect=self.child))
        self.calls = []
        self.failed_script = None
        self.wrong_verdict = {}
        self.wrong_zip = {}
        self.change_build = None
        self.change_manifest = None
        self.change_package = None
        self.change_output = None
        self.make_components(BUILT)
        os.environ["SERVER_MEMBERS_SHA256"] = self.env["SERVER_MEMBERS_SHA256"]
        os.environ["GATEWAY_SHA256"] = self.env["GATEWAY_SHA256"]
        component_inventory.stage(self.root, self.env)
        self.build = json.loads((self.base / "build.json").read_bytes())

    def git_command(self, repo, command, *args, check=True):
        if command == "status":
            self.assertTrue(check)
            self.assertEqual(args, ("--porcelain", "--untracked-files=all"))
            return self.status.get(repo.name, "")
        return self.tag

    def write_build(self):
        (self.base / "build.json").write_text(json.dumps(self.build), encoding="utf-8")

    def reject_rehashed_download(self, reason):
        # Model a replacement artifact with self-consistent transport metadata.
        path = self.base / "build.json"
        self.build["sha256"] = {p.relative_to(self.base).as_posix(): sha(p.read_bytes())
                                for p in self.base.rglob("*") if p.is_file() and p != path}
        self.build["d2_server"]["stage_json_sha256"] = sha(self.server_json.read_bytes())
        self.write_build()
        original = path.read_bytes()
        with self.assertRaisesRegex(ci.Refused, reason):
            ci.release(self.root)
        self.assertEqual(path.read_bytes(), original)
        self.run.assert_not_called()
        self.assertFalse(self.dist.exists())

    def child(self, cmd, **kwargs):
        self.assertFalse(self.dist.exists())
        script, args = cmd[5].name, cmd[6:]
        self.calls.append(script)
        output = None

        def option(key):
            return args[args.index(key) + 1]

        self.assertEqual(option("--worktree"), self.root)
        self.assertEqual(option("--target-dir"), self.base / "target")
        self.assertEqual(option("--server-stage"), self.base / "d2-server-stage")
        self.assertEqual(option("--server-rev"), SERVER)
        self.assertEqual(option("--companions"), self.base / "runtime")
        self.assertEqual(option("--gateway-rev"), GATEWAY_REV)
        self.assertEqual(option("--gateway-sha256"), self.env["GATEWAY_SHA256"])
        if script == "release_gate.py":
            self.assertEqual(kwargs["stderr"], subprocess.STDOUT)
            kwargs["stdout"].write(b"private host diagnostics")
            self.assertEqual(args[0], "run")
            self.assertIn("--skip-build", args)
            self.assertEqual(option("--legs"), "sfab")
            self.assertEqual(option("--profile"), Path(self.env["D2R_GATE_PROFILE"]))
            self.assertEqual(option("--realm-host"), self.env["D2R_GATE_HOST"])
            self.out = option("--out-root")
            server = self.build["d2_server"]
            verdict = {"schema": ci.gate.SCHEMA, "result": "pass", "legs": "sfab", "commit": CLIENT,
                       "sources": self.sources, "client_sha256": sha(pe("d2r-client.exe")),
                       "dxcompiler_sha256": sha(pe("dxcompiler.dll")),
                       "gateway_rev": GATEWAY_REV, "gateway_sha256": self.env["GATEWAY_SHA256"],
                       "translator_sha256": sha(pe("dxbc-shader-translator.exe")), "realm_sha256": sha(pe("d2r-realm.exe")),
                       "server": {"result": "pass", **{k: server[k] for k in (
                           "revision", "built_utc", "stage_json_sha256", "sha256", "sources", "bytes")}}}
            verdict.update(self.wrong_verdict)
            write(self.out / CLIENT / "verdict.json", json.dumps({k: v for k, v in verdict.items() if v is not None}).encode())
        else:
            self.assertEqual(script, "package_playtest.py")
            self.assertIn("--ci-checked-sha256", args)
            self.assertEqual(kwargs["stdout"], subprocess.PIPE)
            kwargs["stderr"].write(b"private package diagnostics")
            self.assertEqual(option("--gate-root"), self.out)
            self.assertEqual(option("--saves"), Path(self.env["D2R_RELEASE_SAVES"]))
            self.assertNotIn("--override-gate", args)
            self.assertEqual(args[0], VERSION)
            with zipfile.ZipFile(args[1]) as z:
                self.assertEqual(set(z.namelist()), set(ci.licences.dxc_pins()))
                self.assertEqual(set(ci.licences.DXC_FILES), {"dxcompiler.dll"})
            entries = self.package_entries(args)
            if self.change_build:
                entries["BUILD.json"] = self.change_build(entries["BUILD.json"])
            if self.change_manifest:
                entries["d2r-realm.manifest"] = self.change_manifest(entries["d2r-realm.manifest"])
            out = option("--out")
            write(out / "private.json", b"private smoke check")
            archive = out / ci.package.zip_name(VERSION, CLIENT[:9])
            with zipfile.ZipFile(archive, "w") as z:
                for name, data in (entries | self.wrong_zip).items():
                    z.writestr(name, data)
            receipt = {"archive": archive.name, "revision": CLIENT, "zip_number": VERSION,
                       "file_count": len(entries), "bytes": archive.stat().st_size, "sha256": sha(archive.read_bytes()),
                       "sources": self.sources, "release_gate": {"status": "pass"}, "save_sha256": self.packaged_pins,
                       "launcher_check_exit": 0, "launcher_unreported_sources": []}
            sidecar = archive.with_suffix(".json")
            write(sidecar, json.dumps(receipt).encode())
            output = (receipt["sha256"] + "\r\n").encode("ascii")
            if self.change_output:
                output = self.change_output(output)
            if self.change_package:
                self.change_package(archive, sidecar)
        return subprocess.CompletedProcess(cmd, int(script == self.failed_script), stdout=output)

    def package_entries(self, args):
        # Exercise the actual metadata writer, stopping before extraction and launcher smoke.
        package = ci.package
        original = package.package_entries
        entries = {}

        class Captured(Exception):
            pass

        def capture(*inputs):
            entries.update(original(*inputs))
            raise Captured

        with (patch.object(sys, "argv", ["package_playtest.py", *map(str, args)]),
              contextlib.redirect_stderr(io.StringIO()),
              patch.object(ci.layout, "is_repo", return_value=True),
              patch.object(package.TS, "check", return_value=[]),
              patch.object(ci.gate, "client_stack_problem", return_value=None),
              patch.object(package, "package_entries", capture),
              self.assertRaises(Captured)):
            package.main()
        return entries

    def test_release(self):
        with patch.object(ci.gate, "check", wraps=ci.gate.check) as check:
            ci.release(self.root)
        self.assertEqual(check.call_args_list[0].kwargs["dxcompiler_sha"], sha(pe("dxcompiler.dll")))
        self.assertEqual(self.calls, ["release_gate.py", "package_playtest.py"])
        name = f"d2r-client-{VERSION}-windows-x64.zip"
        self.assertEqual({p.name for p in self.dist.iterdir()}, {name, name + ".sha256"})
        expected = f"{sha((self.dist / name).read_bytes())}  {name}\n"
        self.assertEqual((self.dist / (name + ".sha256")).read_bytes(), expected.encode())
        with zipfile.ZipFile(self.dist / name) as z:
            build = json.loads(z.read("BUILD.json"))
            self.assertEqual(build["save_sha256"], self.packaged_pins)
            self.assertEqual(build["gateway_rev"], GATEWAY_REV)
            self.assertEqual(build["gateway_sha256"], sha(z.read("d2-gateway.exe")))
            self.assertEqual(z.read("gateway-NOTICE.md"), (self.root / "d2-gateway/NOTICE.md").read_bytes())
            readme = z.read("licenses/README.txt").decode()
            self.assertIn("notice_links", readme)
            for repo in ("d2r-client", "d2r-engine", "d2-proto"):
                self.assertIn(f"https://github.com/5andr0/{repo}/tree/{self.sources[repo]}", readme)
            protocol = self.build["d2_server"]["sources"]["d2-proto"]
            self.assertEqual(build["notice_links"]["licenses/d2-server/notices/d2-proto/NOTICE.md"]["NOTICE.md"],
                             f"https://github.com/5andr0/d2-proto/blob/{protocol}/NOTICE.md")
        with self.assertRaises(ci.Refused):
            ci.release(self.root)
        self.assertEqual(self.run.call_count, 2)

    def test_notice_links(self):
        # Both packages ship protocol notices, potentially from different commits.
        server = self.build["d2_server"]["sources"]
        self.assertNotEqual(server["d2-proto"], self.sources["d2-proto"])
        files = {}
        expected = {}
        for folder, pins, repos in (("licenses", self.sources, ("d2r-client", "d2r-engine", "d2-proto")),
                                    ("licenses/d2-server", server, ("d2-server", "d2-proto", "casc-reader-rs"))):
            for repo in repos:
                path = f"{folder}/notices/{repo}/NOTICE.md"
                targets = [] if repo == "casc-reader-rs" else ["LICENSE"]
                if repo == "d2r-engine":
                    targets += ["CREDITS.md", "THIRD_PARTY.md", "crates/new-name/src/module.rs"]
                files[path] = ("[web](https://example.org) [section](#local) [outside](../other)\n"
                               + " ".join(f"[file]({name})" for name in targets)).encode()
                expected[path] = {name: f"https://github.com/5andr0/{repo}/blob/{pins[repo]}/{name}"
                                  for name in ["NOTICE.md", *targets]}
        original = files.copy()
        self.assertEqual(ci.package.notice_links(self.sources, server, files.__getitem__), expected)
        self.assertEqual(files, original)

    def test_tag_and_revisions(self):
        ci.release_sources(self.root, self.env | {"GITHUB_REF_NAME": VERSION})
        for change in ({"GITHUB_REF_TYPE": "branch"}, {"GITHUB_REF": "refs/heads/main"}, {"VERSION": "1.2.3"},
                       {"GITHUB_SHA": "f" * 40}, {"SERVER_REV": "1234567"}):
            with self.subTest(change=change), self.assertRaises(ci.Refused):
                ci.release_sources(self.root, self.env | change)
        for version in ("1.02.3", "1.2.3-01", "1.2.3+../x", "1.2", "1.2.3."):
            with self.subTest(version=version), self.assertRaises(ci.Refused):
                ci.release_sources(self.root, self.env | {"VERSION": version, "GITHUB_REF_NAME": version})
        self.tag = "f" * 40
        with self.assertRaises(ci.Refused):
            ci.release_sources(self.root, self.env)
        self.tag = CLIENT
        ci.release_sources(self.root, self.env)
        self.src["repos"]["d2-proto"]["pin_matches"] = False
        with self.assertRaises(ci.Refused):
            ci.release_sources(self.root, self.env)

    def test_runner_settings_required_and_local(self):
        for key in ("D2R_GATE_PROFILE", "D2R_GATE_HOST", "D2R_GPU_RUN_PY", "D2R_RELEASE_SAVES"):
            with self.subTest(key=key), patch.dict(os.environ, {key: ""}), self.assertRaises(ci.Refused):
                ci.release(self.root)
        with patch.dict(os.environ, D2R_GPU_RUN_PY=str(self.base / "build.json")), self.assertRaises(ci.Refused):
            ci.release(self.root)
        self.run.assert_not_called()

    def test_unreviewed_saves_refused_before_gpu(self):
        hero = self.saves / ci.roster.CLASSIC_DIR / "Hero.d2s"
        original = hero.read_bytes()
        for name in ("Renamed", "Hero"):
            with self.subTest(name=name):
                hero.unlink()
                path = self.saves / ci.roster.CLASSIC_DIR / f"{name}.d2s"
                write(path, changed_save(original, name))
                # Both substitutions have valid header, filename, class and checksum.
                self.assertEqual(len(ci.package.save_entries(self.saves)), 15)
                with self.assertRaisesRegex(ci.Refused, "^Invalid or unreviewed release roster$"):
                    ci.release(self.root)
                path.unlink()
                write(hero, original)
        write(self.saves / ci.roster.CLASSIC_DIR / "Extra.d2s", original)
        with self.assertRaisesRegex(ci.Refused, "roster"):
            ci.release(self.root)
        (self.saves / ci.roster.CLASSIC_DIR / "Extra.d2s").unlink()
        hero.unlink()
        with self.assertRaisesRegex(ci.Refused, "roster"):
            ci.release(self.root)
        self.run.assert_not_called()
        self.assertFalse(self.dist.exists())

    def test_rechecksummed_zip_substitution_with_matching_metadata(self):
        changed = changed_save((self.saves / ci.roster.CLASSIC_DIR / "Hero.d2s").read_bytes())
        self.wrong_zip = {"1.14d-saves/Hero.d2s": changed}
        self.change_build = lambda data: json.dumps(json.loads(data) | {
            "save_sha256": self.packaged_pins | {"1.14d-saves/Hero.d2s": sha(changed)}})
        with self.assertRaisesRegex(ci.Refused, "packaged roster"):
            ci.release(self.root)
        self.assertEqual(self.calls, ["release_gate.py", "package_playtest.py"])
        self.assertFalse(self.dist.exists())

    def test_strict_git_status(self):
        for repo in ci.REPOS | {"d2-gateway"}:
            for dirty in (" M tracked", "?? new"):
                self.status = {repo: dirty}
                with self.subTest(repo=repo, dirty=dirty), self.assertRaisesRegex(ci.Refused, "Dirty"):
                    ci.release(self.root)
        self.run.assert_not_called()
        # Exercise the actual Git wrapper on an empty stdout and failed status.
        self.git.side_effect = self.real_git
        self.run.side_effect = None
        self.run.return_value = subprocess.CompletedProcess([], 128, stdout="", stderr="private diagnostic")
        with self.assertRaisesRegex(ci.Refused, "^Cannot verify release checkout status$"):
            ci.release(self.root)
        self.assertEqual(self.run.call_args.args[0][-3:], ["status", "--porcelain", "--untracked-files=all"])
        self.assertFalse(self.dist.exists())

    def test_invalid_server_timestamp_before_gate(self):
        ps = ci.server
        stage = self.base / "d2-server-stage"
        manifest = stage / ps.STAGE_JSON
        record = json.loads(manifest.read_bytes())
        for value, revision_time in (("UTC", "UTC"), ("2026-02-30T12:00:00Z", "2026-02-30T12:00:00Z"),
                                     ("2026-12-12", "2026-12-12"), ("2026-12-12T12:00:00+02:00", BUILT),
                                     (None, BUILT), (BUILT, "UTC"), (BUILT, "2026-12-13T05:40:38Z")):
            record["built_utc"] = value
            write(manifest, json.dumps(record).encode())
            write(stage / ps.REVISION, f"{SERVER} {revision_time}\n".encode())
            self.build["d2_server"] = ps.build_record(stage, record) | {"stage": stage.name}
            for path in (manifest, stage / ps.REVISION):
                self.build["sha256"][path.relative_to(self.base).as_posix()] = sha(path.read_bytes())
            self.write_build()
            with self.subTest(value=value, revision=revision_time), self.assertRaisesRegex(ci.Refused, "timestamp"):
                ci.release(self.root)
        self.run.assert_not_called()

    def test_inventory_and_hashes(self):
        for name, data in (("runtime/Play.cmd", b"unreviewed"), ("runtime/secret.txt", b"extra"),
                           ("runtime/dxil.dll", pe("wrong")), ("runtime/dxcompiler.dll", pe("wrong")),
                           ("runtime/d2-gateway.exe", pe("replacement")), ("runtime/gateway-NOTICE.md", b"wrong"),
                           ("runtime/LocalRealm.ps1", b"unreviewed"), ("d2-server-stage/d2-server.exe", b"modified")):
            path = self.base / name
            original = path.read_bytes() if path.exists() else None
            write(path, data)
            with self.subTest(name=name), self.assertRaises(ci.Refused):
                ci.release(self.root)
            self.build["sha256"][name] = sha(data)
            self.write_build()
            with self.subTest(rehashed=name), self.assertRaises((ci.Refused, SystemExit)):
                ci.release(self.root)
            if original is not None:
                write(path, original)
                self.build["sha256"][name] = sha(original)
            else:
                path.unlink()
                del self.build["sha256"][name]
            self.write_build()
        self.run.assert_not_called()

    def test_rehashed_download_refuses_unreviewed_paths_and_notices(self):
        for manifest, prefix in ((self.licence_json, "licenses"), (self.server_json, "licenses/d2-server")):
            original = manifest.read_bytes()
            for name, reason in (("sentinel.log", "Unexpected component file"), ("README.txt", "licence")):
                with self.subTest(stage=manifest.parent.name, name=name):
                    key = f"{prefix}/{name}"
                    path = manifest.parent / key
                    data = path.read_bytes() if path.exists() else None
                    record = json.loads(original)
                    write(path, b"wrong")
                    record["files"][key] = sha(b"wrong")
                    write(manifest, json.dumps(record).encode())
                    self.reject_rehashed_download(reason)
                    write(manifest, original)
                    if data is None:
                        path.unlink()
                    else:
                        write(path, data)

    def test_rehashed_download_rechecks_both_schemas_and_forks(self):
        for key, rev in (("fork/example-lib", None), ("fork/unlinked", self.sources["fork/unlinked"])):
            with self.subTest(key=key), changed_fork(self.client, key, rev):
                self.reject_rehashed_download("README forks")
        server = self.server_json.read_bytes()
        write(self.server_json, json.dumps(json.loads(server) | {"crates": 9999}).encode())
        self.reject_rehashed_download("crate count")
        write(self.server_json, server)
        for manifest in (self.licence_json, self.server_json):
            original = manifest.read_bytes()
            for key, value in (("unexpected", True), ("schema", "other")):
                with self.subTest(stage=manifest.parent.name, key=key):
                    write(manifest, json.dumps(json.loads(original) | {key: value}).encode())
                    self.reject_rehashed_download("stage fields|stage schema")
            write(manifest, original)
        record = json.loads(self.licence_json.read_bytes())
        record["revisions"]["fork/unknown"] = "e" * 40
        write(self.licence_json, json.dumps(record).encode())
        self.reject_rehashed_download("licence revisions")

    def test_rehashed_download_rechecks_pe_privacy(self):
        for name in (*(p.exe for p in ci.licences.PROGRAMS), ci.server.EXE):
            with self.subTest(name=name):
                manifest = self.server_json if name == ci.server.EXE else self.licence_json
                path = (self.server if name == ci.server.EXE else self.base / ci.RELEASE) / name
                original, data = manifest.read_bytes(), path.read_bytes()
                record = json.loads(original)
                changed = data + b"C:/Users/Fixture/Build/test.pdb\0"
                if name == ci.server.EXE:
                    record["exe"].update(bytes=len(changed), sha256=sha(changed))
                    self.build["d2_server"].update(bytes=len(changed), sha256=sha(changed))
                else:
                    record["programs"][name]["sha256"] = sha(changed)
                write(path, changed)
                write(manifest, json.dumps(record).encode())
                self.reject_rehashed_download("home-path=1")
                write(path, data)
                write(manifest, original)

    def test_missing_component_even_when_manifest_omits_it(self):
        name = "runtime/Play.cmd"
        (self.base / name).unlink()
        del self.build["sha256"][name]
        self.write_build()
        with self.assertRaises(ci.Refused):
            ci.release(self.root)
        self.run.assert_not_called()

    def test_rehashed_stale_dxc_note(self):
        stage = self.base / "licence-stage"
        manifest = stage / ci.licences.STAGE_JSON
        note = stage / "licenses/DXC.txt"
        write(note, b"stale notice")
        record = json.loads(manifest.read_bytes())
        record["files"]["licenses/DXC.txt"] = sha(note.read_bytes())
        write(manifest, json.dumps(record).encode())
        for path in (manifest, note):
            self.build["sha256"][path.relative_to(self.base).as_posix()] = sha(path.read_bytes())
        self.write_build()
        with self.assertRaisesRegex(ci.Refused, "DXC notice"):
            ci.release(self.root)
        self.run.assert_not_called()

    def test_independent_server_release(self):
        with patch.dict(os.environ, SERVER_TAG="v1.2.3", SERVER_SHA256="f" * 64), self.assertRaises(ci.Refused):
            ci.release(self.root)
        with patch.dict(os.environ, SERVER_REV="e" * 40), self.assertRaisesRegex(ci.Refused, "server sources"):
            ci.release(self.root)
        self.run.assert_not_called()
        with patch.dict(os.environ, SERVER_TAG="v1.2.3", SERVER_SHA256="E" * 64):
            ci.release(self.root)
        self.assertTrue(self.dist.is_dir())

    def test_rebuilt_transport_cannot_replace_reviewed_server(self):
        digest = self.reviewed_download()
        os.environ["SERVER_SHA256"] = digest
        self.build["server_release"]["sha256"] = digest
        self.write_build()
        ci.verify_components(self.root, self.sources, SERVER)
        for change in ("protocol", "binary", "raw manifest"):
            with self.subTest(change=change):
                self.replace_server(change)
                record = json.loads(self.server_json.read_bytes())
                self.build["d2_server"] = ci.server.build_record(self.server, record) | {"stage": self.server.name}
                self.reject_rehashed_download("server members")

    @unittest.skipUnless(sys.platform == "win32", "case-insensitive Windows extraction")
    def test_normalize_dxc_notice_directory(self):
        notices = self.base / "runtime/licenses/DXC"
        notices.rename(notices.with_name("dxc"))
        self.build["sha256"] = {name.replace("licenses/DXC/", "licenses/dxc/"): digest
                                for name, digest in self.build["sha256"].items()}
        self.write_build()
        ci.release(self.root)
        self.assertTrue(self.dist.is_dir())

    def test_wrong_build(self):
        manifest = self.base / "build.json"
        write(manifest, b'{"sha256":{},' + manifest.read_bytes()[1:])
        with self.assertRaisesRegex(ci.Refused, "Duplicate"):
            ci.release(self.root)
        self.build["revisions"].pop("fork/wgpu")
        self.write_build()
        with self.assertRaises(ci.Refused):
            ci.release(self.root)
        self.build["revisions"] = self.sources | {"d2-gateway": SERVER}
        self.write_build()
        with self.assertRaisesRegex(ci.Refused, "source revisions"):
            ci.release(self.root)
        self.build["revisions"]["d2-gateway"] = GATEWAY_REV
        self.build["d2_server"]["revision"] = "c" * 40
        self.write_build()
        with self.assertRaises(ci.Refused):
            ci.release(self.root)
        self.run.assert_not_called()

    def test_architecture(self):
        name = ci.RELEASE + "/d2r-realm.exe"
        for data in (b"MZ", pe("x").replace(b"\x64\x86", b"\x64\xaa"), pe("x").replace(b"\x0b\x02", b"\x0b\x01")):
            write(self.base / name, data)
            self.build["sha256"][name] = sha(data)
            self.write_build()
            with self.assertRaisesRegex(ci.Refused, "header|x64"):
                ci.release(self.root)
        self.run.assert_not_called()

    def test_incomplete_or_wrong_gate(self):
        for wrong in ({"legs": "fab"}, {"result": "fail"}, {"server": None}, {"sources": {}},
                      {"dxcompiler_sha256": None}, {"dxcompiler_sha256": "0" * 64},
                      {"gateway_rev": None}, {"gateway_rev": SERVER}, {"gateway_sha256": None}, {"gateway_sha256": "0" * 64},
                      {"realm_sha256": ""}, {"client_sha256": ""}, {"translator_sha256": ""}):
            self.wrong_verdict = wrong
            with self.subTest(wrong=wrong), self.assertRaises(ci.Refused):
                ci.release(self.root)
            self.assertFalse(self.dist.exists())
        self.assertNotIn("package_playtest.py", self.calls)

    def test_gate_must_have_tested_the_same_server_stage(self):
        for key, value in (("stage_json_sha256", "0" * 64), ("stage_json_sha256", None),
                           ("built_utc", "2026-12-13T05:40:38Z"), ("built_utc", None),
                           ("sources", {}), ("bytes", 1)):
            with self.subTest(field=key, value=value):
                leg = self.build["d2_server"] | {"result": "pass", key: value}
                self.wrong_verdict = {"server": {k: v for k, v in leg.items() if v is not None}}
                with self.assertRaisesRegex(ci.Refused, "gated server stage"):
                    ci.release(self.root)
                self.assertFalse(self.dist.exists())
        self.assertNotIn("package_playtest.py", self.calls)

    def test_server_stage_cannot_change_during_gate(self):
        for path, replacement in ((self.server_json, self.server_json.read_bytes() + b"\n"),
                                  (self.server / ci.server.REVISION, f"{SERVER} 2026-12-13T05:40:38Z\n".encode())):
            original = path.read_bytes()

            def change_after_gate(cmd, **kwargs):
                result = self.child(cmd, **kwargs)
                write(path, replacement)
                return result

            self.run.side_effect = change_after_gate
            with self.subTest(path=path.name), self.assertRaisesRegex(ci.Refused, "gated server stage"):
                ci.release(self.root)
            write(path, original)
            self.assertFalse(self.dist.exists())
        self.assertNotIn("package_playtest.py", self.calls)

    def test_zip_bytes_must_match_the_pre_smoke_sidecar(self):
        def mutate(archive, sidecar):
            with zipfile.ZipFile(archive) as z:
                members = [(name, z.read(name)) for name in z.namelist()]
            if kind == "comment":
                with zipfile.ZipFile(archive, "a") as z:
                    z.comment = b"fixture comment"
            elif kind == "suffix":
                with archive.open("ab") as f:
                    f.write(b"fixture suffix")
            elif kind == "recompress":
                with zipfile.ZipFile(archive, "w", zipfile.ZIP_DEFLATED) as z:
                    for name, data in members:
                        z.writestr(name, data)
            else:
                data = bytearray(archive.read_bytes())
                data[10] ^= 1  # Local header modification time, same length and members.
                write(archive, data)
            with zipfile.ZipFile(archive) as z:
                self.assertIsNone(z.testzip())
                self.assertEqual([(name, z.read(name)) for name in z.namelist()], members)
            if rehash:
                meta = json.loads(sidecar.read_bytes())
                meta.update(bytes=archive.stat().st_size, sha256=sha(archive.read_bytes()))
                write(sidecar, json.dumps(meta).encode())

        self.change_package = mutate
        for kind in ("comment", "suffix", "same-length", "recompress"):
            for rehash in (False, True):
                reason = "sidecar differs" if rehash else "ZIP differs"
                with self.subTest(kind=kind, rehash=rehash), self.assertRaisesRegex(ci.Refused, reason):
                    ci.release(self.root)
                self.assertFalse(self.dist.exists())

    def test_only_one_checked_digest_accepted_and_never_echoed(self):
        private = b"private sentinel\n"
        for change in (lambda d: None, lambda d: b"", lambda d: d[:-2], lambda d: d[1:], lambda d: d + d,
                       lambda d: private + d, lambda d: d + private, lambda d: b"\xff" + d[1:],
                       lambda d: b"A" * 64 + b"\n", lambda d: b"0" * 64 + b"\n"):
            self.change_output = change
            log = io.StringIO()
            with (self.subTest(change=change), contextlib.redirect_stdout(log), contextlib.redirect_stderr(log),
                  self.assertRaisesRegex(ci.Refused, "checked package digest") as error):
                ci.release(self.root)
            self.assertNotIn("private", log.getvalue() + str(error.exception))
            self.assertFalse(self.dist.exists())
        self.change_output = lambda d: d.replace(b"\r\n", b"\n")
        ci.release(self.root)
        self.assertTrue(self.dist.is_dir())

    def test_invalid_or_unrelated_sidecar_never_publishes(self):
        for change in ({"archive": "other.zip"}, {"bytes": 1}, {"sha256": "0" * 64}, {"sha256": None},
                       {"revision": SERVER}, {"launcher_check_exit": False}, {"launcher_unreported_sources": ["x"]}):
            self.change_package = lambda _, p: write(p, json.dumps(json.loads(p.read_bytes()) | change).encode())
            with self.subTest(change=change), self.assertRaisesRegex(ci.Refused, "sidecar"):
                ci.release(self.root)
            self.assertFalse(self.dist.exists())
        for change in (lambda _, p: p.unlink(), lambda _, p: write(p, b"{"),
                       lambda _, p: write(p, b'{"bytes":1,' + p.read_bytes()[1:])):
            self.change_package = change
            with self.assertRaisesRegex(ci.Refused, "sidecar|Duplicate"):
                ci.release(self.root)
            self.assertFalse(self.dist.exists())

    def test_failures_never_publish_or_echo_private_output(self):
        for script in ("release_gate.py", "package_playtest.py"):
            self.failed_script = script
            log = io.StringIO()
            with contextlib.redirect_stdout(log), contextlib.redirect_stderr(log), self.assertRaises(ci.Refused):
                ci.release(self.root)
            self.assertFalse(self.dist.exists())
            self.assertNotIn("private", log.getvalue())
            self.assertNotIn(self.env["D2R_GATE_HOST"], log.getvalue())
            self.assertNotIn(self.env["D2R_GATE_PROFILE"], log.getvalue())

    def test_reject_extra_or_changed_zip_members(self):
        for name in ("d2r-realm.exe", "Play.cmd", "d2-gateway.exe", "gateway-NOTICE.md", "LocalRealm.ps1",
                     "1.14d-saves/Hero.d2s", "Hero.d2s", "d2r-saves/Hero.d2s",
                     "dxcompiler.dll", "dxil.dll", "private.log"):
            self.wrong_zip = {name: b"unexpected"}
            with self.subTest(name=name), self.assertRaises(ci.Refused):
                ci.release(self.root)
            self.assertFalse(self.dist.exists())

    def test_exact_launcher_manifest(self):
        for prefix in (b"revision ", b"client-sha256 ", b"source d2r-engine ", b"source fork/wgpu ",
                       b"server-sha256 ", b"source d2-server ", b"source d2-server/d2-proto ",
                       b"source d2-server/casc-reader-rs ", b"source d2-gateway "):
            self.change_manifest = lambda data: b"".join(line for line in data.splitlines(True)
                                                        if not line.startswith(prefix))
            with self.subTest(removed=prefix), self.assertRaisesRegex(ci.Refused, "launcher manifest"):
                ci.release(self.root)
            self.assertFalse(self.dist.exists())
        for change in (lambda data: data[:-1], lambda data: data.replace(b"\n", b"\r\n"),
                       lambda data: data + b"extra\n", lambda data: data.replace(CLIENT.encode(), SERVER.encode())):
            self.change_manifest = change
            with self.assertRaisesRegex(ci.Refused, "launcher manifest"):
                ci.release(self.root)
            self.assertFalse(self.dist.exists())

    def test_complete_public_build_record(self):
        wrong = "0" * 64
        for field, value in (
            ("client_tree", SERVER), ("client_sha256", wrong), ("launcher_revision", SERVER[:9]),
            ("launcher_sha256", wrong), ("play_cmd_sha256", wrong), ("save_sha256", {"Hero.d2s": wrong}),
            ("gateway_rev", SERVER), ("gateway_sha256", wrong), ("gateway_source", ""), ("gateway_license", ""),
            ("checked_window", 1), ("translator_sha256", wrong), ("translator_source_check", {}),
            ("zip_number", "0.0.0"), ("release_gate", {"status": "fail"}), ("sources", {}),
            ("source_pins", {}), ("notice_links", {}), ("realm_presets", {}), ("d2_server", {}), ("licences", {}),
            ("built_utc", "UTC"), ("local_path", "private"), ("client_stack_edit", None),
        ):
            self.change_build = lambda data: json.dumps(json.loads(data) | {field: value})
            with self.subTest(field=field), self.assertRaisesRegex(ci.Refused, "metadata|timestamp"):
                ci.release(self.root)
            self.assertFalse(self.dist.exists())

    def test_nested_changes_and_ambiguous_metadata(self):
        for field, key in (("d2_server", "sha256"), ("d2_server", "stage"), ("d2_server", "sources"),
                           ("d2_server", "built_utc"), ("d2_server", "stage_json_sha256"),
                           ("licences", "stage_json_sha256"), ("licences", "files"),
                           ("translator_source_check", "public"), ("translator_source_check", "engine"),
                           ("translator_source_check", "diverged"),
                           *(("realm_presets", name) for name in ci.package.PRESET_NAMES),
                           ("save_sha256", "1.14d-saves/Foxtrot.d2s")):
            def change(data):
                build = json.loads(data)
                build[field][key] = "changed"
                return json.dumps(build)

            self.change_build = change
            with self.subTest(field=field, key=key), self.assertRaisesRegex(ci.Refused, "metadata"):
                ci.release(self.root)
            self.assertFalse(self.dist.exists())
        self.change_build = lambda data: b'{"client_tree":"private",' + data[1:]
        with self.assertRaisesRegex(ci.Refused, "Duplicate"):
            ci.release(self.root)
        self.assertFalse(self.dist.exists())


class ReceiptTests(unittest.TestCase):
    def test_exact_sidecar_save_hashes(self):
        sources = {"d2r-client": CLIENT}
        with tempfile.TemporaryDirectory() as tmp:
            archive = Path(tmp) / "fixture.bin"
            archive.write_bytes(b"x")
            receipt = {"archive": archive.name, "revision": CLIENT, "zip_number": VERSION,
                       "file_count": 9, "bytes": 1, "sha256": sha(b"x"), "sources": sources,
                       "release_gate": {"status": "pass"}, "launcher_check_exit": 0, "launcher_unreported_sources": []}

            def read(fields):
                write(archive.with_suffix(".json"), json.dumps(receipt | fields).encode())
                return ci.package_receipt(archive, VERSION, sources, 9)

            # Historical flat pins remain valid input evidence, never a hosted sidecar layout.
            flat = ci.roster.CLASSIC_SAVE_SHA256 | ci.roster.D2R_SAVE_SHA256
            pins = ci.roster.archive_hashes()
            self.assertEqual(read({"save_sha256": pins}), (1, sha(b"x")))
            with self.assertRaisesRegex(ci.Refused, "sidecar"):
                read({})
            first = next(iter(pins))
            for saves in (None, [], {}, flat, pins | flat, pins | {first: "0" * 64},
                          {name: digest for name, digest in pins.items() if name != first}):
                with self.subTest(saves=saves), self.assertRaisesRegex(ci.Refused, "sidecar"):
                    read({"save_sha256": saves})


if __name__ == "__main__":
    unittest.main()
