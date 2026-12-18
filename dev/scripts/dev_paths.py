"""Locations for local developer data, independent of the source checkout."""
import os
from pathlib import Path


def development_dir():
    """Honor CYRUS_DEV_DIR; otherwise use the user cache, without creating files."""
    cache = Path(os.environ.get("XDG_CACHE_HOME") or Path.home() / ".cache")
    return Path(os.environ.get("CYRUS_DEV_DIR") or cache / "cyrus/dev").resolve()
