#!/usr/bin/env python3
"""Keep native macOS save publication execution in immutable-source CI."""
from pathlib import Path
import re
import unittest


WORKFLOW = Path(__file__).parents[2] / '.github/workflows/ci.yml'


class SlotFilesystemTests(unittest.TestCase):
    def job(self):
        workflow = WORKFLOW.read_text()
        self.assertIn('  slot-filesystem-macos:\n', workflow)
        return re.split(r'\n  [a-z-]+:\n', workflow.split('  slot-filesystem-macos:\n', 1)[1])[0]

    def test_runs_production_publication_and_consent_on_admitted_macos_source(self):
        job = self.job()
        for required in ('needs: source', 'runs-on: macos-26',
                         'ref: ${{ needs.source.outputs.commit }}', 'persist-credentials: false',
                         'test "$(git rev-parse HEAD)" = "$EXPECTED_COMMIT"',
                         'cargo test --locked -p cyrus --lib original_slot::tests -- --nocapture',
                         'cargo test --locked -p cyrus --test original_slot_publication --test original_slot_request -- --nocapture'):
            self.assertIn(required, job)
        self.assertNotIn('continue-on-error', job)
        self.assertNotIn('--ignored', job)
        self.assertNotIn('--skip', job)

    def test_logs_and_immutable_provenance_survive_failed_execution(self):
        job = self.job()
        self.assertIn('set -euo pipefail', job)
        self.assertIn('tee "$RUNNER_TEMP/slot-filesystem/tests.log"', job)
        self.assertIn('rustc -Vv', job)
        self.assertIn('sw_vers', job)
        self.assertIn('artifact_provenance.py', job)
        self.assertIn('--file tests.log', job)
        self.assertEqual(job.count('if: always()'), 2)
        self.assertIn('name: slot-filesystem-macos', job)
        self.assertIn('if-no-files-found: error', job)


if __name__ == '__main__':
    unittest.main()
