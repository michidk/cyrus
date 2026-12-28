#!/usr/bin/env python3
"""Stopped-frame and key-readback contracts without executable bindings."""
import _paths  # noqa: F401  (dev/scripts on sys.path)
import copy
import importlib.util
import io
from pathlib import Path
import unittest
from unittest.mock import patch


def load(name):
    spec = importlib.util.spec_from_file_location(name, Path(__file__).parent.with_name(name + '.py'))
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


adapter = load('original-frame-session')
watchpoint = load('original-update-watchpoint')


class Boundary:
    def __init__(self):
        self.raw = dict(frame=80, keys={'ControlLeft': 0}, player={'health': 100})
        self.calls = []
        self.stride = 1

    def raw_snapshot(self):
        self.calls.append(('read', self.raw['frame']))
        return copy.deepcopy(self.raw)

    def next_boundary(self, timeout):
        self.raw['frame'] += self.stride

    def latch_key(self, key, action):
        self.calls.append(('key', self.raw['frame'], key, action))
        self.raw['keys'][key] = int(action == 'press')
        return self.raw_snapshot()


class RandomWriteTests(unittest.TestCase):
    def test_retains_each_verified_write_with_its_phase_and_timing(self):
        rows = []
        history = adapter.RandomWriteHistory(1, rows.append)
        timing = dict(scale=256, sample=7)
        history.observe(1103527590, 'loading', timing)
        timing['scale'] = 512
        history.observe(2524885223, 'ordinary-start:1', dict(scale=0))
        self.assertEqual([r['draw'] for r in rows], [1, 2])
        self.assertEqual(rows[0]['context']['scale'], 256)
        self.assertEqual(rows[1]['previous'], rows[0]['state'])
        self.assertEqual(rows[0]['phase'], 'loading')

    def test_rng_boundaries_reject_unobserved_writes_and_preserve_semantic_phase(self):
        history = adapter.RandomWriteHistory(1)
        context = dict(world=0, completed_updates=2)
        book = history.boundary('book', 1, context)
        context['world'] = 30
        history.observe(1103527590, 'reload', context)
        restored = history.boundary('restored', 1103527590, context)
        self.assertEqual(book, dict(name='book', state=1, draw=0,
                                   context=dict(world=0, completed_updates=2)))
        self.assertEqual(restored['draw'], 1)
        self.assertEqual(history.require_boundary('restored', 1103527590), restored)
        restored['context']['world'] = 99
        self.assertEqual(history.require_boundary('restored', 1103527590)['context']['world'], 30)
        with self.assertRaisesRegex(ValueError, 'unobserved RNG write'):
            history.boundary('first-source', 2524885223, context)
        history.observe(2524885223, 'ordinary', context)
        history.boundary('first-completed-body', 2524885223, context)
        with self.assertRaisesRegex(ValueError, 'restored.*first-completed-body'):
            history.require_boundary('restored', 2524885223)
        with self.assertRaisesRegex(ValueError, 'not observed'):
            history.require_boundary('missing', 1)

    def test_rng_boundary_names_states_and_context_are_required(self):
        history = adapter.RandomWriteHistory(1)
        for name, state, context in [('', 1, {}), ('load', True, {}),
                                     ('load', -1, {}), ('load', 1, None)]:
            with self.subTest(name=name, state=state, context=context), self.assertRaises(ValueError):
                history.boundary(name, state, context)
        history.boundary('load', 1, {})
        with self.assertRaisesRegex(ValueError, 'already observed'):
            history.boundary('load', 1, {})
        with self.assertRaises(ValueError):
            history.require_boundary('load', True)

    def test_missing_duplicate_reset_and_invalid_states_reject_without_advancing(self):
        for value in (2524885223, 1, -1, 2**32, True):
            rows = []
            history = adapter.RandomWriteHistory(1, rows.append)
            with self.subTest(value=value), self.assertRaises(ValueError):
                history.observe(value, 'startup', {})
            self.assertEqual(rows, [])
            self.assertEqual(history.state, 1)

    def test_wrapping_transition_and_emitter_failure_are_not_accepted_as_receipts(self):
        history = adapter.RandomWriteHistory(2**32 - 1)
        history.observe((history.state * 1103515245 + 12345) % 2**32, 'load', {})
        def fail(row):
            raise OSError('receipt unavailable')
        history = adapter.RandomWriteHistory(1, fail)
        with self.assertRaises(OSError):
            history.observe(1103527590, 'load', {})
        self.assertEqual(history.state, 1)


class ShortcutAcquisitionTests(unittest.TestCase):
    def test_shortcut_is_requested_before_last_body_and_released_after_book_ack(self):
        boundary = Boundary()
        boundary.raw['frame'] = 0
        calls = []
        def key(action):
            calls.append((action, boundary.raw['frame']))
        def book():
            boundary.raw['frame'] += 1
            return boundary.raw_snapshot()
        result = adapter.acquire_shortcut_entry(boundary, lambda r: r['frame'], 2, key, book)
        self.assertEqual(calls, [('press', 2), ('release', 3)])
        self.assertEqual(result['frame'], 3)

    def test_late_book_extra_body_and_failed_ack_release_and_reject(self):
        for result in (dict(frame=2), dict(frame=4), RuntimeError('no book')):
            boundary = Boundary()
            boundary.raw['frame'] = 0
            calls = []
            def book():
                if isinstance(result, Exception):
                    raise result
                return result
            with self.subTest(result=result), self.assertRaises((ValueError, RuntimeError)):
                adapter.acquire_shortcut_entry(boundary, lambda r: r['frame'], 2,
                                               calls.append, book)
            self.assertEqual(calls, ['press', 'release'])


class AcquisitionTests(unittest.TestCase):
    def acquire(self, frames, target=3):
        boundary = Boundary()
        rows = iter(dict(frame=f, random_state=i) for i, f in enumerate(frames))
        boundary.raw = next(rows)
        boundary.next_boundary = lambda timeout: setattr(boundary, 'raw', next(rows))
        history = []
        result = adapter.acquire_entry(boundary, lambda raw: raw['frame'], target,
                                       emit=history.append, max_observations=10)
        return result, history

    def test_loader_zero_writes_are_retained_before_consecutive_ordinary_starts(self):
        result, history = self.acquire([0, 0, 0, 1, 2, 3])
        self.assertEqual(result['frame'], 3)
        self.assertEqual([r['frame'] for r in history], [0, 0, 0, 1, 2, 3])
        self.assertEqual([r['random_state'] for r in history], list(range(6)))

    def test_late_attach_gaps_duplicates_and_resets_fail(self):
        for frames in ([1], [0, 2], [0, 1, 1], [0, 1, 0], [0, 1, 3]):
            with self.subTest(frames=frames), self.assertRaises(ValueError):
                self.acquire(frames)

    def test_zero_is_loader_only_and_not_an_admissible_target(self):
        with self.assertRaises(ValueError):
            self.acquire([0], target=0)


class FrameTests(unittest.TestCase):
    def session(self, boundary, emit=lambda raw: None):
        return adapter.FrameSession(boundary, lambda raw: raw['frame'],
                                    lambda raw: dict(player=raw['player']), emit)

    def test_attach_error_names_operation_target_and_same_runtime_preflight(self):
        import types
        boundary = object.__new__(watchpoint.Watchpoint)
        boundary.pid = 123
        boundary.libc = types.SimpleNamespace(ptrace=lambda *args: -1)
        with patch.object(watchpoint.ctypes, 'get_errno', return_value=13):
            with self.assertRaises(OSError) as raised:
                boundary.ptrace(16)
        self.assertEqual(raised.exception.errno, 13)
        self.assertIn('PTRACE_ATTACH', str(raised.exception))
        self.assertIn('pid 123', str(raised.exception))
        self.assertIn('same runtime', str(raised.exception))

    def test_key_is_acknowledged_before_advancing_and_all_frames_are_batched(self):
        boundary = Boundary()
        rows = []
        session = self.session(boundary, rows.append)
        self.assertEqual(session.input('ControlLeft', 'press'), 0)
        session.advance_to(3)
        self.assertEqual(session.input('ControlLeft', 'release'), 3)
        self.assertEqual([row['frame'] for row in rows], [80, 80, 81, 82, 83, 83])
        self.assertEqual([rows[index]['keys']['ControlLeft'] for index in (0, 1, -1)],
                         [0, 1, 0])
        self.assertEqual(session.snapshot(), dict(frame=3, player={'health': 100}))
        self.assertLess(boundary.calls.index(('key', 80, 'ControlLeft', 'press')),
                        boundary.calls.index(('read', 81)))

    def test_failed_input_evidence_retention_does_not_resume_game(self):
        boundary = Boundary()
        session = self.session(boundary)
        def reject(raw):
            raise OSError('evidence sink unavailable')
        session.emit = reject
        with self.assertRaisesRegex(OSError, 'evidence sink'):
            session.input('ControlLeft', 'press')
        self.assertEqual(boundary.raw['frame'], 80)
        self.assertEqual(session.current['keys']['ControlLeft'], 1)
        self.assertNotIn(('read', 81), boundary.calls)

    def test_skipped_duplicate_or_reset_frame_is_rejected_without_interpolation(self):
        for stride in (2, 0, -1):
            boundary = Boundary()
            boundary.stride = stride
            with self.subTest(stride=stride), self.assertRaisesRegex(ValueError, 'frame gap'):
                self.session(boundary).advance_to(1)

    def test_late_key_acknowledgement_is_rejected(self):
        boundary = Boundary()
        session = self.session(boundary)
        latch = boundary.latch_key
        def late(key, action):
            boundary.raw['frame'] += 1
            return latch(key, action)
        boundary.latch_key = late
        with self.assertRaisesRegex(ValueError, 'changed during'):
            session.input('ControlLeft', 'press')

    def test_readback_checks_both_slot_and_frame_without_resuming(self):
        boundary = object.__new__(watchpoint.Watchpoint)
        boundary.observations = {}
        boundary.stopped, boundary.pid, boundary.base = True, 123, 0
        boundary.config = dict(counter='frame', keys={'ControlLeft': dict(guest_offset=4, reader='keys.0')})
        # Synthetic memory models a documented 16-bit key slot, not an executable.
        class Memory(io.BytesIO):
            def close(self):
                pass
        memory = Memory(b'\0' * 8)
        def read():
            return dict(frame=7, keys=[int.from_bytes(memory.getvalue()[4:6], 'little')])
        boundary.raw_snapshot = read
        with patch('builtins.open', return_value=memory):
            self.assertEqual(boundary.latch_key('ControlLeft', 'press')['keys'], [1])
            self.assertEqual(boundary.latch_key('ControlLeft', 'release')['keys'], [0])
            boundary.raw_snapshot = lambda: dict(frame=7, keys=[0])
            with self.assertRaisesRegex(RuntimeError, 'did not acknowledge'):
                boundary.latch_key('ControlLeft', 'press')
            rows = iter([dict(frame=7, keys=[0]), dict(frame=8, keys=[1])])
            boundary.raw_snapshot = lambda: next(rows)
            with self.assertRaisesRegex(RuntimeError, 'frame advanced'):
                boundary.latch_key('ControlLeft', 'press')
        boundary.stopped = False
        with self.assertRaisesRegex(RuntimeError, 'running'):
            boundary.latch_key('ControlLeft', 'press')

    def test_loader_binding_cannot_be_reported_as_an_ordinary_update(self):
        boundary = object.__new__(watchpoint.Watchpoint)
        boundary.observations = {}
        boundary.config = dict(boundary_guest_offset=16)
        boundary.active_boundary = 24
        boundary.raw_snapshot = lambda: self.fail('custom boundary mislabeled as ordinary')
        with self.assertRaisesRegex(RuntimeError, 'ordinary boundary binding'):
            boundary.snapshot()

    def test_pause_stops_only_its_attached_emulator_and_is_idempotent(self):
        boundary = object.__new__(watchpoint.Watchpoint)
        boundary.observations = {}
        boundary.attached, boundary.stopped, boundary.pid = True, False, 123
        waits = []
        def wait(timeout):
            waits.append(timeout)
            boundary.stopped = True
        boundary.wait = wait
        with patch.object(watchpoint.os, 'kill') as kill:
            boundary.pause()
            boundary.pause()
            kill.assert_called_once_with(123, watchpoint.signal.SIGSTOP)
        self.assertEqual(waits, [5])
        boundary.attached = False
        with self.assertRaisesRegex(RuntimeError, 'unattached'):
            boundary.pause()

    def test_boundary_rebinding_is_stopped_and_does_not_resume_execution(self):
        boundary = object.__new__(watchpoint.Watchpoint)
        boundary.observations = {}
        boundary.stopped, boundary.base = True, 4096
        calls = []
        boundary.ptrace = lambda *args: calls.append(args)
        boundary.select_boundary(16)
        self.assertEqual(calls, [(6, 904, 0), (6, 848, 4112),
                                 (6, 896, 0), (6, 904, 1 | (1 << 16) | (3 << 18))])
        for invalid in (-4, 3, None):
            with self.assertRaisesRegex(ValueError, 'aligned'):
                boundary.select_boundary(invalid)
        boundary.stopped = False
        with self.assertRaisesRegex(RuntimeError, 'running'):
            boundary.select_boundary(32)
        self.assertEqual(len(calls), 4)

    def test_reader_returns_frame_and_all_observables_in_one_stopped_batch(self):
        import json
        from types import SimpleNamespace
        boundary = object.__new__(watchpoint.Watchpoint)
        boundary.observations = {}
        calls = []
        raw = dict(frame=8, world=2, actors=[], flags={'test': 1}, prompts=['test'],
                   timing={'consumed': 32}, keys=[1])
        def read():
            calls.append('read')
            print(json.dumps(raw))
        boundary.reader = SimpleNamespace(main=read)
        boundary.stopped = True
        self.assertEqual(boundary.raw_snapshot(), raw)
        self.assertEqual(calls, ['read'])
        boundary.stopped = False
        with self.assertRaisesRegex(RuntimeError, 'running'):
            boundary.raw_snapshot()
        self.assertEqual(calls, ['read'])


class WorldTransitionTests(unittest.TestCase):
    def session(self, worlds):
        boundary = Boundary()
        boundary.raw['world'] = 0
        steps = iter(worlds)
        def advance(timeout):
            world, frame = next(steps)
            boundary.raw.update(world=world, frame=frame)
        boundary.next_boundary = advance
        session = adapter.FrameSession(boundary, lambda raw: raw['frame'],
                                       lambda raw: dict(world=raw['world']))
        return session, boundary

    def test_expected_world_reset_is_explicit_and_next_world_can_resume_at_frame_zero(self):
        session, boundary = self.session([(0, 81), (1, 0), (1, 1)])
        receipt = session.wait_for_world(1, 3)
        self.assertEqual(receipt, dict(start=dict(world=0, frame=0), end=dict(world=1, frame=0), updates=2))
        self.assertEqual(session.input('ControlLeft', 'release'), 0)
        session.advance_to(1)
        self.assertEqual(session.snapshot(), dict(world=1, frame=1))

    def test_other_world_is_rejected_even_if_counter_is_consecutive(self):
        session, _ = self.session([(2, 81)])
        with self.assertRaisesRegex(ValueError, 'expected world 1, observed 2'):
            session.wait_for_world(1, 3)

    def test_same_world_counter_reset_or_skip_still_rejects(self):
        for frame in (0, 80, 82):
            session, _ = self.session([(0, frame)])
            with self.subTest(frame=frame), self.assertRaisesRegex(ValueError, 'frame gap'):
                session.wait_for_world(1, 3)

    def test_missing_world_is_bounded_and_already_arrived_world_is_idempotent(self):
        session, _ = self.session([(0, 81), (0, 82)])
        with self.assertRaisesRegex(TimeoutError, 'world 1.*2 updates'):
            session.wait_for_world(1, 2)
        self.assertEqual(session.wait_for_world(0, 0)['updates'], 0)

    def test_transition_requires_every_dialogue_checkpoint_before_arrival(self):
        session, _ = self.session([(0, 81), (1, 0)])
        checkpoints = [('Brennan first line', lambda state: state['frame'] == 1),
                       ('Brennan reply', lambda state: False)]
        with self.assertRaisesRegex(ValueError, 'missing checkpoint Brennan reply before world 1'):
            session.wait_for_world(1, 3, checkpoints=checkpoints)

    def test_dialogue_checkpoints_are_recorded_in_order_and_later_save_skips_them(self):
        session, _ = self.session([(0, 81), (0, 82), (1, 0)])
        checkpoints = [('first line', lambda state: state['frame'] == 1),
                       ('reply', lambda state: state['frame'] == 2)]
        receipt = session.wait_for_world(1, 3, checkpoints=checkpoints)
        self.assertEqual(receipt['checkpoints'], [dict(name='first line', updates=1), dict(name='reply', updates=2)])
        self.assertEqual(session.wait_for_world(1, 0, checkpoints=checkpoints)['updates'], 0)

    def test_no_world_or_unbounded_wait_rejects_before_advance(self):
        session, boundary = self.session([])
        with self.assertRaisesRegex(ValueError, 'nonnegative'):
            session.wait_for_world(1, -1)
        boundary.raw['world'] = 4294967295
        session.current = boundary.raw_snapshot()
        with self.assertRaisesRegex(ValueError, 'running source world'):
            session.wait_for_world(1, 2)


class ActorObservation(unittest.TestCase):
    def test_camera_exclusion_is_observed_without_claiming_update_admission(self):
        observer = adapter.ActorObserver([55])
        actor = dict(id=55, pointer=100, script_data=200, selected=False, health=250)
        read = lambda pointer: dict(actor)
        self.assertTrue(observer.observe(30, [actor], read)[0]['in_update_list'])
        off_list = observer.observe(30, [], read)[0]
        self.assertFalse(off_list['in_update_list'])
        self.assertEqual(off_list['health'], 250)
        self.assertTrue(observer.observe(30, [actor], read)[0]['in_update_list'])

    def test_recycled_allocation_rejects_instead_of_returning_stale_actor(self):
        observer = adapter.ActorObserver([55])
        actor = dict(id=55, pointer=100, script_data=200, selected=False)
        observer.observe(30, [actor], lambda pointer: dict(actor))
        with self.assertRaisesRegex(ValueError, 'identity changed'):
            observer.observe(30, [], lambda pointer: dict(actor, script_data=201))
        with self.assertRaisesRegex(ValueError, 'identity changed'):
            observer.observe(30, [dict(actor, pointer=101)], lambda pointer: dict(actor))

    def test_world_change_drops_old_bindings_before_any_read(self):
        observer = adapter.ActorObserver([55])
        actor = dict(id=55, pointer=100, script_data=200, selected=False)
        observer.observe(30, [actor], lambda pointer: dict(actor))
        def no_old_read(pointer):
            self.fail('read an allocation from the preceding world')
        self.assertEqual(observer.observe(1, [], no_old_read), [])


class WriteObservationTests(unittest.TestCase):
    def backend(self, stops):
        session = object.__new__(watchpoint.Watchpoint)
        session.base, session.stopped, session.observations = 4096, True, {}
        session.calls, session.registers = [], {}
        session.registers[848 + 7 * 8] = 1 | (1 << 16) | (3 << 18)
        def ptrace(op, offset=0, value=0):
            session.calls.append((op, offset, value))
            if op == 3: return session.registers.get(offset, 0)
            if op == 6: session.registers[offset] = value
        session.ptrace = ptrace
        def wait(timeout):
            import signal
            session.stopped = True
            session.registers[848 + 6 * 8] = stops.pop(0)
            return signal.SIGTRAP
        session.wait = wait
        return session

    def test_resume_and_actual_wait_stop_events_retain_host_timing_without_clock_writes(self):
        import signal
        session = self.backend([1])
        events = []
        session.execution_sink = events.append
        session.pid = 123
        session.wait = lambda timeout: watchpoint.Watchpoint.wait(session, timeout)
        with patch.object(watchpoint.os, 'waitpid', return_value=(123, (signal.SIGTRAP << 8) | 127)), patch.object(watchpoint.time, 'monotonic_ns', side_effect=[100, 200]):
            session.registers[848 + 6 * 8] = 1
            session.next_boundary(2)
        self.assertEqual(events, [dict(kind='resume', monotonic_ns=100),
                                  dict(kind='stop', monotonic_ns=200, signal=signal.SIGTRAP)])
        self.assertTrue(session.stopped)
        self.assertEqual([op for op, _, _ in session.calls], [7, 3, 6])

    def test_paired_access_watch_distinguishes_reads_from_writes_including_same_value_store(self):
        session = self.backend([2, 6, 1])
        seen = []
        session.observe_memory_access(1, 2, 32, 4, lambda access: seen.append(access))
        self.assertEqual((session.registers[848 + 7 * 8] >> 20) & 15, 15)
        self.assertEqual((session.registers[848 + 7 * 8] >> 24) & 15, 13)
        session.next_boundary(2)
        self.assertEqual(seen, ['read', 'write'])
        self.assertTrue(session.stopped)

    def test_access_observation_is_bounded_and_disarms_both_comparators(self):
        session = self.backend([2, 2])
        session.observe_memory_access(1, 2, 32, 4, lambda access: None)
        with self.assertRaisesRegex(RuntimeError, 'budget'):
            session.next_boundary(2, max_observations=1)
        session.stop_observing_write(1)
        session.stop_observing_write(2)
        self.assertEqual(session.observations, {})
        with self.assertRaises(ValueError):
            session.observe_memory_access(1, 1, 32, 4, lambda access: None)

    def test_access_callback_failure_and_simultaneous_boundary_remain_stopped(self):
        session = self.backend([3])
        def fail(access):
            self.assertEqual(access, watchpoint.MemoryAccess.READ)
            self.assertTrue(session.stopped)
            raise RuntimeError('capture failed')
        session.observe_memory_access(1, 2, 33, 1, fail)
        with self.assertRaisesRegex(RuntimeError, 'capture failed'):
            session.next_boundary(2)
        self.assertTrue(session.stopped)

    def test_mid_update_write_is_observed_without_becoming_an_ordinary_boundary(self):
        session = self.backend([2, 1])
        seen = []
        session.observe_write(1, 33, 1, lambda: seen.append(session.stopped))
        session.next_boundary(2)
        self.assertEqual(seen, [True])
        self.assertEqual(sum(c[0] == 7 for c in session.calls), 2)
        self.assertTrue(session.stopped)

    def test_observer_can_bind_result_write_and_simultaneous_frame_stop_is_retained(self):
        session = self.backend([2, 5])
        seen = []
        session.observe_write(1, 33, 1, lambda: session.observe_write(2, 40, 4, lambda: seen.append('result')))
        session.next_boundary(2)
        self.assertEqual(seen, ['result'])
        self.assertEqual(sum(c[0] == 7 for c in session.calls), 2)

    def test_completed_result_observer_disarms_before_stack_slot_reuse(self):
        session = self.backend([2, 1])
        seen = []
        def result():
            seen.append('complete')
            session.stop_observing_write(1)
        session.observe_write(1, 32, 4, result)
        session.next_boundary(2)
        self.assertEqual(seen, ['complete'])
        self.assertEqual(session.observations, {})
        self.assertEqual(session.registers[848 + 7 * 8], 1 | (1 << 16) | (3 << 18))

    def test_unbound_stop_or_observation_budget_exhaustion_rejects(self):
        session = self.backend([4])
        with self.assertRaisesRegex(RuntimeError, 'unidentified'):
            session.next_boundary(2)
        session = self.backend([2, 2])
        session.observe_write(1, 33, 1, lambda: None)
        with self.assertRaisesRegex(RuntimeError, 'budget'):
            session.next_boundary(2, max_observations=1)
        self.assertTrue(session.stopped)

    def test_invalid_bindings_and_callback_failure_leave_emulator_stopped(self):
        session = self.backend([])
        for slot, offset, size in [(0, 32, 4), (4, 32, 4), (1, 33, 4), (1, -1, 1), (1, 32, 3)]:
            with self.subTest(binding=(slot, offset, size)), self.assertRaises(ValueError):
                session.observe_write(slot, offset, size, lambda: None)
        session = self.backend([2])
        def fail(): raise ValueError('lost actor identity')
        session.observe_write(1, 33, 1, fail)
        with self.assertRaisesRegex(ValueError, 'identity'):
            session.next_boundary(2)
        self.assertTrue(session.stopped)


class NativeSourceProjectionTests(unittest.TestCase):
    def fields(self):
        return dict(attributes={'Health': 0}, position_q8=[1, 2, 3],
                    orientation={'matrix': [1, 0, 0]},
                    script_context=dict(name='ambient', main=0, local_offset=4))

    def test_temporary_source_is_independent_of_registry_identity_and_copied(self):
        fields = self.fields()
        projected = adapter.project_native_source('separate_temporary', fields)
        self.assertEqual(projected, dict(kind='separate_temporary', lifetime='process_global', state=fields))
        fields['attributes']['Health'] = 1
        self.assertEqual(projected['state']['attributes']['Health'], 0)
        self.assertNotIn('owner', projected)
        with self.assertRaises(ValueError):
            adapter.project_native_source('separate_temporary', self.fields(), owner={'world': 0, 'name': 'ambient'})

    def test_registry_source_requires_identity_and_never_becomes_a_temporary(self):
        with self.assertRaises(ValueError):
            adapter.project_native_source('registry_actor', self.fields())
        identity = {'world': 30, 'name': 'guard', 'instance': 1}
        observed = adapter.project_native_source('registry_actor', self.fields(), owner=identity)
        self.assertEqual(observed['owner'], identity)
        self.assertNotIn('lifetime', observed)
        self.assertEqual(observed['kind'], 'registry_actor')

    def test_missing_observation_is_explicit_and_unknown_storage_is_rejected(self):
        for kind in ('shell_temporary', 'unknown', None):
            with self.assertRaises(ValueError):
                adapter.project_native_source(kind, self.fields())
        fields = self.fields(); del fields['orientation']
        with self.assertRaisesRegex(ValueError, 'orientation'):
            adapter.project_native_source('separate_temporary', fields)
        fields['orientation'] = None
        self.assertIsNone(adapter.project_native_source('separate_temporary', fields)['state']['orientation'])


class OwnerReferenceTests(unittest.TestCase):
    def owner(self, token, name='WATER', kind='map-script', slot=24):
        return dict(token=token, identity=dict(kind=kind, name=name, slot=slot))

    def test_departed_owner_is_retained_as_evidence_without_dereference_or_slot_mapping(self):
        observer = adapter.OwnerReferenceObserver()
        before = observer.observe(0, 10, [self.owner(10)])
        self.assertEqual(before['status'], 'listed')
        after = observer.observe(30, 10, [self.owner(20, 'SCAFFOLD')])
        self.assertEqual(after['status'], 'unlisted')
        self.assertEqual(after['previous']['world'], 0)
        self.assertEqual(after['previous']['identity']['name'], 'WATER')
        self.assertIsNone(after['current'])
        self.assertEqual(after['allocation_lifetime'], 'unobserved')

    def test_reused_token_and_source_reassignment_are_distinct(self):
        observer = adapter.OwnerReferenceObserver()
        observer.observe(0, 10, [self.owner(10)])
        reused = observer.observe(30, 10, [self.owner(10, 'SCAFFOLD')])
        self.assertEqual(reused['status'], 'identity_changed')
        self.assertEqual(reused['previous']['identity']['name'], 'WATER')
        changed = observer.observe(30, 20, [self.owner(20, 'OTHER')])
        self.assertEqual(changed['status'], 'reassigned')
        self.assertEqual(changed['current']['identity']['name'], 'OTHER')

    def test_missing_duplicate_and_null_references_are_explicit(self):
        observer = adapter.OwnerReferenceObserver()
        self.assertEqual(observer.observe(0, 0, [])['status'], 'null')
        self.assertEqual(observer.observe(0, 10, [])['status'], 'unlisted')
        with self.assertRaisesRegex(ValueError, 'duplicate'):
            observer.observe(0, 10, [self.owner(10), self.owner(10)])
        with self.assertRaises(ValueError):
            observer.observe(0, True, [])


if __name__ == '__main__':
    unittest.main()
