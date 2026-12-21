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
MAX_BYTES = 65536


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

    for tag, game in games.items():
        if not re.fullmatch(r"v[0-9]+\.[0-9]+\.[0-9]+", tag):
            raise ValueError("not a stable game tag")
        check(tag, game)
        notes = game["notes"]
        if not isinstance(notes, list) or len(notes) > 8 or any(not isinstance(n, str) or len(n) > 180 for n in notes):
            raise ValueError("invalid release notes")
    for scale, pack in art.items():
        if scale not in ("2x", "4x") or not re.fullmatch("[0-9]{8}", pack["version"]):
            raise ValueError("invalid artwork version")
        datetime.strptime(pack["version"], "%Y%m%d")
        if any(type(pack[k]) is not int or pack[k] <= 0 for k in ("parts", "bytes")):
            raise ValueError("invalid artwork size")
        check(f"art-{scale}-{pack['version']}", pack)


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


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("output", type=Path)
    parser.add_argument("--interval", type=int, default=0, help="seconds between checks, 0 for one refresh")
    args = parser.parse_args()
    if args.interval and args.interval < 60:
        parser.error("minimum interval is 60 seconds")
    while True:
        try:
            if refresh(args.output):
                print("Published verified updates.json", flush=True)
        except (OSError, HTTPException, ValueError, KeyError, TypeError, RecursionError) as exc:
            if not args.interval:
                raise
            print(f"Keeping previous update index ({type(exc).__name__})", flush=True)
        if not args.interval:
            return
        time.sleep(args.interval)


if __name__ == "__main__":
    main()
