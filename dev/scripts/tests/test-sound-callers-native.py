#!/usr/bin/env python3
"""Observe an isolated sound_callers example through a paced Pulse monitor."""
import _paths  # noqa: F401  (dev/scripts on sys.path)
import argparse
import array
from harness import exclusive_lock
import json
from pathlib import Path
import subprocess
import time


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('container')
    parser.add_argument('output', type=Path)
    args = parser.parse_args()
    args.output.mkdir(parents=True, exist_ok=True)
    with exclusive_lock(args.output / 'acceptance.lock'):
        results = []
        deadline = time.monotonic() + 85
        while len(results) < 18:
            if time.monotonic() > deadline:
                raise RuntimeError('bounded SOUP output acceptance expired')
            logs = subprocess.check_output(['docker', 'logs', args.container], stderr=subprocess.STDOUT, timeout=5).decode()
            stages = [json.loads(line) for line in logs.splitlines() if line.startswith('{')]
            if len(stages) <= len(results):
                time.sleep(.05)
                continue
            stage = stages[len(results)]
            assert stage['phase'] == len(results) % 9
            assert stage['emitted'] == [4, 1, 1, 2, 0, 1, 1, 1, 0][stage['phase']]
            assert stage['shells'] == (len(results) < 9)
            assert stage['numeric_rejected'] == (stage['phase'] >= 7)
            if stage['phase'] >= 5:
                assert stage['flags'] == [7]
            time.sleep(.2)
            captured = subprocess.run(['docker', 'exec', '-e', 'PULSE_SERVER=unix:/run/pulse/native', args.container,
                'timeout', '2', 'parecord', '--raw', '--format=s16le', '--rate=22050', '--channels=2', '--latency-msec=50', '--device=cyrus.monitor'],
                capture_output=True, timeout=5)
            assert captured.returncode in (0, 124), captured.stderr
            samples = array.array('h', captured.stdout)
            assert len(samples) > 22050, 'insufficient actual output frames'
            energy = sum(x*x for x in samples) / len(samples)
            assert (energy > 64) if stage['expected_channels'] else (energy == 0), (stage, energy)
            results.append({**stage, 'pcm_samples': len(samples), 'mean_square': energy})
            (args.output / 'result.json').write_text(json.dumps({'results': results}, indent=2)+'\n')
        print(json.dumps({'results': results}, indent=2))


if __name__ == '__main__':
    import sys
    if len(sys.argv) == 1:
        print('skipped: requires a running Docker audio fixture and output directory')
    else:
        main()
