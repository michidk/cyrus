#!/usr/bin/env python3
"""Retain source-bound successful command receipts across runtime resets."""
import argparse
from contextlib import redirect_stderr, redirect_stdout
import errno
import fcntl
import hashlib
import json
import os
from pathlib import Path
import shutil
import stat
import subprocess
import tempfile


def digest(path):
    with path.open('rb') as stream:
        return hashlib.file_digest(stream, 'sha256').hexdigest()


def save(path, record):
    with tempfile.NamedTemporaryFile(mode='w', dir=path.parent, delete=False) as stream:
        temporary = Path(stream.name)
        json.dump(record, stream, sort_keys=True)
        stream.write('\n')
        stream.flush()
        os.fsync(stream.fileno())
    os.replace(temporary, path)
    descriptor = os.open(path.parent, os.O_RDONLY)
    try:
        os.fsync(descriptor)
    finally:
        os.close(descriptor)


def publish_output(source, destination, checksum, mode, *, replace=False):
    """Publish verified bytes atomically; cross-filesystem copies stay private."""
    destination.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(prefix='.retain-', dir=destination.parent) as temporary:
        staged = Path(temporary) / 'payload'
        try:
            os.link(source, staged)
        except OSError as error:
            if error.errno != errno.EXDEV:
                raise
            shutil.copy2(source, staged)
        if digest(staged) != checksum or stat.S_IMODE(staged.stat().st_mode) != mode:
            raise ValueError(f'{source}: output changed during retention/restore')
        with staged.open('rb') as stream:
            os.fsync(stream.fileno())
        if replace:
            os.replace(staged, destination)
        else:
            # A concurrently created output must never be overwritten.
            os.link(staged, destination)
        descriptor = os.open(destination.parent, os.O_RDONLY)
        try:
            os.fsync(descriptor)
        finally:
            os.close(descriptor)


def retained_path(directory, checksum, mode):
    return directory / 'retained-outputs' / f'{checksum}-{mode:o}'


def restore_outputs(directory, outputs, record):
    """Restore missing outputs only after every retained byte/mode is admitted."""
    missing = []
    for path in outputs:
        checksum = record.get('artifacts', {}).get(str(path))
        mode = record.get('artifact_modes', {}).get(str(path))
        if (not isinstance(checksum, str) or len(checksum) != 64
                or any(c not in '0123456789abcdef' for c in checksum)
                or type(mode) is not int or not 0 <= mode <= 0o7777):
            return False
        source = path if path.exists() else retained_path(directory, checksum, mode)
        if not source.is_file() or digest(source) != checksum or stat.S_IMODE(source.stat().st_mode) != mode:
            return False
        if not path.exists():
            missing.append((source, path, checksum, mode))
    for source, path, checksum, mode in missing:
        publish_output(source, path, checksum, mode)
    return True


def run(directory, command, inputs, environment, outputs=(), *, retain_outputs=False, producer=None):
    """Reuse only successful, unchanged commands with intact logs and artifacts.

    Callers must include the command's complete source/configuration inputs and
    relevant toolchain environment. Interrupted attempts restart from their setup;
    a process PID or partial log never establishes completion.
    A trusted in-process producer may replace subprocess execution; its code must
    be included in inputs and its operation identified by command.
    """
    directory.mkdir(parents=True, exist_ok=True)
    with (directory / 'stage.lock').open('w') as lock:
        fcntl.flock(lock, fcntl.LOCK_EX)
        identity = dict(command=command, cwd=str(Path.cwd()),
                        inputs={str(path): digest(path) for path in inputs},
                        environment={name: os.environ.get(name) for name in environment},
                        outputs=[str(path) for path in outputs])
        if retain_outputs:
            identity['retain_outputs'] = True
        receipt, log = directory / 'receipt.json', directory / 'output.log'
        previous = json.loads(receipt.read_text()) if receipt.exists() else {}
        if previous.get('status') == 'accepted' and previous.get('identity') == identity:
            artifacts = previous.get('artifacts', {})
            if log.is_file() and digest(log) == previous.get('log_sha256'):
                if retain_outputs:
                    if (restore_outputs(directory, outputs, previous)
                            and all(path.is_file() and digest(path) == identity['inputs'][str(path)]
                                    for path in inputs)):
                        return 0
                elif all(path.is_file() and digest(path) == artifacts.get(str(path)) for path in outputs):
                    return 0
        record = dict(status='running', identity=identity)
        save(receipt, record)
        with log.open('w') as stream:
            if producer is None:
                result = subprocess.run(command, stdout=stream, stderr=subprocess.STDOUT)
            else:
                with redirect_stdout(stream), redirect_stderr(stream):
                    producer()
                result = subprocess.CompletedProcess(command, 0)
            stream.flush()
            os.fsync(stream.fileno())
        unchanged = all(path.is_file() and digest(path) == identity['inputs'][str(path)]
                        for path in inputs)
        complete = result.returncode == 0 and unchanged and all(path.is_file() for path in outputs)
        if complete and retain_outputs:
            modes = {str(path): stat.S_IMODE(path.stat().st_mode) for path in outputs}
            artifacts = {str(path): digest(path) for path in outputs}
            for path in outputs:
                checksum, mode = artifacts[str(path)], modes[str(path)]
                publish_output(path, retained_path(directory, checksum, mode), checksum, mode, replace=True)
            record['artifact_modes'] = modes
            complete = (all(path.is_file() and digest(path) == identity['inputs'][str(path)] for path in inputs)
                        and all(path.is_file() and digest(path) == artifacts[str(path)]
                                and stat.S_IMODE(path.stat().st_mode) == modes[str(path)] for path in outputs))
        record.update(status='accepted' if complete else 'rejected',
                      returncode=result.returncode, log_sha256=digest(log))
        if complete:
            record['artifacts'] = {str(path): digest(path) for path in outputs}
        save(receipt, record)
        return 0 if complete else result.returncode or 1


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('directory', type=Path)
    parser.add_argument('--input', action='append', type=Path, default=[])
    parser.add_argument('--environment', action='append', default=[])
    parser.add_argument('--output', action='append', type=Path, default=[])
    parser.add_argument('--retain-outputs', action='store_true',
                        help='retain declared outputs beside the receipt and restore missing files after resets')
    parser.add_argument('--command', nargs=argparse.REMAINDER, required=True)
    args = parser.parse_args()
    command = args.command[1:] if args.command[:1] == ['--'] else args.command
    if not command or not args.input:
        parser.error('a command and its source/configuration inputs are required')
    if args.retain_outputs and not args.output:
        parser.error('--retain-outputs requires at least one --output')
    raise SystemExit(run(args.directory, command, args.input, args.environment, args.output,
                         retain_outputs=args.retain_outputs))


if __name__ == '__main__':
    main()
