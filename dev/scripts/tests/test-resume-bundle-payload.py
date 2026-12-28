#!/usr/bin/env python3
"""Test interrupted compressed acquisition and raw cache admission with public files."""
import _paths  # noqa: F401  (dev/scripts on sys.path)
import gzip
import hashlib
import importlib.util
import io
import json
from pathlib import Path
import tempfile
import unittest
import zipfile
import zlib

spec = importlib.util.spec_from_file_location('resume_payload', Path(__file__).parent.with_name('resume-bundle-payload.py'))
resume = importlib.util.module_from_spec(spec)
spec.loader.exec_module(resume)


class Tests(unittest.TestCase):
    def setUp(self):
        self.directory = tempfile.TemporaryDirectory()
        self.addCleanup(self.directory.cleanup)
        self.root = Path(self.directory.name)
        self.spool = self.root / 'payload.compressed'
        self.checkpoint = self.root / 'checkpoint.json'
        self.identity = dict(commit='a' * 40, member='payload.gz')

    def download(self, read, size=12, identity=None):
        return resume.resume_member(read, 7, size, self.spool, self.checkpoint,
                                    self.identity if identity is None else identity, chunk=4)

    def interrupted(self):
        def read(offset, count):
            if offset >= 11:
                raise ConnectionError('replacement')
            return b'abcd'
        with self.assertRaises(ConnectionError):
            self.download(read)

    def test_resume_uses_only_unfinished_ranges_and_discards_uncheckpointed_tail(self):
        self.interrupted()
        with self.spool.open('ab') as output:
            output.write(b'not checkpointed')
        ranges = []
        def read(offset, count):
            ranges.append((offset, count))
            return b'efgh' if offset == 11 else b'ijkl'
        self.download(read)
        self.assertEqual(ranges, [(11, 4), (15, 4)])
        self.assertEqual(self.spool.read_bytes(), b'abcdefghijkl')
        self.assertEqual(json.loads(self.checkpoint.read_text())['bytes'], 12)

    def test_foreign_identity_corrupt_prefix_and_missing_prefix_fail_before_mutation(self):
        self.interrupted()
        for identity, data in [(dict(commit='foreign'), b'abcd'),
                               (self.identity, b'xxxx'), (self.identity, b'ab')]:
            self.spool.write_bytes(data)
            before = self.checkpoint.read_bytes()
            with self.assertRaises(ValueError):
                self.download(lambda *_: self.fail('must not request bytes'), identity=identity)
            self.assertEqual(self.spool.read_bytes(), data)
            self.assertEqual(self.checkpoint.read_bytes(), before)

    def test_short_range_retains_last_durable_checkpoint(self):
        with self.assertRaisesRegex(ValueError, 'short'):
            self.download(lambda *_: b'a')
        self.assertEqual(json.loads(self.checkpoint.read_text())['bytes'], 0)
        self.assertEqual(self.spool.read_bytes(), b'')

    def test_symlink_and_unbound_spool_are_rejected(self):
        self.spool.write_bytes(b'existing')
        with self.assertRaises(ValueError):
            self.download(lambda *_: b'abcd')
        self.spool.unlink()
        other = self.root / 'other'; other.write_bytes(b'keep')
        self.spool.symlink_to(other)
        with self.assertRaises(ValueError):
            self.download(lambda *_: b'abcd')
        self.assertEqual(other.read_bytes(), b'keep')

    def entry(self, content):
        return dict(sha256=hashlib.sha256(content).hexdigest(), size=len(content), mode=0o755)

    def test_complete_gzip_and_raw_hash_admit_compatible_cache(self):
        content = b'public executable fixture' * 200
        packed = gzip.compress(content); self.spool.write_bytes(packed)
        entry = self.entry(content)
        raw = resume.admit_raw(self.spool, entry, self.root, zlib.crc32(packed))
        self.assertEqual(raw.read_bytes(), content)
        receipt = json.loads((self.root / (entry['sha256'] + '.json')).read_text())
        self.assertEqual(receipt['sha256'], entry['sha256'])
        self.assertEqual(receipt['inode'], raw.stat().st_ino)
        self.assertTrue(raw.stat().st_mode & 0o111)
        self.assertTrue(self.spool.exists())

    def test_malformed_checksum_size_and_hash_never_publish_raw(self):
        content = b'public fixture'; packed = gzip.compress(content)
        entry = self.entry(content)
        for payload, record, crc in [(b'invalid', entry, zlib.crc32(b'invalid')),
                                     (packed, entry, 1),
                                     (packed, dict(entry, size=1), zlib.crc32(packed)),
                                     (packed, self.entry(b'wrong fixture!'), zlib.crc32(packed))]:
            self.spool.write_bytes(payload)
            with self.assertRaises((ValueError, OSError, EOFError)):
                resume.admit_raw(self.spool, record, self.root, crc)
            self.assertFalse((self.root / record['sha256']).exists())
            self.assertFalse((self.root / (record['sha256'] + '.partial')).exists())
            self.assertTrue(self.spool.exists())

    def test_existing_valid_raw_is_preserved_and_corrupt_raw_is_rejected(self):
        content = b'already admitted'; entry = self.entry(content)
        raw = self.root / entry['sha256']; raw.write_bytes(content)
        inode = raw.stat().st_ino
        resume.admit_raw(self.spool, entry, self.root, 0)
        self.assertEqual(raw.stat().st_ino, inode)
        raw.chmod(0o600)
        raw.write_bytes(b'corrupted')
        with self.assertRaises(ValueError):
            resume.admit_raw(self.spool, entry, self.root, 0)
        self.assertEqual(raw.read_bytes(), b'corrupted')

    def test_lock_excludes_second_acquisition(self):
        with resume.payload_lock(self.root, 'payload'):
            with self.assertRaises(BlockingIOError):
                with resume.payload_lock(self.root, 'payload'):
                    self.fail('concurrent admission')

    def test_local_zip_framing_yields_exact_compressed_member_range(self):
        payload = gzip.compress(b'public fixture')
        data = io.BytesIO()
        with zipfile.ZipFile(data, 'w') as archive:
            archive.writestr('payload.gz', payload, compress_type=zipfile.ZIP_STORED)
            archive.writestr('unsupported', payload, compress_type=zipfile.ZIP_DEFLATED)
        data.seek(0)
        with zipfile.ZipFile(data) as archive:
            start = resume.member_range(data, archive.getinfo('payload.gz'))
            data.seek(start)
            self.assertEqual(data.read(len(payload)), payload)
            with self.assertRaises(ValueError):
                resume.member_range(data, archive.getinfo('unsupported'))


if __name__ == '__main__':
    unittest.main()
