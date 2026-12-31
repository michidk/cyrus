"""Run compatible pinned TESRACT recipes; only source loading and Cyrus export are local.

No artistic recipe, noise, scan processing, occlusion or simplification is
reimplemented here. Skyrim-only imports are disconnected, not substituted with
alternative art. Unsupported entry points fail instead of fabricating output.
"""

import argparse
import ast
import hashlib
import importlib
import importlib.metadata
import json
import os
from pathlib import Path
import sys
import shutil
import signal
import subprocess
import threading
import time
import types
import urllib.request


REVISION = "a375fc10a7448c5698a90305c2edc8c939b7c013"
SOURCE = f"https://raw.githubusercontent.com/bryantmh/tes4skyrim/{REVISION}/assets/redguard/visual_overhaul/"
FILES = {
    "cooperage/build.py": "ca69197c6910a6974bb65a8679532f23163529f4e252c76f050da335ea741ba7",
    "remodel.py": "59d0039ea74a13f5308b297ab40a02c1930fa700aae54ccc8715bf9a2045594a",
    "joinery.py": "780fd5117f1e6b22d6a986e0acd37847b99967c7d19c4ff71ec79a332aeaa98a",
    "scans.py": "b8d076ee1ef07386a065d0628c2fa4aad462287946f125b38b891cd86afb7a64",
    "parts.py": "99d014ac531d79790e41474f6a655bf2baaa76efce5c6a8c1b942be8a1f65a13",
    "cage_sculpt.py": "36ef7be2d043e11a7c6950f2d0d2ac10a09fdee3139f46a0dc40a4608bd42e44",
    "skins.py": "260e4fa29231b46db4ccd2e3d790a18cd74fe9c07f9a59504e899ea1dcb9afe6",
    "ornament.py": "f13f11a7e3688535eab6343e4a895d016cce6c19566d82bcfe28ab6435a75e1f",
    "thin.py": "1c1413fbcb1dfb1140fd55910f0c35a7ee286938d10e26394e2791dbc35cee93",
    "ao_blender.py": "8786142f901727739398fec5019b5b862096bc413650974c314899ce749b7486",
    "refine.py": "1bf2427853c94a4bac0890cc401edf24a1aa217f503c589a2cb6e114a84ca80d",
}
DISCONNECTED = {
    "refine": {"asset_convert.nif.render_shapes", "asset_convert.nif.sse_nif", "tools.nif.nif_render"},
    "remodel": {
        "asset_convert.nif.render_shapes", "asset_convert.texture.image_transcode", "core.heavy_lock",
        "core.subprocess_flags", "asset_convert.nif.shaders", "asset_convert.nif.shape_export",
        "asset_convert.sources", "overhaul_build", "asset_convert.nif.rigged",
    },
    "cage_sculpt": {"core.heavy_lock"},
    "scans": {"overhaul_build"},
}


def unavailable(*args, **kwargs):
    raise RuntimeError("This Skyrim/source-image entry point is not supported by the Redguard-only adapter")


def checked_source(folder, relative, offline=False):
    target = folder / relative
    expected = FILES[relative]
    if not target.exists():
        if offline:
            raise RuntimeError(f"Missing pinned upstream source: {target}")
        with urllib.request.urlopen(SOURCE + relative, timeout=60) as response:
            data = response.read(1024 * 1024 + 1)
        if len(data) > 1024 * 1024 or hashlib.sha256(data).hexdigest() != expected:
            raise RuntimeError(f"Upstream source checksum mismatch: {relative}")
        target.parent.mkdir(parents=True, exist_ok=True)
        temporary = target.with_suffix(f".{os.getpid()}.tmp")
        temporary.write_bytes(data)
        temporary.replace(target)
    data = target.read_bytes()
    if hashlib.sha256(data).hexdigest() != expected:
        raise RuntimeError(f"Cached upstream source checksum mismatch: {relative}; refusing to execute")
    return target, data


def upstream_module(name, path, data, context=None):
    module = types.ModuleType(name)
    module.__file__ = str(path)
    module.__dict__.update(context or {})
    tree = ast.parse(data, filename=str(path))
    disconnected = DISCONNECTED.get(name, set())
    tree.body = [statement for statement in tree.body
                 if not (isinstance(statement, ast.ImportFrom) and statement.module in disconnected)]
    sys.modules[name] = module
    exec(compile(tree, str(path), "exec"), module.__dict__)
    return module


def load_upstream(cache, offline=False):
    folder = cache / "source" / REVISION
    sources = {relative: checked_source(folder, relative, offline) for relative in FILES}
    upstream_module("skins", *sources["skins.py"])
    upstream_module("ornament", *sources["ornament.py"])
    upstream_module("refine", *sources["refine.py"])
    upstream_module("thin", *sources["thin.py"])
    remodel = upstream_module("remodel", *sources["remodel.py"], {
        "ROOT": cache, "ARCHIVE": None, "OUTPUT": cache / "output", "POPEN_FLAGS": {},
        "hold_heavy_lock": unavailable,
    })
    remodel.subprocess = types.SimpleNamespace(run=managed_run, DEVNULL=subprocess.DEVNULL)
    upstream_module("cage_sculpt", *sources["cage_sculpt.py"], {"hold_heavy_lock": unavailable})
    upstream_module("parts", *sources["parts.py"])
    upstream_module("scans", *sources["scans.py"], {"ROOT": cache, "source_image": unavailable})
    upstream_module("joinery", *sources["joinery.py"])
    return upstream_module("cooperage", *sources["cooperage/build.py"]), sources


def generate(cache, output, blender):
    import numpy as np

    family, _ = load_upstream(cache)
    from remodel import bake_openness, finish_job, payloads

    print(f"Running exact upstream barrel recipe at {REVISION}", flush=True)
    rows = family.FAMILY.models["barrel"](None).joined()
    work = cache / "work"
    openness = bake_openness({"barrel": rows}, blender, work, family.FAMILY.reach)["barrel"]
    rows = finish_job((rows, openness, family.FAMILY.shade, family.FAMILY.thin))
    rows = {key: np.concatenate([np.asarray(part["verts"])[np.asarray(part["tris"], dtype=int)].reshape(-1, 11)
                                 for part in payloads(corners)]) for key, corners in rows.items()}
    if set(rows) != {"red oak", "iron"}:
        raise RuntimeError(f"Unexpected upstream barrel materials: {sorted(rows)}")
    output.mkdir(parents=True, exist_ok=True)
    materials = {}
    for key, corners in rows.items():
        print(f"Painting upstream {key} with its original scanned-material recipe", flush=True)
        skin = family.FAMILY.skins[key]()
        color, normal = skin.images()
        name = key.replace(" ", "-")
        color.save(output / f"{name}.png")
        normal.save(output / f"{name}-normal.png")
        np.save(output / f"{name}.npy", corners, allow_pickle=False)
        materials[key] = {
            "rows": corners.tolist(), "dimensions": list(color.size),
            "color": list(color.convert("RGBA").tobytes()), "normal": list(normal.tobytes()),
            "look": vars(family.FAMILY.looks.get(key, sys.modules["remodel"].Look())),
        }
    provenance = {
        "revision": REVISION, "sources": FILES,
        "scans": {str(path.relative_to(cache)): hashlib.sha256(path.read_bytes()).hexdigest()
                  for path in sorted((cache / "references/ambientcg").rglob("*.jpg"))},
        "scan_license": "https://docs.ambientcg.com/license/ (CC0)",
        "blender": str(blender),
        "python": sys.version,
        "numpy": np.__version__,
        "scipy": sys.modules["scipy"].__version__,
        "pillow": sys.modules["PIL"].__version__,
    }
    (output / "provenance.json").write_text(json.dumps(provenance, indent=2) + "\n")
    temporary = output / f"barrel.{os.getpid()}.json.tmp"
    with temporary.open("w") as stream:
        json.dump({"revision": REVISION, "materials": materials}, stream, separators=(",", ":"), allow_nan=False)
    temporary.replace(output / "barrel.json")
    print(f"Upstream barrel complete: {sum(len(part) for part in rows.values())} corners", flush=True)


def load_catalog(cache, catalog):
    if catalog["revision"] != REVISION:
        raise RuntimeError("Upstream catalogue revision mismatch")
    FILES.update(catalog["files"])
    family, sources = load_upstream(cache)
    family.__path__ = [str(cache / "source" / REVISION / "cooperage")]
    sys.modules["cooperage.build"] = family
    bridge = types.ModuleType("overhaul_build")
    bridge.ROOT, bridge.OUTPUT, bridge.ARCHIVE = cache, cache / "output", None
    bridge.source_image = bridge.model_references = bridge.archive_files = bridge.publish = unavailable
    sys.modules["overhaul_build"] = bridge
    sys.path.insert(0, str(cache / "source" / REVISION))
    return family, sources


def export_model(family, model, cache, output, blender):
    import numpy as np
    from remodel import bake_openness, finish_job, payloads, Look

    if not model or any(not (letter.isascii() and (letter.isalnum() or letter in "_#")) for letter in model):
        raise RuntimeError("Invalid upstream model filename")
    if model in family.rigs or family.wind is not None:
        raise RuntimeError("Upstream rig/wind requires a compatible Redguard animation bridge")
    rows = family.models[model](None).joined()
    if not 1 <= len(rows) <= 64:
        raise RuntimeError("Upstream recipe exceeds supported material count or returned no geometry")
    for key in rows:
        look = family.looks.get(key, Look())
        if look.files or look.cutout or look.solid != 1 or look.glow or look.mapped or look.through:
            raise RuntimeError(f"Upstream {key} needs an unsupported imported/transparent/emissive material")
        if key not in family.skins:
            raise RuntimeError(f"Upstream {key} has no procedural skin painter")
    work = cache / "work" / family.folder / model
    openness = bake_openness({model: rows}, blender, work, family.reach)[model]
    rows = finish_job((rows, openness, family.shade, family.thin))
    materials = {}
    for key, corners in rows.items():
        chunks = [np.asarray(part["verts"])[np.asarray(part["tris"], dtype=int)].reshape(-1, 11)
                  for part in payloads(corners)]
        skin = family.skins[key]()
        color, normal = skin.images()
        if max(color.size) > 1024:
            raise RuntimeError(f"Upstream {key} exceeds the supported map size; refusing to resample")
        materials[key] = {
            "rows": np.concatenate(chunks).tolist(), "dimensions": list(color.size),
            "color": list(color.convert("RGBA").tobytes()),
            "normal": list(normal.convert("RGBA").tobytes()),
            "look": vars(family.looks.get(key, Look())),
        }
    output.mkdir(parents=True, exist_ok=True)
    temporary = output / f"{model}.{os.getpid()}.json.tmp"
    with temporary.open("w") as stream:
        json.dump({"revision": REVISION, "materials": materials}, stream, separators=(",", ":"), allow_nan=False)
    if temporary.stat().st_size > 96 * 1024 * 1024:
        temporary.unlink()
        raise RuntimeError("Upstream model exceeds the supported decoding budget")
    temporary.replace(output / f"{model}.json")
    print(f"Upstream {family.folder}/{model}: {len(materials)} materials", flush=True)


def family_job(cache, output, blender, catalog, name, requested, inventory):
    cooperage, _ = load_catalog(cache, catalog)
    module = cooperage if name == "cooperage" else importlib.import_module(f"{name}.build")
    family = getattr(module, "FAMILY", None)
    if family is None:
        raise RuntimeError("Separate upstream build path; no compatible Family entry point")
    result = {"status": "loaded", "models": sorted(family.models), "results": {}}
    if not inventory:
        identity = generation_identity(catalog, blender)
        for model in sorted(requested & family.models.keys()):
            try:
                if completed_model(cache, output, model, identity):
                    result["results"][model] = {"status": "generated", "family": name, "checkpoint": "verified"}
                    print(f"Reusing verified upstream {name}/{model}", flush=True)
                    continue
                print(f"Building upstream {name}/{model}", flush=True)
                export_model(family, model, cache, output, blender)
                checkpoint = {
                    "identity": identity, "output": source_digest(output / f"{model}.json"),
                    "references": reference_digests(cache),
                }
                temporary = output / f"{model}-checkpoint.{os.getpid()}.tmp"
                temporary.write_text(json.dumps(checkpoint, indent=2) + "\n")
                temporary.replace(output / f"{model}-checkpoint.json")
                result["results"][model] = {"status": "generated", "family": name}
            except Exception as error:
                result["results"][model] = {"status": "original", "family": name, "reason": str(error)}
                print(f"Retaining Original {model}: {error}", flush=True)
    return result


def generation_identity(catalog, blender):
    versions = {}
    for package in ("numpy", "scipy", "Pillow", "shapely", "opencv-python-headless", "opencv-python"):
        try:
            versions[package] = importlib.metadata.version(package)
        except importlib.metadata.PackageNotFoundError:
            versions[package] = None
    version = managed_run([str(blender), "--version"], check=True, capture_output=True, timeout=20).stdout.decode()
    return {"catalog": catalog, "adapter": source_digest(Path(__file__)),
            "python": sys.version, "packages": versions, "blender": version}


def reference_digests(cache):
    return {str(path.relative_to(cache)): source_digest(path)
            for path in sorted((cache / "references").rglob("*")) if path.is_file()}


def completed_model(cache, output, model, identity):
    try:
        checkpoint = json.loads((output / f"{model}-checkpoint.json").read_text())
        if checkpoint["identity"] != identity or checkpoint["output"] != source_digest(output / f"{model}.json"):
            return False
        for relative, expected in checkpoint["references"].items():
            path = (cache / relative).resolve()
            if not path.is_relative_to(cache.resolve()) or source_digest(path) != expected:
                return False
        return True
    except (OSError, ValueError, KeyError, TypeError):
        return False


def run_family(cache, output, blender, catalog_path, name, requested, inventory):
    work = output / "jobs" / str(os.getpid())
    work.mkdir(parents=True, exist_ok=True)
    request = work / f"{name}-request.json"
    receipt = work / f"{name}-receipt.json"
    request.write_text(json.dumps({"models": sorted(requested), "inventory": inventory}))
    command = [sys.executable, str(Path(__file__).resolve()), "--cache", str(cache), "--output", str(output),
               "--blender", str(blender), "--catalog", str(catalog_path), "--family", name,
               "--requested", str(request), "--receipt", str(receipt), "--parent", str(os.getpid())]
    try:
        managed_run(command, check=True, timeout=3600, start_new_session=os.name != "nt")
    except (subprocess.TimeoutExpired, subprocess.CalledProcessError) as error:
        return {"status": "unavailable", "reason": str(error)}
    return json.loads(receipt.read_text())


def generate_catalog(cache, output, blender, catalog, requested):
    if catalog["revision"] != REVISION:
        raise RuntimeError("Upstream catalogue revision mismatch")
    FILES.update(catalog["files"])
    folder = cache / "source" / REVISION
    for relative in FILES:
        checked_source(folder, relative)
    output.mkdir(parents=True, exist_ok=True)
    catalog_path = output / f"catalog-{os.getpid()}.json"
    catalog_path.write_text(json.dumps(catalog))
    recipes, coverage = {}, {"revision": REVISION, "families": {}, "models": {}}
    try:
        for name in catalog["families"]:
            print(f"Inventorying pinned upstream family {name}", flush=True)
            result = run_family(cache, output, blender, catalog_path, name, requested, True)
            coverage["families"][name] = result
            for model in result.get("models", []):
                if model in requested:
                    recipes.setdefault(model, []).append(name)
        grouped = {}
        for model in sorted(requested):
            owners = recipes.get(model, [])
            if len(owners) == 1:
                grouped.setdefault(owners[0], set()).add(model)
            else:
                coverage["models"][model] = {
                    "status": "original", "families": owners,
                    "reason": "Ambiguous upstream ownership" if owners else "No compatible upstream recipe",
                }
        for name, models in grouped.items():
            result = run_family(cache, output, blender, catalog_path, name, models, False)
            coverage["families"][name]["generation_dependencies"] = result.get("dependencies", {})
            for model in models:
                coverage["models"][model] = result.get("results", {}).get(model, {
                    "status": "original", "family": name, "reason": result.get("reason", "Family returned no model result")})
    finally:
        catalog_path.unlink(missing_ok=True)
    generated = sorted(model for model, result in coverage["models"].items() if result["status"] == "generated")
    coverage["provenance"] = {
        "sources": catalog["files"], "python": sys.version,
        "references": reference_digests(cache),
    }
    for name, value in (("coverage.json", coverage), ("models.json", generated)):
        temporary = output / f"{name}.{os.getpid()}.tmp"
        temporary.write_text(json.dumps(value, indent=2) + "\n")
        temporary.replace(output / name)
    if not generated:
        raise RuntimeError("No requested upstream recipes completed; see coverage.json")


def source_digest(path):
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def watch_parent(parent):
    while True:
        if not parent_alive(parent):
            with CHILDREN_LOCK:
                for child, group in list(CHILDREN.items()):
                    stop_child(child, group)
                os._exit(1)
        time.sleep(.2)


CHILDREN = {}
CHILDREN_LOCK = threading.Lock()


def stop_child(child, group):
    try:
        if os.name == "nt":
            subprocess.run(["taskkill", "/PID", str(child.pid), "/T", "/F"],
                           stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, timeout=10)
        elif group:
            os.killpg(child.pid, signal.SIGKILL)
        else:
            child.kill()
        child.wait(timeout=10)
    except (OSError, subprocess.TimeoutExpired):
        child.kill()
        child.wait()


def parent_alive(parent):
    if os.name != "nt":
        return os.getppid() == parent
    import ctypes
    kernel = ctypes.windll.kernel32
    kernel.OpenProcess.restype = ctypes.c_void_p
    kernel.WaitForSingleObject.argtypes = [ctypes.c_void_p, ctypes.c_ulong]
    kernel.CloseHandle.argtypes = [ctypes.c_void_p]
    handle = kernel.OpenProcess(1 << 20, False, parent)
    if not handle:
        return False
    try:
        return kernel.WaitForSingleObject(handle, 0) == 0x102
    finally:
        kernel.CloseHandle(handle)


def managed_run(command, **kwargs):
    group = kwargs.get("start_new_session", False)
    with CHILDREN_LOCK:
        child = subprocess.Popen(command,
                                 stdout=subprocess.PIPE if kwargs.get("capture_output") else kwargs.get("stdout"),
                                 stderr=subprocess.PIPE if kwargs.get("capture_output") else None,
                                 start_new_session=group)
        CHILDREN[child] = group
    try:
        with child:
            try:
                stdout, stderr = child.communicate(timeout=kwargs.get("timeout", 240))
                result = child.returncode
            except subprocess.TimeoutExpired:
                stop_child(child, group)
                raise
            if kwargs.get("check") and result:
                stop_child(child, group)
                raise subprocess.CalledProcessError(result, command)
            return subprocess.CompletedProcess(command, result, stdout, stderr)
    finally:
        with CHILDREN_LOCK:
            CHILDREN.pop(child, None)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--cache", type=Path, required=True)
    parser.add_argument("--output", type=Path, required=True)
    parser.add_argument("--blender", type=Path, required=True)
    parser.add_argument("--parent", type=int)
    parser.add_argument("--catalog", type=Path)
    parser.add_argument("--requested", type=Path)
    parser.add_argument("--family")
    parser.add_argument("--receipt", type=Path)
    args = parser.parse_args()
    if args.parent is not None:
        threading.Thread(target=watch_parent, args=(args.parent,), daemon=True).start()
    blender = shutil.which(str(args.blender))
    if blender is None:
        raise RuntimeError(f"Blender executable not found: {args.blender}")
    if args.family:
        if not (args.catalog and args.requested and args.receipt):
            parser.error("--family requires --catalog, --requested and --receipt")
        catalog = json.loads(args.catalog.read_text())
        if args.family not in catalog["families"]:
            parser.error("unrecognised pinned family")
        request = json.loads(args.requested.read_text())
        try:
            result = family_job(args.cache.resolve(), args.output.resolve(), Path(blender), catalog,
                                args.family, set(request["models"]), request["inventory"])
        except Exception as error:
            result = {"status": "unavailable", "reason": str(error)}
        result["dependencies"] = {name: getattr(sys.modules.get(name), "__version__", "not loaded")
                                  for name in ("numpy", "scipy", "PIL", "shapely", "cv2")}
        args.receipt.write_text(json.dumps(result, indent=2) + "\n")
    elif args.catalog:
        if args.requested is None:
            parser.error("--catalog requires --requested")
        generate_catalog(args.cache.resolve(), args.output.resolve(), Path(blender),
                         json.loads(args.catalog.read_text()), set(json.loads(args.requested.read_text())))
    else:
        generate(args.cache.resolve(), args.output.resolve(), Path(blender))


if __name__ == "__main__":
    main()
