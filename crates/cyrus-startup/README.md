# cyrus-startup

Gameplay information shows the running Cyrus version alongside original format
versions. Credits cover the entire window in black, including widescreen margins.
Direct settings shortcuts return to gameplay on Escape. Storage hosts publish
`QuickSaveCompleted` only after a successful F9 write; startup defers its half-second
confirmation until gameplay owns the view, preserving an intervening book visit.

Everything the player sees before and around gameplay: the 3dfx splash, the
title, the book menu and its settings, Save/Load pages, cinematics, world-entry
loading screens and fades, the logbook reader, the examine view, task GXA
overlays, the death "last game" dialog and the F1/F10 information and credits
screens. Native (`cyrus`) and browser (`cyrus-web`) hosts share it. It depends on
`cyrus-assets`, `-world`, `-game`, `-script`, `-text`, `-audio`, `-media`,
`-app` and Bevy, and must not depend on `cyrus-render`. Installed parsing and
the rules it implements belong to redguard-preservation.

## Modules

**Verified:** Continue and Load approach the book's gameplay snapshot using the
camera path in preservation's `engine/menu.md` before handing control back to
the world or storage host. A rejected load restores the settled book pose.
Saved-screen loading retains the picture and cuts to the restored world;
destination-artwork entry retains its black loading/world fades.
The native original-save host retains `SavedSessionLoading` through baseline
preparation and internal book states, completes it after publication, and removes
it on rejection. Its saved picture stays visible until a published gameplay frame.

| Module | Responsibility |
| --- | --- |
| [lib](src/lib.rs) | `StartupPlugin`, `StartupPresentation`, `StartGame`, `WorldLoadRequest`, `QuitRequest` |
| [title](src/title.rs) | Runtime version/status lettering over one cached title background |
| [splash](src/splash.rs), [loading](src/loading.rs) | Live GPU 3dfx splash; title shown until menu/world assets are ready; world-entry loading screen |
| [preparation](src/preparation.rs) | Native `LoadingPlugin`: startup preload and headless parser-coverage scan |
| [menu](src/menu.rs) | Book menu data and state from `MENU.INI`: entries, layout, widgets, action IDs, `MenuContext` |
| [book_scene](src/book_scene.rs), [book_motion](src/book_motion.rs), [menu_raster](src/menu_raster.rs) | The book as a 3D scene, its authored turns and camera paths, CPU-painted page textures |
| [view3d](src/view3d.rs) | Shared lit material for installed model views (book, logbook scrolls, examine) |
| [settings](src/settings.rs) | Book preferences and key bindings applied to input and audio |
| [save_load](src/save_load.rs), [last_game](src/last_game.rs), [confirmation](src/confirmation.rs) | Slot pages and host storage requests, death dialog, mini-confirmation input and pixels |
| [movie](src/movie.rs), [movie_native](src/movie_native.rs), [movie_stream](src/movie_stream.rs), [movie_raster](src/movie_raster.rs) | Smacker playback: shared rules, native decoder, browser streaming, frame composition |
| [logbook](src/logbook.rs), [examine](src/examine.rs), [overlay](src/overlay.rs) | Logbook reader, examine view, `ViewGXA`/`AnimateGXA` overlays |
| [information](src/information.rs), [credits](src/credits.rs) | F1 version screen, F10 and ending credits |
| [fade](src/fade.rs), [gamepad](src/gamepad.rs) | World-entry fades; gamepad buttons mapped to keyboard keys |

## Usage

Reopening a Save/Load shortcut consumes any prior host completion before refreshing
the slot list. A refresh waits for an in-flight operation rather than leaving the
new page empty when restoration completes across the menu boundary.
A successful slot-list refresh does not dismiss a preceding load rejection;
the failure remains visible until the player changes the selection or page.

```rust
app.add_plugins(cyrus_startup::StartupPlugin);
// Skip the splash but keep required preparation:
app.insert_resource(cyrus_startup::StartupPresentation::without_splash());
// Native only: asset preparation and headless parser coverage.
app.add_plugins(cyrus_startup::LoadingPlugin);
```

- World-entry fades remain black until the retained game main-loop counter exceeds one; a diagnostic counter restarted on restore does not determine this boundary. Each subsequent admitted fade step consumes `measured_nominal_ticks | 1` ticks before the gameplay warmup override and restarts clock warmup, including the clearing step, following preservation's startup rules. Observation-only frames leave the fade and clock unchanged.
- Loading fades publish their initial 12/256 step before consuming subsequent host intervals. At one nominal tick per update, all 22 steps are retained without single-precision accumulation skips; the installed minimum FPS caps a long update.
- Script and console `SceneRequest` reloads enter the installed loading artwork and fades before world preparation; their marker, wrapped heading and same-world reload semantics are retained. Ready caches complete the artwork fade-in before fade-out, with no simulated load delay.
- `StartGame` selects world-entry loading presentation; `WorldLoadRequest` enters
  a world (WORLD.INI ID or map stem) at marker zero through the same loading path.
- `MenuState.entry` records the observed New Game handoff and installed world/marker. Successful Introduction completion and explicit movie skipping have distinct routes. Loading-artwork paths clear the record, including same-world scene reloads. This records a handoff, not completed semantic admission.
- `MenuState` exposes menu status to control; `QuitRequest` asks the browser host
  to close its tab. Installed action codes become `MenuAction` at the asset boundary;
  `MenuPageId` identifies book pages and transitions. Both retain their numeric cache
  and control representations, including explicitly unavailable actions.
- The book render target uses the physical window extent on its first publication and follows later window resizes. The initial camera projection and display sprite fit that extent, and the camera and model frames use the current authored book motion pose. A far-depth backdrop continues the installed tabletop texture beyond its finite model at wide or tall aspect ratios; its projective coordinates follow the active camera while the authored meshes and their texture density remain unchanged.
- Slot provenance distinguishes native saves from read-only original entries. Original entries appear only on Load and submit a distinct `ImportOriginal` request, with the supported-subset warning visible in the book. Native hosts prepare the saved world when necessary, then import into its matching native-session baseline; the browser rejects installed-slot requests explicitly.
- Book entry preloads the slot catalog, including painted rows on inactive pages. Save and Load retain independent, bounded page indices; Left/Right changes pages only while a slot row is selected. Load shows nine rows per page. Save starts with New Save plus eight native rows, then nine native rows per page. Reserved automatic slot 1 is hidden from both manual lists. Header arrows use the installed selected font, and normal small-font labels retain their configured indexed alpha treatment.
- Save descriptions with unsupported non-ASCII encoding display an explicit slot-numbered placeholder. The original metadata and load identity remain intact, and an inactive row cannot make the whole book unavailable. This is error presentation, not an original-description decoding rule.
- `GameplayCaptureRequest` queues one `GameplayScreenshot` before book rendering
  for native PNG thumbnails.
- Hosts serve book storage requests through the `SaveLoadHost` and
  `LastGameLoader` resources; the session itself is captured and restored by
  [cyrus-session](../cyrus-session/README.md).
- `LogbookPlugin` and `OverlayPlugin` also work without `StartupPlugin`.

Launch flags (`--skip-startup`, `--scene`) and controls are in
[SETUP](../../docs/SETUP.md) and [PLAYING](../../docs/PLAYING.md). The shipped
title artwork is an accepted difference, see
[DIFFERENCES](../../docs/DIFFERENCES.md#title-artwork).

## Notes

- Startup, loading and book notices use a viewport-bounded, scrollable diagnostic
  panel with selectable details and a Copy details button. It does not depend on
  installed fonts. Native reports identify the configured log folder (including
  `--log-dir`) or disabled file logging; browser reports point to its console.
  Recoverable save/menu errors preserve the book and loading errors retain
  Escape recovery. Fatal child exits still use the launcher's local support bundle.

- Menu content comes from `MENU.INI` through rgpre, following preservation's
  [book-menu rules](https://github.com/michidk/redguard-preservation/blob/main/docs/engine/menu.md).
  Do not duplicate entries, labels or action IDs in Rust.
- The book, logbook scrolls and examine view are real meshes under a perspective
  camera. Texture filtering and RGB565 dithering follow preservation's
  [sky](https://github.com/michidk/redguard-preservation/blob/v0.12.5/docs/engine/sky.md) and
  [fog](https://github.com/michidk/redguard-preservation/blob/v0.12.5/docs/engine/fog.md#integer-precision-and-framebuffer-dithering)
  rules; dialogs keep their original 4:3 coordinates.
- Modern textures clamp non-repeating book material axes to their edge texels,
  removing wrapped-edge seams. Authored repetition, including the table, remains
  unchanged. Faithful textures retain the original wrapping; switching modes
  updates the open book without reloading or modifying the installed artwork.
- Examine model caches belong to their gameplay panel; leaving and re-entering gameplay republishes the model even when its item and pose are unchanged.
- Examine scenes refresh when the loaded world lighting or palette changes, even at an unchanged item pose, following preservation's [examine view rules](https://github.com/michidk/redguard-preservation/blob/v0.12.5/docs/engine/hud.md#examine-view).
- The reader stores paper, lettering and scroll fragments with the published ordered RGB565 framebuffer precision before presentation; its CPU storage helper lives in `cyrus-assets::framebuffer` and is shared with HUD artwork.
- The standalone logbook retries scroll publication when 3D asset stores arrive after its paper; a cached paper image alone does not complete the reader scene.
- The portable menu cache (`cache/menu/book.menu`) carries a schema version;
  changing what it stores means bumping it so older exports are rejected.
- Preferences persist before they apply; saving one setting leaves unedited
  installed Sound and Music levels alone. Keep the audio order `ApplyPreferences -> AnimationSystems -> PlayCues`.
- Movie playback is bounded and streaming on both hosts: the audio clock drives
  the picture, and menu return or seek cancels pending work. Rules follow
  preservation's `engine/movies.md`.
- Browser picture readiness follows the current audio sample position, including
  after a completed PCM packet is retired while the next packet keeps playing.
- World-entry loading follows preservation's
  [startup rules](https://github.com/michidk/redguard-preservation/blob/main/docs/engine/startup.md#world-loading-screen);
  an archive with multiple frames consumes one bounded draw from the shared engine
  random stream, while a single frame consumes none. A failed artwork or cache
  request leaves the current player intact and can be retried.
  The repaired-menu regression awaits the asset server’s completion result before
  checking world entry, so concurrent installed-data decoding cannot consume its
  transition assertion deadline. Failed loads still reject immediately.

The title uses the installed low font and palette-derived tints from `labels.title`.
It paints one mutable runtime image from the unlabelled background when the status
changes, retaining the original label positions and artwork-to-window scaling.

## Testing

```sh
cargo test -p cyrus-startup
just verify startup
```

Tests that need the install print `skipped: no install` without one. Runtime
changes also need native or browser playtests with an explicit install
(see [SETUP](../../docs/SETUP.md)).

Script checks for the browser movie path and book rendering, in `dev/scripts/`:

| Script | Checks |
| --- | --- |
| `node test-movie-stream.mjs` | Movie streaming, seeking inside queued PCM, cancelled completions |
| `node test-browser-movie-clock.mjs CDP_URL PAGE_URL REFERENCE_WAV RESULT_JSON` | Continuation timing and PCM against a real WebAudio clock |
| `node test-browser-movie-seek.mjs CDP_URL PAGE_URL WINDOW_URL RESULT_JSON` | Pause/seek with queued audio; the window comes from the assets `movie_window` example |
| `check-book-filter.py prepare` / `compare` / `sample-grid` | Four-bit book texture filtering, via disposable `book.menu` caches |
| `check-book-framebuffer.py prepare` / `check` | Ordered-dither RGB565 output on a constant-colour cache |

The model material uses 16-byte uniform bindings so the book, logbook and examine
views work on WebGL devices that require aligned uniform blocks.

The Python checkers need Pillow and have their own tests
(`test-check-book-filter.py`, `test-check-book-framebuffer.py`). They replace
the menu cache, never the install; restore the original cache afterwards.

The reader paper retains the current world's zero-density fog before RGB565 storage, following [preservation's reader colour rule](https://michidk.github.io/redguard-preservation/engine/hud.html). Black fog reduces nonzero expanded palette channels by one; coloured fog changes that boundary. This presentation rule uses the published parser unchanged.

Logbook scrolls use the published software-Voodoo four-bit encoded-channel filter before lighting and RGB565 storage. `dev/scripts/check-book-filter.py sample-grid --framebuffer` checks a full-brightness stripe fixture through the production reader screenshot; it rejects continuous filtering while admitting stored integer-filter samples.

World-loading fades composite the black rectangle in encoded framebuffer channels, with RGB565 destination reconstruction and ordered storage, following preservation’s HUD, sky and movie blend contracts. The logical twelve-per-tick opacity remains available to presentation capture.

Loading fades and inventory composition share `cyrus_assets::framebuffer::blend` for encoded integer destination reconstruction and storage.

Examine models use the shared integer texture filter and ordered RGB565 storage, as the logbook scrolls do.

Original-save world preparation uses `SavedWorldLoadRequest` with the save’s validated
640 by 480 screen. It bypasses destination artwork loading and random selection.
Ordinary inspection, New Game and script-requested world entry retain their artwork
selection behavior. The renderer still reopens the destination sky and selects its
direction, including when the installed sky matches the departing world, following
[preservation’s Load and sky lifetime rules](https://michidk.github.io/redguard-preservation/engine/startup.html#world-loading-screen).
