#!/usr/bin/env bash
# Packs switch/build/clannad-remake.elf (and, optionally, the data folder as RomFS) into an
# installable NSP with its own HOME-menu icon and full application memory.
# Usage: switch/scripts/make-nsp.sh PROD_KEYS [ROMFS_DIR] [HACBREWPACK]
#   PROD_KEYS    your own console's prod.keys (dumped with Lockpick_RCM). Never commit or share it.
#   ROMFS_DIR    make-romfs.sh's output (default switch/build/romfs if present). Without it the NSP
#                reads its data from sdmc:/switch/clannad-remake/data/.
#   HACBREWPACK  the hacbrewpack binary (https://github.com/rlaphoenix/hacBrewPack); default: on PATH.
# An NSP with RomFS contains the original CLANNAD assets: for your own console only.
# Adapted from MakrSas/horizon-switch (MIT).
set -euo pipefail
. "$(dirname "$0")/env.sh"
KEYS=${1:?usage: make-nsp.sh PROD_KEYS [ROMFS_DIR] [HACBREWPACK]}
ROMFS=${2:-}
if [ -z "$ROMFS" ] && [ -f "$SWITCH_BUILD/romfs/standard.idx" ]; then ROMFS=$SWITCH_BUILD/romfs; fi
HBP=${3:-hacbrewpack}
case $HBP in */*) HBP=$(realpath "$HBP") ;; esac
KEYS=$(realpath "$KEYS")
# Homebrew title ID (01xxxxxxxxxx0000 range); also in switch/npdm.json.
TID=01004C414E4E0000
VERSION=${VERSION:-$(sed -n 's/^version = "\(.*\)"/\1/p' "$SWITCH_DIR/../Cargo.toml" | head -n1)}
W=$SWITCH_BUILD/nsp
rm -rf "$W" && mkdir -p "$W/exefs" "$W/control"
elf2nso "$SWITCH_BUILD/clannad-remake.elf" "$W/exefs/main"
npdmtool "$SWITCH_DIR/npdm.json" "$W/exefs/main.npdm"
nacptool --create "CLANNAD" "Murongxin (Switch port)" "$VERSION" "$W/control/control.nacp" --titleid=$TID
cp "$SWITCH_BUILD/icon.jpg" "$W/control/icon_AmericanEnglish.dat"
if [ -n "$ROMFS" ]; then
    ROMFS_ARGS=(--romfsdir "$(realpath "$ROMFS")")
else
    ROMFS_ARGS=(--noromfs)
fi
(cd "$W" && "$HBP" -k "$KEYS" --titleid $TID --nologo "${ROMFS_ARGS[@]}" \
    --exefsdir exefs --controldir control --nspdir out --tempdir tmp --ncadir nca --backupdir bak)
cp "$W/out/$TID.nsp" "$SWITCH_BUILD/CLANNAD.nsp"
echo "built $SWITCH_BUILD/CLANNAD.nsp"
