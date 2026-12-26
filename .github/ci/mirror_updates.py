"""Read-only GitHub pull for the download host. No token or inbound API required."""
import argparse
from datetime import datetime
from http.client import HTTPException
import json
import os
from pathlib import Path
import re
import tempfile
import time
from urllib.request import Request, urlopen

REPO = "MuRongxin/CLANNAD-remake"
ORIGIN = f"https://raw.githubusercontent.com/{REPO}/updates/updates.json"
ORIGIN_V2 = f"https://raw.githubusercontent.com/{REPO}/updates/v2/index.json"
MAX_BYTES = 65536
MAX_V2_BYTES = 512 * 1024


def check_paths(paths):
    if (not isinstance(paths, list) or not 1 <= len(paths) <= 1024
            or any(not isinstance(p, str) or not re.fullmatch(
                r"assets/art/[^/\\]+/(?:CG|FG|BG)[^/\\]*\.png", p) or ".." in p for p in paths)
            or len(set(paths)) != len(paths)):
        raise ValueError("invalid patch image paths")


def validate(data):
    if not 0 < len(data) <= MAX_BYTES:
        raise ValueError("invalid size")
    feed = json.loads(data.decode("utf-8"))
    if feed["schema"] != 1 or feed["repository"] != REPO:
        raise ValueError("wrong schema or repository")
    platforms, games, art = feed["platforms"], feed["releases"], feed["artwork"]
    if not isinstance(platforms, dict) or not platforms or not isinstance(games, dict) or not isinstance(art, dict):
        raise ValueError("missing release list")
    if set(platforms.values()) != set(games):
        raise ValueError("inconsistent platform list")

    def check(tag, item):
        if item["tag"] != tag or item["url"] != f"https://github.com/{REPO}/releases/tag/{tag}":
            raise ValueError("unexpected release URL")
        datetime.strptime(item["published_at"], "%Y-%m-%dT%H:%M:%SZ")

    def check_patch(base, patch):
        if not re.fullmatch(r"v[0-9]+\.[0-9]+\.[0-9]+", base):
            raise ValueError("invalid patch base")
        match = re.fullmatch(r"patch-" + re.escape(base) + r"-([1-9][0-9]{0,9})", patch["tag"])
        if not match or int(match[1]) > 0xffffffff or not re.fullmatch("[0-9a-f]{64}", patch["sha256"]):
            raise ValueError("invalid patch identifier or checksum")
        if type(patch["bytes"]) is not int or not 0 < patch["bytes"] <= 512 * 1024**2:
            raise ValueError("invalid patch size")
        check(patch["tag"], patch)
        check_notes(patch["notes"])
        return int(match[1])

    series = feed.get("patch_series", {})
    if not isinstance(series, dict):
        raise ValueError("invalid patch series")
    for base, items in series.items():
        if not isinstance(items, list) or not items:
            raise ValueError("empty patch series")
        previous = 0
        for patch in reversed(items):
            number = check_patch(base, patch)
            if number <= previous:
                raise ValueError("duplicate or out-of-order patch")
            previous = number
            if "paths" in patch:
                check_paths(patch["paths"])
    for tag, game in games.items():
        if not re.fullmatch(r"v[0-9]+\.[0-9]+\.[0-9]+", tag):
            raise ValueError("not a stable game tag")
        check(tag, game)
        check_notes(game["notes"])
    for scale, pack in art.items():
        if scale not in ("2x", "4x") or not re.fullmatch("[0-9]{8}", pack["version"]):
            raise ValueError("invalid artwork version")
        datetime.strptime(pack["version"], "%Y%m%d")
        if any(type(pack[k]) is not int or pack[k] <= 0 for k in ("parts", "bytes")):
            raise ValueError("invalid artwork size")
        check(f"art-{scale}-{pack['version']}", pack)


def check_notes(notes):
    if not isinstance(notes, list) or len(notes) > 8 or any(not isinstance(n, str) or len(n) > 180 for n in notes):
        raise ValueError("invalid release notes")


def refresh(output):
    request = Request(ORIGIN, headers={"User-Agent": "CLANNAD-update-mirror/1"})
    with urlopen(request, timeout=20) as response:
        if response.status != 200 or response.geturl() != ORIGIN:
            raise ValueError("unexpected origin response")
        data = response.read(MAX_BYTES + 1)
    validate(data)
    if output.is_file() and output.read_bytes() == data:
        return False
    # Keep the temporary file out of the public directory until fully written.
    with tempfile.TemporaryDirectory(dir=output.parent.parent) as staging:
        temporary = Path(staging) / "updates.json"
        temporary.write_bytes(data)
        temporary.chmod(0o644)
        os.replace(temporary, output)
    return True


def validate_v2_envelope(data):
    import base64
    if not 0 < len(data) <= MAX_V2_BYTES:
        raise ValueError("invalid v2 envelope size")
    env = json.loads(data.decode("utf-8"))
    if env.get("envelope_version") != 1 or not isinstance(env.get("key_id"), str) or not env["key_id"]:
        raise ValueError("invalid v2 envelope metadata")
    sig = base64.b64decode(env["signature"], validate=True)
    if len(sig) != 64:
        raise ValueError("invalid Ed25519 signature length")
    feed = json.loads(env["payload"])
    if feed.get("schema") != 2 or feed.get("repository") != REPO:
        raise ValueError("wrong v2 schema or repository")
    datetime.strptime(feed["generated_at"], "%Y-%m-%dT%H:%M:%SZ")
    if not isinstance(feed.get("platforms"), dict) or not feed["platforms"]:
        raise ValueError("missing v2 platforms")
    if not set(feed["platforms"].values()).issubset(set(feed.get("releases", {}))):
        raise ValueError("inconsistent v2 platform release map")


def refresh_v2(output):
    request = Request(ORIGIN_V2, headers={"User-Agent": "CLANNAD-update-mirror/2"})
    with urlopen(request, timeout=20) as response:
        if response.status != 200 or response.geturl() != ORIGIN_V2:
            raise ValueError("unexpected origin response")
        data = response.read(MAX_V2_BYTES + 1)
    validate_v2_envelope(data)
    if output.is_file() and output.read_bytes() == data:
        return False
    output.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(dir=output.parent.parent) as staging:
        temporary = Path(staging) / "index.json"
        temporary.write_bytes(data)
        temporary.chmod(0o644)
        os.replace(temporary, output)
    return True


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("output", type=Path)
    parser.add_argument("--v2-output", type=Path, help="optional mirror destination for signed v2/index.json")
    parser.add_argument("--interval", type=int, default=0, help="seconds between checks, 0 for one refresh")
    args = parser.parse_args()
    if args.interval and args.interval < 60:
        parser.error("minimum interval is 60 seconds")
    while True:
        try:
            if refresh(args.output):
                print("Published verified updates.json", flush=True)
            if args.v2_output and refresh_v2(args.v2_output):
                print("Published verified v2/index.json", flush=True)
        except (OSError, HTTPException, ValueError, KeyError, TypeError, RecursionError) as exc:
            if not args.interval:
                raise
            print(f"Keeping previous update index ({type(exc).__name__})", flush=True)
        if not args.interval:
            return
        time.sleep(args.interval)


if __name__ == "__main__":
    main()
