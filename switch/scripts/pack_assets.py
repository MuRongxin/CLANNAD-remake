"""Write the Switch asset banks in exactly the slot order build.rs generated.

Same index format as the android_platform branch's packaging/android/assets.py ("CLN1", bank
count, then one (bank, offset, length) row of little-endian u32 per slot), without its WebP
transcode: PNG/JPEG stay as they are, so decoding on the Switch is unchanged.
"""
import argparse
import shutil
import struct
from hashlib import sha256
from pathlib import Path

BANK_LIMIT = 512 * 1024 * 1024
# Parsed at start-up through clannad_remake::bundled_text! (src/asset_data.rs).
TEXTS = [
    "assets/story/opening.json",
    "assets/story/japanese.json",
    "assets/direction/opening.json",
]


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--root", type=Path, required=True)
    parser.add_argument("--list", type=Path, required=True)
    parser.add_argument("--generated", type=Path, required=True,
                        help="folder holding tv-ending/ from switch/scripts/build.sh")
    parser.add_argument("--out", type=Path, required=True)
    args = parser.parse_args()

    paths = []
    for line in args.list.read_text().splitlines():
        if not line:
            continue
        if line.startswith("@OUT/"):
            paths.append(args.generated / line[len("@OUT/"):])
        else:
            path = Path(line)
            paths.append(path if path.is_absolute() else args.root / path)
    missing = [p for p in paths if not p.is_file()]
    if missing:
        raise SystemExit(f"{len(missing)} assets missing, e.g. {missing[0]}")

    args.out.mkdir(parents=True, exist_ok=True)
    for old in args.out.glob("standard-*.bin"):
        old.unlink()
    entries = bytearray()
    seen = {}
    banks = []
    bank = None
    try:
        for path in paths:
            data = path.read_bytes()
            digest = sha256(data).digest()
            if digest not in seen:
                if bank is None or bank.tell() + len(data) > BANK_LIMIT:
                    if bank:
                        bank.close()
                    banks.append(args.out / f"standard-{len(banks)}.bin")
                    bank = banks[-1].open("wb")
                seen[digest] = struct.pack("<III", len(banks) - 1, bank.tell(), len(data))
                bank.write(data)
            entries.extend(seen[digest])
    finally:
        if bank:
            bank.close()
    (args.out / "standard.idx").write_bytes(struct.pack("<4sI", b"CLN1", len(banks)) + entries)

    for text in TEXTS:
        dest = args.out / "text" / text
        dest.parent.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(args.root / text, dest)

    total = sum(p.stat().st_size for p in banks)
    print(f"{len(paths)} asset slots, {len(seen)} unique payloads, {len(banks)} banks, {total:,} bytes")


if __name__ == "__main__":
    main()
