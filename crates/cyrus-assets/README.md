# cyrus-assets

`model_pack` owns bounded render-only remodels and named source identities. Its
native module generates local artifacts and publishes a completion manifest;
it never exports music or writes into the installation. The
`generate_reworked_models` example runs this path without a graphics device.
`model_pack::cooperage` mechanically converts pinned upstream recipe output.
Generation inventories the pinned static-model families in isolated Python processes,
then runs unique compatible recipes against the installed static-model catalogue.
It retains independent material parts, repeating UVs, per-corner tints and original
colour/normal maps. `coverage.json` records every candidate's generated/Original result.
Source-dependent recipes receive upstream-welded original meshes and original
images through a read-only, content-checked install bridge. The upstream cage-sculpt
`STATUES` path is dispatched separately using its unchanged sculpting and baking
functions with CPU/worker configuration adapted to the host. Source meshes are
never replaced with an empty input or a custom procedural approximation.
Original DDS pages are primed in upstream interior/world and placement order
before recipes run, preserving upstream's first-writer aliases for identical
images. The bridge executes the pinned actor-body filtering, terrain-water
preprocessing and polygon grouping functions rather than guessing painter names.
The cached namespace is input/tool-specific and verifies every referenced DDS.
Original frame inputs and complete texture-bank images are decoded by `rgpre`
when the installed Glide files require it. Authored maps through 4096² use lossless
PNG pixel transport in the local pack; no map is resized to fit a smaller limit.
Other separate build paths, rigs or unsupported materials remain explicitly unavailable. No local artistic generator,
custom texture fallback or external game is used. Generation requires Python packages and Blender; playing the completed
pack does not. Artifacts are content addressed so cancellation preserves the
previous completed manifest and files.
Verified per-model checkpoints avoid repeating completed recipes after an
interruption; changed tools, sources, material inputs or output invalidate reuse.
See [scope and provenance](../../docs/SETUP.md#reworked-model-pack).

The `generate_reworked_models` example accepts model names after the install
path for bounded diagnostic runs through the production pipeline. Such a run
publishes an explicitly limited manifest; it is not full-catalogue acceptance.
With no names, and from the launcher, generation always requests all eligible
installed static models. Shared family painters retain at most 32 MiB of
losslessly encoded maps; interrupted workers retain only verified checkpoints.

Renderer-independent asset handling for the game and the asset viewer. It
validates the install, prepares original files into portable cache records and
generated media (GLB, PNG, WAV, JSON sidecars), and serves the viewer's catalog
and previews. [redguard-preservation](https://github.com/michidk/redguard-preservation)
(`rgpre`) owns parsing and recovered engine rules; this crate owns install
validation, catalog identities, cache records and generated files. Runtime
animation, collision queries, mesh bindings and audio handles belong to the
consuming crates; `cyrus-media` owns PCM conversion and the movie decoder, and
`cyrus-soup::program` owns SOUP program types.

Features: without features only the portable records compile. `parsers` adds
preparation through `rgpre` on native and browser targets; `native` adds
read-only install discovery, preload scans and the filesystem/disk-cache
adapters. `test-support` enables `parsers` and exposes `source::test_support::MemoryAssets` for integration
tests that need owned original-file bytes. It validates paths and manifests,
retains listing order, and rejects out-of-bounds reads. Specialized audit,
sparse-range or fault-injection sources can wrap it where appropriate.

## Modules

| Module | Responsibility |
| --- | --- |
| [install](src/install.rs) | `GameInstall::locate`/`resolve`/`open`: read-only install discovery and validation (`native`) |
| [source](src/source.rs) | `ReadAssets`, the read-only byte source shared by native files and the browser worker |
| [runtime](src/runtime.rs) | `runtime::Library`: viewer catalog, archive expansion and preview decoding |
| [native](src/native.rs) | Filesystem adapter and optional disk cache for the shared parsers |
| [game](src/game.rs) | `game::prepare`: cache-relative bytes for one requested game asset, on either target |
| [scene](src/scene.rs) | Native world export and installed world selection |
| [script_export](src/script_export.rs), [script](src/script.rs) | SOUP program descriptors and world script cache records |
| [environment](src/environment.rs), [player](src/player.rs), [collision](src/collision.rs), [animation](src/animation.rs) | World, player, collision and animation records; preparation lives in the matching `*_export` modules |
| [hud](src/hud.rs), [menu](src/menu.rs), [logbook](src/logbook.rs), [overlay](src/overlay.rs), [cursor](src/cursor.rs), [console](src/console.rs) | Presentation records for HUD, menus, logbook, script overlays, cursors and console |
| [sound](src/sound.rs), [music](src/music.rs), [movie](src/movie.rs), [startup](src/startup/mod.rs) | Effects, dialogue, CD music, cinematics and startup entry policy |
| [ini_patch](src/ini_patch.rs), [script_patch](src/script_patch.rs), [text_patch](src/text_patch.rs) | Mod-declared changes applied during preparation |
| [software_sky](src/software_sky.rs) | Software sky previews for the viewer |

Retail New Game uses world zero and marker zero, independently of the configured startup
destination, and reads that world's transition artwork from WORLD.INI.

Native `scene::export_scene_sources_reporting` performs the complete fresh export
and returns its prepared scripts, animations, player inputs and environment. It still
publishes all sidecars and generated media; stale disk sidecars never supply these
request-owned records. Existing export-only APIs keep their unit-returning contract.
Only JSON metadata takes the legacy decimal decode step, preserving source
fingerprints without reparsing large typed frame, collision and environment arrays.
`scene::SceneExportBatch` shares one fresh read-only scan across a multi-world
request and reuses up to 32 MiB of equivalent actor-model GLBs. Base-pose geometry,
name, palette and initialized drawing flags identify reusable media within that
immutable source request. Models with matching world-flat overrides or missing-texture
reports are exported afresh so texture context and diagnostics remain unchanged.
Every world's logical records are freshly prepared,
and every generated output is still published and checked. Batches do not
persist across requests or installation changes.

`docs/MAP.md` lists every module. HUD font styles retain the installed colour scale
and independent main/shadow alpha; legacy alpha-only records retain full colour.

`framebuffer::blend` reconstructs stored destinations and blends encoded integer channels for loading fades and HUD composition.
`framebuffer::store` supplies the published ordered RGB565 encoded-channel storage to the logbook reader and HUD artwork. Coordinates are top-left framebuffer pixels.

## Usage

```rust
let install = cyrus_assets::install::GameInstall::locate(None)?;     // native
let files: std::collections::BTreeMap<String, Vec<u8>> =
    cyrus_assets::game::prepare(&source, "loading/START.loading")?;  // any ReadAssets
```

Native hosts write the returned files to the cache directory from
`cyrus-config`; the browser worker (`cyrus-assets-worker`) hands them to Bevy in
memory. The viewer's catalog behaviour is described in
[docs/ASSET_VIEWER.md](../../docs/ASSET_VIEWER.md).

## Boundaries

- The install is read-only. Exports go only to a caller-supplied cache
  directory, published by rename; generated paths are portable slash-separated
  cache keys and reject absolute paths and traversal.
- Changed export semantics must bump `CATALOG_VERSION` (in `src/lib.rs`) or the
  record's own schema version, so older caches are prepared again instead of
  being read with the wrong meaning.
- Missing or conflicting source data stays explicit (an `unsupported` entry or a
  contextual error), never an invented default.
- Native and browser preparation share one code path; do not add host-specific
  copies of world tables or settings. Settings come from installed INI files
  through `rgpre`.
- `GameInstall::open` also admits a software-only DOS install (`3dart`, `maps`,
  `RG.EXE`, no `fxart`) as `Edition::Software` and reads its `TEXTURE.###` banks;
  Glide wins when both art folders exist. Menu, HUD, logbook, effect and weapon
  preparation still need `fxart` (tracked on #91).
- Format or engine facts found here go to preservation's `docs/`, not into this
  README.

The book cache stores upload-ready palette and texture colours following the
[preserved startup palette contract](https://github.com/michidk/redguard-preservation/pull/343).
Generic COL parsing retains the file bytes.

Startup preparation stores one unlabelled `startup/title.png` and the installed
low font and palette-derived tints in `startup/labels.title`. Runtime presentation
paints version and status text; export removes the three legacy labelled variants.

Native file-range and local-path lookups use an ASCII-case-insensitive index
constructed from each fresh source scan. The manifest's ordering, spelling and
first matching entry are preserved, including case-colliding names. Range bounds,
patched input handling and read-only installation access are unchanged.

## Testing

```sh
cargo test -p cyrus-assets                       # portable records
cargo test -p cyrus-assets --features native     # export and installed-data contracts
just verify assets
```

Installed-data tests use `REDGUARD_DIR` or the repository's test install link
and report a skip when neither is available; `tests/it/software_edition.rs` uses
`REDGUARD_SOFTWARE_DIR` for a software-only install. Exported content stays in the
ignored local cache.

With an install present, the native cooperage acceptance test also requires
`CYRUS_REWORKED_UPSTREAM_OUTPUT` to point at the `upstream-output` folder from
a completed [reworked-pack generation](../../docs/SETUP.md#reworked-model-pack).
It reads that actual upstream output without downloading or baking during tests.

Examples (all need `--features native` and an install; keep output under local research storage):

- `soup_inventory` prints a JSON census of SOUP instructions and native calls
  across every world.
- `movie_window -- INSTALL OUTPUT [MOVIE_INDEX] [FRAME_COUNT] [FIRST_FRAME]`
  exports a decoded cinematic window for `dev/scripts/live-tests/test-browser-movie-seek.mjs`.
- `software_sky -- INSTALL WORLD DRAW HEADING PITCH SCREEN_SCALE OUTPUT.png`
  renders one software sky frame.

The native `cyrus --audit-worlds` command reports skipped placements and texture
fallbacks for every world.

Declared BSI skies are prepared independently of terrain WLD availability.
The same environment record supplies them to native and browser rendering.

Script-patch integration fixtures run in separate test binaries because each installs
a different process-wide, write-once patch list. The shared integration suite keeps
the original, unpatched preparation defaults.
