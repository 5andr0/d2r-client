"""Offline gateway checks. No ZIP, processes, live gateway or installed files required."""
import contextlib
import io
import json
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parent))
import package_playtest as pp


REV = "1" * 40
EXE = b"MZ" + bytes(58) + (64).to_bytes(4, "little") + b"PE\0\0\x64\x86" + bytes(18) + b"\x0b\x02gateway"
NOTICE = b"reviewed notice\n"
DIGEST = pp.sha(EXE)
FILES = {pp.GATEWAY_EXE: EXE, pp.GATEWAY_NOTICE: NOTICE}
ARGS = ["--gateway-rev", REV, "--gateway-sha256", DIGEST]


def install(case, root):
    runtime = root / "runtime"
    runtime.mkdir()
    for name, data in FILES.items():
        (runtime / name).write_bytes(data)
    pin = root / "d2r-client/tools/ci/gateway.rev"
    pin.parent.mkdir(parents=True)
    pin.write_bytes((REV + "\n").encode())
    case.enterContext(patch.object(pp.gateway, "PIN", pin))
    case.enterContext(patch.object(pp.gateway, "NOTICE_SHA256", pp.sha(NOTICE)))
    return runtime


class GatewayTests(unittest.TestCase):
    def setUp(self):
        self.root = Path(self.enterContext(tempfile.TemporaryDirectory())).resolve()
        self.runtime = install(self, self.root)

    def test_exact_inputs_and_metadata(self):
        (self.runtime / "private.txt").write_bytes(b"private-sentinel")
        self.assertEqual(pp.gateway.load(self.runtime, REV, DIGEST), FILES)
        self.assertEqual(pp.gateway_metadata(REV, DIGEST), {
            "gateway_rev": REV, "gateway_sha256": DIGEST, "gateway_license": "AGPL-3.0-or-later",
            "gateway_source": f"https://github.com/5andr0/d2-gateway/tree/{REV}"})

    def test_arguments_required_before_gate_or_package(self):
        for main, args in ((pp.main, ["package", "57a", "template", "purpose", "--saves", "saves"]),
                           (pp.GATE.main, ["release_gate", "run"])):
            for partial in (ARGS[:2], ARGS[2:]):
                with (patch.object(sys, "argv", args + partial), contextlib.redirect_stderr(io.StringIO()),
                      patch.object(pp, "_package") as package, patch.object(pp.GATE, "cmd_run") as run,
                      self.assertRaises(SystemExit) as exc):
                    main()
                self.assertEqual(exc.exception.code, 2)
                package.assert_not_called()
                run.assert_not_called()

    def test_revision_and_binary_hash(self):
        for rev, digest in ((REV[:9], DIGEST), ("2" * 40, DIGEST), (REV + "\n", DIGEST), (REV, "f" * 64),
                            (REV, DIGEST[:32]), (REV, DIGEST + "\n"), (None, DIGEST), (REV, None)):
            with self.subTest(rev=rev, digest=digest), self.assertRaises(ValueError):
                pp.gateway.load(self.runtime, rev, digest)
        with self.assertRaises(ValueError):
            pp.gateway.load(self.runtime, REV, DIGEST, client=self.root / "wrong-client")
        pp.gateway.PIN.write_bytes((REV + "\nextra\n").encode())
        with self.assertRaises(ValueError):
            pp.gateway.load(self.runtime, REV, DIGEST)

    def test_missing_modified_wrong_case_and_linked(self):
        for name, data in FILES.items():
            path = self.runtime / name
            path.unlink()
            with self.assertRaises(ValueError):
                pp.gateway.load(self.runtime, REV, DIGEST)
            alias = self.runtime / name.swapcase()
            alias.write_bytes(data)
            with self.assertRaises(ValueError):
                pp.gateway.load(self.runtime, REV, DIGEST)
            alias.unlink()
            path.write_bytes(data + b"unreviewed")
            with self.assertRaises(ValueError):
                pp.gateway.load(self.runtime, REV, DIGEST)
            path.write_bytes(data)
            link = self.root / "other"
            link.hardlink_to(path)
            with self.assertRaises(ValueError):
                pp.gateway.load(self.runtime, REV, DIGEST)
            link.unlink()

    def test_wrong_platform_and_private_binary_even_with_matching_hash(self):
        for data in (b"", EXE[:89], EXE.replace(b"\x64\x86", b"\x64\xaa"), EXE.replace(b"\x0b\x02", b"\x0b\x01"),
                     EXE + b"/home/private-sentinel/src", EXE + "192.168.3.4".encode("utf-16le")):
            (self.runtime / pp.GATEWAY_EXE).write_bytes(data)
            with self.assertRaises(ValueError) as error:
                pp.gateway.load(self.runtime, REV, pp.sha(data))
            self.assertNotIn("private-sentinel", str(error.exception))
            self.assertNotIn("192.168", str(error.exception))

    def test_hosted_build_requires_both_gateway_hashes_and_revision(self):
        hashes = {"runtime/" + name: pp.sha(data) for name, data in FILES.items()}
        record = {"revisions": {"d2-gateway": REV}, "sha256": hashes}
        pp.gateway.check_build(record, REV, DIGEST)
        for change in ({"revisions": {}}, {"revisions": {"d2-gateway": "3" * 40}}, {"sha256": None},
                       *({"sha256": hashes | {key: "0" * 64}} for key in hashes)):
            with self.subTest(change=change), self.assertRaises(ValueError):
                pp.gateway.check_build(record | change, REV, DIGEST)

    def test_gate_checks_after_run_and_check_command_matches_both_fields(self):
        verdict = {"schema": pp.GATE.SCHEMA, "result": "pass", "commit": "abc", "hard_failures": [], "rule_counts": {}}
        pp.GATE.verify_gateway(verdict, self.runtime, REV, DIGEST)
        self.assertEqual(verdict["result"], "pass")
        with patch.object(pp.GATE, "verdict_for", return_value=verdict):
            for rev, digest, ok in ((REV, DIGEST, True), ("2" * 40, DIGEST, False), (REV, "0" * 64, False),
                                    (None, DIGEST, False), (REV, None, False)):
                self.assertEqual(pp.GATE.check("abc", None, gateway_rev=rev, gateway_sha=digest)[0], ok)
        (self.runtime / pp.GATEWAY_EXE).write_bytes(b"changed")
        pp.GATE.verify_gateway(verdict, self.runtime, REV, DIGEST)
        self.assertEqual(verdict["result"], "fail")
        self.assertEqual(verdict["rule_counts"], {"gateway": 1})
        self.assertEqual(verdict["gateway_sha256"], DIGEST)

    def test_gate_cli_rejects_duplicate_or_missing_gateway_proof(self):
        path = self.root / "abc/verdict.json"
        path.parent.mkdir()
        record = {"schema": pp.GATE.SCHEMA, "result": "pass", "commit": "abc"}
        complete = json.dumps(record | {"gateway_rev": REV, "gateway_sha256": DIGEST})
        argv = ["release_gate", "check", "--commit", "abc", "--out-root", str(self.root), *ARGS]
        for payload, expected in ((complete, 0), (json.dumps(record), 1), ('{"gateway_rev":"other",' + complete[1:], 1)):
            path.write_text(payload)
            with patch.object(sys, "argv", argv), contextlib.redirect_stdout(io.StringIO()):
                self.assertEqual(pp.GATE.main(), expected)

    def test_both_private_profiles_must_report_the_exact_offline_proof(self):
        required = (f"Client revision abc\nSource d2-gateway {REV}\nServer d2-server.exe SHA-256 verified.\n"
                    "Packaged client SHA-256 verified. No realm connection made.\n")
        launchers = ["Play.cmd", "Play-1.14d-Gateway.cmd", "Play-3.4-Gateway.cmd"]

        def reply(cmd, **kwargs):
            self.assertEqual(cmd, ["cmd", "/d", "/c", ".\\" + launchers[len(seen)], "--check"])
            seen.append(cmd[3])
            proof = f"Gateway {REV} SHA-256 verified.\n" if len(seen) > 1 and len(seen) != omit else ""
            return subprocess.CompletedProcess(cmd, 0, required + proof)

        for omit in (None, 2, 3):
            seen = []
            with (patch.object(subprocess, "run", side_effect=reply),
                  self.assertRaises(ValueError) if omit else contextlib.nullcontext()):
                pp.check_launchers(self.root, "abc", [f"source d2-gateway {REV}"], REV)
            self.assertEqual(len(seen), omit or 3)


class RealmCapabilityTests(unittest.TestCase):
    def test_only_exact_stdout_proof_for_both_checked_components_counts(self):
        work = Path("private check")
        entries = {"d2-gateway.exe": b"gateway", "d2-server.exe": b"server"}
        gateway, server = pp.sha(b"gateway"), pp.sha(b"server")
        proof = f"3.4 realm CLI verified: {gateway} {server}\r\n".encode()
        with patch.object(subprocess, "run") as run:
            run.return_value = subprocess.CompletedProcess([], 0, proof, b"")
            pp.check_realm_capabilities(work, entries)
            cmd = run.call_args.args[0]
            self.assertEqual(cmd[-6:], ["-File", str(work / "LocalRealm.ps1"), "-RealmProfile", "3.4",
                                        "-Check", "-PackageCapabilities"])
            self.assertEqual(run.call_args.kwargs["cwd"], work)
            self.assertEqual(run.call_args.kwargs["stdin"], subprocess.DEVNULL)
            self.assertGreater(run.call_args.kwargs["timeout"], 0)
            for code, output in ((1, proof), (0, b""), (0, b"unverified " + proof), (0, proof * 2),
                                 (0, proof.replace(gateway.encode(), server.encode())),
                                 (0, proof.replace(server.encode(), gateway.encode()))):
                run.return_value = subprocess.CompletedProcess([], code, output, proof)
                with self.subTest(code=code, output=output), self.assertRaises(ValueError):
                    pp.check_realm_capabilities(work, entries)
            for error in (OSError(), subprocess.TimeoutExpired(cmd, 90)):
                run.side_effect = error
                with self.assertRaises(type(error)):
                    pp.check_realm_capabilities(work, entries)


if __name__ == "__main__":
    unittest.main()
