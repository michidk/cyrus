#!/usr/bin/env bash
# Configurable local developer data; keep it outside tracked source files.
export CYRUS_DEV_DIR="${CYRUS_DEV_DIR:-${XDG_CACHE_HOME:-$HOME/.cache}/cyrus/dev}"
CYRUS_DEV_DIR="$(realpath -m "$CYRUS_DEV_DIR")"
export CYRUS_TOOLCHAIN_DIR="${CYRUS_TOOLCHAIN_DIR:-$CYRUS_DEV_DIR/build-tools}"
