"""Only the reviewed synthetic offline characters may ship in a release."""
from __future__ import annotations

import hashlib
from pathlib import Path
import zipfile


CLASSIC_DIR = "1.14d-saves"
D2R_DIR = "d2r-saves"

# tools/d2r-test-saves outputs (7 classic v96 saves + 8 D2R 3.4 v105 saves).
# Review generator recipe and byte changes together. Never source pins from a runner manifest.
CLASSIC_SAVE_SHA256 = {
    "TestAmazon.d2s": "1b86caab35b128a76ad1f1221dfeb678e3f696b40ad489b147bb9be915c512e5",
    "TestSorc.d2s": "0e73a711bc5b96ded644ce1a0dcaadccd0be9ed074cc2eb91a759352ed5789f5",
    "TestNecro.d2s": "1056df87beb2e1b158f74dcce714d684a06970368dfd3e5c76b5dbfde123a6b0",
    "TestPaladin.d2s": "eb6c76e7b0044087c83fd8230637f11805fc06c995f74dab9dc84cc64a8794fb",
    "TestBarb.d2s": "f80dc8d70ac4310aa19f98f47024c44f4a80811a2199040506ba1a16f618d3ac",
    "TestDruid.d2s": "32ab181e0fe73bf18071b781533464c3c37aa189649bff9fda115f013b1694dc",
    "TestAssassin.d2s": "d54af4f5f41734ff9c7e333fc903a165caf8cb127af681b2dee7b9954c5f1e44",
}

D2R_SAVE_SHA256 = {
    "TestAmazon.d2s": "92c8efe846a63c47eee37a59363aeac88a7731532103128e895a2b437373e332",
    "TestSorc.d2s": "6ba4da41e1a9377073526912a168328dd3f7cc61d0d2be82cfa705c43e044a0a",
    "TestNecro.d2s": "78b2fdafd04021fe62c54065f79e3247232156d7be3f7ccf79c9fd4fa22222e0",
    "TestPaladin.d2s": "470919dda308d5fbb2c07ea4fcfc1598a08aec825743cce30d9bd71fb24aea4c",
    "TestBarb.d2s": "82c84e4bcd7299903cb9562db31cdc53b535ee26e7df164b198708a2fcdcc04e",
    "TestDruid.d2s": "068946494e1b008881fada17c58549ff9d4bf24537c86c5b404643ca163c796c",
    "MosaicSin.d2s": "d4af8d4dc268c7c0eb3fc2851d2bc1f65c27a05045e185dde928c92946c49daa",
    "TestWarlock.d2s": "0e7269e45d399f53d6d6afc72a01d23293e90bf206ec07dbaedbf882a5aac80b",
}


def archive_path(name: str, folder: str = CLASSIC_DIR) -> str:
    return f"{folder}/{name}"


def archive_hashes() -> dict[str, str]:
    out = {archive_path(name, CLASSIC_DIR): digest for name, digest in CLASSIC_SAVE_SHA256.items()}
    out.update({archive_path(name, D2R_DIR): digest for name, digest in D2R_SAVE_SHA256.items()})
    return out


def _check_folder(directory: Path, expected_names: set[str]) -> None:
    if not directory.is_dir() or directory.is_symlink():
        raise ValueError("Missing or invalid release roster folder")
    entries = list(directory.iterdir())
    if any(p.is_symlink() or not p.is_file() for p in entries):
        raise ValueError("Unexpected release roster entry")
    if {p.name for p in entries} != expected_names:
        raise ValueError("Unexpected release roster inventory")


def verified_hashes(directory: Path, saves: dict[str, bytes], d2r_directory: Path | None = None) -> dict[str, str]:
    """Verify exact roster filenames and bytes for both 1.14d-saves and d2r-saves."""
    if d2r_directory is None:
        if not directory.is_dir() or directory.is_symlink():
            raise ValueError("Missing or invalid release roster root")
        top = list(directory.iterdir())
        if {p.name for p in top} != {CLASSIC_DIR, D2R_DIR} or any(p.is_symlink() or not p.is_dir() for p in top):
            raise ValueError("Unexpected release roster root inventory")
        classic_dir = directory / CLASSIC_DIR
        d2r_dir = directory / D2R_DIR
    else:
        classic_dir = directory
        d2r_dir = d2r_directory
    _check_folder(classic_dir, set(CLASSIC_SAVE_SHA256))
    _check_folder(d2r_dir, set(D2R_SAVE_SHA256))
    expected = archive_hashes()
    if {path: hashlib.sha256(data).hexdigest() for path, data in saves.items()} != expected:
        raise ValueError("Release roster differs from reviewed saves")
    return expected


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
