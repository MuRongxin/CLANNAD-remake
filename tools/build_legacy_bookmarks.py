"""Generate numeric instruction offsets only, for the Chinese Steam scene pack."""
import json
import re
import struct
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
INDEX = ROOT / "assets/legacy"
CALL = bytes.fromhex("08020a000000540000003000000000000000000000000000000000")


def word(data, offset):
    return struct.unpack_from("<I", data, offset)[0]


def return_addresses():
    """Index only exact FARCALL sites. A scene may have several different callers."""
    steps = json.loads((ROOT / "assets/direction/opening.json").read_text(encoding="utf-8"))["steps"]
    calls = {}
    code = {}
    for cursor, step in enumerate(steps, 1):
        if step["kind"] != "call" or step.get("target") is None or "scene_file" not in step:
            continue
        caller = Path(step["source"]["file"]).stem
        line = step["source"]["line"]
        if caller not in code:
            data = (ROOT / "reference/original/scripts/compiled" / (caller + ".dat")).read_bytes()
            start = word(data, 4)
            code[caller] = data[start:start + word(data, 8)]
        prefix = b"\x01" + struct.pack("<I", line) + bytes.fromhex("08020a000000050000000214000000")
        # The string table index varies. Validate the call signature, including
        # its optional label, and resume immediately before the result is popped.
        label = step.get("entry", 0)
        suffixes = [
            bytes.fromhex("020a000000") + struct.pack("<I", label)
            + bytes.fromhex("3001000000020000000a00000014000000000000000a000000")
        ]
        if label == 0:
            suffixes.append(bytes.fromhex("30000000000100000014000000000000000a000000"))
        signature = b"|".join(map(re.escape, suffixes))
        pattern = re.escape(prefix) + b".{4}(?:" + signature + b")(?=\x03\x0a\x00\x00\x00)"
        matches = list(re.finditer(pattern, code[caller], re.DOTALL))
        if len(matches) != 1:
            raise ValueError(f"Unverified FARCALL at {caller}:{line}")
        calls[cursor] = [caller, line, matches[0].end(), step["scene_file"]]
    (INDEX / "returns.json").write_text(json.dumps(calls, indent=1) + "\n", encoding="utf-8")
    print(len(calls), "return addresses")


def main():
    scenes = json.loads((INDEX / "node-index.json").read_text(encoding="utf-8"))["scenes"]
    result = bytearray()
    mapped = 0
    for scene, lines in sorted(scenes.items()):
        data = (ROOT / "reference/original/scripts/compiled" / (scene + ".dat")).read_bytes()
        start = word(data, 4)
        code = data[start:start + word(data, 8)]
        addresses = {}
        for match in re.finditer(re.escape(CALL), code):
            pos = match.start()
            if pos >= 5 and code[pos - 5] == 1:
                line = word(code, pos - 4)
                addresses[line] = 0 if line in addresses else match.end()
        # The reader checks each key before using an offset. Never guess on a tie.
        for line in sorted(lines):
            ip = addresses.get(int(line), 0)
            result.extend(struct.pack("<HHI", int(scene[4:]), int(line), ip))
            mapped += bool(ip)
    print(mapped, "of", len(result) // 8, "bookmarks")
    (INDEX / "bookmarks.bin").write_bytes(result)
    return_addresses()


if __name__ == "__main__":
    main()
