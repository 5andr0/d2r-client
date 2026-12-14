"""Offline Windows builder probes. Run python -I -B tools/ci/test_release_remap.py."""
import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import tomllib
import unittest


CI = Path(__file__).resolve().parent
WINDOWS = (CI / "windows-build.ps1").read_text(encoding="utf-8")
TRIPLE = "x86_64-pc-windows-msvc"
PLAIN = "-C  target-feature=+crt-static -Clink-arg=/Brepro"
ENCODED = "-C\x1ftarget-feature=+crt-static\x1f-Clinker=C:\\Link Tools\\link.exe"
OVERRIDES = [{}, {"RUSTFLAGS": PLAIN}, {"RUSTFLAGS": "ignored", "CARGO_ENCODED_RUSTFLAGS": ENCODED}]


def environment(overrides):
    env = {k: v for k, v in os.environ.items() if not k.startswith(("CARGO_", "RUST", "D2R_", "GITHUB_"))}
    return dict(env, CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_LINKER="custom linker", **overrides)


class ReleaseRemapTests(unittest.TestCase):
    def remaps(self, args, encoded, overrides):
        if overrides:
            self.assertNotIn("--config", args)
            prior = ENCODED.split("\x1f") if "CARGO_ENCODED_RUSTFLAGS" in overrides else PLAIN.split()
            flags = encoded.split("\x1f")
            self.assertEqual(flags[:len(prior)], prior)
            flags = flags[len(prior):]
        else:
            self.assertFalse(encoded)
            config = tomllib.loads(args[args.index("--config") + 1])
            flags = config["target"][TRIPLE]["rustflags"]
        self.assertTrue(all(f.startswith("--remap-path-prefix=") for f in flags))
        pairs = [f.removeprefix("--remap-path-prefix=").rsplit("=", 1) for f in flags]
        self.assertEqual([len(src) for src, _ in pairs], sorted(len(src) for src, _ in pairs))
        return dict(pairs)

    @unittest.skipUnless(os.name == "nt", "requires Windows paths and PowerShell")
    def test_windows_workspaces(self):
        body = WINDOWS[WINDOWS.index("function Get-ReleaseRemaps"):WINDOWS.rindex('& "$PSScriptRoot/windows-pins')]
        harness = r"""
$ErrorActionPreference = 'Stop'
$triple = 'x86_64-pc-windows-msvc'
$env:GITHUB_SHA = 'fixture'
function rustc {}
function Copy-Item {}
function cargo {
    [ordered]@{
        ws = (Split-Path -Leaf $PWD.Path)
        args = $args
        encoded = $env:CARGO_ENCODED_RUSTFLAGS
        linker = $env:CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_LINKER
        rev = $env:D2R_REALM_REVISION
    } | ConvertTo-Json -Compress
}
""" + body + r"""
if ($PWD.Path -ne $workspace -or $env:CARGO_ENCODED_RUSTFLAGS -ne $encoded) { throw 'leaked build state' }
"""
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp) / "build workspace"
            for ws in "d2r-client", "dxbc-shader-translator", "d2-gateway":
                (root / ws).mkdir(parents=True)
            gateway = root / "d2-gateway" / "target" / TRIPLE / "release" / "d2-gateway.exe"
            gateway.parent.mkdir(parents=True)
            gateway.write_bytes(b"remap fixture")
            for overrides in OVERRIDES:
                feature = "world" if "RUSTFLAGS" in overrides else "world"
                (root / "d2r-client/Cargo.toml").write_text(f"[features]\n{feature} = []\n", encoding="utf-8")
                env = environment(overrides)
                env.update(GITHUB_WORKSPACE="W:\\", USERPROFILE=r"C:\Users\Test Runner",
                           CARGO_HOME=r"..\Cargo Cache", RUSTUP_HOME="R:\\", TEMP=r"T:\Temp Space")
                result = subprocess.run([shutil.which("pwsh") or "powershell.exe", "-NoProfile", "-NonInteractive",
                                         "-Command", harness], cwd=root, env=env, capture_output=True, text=True)
                self.assertEqual(result.returncode, 0, result.stderr)
                rows = [json.loads(line) for line in result.stdout.splitlines()]
                self.assertEqual([r["args"][0] for r in rows],
                                 ["fetch", "build", "build", "fetch", "build", "fetch", "build"])
                for i in (0, 3, 5):
                    self.assertEqual(rows[i]["args"], ["fetch", "--locked", "--target", TRIPLE])
                    self.assertEqual(rows[i]["encoded"], overrides.get("CARGO_ENCODED_RUSTFLAGS"))
                for i, name in [(1, "d2r-client"), (2, "d2r-realm"), (4, "dxbc-shader-translator"), (6, "d2-gateway")]:
                    row, args = rows[i], rows[i]["args"]
                    self.assertEqual(row["ws"], {4: "dxbc-shader-translator", 6: "d2-gateway"}.get(i, "d2r-client"))
                    self.assertEqual(row["linker"], "custom linker")
                    self.assertEqual(row["rev"], "fixture" if i == 2 else None)
                    self.assertEqual(args[:5], ["build", "--frozen", "--release", "--target", TRIPLE])
                    self.assertEqual(args[args.index("--bin") + 1], name)
                    if name == "d2r-client":
                        self.assertEqual(args[args.index("--features") + 1], feature)
                    roots = self.remaps(args, row["encoded"], overrides)
                    for path, dest in [(str(root), "/src"), ("W:\\", "/src"), ("R:\\", "/rustup"),
                                       (str(root / "Cargo Cache"), "/cargo"), (env["USERPROFILE"], "/user"),
                                       (env["TEMP"], "/tmp")]:
                        self.assertEqual(roots[path], dest)
                        self.assertEqual(roots["\\\\?\\" + path], dest)


if __name__ == "__main__":
    unittest.main()
