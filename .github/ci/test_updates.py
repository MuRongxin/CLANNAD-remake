"""Offline tests for the public release feed and its static mirror."""
from hashlib import sha256
from io import BytesIO
import json
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

import mirror_updates as mirror
import update_feed as feed


class FeedTests(unittest.TestCase):
    def setUp(self):
        self.files = {}
        self.mock = patch.object(feed, "api", side_effect=lambda path, *_: self.files[path])
        self.mock.start()
        self.addCleanup(self.mock.stop)

    def row(self, tag, *names, **extra):
        def asset(name, content):
            return dict(id=len(self.files) + 1, state="uploaded", size=len(content),
                        name=name, digest="sha256:" + sha256(content).hexdigest())

        files = [asset("clannad-remake-" + tag + ("" if name == ".zip" else "-") + name, name.encode()) for name in names]
        text = "".join(a["digest"][7:] + "  " + a["name"] + "\n" for a in files).encode()
        checksum = "SHA256SUMS" + ("-" + tag.split("-")[1] if tag.startswith("art-") else "") + ".txt"
        sums = asset(checksum, text)
        self.files[f"releases/assets/{sums['id']}"] = text
        return dict(dict(tag_name=tag, published_at="2026-12-14T10:13:14Z",
                         draft=False, prerelease=False, assets=files + [sums]), **extra)

    def test_public_per_platform_versions_and_changelog(self):
        rows = [
            self.row("v2.9.0", "windows-x64.7z.001", "macos-arm64.7z.001"),
            self.row("v3.0.0", "android-arm64.apk", draft=True),
            self.row("v3.1.0", "android-arm64.apk", prerelease=True),
            self.row("build-test-v3.2.0-39", "linux-x86_64.7z.001"),
            self.row("v2.10.0", "windows-x64.7z.001", "android-arm64.apk",
                     "ios-arm64-unsigned.ipa", "ios-arm64-resources.7z.001",
                     body="### 更新内容\r\n- 支持 [备份](https://example.org)\n\n### 下载\n- 隐藏"),
            self.row("art-4x-20261210", "01-of-01.zip"),
            self.row("art-2x-20261214", "01-of-02.zip", "02-of-02.zip"),
        ]
        index = feed.generate(rows)
        self.assertEqual(index, feed.generate(reversed(rows)))
        self.assertEqual(index["platforms"], {
            "macos-arm64": "v2.9.0", "windows-x64": "v2.10.0",
            "ios-arm64": "v2.10.0", "android-arm64": "v2.10.0",
        })
        self.assertEqual(index["releases"]["v2.10.0"]["notes"], ["支持 备份"])
        self.assertEqual(index["artwork"]["4x"]["version"], "20261210")
        self.assertEqual(index["artwork"]["2x"]["parts"], 2)
        mirror.validate(json.dumps(index).encode())

    def test_three_platform_release_keeps_last_apple_versions(self):
        old = self.row("v2.2.1", "linux-x86_64.7z.001", "windows-x64.7z.001", "android-arm64.apk",
                       "macos-arm64.7z.001", "ios-arm64-unsigned.ipa", "ios-arm64-resources.7z.001")
        for android in [("android-arm64.apk",), ("android-arm64.7z.001", "android-arm64.7z.002")]:
            new = self.row("v2.2.2", "linux-x86_64.7z.001", "linux-x86_64.7z.002",
                           "windows-x64.7z.001", *android)
            index = feed.generate([old, new])
            self.assertEqual(index["platforms"], {
                "linux-x86_64": "v2.2.2", "windows-x64": "v2.2.2", "android-arm64": "v2.2.2",
                "macos-arm64": "v2.2.1", "ios-arm64": "v2.2.1",
            })
            self.assertEqual(set(index["releases"]), {"v2.2.1", "v2.2.2"})
            mirror.validate(json.dumps(index).encode())

    def test_art_patch_is_cumulative_and_specific_to_its_game_version(self):
        game = self.row("v2.2.0", "linux-x86_64.7z.001")
        rows = [game, self.row("patch-v2.2.0-10", ".zip"), self.row("patch-v2.2.0-9", ".zip"),
                self.row("patch-v2.2.0-11", ".zip", draft=True), self.row("patch-v2.1.1-8", ".zip")]
        result = feed.generate(rows)
        mirror.validate(json.dumps(result).encode())
        self.assertEqual(result["patches"]["v2.2.0"]["tag"], "patch-v2.2.0-10")
        self.assertEqual(result["patches"]["v2.1.1"]["sha256"], sha256(b".zip").hexdigest())
        self.assertEqual(result["platforms"], {"linux-x86_64": "v2.2.0"})
        result["patches"]["v2.2.0"]["sha256"] = "invalid"
        with self.assertRaises(ValueError):
            mirror.validate(json.dumps(result).encode())
        with self.assertRaises(ValueError):
            feed.generate([game, self.row("patch-v2.2.0-7", "other.zip")])

    def test_reject_partial_and_mixed_downloads(self):
        valid = self.row("v2.1.0", "android-arm64.7z.001", "android-arm64.7z.002")
        self.assertEqual(feed.generate([valid])["platforms"]["android-arm64"], "v2.1.0")
        for row in [
            self.row("v3.0.0", "android-arm64.apk", "android-arm64.7z.001"),
            self.row("v3.0.0", "ios-arm64-resources.7z.001"),
            self.row("v3.0.0", "ios-arm64-unsigned.ipa"),
            self.row("v3.0.0", "linux-x86_64.7z.001", "linux-x86_64.7z.003"),
            self.row("art-2x-20261214", "01-of-02.zip"),
        ]:
            with self.subTest(row=row["tag_name"]), self.assertRaises(ValueError):
                feed.generate([valid, row])
        with self.assertRaises(ValueError):
            feed.generate([])

    def test_missing_or_changed_download_never_published(self):
        for field, value in [("state", "starter"), ("digest", "sha256:wrong"), ("size", 0)]:
            row = self.row("v2.1.0", "android-arm64.apk")
            row["assets"][0][field] = value
            with self.assertRaises(ValueError):
                feed.generate([row])
        row = self.row("v2.1.0", "android-arm64.apk")
        row["assets"].pop(0)
        with self.assertRaises(ValueError):
            feed.generate([row])
        row = self.row("v2.1.0", "android-arm64.apk")
        row["assets"][-1]["digest"] = "sha256:wrong"
        with self.assertRaises(ValueError):
            feed.generate([row])
        row = self.row("v2.1.0", "linux-x86_64.7z.001")
        row["assets"].append(dict(row["assets"][0], name="clannad-remake-v2.1.0-linux-x86_64.7z.002"))
        with self.assertRaises(ValueError):
            feed.generate([row])

    def test_mirror_retains_last_good_index(self):
        feed_data = feed.generate([self.row("v2.2.0", "linux-x86_64.7z.001")])
        data = json.dumps(feed_data).encode()
        with tempfile.TemporaryDirectory() as root:
            out = Path(root) / "share" / "updates.json"
            out.parent.mkdir()

            def refresh(data, url=mirror.ORIGIN):
                response = BytesIO(data)
                response.status = 200
                response.geturl = lambda: url
                with patch.object(mirror, "urlopen", return_value=response):
                    return mirror.refresh(out)

            self.assertTrue(refresh(data))
            self.assertFalse(refresh(data))
            for invalid in [b"<html>", b"x" * 65537, data.replace(b"github.com", b"elsewhere.com"),
                            data.replace(b'"schema": 1', b'"schema": 2')]:
                with self.assertRaises(ValueError):
                    refresh(invalid)
            with self.assertRaises(ValueError):
                refresh(data, "https://example.org/")
            with patch.object(mirror, "urlopen", side_effect=TimeoutError), self.assertRaises(TimeoutError):
                mirror.refresh(out)
            self.assertEqual(out.read_bytes(), data)


if __name__ == "__main__":
    unittest.main()
