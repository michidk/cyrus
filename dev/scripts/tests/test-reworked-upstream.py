"""Network-free checks for the upstream adapter; optional exact-output acceptance."""

import ast
import hashlib
import importlib.util
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import time
import unittest
from unittest.mock import patch


ROOT = Path(__file__).resolve().parents[3]
SCRIPT = ROOT / "crates/cyrus-assets/src/model_pack/upstream.py"
SPEC = importlib.util.spec_from_file_location("upstream_adapter_test", SCRIPT)
ADAPTER = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(ADAPTER)


class UpstreamAdapterTests(unittest.TestCase):
    def test_checkpoints_require_identical_inputs_and_untouched_output(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            references = root / "references"
            references.mkdir()
            reference = references / "fixture"
            reference.write_bytes(b"source map")
            output = root / "fixture.json"
            output.write_bytes(b"upstream output")
            identity = {"revision": ADAPTER.REVISION}
            checkpoint = {"identity": identity, "output": ADAPTER.source_digest(output),
                          "references": ADAPTER.reference_digests(root)}
            (root / "fixture-checkpoint.json").write_text(ADAPTER.json.dumps(checkpoint))
            self.assertTrue(ADAPTER.completed_model(root, root, "fixture", identity))
            self.assertFalse(ADAPTER.completed_model(root, root, "fixture", {"revision": "other"}))
            output.write_bytes(b"changed output")
            self.assertFalse(ADAPTER.completed_model(root, root, "fixture", identity))
            output.write_bytes(b"upstream output")
            reference.write_bytes(b"changed source")
            self.assertFalse(ADAPTER.completed_model(root, root, "fixture", identity))

    def test_family_workers_are_fresh_processes_with_separate_receipts(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            helper = root / "worker.py"
            helper.write_text(
                "import json,os,pathlib,sys\n"
                "receipt=pathlib.Path(sys.argv[sys.argv.index('--receipt')+1])\n"
                "receipt.write_text(json.dumps({'pid':os.getpid()}))\n")
            with patch.object(ADAPTER, "__file__", str(helper)):
                first = ADAPTER.run_family(root, root, Path("blender"), root / "catalog", "first", set(), True)
                second = ADAPTER.run_family(root, root, Path("blender"), root / "catalog", "second", set(), True)
            self.assertNotEqual(first["pid"], second["pid"])
            self.assertNotIn(os.getpid(), (first["pid"], second["pid"]))
            self.assertFalse(ADAPTER.CHILDREN)

    def test_catalogue_rejects_an_unpinned_revision_before_loading(self):
        with patch.object(ADAPTER, "load_upstream") as load:
            with self.assertRaisesRegex(RuntimeError, "revision mismatch"):
                ADAPTER.load_catalog(Path("unused"), {"revision": "other"})
            load.assert_not_called()

    def test_catalogue_exports_only_unique_requested_recipes_and_reports_fallbacks(self):
        def worker(cache, output, blender, catalog, name, requested, inventory):
            if inventory:
                return {"status": "loaded", "models": ["barrel", "mkcrate1"] if name == "cooperage" else ["mkcrate1"]}
            self.assertEqual(requested, {"barrel"})
            return {"results": {"barrel": {"status": "generated", "family": "cooperage"}}}
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            with patch.object(ADAPTER, "checked_source"), patch.object(ADAPTER, "run_family", side_effect=worker):
                ADAPTER.generate_catalog(root, root, Path("blender"),
                    {"revision": ADAPTER.REVISION, "families": ["cooperage", "other"], "files": {}},
                    {"barrel", "mkcrate1", "unknown"})
            self.assertEqual(ADAPTER.json.loads((root / "models.json").read_text()), ["barrel"])
            report = ADAPTER.json.loads((root / "coverage.json").read_text())
            self.assertEqual(report["models"]["mkcrate1"]["status"], "original")
            self.assertEqual(report["models"]["unknown"]["status"], "original")

    def test_failed_recipe_never_admits_a_stale_output(self):
        def worker(cache, output, blender, catalog, name, requested, inventory):
            if inventory:
                return {"status": "loaded", "models": ["barrel"]}
            return {"results": {"barrel": {"status": "original", "reason": "missing original shell"}}}
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            (root / "barrel.json").write_text("stale")
            with patch.object(ADAPTER, "checked_source"), patch.object(ADAPTER, "run_family", side_effect=worker):
                with self.assertRaisesRegex(RuntimeError, "No requested upstream recipes completed"):
                    ADAPTER.generate_catalog(root, root, Path("blender"),
                        {"revision": ADAPTER.REVISION, "families": ["cooperage"], "files": {}}, {"barrel"})
            self.assertEqual(ADAPTER.json.loads((root / "models.json").read_text()), [])
            report = ADAPTER.json.loads((root / "coverage.json").read_text())
            self.assertEqual(report["models"]["barrel"]["reason"], "missing original shell")

    def test_bad_cached_code_is_never_executed_or_replaced(self):
        with tempfile.TemporaryDirectory() as temporary:
            folder = Path(temporary)
            target = folder / "skins.py"
            target.write_bytes(b"not the pinned source")
            with patch.object(ADAPTER.urllib.request, "urlopen") as fetch:
                with self.assertRaisesRegex(RuntimeError, "checksum mismatch"):
                    ADAPTER.checked_source(folder, "skins.py")
                fetch.assert_not_called()
            self.assertEqual(target.read_bytes(), b"not the pinned source")

    def test_offline_missing_code_does_not_download(self):
        with tempfile.TemporaryDirectory() as temporary:
            with patch.object(ADAPTER.urllib.request, "urlopen") as fetch:
                with self.assertRaisesRegex(RuntimeError, "Missing pinned"):
                    ADAPTER.checked_source(Path(temporary), "skins.py", offline=True)
                fetch.assert_not_called()

    def test_only_disconnected_imports_are_removed(self):
        source = b"from core.heavy_lock import missing\nVALUE=3\ndef original(value):\n    return value * VALUE\n"
        module = ADAPTER.upstream_module("cage_sculpt", Path("cage_sculpt.py"), source)
        self.assertEqual(module.original(7), 21)
        expected = ast.parse(source).body[-1]
        self.assertEqual(module.original.__code__.co_code,
                         compile(ast.Module(body=[expected], type_ignores=[]), "original.py", "exec").co_consts[0].co_code)

    def test_nonportable_entry_points_fail_without_art_fallback(self):
        with self.assertRaisesRegex(RuntimeError, "not supported"):
            ADAPTER.unavailable()

    def test_managed_subprocess_preserves_failure_and_reaps_children(self):
        with self.assertRaises(subprocess.CalledProcessError):
            ADAPTER.managed_run([sys.executable, "-c", "raise SystemExit(7)"], check=True)
        self.assertFalse(ADAPTER.CHILDREN)

    def test_normal_completion_reaps_children(self):
        result = ADAPTER.managed_run([sys.executable, "-c", "print('version')"], check=True, capture_output=True)
        self.assertEqual(result.returncode, 0)
        self.assertEqual(result.stdout.strip(), b"version")
        self.assertFalse(ADAPTER.CHILDREN)

    def assert_process_stopped(self, process):
        deadline = time.monotonic() + 5
        while True:
            status = Path(f"/proc/{process}/stat")
            if not status.exists() or status.read_text().split()[2] == "Z":
                return
            self.assertLess(time.monotonic(), deadline, f"owned process {process} survived cancellation")
            time.sleep(.05)

    @unittest.skipUnless(sys.platform == "linux", "Linux process-group observation")
    def test_worker_timeout_and_failure_stop_nested_children(self):
        for failure in (False, True):
            with self.subTest(failure=failure), tempfile.TemporaryDirectory() as temporary:
                receipt = Path(temporary) / "child"
                worker = (
                    "import pathlib,subprocess,sys,time;"
                    "child=subprocess.Popen([sys.executable,'-c','import time;time.sleep(60)']);"
                    f"pathlib.Path({str(receipt)!r}).write_text(str(child.pid));"
                    + ("raise SystemExit(7)" if failure else "time.sleep(60)")
                )
                try:
                    expected = subprocess.CalledProcessError if failure else subprocess.TimeoutExpired
                    with self.assertRaises(expected):
                        ADAPTER.managed_run([sys.executable, "-c", worker], check=True,
                                            timeout=2, start_new_session=True)
                    self.assertTrue(receipt.exists(), "worker did not spawn its nested child")
                    self.assert_process_stopped(int(receipt.read_text()))
                    self.assertFalse(ADAPTER.CHILDREN)
                finally:
                    if receipt.exists():
                        try:
                            os.kill(int(receipt.read_text()), 9)
                        except ProcessLookupError:
                            pass

    @unittest.skipUnless(sys.platform == "linux", "Linux process-group observation")
    def test_parent_cancellation_stops_worker_and_nested_child(self):
        with tempfile.TemporaryDirectory() as temporary:
            receipt = Path(temporary) / "pids"
            worker = (
                "import os,pathlib,subprocess,sys,time;"
                "child=subprocess.Popen([sys.executable,'-c','import time;time.sleep(60)']);"
                f"pathlib.Path({str(receipt)!r}).write_text(str(os.getppid())+' '+str(os.getpid())+' '+str(child.pid));"
                "time.sleep(60)"
            )
            helper = (
                "import importlib.util,os,sys,threading;"
                f"spec=importlib.util.spec_from_file_location('adapter',{str(SCRIPT)!r});"
                "module=importlib.util.module_from_spec(spec);spec.loader.exec_module(module);"
                "threading.Thread(target=module.watch_parent,args=(os.getppid(),),daemon=True).start();"
                f"module.managed_run([sys.executable,'-c',{worker!r}],start_new_session=True)"
            )
            launcher = subprocess.Popen([sys.executable, "-c",
                f"import subprocess,sys,time;subprocess.Popen([sys.executable,'-c',{helper!r}]);time.sleep(60)"])
            owned = []
            try:
                deadline = time.monotonic() + 10
                while not receipt.exists():
                    self.assertLess(time.monotonic(), deadline, "nested worker did not start")
                    time.sleep(.05)
                owned = [int(value) for value in receipt.read_text().split()]
                launcher.kill()
                launcher.wait(timeout=5)
                for process in owned:
                    self.assert_process_stopped(process)
            finally:
                if launcher.poll() is None:
                    launcher.kill()
                    launcher.wait()
                for process in owned:
                    try:
                        os.kill(process, 9)
                    except ProcessLookupError:
                        pass

    @unittest.skipUnless(sys.platform == "linux", "Linux process-lifetime observation")
    def test_parent_cancellation_stops_helper_and_owned_child(self):
        with tempfile.TemporaryDirectory() as temporary:
            receipt = Path(temporary) / "pids"
            helper = (
                "import importlib.util,os,pathlib,subprocess,sys,threading,time;"
                f"spec=importlib.util.spec_from_file_location('adapter',{str(SCRIPT)!r});"
                "module=importlib.util.module_from_spec(spec);spec.loader.exec_module(module);"
                "child=subprocess.Popen([sys.executable,'-c','import time;time.sleep(60)']);"
                "module.CHILDREN[child]=False;"
                "threading.Thread(target=module.watch_parent,args=(os.getppid(),),daemon=True).start();"
                f"pathlib.Path({str(receipt)!r}).write_text(str(os.getpid())+' '+str(child.pid));"
                "time.sleep(60)"
            )
            launcher = subprocess.Popen([sys.executable, "-c",
                f"import subprocess,sys,time;subprocess.Popen([sys.executable,'-c',{helper!r}]);time.sleep(60)"])
            owned = []
            try:
                deadline = time.monotonic() + 10
                while not receipt.exists():
                    self.assertLess(time.monotonic(), deadline, "helper did not start")
                    time.sleep(.05)
                owned = [int(value) for value in receipt.read_text().split()]
                launcher.kill()
                launcher.wait(timeout=5)
                for process in owned:
                    deadline = time.monotonic() + 5
                    while True:
                        status = Path(f"/proc/{process}/stat")
                        if not status.exists() or status.read_text().split()[2] == "Z":
                            break
                        self.assertLess(time.monotonic(), deadline, f"owned process {process} survived cancellation")
                        time.sleep(.05)
            finally:
                if launcher.poll() is None:
                    launcher.kill()
                    launcher.wait()
                for process in owned:
                    try:
                        os.kill(process, 9)
                    except ProcessLookupError:
                        pass

    @unittest.skipUnless(os.environ.get("CYRUS_REWORKED_UPSTREAM_CACHE"), "no upstream cache for exact-output acceptance")
    def test_exported_output_is_exact_original_recipe_result(self):
        import numpy as np
        from PIL import Image

        cache = Path(os.environ["CYRUS_REWORKED_UPSTREAM_CACHE"])
        output = Path(os.environ["CYRUS_REWORKED_UPSTREAM_OUTPUT"])
        family, sources = ADAPTER.load_upstream(cache, offline=True)
        for relative, (_, data) in sources.items():
            self.assertEqual(hashlib.sha256(data).hexdigest(), ADAPTER.FILES[relative])
        from remodel import finish_job, payloads
        raw = family.FAMILY.models["barrel"](None).joined()
        openness = np.load(cache / "work/open.npz")["barrel"].ravel()
        exact = finish_job((raw, openness, family.FAMILY.shade, family.FAMILY.thin))
        exact = {key: np.concatenate([np.asarray(part["verts"])[np.asarray(part["tris"], dtype=int)].reshape(-1, 11)
                                     for part in payloads(corners)]) for key, corners in exact.items()}
        self.assertEqual(set(exact), {"red oak", "iron"})
        for key, corners in exact.items():
            name = key.replace(" ", "-")
            np.testing.assert_array_equal(corners, np.load(output / f"{name}.npy", allow_pickle=False))
            color, normal = family.FAMILY.skins[key]().images()
            self.assertEqual(color.tobytes(), Image.open(output / f"{name}.png").tobytes())
            self.assertEqual(normal.tobytes(), Image.open(output / f"{name}-normal.png").tobytes())
        with tempfile.TemporaryDirectory() as temporary:
            with patch("remodel.bake_openness", return_value={"barrel": openness}):
                ADAPTER.export_model(family.FAMILY, "barrel", cache, Path(temporary), Path("blender"))
            generic = ADAPTER.json.loads((Path(temporary) / "barrel.json").read_text())
            self.assertEqual(generic["revision"], ADAPTER.REVISION)
            for key, corners in exact.items():
                material = generic["materials"][key]
                np.testing.assert_array_equal(np.asarray(material["rows"]), corners)
                color, normal = family.FAMILY.skins[key]().images()
                self.assertEqual(bytes(material["color"]), color.convert("RGBA").tobytes())
                self.assertEqual(bytes(material["normal"]), normal.convert("RGBA").tobytes())


if __name__ == "__main__":
    unittest.main()
