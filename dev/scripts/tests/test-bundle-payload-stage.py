#!/usr/bin/env python3
"""Exercise the installed consumers' retained payload stage without rebuilding."""
import _paths  # noqa: F401  (dev/scripts on sys.path)
import gzip
import hashlib
import importlib.util
import io
import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest
import zipfile
from unittest.mock import patch
import bundle_payload_stage as payload_stage

spec = importlib.util.spec_from_file_location('runner', Path(__file__).parent.with_name('installed-bundle-runner.py'))
runner = importlib.util.module_from_spec(spec)
spec.loader.exec_module(runner)


class Recovery(unittest.TestCase):
    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.root = Path(directory.name)
        self.content = b'#!/bin/sh\nprintf "%s" restored-consumer\n'
        self.identity = dict(artifact=dict(commit='a' * 40, tree='b' * 40),
                             manifest='c' * 64, producer=dict(libc='2.35', rustc='pinned'))
        self.prepare(self.content)

    def prepare(self, content):
        self.entry = dict(path='debug/consumer', payload='payload.gz', mode=0o755,
                          sha256=hashlib.sha256(content).hexdigest(), size=len(content))
        data = io.BytesIO()
        with zipfile.ZipFile(data, 'w') as archive:
            archive.writestr(self.entry['payload'], gzip.compress(content))
        self.archive = zipfile.ZipFile(io.BytesIO(data.getvalue()))
        self.addCleanup(self.archive.close)

    def acquire(self, identity=None):
        return runner.cache_payload(self.archive, self.entry, self.root / 'raw-cache',
                                    identity=self.identity if identity is None else identity)

    def receipts(self):
        return [json.loads(p.read_text()) for p in (self.root / 'payload-stages').glob('*/receipt.json')]

    def test_installed_payload_executes_after_target_reset_without_fetch_or_rebuild(self):
        raw = self.acquire()
        self.assertEqual(self.receipts()[0]['status'], 'accepted')
        shutil.rmtree(self.root / 'raw-cache')
        with patch.object(payload_stage.resume, 'resume_member', side_effect=AssertionError('producer rerun')), \
             patch.object(self.archive.fp, 'read', side_effect=AssertionError('payload fetched again')):
            restored = self.acquire()
        self.assertEqual(raw, restored)
        self.assertEqual(subprocess.check_output([str(restored)], text=True), 'restored-consumer')
        self.assertEqual(restored.stat().st_mode & 0o777, 0o555)
        marker = json.loads(restored.with_suffix('.json').read_text())
        self.assertEqual(marker['inode'], restored.stat().st_ino)

    def test_existing_raw_cache_is_adopted_without_download(self):
        raw = self.root / 'raw-cache' / self.entry['sha256']
        raw.parent.mkdir(); raw.write_bytes(self.content)
        with patch.object(self.archive.fp, 'read', side_effect=AssertionError('already authenticated bytes fetched')):
            self.assertEqual(self.acquire(), raw)
        self.assertEqual(self.receipts()[0]['status'], 'accepted')

    def test_source_and_producer_runtime_mismatch_cannot_restore_prior_success(self):
        self.acquire()
        shutil.rmtree(self.root / 'raw-cache')
        for identity in [dict(self.identity, artifact=dict(commit='d' * 40, tree='e' * 40)),
                         dict(self.identity, producer=dict(libc='different', rustc='pinned'))]:
            with patch.object(self.archive.fp, 'read', side_effect=ConnectionError('new source payload unavailable')):
                with self.assertRaises(ConnectionError):
                    self.acquire(identity)
        self.assertEqual([r['status'] for r in self.receipts()].count('accepted'), 1)
        self.assertFalse((self.root / 'raw-cache' / self.entry['sha256']).exists())

    def test_corrupt_retained_and_archive_payloads_cannot_publish_success(self):
        self.acquire()
        shutil.rmtree(self.root / 'raw-cache')
        retained = next((self.root / 'payload-stages').glob('*/retained-outputs/*'))
        retained.chmod(0o600); retained.write_bytes(b'corrupt retained bytes')
        # A corrupted retained file must force authenticated acquisition. Neither
        # bad retained bytes nor a mismatched decompressed hash is executable.
        data = io.BytesIO()
        with zipfile.ZipFile(data, 'w') as archive:
            archive.writestr(self.entry['payload'], gzip.compress(b'wrong payload'))
        with zipfile.ZipFile(io.BytesIO(data.getvalue())) as archive:
            self.archive = archive
            with self.assertRaisesRegex(ValueError, 'raw payload'):
                self.acquire()
        self.assertEqual([r['status'] for r in self.receipts()], ['running'])
        self.assertFalse((self.root / 'raw-cache' / self.entry['sha256']).exists())

    def test_actual_consumer_resumes_only_unfinished_compressed_ranges(self):
        self.prepare(os.urandom(12000))
        original = payload_stage.resume.resume_member
        offsets = []
        def interrupted(read, start, size, *args):
            def receive(offset, count):
                offsets.append(offset)
                if offset > start:
                    raise ConnectionError('environment replacement')
                return read(offset, count)
            return original(receive, start, size, *args, chunk=4096)
        with patch.object(payload_stage.resume, 'resume_member', side_effect=interrupted):
            with self.assertRaises(ConnectionError):
                self.acquire()
        self.assertEqual(self.receipts()[0]['status'], 'running')
        first = offsets[0]; offsets.clear()
        def resumed(read, start, size, *args):
            def receive(offset, count):
                offsets.append(offset)
                return read(offset, count)
            return original(receive, start, size, *args, chunk=4096)
        with patch.object(payload_stage.resume, 'resume_member', side_effect=resumed):
            self.acquire()
        self.assertEqual(offsets[0], first + 4096)
        self.assertEqual(self.receipts()[0]['status'], 'accepted')


if __name__ == '__main__':
    unittest.main()
