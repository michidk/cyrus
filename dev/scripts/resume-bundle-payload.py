#!/usr/bin/env python3
"""Resume one authenticated bundle member, then admit its raw executable cache.

Compressed bytes have durable source-bound checkpoints. Raw bytes are executable
only after complete gzip decoding, manifest size and SHA256 admission.
"""
import argparse
from contextlib import contextmanager
import fcntl
import gzip
import hashlib
import importlib.util
import json
import os
from pathlib import Path
import re
import struct
import zipfile
import zlib

spec = importlib.util.spec_from_file_location('installed_bundle', Path(__file__).with_name('installed-bundle-runner.py'))
bundle = importlib.util.module_from_spec(spec)
spec.loader.exec_module(bundle)


def regular(path):
    if path.is_symlink() or path.exists() and not path.is_file():
        raise ValueError(f'{path.name}: expected regular task-owned file')


@contextmanager
def payload_lock(cache, key):
    if cache.is_symlink():
        raise ValueError('payload cache must not be a symlink')
    cache.mkdir(parents=True, exist_ok=True)
    path = cache / (key + '.lock')
    regular(path)
    with path.open('a') as stream:
        fcntl.flock(stream, fcntl.LOCK_EX | fcntl.LOCK_NB)
        yield


def resume_member(read, start, size, spool, checkpoint, identity, chunk=8 * 1024 * 1024):
    """Checkpoint ordered compressed ranges; never trust an uncommitted tail."""
    for path in (spool, checkpoint, checkpoint.with_suffix(checkpoint.suffix + '.partial')):
        regular(path)
    digest = hashlib.sha256()
    offset = 0
    if checkpoint.exists():
        saved = json.loads(checkpoint.read_text())
        offset = saved['bytes']
        if saved['identity'] != identity or type(offset) is not int or not 0 <= offset <= size:
            raise ValueError('compressed checkpoint identity/offset mismatch')
        if not spool.exists() or spool.stat().st_size < offset:
            raise ValueError('compressed checkpoint prefix absent')
        with spool.open('rb') as stream:
            remaining = offset
            while remaining:
                block = stream.read(min(4 * 1024 * 1024, remaining))
                digest.update(block); remaining -= len(block)
        if digest.hexdigest() != saved['sha256']:
            raise ValueError('compressed checkpoint prefix hash mismatch')
    elif spool.exists():
        raise ValueError('compressed spool has no checkpoint')
    else:
        spool.touch()
        bundle.durable(checkpoint, dict(identity=identity, bytes=0, sha256=digest.hexdigest()))
    with spool.open('r+b') as output:
        output.truncate(offset); output.seek(offset)
        while offset < size:
            count = min(chunk, size - offset)
            block = read(start + offset, count)
            if len(block) != count:
                raise ValueError('short compressed member range')
            output.write(block); output.flush(); os.fsync(output.fileno())
            digest.update(block); offset += count
            bundle.durable(checkpoint, dict(identity=identity, bytes=offset, sha256=digest.hexdigest()))
            print(f'compressed payload checkpoint {offset}/{size}', flush=True)
    return spool


def member_range(remote, info):
    if (info.compress_type != zipfile.ZIP_STORED or info.flag_bits & 1
            or info.compress_size != info.file_size):
        raise ValueError('payload requires an unencrypted stored ZIP member')
    remote.seek(info.header_offset)
    header = remote.read(30)
    if len(header) != 30 or header[:4] != b'PK\x03\x04':
        raise ValueError('invalid ZIP local header')
    fields = struct.unpack('<4s5H3I2H', header)
    if fields[2] != info.flag_bits or fields[3] != zipfile.ZIP_STORED:
        raise ValueError('ZIP local framing differs')
    name = remote.read(fields[-2])
    if name.decode('utf-8' if info.flag_bits & 0x800 else 'cp437') != info.filename:
        raise ValueError('ZIP local member name differs')
    return info.header_offset + 30 + fields[-2] + fields[-1]


def admit_raw(spool, entry, cache, crc):
    """Keep the compressed checkpoint until complete raw hash admission succeeds."""
    key = entry['sha256']; raw = cache / key; stage = cache / (key + '.partial')
    receipt = cache / (key + '.json')
    for path in (raw, stage, receipt, receipt.with_suffix('.json.partial')):
        regular(path)
    if raw.exists():
        if raw.stat().st_size != entry['size'] or bundle.sha(raw) != key:
            raise ValueError('existing raw cache differs from manifest')
    else:
        checksum = 0
        with spool.open('rb') as stream:
            for block in iter(lambda: stream.read(4 * 1024 * 1024), b''):
                checksum = zlib.crc32(block, checksum)
        if checksum != crc:
            raise ValueError('compressed ZIP CRC mismatch')
        digest = hashlib.sha256(); count = 0
        try:
            with gzip.open(spool, 'rb') as source, stage.open('wb') as output:
                while block := source.read(4 * 1024 * 1024):
                    count += len(block)
                    if count > entry['size']:
                        raise ValueError('raw payload exceeds manifest size')
                    digest.update(block); output.write(block)
                output.flush(); os.fsync(output.fileno())
            if count != entry['size'] or digest.hexdigest() != key:
                raise ValueError('raw payload hash mismatch')
            stage.chmod(entry['mode'] & 0o555); stage.replace(raw)
        finally:
            stage.unlink(missing_ok=True)
    raw.chmod(entry['mode'] & 0o555)
    stat = raw.stat()
    bundle.durable(receipt, dict(sha256=key, size=stat.st_size, inode=stat.st_ino, mtime=stat.st_mtime_ns))
    return raw


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('directory', type=Path)
    parser.add_argument('--commit', required=True)
    parser.add_argument('--tree', required=True)
    parser.add_argument('--sha256', required=True)
    args = parser.parse_args()
    if not re.fullmatch('[0-9a-f]{64}', args.sha256):
        parser.error('sha256 must be a full lowercase digest')
    root = args.directory.resolve(strict=True)
    expected = dict(json.loads((root / 'artifact-identity.json').read_text()), commit=args.commit, tree=args.tree)
    metadata = bundle.github_api_json(f"actions/artifacts/{expected['artifact']}")
    if (metadata['id'] != expected['artifact'] or metadata['expired']
            or metadata['workflow_run']['id'] != expected['run']
            or metadata['size_in_bytes'] != expected['size']
            or metadata['digest'] != 'sha256:' + expected['sha256']):
        raise ValueError('current immutable artifact metadata differs')
    remote = bundle.RemoteZip((root / 'download-url.txt').read_text().strip(), expected['size'],
                              lambda: bundle.refresh_artifact_url(expected['artifact'], root / 'download-url.txt'))
    with zipfile.ZipFile(remote) as archive:
        manifest, manifest_hash = bundle.admit_metadata(archive, expected,
                                      json.loads((root / 'artifact-digest.json').read_text()))
        matches = [entry for entry in manifest['files'] if entry['sha256'] == args.sha256]
        if len(matches) != 1:
            raise ValueError('payload must uniquely match authenticated manifest')
        entry = matches[0]; info = archive.getinfo(entry['payload'])
        start = member_range(remote, info)
        if start + info.file_size > expected['size']:
            raise ValueError('payload exceeds archive range')
        identity = dict(artifact=expected, manifest=manifest_hash, entry=entry,
                        start=start, size=info.file_size, crc=info.CRC)
        cache = root / 'raw-cache'
        with payload_lock(cache, args.sha256):
            spool = cache / (args.sha256 + '.compressed')
            checkpoint = cache / (args.sha256 + '.checkpoint.json')
            if (cache / args.sha256).exists():
                raw = admit_raw(spool, entry, cache, info.CRC)
                print('retained admitted raw payload', raw.name, raw.stat().st_size, flush=True)
                return
            def read(offset, count):
                remote.seek(offset)
                return remote.read(count)
            resume_member(read, start, info.file_size, spool, checkpoint, identity)
            raw = admit_raw(spool, entry, cache, info.CRC)
            spool.unlink(); checkpoint.unlink()
            print('admitted raw payload', raw.name, raw.stat().st_size, flush=True)


if __name__ == '__main__':
    main()
