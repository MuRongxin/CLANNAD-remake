"""Build the game's lossless 1080p H.264 ending video and gapless soundtrack from two MP4s."""
import hashlib
import json
from pathlib import Path
import struct
import subprocess
import sys
import tempfile

SOURCE = Path(__file__).resolve().parents[1] / "assets/cinematics/tv-ending"
PARTS = [SOURCE / f"After-Story-11m33s-16m17s-part{i}.mp4" for i in (1, 2)]
DURATION = 284
FPS_NUM, FPS_DEN = 24000, 1001


OGG_SERIAL = 0x434C414E  # "CLAN"; libvorbis picks a random stream serial each run.
_Ogg_CRC_TABLE = []


def _ogg_crc_table():
    if not _Ogg_CRC_TABLE:
        for value in range(256):
            entry = value << 24
            for _ in range(8):
                if entry & 0x80000000:
                    entry = ((entry << 1) ^ 0x04C11DB7) & 0xFFFFFFFF
                else:
                    entry = (entry << 1) & 0xFFFFFFFF
            _Ogg_CRC_TABLE.append(entry)
    return _Ogg_CRC_TABLE


def _ogg_crc(page):
    table = _ogg_crc_table()
    checksum = 0
    for byte in page:
        checksum = ((checksum << 8) & 0xFFFFFFFF) ^ table[((checksum >> 24) & 0xFF) ^ byte]
    return checksum


def pin_ogg_serial(path):
    """Give every Ogg page a fixed serial and refreshed CRC so builds are reproducible."""
    data = bytearray(path.read_bytes())
    position = 0
    pages = 0
    while position < len(data):
        if data[position:position + 4] != b"OggS":
            raise ValueError(f"Invalid Ogg page at byte {position}")
        segments = data[position + 26]
        size = 27 + segments + sum(data[position + 27:position + 27 + segments])
        page = data[position:position + size]
        page[14:18] = struct.pack("<I", OGG_SERIAL)
        page[22:26] = b"\0\0\0\0"
        page[22:26] = struct.pack("<I", _ogg_crc(page))
        data[position:position + size] = page
        position += size
        pages += 1
    if pages == 0:
        raise ValueError(f"No Ogg pages in {path}")
    path.write_bytes(data)


def run(*args, **kwargs):
    return subprocess.run([str(arg) for arg in args], check=True, **kwargs)


def ffmpeg(*args, **kwargs):
    return run("ffmpeg", "-nostdin", "-v", "error", *args, **kwargs)


def soundtrack(stage):
    # A standalone MP4 needs AAC preroll at the cut. Keep overlapping encoded
    # packets just once and use one continuous decoder to preserve the audio seam.
    packet_lists = []
    for part in PARTS:
        probe = run("ffprobe", "-v", "error", "-select_streams", "a:0", "-show_packets",
                    "-show_data_hash", "sha256", "-show_entries", "packet=data_hash,side_data_list",
                    "-of", "json", part, capture_output=True)
        packet_lists.append(json.loads(probe.stdout)["packets"])
    first, second = packet_lists
    tail = [p["data_hash"] for p in first[-16:]]
    head = [p["data_hash"] for p in second[:16]]
    overlap = max((n for n in range(1, 17) if tail[-n:] == head[:n]), default=0)
    priming = next(item["skip_samples"] for item in first[0]["side_data_list"]
                   if item["side_data_type"] == "Skip Samples")
    aac = stage / "joined.aac"
    with aac.open("wb") as output:
        for part, count in [(PARTS[0], len(first) - overlap), (PARTS[1], len(second))]:
            ffmpeg("-ignore_editlist", 1, "-i", part, "-map", "0:a:0", "-c:a", "copy",
                   "-frames:a", count, "-f", "adts", "-", stdout=output)
    ffmpeg("-i", aac, "-af", f"atrim=start_sample={priming}:end_sample={priming + DURATION * 48000}",
           "-ac", 2, "-ar", 48000, "-c:a", "libvorbis", "-q:a", 6, stage / "soundtrack.ogg")
    pin_ogg_serial(stage / "soundtrack.ogg")


def video(stage):
    concat_list = stage / "parts.txt"
    lines = []
    for part in PARTS:
        escaped = part.resolve().as_posix().replace("'", "'\\''")
        lines.append(f"file '{escaped}'")
    concat_list.write_text("\n".join(lines) + "\n", encoding="utf-8")
    output = stage / "video.mp4"
    # Stream-copy the original 1080p H.264 video packets without re-encoding.
    ffmpeg(
        "-f", "concat", "-safe", "0", "-i", concat_list,
        "-map", "0:v:0", "-an",
        "-c:v", "copy",
        "-fflags", "+bitexact", "-map_metadata", "-1",
        "-movflags", "+faststart",
        output,
    )
    probe = run(
        "ffprobe", "-v", "error", "-select_streams", "v:0", "-count_packets",
        "-show_entries", "stream=codec_name,width,height,nb_read_packets",
        "-of", "json", output, capture_output=True,
    )
    streams = json.loads(probe.stdout)["streams"]
    if len(streams) != 1:
        raise ValueError(f"Expected 1 video stream, got {len(streams)}")
    stream = streams[0]
    count = int(stream["nb_read_packets"])
    if stream["codec_name"] != "h264" or (stream["width"], stream["height"]) != (1920, 1080):
        raise ValueError(f"Unexpected TV ending stream format: {stream}")
    if abs(count - DURATION * FPS_NUM / FPS_DEN) > 1:
        raise ValueError(f"Unexpected TV ending frame count: {count}")
    return output


def main():
    dest = Path(sys.argv[1])
    dest.mkdir(parents=True, exist_ok=True)
    signature = hashlib.sha256(Path(__file__).read_bytes())
    for part in PARTS:
        with part.open("rb") as source:
            for block in iter(lambda: source.read(1024 * 1024), b""):
                signature.update(block)
    stamp = dest / "complete.json"
    if stamp.is_file():
        record = json.loads(stamp.read_text())
        if record["hash"] == signature.hexdigest() and all(
            (dest / name).is_file() and (dest / name).stat().st_size == size
            for name, size in record["files"].items()
        ):
            return
    with tempfile.TemporaryDirectory(dir=dest) as tmp:
        stage = Path(tmp)
        mp4 = video(stage)
        soundtrack(stage)
        files = [mp4, stage / "soundtrack.ogg"]
        record = {"hash": signature.hexdigest(), "files": {p.name: p.stat().st_size for p in files}}
        for path in files:
            path.replace(dest / path.name)
        for old in list(dest.glob("frames-*.mjpg")) + [dest / "sizes.le32"]:
            if old.exists() and old.name not in record["files"]:
                old.unlink()
        (stage / "complete.json").write_text(json.dumps(record))
        (stage / "complete.json").replace(stamp)


if __name__ == "__main__":
    main()
