#!/usr/bin/env bash
# Local convenience: builds the nsp-kit from this checkout and runs it with this checkout's
# assets. Usage (from the repository root, after switch/scripts/build.sh):
#   switch/scripts/make-nsp.sh PROD_KEYS [HACBREWPACK]
#   PROD_KEYS    your own console's prod.keys (dumped with Lockpick_RCM). Never commit or share it.
#   HACBREWPACK  the hacbrewpack binary (https://github.com/rlaphoenix/hacBrewPack); default: on PATH.
# The result is switch/build/nsp-kit/CLANNAD.nsp. It contains the original CLANNAD assets: for
# your own console only.
set -euo pipefail
. "$(dirname "$0")/env.sh"
KEYS=${1:?usage: make-nsp.sh PROD_KEYS [HACBREWPACK]}
if [ -n "${2:-}" ]; then export HACBREWPACK=$(realpath "$2"); fi
"$SWITCH_DIR/scripts/make-nsp-kit.sh" "$SWITCH_BUILD/nsp-kit"
"$SWITCH_BUILD/nsp-kit/make-nsp.sh" "$KEYS" "$(cd "$SWITCH_DIR/.." && pwd)"
