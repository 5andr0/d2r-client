"""Offline publication audit checks. Run python -I -B tools/test_translator_audit.py."""
import json
import os
import shutil
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path


RULES = """terms = ['fixture.hub', 'Users/example-profile', '/home/example-account',
           'fixture+mail@', 'fixture-handle']"""
TOOLCHAIN = '[toolchain]\nchannel = "1.99.1"\n'
NOREPLY = "fixture@users.noreply.github.com"
MANIFEST = "patches/dependencies.json"
TEST_PATH = "tests/disassembly.rs"
TEST_HASH = "f2823c56967c1666fe956ce9c00c7711ce89ef50db4dbb76746497924fe8ab79"


def manifest():
    return json.dumps({
        "schema": "dxbc-shader-translator-patched-crates-v1",
        "packages": [{
            "name": "iridia-dxbc", "version": "0.5.0",
            "base_files": {TEST_PATH: TEST_HASH, "other.rs": "a" * 64},
            "postimage_files": {TEST_PATH: TEST_HASH},
        }],
    }, indent=1) + "\n"


class PublicationAudit(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        self.client = self.root / "client"
        self.public = self.root / "fixture.hub"
        self.script = self.client / "tools" / "translator_source.py"
        self.rules = self.client / ".workspace" / "translator-audit.toml"
        for repo in (self.client, self.public):
            repo.mkdir()
            self.git(repo, "init", "-q")
        self.script.parent.mkdir()
        shutil.copyfile(Path(__file__).with_name(self.script.name), self.script)
        self.rules.parent.mkdir()
        self.write(self.client / ".gitignore", "/.workspace/\n")
        self.write(self.rules, RULES)
        self.write(self.public / "rust-toolchain.toml", TOOLCHAIN)
        self.base = self.commit("First export")

    @staticmethod
    def write(path, text):
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(text, encoding="utf-8", newline="\n")

    def git(self, repo, *args, name="Fixture", email=NOREPLY):
        env = dict(os.environ, GIT_AUTHOR_NAME=name, GIT_COMMITTER_NAME=name,
                   GIT_AUTHOR_EMAIL=email, GIT_COMMITTER_EMAIL=email)
        return subprocess.run(["git", "-C", str(repo), "-c", "commit.gpgsign=false",
                               "-c", "core.hooksPath=" + str(self.root / "no-hooks"), *args],
                              env=env, capture_output=True, check=True, text=True).stdout.strip()

    def commit(self, msg, **identity):
        self.git(self.public, "add", "-A")
        self.git(self.public, "commit", "-qm", msg, **identity)
        return self.git(self.public, "rev-parse", "HEAD")

    def cli(self, *args, expected=0):
        proc = subprocess.run([sys.executable, "-I", "-B", str(self.script), *map(str, args)],
                              cwd=self.root, capture_output=True, text=True)
        self.assertEqual(proc.returncode, expected, proc.stdout + proc.stderr)
        self.assertEqual(proc.stderr, "")
        return proc.stdout

    def audit(self, *extra, clean=False):
        result = self.cli("audit", "--public", self.public, *extra, expected=0 if clean else 1)
        for token in ("fixture", "example-", "traceback", "users.noreply", str(self.root).lower()):
            self.assertNotIn(token, result.lower())
        return result

    def test_requires_valid_untracked_rules(self):
        self.rules.unlink()
        self.assertIn("--rules", self.audit())
        override = self.root / "fixture-override.toml"
        self.write(override, RULES)
        self.audit("--rules", override, clean=True)
        for data in (b"", b"terms = []", b"terms = [' ']", b"terms = [1]", b"terms = 'fixture'",
                     b"terms = ['fixture']\nextra = 1", b"terms = ['fixture", b"\xff"):
            with self.subTest(data=data):
                self.rules.write_bytes(data)
                self.assertIn("--rules", self.audit())
        self.write(self.rules, RULES)
        self.git(self.client, "add", "-f", ".workspace/translator-audit.toml")
        self.assertIn("--rules", self.audit())

    def test_literal_matching_and_licence_exception(self):
        self.write(self.public / "src.rs", r"D:\Users\sample fixtureXhub fixtureemail@ /home/sample")
        self.write(self.public / "licences/vendor", "decompile or reverse engineer the executable")
        self.commit("Add synthetic fixtures")
        self.audit(clean=True)
        self.write(self.public / "licences/vendor", r"decompile D:\\Users\\EXAMPLE-profile\file")
        self.write(self.public / "LICENSE", "/home/example-account")
        self.write(self.public / "LICENSE-MIT", "fixture+mail@example.invalid")
        self.write(self.public / "src.rs", "FIXTURE.HUB\nFixture-Handle")
        self.commit("Update fixtures")
        self.git(self.public, "rm", "--cached", "src.rs")
        result = self.audit("--since", "HEAD")
        self.assertEqual(result.count("private term"), 5, result)
        self.assertNotIn("recovered code", result)

    def test_generic_rules_and_binary_guard(self):
        self.write(self.public / "src.rs", "FUN_abcdef\nrecovered code\nCo-Authored-By: fixture")
        self.write(self.public / "LICENSE", "10.1.2.3\n192.168.1.7\nvisibility: private\nD:/b/fixture")
        self.write(self.public / "fixture.hub.dll", "test")
        self.write(self.public / "other", "x\0y")
        self.commit("Export")
        result = self.audit()
        for category in ("executable address", "recovered code", "AI attribution", "private path",
                         "private wiki", "path: private term"):
            self.assertIn(category, result)
        self.assertEqual(result.count(": host"), 2)
        self.assertEqual(result.count("binary or compiled file"), 2)
        self.assertNotIn("abcdef", result)
        self.assertNotIn("192.168", result)

    def test_root_gitignore_may_name_the_assistant_files(self):
        self.write(self.public / ".gitignore", "/target/\n/.workspace/\nAGENTS.md\nCLAUDE.md\nGEMINI.md\n/.claude/\n")
        self.commit("Ignore local files")
        self.audit(clean=True)
        # Only exact ignore lines of the root .gitignore: a comment, another file or other patterns still count.
        self.write(self.public / ".gitignore", "CLAUDE.md\n# Claude\nCLAUDE.md # fixture.hub\n/.claude/\n")
        self.write(self.public / "nested" / ".gitignore", "CLAUDE.md\n")
        self.write(self.public / "notes.txt", "CLAUDE.md\n")
        self.commit("Change ignores")
        result = self.audit("--since", "HEAD")
        self.assertEqual(result.count("AI attribution"), 4, result)
        self.assertEqual(result.count("private term"), 1, result)

    def test_verified_manifest_entries_still_scan_private_terms_and_adjacent_lines(self):
        self.write(self.public / MANIFEST, manifest())
        self.commit("Record dependency hashes")
        self.audit(clean=True)
        self.write(self.rules, f"terms = ['{TEST_PATH}']")
        result = self.audit()
        self.assertEqual(result.count(": private term"), 2, result)
        self.assertNotIn(TEST_PATH, result)
        self.assertNotIn("recovered code", result)
        self.write(self.rules, RULES)
        self.write(self.public / MANIFEST, manifest().replace("other.rs", "decompile copilot fixture.hub"))
        self.commit("Change a neighboring entry")
        result = self.audit()
        for category in ("recovered code", "AI attribution", "private term"):
            self.assertEqual(result.count(category), 1, result)

    def test_manifest_exception_rejects_near_misses_in_history(self):
        good = manifest()
        pair = f'"{TEST_PATH}": "{TEST_HASH}"'
        revisions = []
        for bad in (
            good.replace(TEST_PATH, "src/" + TEST_PATH),
            good.replace(TEST_PATH, TEST_PATH + ".bak"),
            good.replace(TEST_HASH, "0" * 64),
            good.replace(TEST_HASH, TEST_HASH[:-1]),
            good.replace("iridia-dxbc", "other"),
            good.replace("0.5.0", "0.5.1"),
            good.replace("patched-crates-v1", "other"),
            good.replace("base_files", "source"),
            good.replace(pair, pair + ', "note": "inline"'),
            good.replace(pair, pair + " // copilot fixture.hub"),
            good.replace(pair, pair + ",\n    " + pair),
            good.rstrip()[:-1],
        ):
            self.write(self.public / MANIFEST, bad)
            revisions.append(self.commit("Change manifest"))
        self.write(self.public / MANIFEST, good)
        self.write(self.public / "nested" / MANIFEST, good)
        self.write(self.public / "src.rs", pair)
        self.write(self.public / TEST_PATH, "fn disassemble() {}")
        self.commit("Restore manifest and add source")
        result = self.audit()
        for rev in revisions:
            self.assertRegex(result, rf"commit {rev[:12]} object .*: disassembly / recovered code")
        head = self.audit("--since", "HEAD")
        self.assertEqual(head.count("recovered code"), 5, head)
        self.assertIn("path: disassembly / recovered code", head)

    def test_history_includes_deleted_files_messages_and_both_identities(self):
        doc = self.public / "licences/prior"
        self.write(doc, "fixture.hub")
        prior = self.commit("Earlier\n\n\x01fixture-handle", name="Fixture.hub",
                            email="fixture+mail@users.noreply.github.com.invalid")
        doc.unlink()
        self.commit("Remove old licence")
        for extra in ((), ("--since", self.base)):
            result = self.audit(*extra)
            self.assertIn(prior[:12], result)
            for match in ("line 1", "author", "committer", "message"):
                self.assertIn(f"{match}: private term", result)
            self.assertEqual(result.count("not a noreply address"), 2)
        self.audit("--since", prior, clean=True)

    def test_error_redaction(self):
        self.assertIn("blocked", self.audit("--since", "fixture-bad-revision"))
        self.assertIn("blocked", self.audit("--rules", self.root / "fixture-missing"))
        for channel in ('"fixture.hub"', '"fixture.hub'):
            self.write(self.public / "rust-toolchain.toml", "[toolchain]\nchannel = " + channel)
            self.commit("Invalid channel")
            self.audit()

    def test_local_replacement_cannot_hide_published_content(self):
        self.write(self.rules, "terms = ['stable', 'fixture.hub']")
        self.write(self.public / "rust-toolchain.toml", '[toolchain]\nchannel = "stable"\n')
        head = self.commit("fixture.hub")
        self.git(self.public, "replace", head, self.base)
        result = self.audit()
        self.assertIn("not an exact release", result)
        self.assertNotIn("stable", result)
        self.assertIn("message: private term", result)

    def test_public_commands_need_no_rules(self):
        self.rules.unlink()
        pin = ('[translator]\nrepository = "https://github.com/example-owner/dxbc-shader-translator"\n'
               f'rev = "{self.base}"\n')
        self.write(self.client / "translator-source.toml", pin)
        self.write(self.client / "Cargo.toml",
                   'dep = { git = "https://github.com/example-owner/d2r-engine", rev = "' + self.base + '" }\n')
        self.assertIn(self.base, self.cli("pin"))
        # A synthetic repository without a SOURCE.json reaches the ordinary divergence check.
        self.assertIn("has no SOURCE.json", self.cli("check", "--engine", self.public,
                                                    "--public", self.public, expected=1))


if __name__ == "__main__":
    unittest.main()
