#!/usr/bin/env python3
"""Exercise completed WAV admission through the original recorder command."""
import contextlib
import io
import json
import os
from pathlib import Path
import runpy
import subprocess
import sys
import tempfile
import unittest
import wave
from unittest.mock import patch


class WaveAdmission(unittest.TestCase):
    def capture(self, mode, minimum_seconds=0, reader_delay=0):
        # Recorder time and fake process startup must not consume a wall-clock
        # watchdog. WAV admission still reads the real files written at stop.
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            events = root / 'events.json'
            events.write_text('[]')
            reader = root / 'reader.py'
            recording = root / 'recording.wav'

            def write_recording():
                with wave.open(str(recording), 'wb') as output:
                    output.setparams((2, 2, 48000, 0, 'NONE', 'not compressed'))
                    output.writeframes(bytes(480 * 4) if mode != 'empty' else b'')
                if mode == 'ambiguous':
                    (root / 'other.wav').write_bytes(recording.read_bytes())
                if mode == 'truncated':
                    recording.write_bytes(recording.read_bytes()[:-4])

            if mode == 'stale':
                write_recording()
            now = 0.0
            calls = []
            sleeps = []
            toggles = 0

            def sleep(seconds):
                nonlocal now
                sleeps.append(seconds)
                now += seconds

            def run(command, **kwargs):
                nonlocal toggles, now
                self.assertEqual(kwargs['env']['DISPLAY'], ':1')
                if command == [sys.executable, str(reader)]:
                    calls.append('reader')
                    now += reader_delay
                    return subprocess.CompletedProcess(command, 0,
                        '{"counters":{"mainloop_frame":401}}', '')
                self.assertEqual(command, ['xdotool', 'keydown', 'Shift_L',
                    'keydown', 'Alt_L', 'key', 'w', 'keyup', 'Alt_L', 'keyup', 'Shift_L'])
                self.assertTrue(kwargs['check'])
                toggles += 1
                calls.append('start' if toggles == 1 else 'stop')
                if toggles == 2 and mode not in ('missing', 'stale'):
                    write_recording()
                return subprocess.CompletedProcess(command, 0)

            inner = Path(__file__).parent.with_name('original-capture-inner.py')
            stdout, stderr = io.StringIO(), io.StringIO()
            code = 0
            real_exists = os.path.exists

            def exists(path):
                # Hooks and clock loggers belong to other capture sessions.
                return False if str(path) in ('/tmp/hook.py', '/tmp/clock.py') else real_exists(path)

            with patch.dict(os.environ, {
                    'CYRUS_CAPTURE_DIR': str(root),
                    'CYRUS_CAPTURE_MIN_AUDIO_SECONDS': str(minimum_seconds)}, clear=True), \
                 patch.object(sys, 'argv', [str(inner), str(reader), str(events), '0.01']), \
                 patch('time.time', side_effect=lambda: now), \
                 patch('time.monotonic', side_effect=lambda: now), \
                 patch('time.sleep', side_effect=sleep), \
                 patch('os.path.exists', side_effect=exists), \
                 patch('subprocess.run', side_effect=run), \
                 patch('subprocess.Popen', side_effect=AssertionError('unexpected child process')), \
                 contextlib.redirect_stdout(stdout), contextlib.redirect_stderr(stderr):
                try:
                    runpy.run_path(str(inner), run_name='__main__')
                except SystemExit as error:
                    code = error.code if isinstance(error.code, int) else 1
                    if isinstance(error.code, str):
                        print(error.code, file=stderr)
            if calls:
                self.assertEqual(calls, ['reader', 'start', 'reader', 'reader', 'stop'])
                self.assertEqual(sleeps, [1, 1])
                self.assertEqual(toggles, 2)
            return subprocess.CompletedProcess([str(inner)], code, stdout.getvalue(), stderr.getvalue())

    def test_missing_empty_and_truncated_audio_cannot_complete(self):
        for mode in ('missing', 'empty', 'truncated', 'stale', 'ambiguous'):
            with self.subTest(mode=mode):
                result = self.capture(mode)
                self.assertNotEqual(result.returncode, 0, result.stdout)
                self.assertIn('WAV', result.stderr)

    def test_finalized_wav_must_cover_the_requested_audio_interval(self):
        result = self.capture('complete', minimum_seconds=0.02)
        self.assertNotEqual(result.returncode, 0, result.stdout)
        self.assertIn('WAV', result.stderr)
        self.assertIn('960', result.stderr)
        # The exact boundary is admitted, including silent PCM.
        result = self.capture('complete', minimum_seconds=0.01)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(json.loads(result.stdout)['audio']['frames'], 480)

    def test_reader_startup_delay_does_not_change_pcm_interval_admission(self):
        result = self.capture('complete', minimum_seconds=0.01, reader_delay=2)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(json.loads(result.stdout)['audio']['frames'], 480)
        result = self.capture('complete', minimum_seconds=0.02, reader_delay=2)
        self.assertNotEqual(result.returncode, 0)
        self.assertIn('required 960', result.stderr)

    def test_capture_is_isolated_from_other_sessions_controls(self):
        with patch.dict(os.environ, {'CYRUS_CAPTURE_STARTUP': '1',
                'CYRUS_REQUIRE_HOOK_ACK': '1', 'CYRUS_CAPTURE_GAME_SECONDS': '999',
                'CYRUS_SHOT_INTERVAL': '0.1'}):
            result = self.capture('complete', minimum_seconds=0.01)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(json.loads(result.stdout)['audio']['frames'], 480)

    def test_audio_interval_must_be_finite_and_nonnegative(self):
        for minimum in ('nan', 'inf', '-1'):
            with self.subTest(minimum=minimum):
                result = self.capture('complete', minimum_seconds=minimum)
                self.assertNotEqual(result.returncode, 0, result.stdout)

    def test_silent_complete_pcm_retains_its_sample_clock(self):
        result = self.capture('complete')
        self.assertEqual(result.returncode, 0, result.stderr)
        audio = json.loads(result.stdout)['audio']
        self.assertEqual(audio, {'file': 'recording.wav', 'frames': 480,
                                'sample_rate': 48000, 'channels': 2,
                                'sample_width': 2})


if __name__ == '__main__':
    unittest.main()
