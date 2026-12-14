"""Offline unit tests for scripts/realm_accounts.py. Run with python -I scripts/test_realm_accounts.py."""
from __future__ import annotations

import importlib.util
import io
import json
import tempfile
import unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent


def load_module():
    spec = importlib.util.spec_from_file_location("realm_accounts", HERE / "realm_accounts.py")
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)
    return mod


ra = load_module()


class FakeResponse:
    def __init__(self, payload: bytes) -> None:
        self._buf = io.BytesIO(payload)

    def read(self, n: int = -1) -> bytes:
        return self._buf.read(n)

    def __enter__(self) -> "FakeResponse":
        return self

    def __exit__(self, *args) -> None:
        return None


class RealmAccountsTests(unittest.TestCase):
    def test_markdown_accounts_list_parsing(self) -> None:
        text = (
            "# Realm test accounts (local only, never commit)\n"
            "MadWars only; prose line with http://example.invalid/a/b ignored.\n"
            "- Prose bullet / ignored phrase\n"
            "- alpha_user / alpha_pass\n"
            "* `beta_user` / `beta_pass` (second test slot)\n"
        )
        accounts = ra.parse_accounts_text(text)
        self.assertEqual(len(accounts), 2)
        self.assertEqual((accounts[0].account, accounts[0].password), ("alpha_user", "alpha_pass"))
        self.assertEqual((accounts[1].account, accounts[1].password), ("beta_user", "beta_pass"))

    def test_key_value_profile_single_and_multi(self) -> None:
        text = (
            "# Key-value profiles\n"
            "account: first_user\n"
            "password: first_pass\n"
            "character: FirstHero\n"
            "\n"
            "account = second_user\n"
            "password = second pass with spaces\n"
        )
        accounts = ra.parse_accounts_text(text)
        self.assertEqual(len(accounts), 2)
        self.assertEqual((accounts[0].account, accounts[0].password, accounts[0].character),
                         ("first_user", "first_pass", "FirstHero"))
        self.assertEqual((accounts[1].account, accounts[1].password, accounts[1].character),
                         ("second_user", "second pass with spaces", ""))

    def test_partial_key_value_profile_produces_nothing(self) -> None:
        self.assertEqual(ra.parse_accounts_text("account: SyntheticOnlyAccount\n"), [])
        self.assertEqual(ra.parse_accounts_text("password: SyntheticOnlyPassword\n"), [])

    def test_repr_and_str_never_expose_secrets(self) -> None:
        acct = ra.RealmAccount("SyntheticUser991", "SyntheticPass882", "Hero")
        for rendered in (repr(acct), str(acct)):
            self.assertNotIn("SyntheticUser991", rendered)
            self.assertNotIn("SyntheticPass882", rendered)
            self.assertIn("<redacted>", rendered)

    def test_redact_secrets_scrubs_longest_first(self) -> None:
        a = ra.RealmAccount("alpha", "alpha_secret")
        b = ra.RealmAccount("beta", "beta_pass")
        line = "login failed for alpha using alpha_secret and beta / beta_pass"
        redacted = ra.redact_secrets(line, [a, b])
        for token in ("alpha", "alpha_secret", "beta", "beta_pass"):
            self.assertNotIn(token, redacted)

    def test_env_overrides_and_privacy_on_partial(self) -> None:
        env = {
            ra.ACCOUNT_ENV: "env_user_1",
            ra.PASSWORD_ENV: "env_pass_1",
            ra.CHARACTER_ENV: "EnvHero",
            f"{ra.ACCOUNT_ENV}_2": "env_user_2",
            f"{ra.PASSWORD_ENV}_2": "env_pass_2",
        }
        a, b = ra.load_pair(None, env=env)
        self.assertEqual((a.account, a.password, a.character), ("env_user_1", "env_pass_1", "EnvHero"))
        self.assertEqual((b.account, b.password), ("env_user_2", "env_pass_2"))

        for key, marker in ((ra.ACCOUNT_ENV, "SyntheticAcct771"), (ra.PASSWORD_ENV, "SyntheticPwd772")):
            with self.assertRaises(ValueError) as ctx:
                ra.env_account(0, env={key: marker})
            self.assertNotIn(marker, str(ctx.exception))

    def test_file_loading_default_path_and_pair_checks(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            ws = root / ".workspace"
            ws.mkdir()
            accounts_file = ws / "realm-test-accounts.md"
            accounts_file.write_text(
                "# Local test accounts\n- sample_one / pass_one\n- sample_two / pass_two\n",
                encoding="utf-8",
            )
            self.assertEqual(ra.default_accounts_path(root, env={}), accounts_file)
            a, b = ra.load_pair(None, allow_env_override=False, client_root=root, env={})
            self.assertEqual((a.account, a.password), ("sample_one", "pass_one"))
            self.assertEqual((b.account, b.password), ("sample_two", "pass_two"))

            custom = root / "custom-accounts.md"
            custom.write_text("- custom_one / cpass_one\n", encoding="utf-8")
            got = ra.load_account(None, allow_env_override=False, client_root=root,
                                  env={ra.ACCOUNTS_FILE_ENV: str(custom)})
            self.assertEqual((got.account, got.password), ("custom_one", "cpass_one"))

            dup = root / "dup.md"
            dup.write_text("- SameName / pass_a\n- samename / pass_b\n", encoding="utf-8")
            with self.assertRaises(ValueError) as ctx:
                ra.load_pair(dup, allow_env_override=False)
            self.assertNotIn("SameName", str(ctx.exception))
            self.assertNotIn("pass_a", str(ctx.exception))

    def test_dropped_asgard_hosts_refused(self) -> None:
        for dropped in ("bnet.minimoo.eu", "BNET.MINIMOO.EU.", "asgardpvp.com", "play.asgardpvp.com",
                        "asgard.example.test"):
            self.assertTrue(ra.is_dropped_realm_host(dropped), dropped)
        for allowed in ("198.51.100.42", "localhost", "127.0.0.1", "gate-1.example.test", ""):
            self.assertFalse(ra.is_dropped_realm_host(allowed), allowed)

    def test_resolve_madwars_ipv4_offline(self) -> None:
        def ok_opener(req):
            self.assertEqual(req.full_url, ra.MADWARS_ENDPOINT)
            return FakeResponse(json.dumps({"schema": 1, "ipv4": "198.51.100.42"}).encode("utf-8"))

        self.assertEqual(ra.resolve_madwars_ipv4(opener=ok_opener), "198.51.100.42")

        with self.assertRaises(ValueError):
            ra.resolve_madwars_ipv4(endpoint="http://madwars.ru/api/classic/gateway-endpoint")

        for bad_payload in (
            b"not json",
            json.dumps({"schema": 2, "ipv4": "198.51.100.42"}).encode("utf-8"),
            json.dumps({"schema": True, "ipv4": "198.51.100.42"}).encode("utf-8"),
            json.dumps({"schema": 1, "ipv4": "999.1.1.1"}).encode("utf-8"),
            json.dumps({"schema": 1, "ipv4": "01.02.03.04"}).encode("utf-8"),
            json.dumps({"schema": 1, "ipv4": "bnet.minimoo.eu"}).encode("utf-8"),
            b"x" * (ra.MAX_ENDPOINT_BYTES + 2),
        ):
            with self.assertRaises(RuntimeError):
                ra.resolve_madwars_ipv4(opener=lambda _req, p=bad_payload: FakeResponse(p))

        def failing_opener(_req):
            raise OSError("network down")

        with self.assertRaises(RuntimeError) as ctx:
            ra.resolve_madwars_ipv4(opener=failing_opener)
        self.assertIn("OSError", str(ctx.exception))


if __name__ == "__main__":
    unittest.main()
