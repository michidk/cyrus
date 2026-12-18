# bash -euo pipefail, with the rootless toolchain from `just toolchain` when cargo is not on PATH
set shell := ["dev/scripts/toolchain.sh", "-c"]

default:
    @just --list

# once per clone: the publish-check pre-commit hook, local agent config (.claude/, .codex/) and cargo-hauler
setup:
    git config core.hooksPath dev/hooks
    mkdir -p .claude .codex
    ln -sfn ../.agents/skills .claude/skills
    printf '{\n  "enabledMcpjsonServers": ["cyrus"]\n}\n' > .claude/settings.json
    printf '# Loaded only for a trusted project.\n[mcp_servers.cyrus]\ncommand = "dev/scripts/mcp.sh"\nenv = { CYRUS_CONTROL_ADDR = "127.0.0.1:7117" }\n' > .codex/config.toml
    dev/scripts/setup-hauler.sh

# rootless Rust toolchain, wasm target, wasm-bindgen and Bevy's Linux libraries in local developer storage (no sudo)
toolchain:
    dev/scripts/toolchain.sh install

# publish-check, generated map, fmt, clippy, tests
gates:
    dev/scripts/gates.sh

# Fast repository checks that do not compile the workspace.
check:
    dev/scripts/gates.sh check

# Focused tests and clippy for one crate suffix, for example `just verify game`.
verify PACKAGE:
    dev/scripts/gates.sh verify {{PACKAGE}}

# Full lint and test stages, useful when debugging one class of failure.
gates-lints:
    dev/scripts/gates.sh lints

gates-test:
    dev/scripts/gates.sh test

# regenerate docs/MAP.md from the sources
genmap:
    dev/scripts/genmap.sh

build:
    cargo build --workspace

# build the bundled native mods (mods/*) for wasm32-wasip2 and install them into the mods folder beside the
# debug game build (<target>/debug/mods); a Rust example, so it runs the same on every platform
mods:
    cargo run -p cyrus-mods --example install_mods

run *ARGS:
    cargo run -p cyrus -- {{ARGS}}

run-headless *ARGS:
    cargo run -p cyrus -- --headless {{ARGS}}

# cyrus in dev/docker/dev (virtual display + software Vulkan), background container with the control port
run-native *ARGS:
    dev/scripts/run-game.sh {{ARGS}}

# the original game in dev/docker/retro, VibePod preview "cyrus-retro"
retro *ARGS:
    dev/scripts/run-retro.sh {{ARGS}}

# stop the previews and the native container
stop:
    -vibepod-preview stop cyrus-retro
    -vibepod-preview stop cyrus-web
    -docker rm -f cyrus-dev

# the MCP server for agents; its own target dir so it never waits for the game's build lock
mcp:
    dev/scripts/mcp.sh

docker-build:
    docker build -t cyrus-retro:dev dev/docker/retro
    docker build -t cyrus-dev:dev dev/docker/dev

# wasm build of crates/cyrus-web into target/web
web-build:
    dev/scripts/build-web.sh

# serve the wasm build, VibePod preview "cyrus-web" (discovers an install or accepts --install PATH)
run-web *ARGS:
    dev/scripts/run-web.sh cyrus-web {{ARGS}}

# headless game + MCP server round-trip (needs an install and built binaries)
smoke-mcp:
    dev/scripts/smoke-mcp.sh


# current views from cyrus and the original into local developer capture storage
compare LABEL:
    dev/scripts/compare.sh {{LABEL}}

# matched JSON triplets, or legacy JSONL control replay and comparison
replay FIXTURE LABEL:
    dev/scripts/replay.sh {{FIXTURE}} {{LABEL}}

# Input-only chapter fixtures in one fresh headless New Game session.
replay-chain *FIXTURES:
    dev/scripts/replay-chain.sh {{FIXTURES}}

# Local reference checkouts: format docs and the Unity reimplementation
reference:
    mkdir -p "$CYRUS_DEV_DIR/reference"
    [ -d "$CYRUS_DEV_DIR/reference/redguard-preservation" ] || git clone -q https://github.com/michidk/redguard-preservation "$CYRUS_DEV_DIR/reference/redguard-preservation"
    [ -d "$CYRUS_DEV_DIR/reference/redguard-unity" ] || git clone -q https://github.com/RGUnity/redguard-unity "$CYRUS_DEV_DIR/reference/redguard-unity"
    [ -d "$CYRUS_DEV_DIR/reference/glide" ] || git clone -q https://github.com/sezero/glide "$CYRUS_DEV_DIR/reference/glide"
    git -C "$CYRUS_DEV_DIR/reference/redguard-preservation" pull -q --ff-only
    git -C "$CYRUS_DEV_DIR/reference/redguard-unity" pull -q --ff-only
    git -C "$CYRUS_DEV_DIR/reference/glide" pull -q --ff-only
    @echo "reference checkouts: $CYRUS_DEV_DIR/reference"

# Independent asset viewer; native launches accept --install or discover an install.
viewer *ARGS:
    cargo run -p cyrus-viewer -- {{ARGS}}

viewer-web-build:
    dev/scripts/build-web.sh cyrus-viewer

# Serve the viewer and an explicit read-only original install.
run-viewer-web *args:
    dev/scripts/run-web.sh cyrus-viewer {{args}}
