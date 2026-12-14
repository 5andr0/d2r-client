"""Synthetic release roster checks. Run with python -I -B scripts/test_release_roster.py."""
import hashlib
import io
from pathlib import Path
import sys
import tempfile
import unittest
from unittest.mock import patch
import zipfile

HERE = Path(__file__).resolve().parent
sys.path[:0] = [str(HERE), str(HERE.parent / "tools/ci")]
import generate_roster
import release_roster as roster


def hashes(entries):
    return {name: hashlib.sha256(data).hexdigest() for name, data in entries.items()}


class RosterTests(unittest.TestCase):
    def test_pins_match_generator_names(self):
        pins = roster.SAVE_SHA256
        self.assertEqual(len(pins), 7)
        self.assertEqual(set(pins), {b.name + ".d2s" for b in generate_roster.BUILDS})
        self.assertEqual(len(set(pins.values())), 7)
        for digest in pins.values():
            self.assertRegex(digest, r"^[0-9a-f]{64}$")

    def test_exact_input_names_and_bytes(self):
        saves = {"Hero.d2s": b"synthetic"}
        with tempfile.TemporaryDirectory() as tmp, patch.object(roster, "SAVE_SHA256", hashes(saves)):
            folder = Path(tmp)
            path = folder / "Hero.d2s"
            path.write_bytes(saves[path.name])
            verified = roster.verified_hashes(folder, saves)
            self.assertEqual(verified, hashes({"1.14d-saves/Hero.d2s": saves[path.name]}))
            self.assertIsNot(verified, roster.SAVE_SHA256)
            for other in ({}, {"Hero.d2s": b"changed"}, {"Other.d2s": b"synthetic"}):
                with self.subTest(entries=other), self.assertRaises(ValueError):
                    roster.verified_hashes(folder, other)
            extra = folder / "manifest.json"
            extra.write_bytes(b"{}")
            with self.assertRaises(ValueError):
                roster.verified_hashes(folder, saves)
            extra.unlink()
            path.rename(folder / "Hero.D2S")
            with self.assertRaises(ValueError):
                roster.verified_hashes(folder, saves)

    def test_exact_archive_members(self):
        hero = ("1.14d-saves/Hero.d2s", b"synthetic")

        def verify(entries):
            buf = io.BytesIO()
            with zipfile.ZipFile(buf, "w", zipfile.ZIP_DEFLATED) as z:
                z.writestr("BUILD.json", b"{}")
                for name, data in entries:
                    z.writestr(name, data)
            with zipfile.ZipFile(buf) as z:
                roster.verify_archive(z)

        with patch.object(roster, "SAVE_SHA256", hashes({"Hero.d2s": hero[1]})):
            verify([hero])
            for entries in ([], [(hero[0], b"changed")], [("1.14d-saves/Other.d2s", hero[1])],
                            [("1.14d-saves/Hero.D2S", hero[1])], [("1.14d-saves/sub/Hero.d2s", hero[1])],
                            [("Hero.d2s", hero[1])], [("d2r-saves/Hero.d2s", hero[1])],
                            [hero, ("Hero.d2s", hero[1])], [hero, ("1.14d-saves/Extra.D2S", b"extra")]):
                with self.subTest(entries=entries), self.assertRaises(ValueError):
                    verify(entries)
            with self.assertWarns(UserWarning), self.assertRaises(ValueError):
                verify([hero, hero])


if __name__ == "__main__":
    unittest.main()
