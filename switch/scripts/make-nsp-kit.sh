#!/usr/bin/env bash
# Assembles the "nsp-kit": everything needed to make an installable CLANNAD NSP on the player's
# own machine with their own console keys. Run after switch/scripts/build.sh (devkitPro's
# elf2nso and npdmtool, Python 3, FFmpeg).
#   nsp-kit/exefs/main, main.npdm   the game (NSO) and its process metadata
#   nsp-kit/control/                control.nacp + icon_<Language>.dat for all 16 languages
#   nsp-kit/romfs-src/              how to build the game data folder: assets.txt (slot order),
#                                   files.txt (files read whole, under text/), tv-ending/ (the
#                                   film build.rs cut), pack_assets.py, REPO and COMMIT of the
#                                   assets to fetch
#   nsp-kit/make-nsp.sh             ./make-nsp.sh /path/to/prod.keys: slim NSP (program only;
#                                   data on the SD card). --full: data in the RomFS.
#   nsp-kit/make-data.sh            the SD card data folder (or --update an existing one)
#   nsp-kit/hacbrewpack             optional; CI builds it from source (HACBREWPACK=path)
# The kit holds no console keys and no original assets: the data is built locally.
# Usage (from the repository root): switch/scripts/make-nsp-kit.sh [OUT]
set -euo pipefail
. "$(dirname "$0")/env.sh"
cd "$SWITCH_DIR/.."
OUT=${1:-$SWITCH_BUILD/nsp-kit}
TID=${TITLE_ID:-01004C414E4E0000}
VERSION=${VERSION:-$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -n1)}
[ -f "$SWITCH_BUILD/clannad-remake.elf" ] || { echo "error: run switch/scripts/build.sh first" >&2; exit 1; }

rm -rf "$OUT" && mkdir -p "$OUT/exefs" "$OUT/control" "$OUT/romfs-src"
elf2nso "$SWITCH_BUILD/clannad-remake.elf" "$OUT/exefs/main"
npdmtool "$SWITCH_DIR/npdm.json" "$OUT/exefs/main.npdm"
python3 "$SWITCH_DIR/scripts/make_nacp.py" --title-id "$TID" --version "$VERSION" \
    --out "$OUT/control/control.nacp"
# 256x256 baseline JPEG without metadata; the same picture for every language slot.
ffmpeg -loglevel error -y -i assets/branding/app-icon.png -map_metadata -1 \
    -vf "scale=256:256,format=yuvj420p" -q:v 2 "$OUT/control/icon.jpg"
for lang in AmericanEnglish BritishEnglish Japanese French German LatinAmericanSpanish Spanish \
    Italian Dutch CanadianFrench Portuguese Russian Korean TraditionalChinese SimplifiedChinese \
    BrazilianPortuguese; do
    cp "$OUT/control/icon.jpg" "$OUT/control/icon_$lang.dat"
done
rm "$OUT/control/icon.jpg"

cp "$SWITCH_BUILD/assets.txt" "$OUT/romfs-src/assets.txt"
cp "$SWITCH_BUILD/files.txt" "$OUT/romfs-src/files.txt"
cp -r "$SWITCH_BUILD/tv-ending" "$OUT/romfs-src/tv-ending"
cp "$SWITCH_DIR/scripts/pack_assets.py" "$OUT/romfs-src/"
echo "${ASSET_REPO:-https://github.com/niceboat0/CLANNAD-remake-Switch.git}" > "$OUT/romfs-src/REPO"
echo "${ASSET_COMMIT:-$(git rev-parse HEAD)}" > "$OUT/romfs-src/COMMIT"
echo "$TID" > "$OUT/TITLE_ID"
cp "$SWITCH_DIR/nsp-kit/make-nsp.sh" "$SWITCH_DIR/nsp-kit/make-data.sh" \
    "$SWITCH_DIR/nsp-kit/README.txt" "$OUT/"
chmod +x "$OUT/make-nsp.sh" "$OUT/make-data.sh"
if [ -n "${HACBREWPACK:-}" ]; then cp "$HACBREWPACK" "$OUT/hacbrewpack"; fi
du -sh "$OUT" "$OUT/exefs" "$OUT/romfs-src"
