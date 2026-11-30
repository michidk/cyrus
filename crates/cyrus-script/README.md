# cyrus-script

Game scripting host, player input and controller rules, the shared simulation
clock and the in-game screens (logbook, inventory, item viewer, island map,
console). It runs SOUP programs from `cyrus-soup` against `cyrus-world`,
`cyrus-collision` and `cyrus-assets`, and takes fidelity, preferences, cheats,
the random stream and application state from `cyrus-game`. It does not render,
play audio, store files or talk to the outside world: the hosts (`cyrus`, `cyrus-web`) and the render, audio, session and
debug crates do that on top of it.

## Modules

| Module | Responsibility |
| --- | --- |
| [lib](src/lib.rs) | `GamePlugin`, paused-gameplay state and the gameplay book/information shortcuts |
| [player](src/player.rs) | Player scene preparation, held input, controller rules and logical movement |
| [script](src/script/mod.rs) | Game-owned SOUP hosts, logical actors, native functions and ordinary updates |
| [script/registry](src/script/registry.rs) | `ScriptWorld`: logical instances in authored order and the ordinary update stages |
| [script/tasks](src/script/tasks.rs) | Actor-owned native task tokens, waits and their persistence |
| [script/tasks/completion](src/script/tasks/completion.rs) | Private completion families selected by the exhaustive task-variant dispatcher |
| [script/sound_dispatch](src/script/sound_dispatch.rs) | Ordered animation-sound admission before actors have presentation bindings |
| [clock](src/clock.rs) | Shared simulation timing and validated timing snapshots |
| [logbook](src/logbook.rs) | Logbook reader layout, scrolling and manual-entry editor |
| [inventory_screen](src/inventory_screen.rs) | Inventory screen list, cursor, layout and lifecycle |
| [item_viewer](src/item_viewer.rs) | Pose, fade and exit of the `ShowItem` modal |
| [island_map](src/island_map.rs) | Island map screen markers and lifecycle |
| [console](src/console.rs) | Console availability and cheat command handlers |

The generated [repository map](../../docs/MAP.md) lists every module. API
contracts, units and preservation references live in the Rust docs beside
their definitions.

Separate-object conversion clears temporary orientation and its stored matrix;
ordinary actors retain their normal orientation initialization.

The native-command source distinguishes ordinary registry actors from shared
separate-object temporary storage. Separate conversion retains its copied
attributes and pose after copy-back and original Load. Retained instance offsets
resolve locals and strings in the current process pools after replacement,
including when the semantic record is absent from the replacement world.
Ordinary actor references still require explicit replacement bindings. A command
that needs a persistent registry target rejects a temporary source rather than
substituting its former record index. Source state before any assigning entry
remains unavailable. Preservation owns the [temporary storage lifetime](https://github.com/michidk/redguard-preservation/blob/main/docs/engine/SOUP.md#separate-map-object-script-state).

The selected player's airborne steering retains the armed controller tail: proximity
sampling still runs, and released jump input permits stance and authored falling-attack
selection. Ground movement remains disabled while airborne.

Original combat import binds the saved attack and defence selectors to their
respective host executor owners. Their serialized order differs from the host's
retained move order; an absent defence selector does not replace a saved attack
selector or select an invented motion. The format ownership is documented in
[preservation](https://github.com/michidk/redguard-preservation/blob/main/docs/formats/SAVEGAME.md#actor-combat-restoration).

F1/F10 information overlays suspend updates while retaining the player's script binding and displayed animation pose. Closing them resumes that continuation.

Topic menus retain the installed forward/back bindings even when a mod claims
locomotion. Steering mods also supply their configured raw direction through
`movement.steer`, so menu navigation does not depend on a movement claim.
Script-owned dialogue discards orbit input; it does not defer a camera turn
until player control returns.

## Usage

Hosts add `GamePlugin`, which installs the `cyrus-game` state (application
state, fidelity, preferences, cheats, random stream), `PlayerPlugin`,
`ScriptPlugin` and the console commands:

```rust
app.add_plugins(cyrus_script::GamePlugin);
```

The host supplies Bevy asset, input and state infrastructure and a concrete
`PreferenceStore`. Scripts are driven through `ScriptPlugin`, `ScriptInputs`
and `run_ordinary`; a missing host service returns a contextual error.

## Notes

- Behaviour follows redguard-preservation's engine docs, mainly
  [SOUP.md](https://github.com/michidk/redguard-preservation/blob/main/docs/engine/SOUP.md),
  [player.md](https://github.com/michidk/redguard-preservation/blob/main/docs/engine/player.md)
  and [hud.md](https://github.com/michidk/redguard-preservation/blob/main/docs/engine/hud.md).
  Cite the section in the doc comment of the code you change, not here.
- Jump-key arbitration uses the script Jump admission and weapon-dependent animation
  rows. Deferred running-jump windows retain their separate parameterized entry.
- Original actor import retains the local matrix refresh baseline separately from
  attached-angle caches. An unchanged restored pose keeps its stored matrix; real
  subsequent turns apply once, including after a native snapshot round trip.
- The first automatic-update failure is retained and logged once with world and
  contextual script error; repeated reports preserve the first cause.
- Logic stays independent of presentation: screens and actors expose state and
  snapshots (`ScriptWorld::actor_snapshot`, death and damage events) that
  render and audio adapters read. Observations never drive gameplay and are
  not serialized.
- `ScriptWorld::world_loop_frame` exposes the retained game counter separately from `ordinary_updates`, which restarts after restore.
- The clock exposes the current measured nominal carry separately from the gameplay step. World-entry fades consume it before the warmup or replay override; it is unavailable until the first clock invocation and is recomputed on each update.
- Model resource loading, collision admission and host service preparation do not advance the
  simulation clock. The first ready update excludes loading time, so animation
  and BIOS ticks do not depend on asynchronous load duration.
- Scripted player alignment retains animation-owned backward walking and sidesteps
  until arrival, using the player support query rather than nonplayer admission.
- Menu, console, logbook and inventory suspension must also suspend the shared
  simulation clock and automatic gameplay input. Inspection adapters set
  `InputSuppressed` before `InputSample`. Player transforms stay independent of
  camera transforms.
- Mod hooks (for example `CameraOrbit` yaw requests) leave the faithful path
  unchanged when no mod is active.
- Natives and properties without complete evidence stay explicitly
  unsupported. [SOUP #4](https://github.com/michidk/cyrus/issues/4) tracks
  remaining work and acceptance.

## Testing

```sh
cargo test -p cyrus-script --lib
cargo test -p cyrus-script --test script_registry   # or any file in tests/
just verify script                                  # tests and clippy for this crate
```

The installed island controller fixture places the player at the NCPLNKE1 plank
and supplies a local map view before the ordinary update. It verifies support
acquisition and the plank's runtime position link at a clamped rendered-frame duration.
The headless host supplies this view explicitly because it has no follow camera.

Installed-data tests (`*_installed.rs` and others) read `REDGUARD_DIR` or the
workspace `redguard` link and report a skip when no install is present; with an
install linked, a skip fails the gate. Runtime changes also need the headless,
replay or original-game comparison described in [METHOD](../../docs/METHOD.md)
and [SETUP](../../docs/SETUP.md).

Held directional jump input applies the documented jump-entry replacement before
calling a movement helper. In particular, Forward+Jump during a low climb leaves
the ledge animation's pending idle request intact rather than queuing Run behind
it. The common jump-key arbitration still runs after directional dispatch.

Deferred selected-player water transitions retain the stored surface from each
support probe. Flushing several transitions preserves their entry/exit sound and
animation selection without replacing the actor's latest surface.

Water-transition sounds retain the support-query position when an accepted walk
moves the player before the queued sound is flushed.

Deferred water/lava effects retain their query-time camera-relative placement,
so walking before dispatch cannot move the splash to the player's later position.

Changing the selected player retires pending water/lava transitions from the outgoing
selection; reselecting the same player preserves pending dispatch.

Deferred transition animation requests retain the support-query motion and torch
selection, so later movement cannot reverse the swim or deep-water exit request.

A finished ledge climb releases its living state even when the restored actor has
no animation receiver, so subsequent ordinary updates can continue.

High-ledge frame-threshold requests preserve excluded receivers' animation owners
and complete without a receiver, just like ordinary animation requests.

The near and far ledge scans each gather a fresh record table. Rejected near
records cannot occupy the farther scan's slots or suppress its climbable ledges.

Ledge fitting truncates signed Q8 trial coordinates toward zero before testing
the body and head spheres, following preservation 0.13.2
([ledge record classification](https://github.com/michidk/redguard-preservation/blob/v0.13.2/docs/engine/player.md#ledge-record-classification)).

Held torches publish their installed model attachment and transient tip light during
the admitted model update. The burn counter alone does not equip a torch; the held
item, completed lighting transition, item system and shell context gate emission.

Ordinary actor view windows clamp to the map edges even when a carried player
and camera leave the authored map, following preservation’s animation traversal rule.

Static-rope follow cameras select the installed upper/lower camera record from
maximum swing and the held link. Their installed aim angles replace player
orientation. Sound services use the resulting published logical camera pose,
independently of an inspection view or render gliding, following preservation's
[SYSTEM.INI camera settings](https://github.com/michidk/redguard-preservation/blob/main/docs/config/system-ini.md#camera).

With `cyrus_script=debug` logging enabled, a failed selected-player forward-support
query records its Q8 current/proposed positions, wrapped angles, live map-unit
collision extents and spheres, ordered candidates, and retained model transforms
and frame identities. The diagnostic leaves the query error and movement unchanged.

Attached rope controls use the accelerated turn accumulators. Downward link
selection uses its own two-link hand target, while initial attachment retains
the unbiased hand target (preservation SOUP.md, rope attachment and controls).

The opt-in `original-save-import` feature provides
`OriginalOwnerContinuation::{decode, decode_code, decode_shell}` for staging a
complete actor, code-owner or shell interpreter continuation from published typed
save views. It validates saved owner identity and code ownership, binds authored locals, checks all callbacks
against explicit prepared native sources, and returns the VM snapshot together
with every slot's invocation words. No call runs and no timer advances during
staging. `NativeTasks::from_original` constructs supported descriptor-only native tasks
without issuing or polling their callbacks and rejects the entire candidate for
a handler requiring additional native-state binding. It covers waits, direct
and routed point commands, timed marker/location moves and animation requests.
`ActorNavigation::from_original` binds the published saved map identity and keeps
all node history. Full load clears reservations separately; the first navigation
validation keeps valid held indices without reclaiming their nodes. Native
invocation words and every remaining task/service owner must be restored before
publishing that candidate. `NativeTasks::from_original_with_words` additionally
restores relative/absolute rotation, local-axis movement and ambient sample
bindings from explicit saved token owners. Active ambient handles require a
matching restored playback owner. `OriginalCodeAllocation::bind` identifies
SMCO owners by the type-two placement allocation counter, excludes coloured
lights and validates the entire saved population against installed code. This owner-level API does not admit a complete original session.

`ScriptWorld::restore_original_bound_animations` binds selected and previous poses
against the installed registration table, receiver frame table and texture variant.
It validates all requested owners before replacing any animation or stored default,
without issuing commands or cues. This component transaction does not publish a
session; the remaining interpreter, native-service and world owners must commit
with it.

The feature-enabled `original_continuation` tests exercise synthetic public imports
and the first explicit task update. `original_owner_installed` additionally reads
an owned save from `CYRUS_ORIGINAL_SAVE` and an install from `REDGUARD_DIR` to
validate every saved scripted owner against installed sources. This source check
does not establish native allocation identity or matched-session acceptance.

The opt-in `original-save-import` feature exposes
`script::original_save::OriginalSaveSubset`, which validates original player world, Q8
position, heading, health, inventory, global flags and retained clock before applying them to an
initialized off-live candidate. This is a limited import API, not full session
restoration. The native Load adapter uses it with a matching native-session baseline. It
restores the saved static supporting actor's pose and attributes, binds it by its
initialized runtime identity, and refreshes its collision model and regional cell.
When that saved support has no script continuation, import cancels baseline
native tasks and clears its interpreter continuations before resuming gameplay.
Missing or mismatched models and scripted, animated or chained supports reject
with context. The imported SVGV clock restores exposed timing, FPS settings,
measurement state, startup countdown and fractional nominal/fine carries; its
host epoch is rebound so loading contributes no elapsed gameplay time.
Animation headers bind to the installed actor groups without replaying sounds
or commands. A retained ShowFrame cursor restores group, cursor, countdowns,
translation/rotation words and frame selection when the current and previous
model/frame bindings agree. Missing actor owners, other pose cursors and distinct
previous model/frame bindings retain the native baseline with contextual warnings.
The returned message explicitly lists unsupported script/task continuations,
remaining actor state, unresolved animation/model and sound bindings,
controller state and journal. Transformed players and flag states outside
the verified unlatched encoding reject with context. Hosts discard the candidate
on error and must display the limitation before publication. Import also refreshes the native displayed-health owner to match the imported health byte.

`REDGUARD_ORIGINAL_SAVE_INSTALL=/path/to/Redguard cargo test -p cyrus-script
--features original-save-import --test original_save` exercises retained installed slots without a window or
game loop, including the wrong-world and unsupported-player rejection paths.
Set `REDGUARD_ORIGINAL_SAVE_DIR=/path/to/private/SAVEGAME` when slots live
outside the read-only install. Without installed slots it reports a skip.

Original-save animation import restores the saved panic-group attribute alongside
its playback default, so the first ordinary default selection preserves the
imported idle pose. Other controller-dependent default branches remain subject
to the limited-import warning.

`ScriptActors::current_is_restored` identifies a saved continuation by its live
generation. Replay hosts use it instead of treating the reset observation counter
as a request to run fresh-world startup updates. Script status exposes this as
`restored`; changing worlds clears it.

A fresh replay hold permits entry-only model/environment initialization and immutable
prelight checkpoint preparation before host ordinary-service admission. Body execution,
automatic traversal and clock/RNG advancement remain held. This lets original-slot
loading capture its destination baseline without releasing update-zero acquisition;
restored and revisited continuations retain their own admission paths.

Original native task construction restores PushAnimation/PushControlAnimation
slot phases against an explicitly bound saved receiver animation. It does not
request an animation or replay cues during import. RTX construction requires a
cleared dialogue owner from `DialogueState::from_original_load`; original loading
clears shared text/audio rather than reconstructing saved speech. Saved RTX words
remain intact and the next explicit update observes the inactive record without
replaying the label. The host must clear cache/audio owners with the dialogue
candidate. These service constructors do not enable complete session admission.

`ScriptWorld::restore_original_actor_states` validates saved identities and all
referenced receivers before replacing spatial/controller values. It retains
independent local, attached, previous, initial and recovery histories, embedded
model transforms, torch counters and detached position-link caches. The camera
has a controller allocation alongside its independent spatial owner. Invalid
bindings leave the existing world unchanged. Attached families and rope
attachments require additional load bindings and are rejected by this operation.
This component transaction does not enable original session admission. The host
must compose it with interpreter, task, navigation, animation and shared service
replacements off-live before publishing a complete session.


The feature-gated `LogicalSessionCandidate::import_original` assembles original
worlds, interpreter continuations, allocation-bound native tasks, navigation,
combat, animation, controller, family/camera caches, saved globals, inventory,
journal and simulation clock on a detached candidate. Every source and allocation
census must match. Unsupported retained process owners reject with context. The
existing candidate changes only after all validation succeeds; import runs no
callbacks or service updates. This logical transaction must still join prepared
audio and rendered host services before complete runtime admission is enabled.

Complete original-session publication retains the saved shell allocation order when
round-tripped through native checkpoints. Publication before presentation suppresses
exit arbitration for that frame; restored requests are evaluated on the next explicit
world update, rather than during admission.

Speech-animation task polling updates activation HUD ownership independently of
prompt drawing: a running `rtxAnim` cycle clears pending prompt text and a completed
cycle clears its override timer. Reset, distance and pending-source early returns
retain that state; `RTXpAnim` does not mutate it. The contract follows preservation's
sound and HUD engine references.

Integration fixtures that need state unavailable through supported gameplay stages
import extension traits from `script::test_support`. This module and the private
activation seeding helper compile only with `test-support`, a feature enabled by
this package's self dev-dependency for both default and original-save-import test
runs. Production dependencies do not enable it. Hosts must use ordinary stages,
property dispatch and validated snapshot admission; the fixture traits are not a
production host interface. Attribute seeds use the existing `set_actor_attribute`
operation instead of a test hook.

The armed player controller samples opponent proximity before keyed combat handling. An admitted chance probe temporarily targets self, evaluates the nearest eligible attacker and clears the target; it does not select an animation or combat action. The shared random stream and temporary target lifetime follow preservation's [armed proximity sampling](https://michidk.github.io/redguard-preservation/engine/player.html#armed-proximity-sampling).

Native actor inspection includes `combat_pacing` for the last ordinary nonplayer
combat entry, updated again when it reaches defence selection. It retains the actual cached raw BIOS sample,
allocation index, signed wrapping sum and remainders, RNG state at the observed entry,
and the selection's action/distance/gate inputs. Update and world-loop counters
identify when the sample was consumed; a body that returns before selection has null selection inputs, while a body
that never enters combat retains the older observation. The independently observed target action is separate from the selector's lazily
queried target inputs, which retain their inert values when unused.
Invalid signed divisions are null, distinct from a zero remainder. These read-only
observations are excluded from saves and are not reconstructed from effective
BIOS intervals or the clock after the body. The absolute pacing rule is documented
in [preservation](https://github.com/michidk/redguard-preservation/commit/a95064e504b1b0eddad849bdc90785bf24c88e47).

Recorded BIOS measurement can supply its stored first sample and effective
elapsed ticks independently through `SimulationClock::advance_recorded_measurement`.
They describe one timer. The second measurement read and intervening baseline
refreshes mean effective elapsed ticks need not equal successive stored-sample
gaps. `rebase` admits a paired cache/baseline refresh without changing timing
continuation or advancing a frame. The existing `advance` and `advance_recorded`
paths retain their sample-difference policy. Replay hosts must establish refresh
ordering and each consumer's cached sample separately; a completed-body sample
cannot establish an earlier combat decision's input. Preservation documents the
[measurement and refresh lifetime](https://github.com/michidk/redguard-preservation/blob/main/docs/engine/player.md#fps-derived-frame-scale).

`script::replay_clock` lends one shared clock to a recorded nonplayer decision
traversal. It applies ordered paired refreshes before the first actual decision,
checks every generation-bound receiver in order, and retains each invocation's
copied sample for its timed-taunt, spacing, counter-attack and defence consumers.
The final refresh runs only after the complete expected traversal. Missing or
reordered entries reject without applying that endpoint. This restricted replay
hook does not establish ordering of unobserved raw-clock consumers. The
[decision-copy lifetime](https://github.com/michidk/redguard-preservation/commit/97145ce92bedb037eba892c85f45f7f24c582a04)
is documented in preservation.

Complete original-world composition rebuilds ordinary spatial cells from restored
positions in SMOB record order. Each insertion prepends, so same-cell order is
the reverse of file order. Authored cell coordinates and serialized list links
do not replace this load operation. The component import validates the complete
ordinary-owner census before replacing lists, clears cached traversal and retains
independent persistent/separate lists. Changed persistent membership rejects
explicitly. This follows preservation's [full object load](https://github.com/michidk/redguard-preservation/commit/e799ac8d1107f34217c984d3f7fc6b595a4cbbf4).

Original authored-local export is a record-level API under `original-save-import`.
`ScriptWorld::export_original_authored_locals` maps installed instance ranges to
a retained complete authored pool, including COMMON allocation state distinct
from its shell execution context and words outside receiver ranges. Original
import replaces the entire pool; native snapshots retain
its installed owner/range identity and current values. Export overlays current
live integer variables and rejects missing retained state, ambiguous receivers,
overlapping ranges, unsupported references and inconsistent temporary-source
aliases. Older native snapshots remain loadable, but cannot
export an original pool without retained state.
Restored pools retain the explicit SMOB/SMCO receiver bindings separately from
fresh initialization contexts. Only those restored bindings can overlay the
saved pool; a separate light context with the same initial local range is not
another restored owner. Receiver identity, range and complete binding census
remain validated through native snapshots. Execution from an unbound context
makes export explicitly unsupported rather than replacing retained values.
It emits only the SVRG payload and performs no filesystem writes. Complete slot
assembly, atomic publication and confirmed replacement remain tracked by Cyrus
#419; native config-directory saves remain available.

`GlobalFlagsSnapshot::export_original` encodes one SVGF record under
`original-save-import`, using the exact installed flag schema and current signed
values. The unlatched runtime kinds follow preservation's SOUP global-flag rules;
latched states reject explicitly until their encoding is supported. Schema,
version and latch validation finish before any bytes are returned, without
changing the source snapshot. The record is not a complete slot and performs no
filesystem writes.

`InventorySnapshot::from_original_load` stages one SVIT against an explicitly
supplied installed item allocation and current native snapshot, retaining the
unsaved terminal item without acquisition callbacks or default substitution. SVIT has no item IDs;
the enclosing session must establish that allocation identity. Native snapshots
retain the original visibility/push byte representations and selection identity.
Existing PushItem/PopItem writes update the retained pushed byte; repeated pushes
retain an already nonzero byte, following preservation's SOUP item rules.
`InventorySnapshot::export_original` validates the exact installed definitions and
saved item census, then encodes current limits, counts, use history, push history
and selection. The unsaved final item remains in the native snapshot. Missing
metadata/history, unsupported signed counts or noncanonical flag changes reject
without mutating the source or returning partial bytes. Older native snapshots
remain loadable but cannot synthesize original encoding metadata. Both record
operations require `original-save-import`; neither enables complete slot export
or performs filesystem writes.

`OriginalOwnerContinuation::export_code_execution` stages SMCO interpreter and
six native task-slot fields against an independently supplied code-owner binding.
It validates exact installed source content and native token/source identities,
retains all six invocation-word sets, and rejects temporary Anchor or pause state
without changing the VM or original record. This semantic inverse uses
preservation 0.20.9. Packed record replacement requires the separately published
0.20.11 `SaveCodeOwner::replace_execution` API and its dependency acceptance;
this API returns no packed bytes and establishes no complete-slot readiness.

`OriginalOwnerContinuation::export_actor_execution` stages SMOB execution against
an independent `OriginalActorExecutionBinding`, exact installed source programs,
native task identities and the separately staged current SVRG pool. It rejects
owner, range, source, task or current-local disagreement before returning state.
All six task slots retain status, timers and invocation words, including empty
and paused slots. Ordinary actors retain Anchor and pause bytes. Object-private
locals remain unsupported. The output excludes pose, animation, attachments and
native service ownership; it is neither packed SMOB bytes nor a complete object
or slot inverse. The enclosing assembler must validate those remaining fields.

`OriginalExecutionSet::validate` combines the complete scripted SMOB/SMCO native
population with the same current SVRG pool. It derives source programs internally
from the installed `Scripts`, reuses the authored allocator's complete layout,
and checks world/content identity, record census, installed code allocations,
source/range/count ownership and current locals/tasks before returning any result.
The independent current native pool validates all SVRG values and its complete
census; range ends do not determine it. Gaps and receiverless words remain. Read-only getters expose
admitted actor/code execution and the complete SVRG bytes. Shells, other object
fields and native services still require the enclosing assembler's validation;
this result neither contains packed SMOB/SMCO bytes nor admits a complete slot.

`ScriptWorld::export_original_actor_spatial` exports current SMOB local/effective
positions, angles, home, previous/water rollback and stable-position histories
against retained ordinary object/runtime identities. Missing histories, duplicate
owners, stale generations, attached ownership and a retained noncanonical stable
validity byte reject atomically. Model transforms, references, controller fields
and packed SMOB bytes remain outside this partial inverse; complete export stays
guarded. The mapping uses preservation's exact current-release semantic types.

`export_original_actor_model_transform` supplies the separately cached embedded
SMOB model translation and matrix as exact finite float bits. It validates native
generation and ordinary object/runtime identity and rejects unavailable caches;
logical angles do not synthesize or refresh the retained matrix. Controller,
reference and packed-object admission remain separate requirements.

### Packed partial actor and execution inverses

`ScriptWorld::encode_original_animation_requests` replaces only the current
pending playback group and its independently retained speed byte. It binds each
ordinary owner to the current native generation, requires installed pending-group
membership and rejects missing playback or malformed packed storage before any
output returns. Clearing a request retains the native speed byte. Legacy native
snapshots missing both that byte and a derivable pending request reject export
until an actual request or speed write establishes it. The selected
group, command cursor, model/pose history, sound handle and other playback bytes
remain preserved and unadmitted. This partial inverse uses exact stable
preservation 0.20.22 and its atomic `SaveObject::replace_animation_request` API;
it supplies no complete-slot or filesystem admission.

`OriginalExecutionSet::encode_actor_spatial_models` combines admitted script
execution with current native spatial histories and actual cached model bits,
using preservation's `SaveObject::replace_spatial_model`. It requires the exact
retained SMOB record census and order and generation-bound native actor IDs.
The receiver script-control byte is captured from typed native state and replaced
without normalizing masks. The independent rope-grab cooldown is captured from
the same generation-bound receiver and replaced without advancing its countdown
or changing its last-rope reference. The signed heading-change word is captured
without recomputing logical angles or refreshing the model. Retained motion words
are captured independently of pose and replaced without executing movement.
Other controller, reference, conditional-tail and opaque bytes are preserved, not certified. The model cache is independent of logical
pose and is never derived from current angles during export.

Admitted current SMOB continuation and task fields are replaced together with
spatial/model state through `SaveObject::replace_execution`. `encode_code_owners` separately writes admitted SMCO execution and
all six invocation-word sets using the stable preservation replacement API.
Neither method writes files, admits unsupported native services, nor certifies
a complete original slot. The enclosing assembler must validate every remaining
record and current component before atomic publication. The packed spatial/model
writer and admitted actor continuation/task replacement require exact published
preservation 0.20.19, including upstream
[3318b88](https://github.com/michidk/redguard-preservation/commit/3318b888155aeab0194c00df6fbfbdb1db1d11a8).
Ordinary actor Anchor, pause, result, timer and all invocation words are retained;
source/task and authored-local compatibility are validated before packed output.

The script-control field inverse binds generation and ordinary object/runtime
identity before capture. `SaveObject::replace_script_control` validates identity
and framing before replacing the byte; it admits no other controller field.

The script-control packed replacement is published upstream in
[b61f04e](https://github.com/michidk/redguard-preservation/commit/b61f04ea84e367700196860bc1eb1929c7b0b7c3).

The rope-wait inverse binds generation and ordinary object/runtime identity before
capture. `SaveObject::replace_rope_wait` validates identity and framing, then
changes only the cooldown byte. It does not admit rope references or other
controller fields. The packed writer is published upstream in
[e1f7e36](https://github.com/michidk/redguard-preservation/commit/e1f7e36278929f61e4483d03ca0812c50ca1b84c).

The signed heading-change inverse binds the same generation and ordinary
object/runtime identity. `SaveObject::replace_heading_change` validates framing
and preserves the complete signed word without angle wrapping or model refresh.
Its atomic packed writer is published upstream in
[16551aa](https://github.com/michidk/redguard-preservation/commit/16551aab891289a3496b98451e7d27ffde59b4d2).

The retained motion inverse binds the same generation and ordinary object/runtime
identity. `SaveObject::replace_motion` validates packed framing before replacing
all signed bits of `move.vx/vy/vz`. These words have motion-dependent roles and
are never derived from current pose or converted to uniform velocity units. Its
atomic packed writer is published upstream in
[54a629b](https://github.com/michidk/redguard-preservation/commit/54a629bb22931978416b2741353e719ae323ccc3).

The supporting-actor inverse captures current `ModelSupportOwners::actor` through
`ScriptWorld::export_original_actor_supports`. It resolves generation-bound native
IDs against the retained ordinary saved/runtime census, including special player
identities. `OriginalExecutionSet::encode_actor_spatial_models` writes the resulting
saved identities through preservation's atomic `SaveObject::replace_support`.
A null actor reference stays distinct from runtime identity zero. Missing, foreign,
duplicate or stale ownership and ambiguous actor/static support reject before
packed output. Other references, native services and complete-slot admission
remain separate requirements.

The support replacement requires exact stable preservation 0.20.18, published
from upstream [d491cb2](https://github.com/michidk/redguard-preservation/commit/d491cb20e753d1864845cbedaeb1323459de3c3c).
`JournalSnapshot::original_tags` validates the installed RTX owner and captures the current AddLog duplicate history as typed `OriginalJournalTags`. It preserves ordered signed-word bits and fills unused original slots with zero without reading storage, writing text or consuming notification. This projection does not supply a LOGBOOK text inverse.

The position-link inverse captures generation-bound current owners, offsets and
both independent cache histories against retained saved/runtime identities.
`ScriptWorld::export_original_position_links` validates allocation presence and
ownership before `OriginalExecutionSet::encode_actor_spatial_models` writes these
values atomically. Detachment retains the allocation and offset across native
snapshots. All unrepresented allocation bytes and unrelated record state remain
exact. Creating or deleting storage rejects because native state does not
represent the complete allocation tail. Parent/family, rope, other residual and
complete-slot guards remain separate requirements.

The owner-word writer was published in preservation 0.20.19 from upstream
[80fc86e](https://github.com/michidk/redguard-preservation/commit/80fc86e233a63afe1f8d9227c6232c803ff84332).

Replacing current represented allocation state requires exact stable preservation
0.20.20, published from upstream
[f1c234c](https://github.com/michidk/redguard-preservation/commit/f1c234cae626d5dcab58abf3e6dd68086e3945e9).

Complete position-link allocations retain a separate native command context in
spatial snapshots, including all four invocation words and the elapsed/point
word. Original actor import and current-state export bind this context to the
receiver generation. Complete packed replacement uses preservation 0.20.21 and
encodes represented storage creation/removal without copying a retained tail.
`UnOffset` continues to retain storage; serialization of absent storage does not
introduce a gameplay deletion action. Missing command state remains unsupported.
Wander loads/saves its allocation-owned command independently of the actor point
fields and the six task slots. Complete-slot export remains guarded.
