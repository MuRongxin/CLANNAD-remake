#!/usr/bin/env bash
# Packs the game data the Switch build reads on demand into one folder:
#   standard.idx + standard-N.bin  every asset slot, in the order build.rs assigned (banks of at
#                                  most 512 MiB, so they also fit a FAT32 SD card)
#   text/assets/...                the large story/direction JSON parsed at start-up
# Usage (from the repository root, after switch/scripts/build.sh): switch/scripts/make-romfs.sh [OUT]
#   OUT  default switch/build/romfs. Use it as the NSP's RomFS (make-nsp.sh), or copy its
#        contents to sdmc:/switch/clannad-remake/data/ for the .nro.
# The folder holds the original CLANNAD assets: keep it for your own console, never share it.
set -euo pipefail
. "$(dirname "$0")/env.sh"
cd "$SWITCH_DIR/.."
OUT=${1:-$SWITCH_BUILD/romfs}
[ -f "$SWITCH_BUILD/assets.txt" ] || { echo "error: run switch/scripts/build.sh first" >&2; exit 1; }
python3 "$SWITCH_DIR/scripts/pack_assets.py" --root . --list "$SWITCH_BUILD/assets.txt" \
    --generated "$SWITCH_BUILD" --out "$OUT"
du -sh "$OUT"
