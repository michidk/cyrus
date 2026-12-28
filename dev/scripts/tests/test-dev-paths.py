#!/usr/bin/env python3
"""Developer tools share configurable storage without depending on checkout layout."""
import _paths  # noqa: F401  (dev/scripts on sys.path)
import os
from pathlib import Path
import subprocess
import tempfile
import unittest
from unittest.mock import patch

from dev_paths import development_dir

SCRIPTS = Path(__file__).parent.parent.resolve()


class DeveloperPaths(unittest.TestCase):
    def check_paths(self, updates, expected):
        environment = dict(os.environ)
        for name in ('CYRUS_DEV_DIR', 'CYRUS_TOOLCHAIN_DIR', 'XDG_CACHE_HOME'):
            environment.pop(name, None)
        environment.update(updates)
        with patch.dict(os.environ, environment, clear=True):
            self.assertEqual(development_dir(), expected.resolve())
        shell = subprocess.check_output(
            ['bash', '-c', 'source "$1"; printf "%s\\n" "$CYRUS_DEV_DIR"',
             'paths', str(SCRIPTS / 'dev-paths.sh')], env=environment, text=True)
        self.assertEqual(Path(shell.strip()).resolve(), expected.resolve())
        node = subprocess.check_output(
            ['node', '--input-type=module', '-e',
             'import {developmentDirectory} from "./dev/scripts/dev-paths.mjs"; console.log(developmentDirectory());'],
            cwd=SCRIPTS.parents[1], env=environment, text=True)
        self.assertEqual(Path(node.strip()).resolve(), expected.resolve())

    def test_explicit_directory_with_spaces_is_shared(self):
        with tempfile.TemporaryDirectory() as directory:
            selected = Path(directory) / 'local developer files'
            self.check_paths({'CYRUS_DEV_DIR': str(selected)}, selected)
            self.assertFalse(selected.exists(), 'resolving storage must not create it')

    def test_xdg_cache_default_and_empty_override_are_shared(self):
        with tempfile.TemporaryDirectory() as directory:
            cache = Path(directory) / 'cache'
            self.check_paths({'XDG_CACHE_HOME': str(cache), 'CYRUS_DEV_DIR': ''}, cache / 'cyrus/dev')

    def test_symlinked_storage_uses_the_same_host_and_container_path(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            actual = root / 'actual'
            actual.mkdir()
            alias = root / 'alias'
            alias.symlink_to(actual, target_is_directory=True)
            self.check_paths({'CYRUS_DEV_DIR': str(alias / 'future')}, actual / 'future')

    def test_home_cache_default_is_shared(self):
        self.check_paths({}, Path.home() / '.cache/cyrus/dev')


if __name__ == '__main__':
    unittest.main()
