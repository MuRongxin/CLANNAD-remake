"""Regression checks for the exact policy hook imported by build.py."""
from pathlib import Path
import tempfile
import unittest

from build import ROOT, check_asset_paths, check_binary_marker
from verify_audio_policy import CONTENT_POLICY, MARKER


class AndroidPolicyTest(unittest.TestCase):
    def test_android_entry_point_declares_both_markers(self):
        entry = (ROOT / "src/runtime.rs").read_bytes().split(b"fn android_main(", 1)[1]
        self.assertIn(MARKER, entry)
        self.assertIn(CONTENT_POLICY.encode(), entry)

    def test_banks_exclude_original_pictures(self):
        check_asset_paths([ROOT / "assets/branding/app-icon.png", ROOT / "assets/art/title-v1/grove.png"])
        for path in ("g00/STT_LB00.g00", "assets/branding/key-presented.png",
                     "assets/cinematics/credits/SR_NAME1_2.png",
                     "assets/cinematics/true-credits/SR_ALS_1.png",
                     "assets/cinematics/kotomi-letter/KTC01_01_ZH.png"):
            with self.assertRaises(RuntimeError):
                check_asset_paths([ROOT / path])

    def test_both_markers_required_without_executing_library(self):
        content = CONTENT_POLICY.encode()
        with tempfile.TemporaryDirectory() as folder:
            library = Path(folder) / "libgame.so"
            for data in (b"", MARKER, content):
                library.write_bytes(data)
                with self.assertRaises(ValueError):
                    check_binary_marker(library)
            library.write_bytes(b"\x7fELF" + MARKER + b"\0" + content)
            check_binary_marker(library)


if __name__ == "__main__":
    unittest.main()
