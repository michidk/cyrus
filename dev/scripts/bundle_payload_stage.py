"""Retain authenticated payload production for the installed bundle consumers.

The caller must admit archive digest, manifest and source before supplying the
identity. These receipts transport payload bytes, never installed test results.
"""
import hashlib
import importlib.util
import json
from pathlib import Path
import re
import sys


def module(name, filename):
    spec = importlib.util.spec_from_file_location(name, Path(__file__).with_name(filename))
    value = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(value)
    return value


stage = module('payload_acceptance_stage', 'acceptance-stage.py')
resume = module('payload_resume', 'resume-bundle-payload.py')


def acquire(archive, entry, cache, identity):
    """Resume compressed acquisition or restore a completed, retained raw output."""
    cache = cache.resolve()
    key = entry['sha256']
    if (not isinstance(key, str) or not re.fullmatch('[0-9a-f]{64}', key)
            or type(entry['size']) is not int or entry['size'] < 0
            or type(entry['mode']) is not int or not 0 <= entry['mode'] <= 0o7777):
        raise ValueError('invalid payload hash/size/mode')
    # Include producer runtime/toolchain and full artifact/source identity. The
    # same raw hash alone cannot establish an equivalent production stage.
    binding = dict(identity=identity, entry=entry)
    identifier = hashlib.sha256(resume.bundle.encoded(binding)).hexdigest()
    directory = cache.parent / 'payload-stages' / identifier
    directory.mkdir(parents=True, exist_ok=True)
    descriptor = directory / 'binding.json'
    if descriptor.exists():
        if json.loads(descriptor.read_text()) != binding:
            raise ValueError('payload stage source/runtime binding differs')
    else:
        resume.bundle.durable(descriptor, binding)
    raw = cache / key
    spool = directory / (key + '.compressed')
    checkpoint = directory / (key + '.checkpoint.json')

    def produce():
        # Adopt previously authenticated raw bytes without fetching them again.
        # The resume helper rehashes them before any new stage is accepted.
        with resume.payload_lock(directory, key):
            resume.regular(raw)
            if raw.exists():
                resume.admit_raw(spool, entry, cache, 0)
                return
        info = archive.getinfo(entry['payload'])
        remote = archive.fp
        start = resume.member_range(remote, info)
        if start + info.file_size > archive.start_dir:
            raise ValueError('payload overlaps archive directory')
        compressed_identity = dict(binding=binding, start=start, size=info.file_size, crc=info.CRC)
        with resume.payload_lock(directory, key):
            def read(offset, count):
                remote.seek(offset)
                return remote.read(count)
            resume.resume_member(read, start, info.file_size, spool, checkpoint, compressed_identity)
            cache.mkdir(parents=True, exist_ok=True)
            resume.admit_raw(spool, entry, cache, info.CRC)

    inputs = [descriptor, Path(__file__), Path(stage.__file__), Path(resume.__file__),
              Path(resume.bundle.__file__), Path(resume.bundle.test_bundle.__file__),
              Path(sys.executable).resolve()]
    command = ['authenticated-bundle-payload', identifier]
    if stage.run(directory, command, inputs, [], [raw], retain_outputs=True, producer=produce):
        raise ValueError('payload production was not accepted')
    # Restoration changes inode metadata. Re-admit bytes/mode and republish the
    # raw-cache marker; stage completion alone is never executable admission.
    with resume.payload_lock(directory, key):
        result = resume.admit_raw(spool, entry, cache, 0)
        spool.unlink(missing_ok=True)
        checkpoint.unlink(missing_ok=True)
        return result
