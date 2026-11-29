#!/usr/bin/env python3
"""Exercise baseline loader admission and direct child execution without Docker."""
import importlib.util
import os
import hashlib
import json
import platform
import io
import zipfile
import sys
from pathlib import Path
import subprocess
import tempfile
import unittest
from unittest.mock import patch

spec = importlib.util.spec_from_file_location('host', Path(__file__).with_name('host-bundle-runner.py'))
host = importlib.util.module_from_spec(spec)
spec.loader.exec_module(host)


class Tests(unittest.TestCase):
    def test_failed_execution_retains_child_evidence_but_success_removes_generated_state(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            with self.assertRaises(RuntimeError):
                with host.execution_directory(root) as failed:
                    (failed / 'process.log').write_text('child failure')
                    raise RuntimeError('test failure')
            self.assertEqual((failed / 'process.log').read_text(), 'child failure')
            with host.execution_directory(root) as succeeded:
                (succeeded / 'cache').write_text('generated')
            self.assertFalse(succeeded.exists())

    def test_child_requires_one_authenticated_companion(self):
        entry = dict(role='companion', package='cyrus', target='cyrus', path='debug/cyrus')
        self.assertEqual(host.child_environment({}, [entry], Path('/verified')),
                         dict(CYRUS_TEST_CYRUS_BIN='/verified/debug/cyrus'))
        for entries in [[], [entry, entry], [dict(entry, role='test')]]:
            with self.assertRaises(ValueError):
                host.child_environment({}, entries, Path('/verified'))

    def test_retained_result_rejects_changed_host_libraries_or_source(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory); library = root / 'lib.so'; library.write_bytes(b'library')
            log = root / 'test.log'
            log.write_text('test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0s\n')
            runtime = dict(system=platform.system(), machine=platform.machine(),
                           libc=list(platform.libc_ver()), os_release=platform.freedesktop_os_release(),
                           libraries={str(library): host.bundle.sha(library)})
            identity = 'host:sha256:' + hashlib.sha256(host.bundle.encoded(runtime)).hexdigest()
            entry = dict(role='test', sha256='a' * 64)
            manifest = dict(identity=dict(commit='b' * 40, tree='c' * 40), files=[entry])
            fixed = dict(manifest='d' * 64, source='exact')
            binding = dict(fixed, image=identity)
            admission = dict(accepted=True, commit='b' * 40, tree='c' * 40,
                             original_manifest_sha256='d' * 64, sha256='a' * 64, image=identity,
                             **{phase: dict(exit=0, log=str(log.resolve())) for phase in ('loader', 'list', 'tests')})
            receipt = host.bundle.receipt_path(root, entry['sha256'], binding)
            receipt.write_text(json.dumps(dict(runtime=runtime, binding=binding, admission=admission,
                                              exit=0, install_skips=0, log_name=log.name,
                                              log_sha256=host.bundle.sha(log))))
            self.assertTrue(host.retained_host(root, manifest, entry, fixed))
            self.assertFalse(host.retained_host(root, manifest, entry, dict(fixed, source='changed')))
            library.write_bytes(b'changed')
            self.assertFalse(host.retained_host(root, manifest, entry, fixed))

    def test_loader_binds_temporary_bundle_libraries_through_payload_projection(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            payload = root / 'bundle.so'; payload.write_bytes(b'authenticated payload')
            library = root / 'host.so'; library.write_bytes(b'host library')
            output = f'bundle.so => {payload} (0x1)\nhost.so => {library} (0x2)\n'
            with patch.object(host.subprocess, 'run', return_value=subprocess.CompletedProcess([], 0, output)):
                identity, _ = host.loader_identity([payload], {})
            self.assertEqual(identity['libraries'], {str(library): host.bundle.sha(library)})

    def test_loader_rejects_missing_libraries_even_with_success_exit(self):
        with patch.object(host.subprocess, 'run', return_value=subprocess.CompletedProcess([], 0, 'libc.so.6 => not found')):
            with self.assertRaisesRegex(ValueError, 'loader rejection'):
                host.loader_identity([Path('/executable')], {})

    def test_fixture_fingerprint_covers_files_and_detects_same_size_write(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory); path = root / 'fixture'; path.write_bytes(b'first')
            before = host.fingerprint(root)
            self.assertTrue(host.fingerprint(path))
            path.write_bytes(b'other')
            self.assertNotEqual(host.fingerprint(root), before)

    def test_fixture_view_resolves_selected_saves_without_writing_install(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory); install = root / 'install'; install.mkdir()
            (install / 'ENGLISH.RTX').write_bytes(b'synthetic')
            (install / 'SAVEGAME').mkdir()
            saves = root / 'selected'; (saves / 'SAVEGAME.000').mkdir(parents=True)
            before = host.fingerprint(install)
            view = host.fixture_view(root, install, saves)
            self.assertEqual((view / 'SAVEGAME').resolve(), saves)
            self.assertEqual((view / 'ENGLISH.RTX').resolve(), install / 'ENGLISH.RTX')
            self.assertEqual(host.fingerprint(install), before)
            self.assertEqual(list((install / 'SAVEGAME').iterdir()), [])
            (saves / 'SAVEGAME.000').rmdir()
            with self.assertRaises(ValueError):
                host.fixture_view(root, install, saves)

    def test_authenticated_host_run_launches_child_and_reuses_completed_receipt(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory); repo = root / 'repo'; repo.mkdir()
            def git(*args):
                return subprocess.check_output(['git', '-C', str(repo), *args], text=True).strip()
            git('init', '-q')
            package = Path('crates/cyrus'); (repo / package).mkdir(parents=True)
            (repo / package / 'Cargo.toml').write_text('[package]\nname="cyrus"\nversion="0.0.0"\n')
            git('add', '.')
            git('commit', '-q', '-m', 'test(dev): create source-bound host fixture', '-m',
                'Co-authored-by: Claude <noreply@anthropic.com>\nCo-authored-by: Codex <codex@openai.com>')
            commit, tree = git('rev-parse', 'HEAD'), git('rev-parse', 'HEAD^{tree}')
            task = root / 'task'; source = task / 'source'; (source / package).mkdir(parents=True)
            (source / package / 'Cargo.toml').write_bytes((repo / package / 'Cargo.toml').read_bytes())
            install = Path(os.environ.get('REDGUARD_DIR', str(root / 'install'))).resolve()
            if 'REDGUARD_DIR' not in os.environ:
                install.mkdir(); (install / 'ENGLISH.RTX').write_bytes(b'synthetic fixture')
            saves = root / 'saves'; (saves / 'SAVEGAME.000').mkdir(parents=True)
            code = root / 'child.c'
            code.write_text(r'''#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>
#include <sys/wait.h>
int main(int argc, char **argv) {
    if (argc == 2 && strcmp(argv[1], "--list") == 0) { puts("fixture: test"); return 0; }
    if (argc == 2 && strcmp(argv[1], "--read") == 0) {
        char path[4096]; snprintf(path,sizeof(path),"%s/ENGLISH.RTX",getenv("REDGUARD_DIR"));
        FILE *file=fopen(path,"rb"); if (!file) return 3;
        int value=fgetc(file); fclose(file); return value==EOF ? 4 : 0;
    }
    pid_t child=fork(); if (child==0) {
        char *binary=getenv("CYRUS_TEST_CYRUS_BIN"); execl(binary,binary,"--read",NULL); _exit(5);
    }
    int status; if (child<0 || waitpid(child,&status,0)<0 || status!=0) return 6;
    puts("test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0s"); return 0;
}
''')
            payload = root / 'executables'; (payload / 'debug/deps').mkdir(parents=True)
            messages = []
            for name, is_test in [('debug/cyrus', False), ('debug/deps/cyrus-test', True)]:
                executable = payload / name
                subprocess.run(['cc', str(code), '-o', str(executable)], check=True)
                messages.append(dict(reason='compiler-artifact', package_id='pkg',
                                     target=dict(name='cyrus', kind=['bin']), profile=dict(test=is_test),
                                     executable=str(executable), filenames=[str(executable)]))
            messages.append(dict(reason='build-finished', success=True))
            metadata = dict(workspace_root=str(source), target_directory=str(payload), workspace_members=['pkg'],
                            packages=[dict(id='pkg',name='cyrus',targets=[dict(name='cyrus',kind=['bin'],test=True)])])
            identity = dict(commit=commit,tree=tree,system='Linux',machine=platform.machine(),run='1',attempt='1')
            exported = root / 'exported'
            host.test_bundle.collect(messages,metadata,exported,identity,glibc_max='2.36')
            manifest_hash = host.bundle.sha(exported/'manifest.json')
            (exported/'source-provenance.json').write_text(json.dumps(dict(repository='michidk/cyrus',
                checkout_commit=commit,checkout_tree=tree,head=commit,run=1,attempt=1,packages={'manifest.json':manifest_hash})))
            archive = root / 'archive.zip'
            with zipfile.ZipFile(archive,'w') as output:
                for path in exported.rglob('*'):
                    if path.is_file(): output.write(path,path.relative_to(exported))
            artifact = dict(artifact=1,run=1,size=archive.stat().st_size,sha256=host.bundle.sha(archive))
            (task/'artifact-identity.json').write_text(json.dumps(artifact))
            (task/'artifact-digest.json').write_text(json.dumps(dict(identity=artifact,sha256=artifact['sha256'],bytes=artifact['size'])))
            (task/'download-url.txt').write_text('unused-local-test')
            arguments=['host-bundle-runner.py',str(task),str(install),str(saves),'--commit',commit,'--tree',tree]
            previous = Path.cwd()
            try:
                os.chdir(repo)
                with patch.object(sys,'argv',arguments), patch.object(host.bundle,'RemoteZip',side_effect=lambda *args: io.BytesIO(archive.read_bytes())):
                    host.main()
                    with patch.object(host.bundle,'cache_payload',side_effect=AssertionError('accepted payload redownloaded')):
                        host.main()
            finally:
                os.chdir(previous)
            receipts=[p for p in (task/'host-results').glob('*.json')]
            self.assertEqual(len(receipts),1)
            record=json.loads(receipts[0].read_text())
            self.assertEqual(record['passed'],1)
            self.assertTrue(record['binding']['image'].startswith('host:sha256:'))

    def test_real_host_child_reads_bound_fixture_without_changing_it(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            install = Path(os.environ.get('REDGUARD_DIR', directory)).resolve()
            fixture = install / 'ENGLISH.RTX'
            if 'REDGUARD_DIR' not in os.environ:
                fixture.write_bytes(b'synthetic fixture')
            self.assertTrue(fixture.is_file(), 'explicit install fixture must exist')
            before = host.fingerprint(fixture)
            source = root / 'child.c'; executable = root / 'child'
            source.write_text('''#include <stdio.h>
int main(int argc, char **argv) {
    if (argc != 2) return 2;
    FILE *file = fopen(argv[1], "rb");
    if (!file) return 3;
    int value = fgetc(file);
    fclose(file);
    return value == EOF ? 4 : 0;
}
''')
            subprocess.run(['cc', str(source), '-o', str(executable)], check=True)
            entry = dict(role='companion', package='cyrus', target='cyrus', path='child')
            environment = host.child_environment(os.environ, [entry], root)
            identity, output = host.loader_identity([executable], environment)
            self.assertTrue(identity['libraries'])
            self.assertNotIn('not found', output)
            # A separate parent process performs ordinary exec, so the child
            # uses the host interpreter instead of a parent-only loader shim.
            subprocess.run(['python3', '-c',
                            'import os,subprocess,sys; subprocess.run([os.environ["CYRUS_TEST_CYRUS_BIN"],sys.argv[1]],check=True)',
                            str(fixture)], env=environment, check=True)
            self.assertEqual(host.fingerprint(fixture), before)


if __name__ == '__main__':
    unittest.main()
