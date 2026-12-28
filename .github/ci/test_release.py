"""Focused release safety checks; no full game build or GitHub writes."""
import base64
from fnmatch import fnmatch
from hashlib import sha256
import importlib.util
import json
import os
from pathlib import Path
import shutil
import struct
import subprocess
import sys
import tarfile
import tempfile
import unittest
from unittest.mock import patch
import zipfile

CI_DIR = Path(__file__).resolve().parent
if str(CI_DIR) not in sys.path:
    sys.path.insert(0, str(CI_DIR))

spec = importlib.util.spec_from_file_location("release", CI_DIR / "release.py")
release = importlib.util.module_from_spec(spec)
spec.loader.exec_module(release)
import mirror_updates as mirror
import update_feed as feed


class Draft:
    """Model the GitHub CLI against in-memory attachments. Replacing a file assigns a new ID."""
    def __init__(self, body):
        self.record = {"id": 1, "draft": True, "body": body}
        self.files = {}
        self.uploads = []

    def put(self, name, data):
        self.uploads.append(name)
        self.files[name] = (len(self.uploads), data)

    def assets(self, path):
        assert path == "releases/1/assets?per_page=100"
        return [dict(id=i, name=n, size=len(data), digest="sha256:" + sha256(data).hexdigest())
                for n, (i, data) in sorted(self.files.items())]

    def gh(self, command, tag, *args):
        if command == "upload":
            for path in args:
                if isinstance(path, Path):
                    self.put(path.name, path.read_bytes())
        elif command == "download":
            for name, (_, data) in self.files.items():
                if any(fnmatch(name, pattern) for pattern in args[1:-2:2]):
                    (Path(args[-1]) / name).write_bytes(data)
        elif command == "delete-asset":
            del self.files[args[0]]
        elif command == "edit" and args[0] == "--notes-file":
            self.record["body"] = args[1].read_text()
        elif command == "edit" and args == ("--draft=false",):
            self.record["draft"] = False
        else:
            raise AssertionError((command, args))


class ReleaseTests(unittest.TestCase):
    def test_release_notes_match_version_and_packaged_platforms(self):
        sources = [dict(platform=platform, branch=branch, sha="a" * 40)
                   for platform, (branch, _) in release.PLATFORMS.items()]
        body = release.release_body("v2.2.0", sources)
        visible = body.split(release.SOURCES_MARKER)[0]
        self.assertTrue(visible.startswith("### 更新内容"))
        for phrase in ("本地成就", "崩溃", "立绘", "原版存档", "手柄", "官方中文版", ".7z.001", "iPad", "macOS"):
            self.assertIn(phrase, visible)
        self.assertNotIn("测试草稿", visible)
        self.assertNotIn("a" * 12, visible)
        release.validate_draft("v2.2.0", sources, {"body": body, "draft": True})
        preview = release.release_body("build-test-v2.2.0-123", sources)
        self.assertIn("测试草稿", preview)
        self.assertIn("### 更新内容", preview)
        current = release.release_body("v2.2.2", sources[:3])
        for phrase in ("### 更新内容", "智代 After", "在线更新", "1080p", "单包"):
            self.assertIn(phrase, current)
        previous = release.release_body("v2.2.1", sources[:3])
        for phrase in ("### 更新内容", "检查更新", "不会主动联网", "自定义图片"):
            self.assertIn(phrase, previous)
        other = release.release_body("v2.2.3", sources[:3])
        for phrase in ("### 更新内容", "iPad", "macOS"):
            self.assertNotIn(phrase, other)

    def test_versions_must_match_before_building(self):
        def api(path):
            if path.startswith("commits/"):
                return {"sha": "a" * 40 if path.endswith("v2.0.1") else "b" * 40}
            version = "2.0.1" if path.endswith("a" * 40) else "2.0.0"
            text = f'[package]\nversion="{version}"\nauthors=["Murongxin"]\n'
            return {"content": base64.b64encode(text.encode()).decode()}
        with patch.object(release, "api", side_effect=api):
            with self.assertRaisesRegex(ValueError, "windows_platform"):
                release.make_sources("v2.0.1")

    def test_release_plan_never_resolves_apple_branches(self):
        expected = ["linux-x86_64", "windows-x64", "android-arm64"]
        for test in (False, True):
            refs = ["main" if test else "v2.2.2", "windows_platform", "android_platform"]
            commits = {f"commits/{ref}": {"sha": str(i) * 40} for i, ref in enumerate(refs)}
            with self.subTest(test=test), tempfile.TemporaryDirectory() as temp:
                output, summary = Path(temp) / "output", Path(temp) / "summary"
                env = {"RUNNER_TEMP": temp, "GITHUB_OUTPUT": str(output), "GITHUB_STEP_SUMMARY": str(summary),
                       "RELEASE_TAG": "v2.2.2", "VALIDATE_ONLY": "true", "INCLUDE_MACOS": "true",
                       "TEST_BUILD": str(test).lower(), "GITHUB_RUN_ID": "123"}
                with patch.dict(os.environ, env, clear=True), patch.object(release, "prepare_signing"), \
                        patch.object(release, "api", side_effect=commits.__getitem__) as api, \
                        patch.object(release, "source_metadata", return_value={"version": "2.2.2", "authors": ["Murongxin"]}):
                    release.plan()
                values = dict(line.split("=", 1) for line in output.read_text().splitlines())
                matrix = json.loads(values["matrix"])["include"]
                self.assertEqual(matrix, json.loads(values["sources"]))
                self.assertEqual([row["platform"] for row in matrix], expected)
                self.assertEqual({row["runner"] for row in matrix}, {"ubuntu-24.04"})
                self.assertNotIn("ios_sha", values)
                self.assertEqual(api.call_count, 3)

    def test_rejects_unsafe_tag(self):
        with self.assertRaises(ValueError):
            release.tag_version("v2.0.0; echo unsafe")

    def test_published_release_is_never_modified(self):
        with patch.object(release, "api", return_value={"draft": False}):
            with self.assertRaisesRegex(ValueError, "already published"):
                release.require_draft("v2.0.0", [])

    @unittest.skipUnless(shutil.which("7z") or shutil.which("7zz"), "7-Zip is unavailable")
    def test_ipad_formal_and_test_packages_include_the_matching_app_and_pack(self):
        for tag in ("v2.1.1", "build-test-v2.1.1-123"):
            with self.subTest(tag=tag), tempfile.TemporaryDirectory() as temp:
                root = Path(temp)
                dist = root / "dist"
                dist.mkdir()
                (root / "Cargo.toml").write_text('[package]\nname = "game"\nversion = "2.1.0"\n')
                dependency = '[[package]]\nname = "dep"\nversion = "2.1.0"\n'
                (root / "Cargo.lock").write_text('[[package]]\nname = "game"\nversion = "2.1.0"\n' + dependency)
                (dist / release.ipad_app("v2.1.1")).write_bytes(b"app")
                pack = dist / "standard.pak"
                pack.write_bytes(b"matching-pack")
                (dist / "standard.pak.sha256").write_text(f"{release.digest(pack)}  standard.pak\n")
                output = root / "packages"
                def run(*args, **kwargs):
                    if args[:2] == ("python3", "packaging/ios/build.py"):
                        self.assertIn('version = "2.1.1"', (root / "Cargo.toml").read_text())
                        self.assertIn('name = "game"\nversion = "2.1.1"', (root / "Cargo.lock").read_text())
                        self.assertIn(dependency, (root / "Cargo.lock").read_text())
                    else:
                        subprocess.run(args, check=True, stdout=subprocess.DEVNULL, **kwargs)
                with patch.object(release, "run", side_effect=run), patch.dict(os.environ, {"GITHUB_RUN_NUMBER": "11"}):
                    release.build_ipad(root, output, tag)
                sums = release.parse_checksums((output / "SHA256SUMS-ios-arm64.txt").read_text())
                self.assertEqual(set(sums), {release.ipad_app(tag), release.volume_stem(tag, "ios-arm64") + ".001"})
                for name, value in sums.items():
                    self.assertEqual(value, release.digest(output / name))
                self.assertEqual(release.parse_checksums((output / "ORIGINAL-SHA256SUMS-ios-arm64.txt").read_text()),
                                 {pack.name: release.digest(pack)})

    def test_ipad_finalization_requires_the_app_and_checks_its_remote_digest(self):
        tag, platform = "v2.1.1", "ios-arm64"
        app = release.ipad_app(tag)
        part = release.volume_stem(tag, platform) + ".001"
        sources = [{"platform": platform, "sha": "a" * 40}]
        env = {"RELEASE_TAG": tag, "PUBLISH_RELEASE": "true", "GITHUB_REPOSITORY": "owner/repo",
               "RELEASE_SOURCES": json.dumps(sources)}
        value = sha256(b"data").hexdigest()
        for app_sum, app_data, failure in [(False, b"data", "Missing iPad IPA"),
                                           (True, b"bad", "checksum mismatch"), (True, b"data", None)]:
            draft = Draft(release.release_body(tag, sources))
            draft.put(app, app_data)
            draft.put(part, b"data")
            draft.put("SHA256SUMS.txt", (f"{value}  {part}\n" + (f"{value}  {app}\n" if app_sum else "")).encode())
            draft.put("ORIGINAL-SHA256SUMS.txt", f"{value}  standard.pak\n".encode())
            with self.subTest(failure=failure), patch.dict(os.environ, env), \
                    patch.object(release, "require_draft", return_value=draft.record), \
                    patch.object(release, "api", draft.assets), patch.object(release, "gh", draft.gh):
                if failure:
                    with self.assertRaisesRegex(ValueError, failure):
                        release.finish()
                else:
                    release.finish()
                self.assertEqual(draft.record["draft"], failure is not None)

    def test_test_tags_keep_the_game_version_and_cannot_accept_arbitrary_suffixes(self):
        self.assertEqual(release.tag_version("build-test-v2.0.0-123"), "2.0.0")
        self.assertEqual(release.expected_original("build-test-v2.0.0-123", "android-arm64"),
                         "clannad-remake-v2.0.0-android-arm64.apk")
        for value in ["v2.0.0-123", "build-test-v2.0.0", "build-test-v2.0.0-abc"]:
            with self.subTest(value=value), self.assertRaises(ValueError):
                release.tag_version(value)

    def test_test_build_pins_current_main_without_resolving_the_formal_tag(self):
        paths = []
        def api(path):
            paths.append(path)
            if path.startswith("commits/"):
                return {"sha": "a" * 40}
            return {"content": base64.b64encode(
                b'[package]\nversion="2.0.0"\nauthors=["Murongxin"]\n').decode()}
        with patch.object(release, "api", side_effect=api):
            release.make_sources("v2.0.0", test_build=True)
        self.assertIn("commits/main", paths)
        self.assertNotIn("commits/v2.0.0", paths)

    def test_mismatched_draft_is_not_reused(self):
        with patch.object(release, "api", return_value={"draft": True, "body": "old sources"}):
            with self.assertRaisesRegex(ValueError, "different sources"):
                release.require_draft("v2.0.0", [])

    def test_draft_lookup_falls_back_to_release_listing(self):
        draft = {"id": 12, "tag_name": "build-test-v2.0.0-123", "draft": True,
                 "body": release.SOURCES_MARKER + "[] -->"}
        with patch.object(release, "api", side_effect=[None, [draft]]) as api:
            self.assertEqual(release.require_draft(draft["tag_name"], []), draft)
        self.assertIn("releases?per_page=100", api.call_args_list[1].args[0])

    def test_uncreated_release_returns_none(self):
        with patch.object(release, "api", side_effect=[None, []]):
            self.assertIsNone(release.require_draft("v2.0.1", []))

    def test_release_id_avoids_draft_discovery_and_rejects_the_wrong_tag(self):
        record = {"id": 12, "tag_name": "build-test-v2.0.0-123", "draft": True,
                  "body": release.SOURCES_MARKER + "[] -->"}
        with patch.dict(os.environ, {"RELEASE_ID": "12"}), patch.object(release, "api", return_value=record) as api:
            self.assertEqual(release.require_draft(record["tag_name"], []), record)
            api.assert_called_once_with("releases/12")
            with self.assertRaisesRegex(ValueError, "different version"):
                release.require_draft("v2.0.1", [])

    def test_missing_identity_cannot_generate_a_replacement(self):
        with patch.dict(os.environ, {"CLANNAD_RELEASE_P12_BASE64": "",
                                     "CLANNAD_RELEASE_PASSWORD": ""}):
            with self.assertRaisesRegex(ValueError, "existing Murongxin key"):
                release.prepare_signing()

    def test_wrong_certificate_is_rejected(self):
        with tempfile.TemporaryDirectory() as temp, patch.dict(os.environ, {
            "RUNNER_TEMP": temp, "CLANNAD_RELEASE_P12_BASE64": "dGVzdA==",
            "CLANNAD_RELEASE_PASSWORD": "test-password",
        }), patch.object(release, "run", return_value=subprocess.CompletedProcess([], 0, b"wrong")):
            with self.assertRaisesRegex(ValueError, "differs"):
                release.prepare_signing()
            self.assertEqual((release.signing_folder() / "publisher.p12").stat().st_mode & 0o777, 0o600)

    def test_only_volumes_and_checksums_are_uploadable(self):
        with tempfile.TemporaryDirectory() as temp, patch.dict(os.environ, {
            "RELEASE_TAG": "v2.0.0", "RELEASE_PLATFORM": "linux-x86_64",
            "RELEASE_SOURCES": '[{"platform":"linux-x86_64","sha":"' + "a" * 40 + '"}]',
        }), patch.object(release, "require_draft", return_value={"draft": True}), patch.object(release, "gh") as gh:
            root = Path(temp)
            (root / "publisher.p12").write_bytes(b"private")
            with self.assertRaisesRegex(ValueError, "Unexpected release output"):
                release.stage(root)
            gh.assert_not_called()

    def test_checksum_parser_rejects_duplicates_and_paths(self):
        value = "a" * 64
        self.assertEqual(release.parse_checksums(f"{value}  game.zip\n"), {"game.zip": value})
        for text in [f"{value}  ../game.zip", f"{value}  game.zip\n{value}  game.zip", ""]:
            with self.subTest(text=text), self.assertRaises(ValueError):
                release.parse_checksums(text)

    def test_android_direct_apk_and_exact_size_limit(self):
        platform = "android-arm64"
        for tag in ("v2.2.0", "build-test-v2.2.0-49433289365"):
            with self.subTest(tag=tag), tempfile.TemporaryDirectory() as tmp:
                archive = Path(tmp) / release.expected_original(tag, platform)
                output = Path(tmp) / "packages"
                archive.write_bytes(b"signed apk")
                with patch.object(release, "split_archive") as split:
                    release.package_archive(archive, output, tag, platform)
                    split.assert_not_called()
                    app = output / release.android_app(tag)
                    self.assertEqual(app.read_bytes(), archive.read_bytes())
                    for prefix, name in [("SHA256SUMS", app.name), ("ORIGINAL-SHA256SUMS", archive.name)]:
                        text = (output / f"{prefix}-{platform}.txt").read_text()
                        self.assertEqual(release.parse_checksums(text), {name: release.digest(archive)})
                    with patch.object(release, "ASSET_SIZE_LIMIT", archive.stat().st_size):
                        fallback = Path(tmp) / "split"
                        release.package_archive(archive, fallback, tag, platform)
                        split.assert_called_once_with(archive, fallback, tag, platform)

    def test_draft_lists_files_and_formal_release_links_the_apk(self):
        for tag in ("v2.2.0", "build-test-v2.2.0-123"):
            apk = release.android_app(tag)
            base = "https://github.com/owner/repo/releases/download/"
            draft_url = base + "untagged-abcdef/" + apk
            old = f"{release.DOWNLOADS_START}\n[下载 APK]({draft_url})\n{release.DOWNLOADS_END}"
            with patch.dict(os.environ, {"GITHUB_REPOSITORY": "owner/repo"}):
                notes = release.download_notes(old, tag, {"android-arm64": [apk]})
                self.assertEqual(release.download_notes(notes, tag, {"android-arm64": [apk]}), notes)
            self.assertNotIn("untagged-", notes)
            if tag.startswith("build-test-"):
                self.assertIn("Assets", notes)
                self.assertIn("`android-arm64.apk`", notes)
                self.assertNotIn("/download/", notes)
            else:
                self.assertIn(f"[下载 APK]({base}{tag}/{apk})", notes)

    def test_android_direct_finalization_requires_identical_signed_bytes(self):
        tag, platform = "build-test-v2.2.0-123", "android-arm64"
        sources = [{"platform": platform, "sha": "a" * 40}]
        env = {"RELEASE_TAG": tag, "RELEASE_PLATFORM": platform, "PUBLISH_RELEASE": "true",
               "GITHUB_REPOSITORY": "owner/repo", "RELEASE_SOURCES": json.dumps(sources)}
        draft = Draft(release.release_body(tag, sources))
        name = release.android_app(tag)
        with tempfile.TemporaryDirectory() as tmp, patch.dict(os.environ, env), \
                patch.object(release, "require_draft", return_value=draft.record), \
                patch.object(release, "api", draft.assets), patch.object(release, "gh", draft.gh):
            archive = Path(tmp) / release.expected_original(tag, platform)
            archive.write_bytes(b"signed APK")
            output = Path(tmp) / "packages"
            release.package_archive(archive, output, tag, platform)
            extra = output / (release.volume_stem(tag, platform) + ".001")
            extra.write_bytes(b"mixed format")
            with self.assertRaisesRegex(ValueError, "Unexpected release output"):
                release.stage(output)
            extra.unlink()
            release.stage(output)
            manifest = f"ORIGINAL-SHA256SUMS-{platform}.txt"
            original = draft.files[manifest]
            draft.put(manifest, f"{'f' * 64}  {archive.name}\n".encode())
            with self.assertRaisesRegex(ValueError, "APK checksum mismatch"):
                release.finish()
            self.assertNotIn(name, draft.files)
            draft.files[manifest] = original
            release.finish()
            self.assertTrue(draft.record["draft"])
            self.assertEqual(draft.files[name][1], archive.read_bytes())
            self.assertIn("| Android ARM64 | `android-arm64.apk` |", draft.record["body"])
            self.assertEqual(set(draft.files), {name, "SHA256SUMS.txt", "ORIGINAL-SHA256SUMS.txt"})
            release.finish()
            self.assertEqual(draft.uploads.count(name), 1)

    def test_desktop_direct_archives_stage_finalize_preserve_payload_and_split_at_limit(self):
        for tag in ("v2.2.2", "build-test-v2.2.2-123"):
            sources = [
                {"platform": "linux-x86_64", "sha": "a" * 40},
                {"platform": "windows-x64", "sha": "b" * 40},
                {"platform": "android-arm64", "sha": "c" * 40},
            ]
            draft = Draft(release.release_body(tag, sources))
            base_env = {
                "RELEASE_TAG": tag,
                "PUBLISH_RELEASE": "true",
                "GITHUB_REPOSITORY": "owner/repo",
                "RELEASE_SOURCES": json.dumps(sources),
            }
            payload_hashes = {}
            with self.subTest(tag=tag), tempfile.TemporaryDirectory() as tmp, \
                    patch.dict(os.environ, base_env), \
                    patch.object(release, "require_draft", return_value=draft.record), \
                    patch.object(release, "api", draft.assets), \
                    patch.object(release, "gh", draft.gh):
                for platform, content in [
                    ("linux-x86_64", b"signed linux tar.gz"),
                    ("windows-x64", b"signed windows zip"),
                    ("android-arm64", b"signed android apk"),
                ]:
                    archive = Path(tmp) / release.expected_original(tag, platform)
                    archive.write_bytes(content)
                    output = Path(tmp) / ("packages-" + platform)
                    with patch.object(release, "split_archive") as split:
                        release.package_archive(archive, output, tag, platform)
                        split.assert_not_called()
                        with patch.object(release, "ASSET_SIZE_LIMIT", archive.stat().st_size):
                            fallback = Path(tmp) / ("split-" + platform)
                            release.package_archive(archive, fallback, tag, platform)
                            split.assert_called_once_with(archive, fallback, tag, platform)
                    if platform in ("linux-x86_64", "windows-x64"):
                        payload_hashes[archive.name] = sha256(platform.encode()).hexdigest()
                        with (output / f"ORIGINAL-SHA256SUMS-{platform}.txt").open("a", encoding="utf-8") as f:
                            f.write(f"# payload {payload_hashes[archive.name]}  {archive.name}\n")
                    extra = output / (release.volume_stem(tag, platform) + ".001")
                    extra.write_bytes(b"mixed")
                    os.environ["RELEASE_PLATFORM"] = platform
                    with self.assertRaisesRegex(ValueError, "Unexpected release output"):
                        release.stage(output)
                    extra.unlink()
                    release.stage(output)

                # Corrupting one desktop original checksum must block publication cleanly.
                win_manifest = "ORIGINAL-SHA256SUMS-windows-x64.txt"
                saved_win = draft.files[win_manifest]
                draft.put(win_manifest, f"{'f' * 64}  {release.expected_original(tag, 'windows-x64')}\n".encode())
                with self.assertRaisesRegex(ValueError, "Mixed windows-x64 formats or package checksum mismatch"):
                    release.finish()
                draft.files[win_manifest] = saved_win

                release.finish()
                self.assertEqual(draft.record["draft"], tag.startswith("build-test-"))
                expected_names = {release.direct_asset(tag, row["platform"]) for row in sources}
                self.assertEqual(set(draft.files), expected_names | {"SHA256SUMS.txt", "ORIGINAL-SHA256SUMS.txt"})
                orig_text = draft.files["ORIGINAL-SHA256SUMS.txt"][1].decode()
                self.assertEqual(release.original_payloads(orig_text), payload_hashes)
                body = draft.record["body"]
                if tag.startswith("build-test-"):
                    self.assertIn("| Linux x86_64 | `linux-x86_64.tar.gz` |", body)
                    self.assertIn("| Windows x64 | `windows-x64.zip` |", body)
                    self.assertIn("| Android ARM64 | `android-arm64.apk` |", body)
                else:
                    base = f"https://github.com/owner/repo/releases/download/{tag}/"
                    self.assertIn(f"[下载压缩包]({base}{release.direct_asset(tag, 'linux-x86_64')})", body)
                    self.assertIn(f"[下载 ZIP]({base}{release.direct_asset(tag, 'windows-x64')})", body)
                    self.assertIn(f"[下载 APK]({base}{release.direct_asset(tag, 'android-arm64')})", body)
                # Retrying after per-platform hash cleanup must remain idempotent and keep payloads.
                release.finish()
                self.assertEqual(release.original_payloads(draft.files["ORIGINAL-SHA256SUMS.txt"][1].decode()), payload_hashes)

    def test_download_names_keep_the_platform_and_volume_suffix(self):
        for tag in ("v2.2.2", "build-test-v2.2.2-123"):
            for platform in release.RELEASE_PLATFORMS:
                name = release.volume_stem(tag, platform) + ".001"
                self.assertEqual(name, f"clannad-remake-{tag}-{platform}.7z.001")
            self.assertEqual(release.android_app(tag), f"clannad-remake-{tag}-android-arm64.apk")

    def test_parallel_builds_finish_in_platform_order_and_resume_at_interrupted_volume(self):
        tag = "v2.2.0"
        # Simulate independent jobs finishing in an arbitrary order.
        counts = {"ios-arm64": 2, "linux-x86_64": 3, "android-arm64": 1, "macos-arm64": 2, "windows-x64": 2}
        sources = [{"platform": key, "sha": "a" * 40} for key in counts]
        env = {"RELEASE_TAG": tag, "PUBLISH_RELEASE": "true", "GITHUB_REPOSITORY": "owner/repo",
               "RELEASE_SOURCES": json.dumps(sources)}
        draft = Draft("维护者的补充说明\n\n" + release.release_body(tag, sources))
        packages = {}
        with patch.dict(os.environ, env), patch.object(release, "require_draft", return_value=draft.record), \
                patch.object(release, "api", draft.assets), patch.object(release, "gh", wraps=draft.gh) as calls:
            for platform, count in counts.items():
                names = [f"{release.volume_stem(tag, platform)}.{i:03}" for i in range(1, count + 1)]
                if platform == "ios-arm64":
                    names.insert(0, release.ipad_app(tag))
                packages[platform] = names
                with tempfile.TemporaryDirectory() as tmp:
                    root = Path(tmp)
                    for name in names:
                        (root / name).write_bytes(name.encode())
                    (root / f"SHA256SUMS-{platform}.txt").write_text(
                        "".join(f"{release.digest(root / name)}  {name}\n" for name in reversed(names)))
                    original = release.expected_original(tag, platform)
                    (root / f"ORIGINAL-SHA256SUMS-{platform}.txt").write_text(f"{'b' * 64}  {original}\n")
                    os.environ["RELEASE_PLATFORM"] = platform
                    release.stage(root)
            self.assertTrue(all(n.startswith(release.STAGED) or n.endswith(".txt") for n in draft.files))
            order = ("linux-x86_64", "windows-x64", "android-arm64", "macos-arm64", "ios-arm64")
            expected = [n for key in order for n in packages[key]]
            def interrupt(command, tag, *args):
                if command == "upload" and args[0].name == expected[1]:
                    raise RuntimeError("interrupted")
                draft.gh(command, tag, *args)
            calls.side_effect = interrupt
            with self.assertRaisesRegex(RuntimeError, "interrupted"):
                release.finish()
            self.assertTrue(draft.record["draft"])
            self.assertIn(expected[0], draft.files)
            self.assertNotIn(expected[1], draft.files)
            calls.side_effect = None
            release.finish()
            self.assertFalse(draft.record["draft"])
            self.assertEqual(list(draft.files), expected + ["SHA256SUMS.txt", "ORIGINAL-SHA256SUMS.txt"])
            self.assertEqual(draft.uploads.count(expected[0]), 1)
            for call in calls.call_args_list:
                if call.args[0] == "upload" and call.args[2].name in expected:
                    self.assertEqual(len([v for v in call.args if isinstance(v, Path)]), 1)
            body = draft.record["body"]
            self.assertIn("维护者的补充说明", body)
            self.assertEqual(body.count("| 平台 |"), 1)
            self.assertNotIn(release.STAGED, body)
            self.assertIn("资源卷 002", body)
            self.assertIn("分卷 003", body)
            links = [f"https://github.com/owner/repo/releases/download/{tag}/{n}" for n in expected]
            self.assertTrue(all(body.count(url) == 1 for url in links))
            self.assertEqual(sorted(links, key=body.index), links)
            self.assertIn(release.SOURCES_MARKER, body)
            self.assertEqual(list(release.parse_checksums(draft.files["SHA256SUMS.txt"][1].decode())), expected)
            originals = release.parse_checksums(draft.files["ORIGINAL-SHA256SUMS.txt"][1].decode())
            self.assertEqual(list(originals), [release.expected_original(tag, key) for key in order])

    def test_unexpected_or_corrupt_staging_data_cannot_reach_the_release(self):
        name = "clannad-remake-v2.2.0-windows-x64.7z.001"
        checksum = sha256(b"correct").hexdigest()
        staged = release.STAGED + name
        assets = {staged: {"size": 7, "digest": "sha256:" + checksum}}
        def corrupted(command, tag, *args):
            if command == "download":
                (Path(args[-1]) / staged).write_bytes(b"corrupt")
        with patch.object(release, "gh", side_effect=corrupted) as calls:
            with self.assertRaisesRegex(ValueError, "Staged download checksum mismatch"):
                release.upload_in_order("v2.2.0", {}, assets, {name: checksum})
            self.assertFalse(any(c.args[0] == "upload" for c in calls.call_args_list))

    def test_missing_uploaded_volume_prevents_publication(self):
        tag, platform = "v2.0.0", "linux-x86_64"
        name = f"clannad-remake-{tag}-{platform}.7z.001"
        value = "a" * 64
        def gh(*args):
            if args[0] == "download":
                root = Path(args[-1])
                (root / f"SHA256SUMS-{platform}.txt").write_text(f"{value}  {name}\n")
                (root / f"ORIGINAL-SHA256SUMS-{platform}.txt").write_text(
                    f"{value}  {release.expected_original(tag, platform)}\n")
        env = {"RELEASE_TAG": tag, "PUBLISH_RELEASE": "true", "RELEASE_SOURCES": json.dumps([
            {"platform": platform, "sha": "a" * 40}])}
        with patch.dict(os.environ, env), patch.object(release, "require_draft", return_value={"id": 1}), \
                patch.object(release, "api", return_value=[]), patch.object(release, "gh", side_effect=gh) as calls:
            with self.assertRaisesRegex(ValueError, "Missing or oversized"):
                release.finish()
            self.assertFalse(any(c.args[0] == "edit" for c in calls.call_args_list))

    def test_finalization_retries_with_combined_hashes_and_keeps_draft(self):
        for tag, publish in [("v2.0.0", "false"), ("build-test-v2.0.0-123", "true")]:
            with self.subTest(tag=tag, publish=publish):
                platform = "linux-x86_64"
                name = f"clannad-remake-{tag}-{platform}.7z.001"
                sources = [{"platform": platform, "sha": "a" * 40}]
                env = {"RELEASE_TAG": tag, "PUBLISH_RELEASE": publish, "GITHUB_REPOSITORY": "owner/repo",
                       "RELEASE_SOURCES": json.dumps(sources)}
                draft = Draft(release.release_body(tag, sources))
                value = sha256(b"volume").hexdigest()
                draft.put(name, b"volume")
                draft.put("SHA256SUMS.txt", f"{value}  {name}\n".encode())
                draft.put("ORIGINAL-SHA256SUMS.txt",
                          f"{value}  {release.expected_original(tag, platform)}\n".encode())
                with patch.dict(os.environ, env), patch.object(release, "require_draft", return_value=draft.record), \
                        patch.object(release, "api", draft.assets), patch.object(release, "gh", wraps=draft.gh) as calls:
                    release.finish()
                    self.assertTrue(draft.record["draft"])
                    expected = "`linux-x86_64.7z.001`" if tag.startswith("build-test-") else f"/download/{tag}/{name}"
                    self.assertIn(expected, draft.record["body"])
                    calls.reset_mock()
                    release.finish()
                    self.assertTrue(all(c.args[0] == "download" for c in calls.call_args_list))

    def test_desktop_payload_digest_matches_installed_tree_for_tar_and_zip(self):
        import tarfile
        import zipfile

        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            wrapper = root / "remake"
            (wrapper / "assets").mkdir(parents=True)
            (wrapper / "game").write_bytes(b"program")
            (wrapper / "assets" / "art.webp").write_bytes(b"art")
            inventory = (sha256(b"art").hexdigest() + "  assets/art.webp\n"
                         + sha256(b"program").hexdigest() + "  game\n")
            tar, zip_path = root / "linux.tar.gz", root / "windows.zip"
            with tarfile.open(tar, "w:gz") as archive:
                archive.add(wrapper, arcname=wrapper.name)
            with zipfile.ZipFile(zip_path, "w") as archive:
                archive.write(wrapper / "game", "remake/game")
                archive.write(wrapper / "assets/art.webp", "remake/assets/art.webp")
            expected = sha256(inventory.encode()).hexdigest()
            for archive in (tar, zip_path):
                self.assertEqual(release.payload_digest(archive), expected)
                line = f"# payload {expected}  {archive.name}\n"
                self.assertEqual(release.original_payloads(line), {archive.name: expected})
                with self.assertRaises(ValueError):
                    release.original_payloads(line * 2)

    @unittest.skipUnless(shutil.which("7z") or shutil.which("7zz"), "7-Zip is unavailable")
    def test_volumes_reconstruct_the_original_and_both_hash_lists(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            original = root / "game.zip"
            original.write_bytes(os.urandom(2 * 1024**2 + 100))
            output = root / "parts"
            release.split_archive(original, output, "v2.0.0", "linux-x86_64", volume_mib=1)
            part_hashes = release.parse_checksums((output / "SHA256SUMS-linux-x86_64.txt").read_text())
            metadata = (output / "ORIGINAL-SHA256SUMS-linux-x86_64.txt").read_text()
            original_hashes = release.parse_checksums(metadata)
            self.assertEqual(release.original_sizes(metadata), {original.name: original.stat().st_size})
            self.assertEqual(len(part_hashes), 3)
            self.assertEqual(original_hashes[original.name], release.digest(original))
            for name, value in part_hashes.items():
                self.assertEqual(release.digest(output / name), value)
            sevenzip = shutil.which("7z") or shutil.which("7zz")
            extracted = root / "extracted"
            subprocess.run([sevenzip, "x", str(output / sorted(part_hashes)[0]), "-o" + str(extracted)],
                           check=True, stdout=subprocess.DEVNULL)
            self.assertEqual(release.digest(extracted / original.name), release.digest(original))

    def test_single_archive_release_end_to_end_into_signed_v2_update_feed(self):
        tag = "v2.2.2"
        sources = [
            {"platform": "linux-x86_64", "sha": "a" * 40},
            {"platform": "windows-x64", "sha": "b" * 40},
            {"platform": "android-arm64", "sha": "c" * 40},
        ]
        draft = Draft(release.release_body(tag, sources))
        env = {
            "RELEASE_TAG": tag,
            "PUBLISH_RELEASE": "true",
            "GITHUB_REPOSITORY": "MuRongxin/CLANNAD-remake",
            "RELEASE_SOURCES": json.dumps(sources),
        }
        expected_payloads = {}
        with tempfile.TemporaryDirectory() as tmp, \
                patch.dict(os.environ, env), \
                patch.object(release, "require_draft", return_value=draft.record), \
                patch.object(release, "api", draft.assets), \
                patch.object(release, "gh", draft.gh):
            root = Path(tmp)
            # Build minimal real tar.gz, zip, and apk files under the 2 GiB single-file limit.
            linux_dir = root / "clannad-remake-v2.2.2-linux-x86_64"
            linux_dir.mkdir()
            (linux_dir / "clannad-remake").write_bytes(b"linux-bin")
            linux_archive = root / release.expected_original(tag, "linux-x86_64")
            with tarfile.open(linux_archive, "w:gz") as tf:
                tf.add(linux_dir, arcname=linux_dir.name)

            win_archive = root / release.expected_original(tag, "windows-x64")
            with zipfile.ZipFile(win_archive, "w", zipfile.ZIP_DEFLATED) as zf:
                zf.writestr("clannad-remake-windows-x64/clannad-remake.exe", b"win-exe")
                zf.writestr("clannad-remake-windows-x64/standard.pak", b"win-pak")

            android_archive = root / release.expected_original(tag, "android-arm64")
            android_archive.write_bytes(b"signed-apk-bytes")

            for platform, archive in [
                ("linux-x86_64", linux_archive),
                ("windows-x64", win_archive),
                ("android-arm64", android_archive),
            ]:
                out = root / ("out-" + platform)
                release.package_archive(archive, out, tag, platform)
                if platform in ("linux-x86_64", "windows-x64"):
                    expected_payloads[platform] = release.payload_digest(archive)
                    with (out / f"ORIGINAL-SHA256SUMS-{platform}.txt").open("a", encoding="utf-8") as f:
                        f.write(f"# payload {expected_payloads[platform]}  {archive.name}\n")
                os.environ["RELEASE_PLATFORM"] = platform
                release.stage(out)

            release.finish()
            self.assertFalse(draft.record["draft"])

            # Feed the exact finalized Release attachments straight into update_feed v1 + signed v2.
            asset_blobs = {}
            api_assets = []
            for name, (asset_id, data) in sorted(draft.files.items()):
                asset_blobs[f"releases/assets/{asset_id}"] = data
                api_assets.append(dict(
                    id=asset_id,
                    name=name,
                    size=len(data),
                    state="uploaded",
                    digest="sha256:" + sha256(data).hexdigest(),
                ))
            row = dict(
                tag_name=tag,
                published_at="2026-12-28T08:00:00Z",
                draft=False,
                prerelease=False,
                body=draft.record["body"],
                assets=api_assets,
            )
            with patch.object(feed, "api", side_effect=lambda path, *_: asset_blobs[path]):
                v1 = feed.generate([row])
                mirror.validate(feed.encode(v1))
                v2 = feed.generate_v2([row])
            self.assertEqual(v1["platforms"], {
                "linux-x86_64": tag,
                "windows-x64": tag,
                "android-arm64": tag,
            })
            artifacts = v2["releases"][tag]["artifacts"]
            self.assertEqual(artifacts["linux-x86_64"]["packaging"], "tar_gz")
            self.assertIsNone(artifacts["linux-x86_64"]["inner"])
            self.assertEqual(artifacts["linux-x86_64"]["payload_sha256"], expected_payloads["linux-x86_64"])
            self.assertEqual(artifacts["windows-x64"]["packaging"], "zip")
            self.assertIsNone(artifacts["windows-x64"]["inner"])
            self.assertEqual(artifacts["windows-x64"]["payload_sha256"], expected_payloads["windows-x64"])
            self.assertEqual(artifacts["android-arm64"]["packaging"], "raw")
            self.assertIsNone(artifacts["android-arm64"]["inner"])
            self.assertTrue(any("1080p" in note for note in v2["releases"][tag]["notes"]))

            pem = root / "ed25519.pem"
            subprocess.run(
                ["openssl", "genpkey", "-algorithm", "ED25519", "-out", str(pem)],
                check=True,
                stderr=subprocess.DEVNULL,
            )
            envelope = feed.sign_v2_envelope(v2, "ed25519-test", pem)
            mirror.validate_v2_envelope(envelope)

    def test_verify_windows_archive_and_android_apk_catch_missing_or_corrupt_streaming_payloads(self):
        good_helper = b"ELF" + b"".join(release.TV_ENDING_HELPER_MARKERS)
        mp4_stub = b"\x00\x00\x00\x20ftypisom\x00\x00\x02\x00isom" + b"\x00" * 64
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            # Windows ZIP verification
            win_zip = root / "win.zip"
            pak_payload = b"ART" + mp4_stub
            pak_valid = pak_payload + sha256(pak_payload).digest()

            def write_win(helper_bytes=good_helper, pak_bytes=pak_valid):
                with zipfile.ZipFile(win_zip, "w", zipfile.ZIP_DEFLATED) as zf:
                    zf.writestr("clannad-remake-windows-x64/clannad-remake.exe", b"MZ")
                    zf.writestr("clannad-remake-windows-x64/tools/ffmpeg.exe", helper_bytes)
                    zf.writestr("clannad-remake-windows-x64/standard.pak", pak_bytes)

            write_win()
            release.verify_windows_archive(win_zip)

            write_win(helper_bytes=b"old-helper-without-h264")
            with self.assertRaisesRegex(ValueError, "streaming support"):
                release.verify_windows_archive(win_zip)

            write_win(pak_bytes=pak_payload + b"\x00" * 32)
            with self.assertRaisesRegex(ValueError, "footer SHA-256 mismatch"):
                release.verify_windows_archive(win_zip)

            no_mp4 = b"NO_MP4_PAYLOAD" * 8
            write_win(pak_bytes=no_mp4 + sha256(no_mp4).digest())
            with self.assertRaisesRegex(ValueError, "TV ending MP4"):
                release.verify_windows_archive(win_zip)

            # Android APK verification
            apk = root / "app.apk"

            def write_apk(helper_bytes=good_helper, bank_bytes=mp4_stub, compress=zipfile.ZIP_STORED):
                idx = struct.pack("<4sI", b"CLN1", 1) + struct.pack("<III", 0, 0, len(bank_bytes))
                with zipfile.ZipFile(apk, "w") as zf:
                    zf.writestr("lib/arm64-v8a/libclannad_remake.so", b"\x7fELF", zipfile.ZIP_DEFLATED)
                    zf.writestr("lib/arm64-v8a/libclannad_op_audio.so", helper_bytes, zipfile.ZIP_DEFLATED)
                    zf.writestr("assets/standard.idx", idx, zipfile.ZIP_STORED)
                    zf.writestr("assets/standard-0.bin", bank_bytes, compress)

            write_apk()
            release.verify_android_apk(apk)

            write_apk(compress=zipfile.ZIP_DEFLATED)
            with self.assertRaisesRegex(ValueError, "stored uncompressed"):
                release.verify_android_apk(apk)

            write_apk(helper_bytes=b"old-android-helper")
            with self.assertRaisesRegex(ValueError, "streaming support"):
                release.verify_android_apk(apk)

            write_apk(bank_bytes=b"NOT_AN_MP4_BOX_DATA" * 4)
            with self.assertRaisesRegex(ValueError, "TV ending MP4"):
                release.verify_android_apk(apk)

    @unittest.skipUnless(shutil.which("rustc"), "rustc is unavailable")
    def test_run_gpu_startup_tests_handles_submodule_visibility(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            target = root / "src/render/gpu_startup.rs"
            target.parent.mkdir(parents=True)
            target.write_text(
                "pub(super) fn ok() -> bool { true }\n"
                "#[cfg(test)]\nmod tests {\n    use super::*;\n"
                "    #[test]\n    fn passes() { assert!(ok()); }\n}\n",
                encoding="utf-8",
            )
            release.run_gpu_startup_tests(root)


if __name__ == "__main__":
    unittest.main()
