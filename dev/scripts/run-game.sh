#!/usr/bin/env bash
# cyrus with a virtual display and software Vulkan, as a background container (no preview;
# the browser build behind "cyrus-web" is the visual one). This exists for the control port
# (127.0.0.1:7117) that the MCP server, smoke tests and compare.sh use for real rendering.
# Builds locally, runs the binary inside dev/docker/dev (the container has the runtime libs).
set -euo pipefail
cd "$(dirname "$0")/../.."
source dev/scripts/dev-paths.sh
viewport=()
if [ "${1:-}" = --fixture ]; then
    fixture=${2:?--fixture requires a matched JSON fixture}
    mapfile -t launch < <(node dev/scripts/matched-capture.mjs "$fixture" unused --launch-args)
    [ "${#launch[@]}" -gt 0 ] || exit 1
    mapfile -t viewport < <(node -e 'console.log(JSON.parse(require("fs").readFileSync(process.argv[1], "utf8")).viewport.join("\n"))' "$fixture")
    shift 2
    set -- "${launch[@]}" "$@"
fi
export CYRUS_NATIVE_EXECUTABLE="$(realpath -m "${CYRUS_NATIVE_EXECUTABLE:-$CYRUS_DEV_DIR/build-tools/native/cyrus}")"
bash dev/scripts/build-native.sh
capture_root="$CYRUS_DEV_DIR/captures"
mkdir -p "$capture_root"
# Always build: the layer cache makes it quick, and a changed Dockerfile is never missed.
docker build -q -t cyrus-dev:dev dev/docker/dev >/dev/null
docker rm -f cyrus-dev >/dev/null 2>&1 || true
install=$(readlink -f "${REDGUARD_DIR:-redguard}")
startup_mount=()
if [ -d "$install/../DOSBOX" ]; then
    startup_mount=(-v "$install/../DOSBOX:/DOSBOX:ro")
fi
media_mount=()
for name in game.gog game.ins; do
    if [ -f "$install/../$name" ]; then
        media_mount+=(-v "$install/../$name:/$name:ro")
    fi
done
config_mount=()
config_dir=/repo/game-config
if [ -n "${CYRUS_CONFIG_DIR:-}" ]; then
    host_config=$(realpath -m "$CYRUS_CONFIG_DIR")
    mkdir -p "$host_config"
    config_mount=(-v "$host_config:/cyrus-config")
    config_dir=/cyrus-config
fi
docker run -d --rm --name cyrus-dev -p 127.0.0.1:7117:7117 \
    "${startup_mount[@]}" "${media_mount[@]}" "${config_mount[@]}" -v "$capture_root:$capture_root" -v "$CYRUS_NATIVE_EXECUTABLE:/app/cyrus:ro" -v "$PWD:/repo" -v "$install:/game:ro" -w /repo -e "CYRUS_CONFIG_DIR=$config_dir" -e BEVY_ASSET_ROOT=/repo -e REDGUARD_DIR=/game -e CYRUS_CONTROL_ADDR=0.0.0.0:7117 \
    cyrus-dev:dev /app/cyrus "$@" >/dev/null
echo "cyrus-dev running; control port 127.0.0.1:7117; logs: docker logs -f cyrus-dev; stop: docker rm -f cyrus-dev"
if [ "${#viewport[@]}" -eq 2 ]; then
    for _ in {1..60}; do
        if docker exec -e DISPLAY=:1 cyrus-dev xdotool search --name '^cyrus$' windowsize "${viewport[@]}" 2>/dev/null; then
            exit 0
        fi
        sleep 1
    done
    echo 'capture window did not appear' >&2
    exit 1
fi
