#!/usr/bin/env bash
# Makes CLANNAD.nsp, an installable standalone title (game + all standard assets in its RomFS),
# with YOUR OWN console keys. Run on Linux or WSL with git, Python 3 and ~15 GB free.
#
#   ./make-nsp.sh /path/to/prod.keys [ASSETS_ROOT]
#
#   prod.keys    dumped from your own Switch with Lockpick_RCM. Never share it.
#   ASSETS_ROOT  optional: an existing checkout of the game repository at the same commit
#                (the folder that contains assets/). Without it, only the needed asset files
#                are fetched (sparse, depth 1) from the repository named in romfs-src/REPO at
#                romfs-src/COMMIT into work/src (about 5.5 GB).
# Environment: HACBREWPACK=path (default ./hacbrewpack or hacbrewpack on PATH), WORK=dir.
# The NSP contains the original CLANNAD assets: for your own console only, never distribute it.
set -euo pipefail
KIT=$(cd "$(dirname "$0")" && pwd)
KEYS=${1:?usage: ./make-nsp.sh /path/to/prod.keys [ASSETS_ROOT]}
[ -f "$KEYS" ] || { echo "error: $KEYS not found" >&2; exit 1; }
KEYS=$(cd "$(dirname "$KEYS")" && pwd)/$(basename "$KEYS")
ROOT=${2:-}
WORK=${WORK:-$KIT/work}
TID=$(cat "$KIT/TITLE_ID")
HBP=${HACBREWPACK:-}
if [ -z "$HBP" ]; then
    if [ -x "$KIT/hacbrewpack" ]; then HBP=$KIT/hacbrewpack; else HBP=$(command -v hacbrewpack || true); fi
fi
[ -n "$HBP" ] || { echo "error: hacbrewpack not found (set HACBREWPACK=...)" >&2; exit 1; }
command -v python3 >/dev/null || { echo "error: python3 is required" >&2; exit 1; }
mkdir -p "$WORK"

if [ -z "$ROOT" ]; then
    command -v git >/dev/null || { echo "error: git is required to fetch the assets" >&2; exit 1; }
    ROOT=$WORK/src
    REPO=$(cat "$KIT/romfs-src/REPO")
    COMMIT=$(cat "$KIT/romfs-src/COMMIT")
    if [ "$(git -C "$ROOT" rev-parse HEAD 2>/dev/null || true)" != "$COMMIT" ]; then
        echo "==> fetching assets of $COMMIT from $REPO"
        rm -rf "$ROOT"
        git init -q "$ROOT"
        git -C "$ROOT" remote add origin "$REPO"
        git -C "$ROOT" sparse-checkout set --no-cone \
            '/assets/' '!/assets/direction/opening-*-v5.json' '!/assets/story/opening-*-v5.json'
        git -C "$ROOT" fetch --depth 1 --filter=blob:none origin "$COMMIT"
        git -C "$ROOT" checkout -q FETCH_HEAD
    fi
fi
[ -d "$ROOT/assets" ] || { echo "error: $ROOT has no assets/ folder" >&2; exit 1; }

echo "==> building the RomFS"
python3 "$KIT/romfs-src/pack_assets.py" --root "$ROOT" --list "$KIT/romfs-src/assets.txt" \
    --generated "$KIT/romfs-src" --out "$WORK/romfs"

echo "==> packing the NSP"
cd "$WORK"
rm -rf nca tmp out bak
"$HBP" -k "$KEYS" --titleid "$(echo "$TID" | tr 'A-F' 'a-f')" --nologo \
    --exefsdir "$KIT/exefs" --controldir "$KIT/control" --romfsdir "$WORK/romfs" \
    --nspdir out --tempdir tmp --ncadir nca --backupdir bak
NSP=$(ls out/*.nsp | head -n1)
mv "$NSP" "$KIT/CLANNAD.nsp"
rm -rf nca tmp bak out
echo "==> $KIT/CLANNAD.nsp ($(du -h "$KIT/CLANNAD.nsp" | cut -f1))"
echo "    Install it with DBI (or another installer) on your own console only."
