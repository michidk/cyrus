"""Run compatible pinned TESRACT recipes; only source loading and Cyrus export are local.

No artistic recipe, noise, scan processing, occlusion or simplification is
reimplemented here. Skyrim-only imports are disconnected, not substituted with
alternative art. Unsupported entry points fail instead of fabricating output.
"""

import argparse
import ast
from collections import Counter, OrderedDict, defaultdict
from dataclasses import dataclass, replace
import hashlib
import importlib
import importlib.metadata
import json
import os
from pathlib import Path
import sys
import shutil
import signal
import struct
import subprocess
import threading
import time
import types
import urllib.request


REVISION = "a375fc10a7448c5698a90305c2edc8c939b7c013"
SOURCE = f"https://raw.githubusercontent.com/bryantmh/tes4skyrim/{REVISION}/assets/redguard/visual_overhaul/"
PROJECT_SOURCE = f"https://raw.githubusercontent.com/bryantmh/tes4skyrim/{REVISION}/"
PAINTED_SKINS = OrderedDict()
INPUT_FILES = {
    "asset_convert/nif/render_shapes.py": "e174e95b7b6995e2cee5d95a1d48c71cc8557c765af862538e387c2a799b1853",
    "asset_convert/nif/rigged.py": "b741983831b895cd12ebfa9caefe2dd7b611c36ca881549a4f6f1349eeee439d",
    "tes4_export/redguard_formats.py": "5fb7cf89498f4d550330f0f8d2104153c453920a67861e4f2970e1ca2c7e32d2",
    "tes4_export/redguard_model.py": "46c6ee1c59afa75733df7ee779800854f233db6306a5d24fc240b1e12f7eef6f",
    "tes4_export/redguard_scene.py": "eef949813a17ee4bf898e7db74e60a80a480c5c1100684b676260733b521aad3",
    "tes4_export/redguard_soup.py": "47bd37ff9eb00ef20f80002c0e5c4fd257f7adc9e9ff24fefb53a692f154d0fb",
    "tes4_export/redguard_script.py": "0ed5fea58f1fc95a87d7f740db4041911d0ccdb8f9405028c9cf84e994c979da",
    "tes4_export/redguard_groups.py": "a5933aca486cbc0e816c6e080095a545abbf8b565eb90d8cbaf2da3db959ae8f",
    "tes4_export/redguard_library.py": "81a442bd5ca0c08587a8d6fc06f9e41a08f90974cf11c10c5a5bebb4d65b46fb",
    "tes4_export/redguard_nif.py": "5bb15c9a39e600308ca8ae2a999e2945cb4301ee636dec406a1716a981b75d52",
    "asset_convert/texture/image_transcode.py": "1a12922210d976cc95c80c946e73f871ce2a3e43f729ab33c4300ca85349cfd4",
    "asset_convert/texture/dds_codec.py": "dc24b5f1d5083c1e70d42833d57f704c31da6471d2baee8b22739b575d68bff2",
}
METADATA_FILES = {
    "tes4_export/export_redguard.py": "b05918a11926426e488be5a3ad1e005516e9f4ff620fa7d03475bc26043988dd",
    "tes4_export/redguard_actors.py": "9d15147b522c50a0695ed14d6adc46c58aabf0645eedc5857f27da07773896cb",
    "tes4_export/redguard_actors.json": "f5095919e185453f4288d05018b359f780feadc31ccfdede782d2be1be4ad9fd",
    "tes4_export/redguard_creatures.py": "b8cfb5cb2a8b85f55a7693c49a7ada974ca251643edca299017996920a735cae",
    "tes4_export/redguard_streams.py": "88ae9092c4a1dc7ae8e6512b55256b13ed35c65cbab5e9e60af73b8dbc202cd7",
    "tes4_export/redguard_water.py": "a7bb4a4618ddbc9d0de6b67b2247e53b96e779939a8cfcce58fccbe0a5b019ba",
    "tes4_export/redguard_swaps.py": "b9ee2743dd7bab007afecfcb174a83bfa868d86da96bbd3da8f2b39b5411aa90",
    "tes4_export/redguard_armory.json": "ecb4224d0d1c248fe88e8374914a5ee03f1f8661a88bdefea24c12a26db4deee",
}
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
    "asset_convert.nif.render_shapes": {"asset_convert.nif.sse_nif"},
    "asset_convert.nif.rigged": {
        "asset_convert.havok.hkx_animobject", "asset_convert.havok.kf_decode",
        "asset_convert.nif.gun_parts_falloutnv", "asset_convert.nif.morphs",
        "asset_convert.nif.nif_flags", "asset_convert.nif.render_shapes",
        "asset_convert.nif.sequences", "asset_convert.nif.sse_nif",
    },
    "played": {"tes4_export.redguard_media"},
    "imperial_banners.pages": {"asset_convert.sources.skyrim_assets"},
    "hunding.build": {
        "asset_convert.nif.render_shapes", "asset_convert.nif.shape_export", "core.subprocess_flags",
    },
    "source_cage": {"asset_convert.nif.sse_nif", "tools.nif.nif_render"},
    "armory.build": {"asset_convert.character.equipment_rig", "tes4_export.redguard_armory"},
    "creatures.build": {"boatman"},
    "refine": {"asset_convert.nif.render_shapes", "asset_convert.nif.sse_nif", "tools.nif.nif_render"},
    "remodel": {
        "asset_convert.nif.render_shapes", "asset_convert.texture.image_transcode", "core.heavy_lock",
        "core.subprocess_flags", "asset_convert.nif.shaders", "asset_convert.nif.shape_export",
        "asset_convert.sources", "overhaul_build", "asset_convert.nif.rigged",
    },
    "cage_sculpt": {"core.heavy_lock"},
    "scans": {"overhaul_build"},
    "statue": {
        "asset_convert.nif.render_shapes", "asset_convert.nif.shape_export", "core.subprocess_flags",
    },
    "surface_nets": {"core.heavy_lock", "core.worker_budget"},
    "tes4_export.redguard_library": {"redguard_treble"},
    "tes4_export.redguard_nif": {
        "asset_convert.nif.nifcore", "asset_convert.nif.nif_converter_morrowind",
        "asset_convert.nif.trigger_volume", "redguard_groups",
    },
}


def unavailable(*args, **kwargs):
    raise RuntimeError("This Skyrim/source-image entry point is not supported by the Redguard-only adapter")


def checked_source(folder, relative, offline=False):
    target = folder / relative
    if not target.resolve().is_relative_to(folder.resolve()):
        raise RuntimeError(f"Upstream source escapes cache: {relative}")
    project_files = INPUT_FILES | METADATA_FILES
    expected = project_files[relative] if relative in project_files else FILES[relative]
    if not target.exists():
        if offline:
            raise RuntimeError(f"Missing pinned upstream source: {target}")
        origin = PROJECT_SOURCE if relative in project_files else SOURCE
        with urllib.request.urlopen(origin + relative, timeout=60) as response:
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
    module.__package__ = name.rpartition(".")[0]
    module.__dict__.update(context or {})
    tree = ast.parse(data, filename=str(path))
    disconnected = DISCONNECTED.get(name, set())
    tree.body = [statement for statement in tree.body
                 if not (isinstance(statement, ast.ImportFrom) and statement.module in disconnected)]
    sys.modules[name] = module
    exec(compile(tree, str(path), "exec"), module.__dict__)
    return module


def upstream_constants(name, path, data, required):
    module = types.ModuleType(name)
    for statement in ast.parse(data, filename=str(path)).body:
        if not isinstance(statement, ast.Assign):
            continue
        for target in statement.targets:
            identifiers = [node.id for node in ast.walk(target) if isinstance(node, ast.Name)]
            if not set(identifiers) & set(required):
                continue
            value = ast.literal_eval(statement.value)
            module.__dict__.update(zip(identifiers, value if isinstance(target, (ast.Tuple, ast.List)) else [value]))
    if not set(required) <= module.__dict__.keys():
        raise RuntimeError(f"Missing upstream literal metadata: {name}")
    sys.modules[name] = module
    return module


def upstream_definitions(path, data, required, context):
    """Execute only named, checksum-checked upstream definitions, without exporter side effects."""
    tree = ast.parse(data, filename=str(path))
    selected, found = [], set()
    for statement in tree.body:
        names = ({statement.name} if isinstance(statement, (ast.FunctionDef, ast.ClassDef)) else
                 {node.id for target in statement.targets for node in ast.walk(target)
                  if isinstance(node, ast.Name)} if isinstance(statement, ast.Assign) else set())
        if names & required:
            selected.append(statement)
            found.update(names)
    if not required <= found:
        raise RuntimeError(f"Missing upstream definitions: {path}: {sorted(required - found)}")
    exec(compile(ast.Module(body=selected, type_ignores=[]), str(path), "exec"), context)
    return context


def snapshot_install(cache, install):
    root = install.resolve(strict=True)
    records = {}
    for path in sorted(root.rglob("*")):
        relative = path.relative_to(root)
        if relative.parts[0].lower() not in {"3dart", "fxart", "maps", "soup386", "world.ini", "english.rtx"} or not path.is_file():
            continue
        if not path.resolve().is_relative_to(root):
            raise RuntimeError(f"Original input escapes install: {relative}")
        key = relative.as_posix().lower()
        if key in records:
            raise RuntimeError(f"Ambiguous case-insensitive original input: {relative}")
        records[key] = {"path": relative.as_posix(), "sha256": source_digest(path)}
    cache.mkdir(parents=True, exist_ok=True)
    manifest = cache / f"original-inputs-{os.getpid()}.json"
    decoded = {"images": {}, "frames": {}}
    for kind in decoded:
        handoff = os.environ.get(f"CYRUS_REWORKED_{kind.upper()}")
        if handoff:
            decoded_root = Path(handoff).resolve().parent
            for key, relative in json.loads(Path(handoff).read_text()).items():
                path = (decoded_root / relative).resolve(strict=True)
                if not path.is_relative_to(decoded_root):
                    raise RuntimeError(f"Original {kind} escape cache: {relative}")
                decoded[kind][key] = {"path": str(path), "sha256": source_digest(path)}
    manifest.write_text(json.dumps({"root": str(root), "files": records, **decoded}, sort_keys=True))
    os.environ["CYRUS_REWORKED_INPUTS"] = str(manifest)
    return manifest


class OriginalInputs:
    """Read-only installed inputs for the pinned upstream conversion functions."""

    def __init__(self, cache, install):
        self.root = install.resolve(strict=True)
        self.manifest = json.loads(Path(os.environ["CYRUS_REWORKED_INPUTS"]).read_text())
        if self.manifest["root"] != str(self.root):
            raise RuntimeError("Original input manifest belongs to another install")
        self.cache = cache / "original" / source_digest(Path(os.environ["CYRUS_REWORKED_INPUTS"]))
        self.library = self.textures = self.contexts = None
        self.textures_primed = False

    def exists(self, relative):
        return relative.lower() in self.manifest["files"]

    def read(self, relative):
        key = relative.lower()
        record = self.manifest["files"].get(key)
        if record is None:
            raise RuntimeError(f"Original input is missing: {relative}")
        path = (self.root / record["path"]).resolve(strict=True)
        if not path.is_relative_to(self.root):
            raise RuntimeError(f"Original input escapes install: {relative}")
        data = path.read_bytes()
        if hashlib.sha256(data).hexdigest() != record["sha256"]:
            raise RuntimeError(f"Original input changed during generation: {relative}")
        return data

    def load(self):
        if self.library is not None:
            return
        folder = self.cache.parents[1] / "source" / REVISION
        for package in ("tes4_export", "asset_convert", "asset_convert.texture", "asset_convert.nif"):
            module = types.ModuleType(package)
            module.__path__ = []
            sys.modules[package] = module
        order = ["asset_convert/texture/dds_codec.py", "asset_convert/texture/image_transcode.py"]
        order += [relative for relative in INPUT_FILES if relative not in order]
        for relative in order:
            name = relative.removesuffix(".py").replace("/", ".")
            upstream_module(name, *checked_source(folder, relative))
        library_type = sys.modules["tes4_export.redguard_library"].RedguardLibrary
        if not any(path.startswith("3dart/") for path in self.manifest["files"]):
            sys.modules["tes4_export.redguard_library"].ART = "fxart"
        self.library = library_type(self)
        if sys.modules["tes4_export.redguard_library"].ART == "fxart":
            self.library.image_rgba = self.raw_image
        self.nif = sys.modules["tes4_export.redguard_nif"]
        self.nif.textured_shape = self.shape
        self.textures = self.nif.TextureWriter(self.library, self.cache / "textures")
        self.contexts = {}
        for entry in sorted(self.library.world_ini.maps.values(), key=lambda entry: entry.map_id):
            if not self.exists(f"maps/{entry.scene}.RGM"):
                continue
            scene = self.library.scene(entry.scene)
            names = {placed.model for placed in [*scene.statics, *scene.objects]}
            names.update(self.library.rob(entry.scene)[0])
            for name in names:
                self.contexts.setdefault(name.lower(), set()).add(
                    (self.library.scene_palette(entry.scene).lower(), entry.scene))

    def raw_image(self, bank, image, palette):
        from PIL import Image
        record = self.manifest["images"].get(f"{palette.lower()}/{bank}_{image}")
        if record is None:
            raise RuntimeError(f"Missing rgpre-decoded original image: {palette}/{bank}_{image}")
        path = Path(record["path"])
        data = path.read_bytes()
        if hashlib.sha256(data).hexdigest() != record["sha256"]:
            raise RuntimeError(f"Decoded original image changed: {palette}/{bank}_{image}")
        import io
        with Image.open(io.BytesIO(data)) as decoded:
            rgba = decoded.convert("RGBA")
            return *rgba.size, rgba.tobytes()

    def prime_textures(self):
        """Retain the upstream export's global DDS aliases before any family reads a Shell."""
        self.load()
        if self.textures_primed:
            return
        identity = {"adapter": source_digest(Path(__file__)), "sources": INPUT_FILES,
                    "metadata": METADATA_FILES, "python": sys.version,
                    "packages": {name: importlib.metadata.version(name) for name in ("numpy", "Pillow")}}
        digest = hashlib.sha256(json.dumps(identity, sort_keys=True).encode()).hexdigest()
        namespace = self.cache / f"texture-namespace-{digest}.json"
        if namespace.exists():
            written = json.loads(namespace.read_text())
            for expected, relative in written.items():
                path = (self.textures.root / relative.replace(chr(92), "/")).resolve(strict=True)
                if not path.is_relative_to(self.textures.root.resolve()) or source_digest(path) != expected:
                    raise RuntimeError(f"Original texture namespace changed: {relative}")
            self.textures.written = {bytes.fromhex(expected): relative for expected, relative in written.items()}
            self.textures_primed = True
            return
        folder = self.cache.parents[1] / "source" / REVISION
        scope = {"defaultdict": defaultdict, "Counter": Counter, "replace": replace,
                 "dataclass": dataclass, "struct": struct, "RedguardLibrary": type(self.library),
                 "RedguardExport": object, "__name__": __name__,
                 "ACTOR_PREFIX": sys.modules["tes4_export.redguard_soup"].ACTOR_PREFIX,
                 "ACTOR_SIZE": sys.modules["tes4_export.redguard_soup"].ACTOR_SIZE}
        definitions = {
            "tes4_export/export_redguard.py": {"scenes_by_kind", "body_models", "body_model"},
            "tes4_export/redguard_actors.py": {"Actor", "ACTOR_KIND", "RAAN_OFFSET", "NAME_AT",
                                             "RAAN_PATH", "ATTR_BYTES", "EXTRA_BYTES", "TAUNT_AT",
                                             "scene_actors", "listed", "person_doubles"},
            "tes4_export/redguard_creatures.py": {"corpse_kind", "without_bodies"},
            "tes4_export/redguard_streams.py": {"LIFT", "BED"},
            "tes4_export/redguard_water.py": {"FALLING", "STANDING", "FOAM", "BASIN",
                                            "_picture", "_rooted", "dry_model"},
        }
        for relative, required in definitions.items():
            upstream_definitions(*checked_source(folder, relative), required, scope)
        interiors, worlds = scope["scenes_by_kind"](self.library)
        scenes = [scene for scene in [*interiors, *worlds] if self.exists(f"maps/{scene}.RGM")]
        _, table = checked_source(folder, "tes4_export/redguard_actors.json")
        table = json.loads(table)
        table["doubles"] |= scope["person_doubles"](table, [
            scope["scene_actors"](self.library.files.read(f"maps/{scene}.RGM"),
                                  self.library.scene(scene).sections) for scene in scenes])
        run = types.SimpleNamespace(library=self.library, table=table)
        seen = set()
        for scene in scenes:
            palette = self.library.scene_palette(scene)
            placed = self.library.scene(scene)
            bodies = scope["body_models"](run, scene)
            for item in [*placed.statics, *placed.objects]:
                item = scope["without_bodies"](table, scope["body_model"](item, bodies))
                name = item.model.split(".")[0]
                key = palette.upper(), name.upper()
                if not name or key in seen:
                    continue
                seen.add(key)
                model = self.library.model(scene, name)
                if model and scene in worlds:
                    model = scope["dry_model"](model)
                if model is None:
                    continue
                self.nif._group_faces(model, palette, self.textures)
        temporary = namespace.with_suffix(f".{os.getpid()}.tmp")
        temporary.write_text(json.dumps({digest.hex(): relative for digest, relative in self.textures.written.items()}))
        temporary.replace(namespace)
        self.textures_primed = True

    def frames(self, scene, model):
        import numpy as np
        record = self.manifest["frames"].get(f"{scene.lower()}/{model.lower()}")
        if record is None:
            segments, _ = self.library.rob(scene)
            embedded = segments.get(model.upper())
            external = sys.modules["tes4_export.redguard_library"].ROB_EXTERNAL
            if embedded is None or embedded.kind == external:
                record = self.manifest["frames"].get(f"*/{model.lower()}")
        if record is None:
            raise RuntimeError(f"Missing rgpre-decoded original frames: {scene}/{model}")
        path = Path(record["path"])
        if source_digest(path) != record["sha256"]:
            raise RuntimeError(f"Decoded original frames changed: {scene}/{model}")
        to_skyrim = sys.modules["tes4_export.redguard_scene"].to_skyrim_dir
        return np.array([[to_skyrim(vertex) for vertex in pose] for pose in json.loads(path.read_text())])

    @staticmethod
    def shape(name, relative, alpha, points, normals, uvs, triangles):
        import numpy as np
        return (np.asarray(points, np.float32), np.asarray(triangles, int),
                np.asarray(uvs, np.float32), relative)

    def shell(self, name):
        from refine import read_shell
        return read_shell(self.shapes(name))

    def shapes(self, name):
        self.prime_textures()
        contexts = sorted(self.contexts.get(name, []))
        if not contexts:
            raise RuntimeError(f"Original model has no installed scene context: {name}")
        palette, scene = contexts[0]
        model = self.library.model(scene, name)
        if model is None:
            raise RuntimeError(f"Original model is missing: {scene}/{name}")
        module = sys.modules["refine"]
        module.read_nif = lambda raw: raw
        module.collect_shapes = lambda raw: raw
        return self.nif.model_shapes(model, palette, self.textures)

    def image(self, stem, folder="island"):
        self.prime_textures()
        from PIL import Image
        folder, stem = stem.split("/") if "/" in stem else (folder, stem)
        parts = stem.split("_")
        if len(parts) != 2 or not all(part.isdecimal() for part in parts):
            raise RuntimeError(f"Unsupported original texture name: {folder}/{stem}")
        palettes = sorted({entry.palette.lower() for entry in self.library.world_ini.maps.values()},
                          key=lambda palette: (palette != folder.lower(), palette))
        for palette in palettes:
            if not self.exists(f"{sys.modules['tes4_export.redguard_library'].ART}/{palette}.COL"):
                continue
            if sys.modules["tes4_export.redguard_library"].ART == "fxart" and f"{palette}/{stem}" not in self.manifest["images"]:
                continue
            texture = self.textures.image(palette, *map(int, parts))
            if texture is not None:
                path = self.textures.root / texture[0].replace(chr(92), "/")
                with Image.open(path) as image:
                    return image.convert("RGB")
        raise RuntimeError(f"Original texture is missing: {folder}/{stem}")


def load_upstream(cache, offline=False):
    folder = cache / "source" / REVISION
    sources = {relative: checked_source(folder, relative, offline) for relative in FILES}
    upstream_module("skins", *sources["skins.py"])
    upstream_module("ornament", *sources["ornament.py"])
    geometry = upstream_module("asset_convert.nif.render_shapes",
                               *checked_source(folder, "asset_convert/nif/render_shapes.py", offline))
    upstream_module("refine", *sources["refine.py"], {"carried_uv": geometry.carried_uv})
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
    if os.environ.get("CYRUS_REWORKED_INSTALL"):
        inputs = OriginalInputs(cache, Path(os.environ["CYRUS_REWORKED_INSTALL"]))
        bridge.source_image = inputs.image
        bridge.original_shell = inputs.shell
        sys.modules["scans"].source_image = inputs.image
    sys.modules["overhaul_build"] = bridge
    sys.path.insert(0, str(cache / "source" / REVISION))
    if hasattr(bridge, "original_shell"):
        inputs.load()
        cage = sys.modules["cage_sculpt"]
        cage.hold_heavy_lock = lambda *args: None
        cage.os = types.SimpleNamespace(cpu_count=lambda: 3)
        played = upstream_module("played", *sources["played.py"])
        played.library = lambda: inputs.library
        if inputs.manifest.get("frames"):
            played.frames = inputs.frames
        upstream_module("imperial_banners.pages", *sources["imperial_banners/pages.py"],
                        {"get_asset_bytes": unavailable})
        upstream_constants("tes4_export.redguard_swaps",
                           *checked_source(cache / "source" / REVISION, "tes4_export/redguard_swaps.py"),
                           {"TEX_DIR"})
    if "statue.py" in sources:
        upstream_module("surface_nets", *sources["surface_nets.py"], {
            "hold_heavy_lock": lambda *args: None,
            "worker_count": lambda: 2, "free_memory_mb": lambda: 4000,
        })
        statue = upstream_module("statue", *sources["statue.py"], {"POPEN_FLAGS": {}})
        statue.subprocess = types.SimpleNamespace(run=cpu_bake_run, DEVNULL=subprocess.DEVNULL)
    return family, sources


def cpu_bake_run(command, **kwargs):
    script_index = command.index("--python")
    script = Path(command[script_index + 1])
    if script.name != "bake_blender.py":
        raise RuntimeError(f"Unexpected sculpt baking script: {script}")
    expression = (
        "import bpy,runpy,sys;"
        f"namespace=runpy.run_path({str(script)!r},run_name='cyrus_upstream_bake');"
        "namespace['main'].__globals__['use_gpu']=lambda:"
        "(setattr(bpy.context.scene.render,'engine','CYCLES'),setattr(bpy.context.scene.cycles,'device','CPU'));"
        "namespace['main'](*sys.argv[sys.argv.index('--')+1:])"
    )
    command = [*command[:script_index], "--threads", "2", "--python-expr", expression,
               *command[script_index + 2:]]
    return managed_run(command, **kwargs)


def export_statue(module, name, cache, output, blender):
    import io
    import numpy as np
    from PIL import Image
    import statue
    inputs = sys.modules["overhaul_build"].original_shell.__self__
    specification = module.STATUES[name]
    baked = statue.bake(name, specification, inputs.shapes(name), blender)
    corners = np.load(baked / "mesh.npz")["corners"].copy()
    corners[:, :3] /= specification.size
    rows = np.column_stack([corners, np.ones((len(corners), 3))])
    textures = statue.baked_textures(Path("textures"), name, baked)
    images = []
    for suffix in ("", "_n"):
        with Image.open(io.BytesIO(textures[Path("textures") / f"{name}{suffix}.dds"])) as image:
            images.append(image.convert("RGBA"))
    materials = {name: {"rows": rows.tolist(), "dimensions": list(images[0].size),
                       "color": encoded_pixels(images[0]), "normal": encoded_pixels(images[1]), "look": {}}}
    if specification.fittings:
        export_model(specification.fittings, name, cache, output, blender)
        materials.update(json.loads((output / f"{name}.json").read_text())["materials"])
    write_model(output, name, materials)


def export_model(family, model, cache, output, blender):
    from remodel import bake_openness, finish_job

    if not model or any(not (letter.isascii() and (letter.isalnum() or letter in "_#")) for letter in model):
        raise RuntimeError("Invalid upstream model filename")
    if model in family.rigs or family.wind is not None:
        raise RuntimeError("Upstream rig/wind requires a compatible Redguard animation bridge")
    bridge = sys.modules.get("overhaul_build")
    shell = bridge.original_shell(model) if bridge is not None and hasattr(bridge, "original_shell") else None
    rows = family.models[model](shell).joined()
    if not 1 <= len(rows) <= 64:
        raise RuntimeError("Upstream recipe exceeds supported material count or returned no geometry")
    check_materials(family, rows)
    work = cache / "work" / family.folder / model
    openness = bake_openness({model: rows}, blender, work, family.reach)[model]
    rows = finish_job((rows, openness, family.shade, family.thin))
    materials = painted_materials(family, rows)
    write_model(output, model, materials)
    print(f"Upstream {family.folder}/{model}: {len(materials)} materials", flush=True)


def check_materials(family, rows):
    from remodel import Look
    for key in rows:
        skin = key.rpartition("/")[2]
        look = family.looks.get(skin, Look())
        if look.files or look.cutout or look.solid != 1 or look.glow or look.mapped or look.through:
            raise RuntimeError(f"Upstream {key} needs an unsupported imported/transparent/emissive material")
        if skin not in family.skins:
            raise RuntimeError(f"Upstream {key} has no procedural skin painter")


def painted_materials(family, rows):
    import numpy as np
    from remodel import payloads, Look
    check_materials(family, rows)
    materials = {}
    for key, corners in rows.items():
        skin = key.rpartition("/")[2]
        chunks = [np.asarray(part["verts"])[np.asarray(part["tris"], dtype=int)].reshape(-1, 11)
                  for part in payloads(corners)]
        dimensions, color, normal = painted_skin(family.skins[skin])
        materials[key] = {
            "rows": np.concatenate(chunks).tolist(), "dimensions": list(dimensions),
            "color": {"png": list(color)},
            "normal": {"png": list(normal)},
            "look": vars(family.looks.get(skin, Look())),
        }
    return materials


def load_hunding(cache, sources):
    folder = cache / "source" / REVISION
    sys.path[:0] = [str(folder / "harbor_wall"), str(folder / "town")]
    importlib.import_module("wall")
    sys.modules.pop("relief", None)
    sys.path.insert(0, str(folder / "hunding/sculpt"))
    upstream_module("source_cage", *sources["hunding/sculpt/source_cage.py"],
                    {"read_nif": lambda raw: raw, "collect_shapes": lambda raw: raw})
    preview = upstream_module("hunding_preview", *sources["hunding/sculpt/preview.py"])
    preview.os = types.SimpleNamespace(cpu_count=lambda: 3)
    module = upstream_module("hunding.build", *sources["hunding/build.py"], {"POPEN_FLAGS": {}})

    def run(command, **kwargs):
        if "--python" in command:
            return cpu_bake_run(command, timeout=3600, **kwargs)
        if Path(command[1]).resolve() != folder / "hunding/sculpt/preview.py":
            raise RuntimeError("Unexpected Hunding sculpt worker")
        before = sys.argv
        try:
            sys.argv = command[1:]
            preview.main()
        finally:
            sys.argv = before

    module.subprocess = types.SimpleNamespace(run=run)
    module.build_shapes = lambda family, name, rows: {"": rows}
    return module


def export_hunding(module, cache, output, blender):
    import io
    import numpy as np
    from PIL import Image
    bridge = sys.modules["overhaul_build"]
    raw = bridge.original_shell.__self__.shapes("hunding")
    bridge.model_references = lambda archive, names: {"hunding": raw}
    sys.modules["hunding_preview"].model_references = bridge.model_references
    work = cache / "work/hunding"
    work.mkdir(parents=True, exist_ok=True)
    materials = {}
    for name in module.PARTS:
        module.sculpt_and_bake(name, blender, work, False)
        corners = np.load(work / name / "mesh.npz")["corners"]
        textures = module.part_textures(name, work / name)
        images = [Image.open(io.BytesIO(textures[module.TEX_DIR / f"{name}{suffix}.dds"])).convert("RGBA")
                  for suffix in ("", "_n")]
        materials[name] = {"rows": np.column_stack([corners, np.ones((len(corners), 3))]).tolist(),
                           "dimensions": list(images[0].size), "color": encoded_pixels(images[0]),
                           "normal": encoded_pixels(images[1]), "look": {}}
    materials.update(painted_materials(module.wall.FAMILY, module.wall_shapes(raw)))
    write_model(output, "hunding", materials)


def write_model(output, model, materials):
    output.mkdir(parents=True, exist_ok=True)
    temporary = output / f"{model}.{os.getpid()}.json.tmp"
    with temporary.open("w") as stream:
        json.dump({"revision": REVISION, "materials": materials}, stream, separators=(",", ":"), allow_nan=False)
    if temporary.stat().st_size > 512 * 1024 * 1024:
        temporary.unlink()
        raise RuntimeError("Upstream model exceeds the supported decoding budget")
    temporary.replace(output / f"{model}.json")


def png_bytes(image):
    import io
    stream = io.BytesIO()
    image.convert("RGBA").save(stream, format="PNG")
    return stream.getvalue()


def encoded_pixels(image):
    return {"png": list(png_bytes(image))}


def painted_skin(painter):
    """Paint a shared family skin once, retaining at most 32 MiB of lossless encoded pixels."""
    if painter in PAINTED_SKINS:
        result = PAINTED_SKINS.pop(painter)
        PAINTED_SKINS[painter] = result
        return result
    color, normal = painter().images()
    if color.size != normal.size or max(color.size) > 4096:
        raise RuntimeError("Upstream skin has mismatched or oversized maps; refusing to resample")
    result = color.size, png_bytes(color), png_bytes(normal)
    size = len(result[1]) + len(result[2])
    if size <= 32 * 1024 * 1024:
        while sum(len(value[1]) + len(value[2]) for value in PAINTED_SKINS.values()) + size > 32 * 1024 * 1024:
            PAINTED_SKINS.popitem(last=False)
        PAINTED_SKINS[painter] = result
    return result


def family_job(cache, output, blender, catalog, name, requested, inventory):
    cooperage, sources = load_catalog(cache, catalog)
    if name == "hunding":
        module = load_hunding(cache, sources)
    elif name == "armory":
        _, table = checked_source(cache / "source" / REVISION, "tes4_export/redguard_armory.json")
        module = upstream_module("armory.build", *sources["armory/build.py"], {
            "shield_attach_transform": unavailable, "held_frame": unavailable,
            "worn_frame": unavailable, "TABLE": json.loads(table),
        })
    elif name == "creatures":
        module = upstream_module("creatures.build", *sources["creatures/build.py"],
                                 {"BOATMAN_RIG": None, "oar": unavailable})
    else:
        module = cooperage if name == "cooperage" else importlib.import_module(f"{name}.build")
    family = getattr(module, "FAMILY", None)
    statues = getattr(module, "STATUES", {})
    if family is None and not statues and name != "hunding":
        raise RuntimeError("Separate upstream build path; no compatible Family entry point")
    models = {"hunding"} if name == "hunding" else (set(family.models) if family else set()) | set(statues)
    result = {"status": "loaded", "models": sorted(models), "results": {}}
    if not inventory:
        identity = generation_identity(catalog, blender)
        for model in sorted(requested & models):
            try:
                if completed_model(cache, output, model, identity):
                    result["results"][model] = {"status": "generated", "family": name, "checkpoint": "verified"}
                    print(f"Reusing verified upstream {name}/{model}", flush=True)
                    continue
                print(f"Building upstream {name}/{model}", flush=True)
                if name == "hunding":
                    export_hunding(module, cache, output, blender)
                elif model in statues:
                    export_statue(module, model, cache, output, blender)
                else:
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
    install = os.environ.get("CYRUS_REWORKED_INSTALL")
    inputs = source_digest(Path(os.environ["CYRUS_REWORKED_INPUTS"])) if install else None
    return {"catalog": catalog, "adapter": source_digest(Path(__file__)), "original_inputs": inputs,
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
        managed_run(command, check=True, timeout=3600 * (1 if inventory else max(1, len(requested))),
                    start_new_session=os.name != "nt")
    except (subprocess.TimeoutExpired, subprocess.CalledProcessError) as error:
        result = {"status": "unavailable", "reason": str(error)}
        if not inventory:
            identity = generation_identity(json.loads(catalog_path.read_text()), blender)
            result["results"] = {
                model: ({"status": "generated", "family": name, "checkpoint": "verified"}
                        if completed_model(cache, output, model, identity)
                        else {"status": "original", "family": name, "reason": str(error)})
                for model in sorted(requested)
            }
        return result
    return json.loads(receipt.read_text())


def generate_catalog(cache, output, blender, catalog, requested):
    if catalog["revision"] != REVISION:
        raise RuntimeError("Upstream catalogue revision mismatch")
    FILES.update(catalog["files"])
    if os.environ.get("CYRUS_REWORKED_INSTALL"):
        snapshot_install(cache, Path(os.environ["CYRUS_REWORKED_INSTALL"]))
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
        "sources": catalog["files"], "input_sources": INPUT_FILES, "metadata_sources": METADATA_FILES,
        "original_inputs": (source_digest(Path(os.environ["CYRUS_REWORKED_INPUTS"]))
                            if os.environ.get("CYRUS_REWORKED_INSTALL") else None), "python": sys.version,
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
