"""Stage the Microsoft x64 DirectX Shader Compiler and its three notices.

Use a fresh runtime directory. windows-build.ps1 adds the launchers afterwards.
The release archive includes dxil.dll, but the client uses DXC's internal validator.
"""

import argparse
import hashlib
import http.client
import io
import os
from pathlib import Path
import stat
import subprocess
import tempfile
from urllib.parse import urlsplit
import zipfile


# https://github.com/microsoft/DirectXShaderCompiler/releases/tag/v1.10.2611
ARCHIVE = "dxc_2026_11_26.zip"
RELEASE_PATH = f"/microsoft/DirectXShaderCompiler/releases/download/v1.10.2611/{ARCHIVE}"
ARCHIVE_SIZE = 32_522_444
ARCHIVE_SHA256 = "c3a3a2ae487b80907671eb2b141749a875fe316f50de228d1bf20eb96374f113"
# Only the x64 compiler below is staged. The release also contains validators
# and compilers for other architectures under these exact paths.
ARCHIVE_DLLS = {
    f"bin/{arch}/{dll}" for arch in ("arm64", "x64", "x86")
    for dll in ("dxcompiler.dll", "dxil.dll")
}
MEMBERS = {
    "bin/x64/dxcompiler.dll": ("dxcompiler.dll",
        "518cca724267f5d89e1ab5610b70cdcb29311ed65bb9f20ce956f451e7245238"),
    "LICENSE-LLVM.txt": ("licenses/DXC/LICENSE-LLVM.txt",
        "729615317e28dd03907e46f0fc3b5e88f7853cee61d1a1471d2749335516b46f"),
    # Keep the existing runtime path despite the archive's new spelling.
    "LICENCE-MIT.txt": ("licenses/DXC/LICENSE-MIT.txt",
        "903df5512f7d02609fed0c780a9b704f5a3eeb6e4d84ebe42a29845c81899a3c"),
    "LICENSE-MS.txt": ("licenses/DXC/LICENSE-MS.txt",
        "734f72f239fe7b07b4c7203f294c1a7ce27095687278bab7e56d630d7c672963"),
}


def verify(name: str, data: bytes, expected: str) -> None:
    actual = hashlib.sha256(data).hexdigest()
    if actual != expected:
        raise ValueError(f"{name} SHA-256 mismatch (got {actual}, expected {expected})")


def download() -> bytes:
    # No credentials. Permit only GitHub's single HTTPS release-asset redirect.
    host, path = "github.com", RELEASE_PATH
    while True:
        conn = http.client.HTTPSConnection(host, timeout=60)
        try:
            conn.request("GET", path)
            with conn.getresponse() as response:
                if response.status == 200:
                    data = response.read(ARCHIVE_SIZE + 1)
                    if len(data) != ARCHIVE_SIZE:
                        raise ValueError(f"{ARCHIVE} unexpected size {len(data)}")
                    return data
                if host != "github.com" or response.status != 302:
                    raise OSError(f"{ARCHIVE} returned HTTP {response.status}")
                url = urlsplit(response.getheader("Location", ""))
                if url.scheme != "https" or url.netloc != "release-assets.githubusercontent.com":
                    raise ValueError("unexpected GitHub release redirect")
                host, path = url.netloc, url.path + "?" + url.query
        finally:
            conn.close()


def verify_compiler(path: Path) -> None:
    with path.open("rb") as dll:
        header = dll.read(64)
        dll.seek(int.from_bytes(header[60:64], "little"))
        if len(header) != 64 or header[:2] != b"MZ" or dll.read(6) != b"PE\0\0\x64\x86":
            raise ValueError("expected an AMD64 PE image")

    # Pin the Microsoft Corporation signing certificate for this exact release.
    # Pass the path as data, including when it contains PowerShell metacharacters.
    powershell = Path(os.environ["SystemRoot"]) / "System32/WindowsPowerShell/v1.0/powershell.exe"
    # A pwsh parent can expose incompatible modules to Windows PowerShell.
    # Replace inherited paths case-insensitively in the child environment only.
    env = {k: v for k, v in os.environ.items() if k.upper() not in ("PSMODULEPATH", "DXC_COMPILER")}
    env["PSModulePath"] = str(powershell.parent / "Modules")
    env["DXC_COMPILER"] = str(path.absolute())
    result = subprocess.run(
        [powershell, "-NoProfile", "-NonInteractive", "-Command", r"""
            $ErrorActionPreference = 'Stop'
            # Windows PowerShell can prepend Program Files during startup.
            $env:PSModulePath = "$PSHOME\Modules"
            Import-Module Microsoft.PowerShell.Security, Microsoft.PowerShell.Management
            $sig = Get-AuthenticodeSignature -LiteralPath $env:DXC_COMPILER
            $sig.Status.ToString()
            $sig.SignerCertificate.Thumbprint
            (Get-Item -LiteralPath $env:DXC_COMPILER).VersionInfo.FileVersion
        """],
        env=env,
        check=True, stdout=subprocess.PIPE, text=True,
    )
    if result.stdout.splitlines() != ["Valid", "1D77A9B9E8FE2075D9AD15123257FB90DB0DA4A1", "1.10.2611.19"]:
        raise ValueError("expected Microsoft-signed dxcompiler.dll 1.10.2611.19 with valid Authenticode")


def extract(data: bytes, work: Path) -> None:
    verify(ARCHIVE, data, ARCHIVE_SHA256)
    with zipfile.ZipFile(io.BytesIO(data)) as archive:
        # This release uses backslashes. Normalize before checking for aliases
        # on every platform, keeping the original ZipInfo for archive.read().
        entries = {}
        for info in archive.infolist():
            name = info.orig_filename.replace("\\", "/")
            key = name.casefold()
            if key in entries or "\0" in name:
                raise ValueError(f"duplicate or ambiguous ZIP member {name!r}")
            if key.endswith(".dll") and name not in ARCHIVE_DLLS:
                raise ValueError(f"unexpected DXC member {name!r}")
            entries[key] = (name, info)
        for member, (dest, expected) in MEMBERS.items():
            entry = entries.get(member.casefold())
            if entry is None or entry[0] != member:
                raise ValueError(f"missing ZIP member {member}")
            payload = archive.read(entry[1])
            verify(member, payload, expected)
            path = work / dest
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_bytes(payload)
    verify_compiler(work / "dxcompiler.dll")


def check_empty(out: Path) -> None:
    try:
        info = out.lstat()
    except FileNotFoundError:
        return
    if (not stat.S_ISDIR(info.st_mode)
            or getattr(info, "st_file_attributes", 0) & stat.FILE_ATTRIBUTE_REPARSE_POINT
            or any(out.iterdir())):
        raise ValueError(f"expected a fresh runtime directory: {out}")


def stage(out: Path) -> None:
    check_empty(out)
    out.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(dir=out.parent) as tmp:
        work = Path(tmp) / "runtime"
        extract(download(), work)
        check_empty(out)
        # Windows rename refuses to overwrite an existing destination. Publish
        # the entire tree at once on CI, or the DLL last for a precreated folder.
        if out.exists():
            (work / "licenses").rename(out / "licenses")
            (work / "dxcompiler.dll").rename(out / "dxcompiler.dll")
        else:
            work.rename(out)
    expected = dict(MEMBERS.values())
    actual = {p.relative_to(out).as_posix() for p in out.rglob("*") if p.is_file()}
    if actual != expected.keys():
        raise ValueError(f"unexpected runtime contents: {sorted(actual ^ expected.keys())}")
    for dest, digest in expected.items():
        verify(dest, (out / dest).read_bytes(), digest)
    print(f"{ARCHIVE}  sha256 {ARCHIVE_SHA256}")
    for dest, digest in expected.items():
        print(f"{dest}  sha256 {digest}")


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--out", type=Path, required=True, help="fresh runtime directory")
    args = parser.parse_args()
    if os.name != "nt":
        parser.error("this tool requires Windows PowerShell")
    try:
        stage(args.out)
    except (OSError, ValueError, http.client.HTTPException, zipfile.BadZipFile,
            subprocess.CalledProcessError) as exc:
        parser.exit(1, f"fetch_dxc: {exc}\n")


if __name__ == "__main__":
    main()
