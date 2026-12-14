"""Only the reviewed synthetic offline characters may ship in a release."""
from __future__ import annotations

import hashlib
from pathlib import Path
import zipfile


# tools/ci/generate_roster.py outputs, reproduced and compared byte for byte with z57c.
# Review recipe and byte changes together. Never source pins from a runner manifest.
SAVE_SHA256 = {
    "StormQuiver.d2s": "27d9a3f5252957f6fab629a2c9d4ffcce355d30410844819378ab97adaaf02cb",
    "FrostEmber.d2s": "b8d5c39a5c3904e9266dd5319196515d0293d6fc0b79ce236a543a72f7491cfc",
    "BoneCaller.d2s": "ee6eae0160c5b3e69be8ac4e36346d191774487fa9a7bc01d91b1d9eea3077f6",
    "SunOath.d2s": "a5492a28aa382a10bd898ee7239d4111895464c1124557bdf32ec6093ba77335",
    "IronRoar.d2s": "dabbe91f24cc3f49ba87c99e62ccaa61ec59fd480d590a234d6448efc084c31a",
    "GaleClaw.d2s": "ae2f5af2e155c32b195f457aa80950a8eab4a676664dcb055381b9600b247330",
    "DuskTalon.d2s": "b48b0503e21b0b099a1fa656c3dac404e8debc87996225d56bb4d91ca639a0e3",
}


def archive_path(name: str) -> str:
    return f"1.14d-saves/{name}"


def archive_hashes() -> dict[str, str]:
    return {archive_path(name): digest for name, digest in SAVE_SHA256.items()}


def verified_hashes(directory: Path, saves: dict[str, bytes]) -> dict[str, str]:
    """Verify flat input names and bytes, then return pins keyed by ZIP member path."""
    # save_entries normalizes the extension and ignores non-save files.
    if {p.name for p in directory.iterdir()} != SAVE_SHA256.keys():
        raise ValueError("Unexpected release roster inventory")
    if {name: hashlib.sha256(data).hexdigest() for name, data in saves.items()} != SAVE_SHA256:
        raise ValueError("Release roster differs from reviewed saves")
    return archive_hashes()


def verify_archive(archive: zipfile.ZipFile) -> None:
    """Check the final ZIP independently of BUILD.json and the input directory."""
    entries = [info for info in archive.infolist() if info.filename.lower().endswith(".d2s")]
    expected = archive_hashes()
    if len(entries) != len(expected) or {info.orig_filename for info in entries} != expected.keys():
        raise ValueError("Unexpected packaged roster inventory")
    for info in entries:
        with archive.open(info) as stream:
            if hashlib.file_digest(stream, "sha256").hexdigest() != expected[info.filename]:
                raise ValueError("Packaged roster differs from reviewed saves")
