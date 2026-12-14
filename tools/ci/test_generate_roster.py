"""Synthetic, standard-library checks. Run with python -I -O tools/ci/test_generate_roster.py."""
import contextlib
import io
import json
import struct
import sys
import tempfile
import unittest
from pathlib import Path
from unittest.mock import Mock, patch

sys.path.insert(0, str(Path(__file__).resolve().parent))
import generate_roster as roster


def header(class_id, timestamp=0):
    data = bytearray(800)
    struct.pack_into("<3I", data, 0, 0xaa55aa55, 96, len(data))
    struct.pack_into("<16s", data, 20, roster.BUILDS[class_id].name.encode("ascii"))
    data[36], data[37], data[40], data[43] = 32, 15, class_id, 99
    struct.pack_into("<I", data, 48, timestamp)
    struct.pack_into("<I", data, 12, roster.checksum(data))
    return data


class RosterTests(unittest.TestCase):
    def test_recipes(self):
        self.assertEqual([b.hero_class for b in roster.BUILDS],
                         "Amazon Sorceress Necromancer Paladin Barbarian Druid Assassin".split())
        self.assertEqual(len({b.name.casefold() for b in roster.BUILDS}), 7)
        for build in roster.BUILDS:
            with self.subTest(hero=build.name):
                spec = roster.recipe(build)
                self.assertEqual(spec["level"], 99)
                self.assertTrue(spec["expansion"])
                self.assertFalse(spec["hardcore"])
                self.assertEqual(spec["skills"]["all"], 1)
                ranks = [spec["skills"].get(str(i), 1) for i in range(build.first_skill, build.first_skill + 30)]
                self.assertEqual(sorted(ranks), [1] * 25 + [5] + [20] * 4)
                slots = [e["slot"] for e in spec["items"] if "slot" in e]
                self.assertCountEqual(slots, roster.SLOTS[:-1] if build.code == "dru" else roster.SLOTS)
                self.assertCountEqual([e["belt"] for e in spec["items"] if "belt" in e], range(16))

    def test_timestamp_is_the_only_normalized_input(self):
        with tempfile.TemporaryDirectory() as tmp:
            name = roster.BUILDS[0].name
            path = Path(tmp) / f"{name}.d2s"
            for timestamp in (1, 0xffffffff):
                path.write_bytes(header(0, timestamp))
                roster.normalize(path, 0, name)
                self.assertEqual(path.read_bytes(), header(0, roster.LAST_PLAYED))

    def test_rejects_bad_input_before_writing(self):
        with tempfile.TemporaryDirectory() as tmp:
            name = roster.BUILDS[0].name
            path = Path(tmp) / f"{name}.d2s"
            for data, error in [(header(0)[:-1], "header"), (header(0)[:-1] + b"x", "checksum"),
                                (header(1), "name"), (b"", "regular save")]:
                with self.subTest(error=error):
                    path.write_bytes(data)
                    with self.assertRaisesRegex(ValueError, error):
                        roster.normalize(path, 0, name)
                    self.assertEqual(path.read_bytes(), data)

    def test_base_stats_match_exactly(self):
        line = b"base\tid=12\tlayer=0\traw=0x63\n"
        stats = {12: 99}
        roster.verify_server_stats(line + b"changed\tid=12\tlayer=0\traw=0x01\n", stats, "Hero")
        for wrong in (b"", line * 2, line.replace(b"0x63", b"0x62"), line.replace(b"layer=0", b"layer=1")):
            with self.assertRaises(ValueError):
                roster.verify_server_stats(wrong, stats, "Hero")

    def test_dump_rejects_reallocated_ranks_and_depleted_resources(self):
        build = roster.BUILDS[0]
        spec = roster.recipe(build)
        values = {0: 156, 2: 140, 6: 256, 7: 256, 8: 512, 9: 512, 10: 768, 11: 768,
                  12: 99, 13: 3520485254, 14: 990000, 15: 2500000}
        save = {
            "class": "Amazon", "name": build.name, "level": 99, "status": 32, "progression": 15,
            "difficulty": "000080", "waypoints": ["7fffffffff"] * 3, "merc_items": [], "corpses": [],
            "tail_bytes": 0, "stats": [dict(id=i, value=v) for i, v in values.items()],
            "skills": [dict(id=i, rank=spec["skills"].get(str(i), 1)) for i in range(6, 36)],
        }
        self.assertEqual(roster.verify_character(save, build, spec), values)
        skills = [s.copy() for s in save["skills"]]
        skills[0]["rank"] += 1
        skills[-1]["rank"] -= 1
        with self.assertRaisesRegex(ValueError, "skills"):
            roster.verify_character(dict(save, skills=skills), build, spec)
        next(s for s in save["stats"] if s["id"] == 6)["value"] = 0
        with self.assertRaisesRegex(ValueError, "resources"):
            roster.verify_character(save, build, spec)

    def test_equipment_checks_table_requirements_and_socket_order(self):
        tools = Mock()
        tools.table.side_effect = [
            {"base": dict(type="test", reqdex="100")}, {}, {"a": dict(levelreq="1"), "b": dict(levelreq="99")},
            {"test": dict(code="test", bodyloc1="rarm", bodyloc2="")},
            {"Example": dict(complete="1", rune1="a", rune2="b")}, {},
        ]
        tables = roster.GearTables(tools)
        wanted = roster.word("base", "Example")
        item = dict(**wanted, identified=True, socketed=[dict(code="a"), dict(code="b")])
        stats = {0: 156, 2: 100, 12: 99}
        verify = tables.verify_item
        self.assertEqual(verify(roster.BUILDS[0], stats, 4, item, wanted)["need_level"], 99)
        for stat in (2, 12):
            with self.assertRaisesRegex(ValueError, "requires"):
                verify(roster.BUILDS[0], {**stats, stat: stats[stat] - 1}, 4, item, wanted)
        item["socketed"].reverse()
        with self.assertRaisesRegex(ValueError, "runes"):
            verify(roster.BUILDS[0], stats, 4, item, wanted)

    def test_nonempty_output_is_untouched(self):
        with tempfile.TemporaryDirectory() as tmp:
            out = Path(tmp)
            sentinel = out / "keep"
            sentinel.write_text("unchanged", encoding="utf-8")
            tools = Mock(out=out)
            with self.assertRaises(FileExistsError):
                roster.generate(tools)
            self.assertEqual(list(out.iterdir()), [sentinel])
            self.assertEqual(sentinel.read_text(encoding="utf-8"), "unchanged")
            tools.table.assert_not_called()

    def test_publication_requires_exact_unchanged_roster(self):
        def generate_one(tools, tables, class_id, path):
            save = tools.out / path
            save.write_bytes(header(class_id))
            return dict(name=path.stem, sha256=roster.sha(save))

        def roundtrip(command, *paths):
            self.assertEqual(command, "roundtrip")
            lines = [f"EXACT {path} (800 bytes)" for path in paths]
            if case == "duplicate":
                lines[-1] = lines[0]
            if case == "modified":
                (out / paths[0]).write_bytes(header(0, 1))
            if case == "extra":
                (out / "pending" / "extra").touch()
            return "\n".join(lines).encode()

        for case in ("duplicate", "modified", "extra", "valid"):
            with self.subTest(case=case), tempfile.TemporaryDirectory() as tmp:
                out = Path(tmp) / "new directory"
                tools = Mock(out=out, hero=Path(__file__), server=Path(__file__))
                tools.table.return_value = {}
                tools.d2hero.side_effect = roundtrip
                with patch.object(roster, "generate_one", generate_one), contextlib.redirect_stdout(io.StringIO()):
                    if case == "valid":
                        roster.generate(tools)
                        self.assertFalse((out / "pending").exists())
                        manifest = json.loads((out / "evidence" / "manifest.json").read_bytes())
                        self.assertEqual(len(manifest["results"]), 7)
                        for result in manifest["results"]:
                            self.assertEqual(roster.sha(out / "saves" / (result["name"] + ".d2s")), result["sha256"])
                    else:
                        with self.assertRaises(ValueError):
                            roster.generate(tools)
                        self.assertFalse((out / "saves").exists())
                        self.assertFalse((out / "evidence" / "manifest.json").exists())


if __name__ == "__main__":
    unittest.main()
