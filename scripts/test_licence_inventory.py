"""Synthetic checked-out notices and stages for offline packaging and hosted upload tests."""
from contextlib import contextmanager
import io
import json
from pathlib import Path
import sys
import unittest
from unittest.mock import patch
import tempfile
import zipfile

sys.path.insert(0, str(Path(__file__).resolve().parent))
import package_playtest as pp

pl, ps, inventory = pp.PL, pp.PS, pp.inventory
GPL = "licenses/dxbc-shader-translator/"
READER = "casc-reader 1.2.3"
MIT = "MIT License\n\nCopyright (c) Example\n"
NOTICE = "# Notice\n\nExample reader attributions\n"
ARCHIVE = GPL + "dxbc-shader-translator-source.zip"
FORK_FILE = b"// synthetic crate\n"
LINKED_FORKS = {"example-lib": "e" * 40, "wgpu": "d" * 40}
MPL = "licenses/MPL-2.0-SOURCE.txt"
SYMPHONIA = "https://github.com/pdeljanov/Symphonia"
MPL_CRATES = {"symphonia": "a" * 64, "symphonia-core": "b" * 64}
MPL_HEADER = (
    "d2r-client.exe statically links the crates below, which are Covered\n"
    "Software under the Mozilla Public License, version 2.0 (standard-licences/MPL-2.0.txt). They are\n"
    "used unmodified, exactly as published on crates.io (the archive checksums are those of the\n"
    "build's Cargo.lock). As MPL-2.0 section 3.2(a) requires, their Source Code Form is available from\n"
    "these locations at no charge. The rest of each program is a Larger Work (MPL-2.0 section 3.3) under\n"
    "its own licence (README.txt); the MPL-2.0 applies only to the files of these crates.\n\n")
CRATES = {
    "d2r-client.exe": [
        f"{READER} | MIT | https://github.com/5andr0/casc-reader-rs | path casc-reader-rs",
        "d2r-client 1.0.0 | AGPL-3.0-or-later | - | d2r-client . | own",
        f"example 1.0.0 | MIT | - | git {pl.OWNER}example-lib {LINKED_FORKS['example-lib']}",
        *(f"{name} 0.5.5 | MPL-2.0 | {SYMPHONIA} | crates.io" for name in MPL_CRATES),
    ],
    "d2r-realm.exe": ["d2r-realm 1.0.0 | AGPL-3.0-or-later | - | d2r-client tools/d2r-realm | own"],
    "dxbc-shader-translator.exe": [
        "d2r-shader-client 1.0.0 | MIT | - | dxbc-shader-translator crates/client | own",
        "dxbc-shader-translator 1.0.0 | AGPL-3.0-or-later | - | dxbc-shader-translator . | own",
        f"naga 1.0 | MIT | - | git {pl.OWNER}wgpu {LINKED_FORKS['wgpu']}",
        "other 1.0.0 | MIT | - | crates.io",
    ],
}
DEPENDENCIES = {
    f"crates/{exe}.txt": (f"Rust crates of {exe}\n\n" + "\n".join(rows) + "\n").encode()
    for exe, rows in CRATES.items()
}
DEPENDENCIES["crate-licences.txt"] = (
    f"===== {READER} : LICENSE =====\n{MIT}\n===== {READER} : NOTICE.md =====\n{NOTICE}\n"
    "===== example 1.0.0 : LICENSE =====\nMIT License\n"
    "===== naga 1.0 : LICENSE =====\nMIT License\n"
    "===== other 1.0.0 : LICENSE =====\nMIT License\n"
    + "".join(f"\n===== {name} 0.5.5 : LICENSE =====\nExample MPL text\n" for name in MPL_CRATES)).encode()
SERVER_TEXTS = {
    name: f"Example notice for {name}\n".encode() for name in inventory.SERVER_NOTICES
}
SERVER_CRATES = [
    "d2-server 1.0.0 | AGPL-3.0-or-later | - | d2-server . | own",
    "other 1.0.0 | MIT | - | crates.io",
]
SERVER_TEXTS["crates.txt"] = ("Rust crates of d2-server.exe\n\n" + "\n".join(SERVER_CRATES) + "\n").encode()


def install_reviewed_inputs(case):
    """Stand in for the independent Git checkout and reviewed content pins in synthetic layouts."""
    def tree(ws, rev):
        if (ws / "revision").read_text() != rev:
            raise ValueError("Wrong checkout")
        return {f"{ws.name}/{name}": (ws / name).read_bytes() for name in ("Cargo.toml", "Cargo.lock", "src/main.rs")}

    case.enterContext(patch.object(pl, "translator_tree", side_effect=tree))
    case.enterContext(patch.object(inventory, "CLIENT_DEPENDENCIES", {k: pl.sha(v) for k, v in DEPENDENCIES.items()}))
    case.enterContext(patch.object(inventory, "SERVER_NOTICES", {k: pl.sha(v) for k, v in SERVER_TEXTS.items()}))
    digest = pl.sha(f"{pl.sha(FORK_FILE)}  naga/src/lib.rs\n".encode())
    case.enterContext(patch.object(inventory, "FORK_SOURCES", {("wgpu", c * 40): digest for c in ("1", "d")}))


def write(path, data):
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_bytes(data)


def client_notices(root, revisions, programs, files):
    """Keep the caller's independent path list, mocked pins and binary hashes."""
    repos = {k: v for k, v in revisions.items() if not k.startswith("fork/")}
    forks = {k: v for k, v in revisions.items() if k.startswith("fork/")}
    translator = next(p for p in pl.PROGRAMS if p.gpl_ok)
    files["licenses/README.txt"] = pl.readme(repos, forks, "AGPL-3.0-or-later", [translator.exe], True).encode()
    files["licenses/LICENSE.txt"] = pl.text(pl.HERE.parent / "LICENSE").encode()
    write(root / "d2r-client/LICENSE", files["licenses/LICENSE.txt"])
    for key in files:
        if key.startswith("licenses/standard-licences/"):
            files[key] = pl.text(pl.TEXTS / Path(key).name).encode()
        if key.startswith("licenses/notices/") and key != "licenses/notices/THIRD-PARTY-SOURCES.txt":
            write(root / key.removeprefix("licenses/notices/"), files[key])
    files["licenses/notices/THIRD-PARTY-SOURCES.txt"] = pl.ported_index({n.crate for n in pl.PORTED}).encode()
    files["licenses/DXC.txt"] = pl.dxc_note().encode()
    reader = root / "casc-reader-rs"
    write(reader / "Cargo.toml", b'[package]\nname = "casc-reader"\nversion = "1.2.3"\nlicense = "MIT"\n')
    write(reader / "LICENSE", MIT.encode())
    write(reader / "NOTICE.md", NOTICE.encode())
    files.update({"licenses/" + key: data for key, data in DEPENDENCIES.items()})
    for exe, rows in CRATES.items():
        programs[exe]["crates"] = len(rows)
    write(root / "d2r-client/Cargo.lock", "".join(
        f'[[package]]\nname = "{name}"\nversion = "0.5.5"\nsource = "{pl.REGISTRY}"\nchecksum = "{digest}"\n'
        for name, digest in MPL_CRATES.items()).encode())
    files[MPL] = (MPL_HEADER + "\n".join(
        f"{name} 0.5.5 (MPL-2.0)\n  https://crates.io/crates/{name}/0.5.5\n"
        f"  archive https://crates.io/api/v1/crates/{name}/0.5.5/download sha256 {digest}\n"
        f"  repository {SYMPHONIA}\n" for name, digest in MPL_CRATES.items())).encode()
    rev = repos[pl.TRANSLATOR_REPO]
    ws = root / pl.TRANSLATOR_REPO
    write(root / "d2r-client" / pl.TRANSLATOR_PIN,
          f'[translator]\nrepository = "{pl.TRANSLATOR_URL}"\nrev = "{rev}"\n'.encode())
    write(ws / "revision", rev.encode())
    write(ws / "Cargo.toml", b"[workspace]\n")
    write(ws / "src/main.rs", b"fn main() {}\n")
    fork = forks["fork/wgpu"]
    url = pl.OWNER + "wgpu"
    write(ws / "Cargo.lock", (f'[[package]]\nname = "naga"\nversion = "1.0"\n'
                              f'source = "git+{url}?rev={fork}#{fork}"\n'
                              f'[[package]]\nname = "other"\nversion = "1.0.0"\nsource = "{pl.REGISTRY}"\n'
                              f'checksum = "{"c" * 64}"\n').encode())
    dep = f"git/wgpu-{fork[:12]}/naga"
    archive = "dxbc-shader-translator-source.zip"
    files[GPL + archive] = pl.deterministic_zip(pl.translator_tree(ws, rev) | {dep + "/src/lib.rs": FORK_FILE})
    files[GPL + "BUILD.txt"] = pl.public_build(translator, rev, archive).encode()
    files[GPL + "GPL-SOURCE.txt"] = (
        pl.gpl_declaration(translator.exe)
        + f"Its own crates are published in {pl.TRANSLATOR_URL} under the licences their Cargo.toml names\n"
        + "(the repository's LICENSE files and NOTICES.md):\n"
        + "  d2r-shader-client 1.0.0 (MIT)\n"
        + "  dxbc-shader-translator 1.0.0 (AGPL-3.0-or-later)\n"
        + "Section 13 of the GPLv3 and of the AGPLv3 permits this combination. "
        + "The program's other crates keep\n"
        + "their own licences (../crates/dxbc-shader-translator.exe.txt, ../crate-licences.txt).\n\n"
        + pl.source_statement(rev, archive, pl.sha(files[GPL + archive]), True)
        + f"  workspace {pl.TRANSLATOR_REPO} {rev}: the complete tree of {pl.TRANSLATOR_URL} at commit {rev} (crates ., crates/client)\n"
        + f"  git crate naga 1.0: {url} commit {fork} ({dep})\n"
        + "  and the unmodified crates.io crates at the versions and checksums of dxbc-shader-translator/Cargo.lock:\n"
        + f"    other 1.0.0 sha256 {'c' * 64}\n"
        + f"\nExecutable SHA-256 {programs[translator.exe]['sha256']}\nBuild instructions: BUILD.txt\n").encode()


def server_notices(files, sources):
    rows = "".join(f"  {k} {sources[k]}  ({ps.SOURCE_URL}{k})\n" for k in (ps.SERVER_REPO, *ps.PINNED))
    files["licenses/d2-server/LICENSE.txt"] = pl.text(pl.HERE.parent / "LICENSE").encode()
    files["licenses/d2-server/standard-licences/MIT.txt"] = pl.text(pl.TEXTS / "MIT.txt").encode()
    files.update({f"{ps.LICENCE_DIR}/{k}": data for k, data in SERVER_TEXTS.items()})
    files["licenses/d2-server/README.txt"] = (
        "d2-server.exe\n\nThis Diablo II 1.14d game server is licensed under AGPL-3.0-or-later (LICENSE.txt).\n"
        f"The Windows build uses these source revisions.\n{rows}\n"
        "See crates.txt for Rust dependencies and crate-licences.txt for their licence texts.\n"
        "The notices for source code used by each repository are in notices/<repository>/.\n\n"
        "This package includes no game data. The server reads files from your licensed installation\n"
        "of Diablo II 1.14d or Diablo II: Resurrected. Diablo and Blizzard Entertainment are trademarks\n"
        "of Blizzard Entertainment, Inc. This project is not affiliated with or endorsed by Blizzard Entertainment.\n").encode()


@contextmanager
def changed_fork(directory, name, revision):
    """Regenerate the README and transport hash to agree with the changed stage."""
    manifest = directory / pl.STAGE_JSON
    key = "licenses/README.txt"
    path = directory / key
    original, readme = manifest.read_bytes(), path.read_bytes()
    record = json.loads(original)
    revisions = record["revisions"]
    if revision is None:
        del revisions[name]
    else:
        revisions[name] = revision
    repos = {k: v for k, v in revisions.items() if not k.startswith("fork/")}
    forks = {k: v for k, v in revisions.items() if k.startswith("fork/")}
    data = pl.readme(repos, forks, inventory.PROJECT, [inventory.TRANSLATOR + ".exe"], True).encode()
    record["files"][key] = pl.sha(data)
    try:
        path.write_bytes(data)
        manifest.write_text(json.dumps(record))
        pl.load_stage(directory)
        yield
    finally:
        path.write_bytes(readme)
        manifest.write_bytes(original)


@contextmanager
def rehashed(directory, module, name, old, new):
    manifest = directory / module.STAGE_JSON
    original = manifest.read_bytes()
    path = directory / name
    data = path.read_bytes()
    changed = data.replace(old, new, 1)
    if data == changed:
        raise ValueError("fixture does not match mutation")
    record = json.loads(original)
    record["files"][name] = pl.sha(changed)
    try:
        path.write_bytes(changed)
        manifest.write_text(json.dumps(record), encoding="utf-8")
        module.load_stage(directory)  # Still passes the producer's transport checks.
        yield
    finally:
        path.write_bytes(data)
        manifest.write_bytes(original)


class LicenceTests(unittest.TestCase):
    def setUp(self):
        install_reviewed_inputs(self)
        self.root = Path(self.enterContext(tempfile.TemporaryDirectory()))
        revisions = {name: str(i) * 40 for i, name in enumerate((*pl.OWN_REPOS, pl.TRANSLATOR_REPO), 1)}
        revisions.update({"fork/" + k: v for k, v in LINKED_FORKS.items()})
        programs = {p.exe: {"sha256": pl.sha(p.exe.encode())} for p in pl.PROGRAMS}
        self.stage = {"revisions": revisions, "programs": programs}
        self.files = {name: name.encode() for name in inventory.CLIENT_FILES}
        client_notices(self.root, revisions, programs, self.files)
        self.server = {"sources": {name: "f" * 40 for name in (ps.SERVER_REPO, *ps.PINNED)},
                       "crates": len(SERVER_CRATES),
                       "built_utc": "2026-01-01T00:00:00Z", "exe": {"bytes": 1, "sha256": "a" * 64}}
        self.server_files = {name: name.encode() for name in inventory.SERVER_FILES}
        server_notices(self.server_files, self.server["sources"])

    def verify(self):
        inventory.verify_licences(self.root, pl, ps, self.stage, self.files, self.server, self.server_files)

    def reject_rehashed(self, changes, reason):
        files = self.files | changes
        self.assertNotEqual(files, self.files)
        stage = self.stage | {"files": {k: pl.sha(v) for k, v in files.items()}}
        with self.assertRaisesRegex(inventory.InventoryError, reason) as error:
            inventory.verify_licences(self.root, pl, ps, stage, files, self.server, self.server_files)
        self.assertNotIn("private-sentinel", str(error.exception))

    def test_rehashed_mpl_source(self):
        self.verify()
        original = self.files[MPL]
        header, first, last = original.split(b"\n\n")
        for case, changed in {
            "unrelated": b"private-sentinel",
            "missing": header + b"\n\n" + last,
            "duplicate": original + b"\n" + last,
            "swapped": b"\n\n".join((header, last.rstrip(), first)) + b"\n",
            "trailing": original + b"private-sentinel",
            "newline": original.rstrip(),
        }.items():
            with self.subTest(case=case):
                self.reject_rehashed({MPL: changed}, "MPL source")
        for old in (b"d2r-client.exe", b"unmodified", b"section 3.2(a)", b"symphonia-core", b"0.5.5",
                    b"(MPL-2.0)", b"https://crates.io/crates/", b"/api/v1/", b"/download", b"a" * 64,
                    b"b" * 64, SYMPHONIA.encode()):
            with self.subTest(field=old):
                self.reject_rehashed({MPL: original.replace(old, b"private-sentinel", 1)}, "MPL source")

    def test_mpl_requires_unambiguous_registry_lock(self):
        path = self.root / "d2r-client/Cargo.lock"
        original = path.read_bytes()
        for case, changed in {
            "absent": b"version = 4\n",
            "duplicate": original + original,
            "version": original.replace(b"0.5.5", b"0.5.6", 1),
            "source": original.replace(pl.REGISTRY.encode(), b"private-sentinel"),
            "checksum": original.replace(b"a" * 64, b"d" * 64),
            "malformed": original.replace(b"a" * 64, b"private-sentinel"),
        }.items():
            with self.subTest(case=case):
                path.write_bytes(changed)
                with self.assertRaises(inventory.InventoryError) as error:
                    self.verify()
                self.assertNotIn("private-sentinel", str(error.exception))
        # A new valid checksum must be taken from the checkout, never the submitted notice.
        path.write_bytes(original.replace(b"a" * 64, b"d" * 64))
        self.files[MPL] = self.files[MPL].replace(b"a" * 64, b"d" * 64)
        self.verify()

    def test_reviewed_crates_and_credits(self):
        client = "licenses/crates/d2r-client.exe.txt"
        self.reject_rehashed({key: self.files[key].replace(SYMPHONIA.encode(), b"private-sentinel")
                              for key in (MPL, client)}, "crate list")
        for key, old in (
            (client, b"MPL-2.0"),
            ("licenses/crates/d2r-realm.exe.txt", b"tools/d2r-realm"),
            ("licenses/crates/dxbc-shader-translator.exe.txt", b"d2r-shader-client"),
            ("licenses/crate-licences.txt", b"Example MPL text"),
        ):
            with self.subTest(key=key):
                self.reject_rehashed({key: self.files[key].replace(old, b"private-sentinel")}, "crate list")

    def test_exact_crate_counts(self):
        for name, record in (self.stage["programs"] | {"server": self.server}).items():
            count = record["crates"]
            for value in (9999, 0, True, float(count), str(count), None):
                with self.subTest(name=name, value=value), patch.dict(record, crates=value):
                    with self.assertRaisesRegex(inventory.InventoryError, "crate count"):
                        self.verify()

    def test_reviewed_fork_commit(self):
        key = "licenses/README.txt"
        self.stage["revisions"]["fork/example-lib"] = "a" * 40
        self.reject_rehashed({key: self.files[key].replace(b"e" * 40, b"a" * 40)}, "README forks")

    def test_forks_across_reviewed_programs(self):
        key = "crates/d2r-realm.exe.txt"
        program = self.stage["programs"]["d2r-realm.exe"]
        program["crates"] += 1
        for source, accepted in (
            (f"git {pl.OWNER}example-lib {'e' * 40} | proc-macro", True),
            (f"git {pl.OWNER}example-lib {'a' * 40}", False),
            (f"git {pl.OWNER}extra {'a' * 40}", False),
            (f"git {pl.OWNER}example-lib private-sentinel", False),
            (f"git {pl.OWNER}d2-proto {'3' * 40} | own, proc-macro", True),
            (f"git https://example.org/other {'b' * 40}", True),
        ):
            data = DEPENDENCIES[key] + f"other 1.0.0 | MIT | {pl.OWNER}ignored | {source}\n".encode()
            self.files["licenses/" + key] = data
            with self.subTest(source=source), patch.dict(inventory.CLIENT_DEPENDENCIES, {key: pl.sha(data)}):
                if accepted:
                    self.verify()
                else:
                    with self.assertRaisesRegex(inventory.InventoryError, "fork") as error:
                        self.verify()
                    self.assertNotIn("private-sentinel", str(error.exception))

    def test_rehashed_translator_credits_and_checksums(self):
        key = GPL + "GPL-SOURCE.txt"
        for old in (b"1.0.0 (AGPL", b"d2r-shader-client", b"crates ., crates/client", b"other 1.0.0",
                    b"c" * 64, b"unmodified crates.io"):
            with self.subTest(field=old):
                self.reject_rehashed({key: self.files[key].replace(old, b"private-sentinel")}, "translator")

    def test_self_consistent_bad_source(self):
        self.verify()
        original = self.files[ARCHIVE]
        note = self.files[GPL + "GPL-SOURCE.txt"]
        with zipfile.ZipFile(io.BytesIO(original)) as archive:
            entries = {name: archive.read(name) for name in archive.namelist()}
        bad = {"non-ZIP": b"private-sentinel", "trailing": original + b"suffix", "prefix": b"prefix" + original,
               "truncated": original[:-1], "empty": pl.deterministic_zip({})}
        for key in entries:
            bad["changed " + key] = pl.deterministic_zip(entries | {key: b"unrelated"})
            bad["missing " + key] = pl.deterministic_zip({k: v for k, v in entries.items() if k != key})
        for name in ("../escape", "/absolute", "git/extra", "dxbc-shader-translator/extra",
                     "dxbc-shader-translator/cargo.toml", "dxbc-shader-translator\\extra"):
            bad[name] = pl.deterministic_zip(entries | {name: b"private-sentinel"})
        first = next(iter(entries))
        for case in ("duplicate", "link", "comment", "large"):
            buffer = io.BytesIO(original)
            with zipfile.ZipFile(buffer, "a") as archive:
                if case == "duplicate":
                    with self.assertWarns(UserWarning):
                        archive.writestr(first, entries[first])
                if case == "link":
                    archive.getinfo(first).external_attr = 0o120777 << 16
                if case == "large":
                    archive.getinfo(first).file_size = 100_000_000
                # Setting a comment also flushes the edited central directory.
                archive.comment = b"private-sentinel" if case == "comment" else b""
            bad[case] = buffer.getvalue()
        for case, data in bad.items():
            with self.subTest(case=case):
                self.files[ARCHIVE] = data
                self.files[GPL + "GPL-SOURCE.txt"] = note.replace(pl.sha(original).encode(), pl.sha(data).encode())
                self.stage["files"] = {k: pl.sha(v) for k, v in self.files.items()}
                with self.assertRaises(inventory.InventoryError) as error:
                    self.verify()
                self.assertNotIn("private-sentinel", str(error.exception))

    def test_source_identity(self):
        for path in (self.root / "d2r-client" / pl.TRANSLATOR_PIN, self.root / pl.TRANSLATOR_REPO / "revision",
                     self.root / pl.TRANSLATOR_REPO / "src/main.rs"):
            with self.subTest(path=path):
                original = path.read_bytes()
                path.write_bytes(original.replace(b"4" * 40, b"5" * 40) if b"4" * 40 in original else b"changed")
                with self.assertRaises(inventory.InventoryError):
                    self.verify()
                path.write_bytes(original)
        # A reviewed list and README cannot override the independent translator lock.
        lock = self.root / pl.TRANSLATOR_REPO / "Cargo.lock"
        lock.write_bytes(lock.read_bytes().replace(b"d" * 40, b"1" * 40))
        with self.assertRaisesRegex(inventory.InventoryError, "translator dependency"):
            self.verify()

    def test_rehashed_server_texts(self):
        for key, original in self.server_files.items():
            with self.subTest(key=key):
                self.server_files[key] = original + b"private-sentinel"
                self.server["files"] = {k: pl.sha(v) for k, v in self.server_files.items()}
                with self.assertRaises(inventory.InventoryError) as error:
                    self.verify()
                self.assertNotIn("private-sentinel", str(error.exception))
                self.server_files[key] = original

    def test_server_formats(self):
        self.verify()
        self.server_files["licenses/d2-server/README.txt"] = ps.readme(self.server, "AGPL-3.0-or-later", False).encode()
        self.verify()
        self.server["sources"]["d2-proto"] = "e" * 40
        with self.assertRaises(inventory.InventoryError):
            self.verify()

    def test_misleading_notices(self):
        for key, old in (
            ("licenses/README.txt", "AGPL-3.0-or-later"), ("licenses/README.txt", "Section 13"),
            ("licenses/README.txt", "gateway-NOTICE.md"), ("licenses/README.txt", "gateway_source"),
            ("licenses/README.txt", "d2-server/"), ("licenses/README.txt", "DXC/"),
            ("licenses/README.txt", "d2r-client " + "1" * 40),
            ("licenses/crates/d2r-client.exe.txt", "MIT"), ("licenses/crates/d2r-client.exe.txt", "path casc-reader-rs"),
            ("licenses/crates/d2r-realm.exe.txt", "AGPL"), ("licenses/crates/dxbc-shader-translator.exe.txt", "AGPL"),
            ("licenses/crate-licences.txt", "NOTICE.md"), ("licenses/crate-licences.txt", "Copyright"),
            ("licenses/crate-licences.txt", "Example reader"), ("licenses/standard-licences/GPL-3.0.txt", "GNU"),
            ("licenses/notices/THIRD-PARTY-SOURCES.txt", "D2MOO"), ("licenses/notices/d2-proto/NOTICE.md", "NOTICE"),
            (GPL + "GPL-SOURCE.txt", "GNU Affero"), (GPL + "GPL-SOURCE.txt", "commit " + "4" * 40),
            (GPL + "GPL-SOURCE.txt", pl.TRANSLATOR_URL),
            (GPL + "GPL-SOURCE.txt", "git crate naga"), (GPL + "GPL-SOURCE.txt", "commit " + "d" * 40),
            (GPL + "GPL-SOURCE.txt", "SHA-256 "), (GPL + "GPL-SOURCE.txt", "Executable SHA-256"),
            (GPL + "BUILD.txt", "git checkout"), (GPL + "dxbc-shader-translator-source.zip", "PK"),
            ("licenses/DXC.txt", "LICENSE-LLVM.txt"), ("licenses/d2-server/README.txt", "f" * 40),
            ("licenses/d2-server/LICENSE.txt", "AFFERO"),
        ):
            with self.subTest(key=key, old=old):
                files = self.files if key in self.files else self.server_files
                original = files[key]
                self.assertIn(old.encode(), original)
                files[key] = original.replace(old.encode(), b"private-sentinel", 1)
                with self.assertRaises(inventory.InventoryError) as error:
                    self.verify()
                self.assertNotIn("private-sentinel", str(error.exception))
                files[key] = original


if __name__ == "__main__":
    unittest.main()
