#!/usr/bin/env python3
"""Public CLI controls for the original rope acceptance rig."""
import _paths  # noqa: F401  (dev/scripts on sys.path)
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

DRIVER = Path(__file__).parent.with_name('original-rope-contact.py')

# The synthetic world advances on reads, so its deadline must advance on simulated
# sleeps rather than interpreter startup or competing build load. Keep subprocess
# timeouts on the real clock and retain the stalled-world failure contract.
DRIVER_CLOCK = """
import importlib.util
import contextlib
import io
import runpy
from pathlib import Path
import sys
path = Path(sys.argv.pop(1))
sys.argv[0] = str(path)
sys.path.insert(0, str(path.parent))
spec = importlib.util.spec_from_file_location('contact_driver', path)
module = importlib.util.module_from_spec(spec)
spec.loader.exec_module(module)
class Clock:
    now = 0.0
    def monotonic(self):
        self.now += 0.05
        return self.now
    def sleep(self, seconds): self.now += seconds
    def time_ns(self): return int(self.now * 1_000_000_000)
module.time = Clock()
reader = sys.argv[sys.argv.index('--reader') + 1]
real_run = module.subprocess.run
def run(command, **kwargs):
    if command == [sys.executable, reader]:
        output = io.StringIO()
        with contextlib.redirect_stdout(output):
            runpy.run_path(reader, run_name='__main__')
        return module.subprocess.CompletedProcess(command, 0, output.getvalue(), '')
    return real_run(command, **kwargs)
module.subprocess.run = run
module.main()
"""


class ContactDriver(unittest.TestCase):
    def run_driver(self, drawn=True, falling=0, stalled=False, fall_on_walk=False, console_opens=True, overlay=False, record=False, clock=True, acknowledge=True):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            (root / 'keys').touch()
            reader = root / 'reader.py'
            placement = root / 'place.py'
            placement.write_text('pass\n')
            reader.write_text(
                'import json, pathlib, os\n'
                'keys = pathlib.Path(os.environ["CONTACT_LOG"]).read_text()\n'
                f'console = {console_opens!r} and keys.count("keyup F12\\n") > keys.count("keyup Escape\\n")\n'
                'walking = "keydown Up\\n" in pathlib.Path(os.environ["CONTACT_LOG"]).read_text()\n'
                'p=pathlib.Path(__file__).with_name("frame")\n'
                'f=int(p.read_text()) if p.exists() else 3\n'
                f'p.write_text(str(f + (0 if console else {0 if stalled else 1})))\n'
                f'print(json.dumps({{"game_seconds": f / 12 if {clock!r} else None, "clock_end": f / 12 if {clock!r} else None, "input_state": {{k: {acknowledge!r} and keys.rfind("keydown " + k + "\\n") > keys.rfind("keyup " + k + "\\n") for k in ["Up", "Control_L"]}}, "console_mode": ("overlay" if {overlay!r} else "interactive") if console else "closed", "counters": {{"mainloop_frame": f}}, "actors": '
                f'[{{"selected": True, "drawn": {drawn!r}, "falling": int(walking) if {fall_on_walk!r} else {falling}, '
                '"living": 0, "health": 100, "group": 0}]}))\n'
            )
            tool = root / 'xdotool'
            tool.write_text('#!/bin/sh\nprintf "%s\\n" "$*" >> "$CONTACT_LOG"\n'
                            'if [ "$1" = search ]; then echo 1; fi\n')
            tool.chmod(0o755)
            env = dict(os.environ, PATH=f'{root}:{os.environ["PATH"]}',
                       CONTACT_LOG=str(root / 'keys'))
            result = subprocess.run(
                [sys.executable, '-c', DRIVER_CLOCK, str(DRIVER), '--reader', str(reader),
                 '--frames', '2', '--timeout', '5', '--pulse', '.001',
                 *(['--record'] if record else []),
                 '--place', sys.executable, str(placement)],
                env=env, capture_output=True, text=True, timeout=20)
            return result, (root / 'keys').read_text()

    def test_walk_attack_and_continuation_release_every_key(self):
        result, keys = self.run_driver()
        self.assertEqual(result.returncode, 0, result.stderr)
        phases = {json.loads(line)['phase'] for line in result.stdout.splitlines()}
        self.assertTrue({'placed', 'walk-in', 'attack', 'continuation'} <= phases)
        self.assertIn('keydown Up\n', keys)
        self.assertIn('keyup Up\n', keys)
        self.assertIn('keydown Control_L\n', keys)
        self.assertTrue(keys.endswith('keyup Control_L\n'))
        self.assertNotIn('type ', keys)
        self.assertIn('keydown equal\nkeyup equal\n', keys)

    def test_recording_starts_only_after_valid_placement_and_stops(self):
        result, keys = self.run_driver(record=True)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(keys.count('key w\n'), 2)
        self.assertLess(keys.index('key w\n'), keys.index('keydown Up\n'))
        result, keys = self.run_driver(falling=1, record=True)
        self.assertNotEqual(result.returncode, 0)
        self.assertNotIn('key w\n', keys)

    def test_sheathed_or_falling_baseline_never_walks(self):
        for drawn, falling in [(False, 0), (True, 1)]:
            with self.subTest(drawn=drawn, falling=falling):
                result, keys = self.run_driver(drawn, falling)
                self.assertNotEqual(result.returncode, 0)
                self.assertIn('invalid contact baseline', result.stderr)
                self.assertNotIn('keydown Up\n', keys)
                self.assertNotIn('keydown Control_L\n', keys)
                if not drawn:
                    self.assertIn('keydown s\nkeyup s\n', keys)

    def test_contaminated_walk_releases_input_and_never_attacks(self):
        result, keys = self.run_driver(fall_on_walk=True)
        self.assertNotEqual(result.returncode, 0)
        self.assertIn('invalid contact baseline', result.stderr)
        self.assertTrue(keys.endswith('keyup Up\n'))
        self.assertNotIn('keydown Control_L', keys)

    def test_unopened_console_never_types_gameplay_bindings(self):
        result, keys = self.run_driver(console_opens=False)
        self.assertNotEqual(result.returncode, 0)
        self.assertIn('refusing gameplay text', result.stderr)
        self.assertNotIn('keydown m\n', keys)
        self.assertNotIn('keydown s\n', keys)
        self.assertTrue(keys.endswith('keyup Escape\n'))

    def test_paused_nonmodal_overlay_never_receives_text(self):
        result, keys = self.run_driver(overlay=True)
        self.assertNotEqual(result.returncode, 0)
        self.assertIn('not interactive', result.stderr)
        self.assertNotIn('keydown m\n', keys)
        self.assertNotIn('keydown s\n', keys)
        self.assertTrue(keys.endswith('keyup Escape\n'))

    def test_missing_clock_and_unacknowledged_input_never_become_accepted_boundaries(self):
        result, keys = self.run_driver(clock=False)
        self.assertNotEqual(result.returncode, 0)
        self.assertIn('lacks cumulative game clock', result.stderr)
        self.assertNotIn('keydown Up', keys)
        result, keys = self.run_driver(acknowledge=False)
        self.assertNotEqual(result.returncode, 0)
        self.assertIn('input was not acknowledged', result.stderr)
        self.assertIn('keyup Up', keys)
        self.assertNotIn('keydown Control_L', keys)

    def test_stalled_game_clock_fails_before_console(self):
        result, keys = self.run_driver(stalled=True)
        self.assertNotEqual(result.returncode, 0)
        self.assertIn('world clock stalled', result.stderr)
        self.assertNotIn('keydown F12', keys)


class ConsoleAttributeNames(unittest.TestCase):
    def test_submitted_load_survives_console_close(self):
        module = Readiness().module()
        from unittest.mock import patch
        for command in ['load 1,0,0', 'l 1,0,0']:
            driver = module.Driver('unused', 1, .001)
            pending = False
            def key(value):
                nonlocal pending
                if value == 'Return':
                    pending = True
                elif value == 'Escape':
                    pending = False
            with patch.object(driver, 'key', side_effect=key), patch.object(driver, 'sample',
                    return_value={'console_mode': 'interactive', 'frame': 7}), patch.object(module.time, 'sleep'):
                driver.command(command)
            self.assertTrue(pending, 'closing the console must retain the submitted world load')

    def test_underscore_is_polled_with_shift_held_and_released_on_failure(self):
        module = Readiness().module()
        for fail in [False, True]:
            with self.subTest(fail=fail):
                driver = module.Driver('unused', 1, .001)
                driver.sample = lambda phase: {'console_mode': 'interactive', 'frame': 7}
                events = []
                def input(action, key):
                    events.append((action, key))
                    if action == 'keydown':
                        driver.held.add(key)
                    else:
                        driver.held.discard(key)
                def key(key):
                    events.append(('key', key, set(driver.held)))
                    if fail and key == 'minus':
                        raise RuntimeError('injected input failure')
                driver.input = input
                driver.key = key
                if fail:
                    with self.assertRaisesRegex(RuntimeError, 'injected input failure'):
                        driver.command('object attr no_collide = 1')
                else:
                    driver.command('object attr no_collide = 1')
                self.assertIn(('key', 'minus', {'Shift_L'}), events)
                self.assertNotIn('Shift_L', driver.held)
                self.assertEqual(events[-1], ('key', 'Escape', set()))
                if not fail:
                    self.assertEqual(events[events.index(('keyup', 'Shift_L')) + 1],
                                     ('key', 'c', set()))


class Readiness(unittest.TestCase):
    def module(self):
        import importlib.util
        spec = importlib.util.spec_from_file_location('original_contact', DRIVER)
        module = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(module)
        return module

    def test_absent_actor_is_distinct_from_failed_reader_and_selection_mismatch(self):
        from unittest.mock import patch
        m = self.module()
        driver = m.Driver('reader.py', 1, .01)
        for actors, expected in [([], 'actor_absent'),
                                 ([{'selected': False}], 'selection_absent'),
                                 ([{'selected': True}, {'selected': True}], 'selection_ambiguous')]:
            result = subprocess.CompletedProcess([], 0, json.dumps({'actors': actors, 'counters': {'mainloop_frame': 5}}), '')
            with patch.object(m.subprocess, 'run', return_value=result):
                self.assertEqual(driver.observe()['readiness'], expected)
        error = subprocess.CalledProcessError(7, [], stderr='binding signature absent')
        with patch.object(m.subprocess, 'run', side_effect=error):
            row = driver.observe()
        self.assertEqual(row['readiness'], 'reader_failed')
        self.assertEqual(row['stderr'], 'binding signature absent')

    def test_reader_preserves_verified_startup_prompt(self):
        from unittest.mock import patch
        m = self.module()
        result = subprocess.CompletedProcess([], 0, json.dumps(dict(actors=[],
            counters=dict(mainloop_frame=0), startup_prompt='version_information')), '')
        with patch.object(m.subprocess, 'run', return_value=result):
            self.assertEqual(m.Driver('unused', 1, .01).observe()['startup_prompt'],
                             'version_information')

    def test_version_prompt_requires_opt_in_and_is_acknowledged_only_once(self):
        from unittest.mock import Mock, patch
        m = self.module()
        for enabled in [False, True]:
            driver = m.Driver('unused', 1, .01)
            driver.continue_version_prompt = enabled
            prompt = dict(readiness='actor_absent', actor_count=0, frame=0,
                          startup_prompt='version_information')
            driver.observe = Mock(side_effect=[prompt, prompt,
                dict(readiness='selected', actor_count=1, frame=3)])
            driver.key = Mock()
            with patch.object(m.subprocess, 'check_output', return_value='42\n'), \
                    patch.object(m.subprocess, 'run') as run:
                self.assertEqual(driver.ready(2)['frame'], 3)
            self.assertEqual(driver.key.call_count, int(enabled))
            if enabled:
                driver.key.assert_called_once_with('Return')
                run.assert_called_once_with(['xdotool', 'windowfocus', '--sync', '42'],
                                            check=True, timeout=5)
                self.assertEqual(driver.progress_record['startup_input'], 'complete')

    def test_interrupted_startup_input_cannot_be_replayed(self):
        from unittest.mock import Mock
        m = self.module()
        driver = m.Driver('unused', 1, .01)
        driver.continue_version_prompt = True
        driver.progress_record['startup_input'] = 'started'
        driver.observe = Mock(return_value=dict(readiness='actor_absent', frame=0,
            startup_prompt='version_information'))
        driver.key = Mock()
        with self.assertRaisesRegex(RuntimeError, 'interrupted'):
            driver.ready(2)
        driver.key.assert_not_called()

    def test_ambiguous_startup_evidence_never_sends_a_key(self):
        from unittest.mock import Mock
        m = self.module()
        for readiness, prompt in [('selected', 'version_information'),
                                  ('actor_absent', 'unknown')]:
            driver = m.Driver('unused', 1, .01)
            driver.continue_version_prompt = True
            driver.observe = Mock(return_value=dict(readiness=readiness, frame=0,
                                                    startup_prompt=prompt))
            driver.key = Mock()
            with self.assertRaisesRegex(RuntimeError, 'unambiguous'):
                driver.ready(2)
            driver.key.assert_not_called()

    def test_loading_observations_progress_to_selected_without_input(self):
        m = self.module()
        driver = m.Driver('unused', 1, .01)
        rows = iter([dict(readiness='reader_failed', stderr='engine not loaded'),
                     dict(readiness='actor_absent', actor_count=0, frame=0, game_seconds=2),
                     dict(readiness='selected', actor_count=1, frame=3, game_seconds=4)])
        driver.observe = lambda: next(rows)
        self.assertEqual(driver.ready(2)['frame'], 3)
        self.assertEqual(driver.progress_record['polls'], 3)
        self.assertEqual(driver.progress_record['last_progress_poll'], 3)
        self.assertFalse(driver.held)

    def test_cli_progress_lock_excludes_another_attempt_before_reader_or_input(self):
        import fcntl
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            reader = root / 'reader.py'; reader.write_text('raise RuntimeError("must not run")')
            progress = root / 'progress.json'
            with progress.with_suffix('.lock').open('a') as lock:
                fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
                result = subprocess.run([sys.executable, str(DRIVER), '--reader', str(reader),
                    '--progress', str(progress), '--place', '/bin/true'], capture_output=True, text=True)
            self.assertNotEqual(result.returncode, 0)
            self.assertIn('BlockingIOError', result.stderr)
            self.assertFalse(progress.exists())
            self.assertEqual(result.stdout, '')

    def test_waiting_resume_preserves_diagnostics_but_running_refuses_replay(self):
        m = self.module()
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            reader = root / 'reader.py'; reader.write_text('pass')
            journal = root / 'progress.json'
            driver = m.Driver(str(reader), 1, .01)
            driver.journal(journal, False, ['place'])
            driver.observe = lambda: dict(readiness='actor_absent', frame=0, actor_count=0)
            with self.assertRaisesRegex(RuntimeError, 'actor_absent'):
                driver.ready(.001)
            previous = json.loads(journal.read_text())
            driver.journal(journal, True, ['place'])
            self.assertEqual(driver.progress_record['polls'], previous['polls'])
            reader.write_text('changed reader')
            with self.assertRaisesRegex(ValueError, 'source changed'):
                driver.journal(journal, True, ['place'])
            reader.write_text('pass')
            driver.mark_running()
            with self.assertRaisesRegex(ValueError, 'interrupted'):
                driver.journal(journal, True, ['place'])

class ExactSchedule(unittest.TestCase):
    def test_exact_boundary_requires_contiguous_consumed_scales_and_input(self):
        import copy
        module = Readiness().module()
        request = dict(phase='walk-in', frames=2, key='Up')
        player = dict(drawn=True, falling=0, living=0, health=100)
        result = dict(phase='walk-in', key='Up', normal_frame_rate=12, boundaries=[
            dict(frame=10, clock_scale=1000, input_state={'Up': True}, player=player),
            dict(frame=12, clock_scale=1768, input_state={'Up': False}, player=player)], steps=[
            dict(frame=10, frame_scale=256, input_state={'Up': True}),
            dict(frame=11, frame_scale=512, input_state={'Up': True})])
        rows = module.validate_schedule(result, request)
        self.assertEqual(rows[0]['clock'], [1000 / 3072] * 2)
        self.assertEqual(rows[1]['clock'], [1768 / 3072] * 2)
        mutations = [lambda r: r['steps'].pop(),
            lambda r: r['steps'][1].update(frame=13),
            lambda r: r['steps'][1].update(frame_scale=-1),
            lambda r: r['steps'][1]['input_state'].update(Up=False),
            lambda r: r['boundaries'][1].update(clock_scale=1800),
            lambda r: r['boundaries'][1]['input_state'].update(Up=True),
            lambda r: r.update(key='Control_L'),
            lambda r: r.update(normal_frame_rate=0),
            lambda r: r['boundaries'][1]['player'].update(falling=1)]
        for mutate in mutations:
            wrong = copy.deepcopy(result); mutate(wrong)
            with self.subTest(wrong=wrong), self.assertRaises((ValueError, RuntimeError)):
                module.validate_schedule(wrong, request)

    def test_required_displacement_needs_an_acknowledged_schedule(self):
        result = subprocess.run([sys.executable, str(DRIVER), '--reader', 'absent',
            '--require-displacement', '--place', 'absent'], capture_output=True, text=True)
        self.assertNotEqual(result.returncode, 0)
        self.assertIn('--require-displacement requires --schedule-command', result.stderr)

    def test_required_displacement_rejects_stationary_or_missing_positions(self):
        import copy
        module = Readiness().module()
        request = dict(phase='walk-in', frames=1, key='Up', require_displacement=True)
        player = dict(drawn=True, falling=0, living=0, health=100, position_q8=[0, 0, 0])
        result = dict(phase='walk-in', key='Up', normal_frame_rate=12, boundaries=[
            dict(frame=10, clock_scale=0, input_state={'Up': True}, player=copy.deepcopy(player)),
            dict(frame=11, clock_scale=256, input_state={'Up': False}, player=copy.deepcopy(player))],
            steps=[dict(frame=10, frame_scale=256, input_state={'Up': True})])
        with self.assertRaisesRegex(ValueError, 'no displacement'):
            module.validate_schedule(result, request)
        for position in [None, [1, 2], [True, 0, 0], [0.5, 0, 0]]:
            result['boundaries'][1]['player']['position_q8'] = position
            with self.subTest(position=position), self.assertRaisesRegex(ValueError, 'Q8 position'):
                module.validate_schedule(result, request)
        result['boundaries'][1]['player']['position_q8'] = [1, 0, 0]
        self.assertEqual(len(module.validate_schedule(result, request)), 2)
        result['boundaries'][1]['player']['position_q8'] = [0, 0, 0]
        request['require_displacement'] = False
        self.assertEqual(len(module.validate_schedule(result, request)), 2)

    def test_physical_snapshots_reject_duplicate_frames_and_inconsistent_state(self):
        import copy
        module = Readiness().module()
        player = dict(drawn=False, falling=0, living=0, health=100, rope_attached=True)
        request = dict(phase='hang', frames=2, key=None, scenario='attachment', atomic_snapshots=True)
        snapshots = [dict(sequence=i, boundary='ordinary_update_start', execution='stopped',
            frame=10+i, clock_scale=i*256, player=copy.deepcopy(player),
            confirmation=dict(frame=10+i, player=copy.deepcopy(player))) for i in range(3)]
        result = dict(phase='hang', key=None, normal_frame_rate=12,
            snapshots=snapshots,
            boundaries=[dict(frame=10+i, clock_scale=i*256, player=copy.deepcopy(player), input_state={}) for i in (0,2)],
            steps=[dict(frame=10+i, frame_scale=256, input_state={}) for i in range(2)])
        rows = module.validate_schedule(result, request)
        mutations = [lambda r: r.pop('snapshots'),
            lambda r: r['snapshots'][1].update(frame=10),
            lambda r: r['snapshots'][1].update(sequence=0),
            lambda r: r['snapshots'][1].update(execution='running'),
            lambda r: r['snapshots'][1].update(boundary='passive_poll'),
            lambda r: r['snapshots'][1].update(clock_scale=512),
            lambda r: r['snapshots'][1]['confirmation']['player'].update(health=99),
            lambda r: r['snapshots'][1]['confirmation'].update(frame=12),
            lambda r: r['boundaries'][1]['player'].update(health=99)]
        for mutate in mutations:
            wrong = copy.deepcopy(result); mutate(wrong)
            with self.subTest(wrong=wrong), self.assertRaisesRegex(ValueError, 'snapshot'):
                module.validate_schedule(wrong, request)
        self.assertEqual([r['snapshot_sequence'] for r in rows], [0,2])

    def test_physical_backend_cannot_publish_passive_endpoints(self):
        from unittest.mock import patch
        module = Readiness().module()
        driver = module.Driver('unused', 1, .001)
        driver.physical_release = driver.attachment = True
        player = dict(drawn=False, falling=0, living=0, health=100, rope_attached=True)
        response = dict(phase='hang', key=None, normal_frame_rate=12,
            boundaries=[dict(frame=i, clock_scale=i*256, input_state={}, player=player) for i in (0,1)],
            steps=[dict(frame=0, frame_scale=256, input_state={})])
        result = subprocess.CompletedProcess([],0,stdout=json.dumps(response))
        with patch.object(module.subprocess, 'run', return_value=result) as backend:
            with self.assertRaisesRegex(ValueError, 'snapshot sequence'):
                driver.exact_segment('backend', 1, 'hang')
        self.assertTrue(json.loads(backend.call_args.kwargs['input'])['atomic_snapshots'])

    def test_release_pulse_requires_acknowledged_edge_and_supported_endpoint(self):
        import copy
        module = Readiness().module()
        player = dict(drawn=False, falling=0, queued=0, living=0, health=100, rope_attached=False, group=65)
        request = dict(phase='detach', frames=3, release_after=1, key='space', scenario='attachment', supported_landing=True)
        start = dict(frame=10, clock_scale=0, input_state={'space': True}, player=dict(player, rope_attached=True, group=80))
        release = dict(frame=11, clock_scale=256, input_state={'space': False}, player=dict(player, falling=24, group=85))
        end = dict(frame=13, clock_scale=768, input_state={'space': False}, player=player)
        result = dict(phase='detach', key='space', normal_frame_rate=12, boundaries=[start,end], input_edges=[release],
            steps=[dict(frame=10+i, frame_scale=256, input_state={'space': i<1}) for i in range(3)])
        rows = module.validate_schedule(result,request)
        self.assertEqual(rows[1]['boundary'],'release')
        atomic = copy.deepcopy(result)
        atomic['snapshots'] = [dict(sequence=i,frame=10+i,clock_scale=i*256,execution='stopped',
            boundary='ordinary_update_start',player=copy.deepcopy(value),confirmation=dict(frame=10+i,player=copy.deepcopy(value)))
            for i,value in enumerate((start['player'],release['player'],player,player))]
        atomic_request = dict(request,atomic_snapshots=True)
        module.validate_schedule(atomic,atomic_request)
        rebound = copy.deepcopy(atomic)
        rebound['snapshots'][2]['player']['rope_attached'] = True
        rebound['snapshots'][2]['confirmation']['player']['rope_attached'] = True
        with self.assertRaisesRegex(ValueError,'reattached'):
            module.validate_schedule(rebound,atomic_request)
        for mutation in ('held', 'missing', 'late', 'reattached', 'airborne', 'queued', 'wrong-animation'):
            wrong=copy.deepcopy(result)
            if mutation=='held':wrong['steps'][1]['input_state']['space']=True
            elif mutation=='missing':wrong['input_edges']=[]
            elif mutation=='late':wrong['input_edges'][0]['frame']=12
            elif mutation=='reattached':wrong['boundaries'][1]['player']['rope_attached']=True
            elif mutation=='airborne':wrong['boundaries'][1]['player']['falling']=24
            elif mutation=='queued':wrong['boundaries'][1]['player']['queued']=24
            else:wrong['boundaries'][1]['player']['group']=44
            with self.subTest(mutation=mutation),self.assertRaises((ValueError,RuntimeError)):
                module.validate_schedule(wrong,request)

    def test_required_consumed_scale_cannot_be_replaced_by_same_sum(self):
        module = Readiness().module()
        player = dict(drawn=True, falling=0, living=0, health=100)
        result = dict(phase='walk-in', key=None, normal_frame_rate=12, boundaries=[
            dict(frame=10, clock_scale=0, input_state={}, player=player),
            dict(frame=12, clock_scale=1024, input_state={}, player=player)], steps=[
            dict(frame=10, frame_scale=256, input_state={}),
            dict(frame=11, frame_scale=768, input_state={})])
        with self.assertRaisesRegex(ValueError, 'consumed scale differs'):
            module.validate_schedule(result, dict(phase='walk-in', frames=2, key=None, frame_scale=512))

    def test_pending_interactive_request_waits_without_typing_into_closed_console(self):
        module=Readiness().module()
        from unittest.mock import patch
        driver=module.Driver('unused', 1, .01)
        pending=dict(console_mode='closed', frame=3,
                     counters=dict(console_request=1, console_requested_mode=0))
        admitted=dict(console_mode='interactive', frame=4)
        keys=[]
        with patch.object(driver, 'key', side_effect=keys.append), patch.object(driver, 'sample',
                side_effect=[pending, admitted, admitted]), patch.object(module.time, 'sleep'):
            driver.command('x')
        self.assertEqual(keys, ['F12', 'x', 'Return', 'Escape'])

    def test_console_retries_ignored_and_report_overridden_open_requests(self):
        module=Readiness().module()
        from unittest.mock import patch
        driver=module.Driver('unused', 1, .01)
        admitted=dict(console_mode='interactive', frame=7)
        for rejected in [dict(console_mode='closed', frame=3),
                         dict(console_mode='overlay', frame=3)]:
            keys=[]
            with patch.object(driver, 'key', side_effect=keys.append), patch.object(driver, 'sample',
                    side_effect=[rejected, admitted, admitted]), patch.object(module.time, 'sleep'):
                driver.command('x')
            self.assertEqual(keys, ['F12', 'F12', 'x', 'Return', 'Escape'])

    def test_pending_console_deadline_never_types_gameplay_text(self):
        module=Readiness().module()
        from unittest.mock import patch
        driver=module.Driver('unused', 1, .01)
        pending=dict(console_mode='closed', frame=3,
                     counters=dict(console_request=1, console_requested_mode=0))
        keys=[]
        with patch.object(driver, 'key', side_effect=keys.append), patch.object(driver, 'sample',
                return_value=pending), patch.object(module.time, 'monotonic', side_effect=[0,2]):
            with self.assertRaisesRegex(RuntimeError, 'not admitted'): driver.command('x')
        self.assertEqual(keys, ['F12','Escape'])

    def test_positive_attachment_requires_unarmed_grab_hold_and_detach(self):
        import copy
        module = Readiness().module()
        for phase, flags in [('approach', [False, True]), ('hang', [True, True]), ('detach', [True, False])]:
            request = dict(phase=phase, frames=1, key=None, scenario='attachment')
            result = dict(phase=phase, key=None, normal_frame_rate=12, boundaries=[
                dict(frame=10+i, clock_scale=512*i, input_state={},
                    player=dict(drawn=False, falling=0 if flag else 2, living=0,
                                health=100, rope_attached=flag)) for i, flag in enumerate(flags)],
                steps=[dict(frame=10, frame_scale=512, input_state={})])
            self.assertEqual(len(module.validate_schedule(result, request)), 2)
            for mutation in ['weapon', 'attachment', 'missing']:
                wrong=copy.deepcopy(result)
                if mutation == 'weapon': wrong['boundaries'][0]['player']['drawn']=True
                elif mutation == 'missing': wrong['boundaries'][1]['player'].pop('rope_attached')
                else: wrong['boundaries'][1]['player']['rope_attached']=not flags[1]
                with self.subTest(phase=phase, mutation=mutation), self.assertRaises((ValueError, RuntimeError)):
                    module.validate_schedule(wrong, request)

    def test_backend_identity_change_prevents_readiness_resume(self):
        module = Readiness().module()
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            reader = root / 'reader'; reader.write_text('reader')
            backend = root / 'backend'; backend.write_text('first')
            journal = root / 'progress.json'
            driver = module.Driver(str(reader), 1, .01)
            driver.schedule_command = str(backend)
            driver.journal(journal, False, ['place'])
            backend.write_text('second')
            with self.assertRaisesRegex(ValueError, 'source changed'):
                driver.journal(journal, True, ['place'])

    def test_failed_backend_never_publishes_exact_boundaries(self):
        from unittest.mock import patch
        module = Readiness().module()
        driver = module.Driver('reader', 1, .01)
        with patch.object(module.subprocess, 'run', side_effect=subprocess.CalledProcessError(7, [])), \
                patch.object(driver, 'input') as cleanup, patch('builtins.print') as output:
            with self.assertRaises(subprocess.CalledProcessError):
                driver.exact_segment('backend', 2, 'walk-in', 'Up')
            self.assertEqual(json.loads(output.call_args.args[0])['phase'], 'schedule-failure')
            self.assertNotIn('boundary', json.loads(output.call_args.args[0]))
            cleanup.assert_called_once_with('keyup', 'Up')


class ContactLauncher(unittest.TestCase):
    def test_failed_runtime_restores_world_and_stops_only_owned_container(self):
        workspace = Path('/home/vibepod/workspaces')
        if not workspace.is_dir():
            self.skipTest('contact launcher requires the host-mounted workspace root')
        with tempfile.TemporaryDirectory(dir=workspace) as directory:
            root = Path(directory)
            install = root / 'install'
            install.mkdir()
            overlay = install / 'extracted/app/DOSBOX/glide2x_emu.ovl'
            overlay.parent.mkdir(parents=True)
            overlay.write_text('fixture overlay')
            run = root / 'run'
            (run / 'Redguard').mkdir(parents=True)
            world = run / 'Redguard/WORLD.INI'
            world.write_text('[world]\nstart_world=9\n')
            system = run / 'Redguard/SYSTEM.INI'
            system.write_text('[system]\ndisable_text=no\ndisable_debug_text=no\n[debug]\nfinal_version=0\n')
            installed_system = root / 'installed-system.ini'
            installed_system.write_text('[system]\ndisable_text=yes\ndisable_debug_text=yes\n[debug]\nfinal_version=1\n')
            (run / 'game.ins').touch()
            reader = root / 'reader.py'
            reader.touch()
            placement = root / 'place.py'
            placement.touch()
            scripts = root / 'dev/scripts'
            scripts.mkdir(parents=True)
            launcher = scripts / 'original-rope-contact.sh'
            launcher.write_bytes(DRIVER.with_suffix('.sh').read_bytes())
            (scripts / 'dev-paths.sh').write_bytes(DRIVER.with_name('dev-paths.sh').read_bytes())
            (scripts / DRIVER.name).write_bytes(DRIVER.read_bytes())
            recovery = scripts / 'ensure-retro-capture-runtime.sh'
            recovery.write_text('#!/bin/sh\necho recovered > "$CONTACT_RECOVERY"\necho cyrus-restored:fixture\n')
            recovery.chmod(0o755)
            tools = root / 'tools'
            tools.mkdir()
            (tools / 'flock').write_text('#!/bin/sh\nexit 0\n')
            (tools / 'docker').write_text(
                '#!/bin/sh\nprintf "%s\\n" "$*" >> "$CONTACT_LOG"\n'
                'if [ "$1" = exec ]; then\n'
                'grep -q "disable_debug_text=yes" "$CONTACT_SYSTEM" || exit 19\n'
                'grep -q "disable_text=yes" "$CONTACT_SYSTEM" || exit 19\n'
                'grep -q "final_version=0" "$CONTACT_SYSTEM" || exit 19\n'
                'echo rejected >&2; exit 7; fi\n')
            for tool in tools.iterdir():
                tool.chmod(0o755)
            result = subprocess.run(
                ['bash', str(launcher), str(run), str(reader),
                 str(placement), str(root / 'output')],
                env=dict(os.environ, PATH=f'{tools}:{os.environ["PATH"]}',
                         CONTACT_LOG=str(root / 'calls'), CONTACT_RECOVERY=str(root / 'recovered'),
                         CYRUS_RETRO_INSTALL_ROOT=str(install),
                         CYRUS_RETRO_SYSTEM_INI=str(installed_system), CONTACT_SYSTEM=str(system)),
                capture_output=True, text=True, timeout=5)
            self.assertEqual(result.returncode, 7, result.stderr)
            self.assertEqual(world.read_text(), '[world]\nstart_world=9\n')
            self.assertEqual(system.read_text(), '[system]\ndisable_text=no\ndisable_debug_text=no\n[debug]\nfinal_version=0\n')
            self.assertEqual((root / 'output/SYSTEM.before').read_text(), system.read_text())
            calls = (root / 'calls').read_text().splitlines()
            self.assertTrue((root / 'recovered').exists(), 'default launcher must recover its runtime before starting Docker')
            self.assertIn('cyrus-restored:fixture', calls[0])
            self.assertIn(f'src={overlay},dst=/game/Redguard/glide2x.ovl,readonly', calls[0],
                          'fresh runs must receive the installed Glide emulation overlay')
            self.assertIn('-set dosbox hostkey=ctrlalt', calls[0])
            self.assertIn('CYRUS_CONFIG_DIR=/config', calls[0])
            self.assertIn('SYS_PTRACE', calls[0])
            self.assertNotIn(str(DRIVER.parent.parent.parent), calls[0])
            self.assertIn(f'src={install},dst=/gog,readonly', calls[0])
            self.assertIn('--mount type=bind,src=', calls[0])
            self.assertIn(f'src={root / "output/runtime/driver.py"},dst=/tmp/driver.py,readonly', calls[0])
            self.assertEqual((root / 'output/runtime/driver.py').read_bytes(), DRIVER.read_bytes())
            name = calls[0].split('--name ')[1].split()[0]
            self.assertEqual(calls[-1], f'rm -f {name}')
            self.assertEqual((root / 'output/contact.stderr').read_text(), 'rejected\n')

            # Failed admission must report the rig step before touching a run or Docker.
            (root / 'calls').unlink()
            (tools / 'flock').write_text('#!/bin/sh\nexit 75\n')
            result = subprocess.run(
                ['bash', str(launcher), str(run), str(reader),
                 str(placement), str(root / 'locked-output')],
                env=dict(os.environ, PATH=f'{tools}:{os.environ["PATH"]}',
                         CONTACT_LOG=str(root / 'calls'), CONTACT_RECOVERY=str(root / 'recovered'),
                         CYRUS_RETRO_INSTALL_ROOT=str(install),
                         CYRUS_RETRO_SYSTEM_INI=str(installed_system)),
                capture_output=True, text=True, timeout=5)
            self.assertEqual(result.returncode, 75, result.stderr)
            self.assertIn('live-run lock unavailable after 30s: /tmp/cyrus-live.lock', result.stderr)
            self.assertFalse((root / 'calls').exists())
            self.assertEqual(world.read_text(), '[world]\nstart_world=9\n')
            self.assertEqual(system.read_text(), '[system]\ndisable_text=no\ndisable_debug_text=no\n[debug]\nfinal_version=0\n')

            # Recovery failure must stop before lock admission, output creation or config edits.
            recovery.write_text('#!/bin/sh\necho "capture runtime restore failed" >&2\nexit 42\n')
            (tools / 'flock').write_text('#!/bin/sh\nexit 0\n')
            result = subprocess.run(
                ['bash', str(launcher), str(run), str(reader), str(placement),
                 str(root / 'recovery-failed-output')],
                env=dict(os.environ, PATH=f'{tools}:{os.environ["PATH"]}',
                         CONTACT_LOG=str(root / 'calls'), CONTACT_RECOVERY=str(root / 'recovered'),
                         CYRUS_RETRO_INSTALL_ROOT=str(install),
                         CYRUS_RETRO_SYSTEM_INI=str(installed_system)),
                capture_output=True, text=True, timeout=5)
            self.assertEqual(result.returncode, 42, result.stderr)
            self.assertIn('capture runtime restore failed', result.stderr)
            self.assertFalse((root / 'calls').exists())
            self.assertFalse((root / 'recovery-failed-output').exists())
            self.assertEqual(world.read_text(), '[world]\nstart_world=9\n')
            self.assertEqual(system.read_text(), '[system]\ndisable_text=no\ndisable_debug_text=no\n[debug]\nfinal_version=0\n')

            # An explicit runtime stays authoritative and bypasses default recovery.
            result = subprocess.run(
                ['bash', str(launcher), str(run), str(reader), str(placement),
                 str(root / 'override-output')],
                env=dict(os.environ, PATH=f'{tools}:{os.environ["PATH"]}',
                         CONTACT_LOG=str(root / 'calls'), CONTACT_SYSTEM=str(system),
                         CYRUS_RETRO_INSTALL_ROOT=str(install), CYRUS_RETRO_IMAGE='custom-runtime:fixture',
                         CYRUS_RETRO_SYSTEM_INI=str(installed_system)),
                capture_output=True, text=True, timeout=5)
            self.assertEqual(result.returncode, 7, result.stderr)
            self.assertIn('custom-runtime:fixture', (root / 'calls').read_text())
            self.assertNotIn('capture runtime restore failed', result.stderr)

            # Preserve a prepared run overlay even when the install overlay is unavailable.
            run_overlay = run / 'Redguard/glide2x.ovl'
            run_overlay.write_text('prepared overlay')
            overlay.unlink()
            (root / 'calls').unlink()
            env = dict(os.environ, PATH=f'{tools}:{os.environ["PATH"]}',
                       CONTACT_LOG=str(root / 'calls'), CONTACT_SYSTEM=str(system),
                       CYRUS_RETRO_INSTALL_ROOT=str(install), CYRUS_RETRO_IMAGE='custom-runtime:fixture',
                       CYRUS_RETRO_SYSTEM_INI=str(installed_system))
            result = subprocess.run(
                ['bash', str(launcher), str(run), str(reader), str(placement),
                 str(root / 'prepared-overlay-output')], env=env,
                capture_output=True, text=True, timeout=5)
            self.assertEqual(result.returncode, 7, result.stderr)
            self.assertNotIn('dst=/game/Redguard/glide2x.ovl', (root / 'calls').read_text())
            self.assertEqual(run_overlay.read_text(), 'prepared overlay')

            # A final-version run opens the book instead of the requested world.
            (root / 'calls').unlink()
            for final_version in ('1', 'unexpected', None):
                debug = '' if final_version is None else f'final_version={final_version}\n'
                contents = '[system]\ndisable_text=no\ndisable_debug_text=no\n[debug]\n' + debug
                system.write_text(contents)
                result = subprocess.run(
                    ['bash', str(launcher), str(run), str(reader), str(placement),
                     str(root / 'final-version-output')], env=env,
                    capture_output=True, text=True, timeout=5)
                self.assertEqual(result.returncode, 2, result.stderr)
                self.assertIn('final_version must be 0 for direct-world capture', result.stderr)
                self.assertFalse((root / 'calls').exists())
                self.assertFalse((root / 'final-version-output').exists())
                self.assertEqual(system.read_text(), contents)
                self.assertEqual(world.read_text(), '[world]\nstart_world=9\n')
            system.write_text('[system]\ndisable_text=no\ndisable_debug_text=no\n[debug]\nfinal_version=0\n')
            # Restore the call record expected by the missing-overlay control below.
            (root / 'calls').touch()

            # Never start a doomed original process without either overlay source.
            run_overlay.unlink()
            (root / 'calls').unlink()
            result = subprocess.run(
                ['bash', str(launcher), str(run), str(reader), str(placement),
                 str(root / 'missing-overlay-output')], env=env,
                capture_output=True, text=True, timeout=5)
            self.assertEqual(result.returncode, 2, result.stderr)
            self.assertIn('Glide emulation overlay unavailable', result.stderr)
            self.assertFalse((root / 'calls').exists())
            self.assertFalse((root / 'missing-overlay-output').exists())


class PhysicalRelease(unittest.TestCase):
    def test_public_cli_disables_gravity_suppression_only_after_hanging(self):
        from unittest.mock import patch
        module = Readiness().module()
        events = []
        attached = True
        class Rig:
            def __init__(self, *args): self.pulse = .001
            def ready(self, timeout): return {'counters': {'fps': 12}}
            def mark_running(self): pass
            def progress(self, *args): return {'player': {'drawn': False, 'falling': 0, 'living': 0, 'health': 100}}
            def command(self, command): events.append(command)
            def segment(self, frames, phase, key=None): events.extend([phase, (phase,frames)])
            def sample(self, phase):
                events.append(phase)
                return {'player': {'drawn': False, 'falling': 0, 'living': 0, 'health': 100, 'rope_attached': attached}}
            def save(self): pass
            def release(self): events.append('released')
            progress_record = {}
        def run(physical, landing=0):
            events.clear()
            with patch.object(module, 'Driver', Rig), patch.object(module.subprocess, 'check_output', return_value='1'), patch.object(module.subprocess, 'run'), patch.object(sys, 'argv', [str(DRIVER), '--reader', 'reader', '--attachment', '--schedule-command', 'backend', *(['--physical-release'] if physical else []), '--landing-frames', str(landing), '--place', 'place']):
                module.main()
            return list(events)
        physical = run(True)
        self.assertLess(physical.index('hang'), physical.index('magiccarpet = 0'))
        self.assertLess(physical.index('magiccarpet = 0'), physical.index('detach'))
        self.assertIn('physical-release', physical)
        self.assertNotIn('magiccarpet = 0', run(False))
        self.assertIn(('detach',8),run(True,landing=6))
        attached = False
        with self.assertRaisesRegex(RuntimeError, 'retained attachment'):
            run(True)
        self.assertNotIn('detach', events)
        self.assertEqual(events[-1], 'released')

    def test_physical_release_rejects_non_attachment_before_input(self):
        result = subprocess.run([sys.executable, str(DRIVER), '--reader', 'absent', '--physical-release', '--place', 'absent'], capture_output=True, text=True)
        self.assertNotEqual(result.returncode, 0)
        self.assertIn('--physical-release requires --attachment', result.stderr)


if __name__ == '__main__':
    unittest.main()
