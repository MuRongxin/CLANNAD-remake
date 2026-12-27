import subprocess
import tempfile
import unittest
import zipfile
from pathlib import Path
from unittest.mock import patch

from sign_windows_release import FOLDER, GAME, UPDATER, sign_release


class WindowsReleaseSigningTests(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.source = Path(temp.name) / "game.zip"
        self.pack = f"{FOLDER}/standard.pak"
        with zipfile.ZipFile(self.source, "w") as archive:
            archive.writestr(GAME, b"test executable")
            archive.writestr(UPDATER, b"test updater")
            archive.writestr(self.pack, b"media" * 100)
            archive.writestr(f"{FOLDER}/assets/", b"")
            archive.writestr(f"{FOLDER}/Windows使用说明.txt", "说明")

    def sign(self):
        return sign_release(self.source, "signtool.exe", ["/sha1", "a" * 40], "https://tsa.invalid")

    def test_packages_the_verified_bytes_and_preserves_assets_and_input(self):
        def fake_tool(args, check):
            self.assertTrue(check)
            if args[1] == "sign":
                self.assertIn("/tr", args)
                args[-1].write_bytes(b"signed " + args[-1].name.encode())
            else:
                self.assertEqual(args[1:-1], ["verify", "/pa", "/all", "/tw", "/v"])
                self.assertEqual(args[-1].read_bytes(), b"signed " + args[-1].name.encode())

        # Exercise the ZIP64 media path without a multi-gigabyte test fixture.
        with patch("sign_windows_release.subprocess.run", side_effect=fake_tool) as run, \
             patch.object(zipfile, "ZIP64_LIMIT", 128):
            signed = self.sign()
        self.assertEqual([call.args[0][1] for call in run.call_args_list],
                         ["sign", "verify", "sign", "verify"])
        with zipfile.ZipFile(signed) as output, zipfile.ZipFile(self.source) as source:
            self.assertEqual(source.read(GAME), b"test executable")
            self.assertEqual(output.read(GAME), b"signed clannad-remake.exe")
            self.assertEqual(output.read(UPDATER), b"signed clannad-updater.exe")
            self.assertEqual(output.namelist(), source.namelist())
            self.assertTrue(output.getinfo(f"{FOLDER}/assets/").external_attr & 0x10)  # DOS directory flag
            for entry in source.namelist():
                if entry not in (GAME, UPDATER):
                    self.assertEqual(output.read(entry), source.read(entry))

    def test_new_package_without_a_standalone_updater_signs_only_the_game(self):
        with zipfile.ZipFile(self.source, "w") as archive:
            archive.writestr(GAME, b"test executable")
            archive.writestr(self.pack, b"media" * 100)
            archive.writestr(f"{FOLDER}/assets/", b"")
            archive.writestr(f"{FOLDER}/Windows使用说明.txt", "说明")

        def fake_tool(args, check):
            self.assertTrue(check)
            if args[1] == "sign":
                self.assertIn("/tr", args)
                args[-1].write_bytes(b"signed " + args[-1].name.encode())
            else:
                self.assertEqual(args[1:-1], ["verify", "/pa", "/all", "/tw", "/v"])
                self.assertEqual(args[-1].read_bytes(), b"signed " + args[-1].name.encode())

        with patch("sign_windows_release.subprocess.run", side_effect=fake_tool) as run, \
             patch.object(zipfile, "ZIP64_LIMIT", 128):
            signed = self.sign()
        self.assertEqual([call.args[0][1] for call in run.call_args_list],
                         ["sign", "verify"])
        with zipfile.ZipFile(signed) as output, zipfile.ZipFile(self.source) as source:
            self.assertEqual(output.read(GAME), b"signed clannad-remake.exe")
            self.assertNotIn(UPDATER, output.namelist())
            self.assertEqual(output.namelist(), source.namelist())
            for entry in source.namelist():
                if entry != GAME:
                    self.assertEqual(output.read(entry), source.read(entry))

    def test_signing_error_or_verification_warning_leaves_previous_output_intact(self):
        previous = self.source.with_name("game-signed.zip")
        previous.write_bytes(b"previous release")
        for results in ([subprocess.CalledProcessError(1, "sign")],
                        [None, subprocess.CalledProcessError(2, "verify")],
                        [None, None, subprocess.CalledProcessError(3, "sign")]):
            with self.subTest(results=results), patch("sign_windows_release.subprocess.run", side_effect=results):
                with self.assertRaises(subprocess.CalledProcessError):
                    self.sign()
                self.assertEqual(previous.read_bytes(), b"previous release")
                self.assertEqual(set(self.source.parent.iterdir()), {self.source, previous})
