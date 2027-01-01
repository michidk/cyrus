<a id="setup--running-cyrus-and-the-original"></a>

# Setup and developer reference

## Reworked model pack

**Redguard-only static recipes, not the complete TESRACT overhaul.**
Generation inventories 163 pinned upstream family builders in separate Python
processes, avoiding collisions between their family-local modules. It runs unique
compatible recipes for the installed static-model catalogue, scanned-material painters,
Blender ambient-occlusion bake and simplifier. Cyrus does not replace these with
its own geometry, grain, noise, colours or shading recipes. `coverage.json` records
the outcome and precise unavailable reason per candidate, rather than claiming
whole-game replacement. Characters, enemies and unsupported models remain Original.
Source-shell-dependent recipes and the separate sculpt builders are dispatched
through the original input bridge. Other non-Family build paths, rigs, wind,
imported materials, transparency and emission remain explicitly unavailable.

Native launcher → Game Options → **Generate reworked assets** builds the local
pack. The in-game Backtick menu chooses Original (default) or Reworked,
independently of Faithful/Modern graphics. Generation never activates the pack.
Cancelling or closing the launcher stops the generation process; its helper
monitors the parent and reaps Blender. The install remains read-only. Logical
geometry, collision, animation and gameplay are not replaced.

### Generation requirements

Install Python 3.11 or later with NumPy, SciPy, Pillow, Shapely and `opencv-python-headless`, and Blender. Set
`CYRUS_REWORKED_PYTHON` and `CYRUS_REWORKED_BLENDER` to executable paths when
they are not available as `python3` and `blender` on PATH. These are generation
dependencies only, not game runtime dependencies. Missing dependencies produce
an error; there is no custom fallback. Python package versions affect numerical
output; generation records the environment and source/material hashes.
Completed model checkpoints can be reused after interruption only when their
source catalogue, adapter, Python/packages, Blender version, original-install fingerprints, material input hashes
and output checksum still match. Failed or stale outputs never establish coverage.

On first generation, the helper downloads the Python sources and recipe JSON data listed
in its pinned source catalogue, plus pinned upstream input-conversion modules and metadata,
from tes4skyrim commit `a375fc10a7448c5698a90305c2edc8c939b7c013`,
verifies their SHA-256 hashes before execution, and caches them locally. Cached
source edits are rejected, not silently executed or repaired. Only Skyrim-only
imports and process/path integration are disconnected; artistic functions run
unchanged. No upstream binaries, finished packs, music or game assets are
downloaded. The original painters download their ambientCG or Poly Haven CC0
material maps rather than generating substitute patterns.

Source-dependent recipes receive the original welded Shell, including its page
names and per-triangle UVs, rather than an absent source. The upstream Redguard
model, UV reconstruction, texture writer and Shell welding functions run unchanged.
The original DDS texture namespace is established before any family reads its
Shell: byte-identical images retain the upstream first-writer page name, in
interior/world and placed-model order. Pinned upstream actor-body filtering,
terrain-water preprocessing and polygon grouping supply these inputs; no
missing painter is replaced with a custom material. The input/tool-specific
namespace cache verifies every referenced DDS before reuse.
Software installs supply their own palette-indexed textures. For Glide installs,
`rgpre` decodes the installed images into a local PNG handoff; the same upstream
DDS encoder and image reader then feed the painters. Neither edition requires
Skyrim or Oblivion. All input reads are checked against the generation snapshot;
changed inputs invalidate checkpoints and changes during generation fail explicitly.
Original animation frames also feed upstream prop construction without replacing
runtime animation. Scene-specific inputs take precedence over loose models;
loose-frame fallback never overrides an embedded scene model.

The upstream `STATUES` entry points use their own cage sculpting, surface nets,
mesh reduction and texture baking, not a local replacement sculpt. Baking selects
Cycles CPU instead of upstream's OptiX-only device setup and bounds worker counts
for this host; artistic parameters and functions remain upstream's. Missing source
images, fonts, imported textures and unsupported animation/material interfaces
remain explicit Original results, never fabricated substitutes.

```sh
cargo run -p cyrus-assets --features native --example generate_reworked_models -- /path/to/Redguard
```

The packaged game supports `cyrus --generate-reworked-models --install /path/to/Redguard`.
Artifacts live under the config crate's cache directory at `reworked-models/v5`;
selection lives in `asset-pack.json`. Earlier smoothing and custom-atlas packs
are incompatible and never loaded. Regenerate to use upstream output.
Generated art stays local and must not enter Cyrus's tracked files.

Verified: upstream model directions use `(x,z,-y)` from Redguard, while the
preservation scene exporter uses `(-x,-y,z)`. The bridge therefore maps upstream
positions to `(-x,z,y)/20` and normals to `(-x,z,y)`, preserving triangle winding,
UVs and original placement transforms. Version 5 rejects older converted packs
whose horizontal axes reversed asymmetric models; regenerate them in the launcher.

### Export and rendering boundary

Each model's independent material parts are bound as one complete source group to
the installed model name and exact source geometry. Every part must prepare
successfully before the group switches. Extra materials draw as owned children;
covered source primitives are suppressed only while Reworked is selected.
Missing, corrupt, unmatched or over-budget
groups retain Original. Content-addressed artifacts are not overwritten by a
cancelled rebuild; only a completed manifest replaces the previous pack.

The adapter converts coordinate axes/units and maps existing lighting inputs;
it preserves upstream positions, normals, repeating UVs, per-corner tints,
baked occlusion, colour/normal maps up to 4096² and gloss in alpha, without
resampling. Original restores source meshes, materials and metadata, and hides
every extra material child.

**Not a Skyrim renderer:** Cyrus retains its own configured lighting and fog.
Faithful lighting does not reproduce Skyrim's per-pixel material lighting.
Upstream gloss/reflection metadata remains in the generation output, but Cyrus
does not reproduce that shader response or import the referenced Skyrim
reflection cubemap. No claim of identical Skyrim screenshots is made, and no
substitute reflection asset is invented. Rigs, NIF/HKX
import and Skyrim/Oblivion substitutions are unsupported.

Each source primitive is bounded to 60,000 positions and 15,000 indices; each
generated part to 60,000 corners. Work is spread over frames (at most four
groups per update) and capped at one million generated vertices per scene.
Excess scenery stays Original with a status message.
Decoded artifacts are cached across placements while each read still verifies
the content checksum and source mappings, avoiding repeated JSON decoding during a switch.

### Licensing and provenance

The upstream README declares its own code MIT, excluding `external/`.
The helper uses only audited project Python sources and writes the
[attribution and MIT notice](../crates/cyrus-assets/src/model_pack/NOTICE)
beside the pack. AmbientCG's
[CC0 terms](https://docs.ambientcg.com/license/) apply separately to its scans.
Python packages and Blender retain their respective licenses; they are not
bundled by Cyrus. None of these permissions licenses Bethesda game art.
Skyrim and Oblivion are not required.

To play a downloaded package, start with [Playing cyrus](PLAYING.md#start). This page covers source builds, configuration, and developer diagnostics; the capture and comparison procedures are not prerequisites for normal play.

| Task | Start here |
| --- | --- |
| Build and run from source | [Requirements](#you-need), [link the install](#link-the-install), [run](#run) |
| Use the asset viewer | [Asset viewer](#asset-viewer) |
| Build or serve the browser version | [Browser build](#browser-build) |
| Understand release packages | [Releases](#releases) |
| Find diagnostic output | [Logs](#logs) |
| Run the original for comparison | [The original game](#the-original-game) |
| Drive or inspect a running game | [Control port](#driving-the-game-from-an-agent), [runtime inspection](#runtime-inspection-and-acceptance) |
| Capture and compare presentation | [Native startup](#native-startup-capture), [world captures](#world-audit-and-matched-captures) |
| Recover interrupted checks | [Runtime probes](#interrupted-runtime-probes), [completed stages](#retaining-completed-acceptance-stages), [native compilation](#recovering-native-compilation-after-a-reset) |

## Local developer files

Developer tooling uses `CYRUS_DEV_DIR`, defaulting to
`${XDG_CACHE_HOME:-$HOME/.cache}/cyrus/dev`. Set it to an existing local directory
to reuse toolchains, reference checkouts, retained runtimes and captures. Keep
that directory outside tracked source; if it is inside a checkout, exclude it
through your local Git configuration. Source `dev/scripts/dev-paths.sh` to use
`$CYRUS_DEV_DIR` in the command examples below. `CYRUS_TOOLCHAIN_DIR` can override
the rootless Rust toolchain location independently. Neither setting changes the
inherited Cargo target directory.

## You need

- The GOG release of *The Elder Scrolls Adventures: Redguard*. Buy it; the
  installer is an Inno Setup executable containing a `Redguard/` directory
  with `fxart/`, `maps/`, `RGFX.EXE` and the CD image `game.gog`/`game.ins`.
  On Linux extract it with `innoextract` (also available in Docker:
  `docker run --rm -v "$PWD:/w" -w /w alpine sh -c 'apk add innoextract && innoextract -d extracted setup_*.exe'`).
- Or the English CD edition installed with its 3dfx (Glide) files, so the
  install folder has `fxart/`, `maps/` and `RGFX.EXE`. Without `game.gog`,
  cyrus reads the movies from the disc's files in a `CDROM/` folder beside the
  install folder, and the CD music from the ripped `Soundtrack/` MP3s
  (`01 Track 1.mp3` is CD track 2) placed beside it. The CD repack's own
  DOSBox setup mounts `CDROM/` as a plain directory and plays no music.
  The browser install server (`--install`) exposes these sibling media folders
  to both the game and viewer. Local browser folder selection maps the same
  sibling media folders without requiring GOG disc files. Missing resources
  are reported when an operation needs them; startup still requires its splash DLL.
- Stable Rust (`rust-toolchain.toml`), `just`, and for a window Bevy's usual
  Linux libraries (alsa, udev, wayland, xkbcommon dev headers).
- Docker only for the original-game and virtual-display runners. Native source runs do not require it.

Original scenario runs resolve the writable run directory and shared local research storage
root before passing bind sources to Docker. A checkout-local symlink can name
retained host state even when the Docker daemon cannot see the checkout alias.
Run-local map validation and per-run ownership still apply to the resolved paths.

### Native Windows verification

Use the native Rust/MSVC toolchain and keep stable Rust current enough for the
pinned Bevy release. In PowerShell, set the install and bound build parallelism:

```powershell
$env:REDGUARD_DIR = 'D:\Games\GOG Galaxy\Redguard\Redguard'
$env:CARGO_BUILD_JOBS = '2'
$env:RUST_MIN_STACK = '8388608'
cargo build -p cyrus
```

For install-dependent tests, this variable names the inner game directory
containing `RGFX.EXE`, `maps` and `fxart`, rather than its outer GOG folder.

The default parallel workspace test build can exhaust Windows' paging-file
capacity; two build jobs avoid starting many compiler processes together.
The shell recipes require Git Bash and a working `python3.exe` on `PATH`, rather
than the Windows Store execution alias. Invoke the gate with Git Bash explicitly:

```powershell
just --shell 'C:\Program Files\Git\bin\bash.exe' --shell-arg=-c gates
```

The POSIX cargo-wrapper test uses `pty`/`termios` and cannot run under native
Windows Python. Container runners also require a running Docker Linux engine.
Quit an owned native game before rebuilding its executable: Windows prevents
the linker from replacing a running `cyrus.exe`.

## Link the install

```sh
ln -s /path/to/GOG/extracted/app/Redguard redguard   # or: export REDGUARD_DIR=...
```

The link is gitignored. See the [playing guide](PLAYING.md#start) for installation storage behavior, including the native cheat-file exception.

## Run

```sh
just run                 # splash/title, then the book menu
just run --skip-startup   # skip splash, prepare menu assets behind the title
just run --new-game       # New Game from the book, with its introduction movie
just run --new-game --skip-movies   # ... entering the world straight away
just run --movie 0        # play Movies-page cinematic 0, then return to the book
just run --load-slot 3    # restore the newest save in slot 3 (`--list-slots` prints them)
just run --scene START
just run --scene 27       # WORLD.INI ID selects the night island variant
cargo run -p cyrus -- --export-all-worlds # rebuild all worlds and exit
cargo run -p cyrus -- --export-startup    # export startup, menu, starting world, cinematics and HUD for the browser
just run-headless --new-game --skip-movies # unattended gameplay + control server
just run-native          # in dev/docker/dev with a virtual display, no preview: control port 7117 for MCP and compare
```

Headless mode runs the shared CPU scene, camera, gameplay and cinematic lifecycle
without a window or GPU backend. Its silent audio transport consumes decoded
sources so speech and script waits complete without an output device. Use a
windowed run for rendered camera and screenshot checks.

`just replay-chain` runs the recorded chapter fixtures from a fresh New Game with
the player's install. Set `REDGUARD_DIR` and a persistent `CYRUS_CONFIG_DIR` for
unattended runs. Fixtures supply keyboard inputs and an explicit app-update
clock duration through `--headless --replay-step-micros`; normal gameplay keeps
using host time. See the [native crate README](../crates/cyrus/README.md#recorded-replay-chain)
for checkpoint fields, tolerances and retained run evidence.

Both native executables can be opened without arguments, including by double-clicking
on Windows. If no usable install is found, the same window shows the Redguard
folder picker. The viewer does not require an asset selection; the game waits for
the folder before preparing installed audio and images.

Settings, preferences, the remembered game-files folder, saves, exported caches and logs
live outside the install, in the directories `crates/cyrus-config` selects once per process:
`CYRUS_CONFIG_DIR` when set, else a `game-config/` directory that already exists in the
working directory, else the platform directories (on Linux `~/.config/cyrus`, `~/.cache/cyrus`
and `~/.local/state/cyrus/logs`). This document calls them the config, cache and log
directory. In a checkout they are `game-config/`, `game-config/cache/` and
`game-config/logs/`: `cargo run` and `cargo test` pin `CYRUS_CONFIG_DIR` to the checkout's
`game-config/` (`.cargo/config.toml`). `just run-native` uses that checkout directory
by default; an explicit `CYRUS_CONFIG_DIR=/absolute/host/path` instead mounts that
directory at `/cyrus-config` and uses it for the container's config, cache and logs.
A binary started by hand from a directory without `game-config/` uses the platform
directories. On Windows, logs normally live in `%LOCALAPPDATA%\cyrus\data\logs`;
paste that path into File Explorer and open the newest `cyrus.YYYY-MM-DD.log`.
They are beside the executable only when an existing portable `game-config/` directory
or an explicit `CYRUS_CONFIG_DIR` selects that location. Screenshots are written
wherever the `screenshot` command's path says.

For a matched inspection capture, pass `--view=x,y,z,qx,qy,qz,qw` at launch.
This installs the camera before the first world view is prepared. Enabling the
inspection camera after loading can first frame the scene bounds; a camera
position submitted in that same update can be replaced by that initial framing.
Check `state.flycam.position` and rotation before accepting the capture. A
`screenshot` reply queues GPU readback: wait for the output file to be written
before quitting the process.

`CYRUS_WINDOW_SIZE=WIDTHxHEIGHT` replaces the default window size. In the software-rendered
dev container the renderer, not the game logic, limits the frame rate: an optimized build
(`CARGO_PROFILE_DEV_OPT_LEVEL=2`) at 640x480 runs above 16 frames per second, where the
default size runs at about 5 to 11. Measure the frame rate (control `state`, field `frame`)
before comparing timing-dependent behaviour such as combat pacing with the original.

Use the maintained dev image or an up-to-date Mesa stack for lavapipe checks.
**Verified:** Mesa 22.3.6 can abort inside the software Vulkan driver while
re-entering the book during original-save import; the same executable proceeds
past that point with Mesa 25.0.7. A driver abort is not evidence that the save
decoder rejected the slot. Headless checks do not exercise this rendering path.

A slow native run in the container is slow, not hung. The unoptimized build under software
rendering draws about 1 to 2 frames per second, and the game clock advances only about 0.2 to 0.4
game seconds per wall second (older builds ran about 0.015, which looks like a frozen clock). Poll
the control `state` clock to see progress, normalise every measurement by that game clock, and
abort a run only when the game clock itself has not advanced for several minutes. A clock that
stops while the state's `frame` counter keeps rising is different: the script world has stopped
after an error, and `state.scripts.error` names it.

The window waits for the display's refresh by default, so a measured frame rate is capped at it
(and drops to half of it when a frame just misses). `CYRUS_PRESENT_MODE=novsync` presents at
once; use it, on a machine with no other builds running, when measuring what the game can
render. `vsync` is the default.

Unoptimized native loader threads need a larger stack. Launch such binaries
with `RUST_MIN_STACK=8388608`; container launches also need
`-e RUST_MIN_STACK=8388608`. The test runner sets this automatically; native
development launchers do not yet supply it by default.

### Final confrontation entry

For a native final-confrontation playtest, start a fresh windowed session with
`--scene EXTPALAC`, then run
`python3 dev/scripts/prepare-finale.py --addr 127.0.0.1:7117`.
Keep `CYRUS_CONFIG_DIR` on the host and lock the run as for other playtests.

**Verified:** WORLD.INI selects EXTPALAC as world 30. Its installed DRAMPAL and
RICHTONP scripts reveal the final opponents when inventory item 79 is present;
map marker 32 enters the final scene staging area. The helper uses `item add` and
`getmapmarker` through the ordinary console, verifies their reports and inventory,
waits for the approach scene to release its lockout, and leaves the confrontation
and ending to player inputs. It fails if lockout remains after 1000 ordinary updates. No prerequisite quest
flag assignment is needed by these two scripts. Use a fresh session: an already
set `won_game` flag is rejected.

### Player placement

Direct scene inspection uses available marker zero for initial player placement.
Native, headless, and browser loading consume the same marker metadata. Re-export
worlds after updating to populate exact marker coordinates in `.animations`
and installed movement/terrain inputs in `.player`. Re-export for player schema 2,
which adds authored static collision geometry and placement lists.
Entry waits for both sidecars and settles against dry terrain and static models.
Unavailable markers, unsupported terrain, and missing player definitions report a
player-entry error. Bounded sheathed forward walking uses the ordinary player
update. Complete installed traversal, dynamic ground support and the original
follow camera remain unverified; use the Backtick menu's inspection camera for viewing.
The game camera uses the original Glide horizontal field of view, including on
viewport resize. Its inspection position is independent of the original follow
camera; matching the projection alone does not establish a matched view.
For repeatable comparisons, `--scene NAME --view=x,y,z,qx,qy,qz,qw` sets the
initial inspection pose in exported scene coordinates with a unit quaternion.
The browser accepts the same `scene` and `view` URL parameters. The pose applies
once, does not move the player, and does not persist into later scene loads.
Omit `--scene` or the `scene` URL parameter to enter through the book menu;
the supplied pose waits for the first world, including New Game.

## Asset viewer

`just viewer --install /path/to/Redguard` launches the separate native asset
viewer. It accepts `--install`, `REDGUARD_DIR`, or the same default-folder discovery as the game.
Build with `just viewer-web-build`, without an install. Run
`just run-viewer-web --install /path/to/Redguard` to serve original files at runtime.
The browser parses them in a worker and generates selected previews in memory.

The game and viewer share `target/web`, the loader, Cache Storage, and the
selected read-only install service. Both prepare assets in browser memory.
Digest-addressed original-file ranges reuse Cache Storage when the explicit range agrees with the HTTP Range header. Other
Range requests bypass this cache. Run `bun dev/scripts/tests/test-original-range-cache.mjs`
to check reuse, source/range isolation and response validation.
Set `CARGO_TARGET_DIR` to build the wasm outside the checkout (for example on a
volume that is not cleaned); the web root stays in `target/web`.
See [cyrus-viewer](../crates/cyrus-viewer/README.md) for controls and limits.

## Releases

The version-bump workflow refreshes the workspace and every isolated bundled-mod
lockfile before publishing the signed version commit and its tag. All changed
mod lockfiles are included so release builds can retain `--locked`.

The `Release` workflow packages the native game for Linux x64,
Windows x64, macOS Intel, and macOS Apple Silicon, plus a browser bundle.
It also includes `cyrus-viewer` and its browser worker when the viewer crates
are present in the checked-out revision. Both applications are built from this workspace.

Windows x64 and Linux x64 also have a separate `cyrus-raytracing-<target>`
game archive, built with `cyrus/raytracing`. The standard archives retain their
default feature set. The extra build requires a GPU with ray-query support to
use traced lighting. Run `cyrus --mode modern --ray-tracing on` to enable it;
Faithful lighting remains the default. There is no ray-tracing browser or macOS
package. PR artifacts include the same extra native builds.

All downloads are compressed: Windows executables ship inside ZIP archives;
Linux, macOS and browser packages use gzip-compressed tar archives.
Every native game download is a complete launcher bundle. Each standard build
produces `cyrus-with-mods-<target>.tar.gz` on Linux and macOS, or
`cyrus-with-mods-<target>.zip` on Windows. It contains cyrus and every
mod with a `mods/*/mod.toml` in that source revision, including compiled Wasm
guests, shaders and authored file overlays. Mods are installed but disabled by
default. Extract the whole archive and launch from the extracted directory;
mods live in its `mods/` folder beside the programs, where you add your own too,
and settings are stored per user. Open Backtick and select
Mods to enable them. `CYRUS_CONFIG_DIR` overrides the config directory. Every
standard and ray-tracing bundle includes `cyrus-launcher` beside `cyrus`. Keep both in the
same folder. Start `cyrus-launcher` from the extracted folder to
choose game files, mods and presentation settings before playing.
Game-only archives are not published.
No package contains the original game data or the builder's local state.
Native release and PR smoke checks run `--help` from the packaged game and viewer
payloads, with a temporary config directory. They reject
missing or failing payloads; they do not open the graphical launcher or establish
gameplay acceptance.

Browser artifact builds compile all available applications and the viewer worker
in one Cargo invocation so they share dependency features and compiled libraries.

After the release is published, `Deploy released browser` deploys GitHub Pages: the landing page
from `dev/pages/index.html` at the root, the game under `game/`, and the viewer
under `viewer/`. The landing page links directly to the latest Windows x64,
Linux x64, macOS Apple Silicon and macOS Intel launcher bundles.
Both pages share the engine files and service worker at the root. The repository's Pages source must be set to "GitHub Actions" once.
The site contains application code only. Choose a local GOG game folder in the
browser, or supply a service with `?install=<encoded-install-service-URL>`.

Pushes and pull requests run tests, lint, and browser compatibility checks.
Pull requests also run `PR artifacts`, which makes the same native packages,
including the mod bundles, and the browser archive available from the run
summary for seven days. It does not publish a release. Release builds run only for stable `vX.Y.Z`
tags, either when pushed or dispatched from the default branch with a `tag` input
such as `v0.2.0`. Orcastrate manages `release.yml` from the shared `rust/release`
template in `michidk/workflows`. The template owns tag validation, Cargo version
checks, release notes, checksums, publication and the final completion check.
A failed, cancelled or skipped build or publication makes `Release complete` fail. Standard game,
mod-bundle and viewer packages upload as `native-<target>` immediately after
their packaged smoke tests pass. Linux and Windows ray-tracing packages retain
their separate build and smoke checks and upload as `native-raytracing-<target>`.
A ray-tracing failure still fails the job, while the already verified standard
packages remain available for runtime acceptance.

The Test & Lint workflow also accepts a manual candidate without a PR. Publish
its branch, then dispatch the workflow on main with the candidate's full lowercase
commit SHA:

```sh
git push origin HEAD:refs/heads/verify/candidate
gh workflow run ci.yml --repo michidk/cyrus --ref main \
  -f source_commit=<full-candidate-commit-sha>
```

Admission rejects branch names and empty inputs before checkout. Every job checks
out that exact commit and verifies it before running the existing packaging,
test, lint or browser commands. Candidate concurrency includes the requested SHA.
The workflow uses contents-read permissions and does not persist checkout
credentials. No install or credentials are uploaded.

The `original-runtime-test-linux` artifact contains the regression executable and
`source-provenance.json`, binding its SHA256 to the requested commit, actual
checkout commit/tree, repository, workflow run and attempt. For manual runs the
workflow event's head is the dispatch ref, so use this source record and the
admitted commit when matching candidate results. Public CI runs without the game
install. Its success does not replace explicit `REDGUARD_DIR` verification against
the linked install; installed-data checks must still complete locally, without
no-install skips, before the candidate is delivered to main.

The `workspace-tests-linux` artifact exports the workspace's
`cargo test --locked --workspace --all-features --no-run` executables, non-test
binary companions and Cargo-reported runtime libraries. The collector requires
successful, complete Cargo output. It compresses files individually and publishes
the manifest only after all payloads have been written. Failed exports leave
existing bundles and build outputs untouched. The manifest records each file's
SHA256, size, mode, package, target and features, the original workspace/target
paths, host OS/architecture/libc, runner image, Rust compiler, ELF loader requirements
and exact commit/tree/run. Its own hash is bound
by `source-provenance.json`. Neither bundle contains the install.

Authenticate the downloaded Actions artifact digest and source provenance before
admission. Then verify all payloads and extract one package's tests, keeping the
shared companions, with:

```sh
python3 dev/scripts/test_bundle.py admit <bundle-directory> <commit> <tree> \
  --extract <fresh-target-directory> --package cyrus
```

Add `--test <manifest-test-path>` to extract one test executable at a time while
retaining companions and runtime libraries. This avoids unpacking every large
workspace executable together. Remove only that run's extracted files after its
result has been recorded; retain the authenticated compressed bundle.

Use a source checkout or `git archive` of the same commit. Inside a compatible
runtime, mount it at the manifest's original `workspace_root` and the extracted
target at `target_directory`; tests embed both paths. Mount the player's install
read-only at `<workspace_root>/redguard`, set `REDGUARD_DIR` explicitly to that
path. Preserve its sibling media as read-only mounts too: GOG's `game.gog` and
`game.ins`, or CD-edition `CDROM/` and `Soundtrack/`, plus `DOSBOX/` when present.
The native catalog reads these beside the install. Mounting only Redguard hides
available music, movies and splash sources. Generate the local mount plan with:

```sh
python3 dev/scripts/test_bundle.py runtime-mounts <linked-install> <workspace_root>
```

Create empty destination mountpoints in the archived source before mounting it
read-only. Bind each planned source read-only at its destination; do not copy
these game files into the archive or artifact. Mount writable host directories at `<workspace_root>/developer-state` and
`<workspace_root>/game-config`. Set `CYRUS_DEV_DIR` to the former and
`CYRUS_CONFIG_DIR` to the latter, and mount a writable host directory at
`TMPDIR` for subprocess test logs. Do not copy
the install into the source tree or artifact. Preserve a per-run lock and logs.

OS/architecture admission alone does not prove runtime compatibility. Before
accepting tests, check every extracted ELF executable/library with the selected
runtime's dynamic loader for missing libraries or symbol versions, then run each
test executable with `--list`. Hosted Ubuntu binaries may require a newer libc
than the pod. Use the pinned Ubuntu runtime from `dev/docker/dev/Dockerfile` with
its required system libraries when needed. Run each admitted test executable
with `--nocapture` and `RUST_MIN_STACK=8388608`, recording the exact artifact,
package, executable, exit status and output. Validate each output with
`python3 dev/scripts/test_bundle.py installed-output <log>`.
This rejects missing-install and missing-fixture skips, including original-save
and edition-specific inputs. Supply those inputs before accepting that harness;
public no-install success never establishes installed-data acceptance. Tests
requiring original save slots still need explicit local slot inputs. Reuse of a cached
installed receipt must go through `test_bundle.admit_installed_receipt` with the
authenticated manifest, original manifest digest, selected entry and pinned runtime
image. It rechecks source/harness/runtime identity, successful phase exits and
retained logs, including the missing-fixture skip rule. A receipt accepts only its
recorded artifact source; a later tree with native source or manifest changes
needs source-bound verification of those changes. Exported
libtest executables do not cover doctests, lint/browser checks or isolated mod
manifests; retain those separate gate results. Do not infer whole-workspace
acceptance from a package-filtered run.

The CI test/export job uses the explicit `ubuntu-22.04` baseline. Both bundle
exports enforce `--glibc-max 2.36` across test executables, native child
companions and runtime libraries before publishing the manifest. The recorded
runner image, actual libc and Rust toolchain remain part of source provenance;
a matching version ceiling alone does not establish host acceptance.
Renovate leaves this baseline unchanged. Its runner rule applies only to
Ubuntu 22.04 in this CI workflow; other runner and container updates remain
eligible. Change the producer baseline together with its cache key and
compatible host/runtime acceptance, rather than as an automatic runner update.

`dev/scripts/host-bundle-runner.py` is the Docker-independent consumer for these
baseline-declared bundles. It requires the same complete archive digest and
source provenance as the container consumer, checks the real host loader for all
payloads, and binds receipts to hashes of the loaded host libraries. It supplies
`CYRUS_TEST_CYRUS_BIN` as the authenticated companion path. Process tests must
support this explicit child path to run after relocation; compiled CI paths are
not rewritten in executable bytes. Supply the linked install and authentic save
group explicitly, along with `--commit` and `--tree`. The save overlay preserves
sibling disc-media links; EXE/DLL files remain real per-run copies. Save groups
are copied unchanged into disposable real directories because native discovery
checks directory entries without following links. The retained originals and
the copied view are checked for mutation after execution. Groups may
contain any numbered retained slots. Use `--original-save <slot-directory>` to
bind the standalone original record separately when the group has no
`SAVEGAME.000`. Both bindings are validated and recorded. Local source must match those exact Git blobs. Tests run with fresh config/TMPDIR directories and a
per-executable live lock. Host execution is trusted execution, not a filesystem
sandbox: install/save/media bindings are checked before and after each test, and
any changed input or missing-required-input skip rejects acceptance. Host results
live in `host-results/`, carry a distinct runtime identity, and never replace
container receipts. Completed host results are reused only after their logs,
source/input bindings and current host library hashes are re-admitted.

CI also exports `installed-consumers-linux`, containing the cyrus package tests,
original save import and inventory/owner/snapshot consumer tests, and interpreter
persistence tests. This smaller archive uses the same complete successful workspace
no-run build. The collector's repeatable `--select package[:target]` filters test
payloads only after validating the complete build census and required companions.
Its authenticated manifest records `selection`; runtime companions and libraries
remain included. The full `workspace-tests-linux` artifact remains available.
Acceptance of a selected archive covers only its exported harnesses. Whole-archive
digest, exact source provenance, loader compatibility and installed-input checks
remain mandatory for either artifact.

The host and container installed-bundle runners automatically use compressed
member checkpoints and retained-output stages for every executable, companion and
runtime library they need. `payload-stages/` beside `raw-cache/` holds source-bound
production receipts and retained files. Missing raw-cache outputs are restored
without downloading or rebuilding. Existing raw-cache payloads are rehashed and
adopted without another download. These production receipts never replace
installed-test receipts: source, host ABI/loaded libraries, explicit install/save
bindings, and zero required-input skips are still admitted by the runner.
Keep the task directory on persistent host storage; an ephemeral target directory
may contain disposable hardlinks, but must not contain the only retained bundle.

Interrupted compressed acquisition resumes from its verified prefix on the next
identical runner invocation. Completed outputs are retained using
`acceptance-stage.py` with output retention enabled. Source, producer runtime,
toolchain, entry hashes and the acquisition scripts bind each production stage.
The public recovery controls are `python3 dev/scripts/tests/test-bundle-payload-stage.py`
and `python3 dev/scripts/tests/test-host-bundle-runner.py`; the latter executes a real
host child against `REDGUARD_DIR` when supplied.

For standalone acquisition before invoking a runner, the same compressed-member
helper remains available:

```sh
python3 dev/scripts/resume-bundle-payload.py /absolute/host/bundle \
  --commit <full-source-commit> --tree <full-source-tree> \
  --sha256 <raw-payload-sha256-from-manifest>
```

The helper checks current immutable artifact metadata and source provenance,
requires the completed archive digest, and binds each checkpoint to that source,
manifest and member range. It verifies the retained compressed prefix before
requesting the remaining ranges. Complete ZIP CRC, gzip decoding, raw size and
SHA256 checks precede executable-cache admission. Interrupted or invalid payloads
remain unadmitted. Resume the identical command after replacement; the existing
host or container runner then consumes the admitted raw cache normally. This
helper does not supply a test receipt or replace installed execution.

Installed artifact acquisition uses `installed-bundle-runner.py`'s
`github_api_json` for metadata and `refresh_artifact_url` for signed capability
renewal. Both retry connection failures, timeouts and transient HTTP service
errors within three attempts. Permanent API failures and malformed successful
responses reject. Acquisition drivers retain the immutable artifact/source
identity and `resume-artifact-digest.py` checkpoint across failure; only the
complete matching archive digest admits metadata. Resume from that checkpoint
and reuse the existing range reader's independent retries. A failed renewal
preserves the previous private capability and does not advance the digest.

Fetch an uploaded standard Linux executable from a specific PR workflow run with
its full head SHA, without a local build:

```sh
python3 -B dev/scripts/download-main-replay.py <full-head-sha> ${CYRUS_DEV_DIR}/bin/cyrus-<sha> \
  --run <workflow-run-id> --receipt ${CYRUS_DEV_DIR}/bin/cyrus-<sha>.json
```

Explicit run selection requires the artifact workflow's reported head to match,
checks the downloaded archive against GitHub's SHA256 digest, and records the
executable hash. It accepts an uploaded standard package while other jobs are
still running. The receipt binds those bytes to the workflow run; use that run's
checkout provenance when comparing source trees. Current-head checks remain the
merge gate. Default main-run selection and `--fallback-main` retain their existing
behavior; ancestor fallback cannot be combined with `--run`.
Standard native artifacts carry `source-provenance.json`, generated from the
producer's actual checkout after package smoke checks. It binds the workflow
run, attempt, requested head, checkout commit/tree and package digests. The
downloader verifies the immutable artifact digest and source commit through
GitHub before replacing an executable; optional ray-tracing packaging can
continue independently. Historical artifacts without this record still require
completed producer checkout logs. Missing or inconsistent source evidence
never establishes a source match.


For source-bound paired replay, add `--source-tree <expected-git-tree-sha>` to
that download. The fetcher requires the standard Linux job's checkout log,
verifies that checkout is the requested head or its merge child, and compares its
Git tree with the expected tree. Missing logs or a different tree reject the
acquisition. The receipt then includes `checkout_job`, `checkout_commit` and
`checkout_tree`. A PR head and its workflow's merge checkout can have different
trees; use the actual checkout tree, never assume the head tree is equivalent.
This mode requires the standard Linux job to complete successfully. While that
job is unfinished, the fetcher exits with retryable status 75 without requesting
its unavailable checkout log or replacing an existing executable. Retry the same
command after job completion. Other platform jobs may still be running. A
completed job with missing logs remains an acquisition failure.

Pass that receipt into the paired runner:

```sh
python3 -B dev/scripts/compare-segment.py <segment.json> \
  --original-backend <local-original.py> --native-backend <local-native.py> \
  --native-executable ${CYRUS_DEV_DIR}/bin/cyrus-<sha> --native-receipt ${CYRUS_DEV_DIR}/bin/cyrus-<sha>.json \
  --native-head <full-head-sha> --native-source-tree <expected-git-tree-sha> \
  --out ${CYRUS_DEV_DIR}/artifacts/<comparison>
```

These four native options are required together. Before either backend runs, the
runner compares head, checkout tree and executable hash with the receipt. The
native backend receives `open_session(segment, output_directory, executable=...)`
and must start its process with `executable.launch(arguments, **popen_options)`.
It yields a session exposing that live `Popen` as `session.process`; bypassing the
launcher rejects the comparison before native inputs. The report retains the
artifact identity. Backends still own staging, control attachment and process
cleanup, and remain trusted to observe their launched process. This checks
acquisition provenance and execution identity, not reproducible-build attestation
or original/native gameplay parity. Existing backends without these options
retain their diagnostic behavior and do not claim artifact binding.

Paired tapes accept explicit input steps and `{"checkpoint": {}}` observation
markers. Populated checkpoints support the route runner's integer `world` and
player `health`, partial `flags` rows (`value` integer and/or `latched` boolean),
integer `globals` and `inventory` maps, and `position_q8` with a three-integer
`value` and finite nonnegative `tolerance`. Position tolerance is inclusive and
uses Euclidean distance across all three coordinates. Flags retain their named
row shape; globals and inventory require explicit normalized snapshot fields.
Missing measurements block acceptance rather than supplying default values.

A paired hit checkpoint can specify `opponent` and `target_health` together. It
requires that named actor's observed health to reach or fall below the target,
decrease from that backend's replay-entry health, and leave the player alive.
An animation or input acknowledgement alone cannot satisfy it. This checks an
observed outcome; it does not establish which input caused the damage.

Each backend is checked independently against these expected outcomes before
later inputs, as well as compared with the other backend. The report retains
per-side `outcomes` with frame, source step, expected and actual values. A known
wrong value reports `different`; an absent or invalid measurement reports
`blocked`. Unsupported fields, malformed assertions and unexpanded setup,
steering or fight directives are rejected before either backend opens. Expand
such actions into an explicit input tape first. Empty markers impose no expected
outcome. Passing a synthetic driver contract does not establish live gameplay
parity.

For measured native startup acquisition, launch with `--headless
--replay-step-micros MICROSECONDS --replay-hold-entry`. This opt-in holds ordinary
work before the first body of each new world, including the Loading-to-InGame
transition. Loading and menu presentation can finish while ordinary work stays
held. The default replay mode still allows its two bootstrap updates. Restored
worlds retain their immediate hold in both modes. Advance each body explicitly
with `replay_frame`; supply measured `frame_scale`, `elapsed_bios_ticks` and,
when available, `elapsed_host_nanos` rather than allowing readiness polling to
choose the initial timing. A pre-body original start counter is not a count of
completed native bodies.

`NativeFrameSession(..., expected_initial_update=0)` rejects a native session
that has already consumed bootstrap bodies instead of hiding them behind relative
frame zero. Its `acquisition_evidence()` retains absolute update counts, world,
shared RNG, clock and startup observations at entry and after each explicit body.
`host_nanos` supplies one unsigned nanosecond interval per `frame_scales` entry;
a measured zero is forwarded unchanged. Omitted host intervals retain the
launcher's fixed step and do not establish original presentation-time equivalence.
Shared RNG is observed and compared, never assigned to manufacture admission.

Before replaying either input tape, the runner opens each backend serially for
an observation-only entry preflight. Both sessions must start stopped at frame
zero and expose world, player, actors, flags, prompts, timing and continuations.
The report retains the initial snapshots in `entry`, including malformed
observations, and their semantic comparison in `start_deltas`. Missing or unequal
measurements block the pair before any replay inputs or updates.

When either snapshot explicitly projects `globals`, `inventory` or shared
`random_state`, those fields also participate in entry, reopened-entry and
checkpoint comparisons. A projection missing on the other side is unavailable;
it is never silently dropped. Backends without these projections retain their
limited diagnostic comparison and cannot establish equivalence of unobserved
shared state.

Sessions can expose an observation-only `acquisition_evidence()` method returning
an object with their measured acquisition history, such as pre-load world/update
counts, random state, save identity and restored boundary. The driver retains a
deep copy under `acquisition.entry` and `acquisition.replay_entry`, keyed by side,
including when entry validation fails. Unsupported evidence shapes or callback
errors block admission with side/phase context. This hook must read retained
observations without advancing the simulation. Different histories are retained
for diagnosis; the driver does not infer an engine defect, require identical
histories or replace semantic admission with history equality.

`admission_rejections` retains the failed fields with phase and side, and the
reason names the first failed field and its expected/measured values. For entry
preflight those values are the original/native measurements; for a reopened
backend they are its admitted/reopened measurements. Acquisition evidence and
all entry snapshots remain in the same report so an unequal shared state can be
traced back to its acquisition without applying replay inputs or changing RNG.

Each backend must reproducibly stage its initial state on every open. After
preflight, the runner reopens the original for its full replay, then the native.
It retains each reopened baseline in `replay_entry` and checks it against that
side's admitted entry before applying inputs. `replay_entry_deltas` records those
comparisons. Entry artifacts use separate `entry/original` and `entry/native`
output directories. Sessions never overlap, and artifact binding applies to both
native launches. Optional native preflight execution evidence is retained
separately as `entry_native_execution`, including when its observation fails.
This admission compares the backend's normalized observables; it does not
establish unobserved state or gameplay parity.

The requested `events` tape does not establish which inputs were acknowledged.
`input_attempts.original` and `input_attempts.native` retain each attempted key,
action and frame, including partial runs. An `accepted` entry has an integer
`acknowledged_frame` equal to its requested frame. Wrong, absent or boolean frame
replies are retained as `rejected`; backend exceptions are retained as `failed`
with their reason and no fabricated acknowledgement. These are adapter frame
receipts, not proof of physical input consumption or gameplay outcome. Native
transport replies remain available separately in `native_execution`.

Native backends using `NativeFrameSession` expose `execution_evidence()`.
The paired runner copies this into `comparison.json` as `native_execution`,
including on a rejected step or input acknowledgement. It retains requested
frame-scale/BIOS tapes, observed clock continuations and accepted input replies.
Requested tapes can extend beyond an interrupted run; only observed entries
establish execution. Rejected input replies are not recorded as accepted inputs.
Custom backends can implement the same optional method; reports without it do
not claim those execution tapes. This evidence does not establish an original
BIOS binding, matched timing or a health-reducing hit.

The repository-owned `build-release.yml` is a reusable workflow accepting the
tag. It owns the game-specific verification, platform builds, packaging and
smoke tests, and uploads `release-*` artifacts for the managed workflow to
publish. It does not create tags or releases. Native packaging remains covered
by CI under macOS system Bash on the Intel runner also used for releases.
This shell-only check avoids the ARM runner pool, where capacity shortages can
prevent a job from starting. Release builds install current Bash on macOS.

Run the Orcastrate-managed `Bump Version & Tag` on `main` with `auto`, `patch`,
`minor`, or `major`. It updates the shared workspace version and lockfile,
publishes a GitHub-signed App commit with the configured co-author trailers,
verifies its signature, and creates the tag. A concurrent branch update fails
instead of overwriting newer work. The tag push triggers `Release`.
To retry an existing tag, dispatch `Release` on the default branch with that
tag as its input. Tagged source stays unchanged; retries use the current
workflow. Attempts for the same tag share a concurrency group.

Publication uses the release App token so GitHub starts `deploy-release.yml`
on the `release: published` event. That repository-owned workflow downloads
the published browser archive and deploys Pages. Its manual `tag` input retries
deployment without rebuilding or republishing. Check its result separately
from the release run. Generic release changes belong in the central template;
regenerate the managed files with Orcastrate instead of editing their bodies.

`build-release.yml` checks that every workspace package matches the tag and
runs lint and test gates in parallel with platform builds. Verification jobs
reuse the matching CI caches. Tag runs can restore default-branch caches, but
caches they save belong to that tag. Manual retries on the default branch also
save reusable caches. A new platform or toolchain can still need a full build.
Verification and native Linux builds remove preinstalled SDKs only when less than
12 GiB is free; browser builds still free space for their additional swap. The macOS
Intel build uses the Intel runner pool, independently of Apple Silicon capacity.
Browser release builds use four Cargo
jobs, extra swap, and the `wasm-release` profile (thin link-time optimization,
16 codegen units) to stay within hosted-runner memory; build logs include
resource usage. After every build succeeds, it generates notes from conventional
commits with git-cliff and `cliff.toml`, attaches all packages and `SHA256SUMS`,
and publishes the release. No release is created when a build fails; successful
packages remain available as Actions artifacts. Rerun failed jobs in Actions to
finish. Reruns leave an already published release unchanged.
Actions artifacts expire after seven days; GitHub release assets remain available.

Linux and macOS packages are `.tar.gz` archives holding only the executable;
Windows packages are the bare `.exe`. The browser bundle is an archive. Packages contain
no game files, exported previews, or local state. Native executables still need
the player's GOG install. Browser bundles accept a local folder or an
install-service URL. Local files remain on the player's computer; URL sources
are remembered and validated on each launch. A WASM worker prepares game and
viewer assets in memory. Downloading an artifact does not establish runtime or fidelity
support on that platform.

## Browser build

```sh
rustup target add wasm32-unknown-unknown && cargo install wasm-bindgen-cli   # version from Cargo.lock
just run-web --install /path/to/Redguard # supplies files automatically to game and viewer
```

Before compiling, the browser build checks the bindgen CLI against the exact
`wasm-bindgen` version in `Cargo.lock`. A matching CLI on PATH wins. If PATH
contains an older CLI after a restart, the build can reuse an already retained
`${CYRUS_DEV_DIR}/build-tools/wasm-bindgen-VERSION/wasm-bindgen` executable after checking
its reported version. If neither matches, it stops before Cargo and requests
`just toolchain`. It does not change dependencies or replace the active CLI.
Run `python3 dev/scripts/tests/test-resolve-wasm-bindgen.py` for selection and
wrong-schema failure controls.

Local browser builds use the `wasm-dev` profile, which inherits `wasm-release`.
Both use 16 codegen units and thin LTO. Releases trade a larger download for
shorter compilation compared with the former single-unit profile.
Set `CYRUS_WASM_PROFILE=wasm-release` to build with the release profile name.

For browser CPU profiling, set `CARGO_PROFILE_WASM_DEV_STRIP=none` and
`CYRUS_WEB_KEEP_DEBUG=1` before `dev/scripts/build-web.sh`. This retains Rust
function names through wasm-bindgen. An optional `CYRUS_WEB_CHECKPOINT_DIR`
on a persistent host mount saves each completed raw WASM package before
packaging. Rerunning the same command restores matching completed packages
without Cargo, including after target-directory loss or a packaging failure.
Source, compiler, profile and Rust flags must match; corrupt checkpoints fail
closed. During application compilation, completed Cargo units, dep-info,
fingerprints and build-script outputs are retained in compressed, hashed units.
After target-directory loss, matching units restore before Cargo resumes;
Cargo still checks dependency freshness and finishes interrupted units. Existing
shared artifacts are never overwritten. Restoration streams each compressed unit
once and validates each recorded member before publishing any file. Temporary staging
stays inside the writable target directory, including when its parent is managed
and unwritable. Build orchestration changes do not invalidate unchanged compiler
inputs. No whole profile is copied or removed.
The checkpoint directory contains build outputs only, never installed game data,
and does not change the inherited Cargo target directory.
Set `CYRUS_COMPILE_RETAIN_UNPACKED=1` to retain each validated unit's expanded
files beside its compressed checkpoint. This uses more checkpoint storage but
avoids repeating gzip expansion after another target reset. Every retained file
is hashed again before publication; live target files are still preserved.
An interrupted expansion is never reused as a completed unit.
Run `python3 dev/scripts/tests/test-web-compile-checkpoint.py` for interrupted-build,
corruption, changed-input and shared-artifact preservation controls.

Without a `scene` query, the page runs startup through the book menu. Native and
browser hosts compose this presentation through `cyrus-startup`; scene graphics
and listener poses remain in `cyrus-render`, and playback remains in `cyrus-audio`.
Native `--scene`, `--skip-startup`, `--new-game`, `--movie`, `--skip-movies`, `--volume`, `--fog`, `--sky`, `--music` and `--mode` map directly
to the same URL parameter names. Viewer `--asset`, `--file`, and `--palette` map
to URL parameters or existing fragment links. `--install PATH` maps to
`?install=URL` for the browser, where URL serves `manifest.json` and original bytes.
The WASM worker prepares game assets from that manifest and original bytes.
Original reads use bounded requests, a transport retry and contextual errors.
See the crate READMEs for the complete mappings.

Without a supplied or usable remembered location, both native applications search
beside the executable and its ancestors, then discover `./redguard`, `./Redguard`,
`~/GOG Games/Redguard`, `~/GOG Games/Redguard/app/Redguard`, and on Windows
`%SystemDrive%/GOG Games/Redguard` and the Program Files GOG Galaxy folders.
Discovery also checks a Wine prefix (`WINEPREFIX`, otherwise `~/.wine`) and
`~/Games/Heroic/Redguard`, `~/Games/gog/redguard`, and `~/Games/redguard`.
Explicit `--install` and `REDGUARD_DIR` take precedence over the remembered native location in `install.json` in the config directory;
discovery follows when there is no usable saved location and remembers its result. Windowed game
and viewer launches open a shared install-selection screen when resolution fails.
Enter a path or choose Browse, then Continue to validate and remember the resolved
root. The picker, loading progress and game or viewer share one window and process.
Initial game images are prepared in the background so the window remains responsive.
Cancel closes the application without changing preferences. A missing or
invalid remembered folder produces a warning and falls back to discovery. The
picker opens if discovery also fails. Headless, world-listing and export
commands report contextual command-line errors instead of opening a window.
Linux Browse uses a desktop file portal or Zenity; manual input needs neither.

For native replay or save-import probes, pass the canonical extracted install with
`--install`, rather than an original-game writable run copy. Native asset scans
do not follow asset symlinks in those run copies. Resolving the install root alone
does not make its linked subdirectories part of the native asset catalog. In a
container, mount the canonical package read-only and bind the retained
`SAVEGAME` directory read-only over its `Redguard/SAVEGAME` path. Keep
`CYRUS_CONFIG_DIR` on a separate writable host mount. Explicit install paths do
not require an `install.json` in that per-run config directory.

Native game and viewer share path resolution: `--install` and `REDGUARD_DIR` also accept a GOG
library folder, the outer Redguard package folder, or any directory inside the
install. Resolution checks enclosing directories and known `Redguard`,
`Redguard/Redguard`, and `app/Redguard` layouts for `fxart`, `maps`, and
`RGFX.EXE`, without recursively scanning the library. A sibling `DOSBOX`
selection resolves through the enclosing package. Missing paths and unresolved
selections remain on the picker with validation details; noninteractive commands
report an error with `--install PATH` instructions.

The browser always opens the install picker. Choose the main GOG folder containing
`Redguard`, `DOSBOX`, `game.gog` and `game.ins`. All browsers use a directory
file input. Files are read locally in the worker, never uploaded or copied into
browser storage. The initial content check reads bounded chunks and reports
progress. Select the folder again after reload or navigation. Cancel leaves the
picker open; validation failures allow another selection. Companion files are
discovered throughout the selected folder, including nested GOG support folders.
Files outside the selected folder are inaccessible.
The game picker rejects selections without `game.gog` or any loose `.SMK` movie
files before loading the game. It names the missing media and asks you to select
the enclosing GOG folder or include the CD installation's `CDROM` folder. Choose
another folder in the same picker to retry. The asset viewer still accepts a
base installation without movie media.

The expandable server option remembers validated URLs in localStorage
`cyrus-install`, shared with the viewer. URL `install`, the server default and
the saved location prefill that field in order, without starting a connection.
`?install=local` leaves it empty. Click Connect to server to validate and load
the source. Local selection stores only the preference `local`, not file access.

For unattended tests, supply `--install /absolute/path/to/Redguard` to the server
or `?install=<encoded-service-URL>`, then automate Connect to server. Do not ask
the user to fill in the picker for an agent's test.

`viewer-server.py` serves both applications. Its `--install` flag provides the
read-only original files and shared browser default. The WASM worker prepares
startup and requested worlds in memory through the same byte-source exporters
used natively. Cinematics read bounded compressed ranges and decode first-track
PCM during playback. The server binds to loopback; remote or static original-file
hosts need a manifest, CORS and HTTP byte-range support. No native executable or
prepared cache is required by the browser.

For manual export, prepare startup with `cargo run -p cyrus -- --export-startup`. The exporter
reads the installed `3DfxSpl2.dll`, the label palette in `system/STARTUP2.GXA`, and the configured
`gui_low_font` from the install, and draws the labels on the title artwork cyrus ships; all generated images stay in
`startup/` in the cache directory. Native windowed launch generates this cache when
needed. The splash DLL is selected from `Redguard`, with the sibling GOG `DOSBOX`
directory as a fallback. **Verified:** its metallic logo and orange swoosh are
the Windows Glide splash GOG players see; cyrus plays only that one ([DIFFERENCES.md](DIFFERENCES.md)).
The [preservation contribution](https://github.com/michidk/redguard-preservation/blob/main/docs/formats/GLIDE-SPLASH-DLL.md)
documents the DLL format. Enter, Space, or Escape advances startup.
Default startup opens the book after the splash and title, regardless of installed
debug flags or whether an autosave exists. Select New Game or load a save to enter a world.
`--skip-startup` explicitly opens the book while required menu preparation remains behind the title. `--new-game`,
`--movie INDEX` and `--load-slot SLOT` (native) skip the splash and drive the book once it is open, as the
entry's key press would; `--skip-movies` makes New Game, from the book too, enter its world without the
introduction movie. `--scene` loads a world directly and excludes all three. MCP `skip_startup` goes to the menu; `load_scene {name}` enters
a world from startup or the menu. Control `state` reports the current app state.

For original startup captures, set `CYRUS_CAPTURE_STARTUP=1` when running
`dev/scripts/original-audio-capture.sh <events.json> <out-dir> <seconds>`.
Keep the existing `CYRUS_RETRO_RUN`, `CYRUS_RETRO_GOG` and
`CYRUS_STATE_READER` inputs and set `CYRUS_SHOT_INTERVAL` to capture images.
This mode waits at the DOS prompt, arms the audio recorder, takes a baseline
image, then launches the installed executable. The timeline records that
launch boundary and stops at the first positive world-loop frame or the
requested duration. The default mode still waits for an already running world.
Use an unmodified final-version run and inspect its autosave state when comparing
startup paths; a development-mode run can select a different entry path.
Run `python3 dev/scripts/tests/test-original-startup-capture.py` for the recording
order and game-clock cutoff regression without game data.
**Verified:** The audio launcher uses a separate, pinned DOSBox-X build whose CD decoder applies
the drive channel volume once. The packaged emulator also applies the raw channel
byte as a mixer scale, which clamps to 400% and corrupts music-level references.
This reference-runtime correction changes neither the game executable nor cyrus's
music gain. `ensure-retro-audio-runtime.sh` validates the runtime marker and retains
an image checkpoint keyed by its build inputs; it never restarts a preview.
For emulator-filter attribution, set `CYRUS_CAPTURE_SB_FILTER=disabled` on an
independent original audio capture. This passes the explicit Sound Blaster filter
bypass to DOSBox-X; ordinary captures preserve the reference configuration. Each
output records `default` or `disabled` in `sb-filter.txt`. Keep the default capture
as the reference; the bypass is a diagnostic control, not a game setting.
Run `python3 dev/scripts/tests/test-original-audio-launcher.py` to verify both launch
payloads and their labels without game data.

Run `python3 dev/scripts/tests/test-retro-cd-volume.py` for the failed-before CD control
and duplicate-patch rejection checks.

A successful audio capture also requires exactly one new, finalized WAV with
at least one complete PCM frame. The timeline retains its sample rate, channel
count, sample width and frame count. Missing, empty, ambiguous or truncated
recordings fail even when game-clock progress succeeds. Silent PCM is valid;
this check establishes sample availability, not waveform continuity or calibrated
gain. Run `python3 dev/scripts/tests/test-original-wave-admission.py` for these controls.

The book menu reads `MENU.INI` through rgpre, using original geometry, page
textures, indexed FNT glyphs, and GXA widgets. Up/Down navigates eligible
entries; Enter or the configured B key activates them. Options opens Display,
Sound, and Controls. Left/Right adjusts toggles and bounded volume sliders;
Enter toggles checkboxes or starts key capture. Escape cancels capture or
returns to the parent page. Controls uses the installed key names and capture
prompt, rejects reserved keys, and clears the first conflicting binding.
The existing player-input actions use the edited bindings, including direct
`--scene` launches. Extra gameplay actions remain pending their handlers.

Changes persist to `menu.json` in the config directory on native builds and localStorage
under `cyrus-menu` in browsers. Installed defaults apply when no local state
exists. Malformed state disables edits without overwriting it; failed saves
leave the previous runtime values intact. The install stays read-only.
Saved Sound preferences apply to effects and CD music on native and browser
builds, and to native speech. The book menu plays its installed CD track. Cinematics consume the subtitle preference; MOVIE INTERLACE does not change the picture, as in the installed release.

Movies browses the initially unlocked entries and installed previews. Native
playback reads the configured movie file, the CD edition's `CDROM/` file, or GOG `game.gog` beside the install
through a bounded sequential reader; the native virtual-display runner mounts the CD image read-only. It decodes video and the first embedded audio
stream, uses the installed subtitle definitions and the REDSEL font with its shadow ([preservation#110](https://github.com/michidk/redguard-preservation/pull/110)), and applies the
saved subtitle preference. A key press advances to the next installed
skip point, or finishes after the last one. Native playback decodes toward every skip point in the background, so a skip does not wait for the frames before it. Playback returns to the same menu
selection. Native playback does not write movie data to `cache/`. Browser movie caches exported before the REDSEL subtitle font need re-export.
Browser playback reads the selected cinematic's compressed original ranges on
demand. The shared codec decodes indexed frames and first-track PCM together;
Web Audio plays bounded PCM blocks using its sample clock. Playback starts with
the first frame and audio data, without complete media downloads. The same skip,
subtitle and menu-return rules apply. Forward skips decode preceding
delta frames. Closing playback cancels further reads and releases queued audio.
Original-file hosts must support byte ranges. The worker also prepares CD WAV
tracks and installed world assignments for music. A key press or pointer release
activates browser audio. Runtime exceptions and graphics context loss produce a
visible error above the game.

MCP `state.menu.movie` reports loading, filename, frame, and total frames. The
installed `force_movies` setting exposes all cinematic entries. Playing a
movie unlocks its entry, saves keep the unlock flags and New Game clears them
(preservation `docs/engine/movies.md`). A gameplay script's `QueueMovie` 5 through 10
pauses the world behind the in-game book context, plays that cinematic and resumes
the world (**Verified** natively through the control `queue_movie` command: A_RUINS1.SMK
played to its last frame, then gameplay resumed). A queued movie plays between worlds
the same way, before the next world loads (**Verified** natively: `queue_movie 1` then
`script_load_world 13 0 0` in CAVERNS played SCENE3.SMK first, and MGUILD loaded and became
ready after it ended). Native Quit closes the book and exits. Browser Quit
attempts to close the tab; when the browser refuses, the menu remains usable.
New Game enters the `WORLD.INI` starting world and marker. Load opens the installed page with paginated saved slots and restores the
selected revision through the host session boundary. Save opens the authored
description editor for new and existing slots. Save and Continue remain grayed
without a resumable world. World entry shows the installed
destination artwork and red percentage bar until required assets and dependencies
are ready. **Verified:** original world loading has a gold lower-left percentage
and no right-hand status message. Native and browser presentation use that layout.
The startup title updates its bottom-right red label during menu/HUD preparation,
menu loading and browser sound loading. Title labels describe cyrus loading stages.
Escape returns to the menu after a loading error. Full-game progression and
new-game-to-ending acceptance remain incomplete. Menu export writes `cache/menu/book.menu` and an rgpre-generated
status font, plus the installed effects bank under `cache/sounds/` for browser menu
playback without loading a world. Runtime redraws authored book frames and neighboring-page text during
startup camera entry, submenu turns, and the closing Quit sequence. Navigation waits for
motion to settle; MCP drivers must wait for `state.menu.ready` after each page
change. Timing uses the startup presentation cadence rather than original update
performance. Book/page
motion and navigation feedback play installed effects through the shared sound
path on native and browser builds. **Verified:** the original default book menu has no pointer
hover/click selection. Gamepad movement and buttons follow the installed joystick bindings (see `docs/DIFFERENCES.md`); remaining mouse-bound actions are incomplete. Lighting,
camera-plane clipping remain unsupported. Entering the book from gameplay, or by a fatal death, captures a 256x192 centre-cropped
view that the book shows and slot saves store; a save made from live gameplay (quick save) stores no thumbnail.

With `?scene=...`, the page requests that world's GLB and sidecars from the
selected install service. The service prepares missing worlds through the native
exporter. Map stems and WORLD.INI IDs retain native selection semantics.
The browser bootstrap downloads only the WebAssembly engine after validating the
install URL. Startup/menu and world downloads occur inside the running engine
behind installed artwork. Cache Storage retains the engine and selected-host
assets, revalidating mutable game exports. Original downloads retain digest-based
caching. Browser builds contain application code only and do not link local game
files into their web root.

### Animation data

Re-export worlds to generate `.animations` and `.environment` sidecars beside
each GLB. Native and browser scene loading retain animation groups, model
references, frame geometry, original animation section payloads, and environment
inputs. Re-export for animation schema 2 and source-mapped GLB geometry. Explicit
group playback accepts supplied simulation ticks and updates private model
meshes. Re-export again to retain script payloads and version-2 typed SOUP
program descriptors plus the independent version-4 `.scripts` sidecar with actor RASC origins, installed actor-pool capacity and initialized attribute defaults. Explicit scripted playback accepts a caller-selected default,
executes authored PushAnimation tasks, and applies their mesh frames. End stores
its target for a later eligible stage through the shared `cyrus-soup` core.
Control `state.scripts` reports cache readiness, program and unsupported counts,
and bounded unsupported examples. Loaded scripts do not imply live execution in
the inspection host. Production world activation and host scheduling run through
the native game path; the inspection host does not infer those stages, and
interrupts, synchronization channels and other script operations remain unsupported there. Missing animation models
are listed in the `.animations` asset's `unsupported` map.

### Model lighting

World and player-model exports must include `rgpre_lighting` primitive metadata,
and environment exports must include `model_lighting`. Native world entry regenerates
these files; regenerate older browser exports.
**Verified:** models use the installed ambient/directional RGB, authored face
brightness and solid-color tint through the shared vertex shader. Invalid mesh
metadata is reported with world/mesh context and the unsupported mesh is hidden.
Local lights and complete static-prelighting behavior remain unsupported.

### Sky, fog, and water

Re-export worlds to regenerate `.environment` sidecars. Backtick provides independent
Faithful/Modern buttons for Fog and Sky, which default to Faithful. Water changes only through the
`modern-water` native mod.

**Verified:** Faithful sky uses the installed BSI/COL texture, camera-relative
plane mapping, per-world scrolling speed, and BIOS timer documented by
preservation. The renderer also applies the fixed 24/2048-turn tilt and the
installed sun's camera-facing opacity texture. Full original-game comparison
of those additions is pending. The initial random scroll direction is not
synchronized automatically; MCP `set_sky_scroll` accepts a captured direction
and U/V offsets for comparisons. Modern sky uses
the same scrolling texture on a camera-centered background: translation cannot
cross its surface. Both retain the world's colors and horizon haze.

**Verified:** Faithful fog uses the original tables and installed clipping
range (7/3800 engine units in the shipped configuration). Modern fog defaults to
four times that far distance and fades smoothly over the distant portion of
the view. Backtick's distance control selects Modern Fog; Original resets the distance
and returns Fog to Faithful. Sky is unaffected.

**Verified:** Faithful water follows preservation's vertex selection, waveform,
bias, spatial phase, and BIOS-rate clock. The `modern-water` mod keeps the same selected
vertices and installed texture, with crossing waves, ripples, shore foam and wet sand. Water
reflections belong to Modern Lighting in the base game and need no mod. These are optional artistic effects, not recovered engine behavior. Turning
the mod off restores the original wave at the current clock tick. Terrain placement, base heights, and lighting
retain the existing export limitations.

## The original game

```sh
just retro               # DOSBox-X + Voodoo emulation in dev/docker/retro, VibePod preview "cyrus-retro"
```

The retro runner needs a writable copy of the GOG `app/` directory (the game
writes saves); `dev/scripts/run-retro.sh` makes one under `${CYRUS_DEV_DIR}/retro-run/` and
copies DOSBox-X's `glide2x_emu.ovl` next to `RGFX.EXE` so the 3dfx build
renders through the emulated Voodoo. Sound is off in the container.
For independent original audio captures, `original-audio-capture.sh` repairs missing
`soup386`, `system` and `fonts` files in the writable run copy before launch, using
`prepare-original-definitions.py INSTALLED_REDGUARD RUN_REDGUARD`. Existing
per-run files are preserved. Linked definition destinations are rejected so
recovery cannot write into the install.
The launcher copies the memory-region helper alongside the supplied state reader
and mounts `<output>/config` as `CYRUS_CONFIG_DIR`, retaining local runtime state
with the capture.

`python3 dev/scripts/animation-transition.py ADAPTER KEYS.INI OUTPUT --group GROUP
--effect EFFECT` drives a selected-player quick-sword transition through an
executable observation/capture adapter. Group and effect come from the selected
actor's installed animation definition; the key binding comes from the supplied
`KEYS.INI`. The adapter protocol is documented in the script. It must arm event
and PCM observation before input. The driver waits for ordinary progress,
releases input on observed group entry to prevent held-key retriggering, and
stops at observed group completion or bounded game progress. A wall deadline
limits a stalled observer. Changed player/world identity, missing emission/stop
ordering or incomplete PCM reject the receipt. A sample that finishes before
EndAnimation may instead terminate with an observed mixer-completion query;
clearing its remembered handle alone is insufficient. Starts, remembered
ownership and terminal events match both slot and start generation, and events
retain their original immutable snapshots. The driver drains the completed
transition through the next ordinary frame before finalizing PCM. Every observation is saved
atomically; only `status=captured` admits the complete contract. A group change
without sound-service observations remains rejected. This requires an adapter
that observes the real sound service; group/frame interpolation is insufficient.
Run its failure/continuation controls with
`python3 dev/scripts/tests/test-animation-transition.py`.

`python3 dev/scripts/original-sound-observer.py BINDINGS OUTPUT` records actual
sound-service writes with Linux x86-64 hardware watchpoints. The original test
container needs ptrace permission. Executable-specific bindings remain in ignored
research, verify the loaded executable and relocated instructions, and supply
`pid()`, `bind(pid)` and `capture(hit_indices)` as documented in the runner.
Each capture runs while the emulation thread is stopped. Service events include
the selected animation, frame/game clock, reusable sample slot and mixer start
generation. Missing event batches, sequence gaps, invalid generation identities
and overflow reject the stream. `status.json` records the final result separately
from flushed `events.jsonl`; an armed or interrupted stream is not acceptance.
Use a fresh output directory, request shutdown with its `stop` file, and retain
both files with executable and binding hashes. The runner clears its hardware
watches before detaching, including on failure. Bindings must observe real service
boundaries; they cannot turn group changes or PCM energy into starts or stops.
Run `python3 dev/scripts/tests/test-original-sound-observer.py` for failure controls.
Set `CYRUS_OBSERVER_HARDWARE=1` inside the original test container to also execute
the real stopped-write and detach control.
The disc is mounted from `game.gog` through a `game.cue` copy of `game.ins`: stock DOSBox-X
reads a cue sheet only by its `.cue` extension, and without the disc every movie is skipped.
The default copy keeps `final_version=0`, which makes the original skip the Introduction and start in the first
world; `final_version=1` plays it, with or without the debug-text flags (**Verified**, Linux, 2026-10-18).
`RETRO_PRISTINE=1 just retro` uses the install's own `SYSTEM.INI` and an empty `SAVEGAME`
(under `${CYRUS_DEV_DIR}/retro-pristine/`), so the original starts as a player sees it: title, Introduction,
then the book menu, where Movies plays the cinematics. From the first world, Escape
did not open the menu; the book menu appeared once the opening duel played out. Preservation
`engine/menu.md` says Escape opens the book with `final_version=1` (the install's own value), which
that observation did not show (**Unknown**: it may have been the scripted duel). cyrus follows
preservation: Escape in a world opens the book after its release and gives Save, Continue and Quit
the paused world (**Verified** in the native build: the book opened from the first world and its
Save page showed the 256x192 gameplay thumbnail; `--scene` launches have no book, so use
`--new-game --skip-movies` or the menu). F2 and F3 open the Save and Load pages (same `final_version` gate; their entry camera, from the settled main page, is **Inferred**). F4, F5 and F6 open Display, Sound and Controls on the page's settled pose from preservation `engine/menu.md` (**Verified** as the documented end state; their own transition is not documented and none is played). **Verified** in the native build: each key opens its page on that pose and Escape returns through Options to the main page without leaving a depth shift behind. Quit from a world prepares the `Redguard AutoSave` slot when a gameplay snapshot exists, or removes it while the death override is active (preservation `engine/menu.md`). **Verified** in the native build: F3 opens the Load page, a save made from the open book stores its thumbnail and the Load page previews it, loading it returns to the world, and Quit wrote slot one with a thumbnail before exiting. **Verified** in the native build: a fatal death opens the Last Game dialog when a save exists, choosing Yes restores the saved world with death override and hit inhibition cleared, and controls resume; without a save it opens the death book. The original and browser both reach the inhibited death-book outcome, while retained-save browser readback remains unavailable. **Verified** in the native build: after a pirate kill in START the death book opens, and Quit from it removes the `Redguard AutoSave` slot and exits; Quit from the world book with an unwritable autosave target shows the slot path and OS error, keeps the game running, and the retry after the fault is cleared writes the slot and exits. **Verified** in the native build: a save made in START after a console `load 1,0` and `load 0,0` round trip (ISLAND visited) survives a process restart, and the restored session holds START as current with 36 actors and ISLAND as visited with 976. A save refuses with a contextual error while a dialogue speech export is still pending. **Verified** in the browser build: a save from the paused book persists in IndexedDB, and after a page reload the Load page lists it with its thumbnail and loading restores the world. **Verified** in the browser build: loading a slot whose stored document is malformed shows the decoding error on the book, stays on the Load page and leaves the running world intact.

For bounded retail-entry preparation, use `original-scenario.py --retail-slot SLOT
--name NAME --out OUTPUT.json` with `CYRUS_DEV_DIR` pointing at host storage.
This stages the slot in the private run copy and uses the pristine retail
configuration. **Verified:** the Introduction runs before the initial START
world; its gameplay frame counter remains zero. The driver reads movie readiness
and playback frames through the local reader, skips to the installed
`MENU.INI` Introduction checkpoints with Escape, and observes playback after
release before another press. It admits success only with a selected player,
a settled fade and clock warmup, advancing world frames and advancing game
clock. It does not automatically load
the staged slot during the opening duel. For a subsequent exact-checkpoint
load, call `open_retail_load(game)` after `enter_retail_world(game)`. It holds
F3 until the reader acknowledges the completed Load page and releases the key
even on failure. It validates the installed Load action before sending input;
its timeout reports the last observed menu state. The caller then confirms the
selected staged slot through its stopped restoration-boundary adapter. Booting
a debug world and changing an option afterward does not initialize the retail
menu route. The output records each acknowledged
transition and the final state. `--observe-seconds` bounds each transition;
it does not determine gameplay duration. Missing movie bindings or an
unacknowledged transition fail explicitly. Run
`python3 dev/scripts/tests/test-original-scenario.py` for no-world, decoder readiness,
checkpoint, key-release and failed-input coverage.

For bounded original input recordings, `play_input_block` accepts an `expected`
checkpoint on an event before sending that event's next key. It uses the shared
paired-outcome contract: an opponent-health checkpoint requires observed health
loss from the block's entry and a living player. Missing or unchanged health
rejects and releases held keys before subsequent input. Validate the recording's
effective BIOS and consumed clock evidence separately; passing an original-only
checkpoint does not establish native parity.

For stopped-boundary retail routes, `original-route-input.py` provides
`play_walk_route(session, waypoints, resume=..., turn_window=...)`. Supply an
ordered route derived from the installed world and original observations, with
named Q8 waypoint disks, vertical bounds, gait modifier and per-leg update
budgets. The turn window is a driver policy in the original's 2048-unit yaw
space, not an engine timing constant. Each receipt records the measured endpoint
and the next explicit route index. Its `checkpoint` callback publishes each
completed leg before the next starts, retaining progress if a later leg fails.
Persist that index with its actual checkpoint;
do not infer completed legs from the nearest waypoint. Completion requires the
player inside the horizontal and vertical bounds with control restored. Input
acknowledgement alone never establishes movement or arrival. World changes,
missing acknowledgements and exhausted budgets abort and release held keys.
Run `python3 dev/scripts/tests/test-original-route-input.py` for progression, resume,
heading, vertical-bound and failure controls. Keep route coordinates and retained
original saves under ignored host storage.

Use `original-dialogue.py`'s `select_topic(session, label, action, max_updates)`
for a scripted topic menu. Supply the label and action from the installed
script and RTX text, and a stopped `FrameSession` whose `dialogue_menu` projection
contains the active menu, item labels/actions, highlighted index, select latch
and committed item. The adapter navigates with acknowledged one-update down
pulses, requires the select latch while held, then releases and verifies the
committed label/action after the menu closes. Some installed return actions
rebuild the next menu synchronously in the same update. For those paths pass
`observe_commit`, a stopped-boundary observer of the actual release-commit event
before table reuse. It returns the committed label/action and source frame;
the driver still requires the next consecutive ordinary update. Without that
event, a replaced table rejects instead of inferring success from its contents.
A changed menu/world, exhausted
budget or missed acknowledgement fails and releases held keys. Receipts retain
all transitions, including releases. Input acknowledgement alone cannot pass.
The caller records script/task/private-variable and clock continuation alongside
these receipts; pose and clock equality cannot establish semantic continuation
parity. `python3 dev/scripts/tests/test-original-dialogue.py` exercises the public
adapter against synthetic menu updates, including missing latches, wrong actions
and changed menus. A synchronous menu-replacement regression requires the
observed event and rejects stale-frame or wrong-action events. These tests also
run in `just check`.

The original-runtime image includes Pillow for screenshot-based readiness and
presentation observers. After changing that image, run
`python3 dev/scripts/tests/test-retro-observer-runtime.py` against the rebuilt
`cyrus-retro:dev` image. This exercises Xvfb, an actual scrot PNG and decoded-pixel
match/rejection controls without launching the game or a preview.

## Logs

The game and the viewer write to the console (stderr) and to a daily log file,
each with its own filter in `tracing` syntax. The file is
`<application>.<UTC date>.log` in the log directory (never in the
install), unbuffered and plain text, and the newest seven are kept. It records
the version, platform, command line and install path at startup, state changes,
the fidelity modes, world preparation with timings, control commands at
`debug`, errors, and panics with a backtrace. Attach it to a bug report; it
contains local paths but no game data.

| Option | Environment | Default | Meaning |
| --- | --- | --- | --- |
| `--log <FILTER>` | `RUST_LOG` | `info` | console filter, for example `warn` or `info,cyrus_script=debug` |
| `--log-file <FILTER>` | `CYRUS_LOG_FILE` | `info,cyrus=debug` | file filter; `off` disables the file |
| `--log-dir <DIR>` | `CYRUS_LOG_DIR` | the log directory | directory of the daily files |

Control polling and script steps are never logged, and no per-frame system logs
except once per failure. Expected, high-volume dependency messages (empty-mesh
warnings from the renderer, the importer's per-section progress) are filtered out;
set `RUST_LOG`, for example `RUST_LOG=rgpre=info`, to see them. The browser build
logs to the browser console only.

### Windows renderer comparison reports

For a renderer bug, `dev/scripts/renderer-report.py` binds one short rendered
START run to the selected release executable. It uses the existing startup and
Bevy `AdapterInfo` log, public `state`, `set_fidelity` and
`capture_gameplay_frame` commands. It adds no renderer logging and needs Python
and the downloaded native package, without Docker or a source build. For example,
from a source checkout in PowerShell:

```powershell
py -3 dev/scripts/renderer-report.py --binary C:\cyrus\cyrus.exe --install C:\Games\Redguard --config C:\cyrus-state --output C:\reports\default-modern --backend default
py -3 dev/scripts/renderer-report.py --binary C:\cyrus\cyrus.exe --install C:\Games\Redguard --config C:\cyrus-state --output C:\reports\vulkan-modern --backend vulkan
```

Each command owns and stops one game process. Use a new output directory for
every run and the same executable, install and config directory across comparisons.
The driver starts every fidelity area in Modern for this diagnostic only;
`settings.toml` and the game's Faithful defaults are unchanged. For each backend,
repeat with `--faithful-area textures`, then with `--faithful-area lighting`, each
in a new output directory. Each override changes only that area from the Modern
baseline. The default backend run removes an inherited `WGPU_BACKEND`; the Vulkan
run explicitly sets it. The report records the backend actually selected, which
must be Vulkan when requested. Other inherited `WGPU_*` and Vulkan driver-file
selectors are recorded for comparison.

`report.json` records the executable SHA-256, release/platform/PID, selected
adapter name/type/vendor/device, driver and driver version text, actual backend,
launch command, config location and settings hash. It also retains full control
states before and after the frame, including fidelity choices and camera, and
the frame's own game-clock boundary. `settings.toml`, when present, is copied to
the report directory; the existing daily game logs in `logs/`, process stderr
and stdout in `process.log`, and `frame.png` have hashes in the report. The
driver selects the file log, so adapter capture does not depend on Windows
console attachment.
Missing adapter evidence, a changed executable/settings file, a mismatched
backend or a failed capture leaves `phase: failed` and diagnostic output.
Existing report directories are never overwritten. The config and report must
be outside the read-only install; reports remain local and may contain paths
and game screenshots.

The run stops after observed game-clock progress, normally 0.5 game seconds,
with a whole-run deadline of 180 host seconds including preparation. Use
`--timeout` for a different bounded preparation budget. A slow game clock is
not evidence of a hang. A report records a diagnostic capture, not visual
acceptance. Compare the retained scene, camera, game clock and screenshots;
label which Windows runs show corruption. Software Vulkan success does not
establish affected Windows GPU/DX12 acceptance. That hardware comparison remains
required for #421, including the isolated Textures and Lighting controls.

## Driving the game from an agent

The game listens on `127.0.0.1:7117` (`--control`, `CYRUS_CONTROL_ADDR`, or
`settings.toml`). `crates/cyrus-mcp` wraps it as MCP tools; Claude Code picks
it up from `.mcp.json`, Codex from `.codex/config.toml` (trusted project). Both
start `dev/scripts/mcp.sh`, which runs the built binary and builds it only when
missing, so a busy build queue cannot keep the tools down.

```sh
printf '{"id":1,"cmd":{"type":"state"}}\n' | nc 127.0.0.1 7117
```

## Shared build queue

`just setup` installs [cargo-hauler](https://github.com/ScriptedAlchemy/cargo-hauler)
(Node 22.19 or newer). Its hooks route the cargo commands Claude Code and Codex
run through one daemon, and the build scripts source `dev/scripts/cargo.sh` for
the same. Builds in one workspace queue instead of blocking on Cargo's lock,
identical requests share a run, and long builds continue after the agent's
command returns.

```sh
hauler status            # running, queued and recent tickets
hauler await cc-12       # wait for a ticket; hauler result cc-12 for its output
```

`cargo run` and the game binaries stay direct. Claude Code enables the plugin
for this project only. Codex has no project scope, so its hooks apply in every
project, and Codex runs them only after you trust them once when it asks.
Without cargo-hauler everything falls back to plain cargo.

## VibePod notes

There is no root in a VibePod. Bevy's system headers were unpacked into
`~/.local/sysdeps` and `~/.cargo/config.toml` points `PKG_CONFIG_PATH` there.
Previews: `cyrus-web` (new game in the browser), `cyrus-retro` (original).
A restart clears `~/.local`, which holds the global npm packages. Add a
command schedule set to `@startup` in the VibePod control panel that runs
`dev/scripts/setup-hauler.sh` in this checkout, so it is restored on every start.

### Player input and inspection camera

The built-in inspection camera is driven by the control port's `flycam` command, by `--view` or
`?view=` (which start it enabled), and in the browser build by **Flycam** in the Backtick menu. The
native Backtick menu shows its controls only while it is enabled, since the native fly camera is the
bundled mod. In the book menu it moves the book scene's camera instead. WASD moves it, right mouse looks,
and Space/Shift moves up/down.
Backtick world selections show the installed loading screen while the destination assets load, then recreate the player at marker zero and return to the gameplay camera.
Free flight is also available as the bundled [flycam mod](../mods/README.md), toggled with Insert.
Changing fidelity does not detach the view. Detaching preserves the player
position. Initial placement uses the installed player marker. The ordinary player
update supports bounded sheathed forward, backward and lateral movement; complete installed traversal
and the original follow camera remain unfinished.

Native player input reads `KEYS.INI` and its user overrides. The TCP/MCP `state`
response reports held `player_input` actions and the separate `flycam` position.
Direct browser scene launches load exported keyboard defaults and saved local
Controls overrides. Re-export worlds to include the keyboard defaults. The bounded
walking adapter requires walk mode and admitted ordinary sheathed state; running
and composite actions report unsupported. Headless inspection does not supply
the camera view required for automatic ordinary traversal.

### Explicit SOUP inspection

Native control and MCP `scripts` return paged logical actor state after
`state.scripts` reports `Loaded`. `step_script` takes the returned actor
`generation`, `index`, and stage `main`, `interrupt`, or `tasks`. Actor IDs
expire when a world is replaced, including a reload of the same cache handle.

**Verified:** the portable core supports expressions, control flow, actor return
state and shared task slots through explicit hosts. Installed programs and
initial instance locals are retained independently of rendered meshes. The
inspection host supports self `GetMyAttr`, `SetGlobalFlag`, `ResetGlobalFlag`
and `TestGlobalFlag`; unsupported services produce a
sticky contextual failure. These explicit inspection commands are separate from
ordinary gameplay scheduling and the production Save/Load pages; they do not
establish full-game progression or fidelity acceptance.

### Explicit shared script animation

Native control/MCP `scripts` returns logical actor IDs and world generations.
Use `bind_script_animation` with that generation, index, and an established
`default_group` to prepare actor animation. An optional exact scene `node` name
binds its visible pose and animation sound source. Without a node, preparation
supports logical inspection and returns sound intents in `captured_sounds` without playback.

`step_script` accepts separate `animation`, `native_hook`, `ordinary_main`, `entry`, `tasks`, `main`, and
`interrupt` stages. Supply `nominal_ticks` whenever any actor has animation bound, including
zero. The `tasks` and `ordinary_main` stages additionally need `frame_scale` with eight fractional
bits. These are explicit original timing inputs, not milliseconds or frame counts.
The shared host can combine animation tasks, waits, attributes, and flags.
These commands do not infer actor eligibility or start automatic gameplay.

For explicit SOUP spatial inspection, use `step_script` with `prepare_spatial`
once per world generation, then `families` to compose attached poses. Use
`snapshot` at an established actor-update boundary, `axis_locks` after script and
movement stages, and `transform` to refresh an unattached actor matrix. Executable stages then require both `frame_scale` and
`nominal_ticks`. Spatial state appears in `scripts`; bound scene nodes consume it
without advancing scripts. PlayerDistance uses runtime `neversaydie` state unless `distance_override` is supplied
and uses `fallback_position` only when no selected player pose exists. These
inspection inputs do not establish production scheduling or gameplay readiness.

### Cheats and console

Native TCP/MCP `cheat {name, value?}` toggles a named state or assigns a raw
unsigned integer. Use `oracle` to inspect values and support status and
`savecheats` to write the install's own `REDGUARD.CHT`, which the launcher and the original
game share. Startup reads that file, or empty state when it is missing. Malformed files remain
errors without being overwritten. Nothing else is written into the install.

F12 opens the console in a world; F12 or Escape closes it. Gameplay also accepts
a cheat name followed by Enter. TCP/MCP `console {open?, line?}` uses the same
command dispatcher and reports retained output through `state.console`.
`commands` lists the original non-cheat commands and aliases, marking unavailable handlers; `oracle` lists cheats.
Assignments use `name = value`, with decimal, negative decimal, hexadecimal,
percent-prefixed or packed four-byte values. **Verified:** the original percent
syntax returns zero; quoted input packs the first four following bytes after
lowercasing. Decimal and hexadecimal conversion consume the numeric prefix and
wrap at 32 bits. Assignments can also read a named SOUP flag's current value.
Unknown names report a diagnostic and use one; unavailable or stale world
metadata blocks symbolic assignments. Short quoted input remains unsupported.

Console preferences load from native `REDGUARD.CPF` in the config directory or browser
localStorage `cyrus-console`, with the read-only installed CPF as fallback when
local state is absent. `console save` persists preferences; `console write`
writes native `CONSOLE.LOG` in the config directory or downloads it in the browser.
`console show` reports preferences and load errors. Malformed CPF blocks preference
edits and saving. **Verified:** the original loader clamps hex line counts below
one and does not enable shadows from a saved nonzero shadow value.

`console font`, `shadow`, `paper` and `col0` through `col3` change appearance;
`col3` requires paper off and the current world palette. `console hex,number`
and `console limit,number` retain diagnostic preferences; raw memory dumps and
on-screen diagnostic logging remain unsupported. The font selector uses the
installed GUI font's original linked copies. `show world` reports supported
environment settings. `fxskyscale`, `fxskylevel`, `fxwaveamp`, `fxwavespeed` and
`fxwavefreq` accept signed numbers or live flag names and retain edits for the
session, including world revisits. `get` and `set` report no matching console
variables, as the original Glide variable table is empty. `getflag pattern` reads live SOUP values/types/latches;
`setflag pattern,value[,status]` assigns values and optionally marks their latch.
Status zero remains unsupported because its original metadata XOR changes the
flag type; rejection leaves every flag unchanged. `load world[,marker][,angle]` requests a world
load through the same path as the script `LoadWorld` native: the world must be a WORLD.INI entry from 0
through 99, the marker supplies the start position and the angle (masked to 0 through 2047) the heading,
and omitted values are zero. The request waits while the console is open: a later `load` replaces it,
closing with F12 applies it and Escape discards it (**Verified** in the original's key and world loops,
preservation `engine/console.md`; a command run through the control port with the console closed applies at
once). It accepts numeric literals only, not symbols; a missing marker reports a
placement error and keeps the player where it was. `item add,id` gives the selected player one item through
the session inventory, the same acquisition path as the `AddItem` native (**Inferred** from the console reference;
the original handler was not compared). The other `item` operations (`player`, `show`, `sub`, `drop`) report
that they are unsupported. `getmapmarker number` moves the selected player to the loaded map's marker of that
number and keeps its heading (**Verified** from preservation `engine/console.md`; not compared in the original);
a marker beyond the map's table or without its presence byte reports an error and moves nothing. The built-in
table used when no map table is loaded reports unavailable. `setmarker number` saves the selected player's
position and orientation and the published camera pose under the current world and number in a marker file in
cyrus's local state, and `getmarker number` moves the player to the first saved marker of that world and number,
position, orientation and camera pose (**Verified** from preservation `engine/console.md`). The camera values are
written at the command boundary; the next ordinary camera update retains its normal ownership. The file
never lives in the install: the native game keeps it as `REDGUARD.MRK` in its local state directory, the browser
keeps it in local storage under `cyrus-markers`, and a host without marker storage reports `setmarker` and
`getmarker` unavailable. `delay [number]` makes every main-loop pass wait that many milliseconds in the native
game (**Verified** from preservation `engine/console.md`); none, zero or a non-number clears it, a negative number
is refused, and the browser reports it unavailable because its wait would block the page.
Other catalog entries report unavailable owners.

Browser `savecheats` persists to localStorage `cyrus-cheats`. Backtick Cheat files
imports and exports CHT using the shared codec. A valid explicit import can
recover malformed local state; failed imports and saves retain existing state.

**Verified:** `neversaydie` supplies the documented distance override during
automatic world updates and explicit script steps, unless `distance_override`
is supplied by the caller. `goldfinger` holds the selected player's burning torch at a full
counter: with any nonzero state, on the update that runs the torch burn (every eighth world-loop
frame, outside the dousing state) the counter becomes exactly 100 and neither the water branches
nor the countdown run; a zero counter stays zero. `drno` skips the ordinary main stage, including its
response timers, for every actor except the selected player and the camera actor (**Inferred**: the original's
early return is **Verified**; that its skipped part is this stage is inferred from the task-system test beside it
and the matching timer bookkeeping). It acts only where the caller supplies the cheat state: the automatic
update and the control port do, direct stage calls without it do not. `magiccarpet` (the value exactly 1, not any
nonzero value) makes the selected player's ground-support probe clear its falling byte and end. `task` and `animation` are the
live replacements for the `SYSTEM.INI` `task_system` and `animation_system` switches the startup restore
already seeds: each is on only for the value exactly 1, and the ordinary update carries the state into the world,
so the existing gates respond to a console toggle (with `task` off the ordinary main stage and the hook gates
run no scripts; with `animation` off the animation requests, advancement and the timing checks that read the
switch stop). `moonraker` (any nonzero value) takes the selected player out of the late collision stage's forward obstacle probes and actor overlap pass; other actors still collide. (The original also keeps the overlap-enable bit of the player's control record in step with the slot; cyrus gates the stage itself.) While `animation` is exactly zero the selected player's body is not drawn; other values leave it
drawn. The `animation` value 2 runs the animation system (requests, advancement, timing) but skips the movement
natives' wait for their requested group, which only the value 1 keeps, as the original's checks split. `yeahbaby`
integrates its ground bypass and debug navigation handler. The bypass is on for a nonzero state or in developer mode (`[debug] final_version=0`,
where missing key state leaves it inactive): while Page Up or Page Down is held, or the Home toggle (flipped once
per Home press while it is on, and kept while it is off) is set, the selected player's probe clears the living
state, the sliding, queued-motion and falling bytes and the motion classification and ends before any support
query; unknown key state refuses the update. In the same state the selected player's handler moves the actor by
16 map units for each of Page Up (up) and Page Down (down) held once per update, so both held cancel; Insert held suspends the camera's
movement limiting (bit 0 of the selected camera record's flags, set on the first held update and restored on release
or when the handler turns off, on the record selected then) and moves the actor forward by the frame scale times
128 Q8 each update. With the camera session absent, Insert refuses the update. The catalog reports
`yeahbaby` as a connected `ground_bypass` effect; the control port's Page Up and Page Down presses reach the handler and move the player 16 units per update (**Verified** in a native run). Installed START tests drive
these keys and cheat states through ordinary Bevy app updates; they do not establish host parity. The keys are
sampled from the keyboard once per frame, under the same input locks as the quick keys (console, logbook and
loading read them as released), and read by that frame's ordinary update; a Home press in a frame where the
ordinary update does not run is not retained. Other gameplay
effects report unsupported.
**Unknown:** the original gameplay effect of `oddjob`; its raw state still
supports toggling, assignment and persistence. These commands do not enable
unsupported gameplay systems.

## Runtime inspection and acceptance

These procedures target developers comparing specific behaviors against the original. Use the [playing guide](PLAYING.md) for normal gameplay.

`dev/scripts/start-duel.py --port 7117` drives a running native cyrus (launched with `--skip-startup`
and no `--scene`) through the START pirate duel with installed keys only and exits 0 once both
pirates are defeated; the story then loads the next world by itself.

Compare movement and collision against the original at an equal update rate. Both builds step by the
frame scale the clock measures (the original shows 16 to 23 frames a second in its overlay; the dev
container renders about 6, which the clock clamps at `min_frame_rate`), and contact sequences depend on it:
on the HIDEINT boat walk the original itself ended in two different places in two runs, and cyrus
reproduced the second at frame scale 192. Run cyrus on a scratch copy of the install (under
`/home/vibepod/workspaces`, so Docker can mount it) whose `SYSTEM.INI` sets `min_frame_rate=16`: the clock then
steps at 192 even when the host is slower, and game time runs slower than wall time.

`dev/scripts/world-sweep.py --port 7117 --seconds 60 START ISLAND DRINT` loads each named world
through the same port, lets its scripts run and prints every actor whose script failed (exit 1 if
any); `--flag CATACOMB:scene2=1` first sets a global flag through the console to start the story
scene that polls it; add `--expect-transition` when that scene ends in a world change (the usual
outcome), and the sweep follows it into the destination world and inspects that world instead of
reporting the replacement as a failure. Run native cyrus with a real-time audio sink: ALSA's `null` device drains faster than real time, which
shortens every voiced line (**Verified:** the START story from the last kill to the world change took
30 game seconds with it and 43 with a paced sink, the original's 41 to 45). In the dev container,
prefix the command with `paced-audio.sh`, which starts a PulseAudio null sink behind ALSA's default device.
The sink uses signed 16-bit stereo at 48000 Hz, matching the monitor calibration signal.
An unspecified sink rate can select 44100 Hz and resample a 48000 Hz calibration twice,
so an unchanged player volume does not establish unity gain.

For native book PCM acquisition, recover the runtime with
`dev/scripts/ensure-book-audio-runtime.sh IMAGE /absolute/path/to/local-image.tar`.
It restores the supplied archive or builds `Dockerfile.sound-acceptance`, checks software
Vulkan and the PulseAudio ALSA plugin together, and seals a newly built image only after
that check passes. Mount the current `paced-audio.sh` when reusing an older image.
Use the same live sink for calibration and the acknowledged public transition; retain
its sink/player settings and reference hashes. A paced recording alone does not admit
waveform continuity or calibrated production gain. The transition recorder retains its
monotonic PCM/input epoch in `result.json` so separately sampled game clocks can be
bound to that recording without reconstructing wall time.

`paired-book-audio.py` records a known unity signal and a public transition in one
monitor WAV while an independent clock observer runs. Use a private paced runtime
and a host-mounted evidence/config directory:

```sh
python3 paired-book-audio.py --producer dosbox-x \
  --clock-command 'python3 /evidence/clock-observer.py' \
  --ready-command 'python3 /evidence/check-ready.py' \
  capture /evidence/paired -- python3 /evidence/transition.py
```

The readiness command observes the settled source page. The clock command emits
JSON lines with monotonic `before`/`after` read bounds and `game_seconds`.
The transition command uses the recorder's epoch and emits the ordinary `sent`,
`acknowledged`, `from` and `to` event. It owns its bounded audio tail. The clock
observer is terminated when that driver finishes, so a longer observer timeout
cannot add unrelated repeated cues to the transition window.

Calibration temporarily mutes exactly one named game producer while the known
signal plays. The original unmuted player settings are restored and compared
before public input, including after calibration failure. Other producers are
untouched. This prevents a quiet producer's constant sample offset from corrupting
strict unity; it does not change the transition's production volume. Recording
ownership is protected by a per-output lock.

Run `check-paired-book-audio.py RECORDING REPORT --reference EFFECT.wav` for each
installed cue. Its phase windows come from recorded events, with the existing
recorder pacing allowance retained as PCM/wall epoch uncertainty. It requires
strict stereo unity, unchanged player settings, cue continuity, and observed
clock samples bracketing that uncertainty. Shared epoch error is retained when
bounding cue cadence; host time is never interpolated into game time.

For different recording sample rates, play the retained source recording through
the target sink with `paced-monitor-check.py --reference SOURCE.wav`. Then run
`book-audio-transfer.py CAPTURE SOURCE.wav REPORT --reference EFFECT.wav` for each
cue. It requires admitted explicit-unity playback of that source hash and cue
continuity at both boundaries, and reports the measured transfer ratio per cue.
It does not assume a generic resampler response or authorize changing production
gain to compensate for a frequency-dependent recording path.


`dev/scripts/world-pursuit.py --port 7117 DRINT EXTPALAC` exercises combat actors' lost-sight routing:
it places the selected player (`place_player`) next to the nearest living combat actor, then holds it
far away, and prints failed actors, a world-level script error and how many actors reached
lost-sight timing and routed pursuit (exit 1 on a failure). The `teleport` command moves only the
render transform, so it cannot be used for this. Run one world per process.

`dev/scripts/native-audit.py --scripts game-config/cache` lists the natives that the exported
installed scripts call and that no Rust source mentions (exit 1 if any): a forgotten handler shows
up there, though a mention does not prove the handler works.

`--matrix` prints structural source pointers. `--behavior-matrix` prints the reviewed behavior
scope, owning issue, public caller, inspected test assertions, evidence references and remaining
limits for each called native. The reviewed snapshot lives in
`dev/scripts/native-behavior.json`, with its source revision and review method. Unreviewed entries
are `unaudited`, not `missing`. `partial` means some behavior exists but the stated scope still
has implementation or acceptance gaps; `missing` requires an explicit review finding. `done`
requires recorded original/native/browser acceptance for that scope. References are reviewed
evidence, not automatically verified by the tool. A test name or source mention never promotes
a status. Use `--behavior PATH` for a separately reviewed catalogue. Check the reporting contract
without Cargo with `python3 dev/scripts/tests/test-native-audit.py`.

In the browser build, `?capture=1` publishes `window.__cyrusCapture`; setting
`window.__cyrusInspectScripts = true` adds the first 64 script actors (the `scripts` command's
data). `dev/scripts/start-duel-web.js` evaluated in the page plays the same duel with DOM key
events (a software-rendered tab runs at about 2 frames per second, so its key holds are long).

`dev/scripts/original-duel.py` plays the same duel in the original under DOSBox-X with the same bot
policy (xdotool keys; positions, yaw and health read from the emulator's memory by a reader kept
under `${CYRUS_DEV_DIR}/tools/`, because it holds executable addresses). The
container is started with `--cap-add SYS_PTRACE`, and the run copy's `maps` link is replaced by a
real directory: the game saves `MAPS\\<world>.TSG` when it leaves a world and hangs if the
emulator cannot create that file. `dev/scripts/compare-duel.py ORIGINAL.log NATIVE.log` compares
the two logs: pirate health falls in whole 10-point hits, both pirates are defeated, the story
reaches the next world, the player arrives at the same place and heading, and the delay after the
last kill agrees within a factor of two. **Verified** (runs PASS): both place the player at
(38112, -278, 36352) facing 256 in world 1 (a later run's arrival sample, taken while the player was
already turning, differed by 127 units and 45 heading units). Pacing is compared in each engine's
own game seconds (the original: frames over its measured frame rate; cyrus: `state.clock`), and
that is not frame-rate independent: the guards' and pirates' attack cadence is counted per update
in both engines. With cyrus at 3 to 7 frames per second here and the original at 8 to 13, a
catacomb guard (`original-idle.py --world 2`) lands a 10-point hit every 0.65 to 0.94 game seconds
in the original and every 1.0 to 1.7 in cyrus, but every 12 engine frames in the original against
10 in cyrus, so the two agree per update. The story after the duel took 41 to 45 game seconds in
the original and 28 to 36 in cyrus; its cause is not found. Animation groups seen at the samples
overlap (death groups 122 and 124, attack groups 102 to 104 in both); frame-synchronised replay,
camera and audio are not compared.

`dev/scripts/original-idle.py --world N` starts the original in world N with no input and logs the
player's health and the nearby combat actors; the same world run natively (`load_scene`) shows
whether the idle player dies in both. In the catacomb (world 2) both die to the same two guards.

For a bounded original rope contact probe, use a prepared writable run directory
with its shared assets linked as described above:

```sh
docker build -f dev/docker/retro/Dockerfile.contact \
    -t cyrus-retro-contact:dev dev/docker/retro
bash dev/scripts/original-rope-contact.sh RUN READER.py PLACE.py OUTPUT
```

The launcher holds the host live-run lock for one run, mounts the host config
and local diagnostics, restores `WORLD.INI` and `SYSTEM.INI` afterwards and stops its own
container on success or failure. It rejects the canonical install as a writable
run. It uses `cyrus-retro-contact:dev`, which runs the same guest configuration on
Xvfb without the interactive preview services. Build it with the command above;
`CYRUS_RETRO_IMAGE` can select an existing compatible image. `CYRUS_RETRO_INSTALL_ROOT` can select the host-mounted GOG extraction root. The launcher resolves this root, stages its driver under the output directory and uses explicit bind mounts so a missing source fails instead of becoming a directory. The launcher passes
`-set "dosbox hostkey=ctrlalt"` to set DOSBox-X’s host modifier to Ctrl+Alt, leaving
F12 for the guest console.
The contact image includes the full Python standard library. Its build checks
that `ctypes` can resolve the process-tracing entry point used by atomic boundary
readers; an image with only `python3-minimal` cannot run those readers.
Original audio capture uses `hostkey=altshift`, including with older runtime
images. Use Shift+Alt+W for its recorder. Starting the chord with Ctrl can
activate a nearby door through the guest action binding. Place any local
`hostkey` override in `[dosbox]`, not `[sdl]`.

The contact launcher requires a prepared run with `[debug] final_version=0` and
rejects other or missing values before runtime recovery or live-lock admission.
Final-version runs enter the book instead of the direct world; use the original
startup capture driver for that path. This check never changes the run setting.

The reader and placement adapter are local diagnostics kept outside tracked
files. The reader follows the `original-state.py` JSON contract; the placement
adapter runs as `python3 /tmp/place.py`, with that reader at `/tmp/state.py`.
Neither adapter may modify installed assets. The launcher reads installed text-suppression settings from
`SYSTEM.INI` and applies them in the writable run to avoid inherited developer
diagnostics while preserving direct-world admission and other run settings;
`CYRUS_RETRO_SYSTEM_INI` can select an explicit baseline file.

Executable-specific readers can use `dev/scripts/original-memory-region.py` to
locate their guest region from a local signature and its offset. Supply readable
anonymous process mapping ranges and the required region size. The helper accounts
for a region beginning inside a coalesced mapping, scans in bounded chunks,
and rejects absent, ambiguous
or truncated-region candidates. Keep signatures and executable bindings in the
local reader. Run its controls with `python3 dev/scripts/tests/test-original-memory-region.py`.

For script-local observations, `dev/scripts/original_script_locals.py` reads
an instance from the live variable pool using its bound byte offset and the
installed script's authored variable count. Supply that count from installed
metadata, not from restored native values or the contents of the live allocation.
Missing metadata or incomplete reads reject observation; only an authored zero
count establishes empty locals. The original reader installer includes this helper.
Run its controls with `python3 dev/scripts/tests/test-original-script-locals.py`.

The fight console driver resolves F12 through the live X display and sends its
physical keycode. A named xdotool F12 can synthesize Alt on the rig keymap and
select the nonmodal overlay. The toggle is released on mode acknowledgement,
without waiting for gameplay frames inside the paused editor. The reader also
supplies `console_editor.text`, the current editable text without prompt or
terminal placeholder. The driver checks every typed prefix before continuing;
a missing binding or dropped character stops before Return is sent. After
submission it waits for an editable prompt, so a long report cannot swallow the
close request. Its controls
run with `python3 dev/scripts/tests/test-original-console.py` and in `just check`.

Original runtime preparation links the run's `game.gog` to the canonical shared
disc. Both the host runner and the container read the same bytes; an empty
Docker-created mountpoint is replaced, while nonempty private media is preserved
and reported as a conflict. Native asset discovery follows shared file and
directory links while retaining their install-relative asset names.

Container combat probes use `original_scenario.install_original_combat_driver(name)`
to copy the shared combat API and its stopped-boundary dependencies. Set the
probe's `PYTHONPATH` to the returned container directory and use
`import original_fight`. The hyphenated `original-fight.py` entry point is a
command shim, so loading it as a library does not expose the combat API.
The bundle contains no game data or executable-specific reader bindings.

The fight reader exposes `hidden` and `death_selector` for the opponent.
`original-fight.py` reports combat entry from lifecycle selector 6, as documented
in preservation's combat-entry rules. An allocated combat structure does not
prove entry. Attack measurements also require restored player control and armed
idle; combat entry alone does not finish the separate entrance sequence. `record_combat_tap` accepts a stopped-frame session, records every
held and released update with positions and health, and releases input even
when a frame gap or world change rejects the measurement. Health loss is the
observation-window total, not a count of individual strikes. A fresh `ControlLeft`
measurement also requires an observed admitted action (`-1`, `0` or `1`) and pending move
`-1` (`fresh_attack_ready`); defence cleanup can show armed idle while a retained
move still prevents a fresh attack. Existing-combo input follows separate latch
rules and must not be classified as a fresh tap.

Pass `capture_range=True` to retain per-update body-origin L1/3D range, height,
heading error and separate signed XYZ displacements for both actors. The first
boundary has no displacement observation. Missing pose/heading bindings reject
instead of fabricating zero motion. A constant pair distance can hide both
actors moving; a growing distance alone cannot establish a player retreat.
These diagnostics do not replace the engine's model-point contact query.
For zero-sphere/zero-candidate-radius contact, pass `query_motion` with the
current motion's `col_sphere_size` as `current_col_sphere_size`, and the
installed retained attack slot's first-motion
`min_range`/`max_range`. The reader must bind `query_spatial` attachment status,
link validity and the selected coordinate triple. `QueryPosition` selects attached,
then valid linked, then local position according to preservation's effective-position
rules. The tape retains `query_ranges` separately from body geometry, with the
mixed-precision 3D query distance and strict range-only result. Missing bindings
or other contact branches reject the observation. Range passing does not prove
orientation, elevation, defence admission or damage; a contact-tested mark alone
also does not prove those outcomes.

The result records the input key and release boundary, and control or opponent
reveal/combat admission loss during a tap rejects it and releases the key.

For early retail acquisition, `original-frame-session.py` exposes
`acquire_entry(boundary, counter, target_start, emit=...)`. Attach while the
loader counter is still zero, before polling for a settled world. It retains
repeated loader-zero writes, then requires consecutive ordinary-start counters
and leaves the original stopped at the requested start. The caller supplies
verified executable bindings and retains raw RNG/timing observations with
`emit`. Ordinary-start counters are not completed-update counts. Counter
alignment alone does not admit equal acquisition history or timing; compare
those observations before selecting the retail save slot.

`RandomWriteHistory` in the same adapter verifies every observed write against
the published shared-generator transition. Initialize it from the stopped
state and call `observe(state, phase, context)` from a bound write observer.
The emitted records contain a local draw ordinal, prior/new state, named
acquisition phase and copied measured timer context. Ordinals count observed
writes since attachment, not lifetime draws. Missing writes, duplicate writes
and resets reject the history. The helper never seeds the generator or derives
a draw count from unequal endpoints. Observe loading and book/reload phases as
well as ordinary updates; an ordinary counter alone does not bound their draws.

For a fixed-count retail shortcut acquisition, use `acquire_shortcut_entry`
with the requested completed-update count, make/break callback and stopped book
acknowledgement callback. The original samples shortcuts near the end of an
update and consumes the request near the next update's start, as documented in
preservation's `engine/menu.md`. The helper requests the shortcut before the
last desired body, then requires the book counter to be exactly one greater.
Requesting at the following ordinary start permits an extra body. Late book
entry rejects, and every exit releases the shortcut. Callers still validate
the installed page and shared-state/timing history; this counter check alone
does not admit a matched entry.

`original_acquisition.OriginalAcquisition(tape, original_executable, stable_save,
verified_native_artifact)` binds the original acquisition tape to the existing
source-verified artifact launcher. The JSON tape has `version: 1`, `original`
with executable/save SHA256 values, `entry` with the observed retail Introduction
route, scene, world and marker, and an observed `initial_random_state` before
loading. `loading`, each `updates` row and `reload` carry `writes` from
`RandomWriteHistory` and the observed endpoint `random_state`. Each write's
counter must match its loading/body/reload phase. `loading_artwork` retains the
installed frame count, observed selected frame and the loading draw ordinal,
or a null draw for a single-frame archive.

Each pre-load body also requires its consumed `frame_scale` and
`bios_observation`: the absolute `update`, matching `consumed_frame_scale`,
observed `bios_ticks`, publication sample and the recorder's `bios_measurement`
witness. The shared `next_bios_input` validator rejects missing measurements,
reduced/clamped remainder additions and unequal dual timer reads. RNG-write
movement scales must agree with the same body's measured scale. `book` records
completed bodies, the acknowledged following-start counter and unchanged RNG;
`reload` records the restored world and RNG. Missing history never becomes a
zero interval or an estimated draw.

`replay_inputs()` returns copied `frame_scales`, effective `bios_ticks`, expected
natural `random_states` at loading/body endpoints, entry provenance and loading
artwork evidence, bound to the verified native receipt. The native adapter must
observe those states while consuming the tape; this API supplies no RNG mutation.
Before combat, `admit_native(native_session)` uses the existing launcher's
`check_session` and the native acquisition/execution evidence hooks. It requires
absolute update zero, an explicitly observed matching `entry` projection,
all loading/body RNG endpoints, matching requested BIOS/scales and consistent
measured consumed-clock boundaries. The native `entry` projection uses the same
route, scene, world and marker keys; missing provenance rejects instead of being
copied from the original expectation. A failed re-admission clears prior success.
The accepted proof is retained for serial original/native runs.
`AcquiredFrameSession` requires this admitted history and checks restored world/RNG
before exposing original input, advance or world-transition controls. Its `acquisition_evidence()` integrates
with the paired driver's existing evidence hook. Executable, unchanged save,
tape bytes and native identity are rechecked before controls. This is an
acquisition prerequisite; full semantic admission and outcome checks still apply.
Raw tapes and executable bindings remain under ignored local research storage.

For instruction-bound defence attribution, `Watchpoint.observe_write` can reserve
spare slots for a local observer while `FrameSession` keeps consecutive ordinary
boundaries. Observation stops invoke callbacks while paused; they do not become
completed frames. Callbacks can bind a follow-up result write and must disarm
transient storage with `stop_observing_write` once it completes. All observations
share the caller's deadline and a bounded per-update stop budget. Unknown stops
and callback errors reject the run, leaving the process stopped for key release.
Guest bindings and call-frame/actor identity validation stay in local tooling.

`combat_elevation_sample` evaluates the installed first-motion elevation against
both actors' observed local bounds records. It retains the bounds-query points,
vertical difference and required band, using signed wrapping arithmetic and
halves truncated toward zero. Missing extents reject the observation; attached
query positions and origin-height differences cannot substitute for these bounds.
This reports the elevation inputs at a stopped state, independently of whether
contact execution reached that gate. Passing it does not establish a hit.

`attack_admission_sample` reports the ordered action, forward-playback, intent
and collision-window state gates. It uses the observed signed command cursor and
the installed current motion's collision timing, including the extended window;
the displayed animation frame does not substitute for that cursor. The fight
view retains each actor's current move-table selector separately from pending
move indices, so a queued combo does not select the wrong motion's metadata.
Missing bindings stop the projection as unobserved. Passing processing admission
alone establishes neither contact nor health loss.

`defence_admission_sample` reports active action, matching pending defence,
current-motion command window and counter intent in service order. A missing
binding remains unobserved; later gates are not reached. Passing those state
checks leaves contact unobserved until a separate contact witness exists.

`defence_response_evidence` requires the bound successful hit-defence reverse
write and the same call's success-result write. It validates intent consumption,
defender parity toggle and retained reverse playback. Its individual gate labels
mean passed by the executed branch, not measured numeric helper returns. An
ordinary reverse-byte change, contact mark or health sample cannot substitute
for those bound sites. The helper supports the zero-radius range path; other
contact paths require their own explicit observation support.

The ordinary `actors` list is view-centered, not a world registry. Cinematic
camera movement can exclude a living opponent. A reader may supply independent
`observed_actors` bound to a retained actor identity; the fight projection keeps
that actor's health and lifecycle while reporting `rlisted=false`. The reader
must reject allocation/identity changes instead of returning stale observations.
Tap recording requires `rlisted=true`; an off-list observation does not establish
that the opponent is receiving ordinary updates.

For contact diagnosis, the local reader can expose `combat_state` and the signed
animation `command_frame`. The fight view retains both actors' combat observations
and command cursors; an animation group alone does not prove collision admission,
defence or damage. Record combat intent/contact flags, playback direction, action,
motion, defence selector, strength/armor and weapon-admission fields when bound.
Each stopped-frame tap also reports `events` at consecutive update boundaries:
Reversal start/end events retain the observed cursor and group when both
reverse bindings are present. They do not prove a successful defence branch or
a hit; instruction-bound defence evidence and health changes remain separate.

intent clearing, newly tested contact, defence start and health changes for both
actors. Each intent/contact event includes the observed command cursor and group.
Missing combat bindings remain unobserved. A contact-tested mark does not prove
a hit, and simultaneous health loss and intent clearing do not establish cause.
Use the retained samples to inspect range, facing and the opposing attack.
`combat_geometry` reports body-origin distance, height and estimated yaw error;
it does not replace the original's model-point contact query.
`align_combat_facing` uses ordinary turning until the observed bearing is reached
or crossed, then returns the actual armed-idle boundary. It recomputes after busy
animations, so a defence-arc threshold or stale pre-animation pose cannot silently
become the attack start. The caller still verifies range/contact and health.
`wait_for_combat_recovery` waits for player armed idle and an observed opponent
action of -1 with defence intent clear. It refuses missing combat bindings.
This probe policy avoids starting into an already active opponent attack; it
neither asserts invulnerability nor guarantees that a subsequent attack hits.
An incoming hit can clear attack intent before the collision window while the
attack animation continues, so retain the flags and cursor through the window.

The reader must report top-level `console_mode` as `closed`, `overlay` or
`interactive`, derived from active console state and its modal/nonmodal mode.
The public driver requires `interactive` as well as a paused world clock;
admission retries balanced F12 presses up to 32 times within its timeout when
a press is ignored or a report replaces the request with an overlay. A pending
interactive request is observed without toggling it. No gameplay text is sent
until interactive admission is verified. It focuses DOSBox,
checks that console entry paused world updates before sending commands, grants
and draws the sword through console/input, then invokes placement. Escape closes
each command entry. Underscores in object and attribute names use a held Shift
with the minus key through the polling interval; they are not literal xdotool
key names. Shift is released even when character entry fails. The JSONL record
includes selected-player state and world clock through walking, attack and continuation. A sheathed, falling or
nonordinary living state fails before movement. Held inputs are released on
failure, and stalled world progress has a wall-clock cutoff. Capture mixer audio
separately to assess clank: a successful exit alone does not prove contact,
attachment or sound equivalence. Match placement, heading and observed game-time
input duration in the native comparison. Run the driver and launcher controls
with `python3 dev/scripts/tests/test-original-rope-contact.py`.

`dev/scripts/new-game-compare.py` loads START, waits for the idle player to die, chooses NEW in the
death book (INTRO.SMK plays first and is skipped with Enter; the install's parent must hold the CD
image) and compares the script globals, HUD and inventory with the first start. Measured: inventory,
compass, power-ups and flags are identical; only timing-driven values differ (frame counters, health
mid-fight, the retained death position, the script choice highlight).

## Native startup capture

Attach `python3 dev/scripts/native-startup-capture.py <control-port>
<host-timeline.json> --expect movie` to a native production launch. Choose
`--expect menu --host-screenshot-dir <host-mount>` for a book-menu launch or
`--expect world` for world entry. Book-menu acceptance requires Pillow in the
observer Python environment and the host directory mounted at the game
process's `--screenshot-dir`. It waits for a newly named completed PNG and
rejects an entirely black book image, even when control reports the menu ready.
Run the game with a host-mounted `CYRUS_CONFIG_DIR` and hold the shared
`/tmp/cyrus-live.lock` for its lifetime. Pass `--process-pid "$game_pid"` when the game runs on the observer host.
The observer rejects an exited owner before sending control requests and before
admitting a successful capture, even if another server occupies the port.
The observer does not launch the game, change its startup options, or acquire a second lock.

For gameplay Escape/Continue checks, launch natively with `--scene ISLAND` and
attach `python3 dev/scripts/native-book-capture.py <control-port>
<receipt.json> --screenshot-dir <absolute-host-config>/screenshots`.
Pass `--process-pid "$game_pid"` when the game runs on the observer host; the
observer checks that process before every control request and fails if it has
exited, including when an unrelated server still occupies the control port. The screenshot
path must be identical in the game and observer. The same host-config and
per-run lock requirements apply. This observer dismisses the prepared title,
stops waiting for gameplay as soon as its clock advances, then records two
Escape/book/Continue cycles. Each visit retains the first observed `Menu` state
and an entry PNG even if it is black, before waiting for readiness. This state
contains a control-sample frame number; the asynchronous PNG is not claimed to
belong to that exact frame. The separate ready-book PNG must finish decoding and contain
visible pixels; each Continue must return to `InGame` and advance its clock.
A unique path prevents an earlier run's image from satisfying a request.
`--seconds` bounds the whole observation, including asynchronous image writes,
and the receipt retains the exact failing stage and control command. Key-release
acknowledgements use the remaining run budget; after expiry the observer makes
a separate bounded release attempt. This checks visible
book entry and continuation; it does not prove original-game pixel parity or
acceptance on a different graphics adapter.

Preparation has its own `--prepare-seconds` deadline, default 180 seconds.
The presentation deadline, `--seconds`, defaults to 45 seconds and starts
when the title becomes visible. These are capture limits, not fidelity timing
constants. A preparation screenshot alone cannot complete the capture.
Success requires the title and the requested endpoint: a ready book, a movie
with a presented frame, or positive game-clock progress in `InGame`. World
progress always stops observation, including when a different endpoint was
expected. A ready book fails immediately when a movie was expected.

The JSON timeline retains complete control samples, transition screenshot
requests, the stop reason and success status, including on timeout. Screenshot
paths are resolved by the game's process; `--screenshot-dir` defaults to
`/out` for a container with the capture directory mounted there. A screenshot
request acknowledgement is not proof that its asynchronous PNG write finished.
Keep the process alive until the requested files exist before collecting them.
The observer exits nonzero on an incomplete or unexpected startup sequence.
Keep timelines and images under ignored local research storage and compare the same install,
splash variant, autosave state and launch options in the original and native.
Wall times alone do not establish game-clock transition parity.

## World audit and matched captures

`cargo run -p cyrus -- --audit-worlds` scans every installed WORLD.INI entry
without opening a window. Its text and stable JSON reports live under
`<Cyrus cache directory>/world-audit/`. They reuse parser coverage, normal scene export,
and script preparation. Reports distinguish skipped placements, referenced asset
failures, script decoding/preparation, and observed runtime failures. Uninitialized
animations are counted explicitly; an unexercised operation is not verified.
See [cyrus](../crates/cyrus/README.md) for the report's scope and exit behavior.

[Replay fixtures](../dev/fixtures/README.md) define matching original/native/browser
worlds, viewpoints and capture timing. `just run-native --fixture <fixture.json>`
launches the native view; `just replay <fixture.json> <new-label>` validates the
views and writes the triplet under `${CYRUS_DEV_DIR}/captures/`. Original instrumentation and
all copyrighted captures remain local. Legacy JSONL fixtures still work but do
not establish a matching original camera.

Native `state.scene_ready` and browser `window.__cyrusCapture.ready` report that
this world's render instance has finished spawning. Replay waits for that signal
before the fixture settling time. `InGame` can precede asynchronous geometry
loading; it is insufficient for a scene capture. Script and gameplay readiness
remain separate.

Maintainers restoring the original adapter should use the complete
local guarded tooling bundle and the [fixture workflow](../dev/fixtures/README.md).
Pass `--static-capture` to the restore helper. It checks archive and executable
hashes, copies the install and Glide overlay into an isolated writable runtime,
and disables the documented task/animation SYSTEM.INI switches before startup.
Enter New Game, inspect the loaded ship deck and F12 `oracle` task 0/animation 0,
then close the console before fixtures. ISLAND's fixture loads twice; its adapter
reopens the console between loads. Check fresh measurements and Docker identity
after restarting; an interrupted adapter's saved dump is not a new observation.
**Unknown:** reconstruction of the recorded debugger-enabled emulator from source
and original CD/audio parity. Static captures do not verify either.

After copying the guarded bundle under local research storage, restore without launching:

```sh
python3 ${CYRUS_DEV_DIR}/original-tools/restore-original.py \
  --snapshot /absolute/path/to/research/supplements/2026-10-13-stage0-tooling \
  --install /absolute/path/to/Redguard \
  --emulator /absolute/path/to/recorded/dosbox-x \
  --runtime /home/vibepod/workspaces/cyrus-original-runtime \
  --container cyrus-original-runtime --static-capture
```

Keep all five instruments beside `restore-original.py`. The earlier snapshot
supplies runtime templates; the guarded bundle supplies the corrected instruments.
Choose a fresh runtime path and an unowned container name. If the guarded
runtime image is absent, build its prerequisites:

```sh
docker build -t cyrus-retro:dev dev/docker/retro
docker build -t cyrus-stage0-retro:20261013 - < /home/vibepod/workspaces/cyrus-original-runtime/Dockerfile
```

Run the generated `start-retro.sh` through the managed preview workflow above,
then supply the adapter:

```sh
export CYRUS_ORIGINAL_CONTAINER=cyrus-original-runtime
export CYRUS_ORIGINAL_CAPTURE="$CYRUS_DEV_DIR/instruments/original-capture.py"
just retro --fixture dev/fixtures/island.json island-original-check
```

After inspecting that original-only result, follow the fixture README to build and
run native/browser and produce a new full triplet. Existing labels are rejected.

### Installed browser session CD check

For the diagnostic session audio check, put the `wasm-bindgen` CLI version
listed in `Cargo.lock` on your path before building. Build the game with
`dev/scripts/build-web.sh cyrus-web` and serve that output with an explicit,
read-only install using `just run-web --install /absolute/path/to/Redguard`
(or `dev/scripts/viewer-server.py --page index.html --port PORT --install …`
when running a dedicated local acceptance server).

Use Chromium with a DevTools endpoint and a secure page origin. With Chromium
in a container, forward the server port to Chromium's loopback so AudioWorklet,
IndexedDB, and install access work there. Run from the checkout root with Node
26 and Python 3 with the `blake3` module installed:

```sh
python3 dev/scripts/build-provenance.py verify target/web/build-provenance.json
SESSION_CD_PYTHON=/path/to/python node dev/scripts/live-tests/test-browser-session-cd.mjs \
  http://127.0.0.1:9222 http://localhost:8080/ http://localhost:8080/original/
```

The driver owns and disposes an isolated browser context. It defaults to
scene 20, which must have active installed CD music and a HUD. It waits for the
real track to approach its seam before saving; the wait is bounded by the
track duration, a deadline, and a game-frame progress check. It checks a late
publication rejection with a separately framed copy of the named save and
then loads the intact save. It compares both channels of the rendered graph
with the original source across the rejection and the restored loop seam,
and checks that the old source was stopped and disconnected. It emits
measurements and browser artifact hashes, without exporting audio or saves.
It records PCM preparation separately from publication and requires channel
copies to finish before retirement. Prepared replacement and old-source stop
must share one scheduled render-clock boundary. This does not establish
physical or original-game gaplessness. This checks the WebAudio
graph, not speakers or original-game audio timing.

### Installed browser speech/effect session check

Build and serve a sealed browser with an explicit install as above. Select a
voiced installed RTX label long enough to remain active through preparation and
an installed unbounded effect. Run the driver with its DevTools endpoint and
secure install origin:

```sh
SESSION_CD_PYTHON=/path/to/python node dev/scripts/live-tests/test-browser-session-samples.mjs \
  http://127.0.0.1:9222 http://localhost:8080/ http://localhost:8080/original/ LABEL 25
```

The opt-in audio adapter uses the ordinary control voice and generation-owned
script sound paths. The driver saves during both sounds, rejects a missing voice
source hint and a late HUD publication mismatch, then loads the intact document.
It checks source-decoder checkpoints, fresh transport tokens, sample slots and
script generation bindings. The examine voice-stop path must remove only the
restored voice. A parallel AudioWorklet compares actual stereo graph output with
the submitted production mixed buffers before and after publication and beyond
the queued-buffer drain watermark. Already mixed buffers retain their documented
drain policy. This checks the browser graph, not physical speakers or original
game audio parity. Runs own an isolated browser context and use game-clock
progress cutoffs; a caller should also hold a per-run lock and wall-clock limit.

### Arrival selection after session restore

Append `{"capture_session":"arrival"}` to a local copy of
`dev/fixtures/chapters/000-opening.replay.json`. Restore that capture through
`session_load` in a rendered launch, capture the restored session, and collect
one public `rendered_actor` observation for each actor in
`dev/fixtures/arrival-session.expect.json`. Check both captures and the
observations with:

```sh
python3 -B dev/scripts/check-arrival-session.py BEFORE.session AFTER.session \
  dev/fixtures/arrival-session.expect.json OBSERVATION_FILES...
python3 -B dev/scripts/tests/test-arrival-session.py
```

Keep captures and observations local. The checker requires a replacement world
generation of the same installed source, cached boat selection, visible actor
bindings and settled dock animation matching the current logical frames. Frames
may advance between capture and inspection. Static scenery has no animation
replacement root. This checks draw eligibility and animation ownership; it does
not prove boat pixels, camera parity or the full arrival path against the original.
A missing boat selection or corrupted displayed frame rejects the check.

### Resumable native rendered session capture

With a rendered native process exposing its public control port, capture a
START/ISLAND diagnostic session round trip without rebuilding the executable:

```sh
python3 dev/scripts/native_session_capture.py 7126 /absolute/host/evidence \
  --binary /absolute/path/to/cyrus --runtime-output /run/evidence
python3 dev/scripts/tests/test-native-session-capture.py
```

The host output and runtime output must designate the same mounted directory.
Keep `CYRUS_CONFIG_DIR` host-mounted and the install read-only. Use a separate
output directory for each executable/fixture. A nonblocking per-directory lock
excludes simultaneous drivers. Preparation (including movie export) has a
separate `--prepare-seconds` deadline; `--seconds` bounds operations and gameplay
progress waits (180 seconds by default). `--game-seconds` specifies the required game-clock advance.

Rerun the identical command after a runtime restart. Before a durable checkpoint,
the driver visits both worlds again. Afterward it validates executable and saved
document hashes and republishes the saved capture without repeating visits.
Rejected publication, missing screenshots and absent game-clock progress fail the
run. Checkpoint files survive failures; a prior result is removed before retry.
The timeline, session documents and screenshot stay local and must not be tracked.

A successful `result.json` verifies publication, subsequent gameplay progress,
retained world source identities and references from rendered bindings to saved
world generations and actor indices.
It does **not** establish attachment, animation, dormant-world or pixel parity:
compare the before/after documents and rendered capture separately. The driver
intentionally leaves that comparison unverified rather than treating a successful
load as full #46 acceptance.

Installed browser movie-to-world acceptance is available through
`node dev/scripts/live-tests/test-browser-movie-handoff.mjs CDP_URL PAGE_URL INSTALL_URL OUTPUT`.
Use a secure browser origin, such as HTTPS or browser-local loopback, and a server
started with the explicit read-only install. The isolated context follows the
installed movie skip controls and checks the final exit. It stops animation
callbacks at ordinary update four, before screenshot readback, and checks the
Introduction entry heading and following camera offset.
It does not rerun fresh/autosave policy cases or claim natural full-movie timing parity.

The original rope driver retains readiness diagnostics separately from gameplay
samples. `reader_failed` and `reader_invalid` preserve reader errors; `actor_absent`,
`selection_absent` and `selection_ambiguous` distinguish actor lifecycle from a
reader failure. Optional reader `readiness` metadata records binding diagnostics.
A readiness budget expiring does not establish that loading stalled.

The original launcher stores atomic progress in `OUTPUT/config/rope-readiness.json`
and appends observations to `contact.jsonl`. After a timeout before input, rerun
with the same paths and `--resume`. Reader and placement identities must match.
Waiting can reconnect to a new runtime because no input has begun; once console
or gameplay preparation starts, an interrupted attempt cannot be replayed
through resume. Completed attempts also refuse replay. A per-journal lock excludes
concurrent drivers. Direct driver invocations opt in with `--progress PATH`.
Observations retain host timestamps, elapsed readiness time and engine counters;
the journal records the latest observation and last progress poll.

For a reader that positively identifies the pre-world Version Information screen,
`--continue-version-prompt` permits one Return acknowledgement before world readiness.
The reader must emit `startup_prompt: "version_information"` only while that screen
is visible and the actor list is absent. A zero frame count or missing actor list
alone is insufficient. The driver focuses the single DOSBox window, records input
intent in its readiness journal before pressing Return, and never repeats that key
while the prompt remains visible. Interrupted input intent requires a fresh run;
resuming cannot replay the acknowledgement into gameplay. The option is disabled
by default and belongs to the journal identity. World readiness still requires a
selected player and advancing update frames.

The original rope driver accepts `--record` to capture DOSBox-X mixer audio
only after a valid placed baseline. It stops the recorder on completion or
failure; the launcher mounts the run output's `audio/` as the capture directory.
A recording alone does not establish which sound occurred.

`dev/scripts/native_trace.py` samples the selected player through an observation-only
`schedule_input` event at an ordinary update boundary. Pose, motion, health,
animation, game clock and logical generation come from that single snapshot.
`frame` is the ordinary update number. Placement observes the current boundary;
continuation requests the next ordinary update instead of polling the same
boundary again on fast control replies. A generation change, duplicate/reversed
update or nonadvancing clock rejects continuation, and `missed_updates` reports
sampling gaps. Selected-actor failures are errors rather than healthy samples.
Held trace inputs are released on failure. These observations do not establish
exact input timing: `--key` still uses asynchronous public input requests. Use an
acknowledged schedule for a matched input comparison.

`dev/scripts/native-held-jump.py` compares a complete atomic original held-Space
receipt with a native public schedule. Start both runs in the same installed world
with the same supported, stationary player, heading, attributes and clock cadence.
The original receipt uses the ordinary-boundary reader's `observations`, `steps`
and explicit release `input_edges`; retain its reader, executable and scene
provenance with the capture. No original memory layout is shipped with this driver.

```sh
python3 dev/scripts/native-held-jump.py --addr 127.0.0.1:7117 \
  --original ORIGINAL/held.json --updates 32 --require-jump-lifecycle --out NATIVE/accepted.json
# Recheck finalized receipts without launching either game:
python3 dev/scripts/native-held-jump.py --native NATIVE/accepted.raw.json \
  --original ORIGINAL/held.json --updates 32 --require-jump-lifecycle --out NATIVE/rechecked.json
python3 dev/scripts/tests/test-native-held-jump.py
```

For standing-jump acceptance, `--require-jump-lifecycle` also requires an observed
queued start, airborne lift, falling handoff and completed landing. It reports the
update offsets for each cycle, including repeats while the key remains held.
An identical all-idle pair is an equality control, not jump acceptance. Missing
stages or an unfinished cycle fail and remove any stale acceptance summary. This
is admission for the bounded standing-jump fixture, not a general validator for
falls from ledges, swimming or scripted jumps.

For a directional input comparison, choose both key names from the installed
binding and pass `--allow-displacement` to permit a different final position:

```sh
python3 dev/scripts/native-held-jump.py --original ORIGINAL/forward.json \
  --native NATIVE/forward.raw.json --updates 24 --key ArrowUp --original-key Up \
  --allow-displacement --out NATIVE/forward-accepted.json
```

The opt-in changes only the same-position endpoint requirement. Both endpoints
must still be alive and idle, and every position, heading, animation group,
health/motion state and consumed clock boundary must match exactly. In particular,
an initial idle-variation animation is not equivalent to the reference standing
animation; establish the same animation before arming input. The summary includes
Q8 displacement and hashes both receipts. Original observations made while
acquiring cadence may precede the acknowledged press; only released observations
before that frame are excluded from the consumed interval. Held pre-admission
input, missing steps and inconsistent edges remain errors. Without these options,
the existing held-Space jump comparison retains its same-position requirement.

The native offset-zero baseline precedes the acknowledged press at offset one.
The driver aligns subsequent consumed Q8 clock scales, explicit release, exact Q8
positions, animation groups, health and fall/queued/slide/living/rope state. Both
ends must be idle at the same position. Each attempt is limited to 32 consumed
updates plus the admission baseline so a slow rendered run can finish within the
public scheduler's wall deadline. A deadline or incomplete sequence is rejected,
never promoted from matching prefix evidence. The driver releases Space on
failure, retains the complete native response before comparison, removes stale
accepted summaries before a new attempt and hashes both receipts in a successful
summary. The launcher must retain actual executable/source identity separately;
a receipt hash does not establish binary provenance. Use a per-run live lock and
host-mounted config/output directories. After a reset, reuse a verified retained
executable and `ensure-runtime-image.sh` archive, then restart only the incomplete
attempt. Do not treat an erased compiler ticket as a completed build.

`dev/scripts/native-edge-trace.py --out <ignored-path> --release-update <N>
--updates <M>` captures one scheduled edge attempt from an externally established
alive, ordinary, nonfalling pose with no queued motion or sliding. Observation zero precedes the default ArrowUp press at
update one; `--key` and `--press-update` select the trigger. Every boundary through
M is requested in the same schedule, including the acknowledged release at N.
Acceptance rejects gaps, generation changes, early falling, missing falling entry,
and a missing health decrease followed by a nonfalling continuation boundary.
The raw response is retained as `<out>.raw.json` even when validation fails;
accepted JSONL is written only after validation, replacing any previous result.
`native_trace.py` waits for the first admitted ordinary update as well as loaded
scripts, avoiding placement in the initial Loaded-before-update window.

Use `--place X,Y,Z --heading H --settle-updates N` to restore a verified
floor position through public logical placement before arming input. The driver
first requests an observation-only sequence, retaining it as
`<out>.support.raw.json`. Its final three consecutive boundaries must have a
valid stable position, no rope attachment, ordinary nonfalling controls, unchanged
positive health and identical position. Failure stops before the input schedule.
Choose the floor and approach from installed geometry and original evidence;
placement alone does not establish support.

This verifies acquisition completeness, not original parity or edge-service
attribution. Compare the retained clocks and actor states against original evidence
before accepting gameplay behavior. Schedules retain the public service's bounded
execution deadline and 256-event limit.

Replay an accepted original rope schedule through a running native control port:

```sh
python3 dev/scripts/native-rope-contact.py --addr 127.0.0.1:7117 \
    --original ORIGINAL/contact.jsonl --output NATIVE/contact.jsonl
```

The driver rejects incomplete or contaminated original schedules before sending
input. An accepted schedule must contain `start` and `end` boundary rows for each
walk, attack and continuation phase, with `input_ack: true` and cumulative
`clock: [before_seconds, after_seconds]` ranges. Older update-count traces need
new bounded timing samples; FPS or a single update's tick increment cannot
reconstruct their elapsed game time. The original reader supplies cumulative
`game_seconds`, `clock_end`, and observed `input_state` for `Up` and the attack key.
The original driver brackets key delivery and waits for the observed key state.

The native driver pulses the sword toggle for one update, so asynchronous reads
do not hold it through animation completion and request sheathing again. It
prepares the gravity cheat through public controls,
places the player at the observed original baseline and records attachment state.
It submits each walk, attack and continuation interval through `schedule_input`.
Transitions apply before ordinary input sampling at offsets from the next admitted
update; continuation uses observation-only boundaries. An observation-only ordinary interval
chooses an attempted update count, but acceptance uses only the actual clocks
returned with the boundary acknowledgements. Each acknowledgement also identifies
the world generation, ordinary update and selected actor state before that update.
Its timestamp excludes the forthcoming update, even when frame scales vary.
Skipped boundaries or a changed generation reject the attempt. The final
observation-only probe must report the same current animation group as the
original phase's starting boundary. Missing animation state or a different group
rejects the attempt before the gameplay schedule. The driver checks the actual
scheduled starting boundary again, since playback can change after the probe.
This checks the current group only; it does not establish matching animation
frame progress or complete controller state. Setup state reads
still bracket actor reads so their uncertainty remains visible. `--clock-tolerance SECONDS` declares the
maximum timing error, including both runs' boundary uncertainty; the default is
exact. A mismatch fails before any displacement/contact comparison is emitted.
A `comparison: "matched"` row establishes timing within that budget, not gameplay
or sound equivalence. All held input is released on failure, and host deadlines
bound stalled game clocks.

For native sound evidence, run the driver in the same PulseAudio environment as
cyrus under `dev/docker/dev/paced-audio.sh`, adding `--record-mixer OUTPUT.wav`.
This records the paced sink's actual `cyrus.monitor` mixer output through `parec`,
finalizes it on success or failure, and rejects empty, failed or unexpected-format
recordings. The runtime needs `pulseaudio-utils` and `libasound2-plugins`, supplied
by the dev image. ALSA `type null` is unsuitable. A recording alone does not
identify a clank; compare it against the retained original WAV over accepted
clock intervals. Driver controls run with
`python3 dev/scripts/tests/test-native-rope-contact.py` and
`python3 dev/scripts/tests/test-original-rope-contact.py`.

Native rope readiness writes an atomic `OUTPUT.progress.json` before any input.
After a readiness timeout or process restart, rerun the same command with
`--resume`. It verifies the accepted original schedule hash and preserves loading
observations. A completed run validates its output hash and returns without
sending input again. An interrupted input attempt is never automatically replayed;
keep its partial JSONL and use a new output path for a fresh comparison. The output
lock rejects concurrent drivers for the same attempt. `--ready-timeout` bounds
startup separately from each world-progress interval.

`node dev/scripts/live-tests/test-browser-world-entry.mjs CDP_URL PAGE_URL INSTALL_URL OUTPUT`
uses the public New Game/movie-skip launch path to compare the first-world
presentation at ordinary update four. It checks destination, camera, fade and
player preparation, retains the image, and closes its isolated page within a
90-second endpoint bound. Compare its image with the original at the same
ordinary update; host wall duration does not establish fade timing parity.

For animation/attachment continuation, reuse a captured two-world seed and select
an installed animated actor with an equipped attachment in each world. Actor
indices come from `scripts` and the seed's retained actor census:

```sh
python3 dev/scripts/native_session_capture.py PORT HOST_OUTPUT \
  --binary EXECUTABLE --runtime-output RUNTIME_OUTPUT \
  --continuation-seed HOST_SEED --runtime-seed RUNTIME_SEED \
  --attachment-actor ACTIVE_INDEX --revisit SCENE --revisit-actor DORMANT_INDEX
python3 dev/scripts/tests/test-native-session-assertions.py
```

This mode restores the seed instead of repeating world visits. It captures a new
durable fixture with a precise pre-capture observation, then arms the public
`rendered_actor` generation wait before publication and before revisiting the
dormant world. Each reply records the first settled presentation update's frame
and game time after rendered readiness and retained revisit restoration. Assertions
require the displayed frame to match that update's
logical model, a validated rendered model source, fresh actor ownership, and
matching attachment sources, visibility, local transforms and world matrices.
Saved frames may advance; a changed frame alone is not a failed continuation.
The dormant logical document must remain unchanged before revisit, apart from
generation rebinding. First-update observations and the revisit screenshot remain
local. This fixture does not establish original-game pixel or timing parity.

For installed light restoration, `native-light-session.py` uses the public native
session boundary and material-bound light-image observation. It visits both worlds
to build a fixture on the current executable. Supply an enabled locked steady light
actor index, a uniquely named scene mesh and a view containing active map lights:

```sh
python3 -m pip install blake3==1.0.11
python3 dev/scripts/native-light-session.py PORT HOST_OUTPUT \
  --binary EXECUTABLE --runtime-output RUNTIME_OUTPUT \
  --scene ACTIVE_WORLD --dormant OTHER_WORLD --light-actor INDEX \
  --node UNIQUE_MESH --position X Y Z
python3 dev/scripts/tests/test-native-light-session.py
```

An optional `--runtime-seed RUNTIME_SEED` reuses a compatible captured session.
The driver verifies its requested inspection view and suspends gameplay through the
public console during asynchronous session preparation, then closes it and requires
game-clock progress. It saves its public fixture and requires publication with matching
bound light rows, saved scripted-light state and fresh scene ownership, then submits
an integrity-valid negative document with inconsistent installed light eligibility. Rejection must
preserve the live generation, mesh/material/image bindings and light rows. Leaving
the world must remove its named binding; revisiting must restore matching light
rows and saved logical state under a new owner. The final screenshot remains local.
CPU material rows establish binding continuity, not GPU readback or original
visual/timing parity.

For original timing acquisition, `original-rope-contact.py --schedule-command PATH`
uses a local executable specific to the original build. It receives one JSON
request on stdin with `phase`, `frames` and `key` (`null` for observation only).
It returns `phase`, `key`, the installed `normal_frame_rate`, two `boundaries`,
and exactly `frames` consumed `steps`. Each boundary contains `frame`, integer
`clock_scale` in 1/256 nominal tick, `input_state` and the selected `player`.
Each step contains its contiguous `frame`, consumed integer `frame_scale` and
`input_state`. The end clock must equal the start plus all consumed scales;
held input must be acknowledged through every step and released at the end.
The driver retains the backend evidence before validating it and emits exact
boundary clocks only after the complete schedule and baseline pass. Backend
identity is included in the readiness journal. Build-specific instrumentation
stays local, outside the tracked tree. Record its method in `instrumentation`;
debugger stops can change measured FPS, so exact boundary timing alone does not
establish ordinary playback cadence or gameplay parity. Without this option,
original host-input acquisition retains its conservative clock ranges.

`original-rope-contact.py --require-displacement` additionally rejects a forward-input
schedule whose starting and ending Q8 positions are identical. Use it for fixtures
that promise movement, not intentional wall contacts. It requires `--schedule-command`
and complete integer `position_q8` triples at both boundaries. Acknowledged keys
and advancing clocks alone do not establish that a movement transition occurred.
The `validate_displacement` helper applies the same admission to local movement rigs.

`original-rope-contact.py --schedule-frame-scale N` requires every consumed
instrumented update to use that measured Q8 scale; the backend must wait for an
admissible start and the driver rejects a changed scale. `--attack-frames` and
`--continuation-frames` select bounded reacquisition lengths alongside `--frames`.
These constrain observations and never set the original simulation clock.
Native planning rejects an exact interval that is not a whole number of the
measured ordinary interval before sending gameplay input. A reported common
interval is a reacquisition candidate, not accepted timing evidence.

For an ephemeral original image, set `CYRUS_RETRO_IMAGE_ARCHIVE` to a local Docker
archive containing `CYRUS_RETRO_IMAGE`. The launcher restores it before taking
the live-run lock, serializes concurrent restores and verifies the requested
image exists and can prepare a disposable Linux container. Image metadata alone
does not prove an interrupted layer unpack completed. Preparation resumes stored
layers without another archive load, network access, game mounts or writable image
filesystem. A failed preparation remains a failure; rerun the helper after recovery. The helper
`dev/scripts/ensure-runtime-image.sh IMAGE ARCHIVE` also supports native run rigs.
Each restore writes an append-only `ARCHIVE.restore.log` and an atomically
replaced `ARCHIVE.restore-state.json` beside the host-retained archive. These
record daemon identity, command output, stage and exit status. A receipt left in
`running` state identifies an interrupted operation; rerunning always checks
current Docker state rather than trusting a prior receipt. When a failed load
leaves image metadata, preparation resumes that content instead of importing it
again. If Docker is unavailable or the requested image was not retained, recovery
fails with the saved diagnostics; it never starts a daemon or retries in a loop.

A retained image can also supply missing libraries for an existing host DOSBox-X
build without loading Docker. Use an owned runtime directory, never the game
install or a shared asset directory:

```sh
python3 dev/scripts/prepare-retro-host.py /absolute/retained-image.tar \
  /absolute/host-runtime libSDL2-2.0.so.0 libSDL2_net-2.0.so.0
```

The helper restores only requested basenames and their symbolic-link targets.
It checks archive/tool hashes and recovered files before reusing its completion
receipt, repairs missing or changed files, and relocates absolute library links
inside the output root. It rejects escaping paths and unresolved link cycles.
Existing unrelated files remain untouched. This is dependency preparation, not
an original-game or observer acceptance result. ABI-compatible libraries and the
dynamic loader must come from the same retained runtime. Invoke that loader with
`--library-path` containing its library directories, including the `pulseaudio`
subdirectory when present. Do not export a replacement libc through the shell's
`LD_LIBRARY_PATH`. A host that denies ptrace cannot run the stopped-boundary
observer; library recovery does not grant that capability.

Before starting a stopped-boundary observer in a new runtime, run:

```sh
python3 dev/scripts/original_observer_preflight.py --out /absolute/evidence/observer.json
```

Run it inside the runtime that will host the observer, not in an unrelated shell.
The diagnostic launches its own same-identity child, waits for a PID/parent/UID
and dumpability handshake, attempts attach once, waits for its stop and detaches.
It kills and reaps its child on completion or failure. The receipt distinguishes
launch/readiness, attach, stop acknowledgement and detach failures, and preserves
the exact errno and readable capability, seccomp, Yama and LSM policy facts.
Those policy facts alone do not identify which policy denied an operation.
Exit zero means this attach/wait/detach contract worked; it does not establish
hardware breakpoint ownership, game bindings or stopped-game readiness. The
preflight never grants permissions or changes policy. An errno 13 on a ready,
dumpable direct child rules out the observer targeting an unrelated launcher
process or attaching before that child is ready. Preserve that receipt instead
of repeatedly retrying the denied attach. The existing original container route
still needs its retained supported image and configured observer capability;
this command does not restore an image or change its launch permissions.

For clock captures, `original-update-recorder.py --require-bios` requires the
local backend's observed unsigned `bios_ticks` sample at every stopped ordinary
boundary. The watchpoint backend accepts an optional `bios` reader-field binding.
Output retains each absolute sample and its measured `elapsed_bios_ticks` since
the preceding boundary; the baseline interval is null. Missing samples, resets
and malformed values reject before that row is emitted. Counter wrap is explicitly
unsupported. Pass intervals from subsequent rows to the native replay's BIOS tape
only after establishing the same restored start and input boundaries. Omitting
BIOS samples remains supported for diagnostic recordings and does not establish
matched clock acceptance.

For stopped-boundary observation without browser serving, prepare a separate
headless image from that same retained standard archive:

```sh
CYRUS_RETRO_HEADLESS=1 dev/scripts/ensure-retro-runtime.sh
```

This projects DOSBox-X, Python, Xvfb and the input/capture tools with their
retained ELF dependencies. It keeps the installed surface/software Voodoo
configuration and omits noVNC and unrelated runtime packages. ELF metadata is read
with `readelf`; retained programs are not executed during preparation. Completed
layer decompression and the projected archive have source-bound host receipts.
Hardlinked executables are materialized with their original bytes so multicall
name checks still work and unpack chunks need no cross-layer hardlinks. The derived image uses
8 MiB unpack chunks by default; `CYRUS_RETRO_LAYER_BYTES` overrides this size.
An individual runtime file remains indivisible. The normal browser image remains
the default. Run `original_observer_preflight.py` inside the selected container
with the existing observer capability before mounting game data. Preparation or
preflight alone does not establish a stopped game boundary or timing parity.

For a retained standard original image whose package layer cannot finish one
unpack transaction, opt into smaller layers:

```sh
CYRUS_RETRO_LAYER_BYTES=67108864 dev/scripts/ensure-retro-runtime.sh
```

This prepares a separate source-bound archive and tag, retaining the original
archive unchanged. Per-source-layer receipts and checksums reuse completed host
preparation after interruption. Runtime configuration, file bytes, modes, extended attributes and
symbolic links are preserved; large layers containing whiteouts, hardlinks or
special entries reject instead of changing their semantics. Individual files
remain indivisible and can exceed the layer budget. Docker prepares the derived
image through the same recovery helper. Its unpack snapshots still belong to the
current daemon: smaller transactions do not preserve them across daemon
replacement or establish original-game runtime acceptance. The option requires
an existing standard source-keyed archive and does not rewrite explicit overrides.
Run `python3 dev/scripts/tests/test-layer-runtime-archive.py` for synthetic contracts.

`dev/scripts/ensure-retro-runtime.sh` accepts the same explicit
`CYRUS_RETRO_IMAGE` and `CYRUS_RETRO_IMAGE_ARCHIVE` pair. Set both to recover an
already retained runtime instead of building the default source-keyed image.
The helper prints the selected image only after recovery succeeds. Explicit
recovery preserves the supplied archive, including compressed archives, and uses
its existing restore lock and durable diagnostics. It does not save another
archive or assign the image a source-keyed identity. Setting only one override
fails before recovery starts. With neither override, source-keyed build and
recovery remain the default. A source build keeps `ARCHIVE.build.log` and an
atomically replaced `ARCHIVE.build-state.json` on the host. The receipt records
the source-keyed image, daemon identity, build status and exit code. A receipt
left as `running` does not establish success; the next invocation checks image
availability and uses Docker's existing build cache when a build is still needed.

Pass `--retain` before `IMAGE` to checkpoint the available image. This checkpoints setup before the next reset: concurrent calls share
the restore lock, and only a successful nonempty Docker save is published by
atomic rename. A failed save leaves the previous checkpoint intact. Retention checks the
archive tag and image identity against the available image and
replaces an obsolete or invalid archive after a successful, validated save. If both image and archive are absent, recreate the
required image with its repository Dockerfile first; the helper does not guess
a build context. Archives remain local; recovery never removes peer images or
containers.

For a recorded replay interval containing blocking resource work, use
`bios_measurement_interval` from `dev/scripts/probe-clock.py` with the prior
baseline and every baseline-write observation between consecutive ordinary
boundaries. It separates the first clock-advance delta from later restores
that keep the measurement-frame count. Feed only `elapsed_bios_ticks` to the
public replay command. Keep independent host-time measurements for audio;
subtracting final boundary BIOS samples includes suspended time and does not
reproduce the original measurement. Missing writes or multiple ordinary
measurements must reject the acquisition.

At a verified movement-publication stop, `original-update-recorder.py` accepts
`bios_measurement` containing `phase: "before_publication"`, the engine `sample`,
the `baseline` in effect at that sample, and `remainder_before` / `remainder_after`
from the first measurement-remainder addition, before window reduction. Capture
the sample and old remainder before calculation and all baseline changes around
blocking restores. The resulting `next_elapsed_bios_ticks` belongs to that
publication's forthcoming movement, while `elapsed_bios_ticks` remains the
boundary-to-boundary sample difference for diagnostics. Never substitute the
latter for replay input.

`replay_clock_inputs(rows)` in that recorder returns `frame_scales` and `bios_ticks`
for `NativeFrameSession`, pairing each publication's verified calculation with
its next consumed movement and omitting the unconsumed final publication.
Missing observations, noncontiguous consumed steps and timer advancement between
the engine's two BIOS reads reject single-sample replay. This clock-input tape
establishes neither semantic entry equivalence nor player/combat parity.

Original event probes can use `EventJournal` from `dev/scripts/probe-checkpoint.py`
with a host-mounted output directory. Each attempt gets a new JSONL file; every
observation is flushed and synchronized before returning. A separate completed
receipt is published only when the producer explicitly finishes. After interruption,
keep the earlier tape and its running receipt, and restart from the same fixture
into a new attempt. Never append a replacement process to an old timeline or
truncate a prior capture. A completed producer receipt alone does not establish
matched gameplay acceptance.

For separate transient-geometry restoration, run the native diagnostic driver with
an explicit installed game, the host config directory mounted into the runtime,
and the same per-run locking used above:

```sh
python3 dev/scripts/native-transient-session.py PORT HOST_OUTPUT \
  --binary EXECUTABLE --runtime-output RUNTIME_OUTPUT \
  --scene ISLAND --dormant START --game-seconds 0.4
python3 dev/scripts/tests/test-native-transient-session.py
```

The driver selects a retained effect record when available. Otherwise it selects an
expiring image from the installed effect catalog. Its position is derived from
the camera pose in the actual public capture, so deferred entry framing cannot
leave the fixture outside the view. Its local diagnostic fixture activates that
installed descriptor at speed zero and
holds its image frame to isolate publication from lifetime and animation. It uses
the public inspection camera and session capture/load, without modifying the
install. This fixture does not establish the producer's original timing.
The `effect_geometry` control observes actual billboard mesh/material/texture
bindings after PostUpdate. Optional `after_generation` arms one bounded request
before replacement and samples the first ready presentation update under the new
generation. It waits for dormant-world service restoration and an admitted
model-ready world clock sample for that generation, but does not retry
missing geometry or repair bindings. Responses include acquisition frame, actual
vertices, transforms, image-byte hashes, logical and retained slots, and all live
billboard entity identities. These are CPU observations, not GPU readback.

The driver requires matching geometry under fresh ownership, removal of old
entities/assets from the selected slots, preservation after an integrity-valid
invalid effect-source load, and dormant-world revisit continuation. It then
resumes the installed lifetime rule and requires the expired effect to stop
submitting. Captures, negative documents, first-update observations and the final
PNG stay local. Preparation and game-clock progress have separate bounded
cutoffs; slow decoding alone is not treated as a stalled game clock. Original
pixel and timing parity remain unverified.

For a retained executable compatible with the host, `run-native-session.py` runs
headless acceptance without Docker, a root filesystem or an image import. Use
the actual installation directory. A directory containing only asset symlinks
is not an equivalent installation for asset enumeration.

```sh
python3 dev/scripts/run-native-session.py \
  --binary /absolute/host/runtime/cyrus --install /absolute/path/to/Redguard \
  --scene START --output /absolute/host/evidence/new-attempt \
  --cache /absolute/host/shared-cache \
  --session /absolute/host/evidence/admitted.session -- \
  python3 /absolute/host/control-driver.py '{port}' '{output}'
python3 -B dev/scripts/tests/test-run-native-session.py
```

The supplied driver uses the public loopback control protocol and must stop on
its intended game-clock boundary. `--timeout` bounds startup and driver execution
separately. The runner retains executable/session hashes, command, phase and PID
in an atomic `runtime.json`, writes native diagnostics to `process.log`, and
stops its own native child on success, failure or termination. Each attempt needs
a fresh output directory on persistent host storage; existing logs are never
overwritten. `CYRUS_CONFIG_DIR` stays under that directory. `--cache` links one
existing shared cache outside the read-only installation. The live lock covers
only this run and is released when it ends.

`--session` optionally restores a previously captured public checkpoint. Such a
run tests checkpoint restoration and continuation; original book-slot admission
must be exercised separately through its public adapter. Shared drivers can call
`verify-original-slot.py`'s `load_slot(control, args)` to enter the book after
ordinary gameplay entry and capture the held restoration. Scene readiness alone
does not establish the selected-player controller retained by original load.
The helper writes `admission.json` and `admitted.session`; the full verifier
also writes both public boundaries to `result.json` before asserting first-update
success, so a rejected continuation retains its actor errors. Omit `--session` when
the supplied driver performs that admission itself.

For an independent decoder-clock check, restore a checkpoint containing a fresh
zero-cursor finite mono source, then run `native-source-clock.py` as the supplied
driver. Read the source rate from the installed source metadata and choose the
active public sample slot:

```sh
python3 dev/scripts/native-source-clock.py PORT /absolute/host/evidence/source-clock \
  --slot SLOT --sample-rate SOURCE_HZ --interval-nanos 40000 40000 1 1000000
python3 -B dev/scripts/tests/test-native-source-clock.py
```

The driver advances explicit zero-scale gameplay frames with independently
supplied host nanoseconds and zero BIOS ticks. It captures the public session
after every interval, resolves the slot's live player, and requires unchanged
source identity and ownership. It checks stereo output samples exactly, including
a mono source's pending right sample, and carries fractional elapsed time across
intervals. Choose intervals that end before source completion. A source that
finishes, is replaced or has a different speed fails. This isolates host decoder
progress; it does not model original mixer-buffer service or establish gameplay
parity. The output directory must be new.

`native-transient-runtime.py` recovers the minimal software-render runtime after
Docker images disappear, without invoking Cargo. Supply the retained executable
and its independently recorded digest:

```sh
python3 dev/scripts/native-transient-runtime.py \
  --runtime /absolute/host/runtime --binary /absolute/host/runtime/cyrus \
  --sha256 EXECUTABLE_SHA256 --install /absolute/path/to/Redguard \
  --cache /absolute/host/cache
python3 dev/scripts/tests/test-native-transient-runtime.py
```

Bind-mount sources must live under `/home/vibepod/workspaces`. The launcher checks
the executable digest, reuses its minimal image when present and reloads its host
archive when the
Docker image disappears. When both are absent it builds only that image. Image
tags and archive names include the runtime recipe digest; completed image saves
replace the archive atomically. A host lock prevents overlapping runs of this runtime.
Each attempt retains image provenance, image-build output, runtime output and
driver output in `evidence/transients-current/attempts/`. Each attempt also
retains the prior observation/session/image files before the driver replaces them.
The host config directory
survives container retirement; its cache link resolves to the explicit cache mount.
Only the container created by that invocation is stopped.

The transient driver atomically checkpoints preparation, successful publication,
rejection, revisit and expiration, including a public session and evidence hashes.
After interruption, the same invocation validates executable, driver, options and
retained evidence, publicly loads the last completed stage and resumes outstanding
assertions. Incomplete stages rerun. Changed inputs require a fresh output directory;
a stale result file cannot satisfy a new run. Package gates remain reusable when
their source and gate inputs have not changed.

`--seed-session PATH` can reuse a retained installed diagnostic fixture for
bootstrap recovery. The application still validates and publishes it through
public session load. Completed checkpoints take precedence over a bootstrap seed.

For automated transient GPU-output acceptance, add `--gpu-pixels` and an explicit
`--seed-session` pointing to the retained stationary installed fixture. Install
`Pillow==11.3.0` and `blake3` into the Python environment first. Output goes to
`evidence/transients-pixels`, preserving the earlier binding checkpoints.
`native-transient-pixels.py` reuses the public screenshot command: Bevy copies
the rendered texture into a GPU readback buffer, maps it, and writes the PNG.
The driver waits for a complete new PNG within the existing screenshot deadline.
It holds the installed effect image at frame zero, derives a visible signal from
paired empty/active public sessions in a central crop excluding HUD, and requires
that signal after restored admission and rejected loading. Empty replacement
and expiration must match the empty control at those pixels. The oracle rejects
missing output, old visible output after retirement, dimension changes and weak
positive controls. Run `python3 dev/scripts/tests/test-native-transient-pixels.py` for
synthetic mutation and real PNG-decoding controls. This checks actual GPU output
after admission, not the exact first GPU frame or original pixel parity.
The pixel driver checkpoints each completed output assertion with executable,
seed, driver and helper identities plus readback/session hashes. A restart
validates those inputs, skips accepted stages and establishes the live-state
precondition for the next incomplete stage through public loading. Modified
inputs or readbacks fail explicitly. Completed pixel evidence remains separate
from the logical/binding driver's checkpoints.

For positive rope attachment, use `--attachment` on both rope drivers with a
placement derived from an installed rope and a backend supporting the original
`space` key. This is a separate unarmed scenario: Jump approaches the rope,
released input must retain attachment, and a second Jump must detach. `--frames`,
`--continuation-frames` and `--attack-frames` bound those three phases respectively.
Original acquisition requires acknowledged ordinary boundaries. Both drivers
reject absent or wrong attachment outcomes; airborne state is admitted only in
this explicit unarmed scenario. The default armed/nonfalling contact guard stays
in force. A positive diagnostic fixture does not establish natural cadence,
weapon contact or clank parity.
For a gravity-enabled release, add `--physical-release` to original acquisition.
It keeps fly mode for placement and attachment, then turns it off after hanging
and records a `physical-release` observation before the detach schedule. Native
replay admits that observation only between the acknowledged hang and detach
boundaries and turns fly mode off at the same phase. This prepares a physical
fall; the observation alone does not prove landing, natural cadence, or clank
parity. Keep the ordinary-boundary clock and outcome checks for those claims.
For a bounded Jump pulse followed by released continuation, add
`--attack-frames <pulse-updates> --landing-frames <released-updates>`.
`--landing-frames` requires physical release. The backend receives `release_after`
and must report a single acknowledged `input_edges` release at that update.
Every subsequent consumed step must report Jump released. The endpoint must be
detached with falling and queued motion cleared, and the atomic sequence must
contain a landing animation. Held-input reattachment is rejected. Native replay
plans the pulse and whole interval separately, acknowledges the release and
samples each continuation boundary; both intervals retain the exact clock oracle.

Physical acquisition also requests `atomic_snapshots` from the local scheduling
backend. It must stop gameplay execution at `ordinary_update_start` and return
one `snapshots` entry per boundary, including both endpoints. Each entry carries
its zero-based `sequence`, global `frame`, cumulative `clock_scale`, selected
`player`, and `execution: "stopped"`. A second read while stopped supplies
`confirmation: {frame, player}`. The driver rejects repeated/skipped frames,
changed confirmation state, different boundary kinds, missing entries and clocks
that disagree with consumed scales. Input endpoint state must equal the
corresponding snapshot. Accepted endpoint rows report `snapshot_boundary` and
`snapshot_sequence`; raw evidence retains the entire sequence. Native physical
replay revalidates that evidence and requires its published endpoints to agree
before input. Backend stops can affect cadence, so atomic acquisition alone does
not establish natural timing.


## Paced original book audio

`dev/scripts/original-book-audio.sh RUN GOG OUTPUT IMAGE_ARCHIVE READY.py TRANSITION.py`
restores `cyrus-retro:dev` from the explicit local archive when necessary, then
records the real PulseAudio sink monitor. The image must include PulseAudio,
its utilities and the SDL PulseAudio backend dependencies. Build the retro
Dockerfile and retain a local image archive before an ephemeral runtime reset.
The default retro runner keeps dummy audio; this launcher explicitly selects
PulseAudio. No hardware renderer or host audio device is required.

Use host-visible paths under `/home/vibepod/workspaces` for the writable run,
GOG files and output. The launcher copies its small scripts into the output,
mounts config and evidence there, holds per-output and per-run locks and removes only
its own container. Existing capture evidence is never overwritten. An optional
`CYRUS_DOSBOX_CONFIG` selects a local emulator configuration. The run must use
real writable configuration files and read-only links to the shared assets.

For isolated rustle measurements, set `CYRUS_BOOK_REALTIME=1` and
`CYRUS_BOOK_ISOLATE_MUSIC=1`. The former enables DOSBox-X adaptive maximum cycles
for this run, allowing its guest mixer to keep pace with the real sink instead
of demanding a fixed emulated CPU budget under host contention. The latter
copies the private run's `SYSTEM.INI` into evidence, changes its enabled
`redbook` setting to `off`, and mounts that file over the guest configuration.
The source configuration stays unchanged even if the runtime disappears.
Linked configuration files, canonical installs and unsupported settings are
rejected. This isolates overlapping music from the effect waveform; a mixer
command before game launch is insufficient when the game subsequently sets
its CD audio volume. These capture options do not change cyrus audio policy,
the interactive original's defaults or the continuity rejection limits.

The readiness observer must wait for an identified book page, then print one
JSON object such as `{"ready":true,"page":"options"}`. A DOSBox window or title
screen is not book readiness. The transition driver sends ordinary input and
observes the destination page. It prints JSON lines containing `from`, `to`,
`sent` and `acknowledged`. Times are monotonic seconds relative to the supplied
`CYRUS_CAPTURE_EPOCH`. Keep installed image references and observer scripts in
local evidence, outside the tracked tree. A changed screenshot alone does not
identify the requested destination.

`CYRUS_BOOK_TIMEOUT` bounds each readiness and transition process separately
(default 120 seconds). The recorder starts only after readiness, admits PCM
before input and retains the driver log, WAV and result on failure. Its result
checks stereo 16-bit 48 kHz PCM, wall-clock pacing, nonzero audio and valid
acknowledgements starting at the observed page. The 250 ms default pacing
allowance covers recorder admission and shutdown uncertainty. These checks
establish a paced audible recording; they do not establish uninterrupted game
mixing, rustle identity or parity with cyrus. Compare the waveform and installed
effects separately before changing production scheduling or gain.

Run the failure controls without an install or Docker:

```sh
python3 dev/scripts/tests/test-paced-mixer-capture.py
python3 dev/scripts/tests/test-original-book-audio.py
python3 dev/scripts/tests/test-ensure-runtime-image.py
```

## Global sample stop

For global sample-stop acceptance, `dev/docker/dev/Dockerfile.sound-acceptance`
adds the project's paced Pulse sink to the minimal rendered runtime. Mount an
explicit read-only install, host config/cache and output, then run
`python3 dev/scripts/native-sound-reset.py PORT HOST_OUTPUT --container NAME`.
It uses public play/stop requests, keeps ordinary gameplay paused briefly through
the console to isolate the selected installed looping effect, and records real
Pulse monitor PCM before/after cancellation and subsequent playback. It checks
bounded game-clock progress before and after the isolated windows. PCM remains
local. `browser-sound-reset.js`, evaluated after `session-sample-graph.js` in a
capture-enabled installed browser, exposes `__cyrusSoundReset.sample(name,
present)`. Drive the real book/menu input between active, stopped and continued
observations. The probe waits past buffers already submitted at the boundary,
then checks 8192 frames of actual WebAudio output. Active windows wait for a new
nonzero submitted buffer, so a slow host is not mistaken for failed continuation.
The complete installed driver runs with
`node dev/scripts/live-tests/test-browser-sound-reset-live.mjs CDP_URL PAGE_URL INSTALL_URL VOICE_LABEL [LOOP_EFFECT] [SCENE]`.
It uses real Escape input, records book readiness and game-clock continuation,
and verifies the executed browser artifacts against the sealed build record.
Use a secure origin or a loopback origin for AudioWorklet support. Its negative controls run with
`node dev/scripts/tests/test-browser-sound-reset.mjs`. These checks do not establish
original output latency or physical-device parity.

The sample graph observer records setup failures in `__sessionSamples.error`
and leaves production buffer starts intact. An observer error rejects the capture;
it does not permit substituting submitted buffers for actual output. Run
`node --test dev/scripts/tests/test-session-sample-graph.mjs` for missing-worklet,
synchronous/asynchronous setup and production-start failure controls.
`node dev/scripts/live-tests/test-browser-sample-graph.mjs CDP_URL SECURE_OR_LOOPBACK_PAGE`
checks a generated tone against actual render quanta, then removes the observer's
worklet API and requires the real source's playback-end acknowledgement. It owns
and closes a disposable browser context; it does not need the install.

The graph tap arms on an explicit future sample boundary. An a-rate automated
sample-frame parameter with short, quantum-aligned epochs identifies each rendered
quantum; the worklet-global clock
is retained separately as `reportedFrame`. The automated clock rejects captures
at or beyond 2^24 sample frames, where float32 cannot represent every integer.
Missing or duplicate quanta, missing messages, malformed clock ramps and observer
failures reject the recording permanently. Setup before the armed boundary is
outside the recording. No missing samples are synthesized or discarded from the
armed interval. `test-browser-sample-epochs.mjs CDP_URL LOOPBACK_PAGE` compares
132 seconds of captured quanta with independently indexed offline output, including
an audible tone at 130 seconds and every epoch boundary.

`captureSampleGraph` in `dev/scripts/capture-sample-graph.mjs` freezes a requested
window before CDP readback and writes its exact frame/sequence/clock metadata
before admission. Rejected windows retain diagnostics and export no PCM. Admitted
windows export interleaved stereo float32 PCM without quantization. Both boundaries
are integer sample frames on render-quantum boundaries in the tap's audio context.
Use `captureSampleGraphAtEndpoint(cdp, output, observationExpression)` when the
endpoint is detected live. It clones the caller's source/clock observation and
freezes the delivered graph window in one browser task. Use the returned
`observation` for reconstruction; a later source snapshot can include playback
that occurred during screenshot or PCM readback. The observation expression must
be read-only and must not poll a stateful playback clock. This does not establish
the native admission time of a source started with a past requested timestamp.

The source observer connects an already-ready tap before native source activation.
A source can render while `start()` is still returning; attaching afterward can
miss its onset. `test-browser-source-admission.mjs CDP_URL LOOPBACK_PAGE RESULT_JSON`
exercises that race with a delayed native return and an exact generated waveform.

`sourceAdmissions` in graph receipts records the requested time and native-call
entry/return clocks in seconds. Its `frame` is a command lower bound for immediate
sources, not a measured first-consumption frame. `match()` rejects a command-only
model when an immediate source can overlap its window. An ended callback records
a conservative end-of-quantum retirement bound; it does not rewrite PCM. Actual
PCM export still requires every sample-frame/sequence/clock boundary to pass.

`test-browser-source-render-boundary.mjs CDP_URL LOOPBACK_PAGE RESULT_JSON` records
native source processing traces and generation-clock markers in an isolated
24-source control. It compares independently traced first processing with exact
PCM onset and preserves the trace beside its receipt. Concurrent new sources,
missing native processing, missing or wrong-thread generation clocks, and altered
waveforms reject attribution. The control observes both immediate commands and
future scheduling. It derives no production delay, gain or timing constant.



### Original sound-emission capture boundaries

`original-audio-capture.sh` retains an optional probe's stdout, stderr and
`hook-result.json` under the run's capture directory. A requested hook delay is
only a request. It is recorded as `hook_requested`, never as an observed
placement or sound emission. A nonzero probe exit fails the capture; an
unfinished probe is terminated when the recording ends.

Set `CYRUS_REQUIRE_HOOK_ACK=1` when admitting an emission comparison. The local
probe must print exactly one JSON object with `acknowledged: true` and a
`boundary` containing `event: "sound_emitted"`, monotonic `before` and `after`
timestamps, observed `game_seconds`, integer `frame`, `scene`, `owner` and
integer requested `effect`. The probe owns observing the real emission, rather
than polling later or echoing its requested delay. The recorder rejects missing,
failed, malformed, unfinished and post-recording acknowledgements, retaining
their diagnostics. These structural checks do not independently prove that a
probe observed the right engine event.

`CYRUS_CAPTURE_MIN_FRAME` selects the initial world-frame readiness threshold
(default 400). `CYRUS_CAPTURE_GAME_SECONDS` optionally stops a run after observed
game-clock progress; the positional duration remains a wall deadline and fails
when the requested progress is not reached. Slow movie decoding does not count
as world-clock progress. `CYRUS_STATE_TIMEOUT` bounds each reader call in wall
seconds (default 20); use a shorter bound for short diagnostic runs. Missing or
timed-out clock observations cannot satisfy the requested progress. Each launcher
invocation holds its lock for one run.

Set `CYRUS_CAPTURE_MIN_AUDIO_SECONDS` to the required emulated-audio interval
when a comparison needs a minimum retained sample span. After stopping, the
recorder validates every declared WAV frame and rejects fewer than
`ceil(required_seconds * sample_rate)` frames. This is an admission bound,
not a wall-clock stop condition. A finalized file alone does not establish
that the requested interval was captured. Generated SDL output progress cannot
substitute for this WAV sample bound.

The timeline identifies DOSBox's WAV as `emulated_mixer`. Probe wall bounds and
game-clock observations remain separate from its PCM sample clock. File flush
sizes, requested delays and wall-time scaling do not establish exact emission
sample offsets or physical-device playback. Use an independently calibrated
output recording and matched emission boundaries for that comparison.

Run `python3 dev/scripts/tests/test-capture-hook.py`,
`python3 dev/scripts/tests/test-original-capture-hook.py` and
`python3 dev/scripts/tests/test-original-startup-capture.py` for probe failure,
acknowledgement, game-clock cutoff and startup controls.

### Rustle continuity before timing or gain comparison

A real-time sink can contain emulator underruns while still producing exactly
one second of PCM per wall second. Before interpreting a book recording, check
its sample timeline against the exported installed effects:

```sh
python3 -m venv /absolute/host/analysis-env
/absolute/host/analysis-env/bin/pip install numpy==2.4.6 scipy==1.17.1
/absolute/host/analysis-env/bin/python dev/scripts/book_audio_continuity.py \
  /absolute/host/capture/audio.wav /absolute/host/continuity.json \
  --reference /absolute/host/config/cache/sounds/066.wav \
  --reference /absolute/host/config/cache/sounds/067.wav
/absolute/host/analysis-env/bin/python dev/scripts/tests/test-book-audio-continuity.py
```

Reuse an existing analysis environment when available. The tool requires signed 16-bit PCM and resamples both
inputs to 8 kHz and locates independent 100 ms reference windows. By default,
anchors require correlation of at least 0.8; at least three must span 300 ms.
Their relative delay must vary by no more than 10 ms. These are configurable
analysis admission limits, not recovered engine constants. The report retains
individual anchor times, correlations, gains and input hashes. A discontinuity
or insufficient reference evidence exits unsuccessfully and withholds shared
onset/gain estimates. Output is never overwritten. Overlapping cues, noise or
resampling can prevent enough anchors; a failure alone does not diagnose a
production audio bug. Passing establishes timing consistency at the admitted
windows, not every sample between them.

For browser acceptance, run `dev/scripts/live-tests/test-browser-book-audio.mjs` against a
private Chromium CDP endpoint and a sealed installed build:

```sh
CYRUS_BROWSER_BUILD_RECORD=/absolute/host/web/build-provenance.json \
CYRUS_ANALYSIS_PYTHON=/absolute/host/analysis-env/bin/python \
node dev/scripts/live-tests/test-browser-book-audio.mjs \
  http://127.0.0.1:9228 http://localhost:36084/ \
  http://localhost:36084/original/ /absolute/host/066.wav \
  /absolute/host/new-capture
```

The install service must expose the player's install explicitly. The driver uses
public keyboard input to open Options and return to Main, waiting for acknowledged
selection and page readiness. It records stereo PCM from consecutive AudioWorklet
quanta, the input and ready epochs, executed application/worker hashes, and the
unchanged continuity analysis. Missing graph quanta, stale build artifacts,
readiness failure and reference discontinuity reject acceptance. The output
folder must be new so a retry cannot overwrite evidence. Run the continuity
failure controls with `dev/scripts/tests/test-book-audio-continuity.py` in the same
analysis environment. This harness does not start or restart managed previews.
Append another installed WAV after the output path to require both cues, for
example effect 67 alongside effect 66. This also writes `normalized.json`.
The driver reads all references before connecting, retains exact copies and source
hashes in the evidence directory, and analyzes those copies. Runtime cache
invalidation cannot remove a reference after recording. Missing sources fail
before browser work; existing evidence is never overwritten. Run
`node dev/scripts/tests/test-book-audio-references.mjs` for retention failure controls.

`book-audio-normalize.py` accepts the same monitor/output/reference paths plus
`--input-seconds`, the acknowledged input epoch measured from the recording's
PCM start. It refines the common 8 kHz analysis grid by sixteenfold polyphase
interpolation, giving 7.8125 microsecond alignment resolution. Integer-grid
alignment can underestimate fitted gain or reject an overlapping cue when the
true onset lies between samples. The original coarse result is retained beside
the refined anchors. Correlation 0.8, three independent windows spanning 300 ms,
and the 10 ms drift limit are unchanged. The normalized report also rejects a
reference interval that extends beyond either recording endpoint, allowing one
sample of fractional alignment resolution. `reference_duration_seconds` is the
installed reference length, not a measured playback duration;
`recorded_interval_complete` only establishes that the inferred source interval
fits inside the recording. A matching middle fragment cannot admit a missing
beginning or tail. Overlap annotations show where an
admitted cue continues while another plays; they do not subtract another cue or
admit obscured windows. These are window-continuity observations, not proof of
every tail sample. Fitted gain describes the shared analysis band, not a
calibrated output device or a recovered engine volume constant. Compare measured
input-relative onsets separately from game-clock scheduling and rendering pace.

Use the same transition direction and selection, explicit input epoch and
bounded audio window on both platforms. Check every expected rustle reference
before comparing onset/gain. The browser driver retains same-epoch PCM/game-clock
samples in `clock-observations.json` and `capture.json`. With both references,
normalization reports enclosing observed game-clock bounds for each admitted
onset. It rejects missing brackets, duplicate PCM timestamps and clock resets;
it never interpolates game progress from wall time. Polling bounds do not
establish an exact cue-dispatch update. The clock observer reads the AudioContext
clock without scanning retained PCM buffers. Acknowledged page input and paced WAV duration
remain separate requirements. The capture tool retains readiness stderr in
`readiness.log` when the observer fails, so display startup failures can be
distinguished from a missing book page.

To make continuity part of the original launcher's exit status, append the host
reference WAV paths after its transition driver argument and set
`CYRUS_AUDIO_ANALYSIS_PYTHON` to the analysis environment's Python executable.
It writes `OUTPUT/continuity.json` and propagates continuity rejection while
preserving the paced recording and cleaning up its owned container. Omit
references only for capture diagnostics, not for timing/gain acceptance.


### Isolate monitor drain from emulator delivery

The book recorder requests 20 ms PulseAudio latency. Default recorder buffering
can leave a large unconsumed tail when SIGINT stops a short recording. Keep the
existing pacing and installed-waveform rejection limits; a longer or apparently
non-silent WAV does not establish continuous emulator output.

Inside a runtime already running `paced-audio.sh`, use the independent control:

```sh
python3 /host-mounted/scripts/paced-monitor-check.py /host-mounted/control
python3 /host-mounted/scripts/paced-monitor-check.py /host-mounted/rustle \
  --reference /host-mounted/installed-cache/sounds/066.wav
```

It creates a deterministic three-second stereo signal when no reference is
supplied, warms the null sink with a low-latency silent playback client, records
its monitor and plays the reference through PulseAudio. It retains admission,
playback, wall and sample durations, the exact reference hash and an explicit
PulseAudio playback volume. `--playback-volume 65536` is unity. The player PID
must appear in the retained sink-input snapshot while playback is active;
a pre-playback snapshot describes only the warmup stream and cannot establish
calibration gain. Missing or exited playback rejects the control. This measures
the PulseAudio capture segment only, not the emulator mixer or native application
volume, and must not calibrate a browser graph tap taken at a different boundary. Run `book_audio_continuity.py` on the host
against each generated monitor/reference pair to check the sample timeline.
`--recorder-latency-ms 0 --cold-sink` selects server defaults without warmup
as the idle-clock/delayed-drain control;
actual server latency constraints can make this control pass when another client
already keeps the sink active. Use a separate idle control runtime for isolation.
The warmup allows the idle null sink's existing two-second timer to expire.
All processes are bounded and evidence is never overwritten.

The finite calibration player prebuffers the complete reference. It retains
verbose negotiated buffer metrics and rejects a prebuffer smaller than the
reference, preventing shared-host client scheduling from inserting silence into
an otherwise paced monitor. The recorder still requests 20 ms latency. Pacing
compares wall/sample progress from the same admitted PCM boundary, retaining
launch admission delay separately. The 250 ms pacing and 10 ms waveform limits
are unchanged. `--streaming --producer-stall-ms 200` is a diagnostic failure
control for the old 20 ms producer path; the same interruption on the default
preloaded path must leave the waveform continuous. `--producer-stall-ms` only
interrupts the owned signal player, never the game or other processes.

For a same-rate signed16 unity calibration, run:

```sh
python3 dev/scripts/check-monitor-calibration.py CAPTURE REFERENCE.wav REPORT.json
python3 dev/scripts/tests/test-monitor-calibration.py
```

The unity checker requires the captured reference hash, admitted pacing,
unchanged waveform continuity and unit fitted gain within FFT numerical
roundoff. It rejects altered gain even when continuity passes. Different sample
rates require a separate resampler calibration and are rejected. This strict
signal-path control is not a production volume tolerance.

This isolates server/recorder behavior from DOSBox. A clean direct reference and
a discontinuous emulator recording locate the remaining fault upstream of the
monitor. DOSBox mixer prebuffer, block size, emulated CPU load and host scheduling
must be evaluated separately. The continuity analyzer sums local window energy
directly and excludes sub-unit PCM energy, so floating-point residue in a silent
tail cannot displace an audible waveform anchor. Excessive prebuffer can prevent sound entirely
when the mixer drops queued samples before reaching its startup watermark.
Emulator tuning stays in explicit local capture configurations until an installed
acknowledged recording passes both waveform and clock checks. Do not change game
cue timing or gain to compensate for an emulator delivery fault.

```sh
python3 dev/scripts/tests/test-paced-monitor-check.py
```

### Non-stalling gameplay media capture

The minimal `dev/docker/retro/Dockerfile.contact` runtime includes raster and
PulseAudio capture tools. Its entrypoint defaults to dummy audio and preserves
an explicit `SDL_AUDIODRIVER=pulseaudio`. Run the entrypoint through
`dev/docker/dev/paced-audio.sh` to create the real sink monitor before launch.
Mount a writable host `CYRUS_CONFIG_DIR` and an evidence directory, keeping the
install read-only. The entrypoint creates the configured directory and stores
its Xvfb framebuffer there, with `/config` as the fallback. Use an exclusive lock for the writable run.

Inside that runtime, `dev/scripts/gameplay-media-capture.py` records real monitor
PCM and screenshot windows without stepping or stopping gameplay:

```sh
python3 gameplay-media-capture.py /evidence/new-capture \
  --observe 'python3 /local/observe.py' \
  --trigger 'python3 /local/trigger.py' \
  --screenshot scrot --game-seconds 3 --timeout 90
```

The local observation adapter returns JSON with `ready: true`, `scene`, integer
`frame`, finite `game_seconds`, integer `elapsed_scale` in Q8 nominal ticks,
installed integer `normal_frame_rate`, `execution: "running"`, and selected
`player` state. `game_seconds` must equal the integer clock divided by 256 and
the rate. A passive reader also returns `elapsed_scale_end` from after its actor
read; an atomic boundary snapshot may omit that field. Read spans are retained,
not collapsed to an invented instant. Missing scales, inconsistent seconds and
reversed read spans reject acquisition before they can become success evidence.
The adapter must observe without stopping execution. The trigger adapter returns
`acknowledged: true` and a `boundary` captured when placement is applied. That
boundary carries the same actor/scene/frame/clock fields, integer `elapsed_scale`
in Q8 nominal ticks, installed `normal_frame_rate`, `event: "placement_applied"`
and `phase: "before_ordinary_update"`. Its `execution` may be `"stopped"` for a
single setup stop. Native `place_player` supplies this acknowledgement when its
clock and prepared world are available. Boolean-only acknowledgements and later
polling timestamps cannot establish the trigger origin. The clock at this boundary
counts completed movement updates. An adapter whose accumulator already includes
the forthcoming update must declare `clock_accounting: "includes_pending_update"`,
`pending_frame_scale`, `pending_accumulator_scale`, and `startup_remaining`.
The recorder subtracts that pending step, retains the raw acknowledgement and
normalized origin, and rejects startup or unequal accumulated/consumed scales.
Adapters already reporting completed updates use `"completed_updates"` (the default);
applying the subtraction twice changes the interval and is invalid. These rules
normalize clock phase, without changing the exact comparison tolerance.
Per-update debugger stops cannot establish natural cadence. The screenshot command receives its output path as
its last argument. Keep executable-specific adapters outside the tracked tree.

The recorder admits PCM and a baseline raster before the trigger, then captures
until the requested game-clock progress from that event boundary. The later
trigger observation remains diagnostic and cannot shift the origin. Each raster
retains both surrounding actor observations and wall/game-clock bounds, integer
`clock_scale`, installed `normal_frame_rate`, and signed `event_relative_scale`
bounds measured from the acknowledged placement. Pre-trigger baseline windows
retain negative offsets. A window is explicitly non-atomic. Gaps stay visible and are never admitted as exact
update coverage. Scene changes, clock reversal, stopped execution, unavailable
actors, silent audio and monitor pacing failure reject capture. Partial media,
adapter diagnostics and failure results survive rejection; retries require a new
evidence directory. These observations support natural-cadence investigation;
they do not replace the exact update oracle or establish pose/pixel/audio parity.

For original mixer-output attribution, `Dockerfile.capture` also builds
`sdl-mixer-capture.c`. Set `CYRUS_MIXER_CAPTURE_DIR` to a new, host-mounted evidence
directory before starting the original. The capture entrypoint loads the optional
tap with the presentation interposer. It supports one legacy SDL callback device
with stereo signed 16-bit little-endian output, at the actual device rate.
A bounded ring copies completed callback buffers; a worker writes `generated.raw`
and `generated.jsonl`. The callback never writes files or waits for the worker.
Overflow, unsupported formats, write failure and unavailable generation cursors
reject capture. The output directory cannot be reused.

The frozen presentation result then includes `pcm_generation`: completed `frames`,
callback `sequence`, generation `monotonic_ns`, and `rate`. Local screenshot
adapters pass that object into their boundary without substituting a recorder
file length. Use `--owned-frames --generated-pcm /evidence/mixer` to select this
source. The driver exports `audio.wav` between its first and last frozen callback
prefixes, without resampling, and retains event-relative game-clock windows.
It validates consecutive producer blocks, cursor identity, complete PCM,
non-silence and the existing 0.25-second pacing bound against generation time.
Recorder startup, filesystem latency and unobserved tail delivery do not define
that interval. The monitor mode keeps its original pacing rejection.

A completed callback prefix identifies generated output, rather than the physical
playback instant or a sample inside a callback. It does not establish exact
within-block game-event alignment or original/native parity. The paired
comparison still requires identical event-relative game-clock intervals.
`test-generated-pcm.py` checks discontinuities and generation/delivery separation;
`test-sdl-mixer-capture-runtime.py` exercises the real SDL callback with delayed
writing, overflow, unsupported format and missing-tap controls.

To admit two captures' clock windows before interpreting their pixels or PCM:

```sh
python3 dev/scripts/gameplay-media-capture.py --compare-captures /evidence/original /evidence/native
```

Every raster records a `pcm_frames` range of complete stereo sample frames
delivered to the recorder during its observation/screenshot bracket. The recorder
captures raw signed 16-bit stereo at 48 kHz in `audio.raw`, then wraps those bytes
in `audio.wav` without resampling. An incomplete final sample frame rejects
finalization. `pcm-windows.jsonl` retains adjacent observation brackets through
the recorder tail, including integer/event-relative clocks and file frame ranges.
Those ranges cover the complete successful recording and may overlap across an
observation's read span. `observations.jsonl` retains each observation, recorder
cursor bracket and monotonic epoch immediately, so a failed run keeps its progress.
`pcm_unobserved_tail_frames` reports delivered PCM after the last retained
observation if capture fails.

These sample ranges describe recorder delivery, which may lag mixer generation.
They do not assert a zero-latency correspondence with a game event. The output
keeps `exact_pcm_event_mapping: false`; event mapping must be established before
interpreting playback timing.

Native `schedule_input` observations
publish these fields before the input's update is consumed. The comparison
requires equal scene and event-relative game-clock intervals for every raster
and PCM window, using exact rational arithmetic. Missing PCM windows, gaps in
sample coverage and incomplete recording coverage reject admission. Missing scales and unequal intervals reject
admission. Different absolute world ages are allowed. Admission establishes only
matching clock windows. It does not establish equivalent world state, atomic
pose/pixel correspondence or exact PCM sample-to-event mapping inside a wall-clock
bracket. Those still require their own evidence.

Run the capture and explicit-audio failure controls without an install:

```sh
python3 dev/scripts/tests/test-gameplay-media-capture.py
python3 dev/scripts/tests/test-contact-entrypoint.py
```

For native capture, pass `--owned-frames` to `gameplay-media-capture.py` and use
a screenshot adapter that returns the full `capture_gameplay_frame` control
result. The driver uses the render extraction boundary returned with each PNG
instead of polling state around GPU readback. It records reply latency separately.
The adapter may pass the active stereo signed-16 recorder file as `pcm_path`.
Its cursor counts delivered frames at extraction, not samples generated by the
mixer at that game clock. This mode does not establish exact mixer alignment or
make polling-based original capture windows admissible. The paired interval gate
continues to reject unequal clock bounds without a tolerance.

The optional `dev/scripts/sdl-frame-capture.c` interposer captures an original
SDL2 software surface at `SDL_UpdateWindowSurface` or its rectangle variant.
`dev/docker/retro/Dockerfile.capture` builds an independent runtime with that
interposer. `original-rope-contact.sh` recovers and selects this source-keyed
runtime automatically before taking its per-run live-game lock. Explicit
`CYRUS_RETRO_IMAGE` and `CYRUS_RETRO_IMAGE_ARCHIVE` overrides retain their meaning.
A fresh run without `Redguard/glide2x.ovl` receives a read-only bind of the
installed `DOSBOX/glide2x_emu.ovl`; an existing run overlay is preserved. If
neither exists, the launcher rejects admission before editing configuration.
Other callers run `dev/scripts/ensure-retro-capture-runtime.sh` before taking the
live-game lock; it prints the runtime image name. The name includes a hash of the
Dockerfile, entry point, emulator configuration and both interposer sources.
A Dockerfile-specific allowlist keeps the build context limited to the capture
sources and emulator configuration. The helper retains the completed image under
`${CYRUS_DEV_DIR}/build-tools/` and restores
it after a Docker reset instead of pulling an unavailable local tag. Build and
restore diagnostics go to stderr so stdout remains usable as an image argument.
The capture image removes the packaged DOSBox network capability so non-root
launches load the interposers. File capabilities trigger secure loader execution,
which ignores these preload paths. Validate a rebuilt image with
`python3 dev/scripts/tests/test-retro-capture-loader.py IMAGE`.
Set `LD_PRELOAD=/usr/local/lib/sdl-frame-capture.so` on DOSBox only,
and set `CYRUS_FRAME_CAPTURE_DIR` to a host-mounted request directory. This does
not start a preview. OpenGL output is unsupported by this capture path.

A local probe supplies named process-memory bindings to
`dev/scripts/sdl-frame-capture.py REQUEST_DIRECTORY NEW_OUTPUT BINDINGS_JSON`.
Each binding has an integer `address` and a `size` from 1 to 4096 bytes, with at
most sixteen bindings. A dependent binding may instead supply a `pointer` object
with `field` (a preceding binding), byte `offset`, little-endian `width` (4 or 8)
and signed `addend`, alongside its target `size`. The presentation owner resolves
that pointer from the frozen preceding bytes, then reads the target. This allows
selected-object attributes and animation records to share the pixel boundary
without following an earlier polled pointer. Null pointers, address overflow,
forward references and out-of-bounds pointer slots reject capture. The complete
chain is checked again after the surface copy. Layouts and animation labels come
from the caller's verified bindings and installed catalog; none are built into
the interposer. Bindings and raw captures remain local research files.
The caller must verify its process/selected-object binding before admission.
The producer reads the bindings, copies the surface, and verifies the bindings
again on the presentation thread. Changed or unreadable bindings fail capture.
The worker writes the frozen BMP and result asynchronously. PNG conversion reads
that BMP, never the live window. Results identify the presentation sequence and
thread separately from the game's ordinary update counter. The request directory
permits one caller and the producer retains at most one copied surface/worker.

Before scheduling a counterpart, select actual retained presentation receipts:

```sh
python3 dev/scripts/gameplay-media-capture.py --plan-presentations ORIGINAL_CAPTURE COUNTERPART_CAPTURE
```

The planner normalizes each acknowledged placement origin and compares exact
rational event-relative times. It returns shared point receipts with source
row/pixel references and absolute counterpart clocks. Extra observations do not
change the selected boundaries. Missing counterparts are listed explicitly;
unrepresentable clock values are never rounded. Duplicate clocks and polling
brackets cannot identify a presentation and are rejected. A plan with fewer
than two shared points cannot define a paired window. Planning neither compares
pixels nor admits PCM parity, and does not replace `--compare-captures` or its
pacing/continuity gates. A proposed absolute clock without an observed counterpart
is an acquisition requirement, not evidence that the counterpart presents there.

For an exact planned boundary, pass `--at-clock FIELD VALUE`, or supply
`at_clock={"field": FIELD, "value": VALUE}` to the Python `capture` function.
The field must bind an unsigned little-endian 32-bit monotonic clock. The
presentation owner leaves the request pending while that clock is below the
requested value. It captures only equality; a skipped value, reset followed by
expiry, or expired deadline produces no accepted raster. The deadline uses the
same host monotonic clock as the producer. This schedules acquisition without
stopping or changing simulation updates. The probe must derive the absolute
value from the acknowledged placement origin and requested event-relative scale;
it must not round a missing boundary or reuse a late completion.

The media driver's `--owned-frames` adapter may return this boundary with
`event=render_frame`, `phase=sdl_surface_present` and its `render_frame` sequence.
Repeated presentation sequences fail admission. An optional recorder cursor
counts delivered stereo signed-16 frames at presentation; it still does not map
samples to mixer generation. Exact original/native windows must match before
interpreting pixels or PCM as a gameplay comparison.

For bounded playback acquisition, pass `--progress FIELD TICKS --timeout SECONDS`.
This retains each owned presentation and writes `complete.json` only after the
bound playback clock advances by the requested ticks. Frozen clocks, reversed
clocks/sequences and exhausted budgets fail without a completion receipt. Raw
captures and incremental `progress.json` remain available after failure. Bind the
actual movie decoder ordinal for cinematics: the gameplay clock can remain
stationary during playback ([playback clock](https://github.com/michidk/redguard-preservation/pull/315)).
Never convert wall duration into a movie frame number.

With both SDL probes loaded, `--require-pcm` requires a committed generated-PCM
cursor at every presentation and rejects missing generation, backwards cursors
or a changed sample rate. Completion also requires the generated cursor to advance.
Use `--minimum-pcm-frames FRAMES` with `--require-pcm` to retain the sample span
needed by the planned waveform comparison as well as the requested game-clock
progress. The completion receipt records the actual frame span and sample rate;
a short audio interval cannot pass merely because the game clock advanced.
The retained cursor is a callback-generation prefix,
not DAC position. Each result also retains the original SDL surface format,
channel masks, pitch and dimensions before conversion to RGB24. These describe
the capture boundary; upstream renderer quantization must be established
separately. Converting a surface to RGB24 does not prove that its source had
24-bit color precision.

Run the binding controls with `python3 dev/scripts/tests/test-sdl-frame-capture.py`.
The runtime control compiles `test-sdl-frame-capture.c` against SDL2 and runs
`test-sdl-frame-capture-runtime.py FIXTURE_EXECUTABLE INTERPOSER_SO FAILED_BACKEND_SO`. It requires
real SDL2 and Pillow. It verifies capture through the public surface API, then
changes the clock and pixels before asynchronous delivery, and rejects unreadable
bindings, skipped scheduled clocks and expired requests. The scheduled positive
control ignores an earlier red frame and retains the green frame at the exact
requested clock. Without the interposer, the same caller produces no accepted capture.

Compile the failure backend from the same C fixture with
`-DFAIL_PRESENT_BACKEND -shared -fPIC`. Its rejected presentation call verifies
that a copied surface cannot acknowledge a failed backend presentation.


### Authored browser speech lifecycle

`dev/scripts/run-authored-speech-browser.py RUNTIME INSTALL FIXTURE OUTPUT`
runs the installed browser game in an isolated headless context without starting a
managed preview or invoking Cargo. Build and seal `cyrus-web` first through the
shared queue. `RUNTIME` must be a host directory under `/home/vibepod/workspaces`;
it retains the per-run lock, configuration mount and server log. After an image
reset the launcher restores `chrome-image.tar` there, or pulls the pinned image
when no archive exists. It never removes an unowned container.

Keep the fixture and all results local. Its JSON fields are `scene`,
`destination`, `placement` (`x`, `y`, `z`, `heading`, in public placement units)
and `minimum_lines`. Select two distinct installed worlds and an authored
conversation whose initial exchange reaches a topic menu; derive the placement
and expected line count from that install and existing original observations.
The driver uses ordinary Use and walk/run skip input, public scene admission,
script inspection, public session capture and actual WebAudio graph quanta.
New-world ambience remains valid: retirement checks compare old playback entities
and the interrupted source identity, rather than requiring global silence. It records the initial
exchange, interruption, world teardown and fresh speech ownership, with subtitle
screenshots at 640 by 480. Output directories cannot reuse prior run receipts.

The launcher relays the installed service to browser loopback. A bridged HTTP
URL can lack secure-context AudioWorklet support even when Chromium accepts an
insecure-origin launch flag; the driver rejects that setup before installation.
The graph tap and PCM checks are shared with the session/sample acceptance tools.
Already mixed buffers may drain after retirement. A software WebAudio graph is
not physical-speaker parity. The dialogue ownership assertions follow
preservation's [dialogue and teardown rules](https://github.com/michidk/redguard-preservation/blob/main/docs/engine/sound.md).

Run `node --test dev/scripts/tests/test-browser-authored-speech.mjs` for stale-owner,
retained-sample, stale-presentation, generation and insecure-origin failure controls.

Pass `--driver music` to the same launcher for installed world-entry CD acceptance.
Its local fixture contains `scene` (numeric installed identity), `alias` (the same
world's map stem) and `destination` (a map stem assigned a different CD track).
The driver holds real destination asset reads to separate request-time retirement
from world publication. It checks uninterrupted same-track playback, retirement
and actual graph silence while destination admission is held, then a fresh source
whose stereo graph matches its installed CD buffer after publication. A dormant
revisit must retire the destination source, admit fresh music and
retain that source on another same-track visit. Each graph window contains 8,192
consecutive frames, retained as interleaved stereo float32 little-endian `.f32le`
files beside the source/clock metadata. Retain failed-before receipts separately;
prior output directories cannot be reused. This tests software WebAudio output,
not physical-speaker parity.


Set `scenario` to `restore` in the local music fixture to exercise diagnostic CD
ownership instead of the world-entry transition comparison. The driver enters and
leaves installed F10 credits, saves stopped CD ownership through the public session
API, and verifies that loading it preserves silence. It then holds destination
reads, supersedes that request with the original world, releases the stale reads,
and checks fresh music plus continued ownership. A final active save/load must
retire the old output and admit the restored track. Each stage retains its PCM
and metadata separately. These diagnostic saves restore exact runtime ownership;
original-style book saves keep their existing world-selection policy.

### Installed cinematic generation and presentation capture

`node dev/scripts/capture-cinematic-boundaries.mjs CDP_URL EXPLICIT_INSTALL_MOVIE_URL
NEW_OUTPUT_DIRECTORY MIN_END_FRAME INSTALLED_AUDIO_RATE [SKIP_AT_FRAME]` records the production browser
path in a disposable browser context. Set `CYRUS_BROWSER_BUILD_RECORD` to the
sealed build receipt; executed main/worker artifacts are checked against it.
Use the movie export's audio rate and an
explicit install URL. The caller owns runtime recovery, the host-mounted config,
a per-run lock and container teardown. Capture ends after the requested movie
progress with nonzero audio in the final observation window; a silent tail cannot
prove waveform equivalence. This tool does not start a preview. An optional skip frame sends one public Escape
press before the later endpoint, exercising the installed forward-skip path.
Screencast delivery order is asynchronous PNG encoding completion. Chromium's
`monotonicTimestamp` is the captured frame's expected-display `reference_time` in
TimeTicks seconds, not a physical scanout acknowledgement. The presentation
receipt keeps every raw timestamp and arrival sequence, lists all arrival
reversals, and assigns a separate expected-display sequence. Missing clocks,
duplicate clock/identity pairs and altered image pixels still reject admission.
Do not use CDP session IDs as frame sequence numbers.

The observer retains the actual installed worker `.movie` metadata, including
MENU.INI subtitle intervals/text and REDSEL glyphs/palette, together with live
menu preferences. The independent image oracle applies vertical expansion,
scanlines and subtitle composition using those values. Its composition hash is
part of the receipt. Missing composition metadata cannot fall back to a bare
video oracle. Raw capture and composed reference pixels are never masked.

The capture freezes PCM and drains tracing before running the image oracle,
then releases the application page. Trace export uses bounded encoding rather
than one aggregate JSON string. Presentation acceptance requires `--align`
automatically. For offline captures, pass `--align` to
`cinematic-presented-frames.py` to require native trace boundaries for the
production movie-clock calls bracketing each
identified image. The receipt records both call intervals and picture-age
bounds. These measurements do not identify physical display or DAC latency and
must not be converted to a compensating playback delay.

Set `CYRUS_CINEMATIC_ACCEPTED_CANCELLATION` to a previously admitted capture
directory to reuse its exact cancellation phase and boundaries during a separate
presentation run. The driver revalidates its retirement and PCM, records their
hashes, and sends a public Escape without the diagnostic clock hold. This new
seek supplies presentation evidence only; it does not replace active-bank
cancellation coverage.

For skip acceptance set `CYRUS_CINEMATIC_PRESENTED_WINDOW` to an independent
`movie_window` export containing early images and the destination endpoint.
`FRAME_COUNT` and `FIRST_FRAME` can retain a small late window after decoding the
prefix. Combine reference windows without changing their movie frame numbers.
The endpoint requires an exact identified compositor image at or beyond the
requested frame; published status alone cannot finish the recording. Passing the
last independently exported frame without identification rejects the run. The
reference uses the captured subtitle/scanline presentation state; raw
decoded pixels cannot establish equivalence to an image with subtitle overlays.

The diagnostic launch arms both sample and source observers and waits for a
validated rendering quantum before invoking production playback. The real play
call establishes the playback origin; observer failure still calls it once but
invalidates capture. `trace-completion.json` must report no lost events, and
`trace-coverage.json` requires creation, explicit stop, acknowledged retirement,
seek dispatch and final graph boundaries. Missing evidence is rejected.
Retired diagnostic branches drain through an acknowledged rendering endpoint
and disconnect, preventing inactive taps from exhausting long-seek traces.
A late retirement acknowledgement cannot extend an already frozen endpoint.

The skip trigger waits for an actual source bank with connected rendering input
and remaining scheduled samples. A diagnostic-only audio-context suspension holds
those owners across public input transport. Trusted-input resume requests for
that context are deferred until the real seek has stopped the bank; other
contexts and production handlers are unchanged. This controlled hold is
cancellation coverage and must not be used as normal cue-cadence evidence.
Source taps use an independently automated clock branch and precede the mixed
tap, so suspension cannot strand a source observation behind an already captured
mixed quantum. Native endpoint acknowledgements are emitted once.

After public seek dispatch, destination animation is held while native stops
retire and each source port acknowledges its exact drain endpoint. The driver
persists `cancellation-phase.json`, `cancellation-trace.json`, native boundaries
and `cancellation-phase-result.json` before releasing destination decoding. A
failed phase stops acceptance immediately. These short phase receipts survive a
later runtime reset; an interrupted continuation remains unaccepted. Final
continuation still requires continuous PCM and independently presented frames.

A skip run additionally requires sources owned at actual seek dispatch, native
stop requests within that dispatch and acknowledged retirement before new PCM.
Obsolete source PCM at continuation rejects acceptance. An empty source bank
rejects queued-cancellation acceptance even if continuation PCM matches exactly;
`seeks` in `generation.json` retains the actual bank and context-clock bounds.

The observer records each source's actual rendering input and native first
processing, with shared sample-frame clocks. Initial unobserved sources and
retired sources lacking native ownership require an acknowledged retirement
before a mixed-PCM comparison. Each source port drains through the fixed endpoint
before its PCM is copied; the requested tail is never shortened. Missing quanta remain
errors. A source's first diagnostic input can follow its first native processing;
those boundaries are kept separate. `generation.json`, `boundaries.json` and
`mix-comparison.json` retain that evidence. A transparent wrapper retains actual
returned `movieTime` values and trace brackets without adding playback-clock polls.
Source receipts retain packet timeline positions and explicit playback durations.
Admission rejects an audio cursor beyond decoded video even when the returned
movie clock was clamped to hide that overshoot.

Compositor PNGs and their swap clocks are separate from published movie status.
Run `python dev/scripts/cinematic-presented-frames.py CAPTURE_DIRECTORY
INSTALLED_WINDOW_DIRECTORY RESULT_JSON` with Pillow available to identify them
against an installed `movie_window` export. Identification requires exact RGBA
bytes after the movie's vertical bilinear expansion. Identical pictures retain
all possible frame identities. Loading pictures or advancing status alone cannot
admit a cinematic comparison. These tools establish capture boundaries; complete
original/native/browser timing parity still requires matching runtime recordings.

### Original cinematic raster oracle

`dev/scripts/cinematic-original-raster.py DECODED_IMAGE STATE_JSON PRESENTATION`
compares the entire original 640×480 movie raster with an independently decoded
installed image. It requires Pillow and NumPy. The state file supplies the
observed texture padding colour and ordered `draws`. Each draw supplies its
`source` rectangle `[x,y,width,height]`, power-of-two `backing` dimensions,
exclusive clipped `destination` rectangle, integer-pixel setup `anchor`, and
signed 32.32 texture-coordinate pairs `start`, `dx` and `dy`. Obtain this state
from the renderer boundary independently of the image being tested. The tool
never fits gradients, moves anchors or masks mismatching pixels.

The software Voodoo profile wraps through padded texture backing, retains four
fractional filter bits, floors both bilinear stages and stores dithered RGB565
before expanding to the captured RGB surface. Supply the actual raster clipping
bounds. A capture-runtime clipping defect belongs in that explicit state, not
in cyrus's production renderer.

For subtitles, pass `--subtitles INSTALLED_MOVIE_METADATA` and supply `frame`,
`subtitles_enabled`, `subtitle_right` and the complete eight-bit
`subtitle_palette` in the state file. Capture the selected palette during glyph
drawing. A palette read after movie drawing has finished can already have been
restored to the movie palette. The oracle shares installed glyph layout with
the browser presentation observer, but applies integer source/destination
blending, framebuffer dither subtraction and RGB565 storage independently.
`--output IMAGE` retains the reconstructed image. Any changed pixel, including
the last pixel beyond the former decoded-prefix check, fails admission.

Run its synthetic failure controls with
`python3 dev/scripts/tests/test-cinematic-original-raster.py` and the existing browser
composition controls with `python3 dev/scripts/tests/test-cinematic-presented-frames.py`.

### Interrupted runtime probes

Bounded comparison drivers can use `dev/scripts/probe-checkpoint.py` to retain
readiness, diagnostic clock progress and acknowledged ordinary boundaries in a
host-mounted evidence directory. Hold a per-run lock while writing. Include the
scene, input schedule, source identities and exact target scale in the fixture
identity passed to `Run.start`; record each readiness observation before input.
Call `register_job` with a path on that mount to retain the probe's process identity.

After interruption, run `python3 dev/scripts/probe-checkpoint.py <receipt.json>
--pidfile <container-path-to-job-receipt>`. Exit 3 identifies a missing/stopped
container or lost probe process; Docker availability errors remain errors.
Attach to a live attempt rather than launching another. Restart an incomplete
lost attempt from its fixture with `restart=True`; its old receipt is preserved
and its new clock starts at zero. This does not restore a pose into a new world.
Reuse accepted acquisition receipts without rerunning their completed stage.

Boundary receipts reject update gaps, changed generations and inconsistent
consumed scales. Diagnostic polling cannot satisfy the target. Acquisition
acceptance requires the exact declared scale; gameplay comparison still needs
matched original/native inputs, placement, timing and outcome evidence.

For exact counterpart acquisition, `dev/scripts/probe-clock.py` proposes a common
integer-scale endpoint from contiguous measured original/native boundary arrays.
Measure a steady tail before arming input; pass the installed normal frame rate
and a bounded minimum duration in Q8 nominal ticks. The plan uses the least common
multiple of the observed steps, rather than assuming that a fixed update count
always consumes the same game time. A steady measurement proposes a candidate;
`validate` must still check every executed interval and the final endpoint.
A cadence change, update gap or skipped endpoint rejects the comparison. The tool
never changes frame scale or interpolates an unavailable boundary.

When measurements change during execution, `pair_observed` selects shared elapsed
scales only from the two complete acknowledged receipt sequences. Both sequences
must start at their declared zero-scale input origins. A required endpoint absent
from either sequence stays rejected; an earlier shared point establishes only
that shorter interval. Matching elapsed time alone does not prove matching poses,
platform phase or complete action continuation.

For changing cadence, use `probe-clock.py`'s `Admission` at the input-owning
boundary or the native `acquire_input` control command. Supply actual counterpart
endpoints rather than converting a steady measurement into a future update count.
`Admission.observe` consumes contiguous zero-origin receipts and chooses the first
actually shared endpoint at or beyond the requested duration. The native command
records every boundary while holding the key, then releases before input sampling
at an exact member of the supplied endpoint set. Endpoint exhaustion is a rejected
acquisition. Do not substitute the last earlier match for a skipped later endpoint.

A host checkpoint fixture may declare `target_scales` as a bounded, strictly
increasing set of positive counterpart endpoints instead of one `target_scale`.
Acceptance still requires an exact observed member and records
`accepted_target_scale`. Supply `next_scale=None` only for a terminal boundary
whose following step was not captured; another boundary cannot follow it.
This avoids inventing a future step in a completed acknowledgement.

### Retaining completed acceptance stages

`dev/scripts/acceptance-stage.py` retains command logs and source-bound completion
receipts in a host directory. Pass every source/configuration input with `--input`,
relevant environment names with `--environment`, optional retained artifacts with
`--output`, and the command last after `--command`. A stage is reusable only after
successful exit with unchanged inputs and intact log/artifact hashes. Interrupted
or failed attempts restart their setup; a retained PID or partial output is never
evidence of success. Keep these directories under ignored local state and include
toolchain configuration among the inputs. Run its controls with
`python3 dev/scripts/tests/test-acceptance-stage.py`.

Add `--retain-outputs` to preserve explicitly declared generated files beside
the stage receipt. This addresses a completed build whose files disappear with
an ephemeral target directory. Missing outputs can then be restored without
rerunning the command, but only with the same command, declared inputs and
environment, an intact success log, and verified retained file hashes and modes.
Existing changed outputs are not overwritten by restoration; they require the
command to run again. Default receipt behavior is unchanged without this option.

Retention uses hardlinks on the same filesystem and private streaming copies
across filesystems. Each file is verified and published atomically before the
success receipt. A failed or interrupted retention cannot publish completion.
Choose only the executable/component outputs needed for the task, not whole
profiles, dependencies, install trees or archives. Keep the stage directory on
persistent host storage outside the install. Retained bytes are checked again
before restoring, including executable permissions. Restoration transports a
completed output; it does not authenticate hosted artifacts, transfer installed
test acceptance to another runtime, or replace source/ABI/fixture admission.

### Recovering native compilation after a reset

For a full native acceptance build, set `CYRUS_NATIVE_CHECKPOINT_DIR` to an ignored
host directory and run `dev/scripts/build-native-recovery.sh /host/path/cyrus`. The output
must be named `cyrus`; it can live directly in the checkpoint directory to avoid
keeping a second executable copy. The script requires hauler and preserves the
inherited Cargo target directory. The queue lane covers target restoration,
compilation and checkpoint recording together; restoration cannot overlap another
queued Cargo build. Completed Cargo units are retained as they are
reported, using the same hashed unit recovery as browser builds. Restoration
never replaces existing shared compilation files; Cargo checks their freshness.
Unit archives stream directly from completed compiler outputs without retaining
another uncompressed copy. Capture hashes the archived bytes and rejects an output
that changes while being read. The completion receipt is written after archive
compression and flushing succeed, then the whole unit is published by atomic
directory rename. Failed capture preserves previous units and live build outputs;
interrupted staging directories are not restoration candidates.
Before compilation, the recovery lane invalidates
local-package fingerprint records so a shared target cannot substitute another
checkout’s local code or embedded shaders. Compiled artifacts and dependency
outputs remain in place. Older executable seals from before this freshness
boundary are not reused.
Cargo events spool to the host independently of unit compression. A successful
Cargo exit seals the final executable before waiting for the unit archive backlog,
so slow checkpoint compression cannot defer executable retention. The wrapper
still waits for the recorder and reports recorder failures.
The final executable retains its permissions and is reusable only with matching
source, compiler, Cargo and build environment. A failed/interrupted build cannot
publish a final executable checkpoint. Run the reset/recovery controls with
`python3 dev/scripts/tests/test-native-build-recovery.py`.

Crate tests can retain completed compilation units through the same queue lane:
set `CYRUS_NATIVE_CHECKPOINT_DIR` to a persistent host directory, then run
`bash dev/scripts/build-native-recovery.sh --test cyrus-render [test_filter]`.
Pass `REDGUARD_DIR=/absolute/path/to/Redguard` explicitly for install-backed tests.
For a library-only regression, use `--test-lib PACKAGE [test_filter]` instead.
It passes Cargo `--lib`, so unrelated integration-test executables are not compiled.
This focused run does not replace `just verify PACKAGE` before landing a package change.
The optional filter selects tests using Cargo's ordinary name filtering. Test
recovery restores compilation units with matching source and toolchain inputs,
but always executes Cargo's tests again. It preserves a failing test's exit
status and never publishes a capture executable or an executable provenance seal.
Use a separate checkpoint directory for test runs and executable builds.


`just run-native` uses this recovery path and mounts the retained executable
read-only. Its default is `${CYRUS_DEV_DIR}/build-tools/native/cyrus`; set
`CYRUS_NATIVE_EXECUTABLE` consistently for launch and matched capture to change
it. Every successful build or restore writes adjacent capture provenance.
Capture verifies the current source and executable hash against the running
container, so an old executable cannot borrow a new build record.

### Original logbook raster reference

`dev/scripts/original-logbook-reference.py` admits a synthetic reader reference
in an already running original-game container. Use a separate writable run copy,
a host-mounted config/output directory and a per-run lock. Its local-only state
reader must return `frame`, `suspended`, `log_binding`, `log_list` and `keys`.
Executable-specific memory layouts stay under local research storage.

The tool waits for gameplay clock progress, writes `7,RASTER REFERENCE` into the
run copy's journal after New Game has cleared it, refreshes the emulator's drive
cache, and releases L as soon as the reader consumes the opening press. A long
held press can rearm through keyboard repeat and close the reader. The tool
rejects a missing reader and verifies that the modal state survives capture.
Pass the container's screenshot command after `--`; use its normal screenshot
readback and exclude the DOSBox menu from the game viewport. A memory admission
receipt does not replace checking the captured image.

```sh
python3 dev/scripts/original-logbook-reference.py \
  --container cyrus-owned-reference --run /absolute/host/run \
  --reader /tmp/local-logbook-state.py --output /absolute/host/receipt.json \
  -- scrot -o /config/logbook.png
python3 dev/scripts/tests/test-original-logbook-reference.py
```

**Verified:** the original accepts scan 38 and consumes the opening press; with
the run-local journal visible, its reader suspends the gameplay clock. The native
reference should use the same text in its config directory's `logbook.json`.

**Verified:** original runtime copies need a writable `Redguard/maps` directory: world changes
write per-world `.TSG` state there. The runtime preparation helper replaces a
linked maps directory with a local directory containing links to the installed
map assets. Generated `.TSG` files stay in that runtime copy. The install remains
read-only, and subsequent preparation preserves the run's saved world state.

### Resuming installed artifact acceptance

`dev/scripts/resume-artifact-digest.py` authenticates an immutable Actions ZIP
without retaining the archive bytes. Supply an API-derived identity JSON containing
`artifact`, `run`, `size` and `sha256`, a private file containing its current signed
download URL, and task-owned checkpoint/result paths. It checkpoints the numeric
OpenSSL SHA256 state after each exact HTTP range. A checkpoint is not acceptance:
only a completed whole-archive digest match produces a result. Keep signed URLs
and checkpoints outside tracked files. The consumer requires Linux OpenSSL's
public SHA256 API; it fails when that API is unavailable.

`dev/scripts/installed-bundle-runner.py` consumes that completed digest receipt
and authenticates the original manifest/source provenance against explicit
`--commit` and `--tree`. Its task directory contains `artifact-identity.json`,
`artifact-digest.json`, `download-url.txt` and the exact source in `source/`.
Byte-range downloads retry transient transport and service failures at most three
times. Each retry retains the exact requested range and validates its full response;
malformed or incomplete ranges still reject. An expired download capability can
be renewed once through the managed API for the same immutable artifact.
Pass the read-only install and original-save directory explicitly. Keep task
output in storage visible to the Docker daemon; a local worktree path may cross
a symlink into storage the daemon cannot see. The runner checks the source bind
against its exact Cargo manifest hash before any harness launches. It records
original-manifest and selected-projection hashes for each harness, retains raw
hash-verified native companions/runtime libraries once, and hardlinks task-owned
copies into a fresh read-only target mount. The runtime image is resolved to its
immutable ID; loader receipts are reusable only for that image, manifest and raw
hash. Each harness gets its own live lock, explicit install/config/save/TMPDIR
mounts, loader and libtest enumeration checks, and a durable result. Result/log
hashes and all binding inputs must still match before a completed harness is
reused. Completed receipts are fsynced and atomically renamed, then their directory
is fsynced before that harness's generated target is removed. Failed or skipped
installed tests produce no accepted receipt. Package filtering is partial
acceptance; omit `--package` for the complete exported harness census. Doctests and
isolated mod manifests still require their separate Cargo verification receipts.
When changing media layouts, the runner removes obsolete, untracked, empty
`game.gog` and `game.ins` bind placeholders from its source checkout. It verifies
all source blobs and rejects nonempty files or symlinks before removing either
placeholder. Installed media and tracked source files are preserved.
The explicit retained original-save group is also mounted read-only under a
complete fixture install exposed through `REDGUARD_ORIGINAL_SAVE_INSTALL`.
The fixture view binds the linked game data read-only, then overlays its existing
`SAVEGAME` directory with the selected read-only slot group. The linked install
must already contain that directory; the runner never creates it there. This
supports both complete-install resolution and save-listing/import checks
without copying resources or writing slots into the linked installation. The
install and selected save-group sources are bound into the receipt.
Pass `--test-threads 1` to run every test in each harness serially when concurrent
asset-heavy tests exhaust their individual loading deadlines. The default retains
libtest concurrency. The worker count must be positive and is part of the receipt
binding, so changing it requires a new run. This option never filters tests.
