"""Run pinned TESRACT cooperage code; only source loading and Cyrus export are local.

No artistic recipe, noise, scan processing, occlusion or simplification is
reimplemented here. Skyrim-only imports are disconnected, not substituted with
alternative art. Unsupported entry points fail instead of fabricating output.
"""

import argparse
import ast
import hashlib
import json
import os
from pathlib import Path
import sys
import shutil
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


def watch_parent(parent):
    while True:
        if not parent_alive(parent):
            with CHILDREN_LOCK:
                for child in list(CHILDREN):
                    try:
                        child.kill()
                        child.wait()
                    except OSError:
                        pass
                os._exit(1)
        time.sleep(.2)


CHILDREN = set()
CHILDREN_LOCK = threading.Lock()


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
    with CHILDREN_LOCK:
        child = subprocess.Popen(command, stdout=kwargs.get("stdout"))
        CHILDREN.add(child)
    try:
        with child:
            try:
                result = child.wait(timeout=240)
            except subprocess.TimeoutExpired:
                child.kill()
                child.wait()
                raise
            if kwargs.get("check") and result:
                raise subprocess.CalledProcessError(result, command)
            return subprocess.CompletedProcess(command, result)
    finally:
        with CHILDREN_LOCK:
            CHILDREN.discard(child)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--cache", type=Path, required=True)
    parser.add_argument("--output", type=Path, required=True)
    parser.add_argument("--blender", type=Path, required=True)
    parser.add_argument("--parent", type=int)
    args = parser.parse_args()
    if args.parent is not None:
        threading.Thread(target=watch_parent, args=(args.parent,), daemon=True).start()
    blender = shutil.which(str(args.blender))
    if blender is None:
        raise RuntimeError(f"Blender executable not found: {args.blender}")
    generate(args.cache.resolve(), args.output.resolve(), Path(blender))


if __name__ == "__main__":
    main()
