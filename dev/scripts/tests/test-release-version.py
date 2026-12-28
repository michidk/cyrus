#!/usr/bin/env python3
"""Exercise the release workflow's lockfile refresh and signed publication."""
import base64
from contextlib import chdir
import json
import os
from pathlib import Path
import subprocess
import tempfile
import textwrap
import unittest
from unittest.mock import patch


WORKFLOW = Path(__file__).resolve().parents[3] / '.github/workflows/bump-version.yml'


def run_block(name):
    step = WORKFLOW.read_text().split(f'- name: {name}\n', 1)[1]
    step = step.split('\n      - name:', 1)[0]
    return textwrap.dedent(step.split('        run: |\n', 1)[1])


class ReleaseVersionTest(unittest.TestCase):
    def test_version_bump_refreshes_each_isolated_mod_without_upgrading_dependencies(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            bindir = root / 'bin'
            bindir.mkdir()
            cargo = bindir / 'cargo'
            cargo.write_text('''#!/usr/bin/env python3
import json
from pathlib import Path
import sys

arguments = sys.argv[1:]
with open('calls.jsonl', 'a') as calls:
    calls.write(json.dumps(arguments) + '\\n')
if arguments[0] == 'metadata':
    version = Path('version').read_text() if Path('version').exists() else '1.0.0'
    print(json.dumps({'packages': [{'name': 'cyrus', 'version': version,
          'manifest_path': str(Path.cwd() / 'crates/cyrus/Cargo.toml')}]}))
elif arguments[0] == 'set-version':
    Path('version').write_text(arguments[-1])
elif arguments[0] == 'update':
    assert arguments[:2] == ['update', '--workspace']
    manifest = Path(arguments[arguments.index('--manifest-path') + 1]) if '--manifest-path' in arguments else Path('Cargo.toml')
    manifest.with_name('Cargo.lock').write_text(Path('version').read_text())
else:
    raise SystemExit('unexpected cargo command')
''')
            cargo.chmod(0o755)
            manifests = ['Cargo.toml', 'mods/actor-info/Cargo.toml', 'mods/mod with spaces/Cargo.toml']
            for name in manifests:
                manifest = root / name
                manifest.parent.mkdir(parents=True, exist_ok=True)
                manifest.touch()
                manifest.with_name('Cargo.lock').write_text('1.0.0')
            (root / 'mods/data-only').mkdir()
            environment = dict(os.environ, PATH=f'{bindir}:{os.environ["PATH"]}',
                               GITHUB_WORKSPACE=str(root), VERSION='1.0.1')
            subprocess.run(['bash', '-euo', 'pipefail', '-c', run_block(
                'Update package version without upgrading dependencies')],
                cwd=root, env=environment, check=True)
            for name in manifests:
                self.assertEqual((root / name).with_name('Cargo.lock').read_text(), '1.0.1')
            calls = [json.loads(line) for line in (root / 'calls.jsonl').read_text().splitlines()]
            updates = [call for call in calls if call[0] == 'update']
            self.assertEqual(len(updates), len(manifests))
            self.assertTrue(all(call[:2] == ['update', '--workspace'] for call in updates))

    def test_signed_version_commit_includes_changed_mod_lockfiles(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            def git(*arguments):
                return subprocess.check_output(['git', *arguments], cwd=root, text=True)
            git('init', '-q')
            paths = ['Cargo.toml', 'Cargo.lock', 'mods/actor-info/Cargo.lock']
            for name in paths:
                path = root / name
                path.parent.mkdir(parents=True, exist_ok=True)
                path.write_text('before')
            git('add', '.')
            initial_tree = git('write-tree').strip()
            for name in paths:
                (root / name).write_text('after')
            previous_head = 'a' * 40
            published_head = 'b' * 40
            trailers = ['Co-authored-by: Michael Lohr <michael@lohr.dev>',
                        'Co-authored-by: Codex <codex@openai.com>']
            requests = []
            original_check_output = subprocess.check_output

            def check_output(arguments, **kwargs):
                if arguments[:3] == ['git', 'rev-parse', 'HEAD']:
                    return previous_head + '\n'
                if arguments[:2] == ['git', 'diff']:
                    arguments = [initial_tree if argument == 'HEAD' else argument for argument in arguments]
                    return original_check_output(arguments, cwd=root, **kwargs)
                payload = json.loads(kwargs['input']) if kwargs.get('input') else None
                requests.append((arguments, payload))
                if arguments[2] == 'graphql':
                    return json.dumps({'data': {'createCommitOnBranch': {'commit': {'oid': published_head}}}})
                if arguments[2].endswith('/commits/' + published_head):
                    return json.dumps({'commit': {'verification': {'verified': True},
                                                 'message': '\n'.join(trailers)}})
                return '{}'

            code = run_block('Publish signed version commit and tag').split('\n', 1)[1].rsplit('\nPYCOMMIT', 1)[0]
            environment = dict(GH_REPO='example/cyrus', VERSION='1.0.1', DEFAULT_BRANCH='main',
                               CO_AUTHORS=json.dumps([trailer.removeprefix('Co-authored-by: ') for trailer in trailers]),
                               GITHUB_STEP_SUMMARY=str(root / 'summary'))
            with chdir(root), patch.dict(os.environ, environment), \
                    patch('subprocess.check_output', side_effect=check_output):
                exec(compile(code, str(WORKFLOW), 'exec'), {})
            publication = requests[0][1]['variables']['input']
            self.assertEqual(publication['expectedHeadOid'], previous_head)
            self.assertEqual({entry['path'] for entry in publication['fileChanges']['additions']}, set(paths))
            self.assertTrue(all(base64.b64decode(entry['contents']) == b'after'
                                for entry in publication['fileChanges']['additions']))
            self.assertEqual(publication['message']['body'], '\n'.join(trailers))
            self.assertEqual(requests[-1][1], {'ref': 'refs/tags/v1.0.1', 'sha': published_head})


if __name__ == '__main__':
    unittest.main()
