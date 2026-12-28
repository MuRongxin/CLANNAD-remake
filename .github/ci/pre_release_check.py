#!/usr/bin/env python3
"""One-command pre-release verification across main, windows_platform, and android_platform."""
import argparse
from hashlib import sha256
import importlib.util
from pathlib import Path
import re
import subprocess
import sys
import time
import tomllib

CI_DIR = Path(__file__).resolve().parent
MAIN_ROOT = CI_DIR.parents[1]
BRANCHES = ("main", "windows_platform", "android_platform")
SHARED_ASSETS = (
    "assets/art-q98/manifest.json",
    "assets/story/opening.json",
    "assets/direction/opening.json",
)


def load_release_module():
    spec = importlib.util.spec_from_file_location("release", CI_DIR / "release.py")
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


def discover_worktrees():
    out = subprocess.check_output(
        ["git", "-C", str(MAIN_ROOT), "worktree", "list", "--porcelain"],
        text=True,
    )
    trees = {}
    current = None
    for line in out.splitlines():
        if line.startswith("worktree "):
            current = Path(line.split(" ", 1)[1].strip())
        elif line.startswith("branch refs/heads/") and current is not None:
            branch = line.removeprefix("branch refs/heads/").strip()
            trees[branch] = current
    missing = [b for b in BRANCHES if b not in trees]
    if missing:
        raise SystemExit(f"Missing checked-out worktrees for branches: {', '.join(missing)}")
    return {b: trees[b] for b in BRANCHES}


def run_step(label, fn, results):
    start = time.monotonic()
    try:
        detail = fn() or "OK"
    except Exception as exc:
        elapsed = time.monotonic() - start
        results.append((label, False, elapsed, str(exc)))
        print(f"[FAIL] {label} ({elapsed:.1f}s): {exc}", flush=True)
        return False
    elapsed = time.monotonic() - start
    results.append((label, True, elapsed, detail))
    print(f"[PASS] {label} ({elapsed:.1f}s): {detail}", flush=True)
    return True


def run_cmd(cmd, cwd=None):
    proc = subprocess.run(
        [str(c) for c in cmd],
        cwd=str(cwd) if cwd else None,
        stdout=subprocess.PIPE,
        stderr=subprocess.STDOUT,
        text=True,
    )
    if proc.returncode != 0:
        tail = "\n".join(proc.stdout.strip().splitlines()[-20:])
        raise RuntimeError(f"command exited {proc.returncode}:\n{tail}")
    return proc.stdout


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--version", help="Expected MAJOR.MINOR.PATCH version across all release branches")
    parser.add_argument("--allow-dirty", action="store_true", help="Allow uncommitted changes in worktrees")
    parser.add_argument("--fast", action="store_true", help="Skip cargo test --package clannad-update")
    args = parser.parse_args()

    release = load_release_module()
    trees = discover_worktrees()
    results = []
    detected_version = None

    def check_clean():
        if args.allow_dirty:
            return "skipped (--allow-dirty)"
        dirty = []
        for branch, path in trees.items():
            status = subprocess.check_output(["git", "-C", str(path), "status", "--porcelain"], text=True).strip()
            if status:
                dirty.append(branch)
        if dirty:
            raise RuntimeError(f"dirty worktrees: {', '.join(dirty)}")
        return "all 3 worktrees clean"

    def check_versions_and_lockfiles():
        nonlocal detected_version
        versions = {}
        for branch, path in trees.items():
            pkg = tomllib.loads((path / "Cargo.toml").read_text(encoding="utf-8"))["package"]
            if pkg["authors"][0] != release.PUBLISHER:
                raise RuntimeError(f"{branch}: unexpected publisher {pkg['authors'][0]!r}")
            versions[branch] = pkg["version"]
            run_cmd(["cargo", "metadata", "--manifest-path", path / "Cargo.toml", "--locked", "--no-deps", "--format-version", "1"])
        if len(set(versions.values())) != 1:
            raise RuntimeError(f"version mismatch across branches: {versions}")
        detected_version = next(iter(versions.values()))
        if args.version and detected_version != args.version:
            raise RuntimeError(f"expected version {args.version}, found {detected_version}")
        sources = [dict(platform=p, branch=release.PLATFORMS[p][0], sha="a" * 40) for p in release.RELEASE_PLATFORMS]
        body = release.release_body("v" + detected_version, sources)
        if "### 更新内容" not in body:
            raise RuntimeError(f"release.py release_body() has no changelog section for v{detected_version}")
        return f"v{detected_version} synchronized with valid --locked Cargo.lock and release notes"

    def check_shared_assets_and_no_qa_feed():
        for rel in SHARED_ASSETS:
            hashes = {
                branch: sha256((path / rel).read_bytes()).hexdigest()
                for branch, path in trees.items()
            }
            if len(set(hashes.values())) != 1:
                raise RuntimeError(f"{rel} differs across branches: {hashes}")
        for branch, path in trees.items():
            manifest = (path / "src/update/manifest.rs").read_text(encoding="utf-8")
            if re.search(r"qa-[0-9a-z-]+/v2/index\.json", manifest):
                raise RuntimeError(f"{branch}: QA feed URL still present in src/update/manifest.rs")
        return f"{len(SHARED_ASSETS)} core assets identical across branches; no QA feed leftovers"

    run_step("Worktree cleanliness", check_clean, results)
    run_step("Version, lockfiles, and release notes", check_versions_and_lockfiles, results)
    run_step("Shared asset parity and production update feed", check_shared_assets_and_no_qa_feed, results)

    run_step(
        "CI release & update_feed unit tests",
        lambda: (run_cmd([sys.executable, "-m", "unittest", "discover", "-s", CI_DIR, "-p", "test_*.py"]), "passed")[1],
        results,
    )
    run_step(
        "Art patch builder unit tests",
        lambda: (run_cmd([sys.executable, MAIN_ROOT / "tools/test_build_art_patch.py"]), "passed")[1],
        results,
    )
    for branch, path in trees.items():
        run_step(
            f"Audio & content policy ({branch})",
            lambda p=path: (run_cmd([sys.executable, MAIN_ROOT / "tools/verify_audio_policy.py", "--source", p]), "passed")[1],
            results,
        )
        run_step(
            f"Timeline export check ({branch})",
            lambda p=path: (run_cmd([sys.executable, p / "tools/export_timeline.py", "--check"]), "passed")[1],
            results,
        )

    win_path = trees["windows_platform"]
    run_step(
        "Windows signing unit tests",
        lambda: (run_cmd([sys.executable, "-m", "unittest", "discover", "-s", win_path / "tools", "-p", "test_sign_windows_release.py"]), "passed")[1],
        results,
    )

    def check_windows_gpu_startup():
        release.run_gpu_startup_tests(win_path)
        return "passed"

    run_step("Windows gpu_startup unit tests", check_windows_gpu_startup, results)

    android_path = trees["android_platform"]
    run_step(
        "Android build policy tests",
        lambda: (run_cmd([sys.executable, "-B", android_path / "packaging/android/test_build_policy.py"]), "passed")[1],
        results,
    )

    if not args.fast:
        for branch, path in trees.items():
            run_step(
                f"clannad-update cargo test ({branch})",
                lambda p=path: (run_cmd(["cargo", "test", "--manifest-path", p / "Cargo.toml", "--locked", "--package", "clannad-update"]), "passed")[1],
                results,
            )

    passed = sum(1 for _, ok, _, _ in results if ok)
    total = len(results)
    elapsed = sum(dt for _, _, dt, _ in results)
    print(f"\nSummary: {passed}/{total} checks passed in {elapsed:.1f}s")
    if passed != total:
        raise SystemExit(1)


if __name__ == "__main__":
    main()
