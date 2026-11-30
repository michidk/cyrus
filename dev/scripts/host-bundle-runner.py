#!/usr/bin/env python3
"""Run authenticated baseline test bundles on the host, with distinct receipts.

This is trusted test execution, not a filesystem sandbox. Install/save/source
bindings are validated before execution and must remain unchanged afterward.
Docker receipts never transfer to this execution mode.
"""
import argparse
from contextlib import contextmanager
import fcntl
import hashlib
import importlib.util
import json
import os
from pathlib import Path
import platform
import re
import shutil
import subprocess
import tempfile
import zipfile

import test_bundle

spec = importlib.util.spec_from_file_location('installed_bundle', Path(__file__).with_name('installed-bundle-runner.py'))
bundle = importlib.util.module_from_spec(spec)
spec.loader.exec_module(bundle)


def fingerprint(directory):
    """Bind resolved fixture files/links and detect writes without copying assets."""
    return [[str(p.relative_to(directory)), str(p.resolve()), p.stat().st_ino,
             p.stat().st_size, p.stat().st_mtime_ns, p.stat().st_ctime_ns]
            for p in ([directory] if directory.is_file() else sorted(directory.rglob('*'))) if p.is_file() or p.is_symlink()]


def loader_identity(paths, environment):
    """Inspect all actual host-loaded libraries, including child companions."""
    libraries, outputs = {}, []
    payloads = {path.resolve() for path in paths}
    for path in paths:
        result = subprocess.run(['ldd', str(path)], env=environment, text=True,
                                stdout=subprocess.PIPE, stderr=subprocess.STDOUT)
        if result.returncode or 'not found' in result.stdout:
            raise ValueError(f'{path}: host loader rejection: {result.stdout}')
        outputs.append(result.stdout)
        for name in re.findall(r'(?:=>\s+|^\s*)(/\S+)', result.stdout, re.MULTILINE):
            library = Path(name).resolve(strict=True)
            if library not in payloads:
                libraries[str(library)] = bundle.sha(library)
    if not libraries:
        raise ValueError('host loader supplied no library identities')
    identity = dict(system=platform.system(), machine=platform.machine(),
                    libc=platform.libc_ver(), libraries=libraries,
                    os_release=platform.freedesktop_os_release())
    return identity, '\n'.join(outputs)


def child_environment(environment, entries, target):
    """Use only the authenticated native child, never the CI absolute path."""
    matches = [e for e in entries if e['role'] == 'companion'
               and e['package'] == 'cyrus' and e['target'] == 'cyrus']
    if len(matches) != 1:
        raise ValueError('host execution requires one authenticated cyrus companion')
    return dict(environment, CYRUS_TEST_CYRUS_BIN=str(target / matches[0]['path']))


def retained_host(results, manifest, test, fixed):
    """Re-admit logs and current host libraries before reusing a completed result."""
    for receipt in results.glob(test['sha256'] + '-*.json'):
        try:
            record = json.loads(receipt.read_text())
            runtime = record['runtime']
            if (runtime['system'] != platform.system() or runtime['machine'] != platform.machine()
                    or runtime['libc'] != list(platform.libc_ver())
                    or runtime['os_release'] != platform.freedesktop_os_release()
                    or not runtime['libraries']
                    or any(bundle.sha(Path(p)) != digest for p, digest in runtime['libraries'].items())):
                continue
            identity = 'host:sha256:' + hashlib.sha256(bundle.encoded(runtime)).hexdigest()
            if bundle.accepted(receipt, dict(fixed, image=identity), manifest, test):
                return True
        except (ValueError, KeyError, OSError, TypeError):
            continue
    return False


@contextmanager
def execution_directory(root):
    """Keep failed child/config evidence; remove successful generated state."""
    path = Path(tempfile.mkdtemp(prefix='host-test-', dir=root))
    try:
        yield path
    except BaseException:
        raise
    else:
        shutil.rmtree(path)


def retained_slots(saves):
    """Admit numbered retained groups without assuming the original slot is zero."""
    slots = sorted(p for p in saves.iterdir() if p.is_dir()
                   and re.fullmatch(r'SAVEGAME\.[0-9]{3}', p.name, re.IGNORECASE))
    if not slots or any(not (slot / 'SAVEGAME.SAV').is_file() for slot in slots):
        raise ValueError(f'{saves}: retained save group requires numbered slots with SAVEGAME.SAV')
    return slots


def fixture_view(context, install, saves):
    """Overlay authentic saves through links, leaving the installed tree untouched."""
    if not (install / 'ENGLISH.RTX').is_file():
        raise ValueError(f'{install}: explicit install requires ENGLISH.RTX')
    retained_slots(saves)
    view = context / 'fixture-install'
    view.mkdir()
    for path in install.iterdir():
        if path.name.upper() != 'SAVEGAME':
            if path.suffix.lower() in {'.exe', '.dll'} and path.is_file():
                shutil.copy2(path, view / path.name)
            else:
                (view / path.name).symlink_to(path, target_is_directory=path.is_dir())
    # Files discovers disc images and CD-edition media beside the install root.
    # Preserve that layout in the save overlay using the same canonical plan.
    for mount in test_bundle.runtime_install_mounts(install, str(context))[1:]:
        source = Path(mount['source'])
        Path(mount['destination']).symlink_to(source, target_is_directory=source.is_dir())
    # Native slot discovery inspects directory entries without following links.
    # Keep the authentic records unchanged in a disposable real-directory view.
    shutil.copytree(saves, view / 'SAVEGAME')
    return view


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('directory', type=Path)
    parser.add_argument('install', type=Path)
    parser.add_argument('save_directory', type=Path)
    parser.add_argument('--commit', required=True)
    parser.add_argument('--tree', required=True)
    parser.add_argument('--package', default='cyrus')
    parser.add_argument('--target')
    parser.add_argument('--original-save', type=Path,
                        help='standalone original slot directory; defaults to SAVEGAME.000 in the save group')
    args = parser.parse_args()
    root, install, saves = (p.resolve(strict=True) for p in
                            (args.directory, args.install, args.save_directory))
    expected = dict(json.loads((root / 'artifact-identity.json').read_text()),
                    commit=args.commit, tree=args.tree)
    digest = json.loads((root / 'artifact-digest.json').read_text())
    remote = bundle.RemoteZip((root / 'download-url.txt').read_text().strip(), expected['size'],
                              lambda: bundle.refresh_artifact_url(expected['artifact'], root / 'download-url.txt'))
    with zipfile.ZipFile(remote) as archive:
        manifest, manifest_hash = bundle.admit_metadata(archive, expected, digest)
        test_bundle.admit_host_abi(manifest, platform.system(), platform.machine(), platform.libc_ver())
        source = root / 'source'
        records = subprocess.check_output(['git', 'ls-tree', '-rz', '--full-tree', args.commit])
        if subprocess.check_output(['git', 'rev-parse', args.commit + '^{tree}'], text=True).strip() != args.tree:
            raise ValueError('source tree differs')
        bundle.verify_source(source, records)
        if not (install / 'ENGLISH.RTX').is_file():
            raise ValueError(f'{install}: explicit install requires ENGLISH.RTX')
        retained_slots(saves)
        original = (args.original_save or saves / 'SAVEGAME.000').resolve()
        if not original.is_dir() or not (original / 'SAVEGAME.SAV').is_file():
            raise ValueError(f'{original}: explicit standalone original slot requires SAVEGAME.SAV')
        # The native Files catalog reads sibling media from the actual install.
        media = test_bundle.runtime_install_mounts(install, str(source))
        inputs = [install, saves, original] + [Path(m['source']) for m in media]
        before = [fingerprint(p) for p in inputs]
        results = root / 'host-results'
        results.mkdir(exist_ok=True)
        for test in bundle.selected_tests(manifest, args.package, args.target):
            entries, projection = bundle.projection(manifest, test)
            fixed = dict(artifact=expected, manifest=manifest_hash, projection=projection,
                         runner={p.name: bundle.sha(p) for p in
                                 [Path(__file__), Path(bundle.__file__), Path(test_bundle.__file__)]
                                 + [Path(__file__).with_name(name) for name in
                                    ('bundle_payload_stage.py', 'acceptance-stage.py', 'resume-bundle-payload.py')]},
                         test=test, inputs=before, arguments=['--nocapture'])
            if retained_host(results, manifest, test, fixed):
                print('retained host', test['target'], flush=True)
                continue
            with execution_directory(root) as context:
                target = context / 'executables'
                for entry in entries:
                    path = target / entry['path']
                    path.parent.mkdir(parents=True, exist_ok=True)
                    os.link(bundle.cache_payload(archive, entry, root / 'raw-cache', identity=dict(
                        artifact=expected, manifest=manifest_hash, producer=manifest['identity'])), path)
                config, tmp = context / 'config', context / 'tmp'
                config.mkdir(); tmp.mkdir()
                view = fixture_view(context, install, saves)
                overlay_before = fingerprint(view)
                environment = dict(os.environ, REDGUARD_DIR=str(install),
                                   REDGUARD_ORIGINAL_SAVE_INSTALL=str(view),
                                   REDGUARD_ORIGINAL_SAVE_DIR=str(saves),
                                   CYRUS_ORIGINAL_SAVE=str(original),
                                   CYRUS_CONFIG_DIR=str(config), TMPDIR=str(tmp), RUST_MIN_STACK='8388608',
                                   LD_LIBRARY_PATH=':'.join(sorted({str((target / e['path']).parent)
                                                                  for e in entries if e['role'] == 'runtime'})))
                environment.pop('LD_PRELOAD', None)
                environment = child_environment(environment, entries, target)
                runtime, loader_output = loader_identity([target / e['path'] for e in entries], environment)
                runtime_id = 'host:sha256:' + hashlib.sha256(bundle.encoded(runtime)).hexdigest()
                binding = dict(fixed, image=runtime_id)
                receipt = bundle.receipt_path(results, test['sha256'], binding)
                if bundle.accepted(receipt, binding, manifest, test):
                    print('retained host', test['target'], flush=True)
                    continue
                prefix = results / (test['sha256'] + '-' + context.name)
                loader_log = Path(str(prefix) + '.loader.log')
                with loader_log.open('w') as output:
                    output.write(loader_output); output.flush(); os.fsync(output.fileno())
                executable = target / test['path']
                with open('/tmp/cyrus-live.lock', 'a') as lock:
                    fcntl.flock(lock, fcntl.LOCK_EX)
                    listed = subprocess.run([str(executable), '--list'], env=environment, text=True,
                                            stdout=subprocess.PIPE, stderr=subprocess.STDOUT, check=True)
                    list_log = Path(str(prefix) + '.list.log')
                    with list_log.open('w') as output:
                        output.write(listed.stdout); output.flush(); os.fsync(output.fileno())
                    log = Path(str(prefix) + '.log')
                    with log.open('w') as output:
                        process = subprocess.run([str(executable), '--nocapture'], env=environment,
                                                 cwd=source / 'crates' / test['package'], stdout=output,
                                                 stderr=subprocess.STDOUT)
                        output.flush(); os.fsync(output.fileno())
                    passed = bundle.check_output(process.returncode, log.read_text())
                    if overlay_before != fingerprint(view):
                        raise ValueError('host test changed its install/save overlay')
                    if before != [fingerprint(p) for p in inputs]:
                        raise ValueError('host test changed install/save/media inputs')
                    bundle.verify_source(source, records)
                    admission = dict(accepted=True, commit=args.commit, tree=args.tree,
                                     original_manifest_sha256=manifest_hash, sha256=test['sha256'], image=runtime_id,
                                     loader=dict(exit=0, log=str(loader_log)), list=dict(exit=0, log=str(list_log)),
                                     tests=dict(exit=0, log=str(log)))
                    test_bundle.admit_installed_receipt(admission, manifest, test, manifest_hash, runtime_id)
                    bundle.durable(receipt, dict(admission=admission, binding=binding, exit=0,
                                                install_skips=0, passed=passed, runtime=runtime,
                                                ignored=sum(int(n) for n in re.findall(
                                                    r'test result: ok\. \d+ passed; \d+ failed; (\d+) ignored', log.read_text())),
                                                log_sha256=bundle.sha(log), log_name=log.name))
                    print('accepted host', test['target'], passed, flush=True)
                (root / 'raw-cache' / test['sha256']).unlink(missing_ok=True)
                (root / 'raw-cache' / (test['sha256'] + '.json')).unlink(missing_ok=True)


if __name__ == '__main__':
    main()
