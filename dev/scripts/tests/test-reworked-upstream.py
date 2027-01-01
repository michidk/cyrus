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
import types
import unittest
from unittest.mock import patch


ROOT = Path(__file__).resolve().parents[3]
SCRIPT = ROOT / "crates/cyrus-assets/src/model_pack/upstream.py"
SPEC = importlib.util.spec_from_file_location("upstream_adapter_test", SCRIPT)
ADAPTER = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(ADAPTER)


class UpstreamAdapterTests(unittest.TestCase):
    def test_upstream_definitions_exclude_exporter_side_effects(self):
        source = b"raise RuntimeError('exporter executed')\nFIRST, SECOND = 1, 2\ndef combine(value):\n return value + FIRST + SECOND\n"
        scope = ADAPTER.upstream_definitions(Path("fixture.py"), source,
                                             {"FIRST", "SECOND", "combine"}, {})
        self.assertEqual(scope["combine"](3), 6)
        with self.assertRaisesRegex(RuntimeError, "Missing upstream definitions"):
            ADAPTER.upstream_definitions(Path("fixture.py"), source, {"missing"}, {})

    def test_original_texture_namespace_checks_cached_bytes_and_paths(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            inputs = object.__new__(ADAPTER.OriginalInputs)
            inputs.load = lambda: None
            inputs.cache = root
            inputs.textures_primed = False
            inputs.textures = types.SimpleNamespace(root=root / "textures", written={})
            inputs.textures.root.mkdir()
            texture = inputs.textures.root / "canonical.dds"
            texture.write_bytes(b"encoded source pixels")
            digest = ADAPTER.source_digest(texture)
            with patch.object(ADAPTER.importlib.metadata, "version", return_value="fixture"):
                identity = {"adapter": ADAPTER.source_digest(SCRIPT), "sources": ADAPTER.INPUT_FILES,
                            "metadata": ADAPTER.METADATA_FILES, "python": sys.version,
                            "packages": {name: "fixture" for name in ("numpy", "Pillow")}}
                key = hashlib.sha256(ADAPTER.json.dumps(identity, sort_keys=True).encode()).hexdigest()
                namespace = root / f"texture-namespace-{key}.json"
                namespace.write_text(ADAPTER.json.dumps({digest: "canonical.dds"}))
                inputs.prime_textures()
                self.assertEqual(inputs.textures.written, {bytes.fromhex(digest): "canonical.dds"})
                inputs.textures_primed = False
                texture.write_bytes(b"different pixels")
                with self.assertRaisesRegex(RuntimeError, "namespace changed"):
                    inputs.prime_textures()
                outside = root / "outside.dds"
                outside.write_bytes(b"encoded source pixels")
                namespace.write_text(ADAPTER.json.dumps({digest: "../outside.dds"}))
                with self.assertRaisesRegex(RuntimeError, "namespace changed"):
                    inputs.prime_textures()

    def test_upstream_metadata_does_not_execute_exporters_or_read_game_assets(self):
        source = b"raise RuntimeError('exporter executed')\nTEX_DIR, OTHER = 'original/path', 'other'\n"
        with patch.dict(ADAPTER.sys.modules):
            module = ADAPTER.upstream_constants("fixture", Path("upstream.py"), source, {"TEX_DIR"})
            self.assertEqual(module.TEX_DIR, "original/path")
            with self.assertRaises((ValueError, RuntimeError)):
                ADAPTER.upstream_constants("fixture", Path("upstream.py"), b"TEX_DIR = fetch_game_asset()", {"TEX_DIR"})

    def test_decoded_frames_are_fingerprinted_and_remain_in_original_units(self):
        with tempfile.TemporaryDirectory() as temporary, patch.dict(os.environ):
            root = Path(temporary)
            install, cache = root / "install", root / "cache"
            install.mkdir()
            handoff = root / "handoff"
            handoff.mkdir()
            frames = handoff / "frames.json"
            frames.write_text("[[[1,2,3]],[[4,5,6]]]")
            listing = handoff / "listing.json"
            listing.write_text('{"island/flag":"frames.json"}')
            os.environ["CYRUS_REWORKED_FRAMES"] = str(listing)
            os.environ.pop("CYRUS_REWORKED_IMAGES", None)
            snapshot = ADAPTER.snapshot_install(cache, install)
            record = ADAPTER.json.loads(snapshot.read_text())["frames"]["island/flag"]
            self.assertEqual(record["sha256"], hashlib.sha256(frames.read_bytes()).hexdigest())
            listing.write_text('{"island/flag":"../outside"}')
            (root / "outside").write_text("not an input")
            with self.assertRaisesRegex(RuntimeError, "escape cache"):
                ADAPTER.snapshot_install(cache, install)

    def test_refinement_keeps_the_upstream_uv_transport_function(self):
        source = b"from asset_convert.nif.render_shapes import carried_uv\ndef move():\n    return carried_uv()\n"
        with patch.dict(ADAPTER.sys.modules), patch.object(ADAPTER, "DISCONNECTED", {"refine": {"asset_convert.nif.render_shapes"}}):
            module = ADAPTER.upstream_module("refine", Path("refine.py"), source,
                                             {"carried_uv": lambda: "upstream transport"})
            self.assertEqual(module.move(), "upstream transport")

    def test_pixel_transport_is_lossless_without_resampling(self):
        import io
        try:
            from PIL import Image
        except ImportError:
            self.skipTest("Pillow is required for encoded pixel acceptance")
        image = Image.new("RGBA", (4096, 4096), (128, 128, 255, 37))
        decoded = Image.open(io.BytesIO(bytes(ADAPTER.encoded_pixels(image)["png"])))
        self.assertEqual(decoded.size, image.size)
        self.assertEqual(decoded.tobytes(), image.tobytes())

    def test_shared_family_skin_is_painted_once_without_changing_pixels(self):
        try:
            from PIL import Image
        except ImportError:
            self.skipTest("Pillow is required for shared skin acceptance")
        from unittest.mock import Mock
        color = Image.new("RGBA", (4, 4), (19, 37, 89, 255))
        normal = Image.new("RGBA", (4, 4), (128, 128, 255, 37))
        painter = Mock(return_value=types.SimpleNamespace(images=lambda: (color, normal)))
        with patch.object(ADAPTER, "PAINTED_SKINS", ADAPTER.OrderedDict()):
            first = ADAPTER.painted_skin(painter)
            second = ADAPTER.painted_skin(painter)
        painter.assert_called_once()
        self.assertEqual(first, second)
        import io
        self.assertEqual(Image.open(io.BytesIO(first[1])).tobytes(), color.tobytes())
        self.assertEqual(Image.open(io.BytesIO(first[2])).tobytes(), normal.tobytes())

    def test_loose_frames_never_replace_a_scene_embedded_model(self):
        try:
            import numpy as np
        except ImportError:
            self.skipTest("NumPy is required for original frame handoff acceptance")
        with tempfile.TemporaryDirectory() as temporary, patch.dict(ADAPTER.sys.modules):
            root = Path(temporary)
            frames = root / "frames.json"
            frames.write_text('[[[1,2,3]],[[4,5,6]]]')
            inputs = object.__new__(ADAPTER.OriginalInputs)
            inputs.manifest = {"frames": {"*/animated": {"path": str(frames), "sha256": ADAPTER.source_digest(frames)}}}
            segments = {}
            inputs.library = types.SimpleNamespace(rob=lambda scene: (segments, b""))
            ADAPTER.sys.modules["tes4_export.redguard_library"] = types.SimpleNamespace(ROB_EXTERNAL=512)
            ADAPTER.sys.modules["tes4_export.redguard_scene"] = types.SimpleNamespace(to_skyrim_dir=lambda point: point)
            np.testing.assert_array_equal(inputs.frames("island", "animated"), [[[1,2,3]],[[4,5,6]]])
            segments["ANIMATED"] = types.SimpleNamespace(kind=0)
            with self.assertRaisesRegex(RuntimeError, "Missing rgpre-decoded original frames"):
                inputs.frames("island", "animated")
            segments["ANIMATED"].kind = 512
            self.assertEqual(inputs.frames("island", "animated").shape, (2,1,3))

    def test_node_qualified_rows_use_upstream_skin_and_look_names(self):
        try:
            import numpy as np
        except ImportError:
            self.skipTest("NumPy is required for upstream node/material acceptance")
        look = types.SimpleNamespace(files=(), cutout=False, solid=1, glow=0, mapped=False,
                                     through=0, both_sides=True)
        painter = object()
        family = types.SimpleNamespace(skins={"iron": painter}, looks={"iron": look})
        rows = np.arange(33).reshape(3, 11)
        remodel = types.SimpleNamespace(Look=lambda: look, payloads=lambda corners: [
            {"verts": corners, "tris": [[0, 1, 2]]}])
        with patch.dict(ADAPTER.sys.modules, {"remodel": remodel}), \
             patch.object(ADAPTER, "painted_skin", return_value=((1, 1), b"color", b"normal")) as paint:
            result = ADAPTER.painted_materials(family, {"Gate/iron": rows, "iron": rows})
        self.assertEqual(set(result), {"Gate/iron", "iron"})
        self.assertTrue(result["Gate/iron"]["look"]["both_sides"])
        np.testing.assert_array_equal(result["Gate/iron"]["rows"], rows)
        self.assertEqual(paint.call_args_list, [unittest.mock.call(painter)] * 2)

    def test_family_inventory_and_dispatch_include_original_sculpt_recipes(self):
        family = types.SimpleNamespace(models={"joined": object()})
        module = types.SimpleNamespace(FAMILY=family, STATUES={"sculpted": object()})
        with tempfile.TemporaryDirectory() as temporary, patch.object(ADAPTER, "load_catalog", return_value=(module, {})):
            root = Path(temporary)
            inventory = ADAPTER.family_job(root, root, Path("blender"), {}, "cooperage", set(), True)
            self.assertEqual(inventory["models"], ["joined", "sculpted"])
            def export(*args):
                (root / f"{args[1]}.json").write_text("generated")
            with patch.object(ADAPTER, "generation_identity", return_value={}), \
                 patch.object(ADAPTER, "export_model", side_effect=export) as joined, \
                 patch.object(ADAPTER, "export_statue", side_effect=export) as sculpted:
                result = ADAPTER.family_job(root, root, Path("blender"), {}, "cooperage", {"joined", "sculpted"}, False)
            self.assertEqual({value["status"] for value in result["results"].values()}, {"generated"})
            joined.assert_called_once()
            sculpted.assert_called_once()

    def test_cpu_baking_changes_only_device_and_process_configuration(self):
        command = ["blender", "--background", "--python", "/pinned/bake_blender.py", "--", "base", "detail", "out", "9000", "2048"]
        with patch.object(ADAPTER, "managed_run") as run:
            ADAPTER.cpu_bake_run(command, check=True, timeout=20)
        actual = run.call_args.args[0]
        self.assertEqual(actual[actual.index("--"):], command[command.index("--"):])
        self.assertIn("/pinned/bake_blender.py", actual[actual.index("--python-expr") + 1])
        self.assertEqual(run.call_args.kwargs, {"check": True, "timeout": 20})
        with self.assertRaisesRegex(RuntimeError, "Unexpected"):
            ADAPTER.cpu_bake_run(["blender", "--python", "unknown.py"])

    def test_source_pins_cannot_escape_the_cache(self):
        with tempfile.TemporaryDirectory() as temporary:
            with self.assertRaisesRegex(RuntimeError, "escapes cache"):
                ADAPTER.checked_source(Path(temporary), "../outside.py")

    def test_original_inputs_are_read_only_case_insensitive_and_content_checked(self):
        with tempfile.TemporaryDirectory() as temporary, patch.dict(os.environ):
            root = Path(temporary)
            install, cache = root / "install", root / "cache"
            (install / "3DART").mkdir(parents=True)
            original = install / "3DART" / "FIXTURE.3D"
            original.write_bytes(b"original model")
            manifest = ADAPTER.snapshot_install(cache, install)
            inputs = ADAPTER.OriginalInputs(cache, install)
            self.assertTrue(inputs.exists("3dart/fixture.3d"))
            self.assertEqual(inputs.read("3dart/FIXTURE.3D"), b"original model")
            with self.assertRaisesRegex(RuntimeError, "missing"):
                inputs.read("../secret")
            original.write_bytes(b"different model")
            with self.assertRaisesRegex(RuntimeError, "changed"):
                inputs.read("3dart/fixture.3d")
            first = ADAPTER.source_digest(manifest)
            ADAPTER.snapshot_install(cache, install)
            self.assertNotEqual(first, ADAPTER.source_digest(manifest))

    def test_original_input_symlinks_cannot_escape_install(self):
        with tempfile.TemporaryDirectory() as temporary, patch.dict(os.environ):
            root = Path(temporary)
            install = root / "install"
            (install / "3dart").mkdir(parents=True)
            (root / "outside").write_bytes(b"outside")
            (install / "3dart" / "fixture").symlink_to(root / "outside")
            with self.assertRaisesRegex(RuntimeError, "escapes install"):
                ADAPTER.snapshot_install(root / "cache", install)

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

    def test_interrupted_family_retains_only_current_verified_checkpoints(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            catalog = root / "catalog.json"
            catalog.write_text('{}')
            output = root / "finished.json"
            output.write_text('current output')
            identity = {"adapter": "current"}
            checkpoint = {"identity": identity, "output": ADAPTER.source_digest(output), "references": {}}
            (root / "finished-checkpoint.json").write_text(ADAPTER.json.dumps(checkpoint))
            (root / "stale.json").write_text('old output without a checkpoint')
            failure = subprocess.TimeoutExpired(["worker"], 7200)
            with patch.object(ADAPTER, "managed_run", side_effect=failure) as run, \
                 patch.object(ADAPTER, "generation_identity", return_value=identity):
                result = ADAPTER.run_family(root, root, Path("blender"), catalog, "family", {"finished", "stale"}, False)
            self.assertEqual(run.call_args.kwargs["timeout"], 7200)
            self.assertEqual(result["results"]["finished"]["status"], "generated")
            self.assertEqual(result["results"]["stale"]["status"], "original")
            self.assertIn("timed out", result["results"]["stale"]["reason"])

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
                import io
                self.assertEqual(Image.open(io.BytesIO(bytes(material["color"]["png"]))).tobytes(), color.convert("RGBA").tobytes())
                self.assertEqual(Image.open(io.BytesIO(bytes(material["normal"]["png"]))).tobytes(), normal.convert("RGBA").tobytes())


if __name__ == "__main__":
    unittest.main()
