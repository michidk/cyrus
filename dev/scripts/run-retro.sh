#!/usr/bin/env bash
# Original game under DOSBox-X behind the VibePod preview "cyrus-retro".
# Uses the extracted GOG app in local developer storage (see docs/SETUP.md).
set -euo pipefail
cd "$(dirname "$0")/../.."
source dev/scripts/dev-paths.sh
if [ "${1:-}" = --fixture ]; then
    exec node dev/scripts/matched-capture.mjs "${2:?fixture required}" "${3:?capture label required}" --original-only
fi
src="$CYRUS_DEV_DIR/gog/extracted/app"
run="$CYRUS_DEV_DIR/retro-run"
[ -d "$src/Redguard" ] || { echo "extract the GOG installer to $src first" >&2; exit 1; }
if [ ! -d "$run/Redguard" ]; then
    rsync -a --exclude DOSBOX --exclude __support --exclude webcache.zip --exclude Manual.pdf --exclude '*.dll' "$src/" "$run/"
    cp "$src/DOSBOX/glide2x_emu.ovl" "$run/Redguard/glide2x.ovl"
fi
python3 dev/scripts/prepare-original-definitions.py "$src/Redguard" "$run/Redguard"
# RETRO_PRISTINE=1: the install's own SYSTEM.INI and an empty SAVEGAME, so the original starts
# as a player sees it (title, book menu, Introduction). The default copy keeps the debug settings.
pristine=()
if [ "${RETRO_PRISTINE:-}" = 1 ]; then
    mkdir -p "$CYRUS_DEV_DIR/retro-pristine/SAVEGAME"
    [ -f "$CYRUS_DEV_DIR/retro-pristine/SYSTEM.INI" ] || cp "$src/Redguard/SYSTEM.INI" "$CYRUS_DEV_DIR/retro-pristine/SYSTEM.INI"
    pristine=(-v "$CYRUS_DEV_DIR/retro-pristine/SYSTEM.INI:/game/Redguard/SYSTEM.INI"
        -v "$CYRUS_DEV_DIR/retro-pristine/SAVEGAME:/game/Redguard/SAVEGAME")
fi
image=$(dev/scripts/ensure-retro-runtime.sh)
docker rm -f cyrus-retro >/dev/null 2>&1 || true
# The run copy may link fxart, sound, maps and ENGLISH.RTX into ../../gog/...; mounting the read-only GOG directory
# at /gog makes those links resolve inside the container (without it the game stalls on a black screen).
vibepod-preview run -port 36080 -title "Redguard (original, DOSBox-X)" cyrus-retro -- \
    docker run --rm --name cyrus-retro -p 127.0.0.1:36080:6080 -v "$run:/game" -v "$CYRUS_DEV_DIR/gog:/gog:ro" -v "$src/game.gog:/game/game.gog:ro" "${pristine[@]}" "$image"
