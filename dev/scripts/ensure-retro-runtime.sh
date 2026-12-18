#!/usr/bin/env bash
# Recover the standard original-game rig from a host-retained, source-keyed image.
set -euo pipefail
repo=$(cd "$(dirname "$0")/../.." && pwd)
source "$repo/dev/scripts/dev-paths.sh"
# Explicit retained runtimes use the same override as run-retro.sh. Keep their
# archive in place; --retain writes Docker save format and must not replace a
# supplied compressed archive or manufacture a source-keyed alias.
if [[ -n "${CYRUS_RETRO_IMAGE:-}" || -n "${CYRUS_RETRO_IMAGE_ARCHIVE:-}" ]]; then
    if [[ -z "${CYRUS_RETRO_IMAGE:-}" || -z "${CYRUS_RETRO_IMAGE_ARCHIVE:-}" ]]; then
        echo 'explicit retro recovery requires both CYRUS_RETRO_IMAGE and CYRUS_RETRO_IMAGE_ARCHIVE' >&2
        exit 2
    fi
    "$repo/dev/scripts/ensure-runtime-image.sh" "$CYRUS_RETRO_IMAGE" "$CYRUS_RETRO_IMAGE_ARCHIVE" >&2
    printf '%s\n' "$CYRUS_RETRO_IMAGE"
    exit 0
fi
fingerprint=$(cat "$repo/dev/docker/retro/Dockerfile" "$repo/dev/docker/retro/entrypoint.sh" \
    "$repo/dev/docker/retro/dosbox-x.conf" | sha256sum | cut -d' ' -f1)
image="cyrus-retro:$fingerprint"
cache="$CYRUS_DEV_DIR/build-tools"
archive="$cache/cyrus-retro-$fingerprint.tar"
mkdir -p "$cache"
exec 7>"$archive.build.lock"
flock 7
# Headless observation needs neither browser serving nor the GPU driver stack.
# Project installed binaries and their retained ELF dependencies into a separate
# source-bound archive. The normal browser runtime remains the default.
if [[ "${CYRUS_RETRO_HEADLESS:-0}" == 1 ]]; then
    minimal="$archive.headless.tar"
    image=$(python3 "$repo/dev/scripts/prepare-retro-minimal.py" "$archive" "$minimal" "$image")
    budget="${CYRUS_RETRO_LAYER_BYTES:-8388608}"
    layered="$minimal.layered-$budget.tar"
    image=$(python3 "$repo/dev/scripts/layer-runtime-archive.py" "$minimal" "$layered" "$image" --layer-bytes "$budget")
    "$repo/dev/scripts/ensure-runtime-image.sh" "$image" "$layered" >&2
    printf '%s\n' "$image"
    exit 0
fi
# Opt-in smaller unpack transactions reuse the retained source archive. This
# never replaces that archive or silently substitutes a separately built image.
if [[ -n "${CYRUS_RETRO_LAYER_BYTES:-}" ]]; then
    layered="$archive.layered-$CYRUS_RETRO_LAYER_BYTES.tar"
    image=$(python3 "$repo/dev/scripts/layer-runtime-archive.py" \
        "$archive" "$layered" "$image" --layer-bytes "$CYRUS_RETRO_LAYER_BYTES")
    "$repo/dev/scripts/ensure-runtime-image.sh" "$image" "$layered" >&2
    printf '%s\n' "$image"
    exit 0
fi
if ! docker image inspect "$image" >/dev/null 2>&1; then
    if [[ -s "$archive" ]]; then
        "$repo/dev/scripts/ensure-runtime-image.sh" "$image" "$archive" >&2
    else
        # BuildKit state may disappear with the daemon. Keep source-build
        # admission and its output on the host, just as archive restoration does.
        build_log="$archive.build.log"
        build_state="$archive.build-state.json"
        daemon=$(docker info --format '{{.ID}}')
        record_build() {
            python3 - "$build_state" "$image" "$daemon" "$1" "${2:-0}" <<'PYTHON'
import datetime
import json
import os
import sys
import tempfile

path, image, daemon, status, code = sys.argv[1:]
state = dict(time=datetime.datetime.now(datetime.timezone.utc).isoformat(),
             image=image, daemon=daemon, status=status, exit_code=int(code))
fd, temporary = tempfile.mkstemp(dir=os.path.dirname(path), prefix='.build-state-')
with os.fdopen(fd, 'w') as output:
    json.dump(state, output)
    output.write('\n')
    output.flush()
    os.fsync(output.fileno())
os.replace(temporary, path)
directory = os.open(os.path.dirname(path), os.O_RDONLY | os.O_DIRECTORY)
try:
    os.fsync(directory)
finally:
    os.close(directory)
PYTHON
        }
        record_build running
        if docker build -t "$image" "$repo/dev/docker/retro" 2>&1 | tee -a "$build_log" >&2; then
            record_build succeeded
        else
            code=$?
            record_build failed "$code"
            echo "retro runtime build failed; host diagnostics: $build_log" >&2
            exit "$code"
        fi
    fi
fi
"$repo/dev/scripts/ensure-runtime-image.sh" --retain "$image" "$archive" >&2
printf '%s\n' "$image"
