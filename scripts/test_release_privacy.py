"""Synthetic, offline checks. Run with python -I scripts/test_release_privacy.py."""
import importlib.util
import unittest
from pathlib import Path


spec = importlib.util.spec_from_file_location("release_privacy", Path(__file__).with_name("release_privacy.py"))
privacy = importlib.util.module_from_spec(spec)
spec.loader.exec_module(privacy)


class ReleasePrivacyTests(unittest.TestCase):
    def test_home_paths(self):
        for path in ("/home/fictional/.cargo/registry/src/lib.rs", "Q:/UsErS/Imaginary Profile/game",
                     r"Z:\Users\Avery\build.pdb", r"D:\\Users\\Avery\\file", r"/home\Étoile/src",
                     "/Users/空想", r"\\?\X:\Users\Avery"):
            for encoding in ("utf-8", "utf-16le"):
                with self.subTest(path=path, encoding=encoding):
                    # Packed literals need no leading boundary or trailing NUL.
                    with self.assertRaises(privacy.PrivacyError) as error:
                        privacy.check_binary("d2r-realm.exe", b"MZ!" + ("abc" + path).encode(encoding))
                    self.assertEqual(str(error.exception), "d2r-realm.exe: home-path=1, private-endpoint=0")

    def test_private_addresses(self):
        for literal in ("http://10.37.9.26:4812/", "172.16.0.1", "172.31.255.254:4501",
                        "192.168.249.173", "[FD12:3456::1]:4800", "fc17:fc23::a", "::ffff:10.45.12.83"):
            for encoding in ("utf-8", "utf-16le"):
                with self.subTest(literal=literal, encoding=encoding):
                    with self.assertRaises(privacy.PrivacyError) as error:
                        privacy.check_binary("d2-server.exe", b"MZ!" + (literal + "\0").encode(encoding))
                    self.assertEqual(str(error.exception), "d2-server.exe: home-path=0, private-endpoint=1")

    def test_library_fragments_templates_and_shared_profiles(self):
        strings = ("/home/", "X:\\Users\\", "/home/{user}/project", "/home/<profile>/",
                   "C:/Users/%USERNAME%/demo", r"C:\Users\Public\Documents", "C:/Users/Default/AppData",
                   "/home/../target", "/rustc/abc/library/src/lib.rs", "/cargo/registry/src/lib-10.0.3/src",
                   "10.0.22621.0", "1.10.11.12.13", "10.11.12.13.14", "110.11.12.13", "192.168.2.999")
        for encoding in ("utf-8", "utf-16le"):
            self.assertIsNone(privacy.check_binary("dxbc-shader-translator.exe", "\0".join(strings).encode(encoding)))

    def test_loopback_and_other_networks(self):
        strings = ("localhost:4800", "127.0.0.1:4800", "127.42.0.9", "0.0.0.0", "[::1]:4800",
                   "172.15.255.255", "172.32.0.0", "192.169.0.1", "192.0.2.1:80", "2001:db8:fd00::1")
        for encoding in ("utf-8", "utf-16le"):
            self.assertIsNone(privacy.check_binary("d2r-client.exe", "\0".join(strings).encode(encoding)))

    def test_aggregate_and_redact_even_untrusted_name(self):
        path = "/home/makebelieve/work/"
        data = b"MZ!" + ((path + "\0") * 2 + "10.43.65.87:4567\0").encode()
        data += (path + "\0[fd94::9]:4568").encode("utf-16le")
        with self.assertRaises(privacy.PrivacyError) as error:
            privacy.check_binary(path + "d2r-client.exe\nfake", data)
        self.assertEqual(str(error.exception), "binary: home-path=3, private-endpoint=2")


if __name__ == "__main__":
    unittest.main()
