"""Offline controls for the client environment switch boundary."""
import importlib.util
import json
from pathlib import Path
import subprocess
import unittest
from unittest.mock import patch


ROOT = Path(__file__).resolve().parents[1]


def load(name):
    spec = importlib.util.spec_from_file_location(name, ROOT / "tools" / f"{name}.py")
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


switches = load("switch_env")


class SwitchTests(unittest.TestCase):
    def test_exact_table_both_directions(self):
        old = {key: f"{i}=v" for i, key in enumerate(switches.ALIASES)}
        clean = {switches.ALIASES[key]: value for key, value in old.items()}
        for incoming in (old, clean):
            self.assertEqual(switches.environment(incoming), old)
            self.assertEqual(switches.environment(incoming, canonical=True), clean)
        self.assertEqual(switches.environment({}), {})
        untouched = {"D2R_FIRE_BOLT_ACTION36": "0", "D2R_PLAYER_LIGHT_STAT89": "3",
                     "D2R_REALM_EXCEL114_EXTRA": "", "D2R_FUTURE": "1", "PATH": "x"}
        self.assertEqual(switches.environment(untouched), untouched)
        for text in ("", "A B\nA C", "A B\nC B", "A B\nB C", "A A", "A B C", "A=B"):
            with self.subTest(text=text), self.assertRaises(ValueError):
                switches.parse_aliases(text)

    def test_registry_switches_keep_identity_and_values(self):
        registry = json.loads((ROOT / "scripts/regression_registry.json").read_text(encoding="utf-8"))
        keys = {key for fix in registry["fixes"] for key in fix["rollback_gates"]}
        # Keys outside the table pass through unchanged, so none may carry a work number.
        for key in keys - switches.ALIASES.keys():
            self.assertNotRegex(key, r"1[12]\d\d$")
        for key in ("D2R_CLIENT_UI_SOUNDS", "D2R_CLUTTER_WEED_BACKFACE_CULL"):
            self.assertEqual(switches.environment({key: "0"}, canonical=True), {key: "0"})
        self.assertNotIn("D2R_CLUTTER_STRICT_DEPTH", switches.ALIASES)
        values = {key: str(i % 2) for i, key in enumerate(sorted(keys))}
        clean = switches.environment(values, canonical=True)
        self.assertEqual(len(clean), len(values))
        self.assertEqual(switches.environment(clean), values)
        self.assertEqual(switches.environment(values), values)

    def test_precedence_and_windows_spelling(self):
        old, clean = next(iter(switches.ALIASES.items()))
        for value in ("", "0", "steps", "a path = two words"):
            for incoming in ({old: "other", clean: value}, {clean: value, old: "other"}):
                self.assertEqual(switches.environment(incoming), {old: value})
                self.assertEqual(switches.environment(incoming, canonical=True), {clean: value})
                self.assertEqual(incoming[old], "other")
        lower = {clean.lower(): "1", "Path": "test"}
        self.assertEqual(switches.environment(lower, windows=True), {old: "1", "Path": "test"})
        self.assertEqual(switches.environment(lower, windows=False), lower)

    def test_independent_colliding_stems(self):
        values = {"D2R_PARTICLE_EARLY_SELECT": "1", "D2R_PARTICLE_EARLY_START": "0",
                  "D2R_CLIENT_GROUND_LABEL_STACK": "0", "D2R_UI_GROUND_LABEL_STACK": "1",
                  "D2R_CLIENT_CAST_SCRIPT_OFFSET": "1,2", "D2R_CLIENT_CAST_SCRIPT_GROUND_OFFSET": "2,3"}
        self.assertEqual(switches.environment(values), {
            "D2R_PARTICLE_EARLY_SELECT": "1", "D2R_PARTICLE_EARLY_START": "0",
            "D2R_CLIENT_GROUND_LABEL_STACK": "0", "D2R_UI_GROUND_LABEL_STACK": "1",
            "D2R_CLIENT_CAST_SCRIPT_OFFSET": "1,2", "D2R_CLIENT_CAST_SCRIPT_GROUND_OFFSET": "2,3"})

    def test_wrapper_preserves_arguments_and_exit_status(self):
        argv = ["test tool", "--exact", "name with spaces", "--", "k=v"]
        old, clean = next(iter(switches.ALIASES.items()))
        for flags, source, target in [([], clean, old), (["--canonical"], old, clean)]:
            with patch.object(switches.os, "environ", {source: "0"}), \
                    patch.object(subprocess, "run", return_value=subprocess.CompletedProcess(argv, 17)) as run:
                self.assertEqual(switches.main(flags + ["--"] + argv), 17)
                run.assert_called_once_with(argv, env={target: "0"})


if __name__ == "__main__":
    unittest.main()
