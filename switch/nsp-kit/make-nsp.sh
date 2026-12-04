#!/usr/bin/env bash
# Makes an installable CLANNAD NSP with YOUR OWN console keys. Linux or WSL.
#
#   ./make-nsp.sh /path/to/prod.keys
#       Slim NSP (default): CLANNAD.nsp holds only the program (no RomFS, well under 100 MB).
#       The game data stays on the SD card in sdmc:/switch/clannad-remake/data/ (make one with
#       ./make-data.sh). Updating the game = reinstall only this small NSP; the data stays.
#       Needs no assets and no git.
#
#   ./make-nsp.sh --full /path/to/prod.keys [ASSETS_ROOT]
#       Full NSP: CLANNAD-full.nsp with all game data in its RomFS (about 5 GB; git, Python 3,
#       ~15 GB free). Without ASSETS_ROOT the needed asset files are fetched like make-data.sh.
#
#   prod.keys    dumped from your own Switch with Lockpick_RCM. Never share it.
# Both use the same title ID, so either installs over the other; saves are kept. With both a
# RomFS and an SD data folder, the game uses the RomFS.
# Environment: HACBREWPACK=path (default ./hacbrewpack or hacbrewpack on PATH), WORK=dir.
set -euo pipefail
KIT=$(cd "$(dirname "$0")" && pwd)
FULL=
ARGS=()
for arg in "$@"; do
    case "$arg" in
        --full) FULL=1 ;;
        --slim) FULL= ;;
        -h|--help) sed -n '2,20p' "$0"; exit 0 ;;
        *) ARGS+=("$arg") ;;
    esac
done
KEYS=${ARGS[0]:-}
[ -n "$KEYS" ] || { echo "usage: ./make-nsp.sh [--full] /path/to/prod.keys [ASSETS_ROOT]" >&2; exit 1; }
[ -f "$KEYS" ] || { echo "error: $KEYS not found" >&2; exit 1; }
KEYS=$(cd "$(dirname "$KEYS")" && pwd)/$(basename "$KEYS")
ROOT=${ARGS[1]:-}
WORK=${WORK:-$KIT/work}
export WORK
TID=$(cat "$KIT/TITLE_ID")
HBP=${HACBREWPACK:-}
if [ -z "$HBP" ]; then
    if [ -x "$KIT/hacbrewpack" ]; then HBP=$KIT/hacbrewpack; else HBP=$(command -v hacbrewpack || true); fi
fi
[ -n "$HBP" ] || { echo "error: hacbrewpack not found (set HACBREWPACK=...)" >&2; exit 1; }
mkdir -p "$WORK"

if [ -n "$FULL" ]; then
    ASSETS=()
    if [ -n "$ROOT" ]; then ASSETS=(--assets "$ROOT"); fi
    "$KIT/make-data.sh" --out "$WORK/romfs" ${ASSETS[@]+"${ASSETS[@]}"}
    ROMFS=(--romfsdir "$WORK/romfs")
    NAME=CLANNAD-full.nsp
else
    # hacBrewPack's --noromfs: the program NCA gets no RomFS section (main.c / nca.c).
    ROMFS=(--noromfs)
    NAME=CLANNAD.nsp
fi

echo "==> packing $NAME"
cd "$WORK"
rm -rf nca tmp out bak
"$HBP" -k "$KEYS" --titleid "$(echo "$TID" | tr 'A-F' 'a-f')" --nologo \
    --exefsdir "$KIT/exefs" --controldir "$KIT/control" "${ROMFS[@]}" \
    --nspdir out --tempdir tmp --ncadir nca --backupdir bak
NSP=$(ls out/*.nsp | head -n1)
mv "$NSP" "$KIT/$NAME"
rm -rf nca tmp bak out
echo "==> $KIT/$NAME ($(du -h "$KIT/$NAME" | cut -f1))"
if [ -n "$FULL" ]; then
    echo "    Standalone: needs no data folder on the SD card."
else
    echo "    Needs the game data in sdmc:/switch/clannad-remake/data/ (./make-data.sh)."
fi
echo "    Install it with DBI (or another installer) on your own console only."
