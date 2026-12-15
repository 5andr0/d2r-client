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
sys.path[:0] = [str(HERE)]
import release_roster as roster


def hashes(entries):
    return {name: hashlib.sha256(data).hexdigest() for name, data in entries.items()}


class RosterTests(unittest.TestCase):
    def test_pins_cover_all_classic_and_d2r_classes(self):
        classic = roster.CLASSIC_SAVE_SHA256
        d2r = roster.D2R_SAVE_SHA256
        self.assertEqual(len(classic), 7)
        self.assertEqual(len(d2r), 8)
        self.assertEqual(set(classic), {
            "TestAmazon.d2s", "TestSorc.d2s", "TestNecro.d2s", "TestPaladin.d2s",
            "TestBarb.d2s", "TestDruid.d2s", "TestAssassin.d2s",
        })
        self.assertEqual(set(d2r), {
            "TestAmazon.d2s", "TestSorc.d2s", "TestNecro.d2s", "TestPaladin.d2s",
            "TestBarb.d2s", "TestDruid.d2s", "MosaicSin.d2s", "TestWarlock.d2s",
        })
        all_pins = roster.archive_hashes()
        self.assertEqual(len(all_pins), 15)
        self.assertEqual(len(set(all_pins.values())), 15)
        for digest in all_pins.values():
            self.assertRegex(digest, r"^[0-9a-f]{64}$")

    def test_exact_input_names_and_bytes(self):
        classic_raw = {"Hero.d2s": b"synthetic-classic"}
        d2r_raw = {"Warlock.d2s": b"synthetic-d2r"}
        saves = {
            f"{roster.CLASSIC_DIR}/Hero.d2s": classic_raw["Hero.d2s"],
            f"{roster.D2R_DIR}/Warlock.d2s": d2r_raw["Warlock.d2s"],
        }
        with (tempfile.TemporaryDirectory() as tmp,
              patch.object(roster, "CLASSIC_SAVE_SHA256", hashes(classic_raw)),
              patch.object(roster, "D2R_SAVE_SHA256", hashes(d2r_raw))):
            root = Path(tmp)
            cdir = root / roster.CLASSIC_DIR
            ddir = root / roster.D2R_DIR
            cdir.mkdir()
            ddir.mkdir()
            cpath = cdir / "Hero.d2s"
            dpath = ddir / "Warlock.d2s"
            cpath.write_bytes(classic_raw["Hero.d2s"])
            dpath.write_bytes(d2r_raw["Warlock.d2s"])

            verified = roster.verified_hashes(root, saves)
            self.assertEqual(verified, hashes(saves))
            self.assertEqual(roster.verified_hashes(cdir, saves, ddir), hashes(saves))

            for other in (
                {},
                saves | {f"{roster.CLASSIC_DIR}/Hero.d2s": b"changed"},
                saves | {f"{roster.D2R_DIR}/Warlock.d2s": b"changed"},
                {f"{roster.CLASSIC_DIR}/Other.d2s": classic_raw["Hero.d2s"],
                 f"{roster.D2R_DIR}/Warlock.d2s": d2r_raw["Warlock.d2s"]},
            ):
                with self.subTest(entries=other), self.assertRaises(ValueError):
                    roster.verified_hashes(root, other)

            extra = root / "manifest.json"
            extra.write_bytes(b"{}")
            with self.assertRaises(ValueError):
                roster.verified_hashes(root, saves)
            extra.unlink()

            extra_nested = ddir / "extra.txt"
            extra_nested.write_bytes(b"x")
            with self.assertRaises(ValueError):
                roster.verified_hashes(root, saves)
            extra_nested.unlink()

            cpath.rename(cdir / "Hero.D2S")
            with self.assertRaises(ValueError):
                roster.verified_hashes(root, saves)

    def test_exact_archive_members(self):
        classic_hero = (f"{roster.CLASSIC_DIR}/Hero.d2s", b"synthetic-classic")
        d2r_hero = (f"{roster.D2R_DIR}/Warlock.d2s", b"synthetic-d2r")

        def verify(entries):
            buf = io.BytesIO()
            with zipfile.ZipFile(buf, "w", zipfile.ZIP_DEFLATED) as z:
                z.writestr("BUILD.json", b"{}")
                for name, data in entries:
                    z.writestr(name, data)
            with zipfile.ZipFile(buf) as z:
                roster.verify_archive(z)

        with (patch.object(roster, "CLASSIC_SAVE_SHA256", hashes({"Hero.d2s": classic_hero[1]})),
              patch.object(roster, "D2R_SAVE_SHA256", hashes({"Warlock.d2s": d2r_hero[1]}))):
            verify([classic_hero, d2r_hero])
            for entries in (
                [],
                [classic_hero],
                [d2r_hero],
                [(classic_hero[0], b"changed"), d2r_hero],
                [classic_hero, (d2r_hero[0], b"changed")],
                [("1.14d-saves/Other.d2s", classic_hero[1]), d2r_hero],
                [("1.14d-saves/Hero.D2S", classic_hero[1]), d2r_hero],
                [("1.14d-saves/sub/Hero.d2s", classic_hero[1]), d2r_hero],
                [("Hero.d2s", classic_hero[1]), d2r_hero],
                [classic_hero, d2r_hero, ("Hero.d2s", classic_hero[1])],
                [classic_hero, d2r_hero, ("d2r-saves/Extra.D2S", b"extra")],
            ):
                with self.subTest(entries=entries), self.assertRaises(ValueError):
                    verify(entries)
            with self.assertWarns(UserWarning), self.assertRaises(ValueError):
                verify([classic_hero, classic_hero, d2r_hero])


if __name__ == "__main__":
    unittest.main()
