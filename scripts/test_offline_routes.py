"""Check the five versioned --check routes without executing any launcher."""
from pathlib import Path
import unittest


PRESETS = Path("tools/package")
PREFIX = [
    "@echo off",
    "setlocal DisableDelayedExpansion",
    'set "D2R_REALM_PASSWORD="',
    'set "D2R_REALM_GAME_PASSWORD="',
    "if not [%2]==[] goto usage",
    'if "%~1"=="--check" goto check',
]
GATEWAY = (
    r'"%SystemRoot%\System32\WindowsPowerShell\v1.0\powershell.exe" '
    r'-NoLogo -NoProfile -NonInteractive -ExecutionPolicy Bypass '
    r'-File "%~dp0LocalRealm.ps1" -RealmProfile '
)


class OfflineRoutes(unittest.TestCase):
    def test_check_bypasses_launch_and_lookup(self):
        for profile, mode in [
            ("1.14d", "MadWars-online"),
            ("1.14d", "Gateway"),
            ("3.4", "Gateway"),
            ("1.14d", "TCPIP"),
            ("3.4", "TCPIP"),
        ]:
            with self.subTest(profile=profile, mode=mode):
                path = PRESETS / f"Play-{profile}-{mode}.cmd"
                lines = path.read_text(encoding="utf-8").splitlines()
                # Exact prefix intentionally rejects a new command before the
                # jump, even if a later check block still looks valid.
                self.assertEqual(lines[:len(PREFIX)], PREFIX)
                labels = [
                    i for i, line in enumerate(lines)
                    if line.strip().lower().split(maxsplit=1)[:1] == [":check"]
                ]
                self.assertEqual(len(labels), 1)
                start = labels[0]
                self.assertEqual(lines[start], ":check")
                expected = (
                    GATEWAY + profile + " -Check"
                    if mode == "Gateway"
                    else 'call "%~dp0Play.cmd" --check'
                )
                self.assertEqual(lines[start + 1:start + 3], [expected, "exit /b %errorlevel%"])


if __name__ == "__main__":
    unittest.main()
