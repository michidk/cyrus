#!/usr/bin/env python3
"""Renderer report admission through existing log and public control contracts."""
import _paths  # noqa: F401  (dev/scripts on sys.path)
import importlib.util
import json
import os
import subprocess
import sys
import tempfile
from unittest.mock import patch
from pathlib import Path
import unittest

spec = importlib.util.spec_from_file_location('renderer_report', Path(__file__).parent.with_name('renderer-report.py'))
report = importlib.util.module_from_spec(spec)
spec.loader.exec_module(report)

LOG = '''INFO cyrus_app::logging: cyrus 1.12.0 on windows/x86_64, pid 42
INFO bevy_render::renderer: AdapterInfo { name: "Example GPU", vendor: 123, device: 456, device_type: DiscreteGpu, driver: "driver", driver_info: "1.2.3", backend: Dx12 }
'''


FAKE_GAME = r'''import json,os,socket,sys
from pathlib import Path
port=int(sys.argv[sys.argv.index('--control')+1].rsplit(':',1)[1])
backend=os.environ.get('FAKE_BACKEND', 'Vulkan' if os.environ.get('WGPU_BACKEND')=='vulkan' else 'Dx12')
log_dir=Path(sys.argv[sys.argv.index('--log-dir')+1]);log_dir.mkdir()
log=(log_dir/'cyrus.2026-11-30.log').open('w')
print(f'INFO cyrus_app::logging: cyrus 1.12.0 on windows/x86_64, pid {os.getpid()}', file=log, flush=True)
print('INFO bevy_render::renderer: AdapterInfo { name: "Example GPU", vendor: 123, device: 456, device_type: DiscreteGpu, driver: "driver", driver_info: "1.2.3", backend: '+backend+' }', file=log, flush=True)
fidelity={'textures':'modern','lighting':'modern','fog':'modern','sky':'modern'}
clock=0
with socket.socket() as listener:
    listener.bind(('127.0.0.1',port));listener.listen()
    while True:
        with listener.accept()[0] as connection, connection.makefile('rw') as stream:
            message=json.loads(stream.readline());command=message['cmd'];kind=command['type']
            with open('commands.jsonl','a') as log:log.write(json.dumps(command)+'\n')
            if kind=='state':
                clock+=0 if os.environ.get('FAKE_STALLED') else .25
                result={'state':'InGame','scene_ready':True,'scene':'START',
                        'clock':{'game_seconds':clock},'fidelity':fidelity,
                        'flycam':{'position':[1,2,3],'rotation':[0,0,0,1]}}
            elif kind=='set_fidelity':
                fidelity[command['area']]=command['mode'];result=fidelity
            elif kind=='capture_gameplay_frame':
                Path(command['path']).write_bytes(b'\x89PNG\r\n\x1a\n')
                result={'captured':True,'boundary':{'scene':'START','game_seconds':clock,'render_frame':7}}
            else: raise RuntimeError(kind)
            stream.write(json.dumps({'id':message['id'],'ok':True,'result':result})+'\n');stream.flush()
'''


class RendererReport(unittest.TestCase):
    def test_reuses_selected_adapter_log_and_requires_this_process(self):
        identity = report.log_identity(LOG, 42)
        self.assertEqual(identity['release'], '1.12.0')
        self.assertEqual(identity['platform'], 'windows/x86_64')
        self.assertEqual(identity['adapter']['name'], 'Example GPU')
        self.assertEqual(identity['adapter']['driver_info'], '1.2.3')
        self.assertEqual(identity['adapter']['backend'], 'Dx12')
        for text, pid in [(LOG, 99), (LOG.replace('driver_info:', 'missing:'), 42),
                          (LOG + LOG, 42), ('', 42)]:
            with self.subTest(text=text, pid=pid), self.assertRaises(ValueError):
                report.log_identity(text, pid)

    def capture(self, root, backend='default', faithful=None, timeout=5):
        game = root / 'fake-game.py'
        game.write_text(FAKE_GAME)
        install = root / 'install'
        install.mkdir(exist_ok=True)
        config = root / 'config'
        config.mkdir(exist_ok=True)
        (config / 'settings.toml').write_text('scene = "ISLAND"\n')
        output = root / 'report'
        argv = ['renderer-report.py', '--binary', str(game), '--install', str(install),
                '--config', str(config), '--output', str(output), '--backend', backend,
                '--timeout', str(timeout), '--game-seconds', '.5']
        if faithful:
            argv += ['--faithful-area', faithful]
        real_launch = subprocess.Popen
        processes = []

        def launch(command, **kwargs):
            self.assertEqual(command[0], str(game))
            self.assertEqual(kwargs['env']['CYRUS_CONFIG_DIR'], str(config))
            self.assertEqual(kwargs['env']['REDGUARD_DIR'], str(install))
            self.assertEqual(kwargs['env'].get('WGPU_BACKEND'), 'vulkan' if backend == 'vulkan' else None)
            child = real_launch([sys.executable, *command], **kwargs)
            processes.append(child)
            return child

        try:
            with patch.object(sys, 'argv', argv), patch.object(report.subprocess, 'Popen', side_effect=launch):
                report.main()
        finally:
            self.assertTrue(all(child.poll() is not None for child in processes))
            self.assertFalse(list(install.iterdir()), 'install must remain read-only')
        return json.loads((output / 'report.json').read_text()), root / 'commands.jsonl'

    def test_cli_binds_each_isolated_comparison_to_runtime_config_and_image(self):
        for backend in ('default', 'vulkan'):
            for faithful in (None, 'textures', 'lighting'):
                with self.subTest(backend=backend, faithful=faithful), tempfile.TemporaryDirectory() as temp:
                    root = Path(temp)
                    # An inherited forced backend must not masquerade as default.
                    with patch.dict(os.environ, {'WGPU_BACKEND':'gl'}):
                        result, commands = self.capture(root, backend, faithful)
                    self.assertEqual(result['phase'], 'captured')
                    self.assertEqual(result['identity']['adapter']['backend'],
                                     'Vulkan' if backend == 'vulkan' else 'Dx12')
                    self.assertEqual(result['binary_sha256'], report.file_hash(root / 'fake-game.py'))
                    self.assertEqual(result['image_sha256'], report.file_hash(root / 'report/frame.png'))
                    self.assertEqual(result['settings_sha256'], report.file_hash(root / 'config/settings.toml'))
                    self.assertEqual((root / 'report/settings.toml').read_bytes(), (root / 'config/settings.toml').read_bytes())
                    self.assertEqual(result['process_log_sha256'], report.file_hash(root / 'report/process.log'))
                    self.assertEqual(result['game_logs']['cyrus.2026-11-30.log'],
                                     report.file_hash(root / 'report/logs/cyrus.2026-11-30.log'))
                    fidelity = result['before_capture']['fidelity']
                    self.assertEqual(fidelity['textures'], 'faithful' if faithful == 'textures' else 'modern')
                    self.assertEqual(fidelity['lighting'], 'faithful' if faithful == 'lighting' else 'modern')
                    self.assertEqual(fidelity['fog'], 'modern')
                    operations = [json.loads(line) for line in commands.read_text().splitlines()]
                    self.assertEqual([op for op in operations if op['type']=='set_fidelity'],
                                     [dict(type='set_fidelity', area=faithful, mode='faithful')] if faithful else [])

    def test_wrong_selected_backend_retains_failure_and_stops_child(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            with patch.dict(os.environ, {'FAKE_BACKEND':'Gl'}), self.assertRaisesRegex(ValueError, 'different backend'):
                self.capture(root, 'vulkan')
            result = json.loads((root / 'report/report.json').read_text())
            self.assertEqual(result['phase'], 'failed')
            self.assertTrue((root / 'report/process.log').exists())

    def test_stalled_game_clock_is_not_a_completed_comparison(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            with patch.dict(os.environ, {'FAKE_STALLED':'1'}), self.assertRaises(TimeoutError):
                self.capture(root, timeout=.3)
            result = json.loads((root / 'report/report.json').read_text())
            self.assertEqual(result['phase'], 'failed')
            self.assertFalse((root / 'report/frame.png').exists())

    def test_existing_output_is_never_overwritten(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            (root / 'report').mkdir()
            marker = root / 'report/report.json'
            marker.write_text('keep')
            with self.assertRaises(FileExistsError):
                self.capture(root)
            self.assertEqual(marker.read_text(), 'keep')

    def test_tcp_module_import_does_not_require_unix_locking(self):
        import builtins
        real_import = builtins.__import__
        def import_module(name, *args, **kwargs):
            if name == 'fcntl':
                raise ImportError('unavailable on Windows')
            return real_import(name, *args, **kwargs)
        spec = importlib.util.spec_from_file_location('portable_harness', Path(__file__).parent.with_name('harness.py'))
        with patch('builtins.__import__', side_effect=import_module):
            module = importlib.util.module_from_spec(spec)
            spec.loader.exec_module(module)
        self.assertTrue(callable(module.control_response))


if __name__ == '__main__':
    unittest.main()
