#!/usr/bin/env python3
"""Exercise world-sweep against a fake control socket without loading an install."""
import _paths  # noqa: F401  (dev/scripts on sys.path)
import contextlib
import importlib.util
import io
import json
import harness
from pathlib import Path
import unittest
from unittest.mock import patch

spec = importlib.util.spec_from_file_location("world_sweep", Path(__file__).parent.with_name("world-sweep.py"))
sweep = importlib.util.module_from_spec(spec)
spec.loader.exec_module(sweep)


class WorldSweepTests(unittest.TestCase):
    def run_sweep(self, frames, generations=None, actors=False, script_error=False, console_error=False, flag=False, script_states=None, readiness_error=None, switch_at=None, expect_transition=False, failure=None):
        now = [0]
        frames = iter(frames)
        generations = iter(generations) if generations else None

        class Connection:
            def __enter__(self):
                return self

            def __exit__(self, *args):
                pass

            def sendall(self, request):
                cmd = json.loads(request)["cmd"]
                if cmd["type"] == "state":
                    result = {"state": "InGame", "scene_ready": True, "scene": "ISLAND" if switch_at is not None and now[0] >= switch_at else "START"}
                    if script_states:
                        result["scripts"] = {"state": next(script_states, "Loaded"), "error": readiness_error}
                    # Readiness does not sample game_seconds.
                    result["clock"] = {"game_seconds": now[0]}
                elif cmd["type"] == "scripts":
                    if script_error and cmd["limit"] in (1, 64, 1024):
                        self.reply = (json.dumps({"ok": False, "error": "script world is not prepared"}) + "\n").encode()
                        return
                    result = {
                        "actors": [], "world": 1,
                        "generation": next(generations) if generations else (8 if switch_at is not None and now[0] >= switch_at else 7),
                        "content_id": "synthetic",
                    }
                    if actors and cmd["limit"] in (64, 1024) and cmd["offset"] == 0:
                        result["actors"] = [{"name": "actor", "failure": failure}]
                    if cmd["limit"] == 1:
                        result["globals"] = {"world_loop_frame": next(frames)}
                elif cmd["type"] == "console":
                    result = {
                        "console": {
                            "lines": [
                                {"text": cmd["line"], "report": False},
                                {"text": "setflag failed" if console_error else "scene2 Number 1 set=false", "report": True},
                                {"text": "", "report": False},
                            ] if cmd.get("line") else []
                        }
                    }
                else:
                    result = {}
                self.reply = (json.dumps({"ok": True, "result": result}) + "\n").encode()

            def settimeout(self, timeout):
                pass

            def makefile(self, mode):
                return self

            def write(self, request):
                self.sendall(request)

            def flush(self):
                pass

            def readline(self):
                return self.reply.decode()

        output = io.StringIO()
        argv = ["world-sweep.py", "--seconds", "1"]
        if flag:
            argv += ["--flag", "START:scene2=1"]
        if expect_transition:
            argv += ["--expect-transition"]
        argv += ["START"]
        with patch.object(harness.socket, "create_connection", side_effect=lambda *a, **k: Connection()), \
             patch.object(sweep.time, "time", side_effect=lambda: now[0]), \
             patch.object(sweep.time, "sleep", side_effect=lambda seconds: now.__setitem__(0, now[0] + seconds)), \
             patch.object(sweep.sys, "argv", argv), \
             contextlib.redirect_stdout(output):
            return sweep.main(), output.getvalue()

    def test_host_clock_does_not_hide_a_stalled_script_loop(self):
        result, output = self.run_sweep([0, 0])
        self.assertEqual(result, 1)
        self.assertIn("script world_loop_frame did not advance (0)", output)

    def test_missing_script_loop_counter_cannot_pass(self):
        result, output = self.run_sweep([None, None])
        self.assertEqual(result, 1, output)

    def test_world_replacement_cannot_look_like_loop_progress(self):
        result, output = self.run_sweep([3, 4], generations=[7, 7, 8])
        self.assertEqual(result, 1, output)
        self.assertIn("script world identity changed", output)

    def test_actor_pages_cannot_mix_generations(self):
        result, output = self.run_sweep([3, 4], generations=[7, 7, 8, 7, 7, 7], actors=True)
        self.assertEqual(result, 1, output)
        self.assertIn("world identity changed during actor pagination", output)

    def test_transient_unprepared_script_sample_fails_contextually(self):
        result, output = self.run_sweep([3, 4], script_error=True)
        self.assertEqual(result, 1, output)
        self.assertIn("script world identity changed or unavailable", output)

    def test_persistent_unprepared_script_pagination_fails_contextually(self):
        result, output = self.run_sweep([None, None], script_error=True)
        self.assertEqual(result, 1, output)
        self.assertIn("world identity unavailable during actor pagination", output)

    def test_scene_ready_waits_for_script_world_loaded(self):
        result, output = self.run_sweep([3, 4], script_states=iter(["Loading", "Loaded"]))
        self.assertEqual(result, 0, output)

    def test_failed_script_world_reports_readiness_cause_before_polling_actors(self):
        result, output = self.run_sweep(
            [], script_states=iter(["Loading", "Failed"]),
            readiness_error="CYRUS group 74: animation sound scene binding unavailable",
        )
        self.assertEqual(result, 1, output)
        self.assertIn(
            "START: script world failed during readiness: CYRUS group 74: animation sound scene binding unavailable",
            output,
        )

    def test_expected_transition_is_followed_into_the_destination_world(self):
        result, output = self.run_sweep([3, 4, 5, 6, 7], switch_at=11, expect_transition=True)
        self.assertEqual(result, 0, output)
        self.assertIn("START: scene left for ISLAND", output)
        self.assertIn("ISLAND: 0 failing actors", output)

    def test_destination_actor_failures_after_a_transition_are_reported(self):
        result, output = self.run_sweep([3, 4, 5, 6, 7], switch_at=11, expect_transition=True, actors=True, failure="unsupported branch")
        self.assertEqual(result, 1, output)
        self.assertIn("ISLAND: actor: unsupported branch", output)

    def test_destination_that_does_not_advance_fails(self):
        result, output = self.run_sweep([3, 3, 3, 3, 3], switch_at=11, expect_transition=True)
        self.assertEqual(result, 1, output)
        self.assertIn("did not advance after leaving START", output)

    def test_transition_without_the_option_remains_a_failure(self):
        result, output = self.run_sweep([3, 4, 5, 6, 7], switch_at=11)
        self.assertEqual(result, 1, output)

    def test_direct_scene_state_remains_compatible(self):
        result, output = self.run_sweep([3, 4])
        self.assertEqual(result, 0, output)

    def test_running_script_loop_passes(self):
        result, output = self.run_sweep([3, 4])
        self.assertEqual(result, 0, output)

    def test_confirmed_setflag_with_running_loop_passes(self):
        result, output = self.run_sweep([3, 4], flag=True)
        self.assertEqual(result, 0, output)

    def test_setflag_error_cannot_be_hidden_by_a_running_loop(self):
        result, output = self.run_sweep([3, 4], console_error=True, flag=True)
        self.assertEqual(result, 1, output)
        self.assertIn("setflag failed", output)


if __name__ == "__main__":
    unittest.main()
