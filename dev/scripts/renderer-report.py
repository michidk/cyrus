#!/usr/bin/env python3
"""Capture one bounded renderer diagnostic using existing native logs and control."""
import argparse
import hashlib
import json
import math
import os
from pathlib import Path
import re
import socket
import subprocess
import time

from harness import control_response


def file_hash(path):
    checksum = hashlib.sha256()
    with path.open('rb') as stream:
        for block in iter(lambda: stream.read(1024 * 1024), b''):
            checksum.update(block)
    return checksum.hexdigest()


def log_identity(text, pid):
    """Require this launch's announcement and exactly one selected Bevy adapter."""
    text = re.sub(r'\x1b\[[0-9;]*m', '', text)
    starts = re.findall(r'cyrus (\S+) on (\S+), pid (\d+)', text)
    adapters = re.findall(r'bevy_render::renderer:\s*(AdapterInfo \{[^\n]+\})', text)
    if len(starts) != 1 or int(starts[0][2]) != pid or len(adapters) != 1:
        raise ValueError('expected this process announcement and one selected AdapterInfo')
    adapter = {}
    for field in ('name', 'vendor', 'device', 'device_type', 'driver', 'driver_info', 'backend'):
        match = re.search(r'\b' + field + r': ("(?:\\.|[^"\\])*"|[^,}]+)', adapters[0])
        if not match:
            raise ValueError(f'AdapterInfo is missing {field}')
        value = match[1].strip()
        adapter[field] = json.loads(value) if value.startswith('"') else value
    return dict(release=starts[0][0], platform=starts[0][1], adapter=adapter,
                adapter_log=adapters[0])


def run(args):
    binary, install, config, output = (path.resolve() for path in
                                      (args.binary, args.install, args.config, args.output))
    for path in (config, output):
        if path == install or install in path.parents:
            raise ValueError('diagnostic config/output must be outside the read-only install')
    if not binary.is_file() or not install.is_dir():
        raise ValueError('an existing executable and linked install are required')
    if any(not math.isfinite(value) or value <= 0 for value in (args.timeout, args.game_seconds)):
        raise ValueError('timeout and game-seconds must be finite and positive')
    output.mkdir(parents=True, exist_ok=False)
    config.mkdir(parents=True, exist_ok=True)
    settings = config / 'settings.toml'
    settings_data = settings.read_bytes() if settings.exists() else None
    if settings_data is not None:
        (output / 'settings.toml').write_bytes(settings_data)
    environment = dict(os.environ, CYRUS_CONFIG_DIR=str(config), REDGUARD_DIR=str(install), NO_COLOR='1')
    environment.pop('WGPU_BACKEND', None)
    if args.backend == 'vulkan':
        environment['WGPU_BACKEND'] = 'vulkan'
    with socket.socket() as listener:
        listener.bind(('127.0.0.1', 0))
        port = listener.getsockname()[1]
    command = [str(binary), '--install', str(install), '--scene', 'START', '--mode', 'modern',
               '--control', f'127.0.0.1:{port}', '--log', 'off', '--log-file', 'info',
               '--log-dir', str(output / 'logs')]
    receipt = dict(schema=1, phase='starting', binary=str(binary), binary_sha256=file_hash(binary),
                   command=command, cwd=str(binary.parent), config=str(config), install=str(install),
                   settings_sha256=hashlib.sha256(settings_data).hexdigest() if settings_data is not None else None,
                   requested_backend=args.backend, faithful_area=args.faithful_area,
                   environment={key: value for key, value in environment.items()
                                if key.startswith('WGPU_') or key in ('VK_ICD_FILENAMES', 'VK_DRIVER_FILES')})

    def save():
        temporary = output / 'report.json.tmp'
        temporary.write_text(json.dumps(receipt, indent=2) + '\n', encoding='utf-8')
        temporary.replace(output / 'report.json')

    save()
    process = None
    try:
        with (output / 'process.log').open('x', encoding='utf-8') as log:
            process = subprocess.Popen(command, cwd=binary.parent, env=environment, stdout=log, stderr=log)
            receipt['pid'] = process.pid
            save()
            deadline = time.monotonic() + args.timeout

            def request(kind, **fields):
                remaining = deadline - time.monotonic()
                if remaining <= 0:
                    raise TimeoutError('renderer diagnostic reached its deadline')
                reply = control_response(port, dict(type=kind, **fields), timeout=remaining,
                                         connect_timeout=min(1, remaining))
                if not reply.get('ok'):
                    raise RuntimeError(f'{kind}: {reply.get("error", reply)}')
                return reply['result']

            def ready():
                while time.monotonic() < deadline:
                    if process.poll() is not None:
                        raise RuntimeError(f'game exited {process.returncode}; inspect process.log')
                    try:
                        state = request('state')
                    except (ConnectionError, OSError):
                        time.sleep(.05)
                        continue
                    if state.get('state') == 'InGame' and state.get('scene_ready') and state.get('clock'):
                        if state.get('scene', '').upper() != 'START':
                            raise ValueError('renderer diagnostic requires START')
                        return state
                    time.sleep(.05)
                raise TimeoutError('START did not become ready before the deadline')

            initial = ready()
            receipt['initial_state'] = initial
            # All runs start Modern. Change only the requested comparison area.
            if args.faithful_area:
                request('set_fidelity', area=args.faithful_area, mode='faithful')
            target = initial['clock']['game_seconds'] + args.game_seconds
            while True:
                state = ready()
                expected = {'textures': 'modern', 'lighting': 'modern'}
                if args.faithful_area:
                    expected[args.faithful_area] = 'faithful'
                if any(state['fidelity'][area] != mode for area, mode in expected.items()):
                    raise ValueError('observed fidelity differs from requested comparison')
                if state['clock']['game_seconds'] >= target:
                    break
                time.sleep(.05)
            receipt['before_capture'] = state
            save()
            image = output / 'frame.png'
            frame = request('capture_gameplay_frame', path=str(image))
            if not frame.get('captured') or not image.is_file() or not image.stat().st_size:
                raise ValueError('public frame capture did not produce its image')
            boundary = frame['boundary']
            if boundary.get('scene', '').upper() != 'START' or boundary.get('game_seconds', -1) < target:
                raise ValueError('captured frame is outside the observed START progress window')
            receipt.update(capture=frame, image_sha256=file_hash(image), after_capture=request('state'))
    except BaseException as error:
        receipt.update(phase='failed', error=str(error))
        raise
    finally:
        if process is not None:
            process.terminate()
            try:
                process.wait(timeout=5)
            except subprocess.TimeoutExpired:
                process.kill()
                process.wait(timeout=5)
        receipt['process_log_sha256'] = file_hash(output / 'process.log') if (output / 'process.log').exists() else None
        receipt['game_logs'] = {path.name: file_hash(path) for path in sorted((output / 'logs').glob('cyrus.*.log'))}
        save()
    try:
        log_text = '\n'.join((output / 'logs' / name).read_text(encoding='utf-8') for name in receipt['game_logs'])
        receipt['identity'] = log_identity(log_text, process.pid)
        if args.backend == 'vulkan' and receipt['identity']['adapter']['backend'] != 'Vulkan':
            raise ValueError('Vulkan requested but a different backend was selected')
        final_settings = file_hash(settings) if settings.exists() else None
        if final_settings != receipt['settings_sha256']:
            raise ValueError('settings changed during capture')
        if file_hash(binary) != receipt['binary_sha256']:
            raise ValueError('executable changed during capture')
        receipt['phase'] = 'captured'
    except Exception as error:
        receipt.update(phase='failed', error=str(error))
        raise
    finally:
        save()
    return receipt


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--binary', type=Path, required=True)
    parser.add_argument('--install', type=Path, required=True)
    parser.add_argument('--config', type=Path, required=True, help='local config/cache directory, outside the install')
    parser.add_argument('--output', type=Path, required=True, help='new directory for this one run')
    parser.add_argument('--backend', choices=['default', 'vulkan'], required=True)
    parser.add_argument('--faithful-area', choices=['textures', 'lighting'])
    parser.add_argument('--timeout', type=float, default=180, help='whole-run deadline, including preparation')
    parser.add_argument('--game-seconds', type=float, default=.5)
    args = parser.parse_args()
    run(args)
    print(args.output / 'report.json')


if __name__ == '__main__':
    main()
