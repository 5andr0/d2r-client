"""Offline tests for fetch_dxc.py. Use python -I -B tools/ci/test_fetch_dxc.py."""

import hashlib
import io
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest
from unittest import mock
import warnings
import zipfile

sys.path.insert(0, str(Path(__file__).resolve().parent))
import fetch_dxc as dxc
sys.path.pop(0)


COMPILER = "bin/x64/dxcompiler.dll"
SIGNER = "1D77A9B9E8FE2075D9AD15123257FB90DB0DA4A1"
VERSION = "1.10.2611.19"


def digest(data):
    return hashlib.sha256(data).hexdigest()


def make_zip(entries):
    data = io.BytesIO()
    with zipfile.ZipFile(data, "w") as archive:
        for name, payload in entries:
            archive.writestr(name, payload)
    return data.getvalue()


class FetchDxcTests(unittest.TestCase):
    def setUp(self):
        scratch = tempfile.TemporaryDirectory()
        self.addCleanup(scratch.cleanup)
        self.out = Path(scratch.name) / "runtime"
        self.files = {
            COMPILER: b"MZ" + bytes(58) + (64).to_bytes(4, "little") + b"PE\0\0\x64\x86",
            "LICENSE-LLVM.txt": b"LLVM",
            "LICENCE-MIT.txt": b"MIT",
            "LICENSE-MS.txt": b"MS",
        }
        pins = {name: (dest, digest(self.files[name])) for name, (dest, _) in dxc.MEMBERS.items()}
        self.patch(mock.patch.object(dxc, "MEMBERS", pins))
        self.patch(mock.patch.dict(dxc.os.environ, {"SystemRoot": "Windows"}))
        self.download = self.patch(mock.patch.object(dxc, "download"))
        self.run = self.patch(mock.patch.object(dxc.subprocess, "run"))
        self.run.return_value.stdout = f"Valid\n{SIGNER}\n{VERSION}\n"
        self.patch(mock.patch("sys.stdout", new=io.StringIO()))

    def patch(self, patcher):
        self.addCleanup(patcher.stop)
        return patcher.start()

    def stage(self, entries):
        self.stage_zip(make_zip(entries))

    def stage_zip(self, data):
        self.download.return_value = data
        with mock.patch.object(dxc, "ARCHIVE_SHA256", digest(data)):
            dxc.stage(self.out)

    def test_only_compiler_and_three_notices(self):
        # The real ZIP includes executables, other architectures and validators.
        entries = self.files | {
            "bin/x64/dxil.dll": b"validator", "bin/arm64/dxil.dll": b"validator",
            "bin/x86/dxcompiler.dll": b"x86", "bin/arm64/dxcompiler.dll": b"arm",
            "bin/x64/dxc.exe": b"exe", "inc/hlsl/LICENCE.txt": b"unrelated",
        }
        self.stage(entries.items())
        actual = {p.relative_to(self.out).as_posix(): p.read_bytes()
                  for p in self.out.rglob("*") if p.is_file()}
        self.assertEqual(actual, {
            "dxcompiler.dll": self.files[COMPILER],
            "licenses/DXC/LICENSE-LLVM.txt": b"LLVM",
            "licenses/DXC/LICENSE-MIT.txt": b"MIT",
            "licenses/DXC/LICENSE-MS.txt": b"MS",
        })
        self.run.assert_called_once()
        command = self.run.call_args.args[0]
        self.assertEqual(command[0].name, "powershell.exe")
        self.assertIn("Get-AuthenticodeSignature -LiteralPath", command[-1])
        self.assertTrue(self.run.call_args.kwargs["check"])

    def test_verifier_uses_only_bundled_modules(self):
        compiler = self.out.parent / "compiler [$x] 'test'.dll"
        compiler.write_bytes(self.files[COMPILER])
        home = Path("Windows/System32/WindowsPowerShell/v1.0")
        for inherited in ({"PSModulePath": r"C:\Program Files\PowerShell\7\Modules;C:\other"},
                          {"PSMODULEPATH": "untrusted"}, {}):
            parent = {"SystemRoot": "Windows", "DXC_COMPILER": "stale", **inherited}
            with self.subTest(inherited=inherited), mock.patch.object(dxc.os, "environ", parent.copy()):
                dxc.verify_compiler(compiler)
                self.assertEqual(dxc.os.environ, parent)
                args, kwargs = self.run.call_args
                self.assertEqual(args[0][0], home / "powershell.exe")
                env = kwargs["env"]
                self.assertEqual([v for k, v in env.items() if k.upper() == "PSMODULEPATH"],
                                 [str(home / "Modules")])
                self.assertEqual(env["DXC_COMPILER"], str(compiler.absolute()))
                self.assertNotIn(compiler.name, args[0][-1])

    def test_verifier_resets_startup_paths_before_import(self):
        self.stage(self.files.items())
        command = self.run.call_args.args[0]
        self.assertEqual(command[1:4], ["-NoProfile", "-NonInteractive", "-Command"])
        script = command[-1]
        reset = script.index(r'$env:PSModulePath = "$PSHOME\Modules"')
        load = script.index("Import-Module Microsoft.PowerShell.Security, Microsoft.PowerShell.Management")
        self.assertLess(script.index("$ErrorActionPreference = 'Stop'"), reset)
        self.assertLess(reset, load)
        self.assertLess(load, script.index("Get-AuthenticodeSignature -LiteralPath $env:DXC_COMPILER"))

    def test_windows_archive_paths(self):
        # zipfile writes forward slashes on Windows. Change both ZIP headers
        # in place to exercise the exact separator used by Microsoft.
        raw = make_zip(self.files.items()).replace(b"bin/x64/", b"bin\\x64\\")
        self.stage_zip(raw)
        self.assertEqual((self.out / "dxcompiler.dll").read_bytes(), self.files[COMPILER])

    def test_mixed_separator_duplicate(self):
        raw = make_zip([*self.files.items(), ("bin!x64!dxcompiler.dll", b"extra")])
        with self.assertRaisesRegex(ValueError, "duplicate or ambiguous"):
            self.stage_zip(raw.replace(b"bin!x64!", b"bin\\x64\\"))
        self.assertFalse(self.out.exists())
        self.run.assert_not_called()

    def test_empty_directory_and_rerun(self):
        self.out.mkdir()
        self.stage(self.files.items())
        self.download.reset_mock()
        with self.assertRaisesRegex(ValueError, "fresh runtime"):
            dxc.stage(self.out)
        self.download.assert_not_called()
        self.assertEqual((self.out / "dxcompiler.dll").read_bytes(), self.files[COMPILER])

    def test_existing_files_rejected_before_download(self):
        for name in ("dxil.dll", "DxIl.DlL", "dxcompiler.dll", "licenses/DXC/LICENSE-MS.txt",
                     "licenses/dxc/WindowsSDK-sdk_license.rtf", "other.txt"):
            with self.subTest(name=name), tempfile.TemporaryDirectory() as folder:
                old = Path(folder) / name
                old.parent.mkdir(parents=True, exist_ok=True)
                old.write_bytes(b"old")
                with self.assertRaisesRegex(ValueError, "fresh runtime"):
                    dxc.stage(Path(folder))
                self.assertEqual(old.read_bytes(), b"old")
                self.download.assert_not_called()

    def test_file_appearing_during_verification_is_preserved(self):
        def inject(*args, **kwargs):
            self.out.mkdir()
            (self.out / "dxil.dll").write_bytes(b"old")
            return self.run.return_value

        self.run.side_effect = inject
        with self.assertRaisesRegex(ValueError, "fresh runtime"):
            self.stage(self.files.items())
        self.assertEqual(list(self.out.iterdir()), [self.out / "dxil.dll"])

    def test_wrong_archive_rejected_before_opening_zip(self):
        self.download.return_value = b"bad"
        with self.assertRaisesRegex(ValueError, "SHA-256 mismatch"):
            dxc.stage(self.out)
        self.assertFalse(self.out.exists())
        self.run.assert_not_called()

    def test_missing_or_mixed_members(self):
        for name in self.files:
            with self.subTest(name=name):
                missing = self.files.copy()
                del missing[name]
                with self.assertRaisesRegex(ValueError, "missing ZIP member"):
                    self.stage(missing.items())
                with self.assertRaisesRegex(ValueError, "SHA-256 mismatch"):
                    self.stage((self.files | {name: b"another release"}).items())
                self.assertFalse(self.out.exists())
        self.run.assert_not_called()

    def test_duplicate_aliases_and_stray_validator(self):
        for name in (*self.files, "licence-mit.TXT", "bin\\x64\\dxcompiler.dll", "dxil.dll",
                     "licenses/DXC/DXIL.DLL"):
            with self.subTest(name=name), warnings.catch_warnings():
                warnings.filterwarnings("ignore", "Duplicate name:", UserWarning)
                with self.assertRaisesRegex(ValueError, "duplicate or ambiguous|unexpected DXC"):
                    self.stage([*self.files.items(), (name, b"extra")])
                self.assertFalse(self.out.exists())
        self.run.assert_not_called()

    def test_wrong_machine_or_invalid_pe(self):
        for image in (b"bad", self.files[COMPILER][:-2] + b"\x64\xaa"):
            with self.subTest(image=image):
                dxc.MEMBERS[COMPILER] = ("dxcompiler.dll", digest(image))
                with self.assertRaisesRegex(ValueError, "AMD64"):
                    self.stage((self.files | {COMPILER: image}).items())
                self.assertFalse(self.out.exists())
        self.run.assert_not_called()

    def test_invalid_signature_signer_or_version(self):
        for result in ("", f"NotSigned\n{SIGNER}\n{VERSION}", f"Valid\nother\n{VERSION}",
                       f"Valid\n{SIGNER}\n1.8.2505.32", f"warning\nValid\n{SIGNER}\n{VERSION}"):
            with self.subTest(result=result):
                self.run.return_value.stdout = result
                with self.assertRaisesRegex(ValueError, "Authenticode"):
                    self.stage(self.files.items())
                self.assertFalse(self.out.exists())
        self.run.side_effect = subprocess.CalledProcessError(1, "powershell.exe")
        with self.assertRaises(subprocess.CalledProcessError):
            self.stage(self.files.items())
        self.assertFalse(self.out.exists())


@mock.patch.object(dxc, "ARCHIVE_SIZE", 3)
class DownloadTests(unittest.TestCase):
    def connection(self, status, location="", payload=b"zip"):
        conn = mock.MagicMock()
        response = conn.getresponse.return_value.__enter__.return_value
        response.status = status
        response.getheader.return_value = location
        response.read.return_value = payload
        return conn

    @mock.patch.object(dxc.http.client, "HTTPSConnection")
    def test_one_github_redirect_without_credentials(self, https):
        host = "release-assets.githubusercontent.com"
        first = self.connection(302, f"https://{host}/asset?signature=abc")
        second = self.connection(200)
        https.side_effect = [first, second]
        self.assertEqual(dxc.download(), b"zip")
        self.assertEqual(https.call_args_list, [mock.call("github.com", timeout=60), mock.call(host, timeout=60)])
        first.request.assert_called_once_with("GET", "/microsoft/DirectXShaderCompiler/releases/download/"
                                              "v1.10.2611/dxc_2026_11_26.zip")
        second.request.assert_called_once_with("GET", "/asset?signature=abc")
        first.close.assert_called_once()
        second.close.assert_called_once()

    @mock.patch.object(dxc.http.client, "HTTPSConnection")
    def test_no_other_redirects_or_error_bodies(self, https):
        asset = "https://release-assets.githubusercontent.com/asset"
        for connections in ([self.connection(404)], [self.connection(302, "https://example.org/")],
                            [self.connection(302, asset.replace("https:", "http:"))],
                            [self.connection(302, asset), self.connection(302, asset)]):
            https.side_effect = connections
            with self.assertRaises((OSError, ValueError)):
                dxc.download()
            for conn in connections:
                conn.getresponse.return_value.__enter__.return_value.read.assert_not_called()
                conn.close.assert_called_once()

    @mock.patch.object(dxc.http.client, "HTTPSConnection")
    def test_truncated_or_oversized_download(self, https):
        for payload in (b"zi", b"zip!"):
            conn = https.return_value = self.connection(200, payload=payload)
            with self.assertRaisesRegex(ValueError, "unexpected size"):
                dxc.download()
            conn.getresponse.return_value.__enter__.return_value.read.assert_called_once_with(4)


if __name__ == "__main__":
    unittest.main()
