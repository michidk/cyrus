#!/usr/bin/env python3
"""Exercise workspace test export and admission without compiling Rust."""
import gzip
import importlib.util
import json
import copy
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

spec = importlib.util.spec_from_file_location('bundle', Path(__file__).parent.with_name('test_bundle.py'))
bundle = importlib.util.module_from_spec(spec)
spec.loader.exec_module(bundle)


class BundleTests(unittest.TestCase):
    def setUp(self):
        self.temporary = tempfile.TemporaryDirectory()
        self.addCleanup(self.temporary.cleanup)
        self.root = Path(self.temporary.name)
        self.target = self.root / 'target'
        self.target.mkdir()
        self.metadata = {'workspace_root': str(self.root / 'source'),
                         'target_directory': str(self.target), 'workspace_members': ['pkg'],
                         'packages': [{'id': 'pkg', 'name': 'cyrus', 'targets': [
                             {'name': 'cyrus', 'kind': ['bin'], 'test': True}]}]}
        self.identity = {'commit': 'a' * 40, 'tree': 'b' * 40, 'repository': 'michidk/cyrus',
                         'run': '1', 'attempt': '1', 'system': 'Linux', 'machine': 'x86_64'}
        self.messages = []
        for name, test in [('deps/cyrus-hash', True), ('cyrus', False)]:
            path = self.target / name
            path.parent.mkdir(exist_ok=True)
            path.write_bytes(b'ELF test fixture ' + name.encode())
            path.chmod(0o755)
            self.messages.append({'reason': 'compiler-artifact', 'package_id': 'pkg',
                                  'target': {'name': 'cyrus', 'kind': ['bin']},
                                  'profile': {'test': test}, 'features': ['original-save-import'],
                                  'executable': str(path), 'filenames': [str(path)]})
        self.messages.append({'reason': 'build-finished', 'success': True})
        self.output = self.root / 'bundle'

    def export(self):
        return bundle.collect(self.messages, self.metadata, self.output, self.identity)

    def add_other_test(self):
        self.metadata['packages'][0]['targets'].append(
            {'name': 'other', 'kind': ['test'], 'test': True})
        path = self.target / 'deps/other-hash'
        path.write_bytes(b'unrelated test')
        path.chmod(0o755)
        self.messages.insert(1, {'reason': 'compiler-artifact', 'package_id': 'pkg',
                                'target': {'name': 'other', 'kind': ['test']},
                                'profile': {'test': True}, 'executable': str(path),
                                'filenames': [str(path)]})

    def test_glibc_ceiling_checks_companions_before_publication(self):
        with patch.object(bundle, 'elf_requirements', return_value=dict(needed=[], versions=['GLIBC_2.43'])):
            with self.assertRaisesRegex(ValueError, 'GLIBC_2.43'):
                bundle.collect(self.messages, self.metadata, self.output, self.identity, glibc_max='2.36')
        self.assertFalse(self.output.exists())
        def requirements(path):
            return dict(needed=[], versions=['GLIBC_2.37' if path.name == 'cyrus' else 'GLIBC_2.35'])
        with patch.object(bundle, 'elf_requirements', side_effect=requirements):
            with self.assertRaisesRegex(ValueError, 'GLIBC_2.37'):
                bundle.collect(self.messages, self.metadata, self.output, self.identity, glibc_max='2.36')
        self.assertFalse(self.output.exists())
        with patch.object(bundle, 'elf_requirements', return_value=dict(needed=[], versions=['GLIBC_2.35'])):
            manifest = bundle.collect(self.messages, self.metadata, self.output, self.identity, glibc_max='2.36')
        self.assertEqual(manifest['glibc_max'], '2.36')

    def test_host_compatibility_rejects_newer_and_unknown_abis(self):
        manifest = self.export()
        manifest['glibc_max'] = '2.36'
        for entry in manifest['files']:
            entry['elf'] = dict(needed=['libc.so.6'], versions=['GLIBC_2.35'])
        bundle.admit_host_abi(manifest, 'Linux', 'x86_64', ('glibc', '2.36'))
        for versions in [['GLIBC_2.43'], ['GLIBC_PRIVATE']]:
            manifest['files'][-1]['elf']['versions'] = versions
            with self.assertRaises(ValueError):
                bundle.admit_host_abi(manifest, 'Linux', 'x86_64', ('glibc', '2.36'))
        manifest['files'][-1]['elf']['versions'] = ['GLIBC_2.35']
        for system, machine, libc in [('Linux', 'aarch64', ('glibc', '2.36')),
                                      ('Linux', 'x86_64', ('musl', '1.2')),
                                      ('Linux', 'x86_64', ('glibc', '2.34'))]:
            with self.assertRaises(ValueError):
                bundle.admit_host_abi(manifest, system, machine, libc)
        del manifest['glibc_max']
        with self.assertRaises(ValueError):
            bundle.admit_host_abi(manifest, 'Linux', 'x86_64', ('glibc', '2.36'))

    def test_selected_bundle_roundtrip_retains_identity_and_runtime_companions(self):
        self.add_other_test()
        library = self.target / 'libfixture.so'
        library.write_bytes(b'synthetic shared runtime')
        self.messages.insert(0, {'reason': 'compiler-artifact', 'package_id': 'dependency',
                                'target': {'name': 'runtime', 'kind': ['cdylib']},
                                'profile': {'test': False}, 'filenames': [str(library)]})
        manifest = bundle.collect(self.messages, self.metadata, self.output,
                                  self.identity, selectors=['cyrus:cyrus'])
        self.assertEqual(manifest['selection'], ['cyrus:cyrus'])
        self.assertEqual({entry['path'] for entry in manifest['files']},
                         {'cyrus', 'deps/cyrus-hash', 'libfixture.so'})
        self.assertEqual(bundle.admit(self.output, 'a' * 40, 'b' * 40,
                                      'Linux', 'x86_64'), manifest)
        destination = self.root / 'selected-extract'
        bundle.extract(self.output, manifest, destination)
        self.assertTrue((destination / 'cyrus').is_file())
        self.assertEqual((destination / 'libfixture.so').read_bytes(), library.read_bytes())
        self.assertFalse((destination / 'deps/other-hash').exists())
        with self.assertRaisesRegex(ValueError, 'absent'):
            bundle.extract(self.output, manifest, self.root / 'missing', test='deps/other-hash')

    def test_package_selection_includes_every_test_target(self):
        self.add_other_test()
        manifest = bundle.collect(self.messages, self.metadata, self.output,
                                  self.identity, selectors=['cyrus', 'cyrus'])
        self.assertEqual(manifest['selection'], ['cyrus'])
        self.assertEqual({entry['target'] for entry in manifest['files']
                          if entry['role'] == 'test'}, {'cyrus', 'other'})

    def test_selection_still_requires_complete_build_and_exact_targets(self):
        self.add_other_test()
        missing = [m for m in self.messages if m.get('target', {}).get('name') != 'other']
        with self.assertRaisesRegex(ValueError, 'incomplete'):
            bundle.collect(missing, self.metadata, self.output, self.identity,
                           selectors=['cyrus:cyrus'])
        for selector in ['missing', ':cyrus', 'cyrus:', 'cyrus:other:extra']:
            with self.subTest(selector=selector), self.assertRaises(ValueError):
                bundle.collect(self.messages, self.metadata, self.output, self.identity,
                               selectors=[selector])
            self.assertFalse(self.output.exists())

    def test_runtime_mounts_preserve_read_only_sibling_media_without_copying(self):
        installed = self.root / 'installed/Redguard'
        installed.mkdir(parents=True)
        (installed.parent / 'game.gog').write_bytes(b'synthetic media placeholder')
        (installed.parent / 'game.ins').write_text('synthetic cue placeholder')
        for name in ('CDROM', 'Soundtrack', 'DOSBOX'):
            (installed.parent / name).mkdir()
        before = sorted(str(path) for path in self.root.rglob('*'))
        plan = bundle.runtime_install_mounts(installed, '/producer/source')
        self.assertEqual(len(plan), 6)
        self.assertEqual(plan[0], {'source': str(installed),
                                  'destination': '/producer/source/redguard', 'read_only': True})
        for mount in plan[1:]:
            self.assertTrue(mount['read_only'])
            self.assertEqual(Path(mount['source']).name, Path(mount['destination']).name)
            self.assertEqual(Path(mount['destination']).parent, Path('/producer/source'))
        self.assertEqual(before, sorted(str(path) for path in self.root.rglob('*')))

    def test_runtime_mounts_accept_missing_optional_media_and_resolve_install_link(self):
        installed = self.root / 'actual/Redguard'
        installed.mkdir(parents=True)
        link = self.root / 'redguard'
        link.symlink_to(installed, target_is_directory=True)
        plan = bundle.runtime_install_mounts(link, '/producer/source')
        self.assertEqual(len(plan), 1)
        self.assertEqual(plan[0]['source'], str(installed))

    def test_runtime_mounts_reject_missing_install_and_relative_destination(self):
        with self.assertRaises(ValueError):
            bundle.runtime_install_mounts(self.root / 'missing', '/producer/source')
        with self.assertRaises(ValueError):
            bundle.runtime_install_mounts(self.root, 'relative/source')

    def test_installed_output_rejects_missing_fixture_skips(self):
        for output in [
            "skipped: no original save supplied with CYRUS_ORIGINAL_SAVE",
            "SKIP original subset: no original slots installed",
            "skipped: no CD-edition install (REDGUARD_CD_DIR)",
            "test import ... SKIP retained runtime admission: missing slot\n ok",
        ]:
            with self.subTest(output=output), self.assertRaisesRegex(ValueError, "skipped"):
                bundle.require_installed_output(output)
        bundle.require_installed_output("test skip_startup_preserves_controls ... ok\n1 passed")

    def test_installed_receipt_reuse_rechecks_source_runtime_and_output(self):
        manifest = self.export()
        entry = next(f for f in manifest['files'] if f['role'] == 'test')
        log = self.root / 'installed.log'
        log.write_text('test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.1s\n')
        receipt = dict(accepted=True, commit=self.identity['commit'], tree=self.identity['tree'],
                       original_manifest_sha256='c' * 64, sha256=entry['sha256'],
                       image='runtime@sha256:fixed',
                       **{phase: dict(exit=0, log=str(log)) for phase in ('loader', 'list', 'tests')})
        def admit(value):
            bundle.admit_installed_receipt(
                value, manifest, entry, 'c' * 64, 'runtime@sha256:fixed')
        admit(receipt)
        for key, value in [('accepted', False), ('commit', 'd' * 40), ('tree', 'd' * 40),
                           ('sha256', 'd' * 64), ('original_manifest_sha256', 'd' * 64),
                           ('image', 'different-runtime')]:
            with self.subTest(key=key), self.assertRaises(ValueError):
                admit(dict(receipt, **{key: value}))
        for phase in ('loader', 'list', 'tests'):
            changed = copy.deepcopy(receipt)
            changed[phase]['exit'] = 1
            with self.subTest(phase=phase), self.assertRaises(ValueError):
                admit(changed)
        with self.assertRaisesRegex(ValueError, 'manifest'):
            bundle.admit_installed_receipt(receipt, manifest, dict(entry, target='foreign'),
                                           'c' * 64, 'runtime@sha256:fixed')
        missing_phase = dict(receipt)
        del missing_phase['list']
        with self.assertRaises(ValueError):
            admit(missing_phase)
        log.write_text('libcompanion.so => not found\n')
        with self.assertRaisesRegex(ValueError, 'missing library'):
            admit(receipt)
        log.write_text('skipped: no original save supplied with CYRUS_ORIGINAL_SAVE\n'
                       'test result: ok. 1 passed; 0 failed;\n')
        with self.assertRaisesRegex(ValueError, 'skipped'):
            admit(receipt)
        log.write_text('running 1 test\n')
        with self.assertRaisesRegex(ValueError, 'summary'):
            admit(receipt)
        log.unlink()
        with self.assertRaises(ValueError):
            admit(receipt)

    def test_roundtrip_includes_companion_and_exact_identity(self):
        manifest = self.export()
        admitted = bundle.admit(self.output, 'a' * 40, 'b' * 40, 'Linux', 'x86_64')
        self.assertEqual(manifest, admitted)
        self.assertEqual({entry['role'] for entry in admitted['files']}, {'test', 'companion'})
        self.assertEqual(admitted['files'][0]['features'], ['original-save-import'])
        destination = self.root / 'extract'
        bundle.extract(self.output, admitted, destination)
        self.assertEqual((destination / 'cyrus').read_bytes(), (self.target / 'cyrus').read_bytes())
        self.assertTrue((destination / 'deps/cyrus-hash').stat().st_mode & 0o111)

    def test_rejects_incomplete_failed_or_escaping_build_without_publication(self):
        for mutation in ('missing', 'failed', 'escape', 'symlink'):
            with self.subTest(mutation=mutation):
                original = json.loads(json.dumps(self.messages))
                if mutation == 'missing':
                    self.messages.pop(0)
                elif mutation == 'failed':
                    self.messages[-1]['success'] = False
                elif mutation == 'escape':
                    self.messages[0]['executable'] = str(self.root / 'outside')
                else:
                    path = self.target / 'deps/cyrus-hash'
                    path.unlink()
                    path.symlink_to(self.target / 'cyrus')
                with self.assertRaises((ValueError, OSError)):
                    self.export()
                self.assertFalse(self.output.exists())
                self.messages = original

    def test_same_named_lib_bin_and_dependency_runtime_are_all_retained(self):
        self.metadata['packages'][0]['targets'].append(
            {'name': 'cyrus', 'kind': ['lib'], 'test': True})
        library_test = self.target / 'deps/cyrus-lib'
        library_test.write_bytes(b'library test')
        library_test.chmod(0o755)
        self.messages.insert(0, dict(self.messages[0], executable=str(library_test),
                                    target={'name': 'cyrus', 'kind': ['lib']}))
        shared = self.target / 'deps/libcompanion.so'
        shared.write_bytes(b'runtime library')
        self.messages.insert(0, {'reason': 'compiler-artifact', 'package_id': 'dependency',
                                'target': {'name': 'companion', 'kind': ['dylib']},
                                'profile': {'test': False}, 'executable': None,
                                'filenames': [str(shared)]})
        manifest = self.export()
        self.assertEqual(len(manifest['files']), 4)
        self.assertEqual(sum(f['role'] == 'test' for f in manifest['files']), 2)
        self.assertEqual(sum(f['role'] == 'runtime' for f in manifest['files']), 1)
        destination = self.root / 'one-test'
        bundle.extract(self.output, manifest, destination, 'cyrus', 'deps/cyrus-lib')
        self.assertTrue((destination / 'deps/cyrus-lib').is_file())
        self.assertFalse((destination / 'deps/cyrus-hash').exists())
        self.assertTrue((destination / 'cyrus').is_file())
        with self.assertRaises(ValueError):
            bundle.extract(self.output, manifest, self.root / 'absent', test='missing')
        with self.assertRaises(ValueError):
            bundle.extract(self.output, manifest, self.root / 'absent', package='missing')

    def test_non_test_examples_are_not_runtime_companions(self):
        example = self.target / 'examples/large-example'
        example.parent.mkdir()
        example.write_bytes(b'not required by libtest')
        example.chmod(0o755)
        self.messages.insert(0, {'reason': 'compiler-artifact', 'package_id': 'pkg',
                                'target': {'name': 'example', 'kind': ['example']},
                                'profile': {'test': False}, 'executable': str(example)})
        manifest = self.export()
        self.assertEqual(len(manifest['files']), 2)
        self.assertFalse(any(f['path'] == 'examples/large-example' for f in manifest['files']))

    def test_integration_tests_require_reported_binary_companion(self):
        self.metadata['packages'][0]['targets'].append(
            {'name': 'integration', 'kind': ['test'], 'test': True})
        self.messages.pop(1)
        with self.assertRaisesRegex(ValueError, 'companions'):
            self.export()
        self.assertFalse(self.output.exists())

    def test_failed_stream_does_not_publish_receipt_or_replace_existing_bundle(self):
        for error in (OSError(28, 'full'), KeyboardInterrupt()):
            with patch.object(bundle, 'copy_payload', side_effect=error):
                with self.assertRaises(type(error)):
                    self.export()
            self.assertFalse(self.output.exists())
            self.assertEqual(list(self.root.glob('.bundle-*')), [])
        self.export()
        before = (self.output / 'manifest.json').read_bytes()
        with self.assertRaises(FileExistsError):
            self.export()
        self.assertEqual(before, (self.output / 'manifest.json').read_bytes())

    def test_admission_rejects_identity_platform_missing_and_tampered_payloads(self):
        manifest = self.export()
        for arguments in [('c' * 40, 'b' * 40, 'Linux', 'x86_64'),
                          ('a' * 40, 'c' * 40, 'Linux', 'x86_64'),
                          ('a' * 40, 'b' * 40, 'Linux', 'aarch64')]:
            with self.assertRaises(ValueError):
                bundle.admit(self.output, *arguments)
        payload = self.output / manifest['files'][0]['payload']
        with gzip.open(payload, 'wb') as stream:
            stream.write(b'tampered')
        with self.assertRaises((ValueError, OSError)):
            bundle.admit(self.output, 'a' * 40, 'b' * 40, 'Linux', 'x86_64')
        payload.unlink()
        with self.assertRaises((ValueError, OSError)):
            bundle.admit(self.output, 'a' * 40, 'b' * 40, 'Linux', 'x86_64')

    def test_admission_rejects_traversal_and_duplicates(self):
        self.export()
        path = self.output / 'manifest.json'
        original = json.loads(path.read_text())
        for mutation in ('path', 'payload', 'duplicate'):
            manifest = json.loads(json.dumps(original))
            if mutation == 'duplicate':
                manifest['files'].append(manifest['files'][0])
            else:
                manifest['files'][0][mutation] = '../outside'
            path.write_text(json.dumps(manifest))
            with self.assertRaises(ValueError):
                bundle.admit(self.output, 'a' * 40, 'b' * 40, 'Linux', 'x86_64')


if __name__ == '__main__':
    unittest.main()
