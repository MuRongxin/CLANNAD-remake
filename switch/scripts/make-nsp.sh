#!/usr/bin/env bash
# Local convenience: builds the nsp-kit from this checkout and runs it.
# Usage (from the repository root, after switch/scripts/build.sh):
#   switch/scripts/make-nsp.sh [--full] PROD_KEYS [HACBREWPACK]
#   PROD_KEYS    your own console's prod.keys (dumped with Lockpick_RCM). Never commit or share it.
#   HACBREWPACK  the hacbrewpack binary (https://github.com/rlaphoenix/hacBrewPack); default: on PATH.
# Default: the slim switch/build/nsp-kit/CLANNAD.nsp (program only; game data from
# sdmc:/switch/clannad-remake/data/, see switch/scripts/make-romfs.sh). --full: CLANNAD-full.nsp
# with this checkout's assets in its RomFS (for your own console only).
set -euo pipefail
. "$(dirname "$0")/env.sh"
FULL=()
if [ "${1:-}" = "--full" ]; then FULL=(--full); shift; fi
KEYS=${1:?usage: make-nsp.sh [--full] PROD_KEYS [HACBREWPACK]}
if [ -n "${2:-}" ]; then export HACBREWPACK=$(realpath "$2"); fi
"$SWITCH_DIR/scripts/make-nsp-kit.sh" "$SWITCH_BUILD/nsp-kit"
if [ ${#FULL[@]} -gt 0 ]; then
    "$SWITCH_BUILD/nsp-kit/make-nsp.sh" --full "$KEYS" "$(cd "$SWITCH_DIR/.." && pwd)"
else
    "$SWITCH_BUILD/nsp-kit/make-nsp.sh" "$KEYS"
fi
