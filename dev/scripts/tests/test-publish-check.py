#!/usr/bin/env python3
"""The publication gate accepts product source and rejects private data directories."""
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest

SCRIPT = Path(__file__).parent.with_name('publish-check.sh')


class PublicationRoots(unittest.TestCase):
    def check_path(self, relative):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            target = root / relative
            target.parent.mkdir(parents=True, exist_ok=True)
            target.write_text('fixture\n')
            helper = root / 'dev/scripts/publish-check.sh'
            helper.parent.mkdir(parents=True, exist_ok=True)
            shutil.copyfile(SCRIPT, helper)
            subprocess.run(['git', 'init', '-q', str(root)], check=True)
            subprocess.run(['git', '-C', str(root), 'add', relative], check=True)
            return subprocess.run(['bash', str(helper)], capture_output=True, text=True)

    def test_documented_product_source_is_allowed(self):
        result = self.check_path('crates/example/src/lib.rs')
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)

    def test_unrecognized_private_directory_is_rejected(self):
        result = self.check_path('working-notes/session.txt')
        self.assertNotEqual(result.returncode, 0)
        self.assertIn('non-product directories', result.stdout)

    def test_install_data_is_rejected_even_below_a_product_directory(self):
        result = self.check_path('dev/sample.rgm')
        self.assertNotEqual(result.returncode, 0)
        self.assertIn('game data files', result.stdout)


if __name__ == '__main__':
    unittest.main()
