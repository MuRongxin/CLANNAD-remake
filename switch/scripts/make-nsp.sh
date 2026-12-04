#!/usr/bin/env bash
# Local convenience: builds the nsp-kit from this checkout and runs its make-nsp.sh.
# Usage (from the repository root, after switch/scripts/build.sh):
#   switch/scripts/make-nsp.sh [--full | --diag | other nsp-kit options] PROD_KEYS
#   PROD_KEYS    your own console's prod.keys (dumped with Lockpick_RCM). Never commit or share it.
#   HACBREWPACK=path  the hacbrewpack binary (https://github.com/rlaphoenix/hacBrewPack); default: on PATH.
# Default: the slim switch/build/nsp-kit/CLANNAD.nsp (program only; game data from
# sdmc:/switch/clannad-remake/data/, see switch/scripts/make-romfs.sh). --full: CLANNAD-full.nsp
# with this checkout's assets in its RomFS (for your own console only). --diag: the launch
# diagnostics in switch/build/nsp-kit/diag-nsp/. See switch/nsp-kit/make-nsp.sh --help.
set -euo pipefail
. "$(dirname "$0")/env.sh"
"$SWITCH_DIR/scripts/make-nsp-kit.sh" "$SWITCH_BUILD/nsp-kit"
FULL=
for arg in "$@"; do [ "$arg" = "--full" ] && FULL=1; done
if [ -n "$FULL" ]; then
    "$SWITCH_BUILD/nsp-kit/make-nsp.sh" "$@" "$(cd "$SWITCH_DIR/.." && pwd)"
else
    "$SWITCH_BUILD/nsp-kit/make-nsp.sh" "$@"
fi
