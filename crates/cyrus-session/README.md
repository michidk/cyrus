# cyrus-session

Shared capture, preparation and publication of a running game session for the
native (`cyrus`) and browser (`cyrus-web`) hosts. It snapshots the logical
registry (current and visited worlds), player, HUD, clock, RNG, cheats, audio
and CD playback, camera and its driven publication/collision selections, sky,
texture and terrain state, prepares a replacement
off-live, and publishes it in one exclusive commit. It depends on the state
owners (`cyrus-game`, `cyrus-script`, `cyrus-world`, `cyrus-audio`,
`cyrus-render`, `cyrus-assets`); none of them depends on this crate. It does no
I/O: hosts resolve installed assets and store the document.

For player-facing save and load behavior, see [Save and resume](../../docs/PLAYING.md#save-and-resume). This page describes the shared implementation and its boundaries. The document is a cyrus format, not the original game's save format.

## Modules

| Module | Responsibility |
| --- | --- |
| [lib](src/lib.rs) | `RuntimeSessionSnapshot`, `RuntimeSessionPlan`, `SessionServices` and `RuntimeSessionCandidate`: capture, plan, assemble |
| [document](src/document.rs) | `encode_document` / `decode_document`: versioned UTF-8 framing with a payload digest |
| [boundary](src/boundary.rs) | `SessionBoundaryPlugin`, `SessionBoundary` native requests run in `Last`, complete original publication precedes `PostUpdate` presentation, read-only `SessionBoundaryInspection` |
| [loading](src/loading.rs) | `SessionLoadAssets` and frame-spanning hidden preparation before publication |
| [sources](src/sources.rs) | `SessionWorldAssets` and `SessionSourceCatalog`: host-resolved world sources for the saved census |
| [scene_instances](src/scene_instances.rs) | Hidden world/model instances, staging camera, sky, texture and material preparation |
| [entities](src/entities.rs), [staging](src/staging.rs) | Actor-backed entity census and fresh standalone targets with owned cleanup |
| [render_playback](src/render_playback.rs) | Texture and terrain continuation on the shared presentation epoch |
| [music](src/music.rs) | CD transport capture |
| [lifecycle](src/lifecycle.rs) | Settled world identity and prepared host references |
| [original](src/original.rs) | Complete original logical candidate and exact host-owner recipes |
| [publication](src/publication.rs) | Exclusive commit of the prepared owners |

## Usage

Both hosts add `cyrus_session::SessionBoundaryPlugin`. A host then submits
requests on `SessionBoundary`:

- `capture_live()` or `capture(sources, hud)` snapshots the settled session;
  `commit(candidate)`, `load(...)` and `load_saved_game(...)` replace it.
- The request runs in an exclusive `Last` system after ordinary updates; read it
  with `take_result()`. An unread result blocks the next submission.
- Native hosts may enable `original-save-import`, call
  `RuntimeSessionSnapshot::prepare_original` with published typed save/allocation
  owners, then submit `SessionBoundary::import_original_session`. This automatically
  converts supported original records into native logical state in memory, without
  encoding and rereading a native file or persisting a save. It prepares the logical
  transaction before requesting hidden scene/model roots, joins exact external
  owners, and publishes at one exclusive boundary. Sample playback stops;
  the saved selected player retains its own actor identity and host entity,
  including a switch between CYRUS and GREMLIN before model staging;
  live CD transport remains. The old subset admission operation rejects without
  changing the session. Player-facing admission remains unavailable until strict
  matched continuation acceptance is complete.
- Without a render backend, capture excludes render-only environment state even
  when the shared environment plugin has installed its default request. Headless
  loads preserve logical state without requiring rendered actor-prelight inputs.
- Encode a snapshot with `encode_document()`; `decode_document()` checks version
  and digest only. The decoded snapshot still goes through plan, assembly and the
  commit preflight.

Diagnostic hooks: native control `session_capture` then `session_capture_result`
on a later frame; in the browser with `?capture`, write a request to
`window.__cyrusSessionRequest` and read `window.__cyrusSessionResult` (see
[cyrus-web](../cyrus-web/README.md)). Neither writes a file.

## Boundaries

- Construction and preparation run no scripts, initialization, animation or
  playback. Replacement scene roots, cameras and entities stay hidden and
  privately owned until commit; `discard()` removes only what the stage owns.
- Commit reruns its preflight (actor generations, entity ownership, scene
  readiness, source content) before retiring anything. A rejected candidate
  leaves the live session untouched.
- Capture and planning reuse source fingerprints only while handles and asset-resource
  change ticks match. Same-handle edits invalidate them; changes in the current tick
  stay uncached until that tick ends. Publication always recomputes live fingerprints.
- Live boundary capture waits for pending presentation and dialogue exports without
  consuming their tasks; permanent export errors retain their normal snapshot state.
- Capture rejects anything it cannot continue exactly (pending sources, in-flight
  world preparation, unbound audio owners, inspection `ScriptedPlayback`) instead
  of guessing. Never rebind or synthesize state on load.
- Apply saved environment edits only to off-live copies
  (`RuntimeSessionSnapshot::prepare_environments`), never to live assets.
- HUD presentation is optional in a checkpoint. Loading one captured before the
  HUD initialized keeps the live overlay; logical HUD state still comes from the save.
  Prepared HUD presentation can also initialize an absent live overlay.
- A saved-game load follows the original's audio cleanup: samples and dialogue
  stop, the live CD transport is kept. See preservation's
  [sound](https://github.com/michidk/redguard-preservation/blob/main/docs/engine/sound.md)
  and [music](https://github.com/michidk/redguard-preservation/blob/main/docs/engine/music.md) docs.
- Audio snapshots cover source decoders, not downstream output queues; the digest
  detects corruption, not tampering. Hosts own input-size limits.

## Testing

```sh
cargo test -p cyrus-session
just verify session
```

The integration tests in [tests/it/runtime_session.rs](tests/it/runtime_session.rs)
build synthetic worlds and do not need an install.

Original-save continuation checks are opt-in:

```sh
REDGUARD_DIR=/path/to/Redguard REDGUARD_ORIGINAL_SAVE_DIR=/path/to/slots \
  cargo test -p cyrus-session --features original-save-import \
  --test original_runtime retained_runtime_import -- --nocapture
```

The probe checks transactional rejection and restoration before advancing saved
ambient tasks twice through their ordinary or separate-record execution context.
A recording playback service verifies receiver identity, task operands and channel
reuse; it does not verify audible output or original-game timing parity. Slots
with an unpaused single Wait task retain the task-timer check. Missing supported
continuations fail explicitly instead of assuming every slot contains Wait.
Original admission indexes actor aliases by generation and index without changing
first-match ownership or skipping external-owner validation.
