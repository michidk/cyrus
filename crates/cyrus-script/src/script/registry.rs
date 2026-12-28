//! Logical script instances retain authored object order and reject stale world identities.
#[cfg(feature = "test-support")]
pub(super) mod test_support;
use super::locomotion::MotionDirection;
use crate::script::AiType;
use crate::script::CombatControlState;
use crate::script::CombatFlags;
use crate::script::JumpMotion;
use crate::script::LivingState;
use crate::script::locomotion::StepDirection;
use cyrus_assets::script::PlacementType;
use cyrus_assets::script::TauntType;
use cyrus_assets::surface::Surface;
use cyrus_soup::Native;
use cyrus_soup::program::{Call, CallKind, Operation};
use cyrus_soup::{AnimationGroup, Attribute, Attributes, Property};
use cyrus_world::heading::wrap;
mod activation;
mod admission;
mod identity;
mod session;
mod task_host;
pub(super) use session::prepare;
mod actor_bounce;
mod advance;
mod ai_progress;
mod animation_binding;
mod attack;
mod attack_input;
mod camera;
mod camera_drive;
mod combat_tables;
mod map_combat;
mod native;
mod observations;
#[cfg(feature = "original-save-import")]
mod original_restore;
mod property;
mod ropes;
mod script_control;
mod selected_player;
mod walk_nodes;
pub use camera_drive::{CameraDrive, CameraFrameSnapshot, CameraFrameState, PublishedCamera};
pub use script_control::ScriptControl;
mod damage;
mod lifecycle;
pub use damage::DamageEvent;
pub use lifecycle::{ActorPresence, ActorSnapshot, DeathEvent};
mod death_exit;
mod effects;
mod health;
pub use death_exit::WorldLoopOutcome;
pub use effects::{ActorEvent, EnvironmentalEffect, EnvironmentalEffects};
pub use health::{SelectedDeathState, SelectedHealthState};
pub(super) mod avoid;
pub(super) mod body;
mod bounce;
pub(super) mod bounds;
mod combat_decision;
mod contact;
mod coordination;
mod counter;
mod defence;
mod dialogue;
mod direct_point;
mod dragon;
pub(super) mod falling;
mod flat;
pub use flat::ActorFlatDraw;
mod follow;
pub(super) mod ground;
pub use ground::GroundKind;
pub(super) mod hazard;
mod item_use;
mod late;
mod leap;
mod ledge;
mod ledge_states;
pub use ledge_states::LedgeTiming;
mod light;
mod map_marker;
pub use map_marker::SavedPlacement;
mod lineup;
mod linked;
pub(super) mod model;
pub(super) mod obstacle;
pub(super) mod ordinary;
#[cfg(feature = "original-save-import")]
mod original_actor;
#[cfg(feature = "original-save-import")]
mod original_camera;
#[cfg(feature = "original-save-import")]
mod original_execution;
#[cfg(feature = "original-save-import")]
pub use original_execution::OriginalExecutionOwners;
#[cfg(feature = "original-save-import")]
mod original_animation;
pub(super) mod overlap;
mod persistence;
mod point;
mod point_tasks;
mod prelight;
pub use prelight::ActorPrelight;
mod probe;
mod projectile;
mod quick_keys;
mod rope_host;
mod terrain_sink;
mod torch;
pub use persistence::{
    LogicalSessionCandidate, LogicalSessionRestoreInputs, LogicalSessionRestorePlan,
    LogicalSessionSnapshot, WorldRestoreContext, WorldSnapshot, WorldSnapshotSources,
};
mod authored_pool;
pub(super) mod player;
pub(super) mod prevalidation;
pub(super) mod queued;
pub(super) mod recovery;
mod separate;
pub(super) mod sight;
pub(super) mod slope;
pub(super) mod spacing;
pub(super) mod transition;
pub(super) mod vertical;
mod weapon;
use anyhow::{Context, Result};
use bevy::prelude::{Assets, Commands, DetectChanges, Handle, Res, ResMut, Resource};
pub use coordination::{OrdinaryCombatBranch, OrdinaryCombatCoordinationInput};
use cyrus_assets::{
    animation::Animations,
    script::{CombatTaunt, Instance, Scripts},
};
use cyrus_soup::{Argument, CallResult, CodeOrigin, Host, Route, Runtime, Target, Thread};
use cyrus_world::lifecycle::PreparedWorld;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
pub use weapon::{CombatEntryInputs, WeaponInputs};

/// Runtime identity is independent of render nodes and original object-name lookup.
pub use cyrus_soup::ActorReference as ScriptActorId;

/// Index of the selected player: CYRUS, or GREMLIN while the swap state is set. The standalone player
/// roles are the only candidates, so a world without the selected role has no selected player.
pub(super) fn selected_player_index(
    actors: &[ScriptActor],
    globals: &super::GameplayGlobals,
) -> Option<usize> {
    actors.iter().position(|actor| match actor.source {
        ScriptActorSource::Player => !globals.player_swapped(),
        ScriptActorSource::AlternatePlayer => globals.player_swapped(),
        _ => false,
    })
}

/// Re-assert the original ordinary-update exclusion for the two standalone player roles.
/// The selected role follows the retained swap bit; the other role remains allocated but does not
/// enter ordinary actor updates. This is repeated at every world-loop admission because scripts
/// may change control flags while a swap is retained.
pub(super) fn reassert_player_update_exclusion(
    actors: &mut [ScriptActor],
    globals: &super::GameplayGlobals,
) {
    for actor in actors {
        let excluded = match &actor.source {
            ScriptActorSource::Player => globals.player_swapped(),
            ScriptActorSource::AlternatePlayer => !globals.player_swapped(),
            _ => continue,
        };
        if let Some(control) = actor.control.as_mut() {
            control.object_update_excluded = excluded;
        }
    }
}

/// Player and camera instances are independent of authored map placements.
#[derive(Debug, Clone)]
pub enum ScriptActorSource {
    Map(Instance),
    Player,
    AlternatePlayer,
    Camera,
    /// A shell script (`DEBUG`, `COMMON` or the world's own): a script context without a map
    /// object, run each update on zeroed temporary attributes until `KillMe`.
    Shell(String),
    /// An object created by a native (`shoot`, `shootPlayer`, `DragonBreath`) from an installed
    /// script, with no map placement. It keeps its attributes and control state, runs a script
    /// update every iteration and ends at `KillMe`.
    Created(String),
}
impl ScriptActorSource {
    fn name(&self) -> &str {
        match self {
            Self::Map(placement) => &placement.actor,
            Self::Player => "CYRUS",
            Self::AlternatePlayer => "GREMLIN",
            Self::Camera => "CAMERA",
            Self::Shell(name) | Self::Created(name) => name,
        }
    }
    fn label(&self) -> &'static str {
        match self {
            Self::Map(_) => "map",
            Self::Player => "player",
            Self::AlternatePlayer => "alternate_player",
            Self::Camera => "camera",
            Self::Shell(_) => "shell",
            Self::Created(_) => "created",
        }
    }
}

/// Explicit stages preserve separate animation, task and script-body invocations.
#[derive(Debug, Clone, Copy)]
pub enum ScriptStage {
    /// Caller has admitted the ordinary main stage; actor script-control flags still apply.
    OrdinaryMain,
    /// Separate-record main/task stage, without ordinary control/collision gates.
    SeparateMain,
    /// Separate-record native entry, gated only by pending unpaused tasks.
    SeparateHook,
    /// Caller has admitted this actor; task-system and hook-suppression gates still apply.
    OrdinaryHook,
    NativeHook,
    Animation,
    Entry,
    Tasks,
    Body(Thread),
}

/// An established active route-admission filter around the selected player's local position.
/// Distance uses map units. None at the call site means the shared exclusion switch is off.
#[derive(Debug, Clone, Copy)]
pub struct WalkRouteExclusion {
    pub selected_player: ScriptActorId,
    pub minimum_distance: i32,
}

/// Receiver-bound geometry retained by the ordinary wrapper for native locomotion.
/// Routed calls must supply a matching prepared query; candidate rebinding is unsupported.
#[derive(Clone, Copy)]
pub struct LocomotionGeometry<'a> {
    pub ground: ground::OrdinaryGroundQuery<'a>,
    pub environment: transition::ObstacleEnvironment,
}
impl std::fmt::Debug for LocomotionGeometry<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LocomotionGeometry")
            .field("environment", &self.environment)
            .finish_non_exhaustive()
    }
}

/// Controls, clock and settings for one `menuProc` step: up and down are the first two bindings
/// (forward and backward) and select is the fourth action binding. Elapsed BIOS ticks shorten the
/// repeat delay only in updates that advance at least one nominal tick.
fn menu_input(
    inputs: &ScriptInputs<'_>,
    dialogue: Option<&super::DialogueState>,
) -> Option<super::menu::MenuInput> {
    let held = inputs.player.player_controller?.held;
    Some(super::menu::MenuInput {
        up: held.forward,
        down: held.backward,
        select: held.action,
        tick: inputs.clock.combat_clock_sample?,
        elapsed_delay: inputs.clock.nominal_ticks? != 0,
        traverse_delay: i32::try_from(dialogue?.settings().menu_traverse_delay).ok()?,
    })
}

/// Borrowed installed animation data; opaque in debug output because the asset is large.
#[derive(Clone, Copy)]
pub struct AnimationData<'a>(pub &'a Animations);
impl std::fmt::Debug for AnimationData<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("AnimationData")
    }
}

/// Host callbacks borrowed for one stage. Missing services stay unavailable.
#[derive(Clone, Copy, Debug, Default)]
pub struct ScriptServices<'a> {
    pub ambient_sound: Option<&'a dyn cyrus_world::sound::AmbientSoundDriver>,
    pub combat_taunts: Option<&'a dyn super::CombatTauntSource>,
    pub dialogue_source: Option<&'a dyn super::DialogueSource>,
    /// The camera pose update the location natives run in their first invocation.
    pub camera_update: Option<super::camera::CameraUpdateHandle<'a>>,
}

/// Inputs supplied by the owning scheduler; missing values never imply a clock tick.
#[derive(Clone, Copy, Debug, Default)]
pub struct ScriptInputs<'a> {
    pub services: ScriptServices<'a>,
    pub hud: Option<&'a super::ScriptHud>,
    /// Caller-established shell context for item operations; absence is unknown.
    pub shell_execution: Option<bool>,
    pub clock: ScriptClock<'a>,
    pub switches: EngineSwitches,
    pub player: PlayerInputs<'a>,
    pub activation: Option<&'a super::ActivationInputs>,
    /// Installed animation data for natives that read model vertices; the ordinary update supplies it.
    pub animations: Option<AnimationData<'a>>,
    /// Caller-admitted weapon and taunt gates for synchronous beginCombat.
    pub combat_entry: Option<CombatEntryInputs>,
    pub sampled_locomotion: SampledLocomotion,
    /// Live receiver-bound queries take precedence over caller-sampled checks.
    pub locomotion_geometry: Option<LocomotionGeometry<'a>>,
    /// What preparing collision geometry bound to the selected player needs, for natives that
    /// move the player from another actor's script.
    pub player_collision: Option<PlayerCollisionSource<'a>>,
}

/// Clock values of one scheduled update. Each value is absent unless the scheduler sampled it.
#[derive(Clone, Copy, Debug, Default)]
pub struct ScriptClock<'a> {
    /// Raw current BIOS-clock sample for combat pacing, independent of nominal ticks.
    pub combat_clock_sample: Option<u32>,
    /// Optional recorded decision-entry service; ordinary gameplay uses the raw sample.
    pub decision_clock: Option<&'a dyn super::replay_clock::DecisionClock>,
    pub nominal_ticks: Option<u32>,
    /// Q8 frame scale: 256 is one nominal tick at the normal frame rate.
    pub frame_scale: Option<u32>,
    /// Whole finer-counter increments and the measured FPS of this update's clock step.
    pub fine_ticks: Option<u32>,
    pub step_fps: Option<u32>,
}

impl ScriptClock<'_> {
    /// `ticks` nominal ticks at the normal frame rate (frame scale 256), with nothing else sampled.
    pub fn nominal(ticks: u32) -> Self {
        Self {
            nominal_ticks: Some(ticks),
            frame_scale: Some(256),
            ..Self::default()
        }
    }
}

/// Shared engine and cheat switches. Each field states what its absence means.
#[derive(Clone, Copy, Debug, Default)]
pub struct EngineSwitches {
    /// Shared drevil state; absence remains unknown when fatal health needs it.
    pub death_suppressed: Option<bool>,
    /// Shared goldfinger state: the selected player's burning torch is held at a full counter.
    /// Absence is the cheat being off.
    pub torch_retained: Option<bool>,
    /// Shared drno state: the entire ordinary update is skipped for every actor except the selected
    /// player and the camera actor. Absence is the cheat being off.
    pub actor_update_skipped: Option<bool>,
    /// Shared `task` state: whether the task scheduling system runs. Absence keeps the installed
    /// `SYSTEM.INI` switch.
    pub task_system: Option<bool>,
    /// Shared `animation` state tested for the value one: the movement natives wait for their
    /// requested group. Absence keeps the installed `SYSTEM.INI` switch.
    pub animation_system: Option<bool>,
    /// Shared `animation` state tested for nonzero: whether the animation system runs. Absence
    /// follows `animation_system`.
    pub animation_running: Option<bool>,
    /// Shared yeahbaby state: the selected player's ground-support probe is bypassed while a
    /// vertical debug key is held or the Home toggle is set. Absence is the cheat being off.
    pub ground_bypass: Option<bool>,
    /// Shared magiccarpet state (the value 1): the selected player's probe clears its falling
    /// byte and ends. Absence is the cheat being off.
    pub magic_carpet: Option<bool>,
    /// Shared moonraker state: the selected player skips the forward obstacle probes and the actor
    /// overlap pass of the late collision stage. Absence is the cheat being off.
    pub player_collision_skipped: Option<bool>,
    /// Explicit shared sample-reset flag from the owning engine update.
    pub sound_reset: Option<bool>,
}

/// Player keys and controller state sampled for this update; absence is unknown.
#[derive(Clone, Copy, Debug, Default)]
pub struct PlayerInputs<'a> {
    /// Held installed Activate binding for live logical-actor activation.
    pub activation_use_held: Option<bool>,
    /// Quick sword and quick health keys for the ordinary update's key handler.
    pub quick_keys: Option<super::QuickKeys>,
    /// Held script keys for `InKey` and `SpacePressed`.
    pub script_keys: Option<super::ScriptKeys>,
    pub player_query: Option<super::QueryInputs>,
    /// Explicit selected-player keyboard admission for the ordinary traversal.
    pub player_controller: Option<player::PlayerControllerInput<'a>>,
}

/// Caller-sampled locomotion checks for inspection without live geometry.
/// `ScriptInputs::locomotion_geometry` takes precedence when present.
#[derive(Clone, Copy, Debug, Default)]
pub struct SampledLocomotion {
    /// MoveBackward combat stance: whether the way 30 units ahead is blocked.
    pub blocked_ahead_30: Option<bool>,
    /// MoveForward: whether the forward step is clear.
    pub forward_step_clear: Option<bool>,
    /// An ordinary MoveLeft or MoveRight: whether the lateral step is clear.
    pub lateral_step_clear: Option<bool>,
}

/// Matching world geometry and traversal from which a native prepares the selected player's own
/// collision query.
#[derive(Clone, Copy)]
pub struct PlayerCollisionSource<'a> {
    pub scene: &'a crate::player::data::PlayerScene,
    pub animations: &'a cyrus_assets::animation::Animations,
    pub view: [i32; 2],
    pub actors: &'a [ScriptActorId],
}
impl std::fmt::Debug for PlayerCollisionSource<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PlayerCollisionSource")
            .field("view", &self.view)
            .finish_non_exhaustive()
    }
}

pub(crate) struct ScriptAnimation {
    pub(crate) playback: cyrus_world::animation::ActorAnimation,
    pub(crate) frame: Option<u32>,
}

/// Allocated ordinary-map and player control state, separate from animation playback.
/// Allocation and combat construction follow preservation's engine/animation.md.
/// Player role transitions and death/removal transitions remain unsupported.
/// The actor's directional action words: the DEF `action_flag` (pending) and `action` (accepted)
/// properties. `SetAction` sets pending bits; a late update promotes them into the accepted word
/// (preservation `docs/engine/SOUPPROPS.md`). Both keep all 32 bits a script writes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize)]
pub struct ActionWords {
    pub pending: u32,
    pub accepted: u32,
}

impl ActionWords {
    /// DEF `action_jump_right`: accepted, it selects the running jump motion.
    pub const JUMP_RIGHT: u32 = 1;
    /// DEF `action_jump_left`: accepted, it selects the left-lead running jump motion.
    pub const JUMP_LEFT: u32 = 2;
    /// Both directional jump bits.
    pub const JUMPS: u32 = Self::JUMP_RIGHT | Self::JUMP_LEFT;

    /// Both words, pending first.
    pub fn iter(&self) -> impl Iterator<Item = u32> {
        [self.pending, self.accepted].into_iter()
    }

    /// Both words, pending first.
    pub fn iter_mut(&mut self) -> impl Iterator<Item = &mut u32> {
        [&mut self.pending, &mut self.accepted].into_iter()
    }
}

impl From<[u32; 2]> for ActionWords {
    fn from([pending, accepted]: [u32; 2]) -> Self {
        Self { pending, accepted }
    }
}

impl PartialEq<[u32; 2]> for ActionWords {
    fn eq(&self, words: &[u32; 2]) -> bool {
        <[u32; 2]>::from(*self) == *words
    }
}

impl From<ActionWords> for [u32; 2] {
    fn from(words: ActionWords) -> Self {
        [words.pending, words.accepted]
    }
}

/// The receiver's AI scratch fields scripts read and write by property: `ai_var1` (the signed
/// location word `GotoLocation` stores), `ai_var2` and `ai_length`. Allocation zeroes the record and
/// then sets the first variable to minus one; reads of the word fields sign-extend them. The node
/// fields (`node`, `dnode`, `fdnode`) belong to [`super::ActorNavigation`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct AiRecord {
    /// `ai_var1`: the location word `GotoLocation` retains independently of AI mode and delay.
    pub var1: i16,
    pub var2: i16,
    pub length: i32,
}
impl Default for AiRecord {
    fn default() -> Self {
        Self {
            var1: -1,
            var2: 0,
            length: 0,
        }
    }
}

#[derive(Debug, Default, serde::Serialize)]
pub struct ActorControlState {
    pub navigation: super::ActorNavigation,
    pub point_command: super::PointCommandState,
    /// Runtime script flags, separate from installed attribute bytes.
    pub script_control: ScriptControl,
    /// The DEF `ai_type` lifecycle selector.
    pub ai_type: super::AiType,
    /// The DEF `ai_mode` byte, independent of the `ai_type` lifecycle selector.
    pub ai_mode: crate::script::AiMode,
    /// Receiver-owned unsigned AI delay, retained independently of mode and ordinary countdown.
    pub ai_delay: u8,
    /// The AI scratch fields scripts read and write by property.
    pub ai: AiRecord,
    /// Motion/weapon state, independent of the combat/death lifecycle selector.
    pub living_state: LivingState,
    /// Receiver-owned ordinary countdown; zero and 255 do not decrement.
    pub extra_time: u8,
    /// The `surface_time`, `jump_time`, `jump_height` and `anchor` bytes: no engine routine reads
    /// or writes them, so each only retains what a script stores (allocator zero otherwise).
    pub surface_time: u8,
    pub jump_time: u8,
    pub jump_height: u8,
    pub anchor: u8,
    /// Allocator-zeroed runtime motion bytes, independent of animation groups.
    #[serde(rename = "sliding_state")]
    pub slide_flag: u8,
    pub falling_state: JumpMotion,
    pub queued_motion: JumpMotion,
    pub motion_direction: MotionDirection,
    /// Retained movement-helper classification, distinct from displacement direction.
    pub motion_classification: MotionDirection,
    /// The pending (`action_flag`) and accepted (`action`) directional action words.
    pub actions: ActionWords,
    /// Allocator-zero action-transition counter; state-17 reset assigns six.
    pub action_transition_counter: u8,
    /// Ticks since the directional-state pending byte began, promoting it after 36.
    pub jump_window: u8,
    /// The DEF `move_counter` byte: a two-bit counter per [`StepDirection`](super::locomotion::StepDirection).
    pub move_counter: u8,
    /// The `move` triple: retained integer motion components. A rope release stores the speed
    /// queued motion 24 turns into a horizontal move in the last one (the installed jump-off speed
    /// plus the node's measured speed, negative for a backward jump); falls and obstacle
    /// interruption clear them.
    pub motion_vector: [i32; 3],
    /// The `ov` vector: the held ledge point in Q8. The ledge entry stores the selected record's point
    /// here and its heading in the second word of `move`; the ledge states read both back.
    pub ledge_point: [i32; 3],
    /// The `hand_pos` triple: the retained attachment point in Q8 that the hand and hilt model
    /// helpers (the Display natives and the equipped-weapon placements) store.
    pub hand_point: [i32; 3],
    /// The `hand_angle` triple: the placed model's pitch, heading and roll, stored by the same
    /// helpers. Plain dwords: a script write is not masked.
    pub hand_angles: [i32; 3],
    /// Original fall origin in Q8 and byte countdown, allocated as zero.
    pub fall_origin_y: i32,
    pub fall_timer: u8,
    /// The `rope_wait` countdown byte, allocator-zero: a rope release sets it to 24, ordinary updates
    /// count it down and the rope grab skips the released rope while it is nonzero. The weapon
    /// routines retain it.
    #[serde(rename = "jump_selector")]
    pub rope_wait: u8,
    /// Validity of the separately retained stable local position.
    pub stable_position_valid: bool,
    /// Separately retained stable local Q8 coordinates, allocated as zero.
    pub stable_local_position: [i32; 3],
    /// Accumulated sliding distance in Q8, cleared by ordinary jump entry.
    pub sliding_distance: i32,
    /// Collision-response marks (`last_collide`); the script wrapper clears them after its work.
    pub last_collide: super::CollisionFlags,
    /// Allocator-zero collision-response age (`last_collide_count`), advanced before the wrapper
    /// clears the marks.
    pub last_collide_count: u8,
    /// Original low-word overlap contact identifier; zero also denotes a static placement.
    pub overlap_contact_identifier: u16,
    /// Kind of the last ground-response record the selected player's ordinary support query chose.
    /// `PlayerOnScape` reads it.
    pub ground_kind: ground::GroundKind,
    pub rope_attached: bool,
    pub torch_burning: u8,
    /// The counter saved when a torch is put out, restored when it is lit again; zero starts afresh.
    pub torch_saved: u8,
    pub weapon_drawn: bool,
    /// Low byte assigned by admitted HandItem; None leaves initial attachment state unestablished.
    pub held_item: Option<u8>,
    pub object_update_excluded: bool,
    /// Presentation hidden state; this does not exclude script or animation updates.
    pub hidden: bool,
    /// The `invisible` byte: the body is not drawn while scripts, animation and collision go on.
    pub invisible: bool,
    /// The signed RAEX `scabbard0`/`scabbard1` words a script rewrote through `scabbard[0]` and
    /// `scabbard[1]`; None keeps the installed value the loader copied into the actor.
    pub scabbard_override: [Option<i16>; 2],
    /// The signed RAEX `grip0`/`grip1` words a script rewrote through `grip[0]` and `grip[1]`.
    pub grip_override: [Option<i16>; 2],
    /// The `yangle_change` word the model refresh stores: the heading change over the last
    /// ordinary update (the angle minus the update-start history, as a signed word).
    pub yangle_change: i16,
    /// Set by `KillMe`, cleared by `Resurrect`; independent of the death selector.
    pub killed: bool,
    /// Actor index of the object that created this one (`shoot`, `shootPlayer`, `DragonBreath`),
    /// the parent `projectileAI` measures range from and sends hits for.
    pub creator: Option<usize>,
    pub combat_death_default: Option<i32>,
    pub combat: Option<super::CombatControlState>,
}

pub struct ScriptActor {
    /// Allocator-zero class-message read cursor, independent of combat allocation.
    message_read: u8,
    /// Allocator-zero broadcast selection, independent of the class-message cursor.
    broadcast_index: u8,
    pub source: ScriptActorSource,
    /// Signed low word used by namespace lookup; absent for separate map object paths.
    pub runtime_identifier: Option<i16>,
    pub namespace: Option<String>,
    native_hook: Option<Call>,
    combat_taunts: Vec<CombatTaunt>,
    runtime: Option<Runtime>,
    pool_offsets: Option<cyrus_assets::script::ScriptPoolOffsets>,
    /// Created-record cleanup completed; runtime may also be absent during an active call.
    created_retired: bool,
    unavailable: Option<String>,
    attributes: Attributes,
    control: Option<ActorControlState>,
    surface: Option<cyrus_assets::surface::Surface>,
    model: model::ModelState,
    collision: Option<ground::OrdinaryCollisionShape>,
    player_movement: Option<player::PlayerMovement>,
    light: Option<light::LightState>,
    flat: Option<flat::FlatState>,
    pub(super) location_offsets: Vec<[i32; 3]>,
    tasks: super::tasks::NativeTasks,
    native_commands: [super::tasks::NativeTaskCommandState; 6],
    /// Stored actor default while no playback allocation is prepared.
    unprepared_animation_default: i16,
    animation: Option<ScriptAnimation>,
    animation_failure: Option<String>,
    update_failure: Option<String>,
}
/// What starting a shell script needs from its installed definition: the shared program, its
/// code origin and a copy of the initial local variables.
struct ShellTemplate {
    program: Arc<cyrus_soup::program::Program>,
    code_origin: u32,
    locals: Vec<i32>,
    namespace: Option<String>,
    native_hook: Option<Call>,
    combat_taunts: Vec<CombatTaunt>,
    location_offsets: Vec<[i32; 3]>,
    /// Installed attribute defaults, as an ordinary actor of this script starts with.
    attributes: Attributes,
}

impl ScriptActor {
    /// An object created after preparation: attributes from the installed defaults, control state
    /// and surface allocated as for an ordinary actor, the creator recorded by the caller.
    fn created(world: u32, index: usize, name: &str, template: &ShellTemplate) -> Self {
        let mut actor = Self::shell(world, index, name, Some(template));
        actor.source = ScriptActorSource::Created(name.to_owned());
        // Post-load objects use standalone records. The original leaves their runtime
        // identifier at zero instead of allocating an actor-pool slot.
        actor.runtime_identifier = Some(0);
        actor.attributes = template.attributes.clone();
        actor.control = Some(ActorControlState::default());
        actor.surface = Some(Surface::UNKNOWN);
        actor
    }

    /// A shell actor: no map object, zeroed temporary attributes and no persistent control.
    fn shell(world: u32, index: usize, name: &str, template: Option<&ShellTemplate>) -> Self {
        let context = format!("world {world} instance {index} actor {name} script");
        let (runtime, unavailable) = match template {
            Some(template) => match Runtime::from_shared(
                Arc::clone(&template.program),
                CodeOrigin(template.code_origin),
                template.locals.clone(),
                context.clone(),
            ) {
                Ok(runtime) => (Some(runtime), None),
                Err(error) => (None, Some(format!("{context}: {error:#}"))),
            },
            None => (None, Some(format!("{context}: program absent"))),
        };
        Self {
            message_read: 0,
            broadcast_index: 0,
            source: ScriptActorSource::Shell(name.to_owned()),
            runtime_identifier: None,
            namespace: template.and_then(|template| template.namespace.clone()),
            native_hook: template.and_then(|template| template.native_hook.clone()),
            combat_taunts: template
                .map(|template| template.combat_taunts.clone())
                .unwrap_or_default(),
            runtime,
            pool_offsets: None,
            created_retired: false,
            unavailable,
            attributes: Attributes::default(),
            control: None,
            surface: None,
            model: Default::default(),
            collision: None,
            player_movement: None,
            light: None,
            flat: None,
            location_offsets: template
                .map(|template| template.location_offsets.clone())
                .unwrap_or_default(),
            tasks: Default::default(),
            native_commands: Default::default(),
            unprepared_animation_default: 0,
            animation: None,
            animation_failure: None,
            update_failure: None,
        }
    }

    pub fn name(&self) -> &str {
        self.source.name()
    }

    /// Mirror the falling byte into the animation, whose mask-4 `Transition` commands read it.
    /// Call after every write to the byte and before an ordinary update steps the animation.
    fn sync_falling_motion(&mut self) {
        let active = self
            .control
            .as_ref()
            .is_some_and(|control| control.falling_state != JumpMotion::NONE);
        if let Some(animation) = self.animation.as_mut() {
            animation.playback.set_motion_active(active);
        }
    }
    fn ordinary_collision_role(&self) -> bool {
        matches!(
            self.source,
            ScriptActorSource::Player | ScriptActorSource::AlternatePlayer
        ) || self
            .placement()
            .is_some_and(|placement| placement.object_type == PlacementType::MODEL)
    }

    pub fn placement(&self) -> Option<&Instance> {
        match &self.source {
            ScriptActorSource::Map(placement) => Some(placement),
            _ => None,
        }
    }
    pub fn runtime(&self) -> Option<&Runtime> {
        self.runtime.as_ref()
    }
    /// Prepared attribute bytes, including immediate script writes and backup copies.
    pub fn attributes(&self) -> &Attributes {
        &self.attributes
    }
    /// Retained ordinary-map/player allocation state; separate records have no persistent control.
    pub fn control_state(&self) -> Option<&ActorControlState> {
        self.control.as_ref()
    }
    /// The actor this one stands on, as its ground or landing response left it.
    pub fn support_actor(&self) -> Option<ScriptActorId> {
        self.model.support.actor
    }
    pub(super) fn bound_animation_group(&self) -> Option<Option<AnimationGroup>> {
        self.animation
            .as_ref()
            .map(|animation| animation.playback.current_group())
    }
    /// Sticky script or animation failure; failed effects are never retried.
    pub fn failure(&self) -> Option<&str> {
        self.update_failure
            .as_deref()
            .or_else(|| self.animation_failure())
            .or_else(|| self.runtime.as_ref().and_then(Runtime::failure))
    }
    /// Retained animation construction or advancement failure, separate from SOUP errors.
    pub fn animation_failure(&self) -> Option<&str> {
        self.animation_failure.as_deref().or_else(|| {
            self.animation
                .as_ref()
                .and_then(|animation| animation.playback.failure())
        })
    }
    /// Whether a caller has initialized or explicitly bound animation playback.
    pub fn animation_initialized(&self) -> bool {
        self.animation.is_some()
    }
    pub fn unavailable(&self) -> Option<&str> {
        self.unavailable.as_deref()
    }
}

/// Logical world state shared by inspection and camera-centered ordinary updates.
/// The most calls the watch log keeps before it drops new ones.
pub const NATIVE_LOG_LIMIT: usize = 4096;

/// One call to a watched native: the function, the script name of the actor that made it and its
/// integer arguments in order (actor and string arguments are left out).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NativeCall {
    pub function: Native,
    pub actor: String,
    pub integers: Vec<i32>,
}

/// One actor as an observer sees it (`ScriptWorld::actor_facts`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ActorFact<'a> {
    /// The actor's script name.
    pub name: &'a str,
    /// Position in Q8 map units (256 to a map unit), original axes; none before spatial state.
    pub position: Option<[i32; 3]>,
    /// The `attr_health` byte.
    pub health: u8,
    /// A script hid it (`HideMe`), so it is not drawn.
    pub hidden: bool,
}

pub struct ScriptWorld {
    pub world: u32,
    pub content_id: String,
    generation: u64,
    authored_pool: Option<authored_pool::AuthoredPool>,
    flags: Vec<i32>,
    flag_state: super::flags::Flags,
    updates: cyrus_assets::script::UpdateSettings,
    /// The `animation` state's value-one test, which the movement natives' wait on the requested
    /// group uses; `None` follows `updates.animation_system` (the nonzero test).
    animation_strict: Option<bool>,
    player_distance_override: bool,
    actors: Vec<ScriptActor>,
    /// Installed script definitions a shell can be started from after preparation.
    shell_templates: BTreeMap<String, ShellTemplate>,
    spatial: Option<super::spatial::SpatialWorld>,
    activation: super::ActivationState,
    globals: super::GameplayGlobals,
    task_calls: BTreeMap<(CodeOrigin, u32), Call>,
    /// While a call routed to another actor runs, the actor that made it: the original's current
    /// script actor, which `Offset` attaches. Transient.
    routed_caller: Option<usize>,
    player_state: selected_player::SelectedPlayer,
    observed: observations::Observations,
    combat: combat_tables::CombatTables,
    /// Letters whose key state word `PressKey` cleared and that have not been released since.
    /// Input state, not saved gameplay state.
    consumed_letters: u32,
    texture_frames: flat::TextureFrames,
    node_timer: Option<i32>,
    references: Vec<Property>,
    names: BTreeMap<i16, usize>,
    actor_lists: Option<super::order::ActorLists>,
    markers: Option<super::markers::Markers>,
    walk_nodes: Option<super::navigation::WalkNodeReservations>,
    next_combat_index: i32,
    ordinary_prepared: bool,
    /// Ordinary updates this logical world has executed. Observation only: never saved, and
    /// zero again after a restore.
    ordinary_updates: u64,
    selected_wall_contacts: std::collections::VecDeque<u64>,
    actor_prelighting: Option<BTreeMap<usize, ActorPrelight>>,
    /// The model candidate list of the latest ordinary candidate gather. The original keeps one
    /// global list, so a receiver that gathers none reads its predecessor's; transient, never saved.
    retained_candidates: cyrus_collision::candidates::CollisionCandidates,
    /// Frame transient models the hand and hilt display natives placed; emptied at the start of
    /// every ordinary update (the original's per-frame pool reset), never saved.
    display_attachments: Vec<super::attachment::DisplayAttachment>,
    model_admission: Option<model::AdmissionState>,
    map_updates: super::map_updates::MapUpdates,
    /// Shared surface-query veto; absent until an assigning query establishes it.
    surface_veto: Option<bool>,
    /// Water and lava transitions the selected player's forward probes noticed, in query order;
    /// the caller that owns the random stream and sound sink runs them right after the probe.
    pending_surface_transitions: Vec<SurfaceTransition>,
    /// Whether the actor now updating was rolled back this update (the original's shared changed
    /// flag): the stable-position or water rollback restored its pose. Cleared as each ordinary
    /// update starts; never saved.
    rolled_back: bool,
    /// The session flag the Home key toggles for the yeahbaby ground bypass; it is read by the
    /// ground probe only while the cheat is on and is not reset by turning the cheat off.
    ground_bypass_toggle: bool,
    /// The camera session, its installed settings and its transient input state.
    camera: camera::WorldCamera,
    /// Installed `[system]` `standing_height`, learned when collision shapes are prepared.
    standing_height: Option<i32>,
    /// The image the running `ViewGXA` task has the host draw over the world frame.
    gxa_overlay: Option<super::tasks::GxaOverlay>,
    effects: Option<EnvironmentalEffects>,
    /// Retained ropes of the installed `MPRP` records; rebuilt on preparation and restored from
    /// the world's [`WorldSnapshot`] when a session replacement is loaded.
    ropes: Vec<cyrus_game::rope::Rope>,
}
impl ScriptWorld {
    /// Cancel native VM continuations and actor-owned task records before disposal.
    fn cancel_native_tasks(&mut self) -> Result<()> {
        for (index, actor) in self.actors.iter_mut().enumerate() {
            if let Some(runtime) = actor.runtime.as_mut() {
                runtime
                    .cancel_tasks_with(|token| actor.tasks.cancel(token))
                    .with_context(|| format!("world {} actor {index}", self.world))?;
            }
        }
        Ok(())
    }

    /// Index of the selected player (CYRUS, or GREMLIN while the swap state is set).
    pub(super) fn selected_player_index(&self) -> Option<usize> {
        selected_player_index(&self.actors, &self.globals)
    }

    /// Whether the `yeahbaby` Insert step holds the camera limiter suspended.
    pub fn yeahbaby_insert_active(&self) -> bool {
        self.camera.insert_flag
    }

    /// Whether the Home toggle of the yeahbaby ground bypass is set.
    pub fn ground_bypass_toggle(&self) -> bool {
        self.ground_bypass_toggle
    }

    /// Watch calls to these natives: each call is logged for [`Self::take_native_calls`] until the
    /// log holds [`NATIVE_LOG_LIMIT`] entries. An empty set stops watching.
    pub fn watch_natives(&mut self, natives: BTreeSet<Native>) {
        self.observed.native_watch = natives;
        if self.observed.native_watch.is_empty() {
            self.observed.native_calls.clear();
        }
    }

    /// The watched native calls made since the last call, oldest first.
    pub fn take_native_calls(&mut self) -> Vec<NativeCall> {
        std::mem::take(&mut self.observed.native_calls)
    }

    /// A mod's jump scales for the selected player. A change waits until the player is on the
    /// ground, so a jump or fall already under way keeps one height throughout.
    pub fn set_player_tuning(&mut self, tuning: crate::player::input::PlayerTuning) {
        let airborne = self
            .selected_player_index()
            .and_then(|index| self.actors[index].control.as_ref())
            .is_some_and(|control| {
                control.queued_motion != JumpMotion::NONE
                    || control.falling_state != JumpMotion::NONE
            });
        if !airborne {
            self.player_state.tuning = tuning;
        }
    }

    /// What a mod asks of the selected player this update; see [`crate::player::input::PlayerRequests`].
    pub fn set_player_requests(&mut self, requests: crate::player::input::PlayerRequests) {
        // A NaN, negative or absent pace is the original's.
        self.player_state.tempo.0 = requests
            .tempo
            .filter(|tempo| tempo.is_finite() && *tempo > 0.0)
            .map_or(1.0, |tempo| tempo.min(8.0));
        self.player_state.requests = requests;
    }

    /// `attr_jump_height` of an actor, scaled by a mod's tuning for the selected player. Jump and
    /// fall arithmetic read it through here so they agree for the length of a jump.
    /// The selected player's `attr_jump_height` as the jump and fall arithmetic read it, after a
    /// mod's tuning.
    pub fn selected_jump_height(&self) -> Option<u8> {
        self.selected_player_index()
            .map(|index| self.jump_height_of(index))
    }

    pub(super) fn jump_height_of(&self, index: usize) -> u8 {
        let base = self.actors[index].attributes[Attribute::JumpHeight];
        if self.selected_player_index() == Some(index) {
            (f32::from(base) * self.player_state.tuning.jump_height)
                .round()
                .clamp(0.0, 255.0) as u8
        } else {
            base
        }
    }

    pub fn selected_player(&self) -> Option<ScriptActorId> {
        self.id(self.selected_player_index()?).ok()
    }

    /// Whether the actor is a map cell actor outside the current view window. The world draw
    /// traversal walks the same window list as the ordinary update, so such an actor is not drawn.
    pub fn outside_view_window(&self, actor: ScriptActorId) -> bool {
        actor.generation == self.generation
            && self
                .actor_lists
                .as_ref()
                .is_some_and(|lists| lists.outside_window(actor.index))
    }

    /// Console `item add`: one acquisition through the session inventory, as `AddItem` does. An
    /// empty-selection repair assigns the selected player's weapon attribute.
    pub fn add_player_item(&mut self, hud: &super::ScriptHud, item: u16) -> Result<()> {
        anyhow::ensure!(hud.inventory_ready()?, "item add: inventory unavailable");
        let player = self
            .selected_player()
            .context("item add: no selected player")?;
        let actors = &mut self.actors;
        hud.add_item(item, 1, &mut |weapon| {
            actors[player.index].attributes[Attribute::Weapon] = weapon;
            Ok(())
        })
    }

    /// Return the selected player's state for the engine-owned torch sound.
    /// The sound host supplies the positional mixer and remembers its channel;
    /// this method only exposes the authoritative logical actor state.
    pub fn selected_player_torch_sound(&self) -> Result<Option<(ScriptActorId, bool, [i32; 3])>> {
        let Some(id) = self.selected_player() else {
            return Ok(None);
        };
        let index = self.resolve(id)?;
        let burning = self.actors[index]
            .control
            .as_ref()
            .context("selected player torch state unavailable")?
            .torch_burning
            != 0;
        Ok(Some((id, burning, self.query_position(id)?)))
    }

    /// The image a running `ViewGXA` task has the host draw over the world frame, if any.
    pub fn gxa_overlay(&self) -> Option<&super::tasks::GxaOverlay> {
        self.gxa_overlay.as_ref()
    }

    /// Publish the current logical camera to the synchronous sample owner, never its render glide.
    pub fn publish_sound_listener(&self, driver: &dyn cyrus_world::sound::AmbientSoundDriver) {
        driver.publish_listener(self.camera.state.as_ref().map(|camera| {
            cyrus_world::sound::ListenerPose {
                position: camera.current.position,
                yaw: cyrus_world::heading::wrap(camera.current.angles[1] as u16),
            }
        }));
    }

    /// Retained camera session, when the world has both a player and a CAMERA instance.
    pub fn camera(&self) -> Option<&super::camera::CameraState> {
        self.camera.state.as_ref()
    }

    /// Prepare ordinary-world markers from the matching sidecar before script execution.
    /// Preparation is atomic and cannot replace marker state within a world generation.
    pub fn prepare_markers(&mut self, data: &Animations) -> Result<()> {
        data.require_version()?;
        anyhow::ensure!(
            data.world == self.world
                && data.metadata["script_content_id"].as_str() == Some(&self.content_id),
            "world {} marker/script cache generation mismatch; re-export the world",
            self.world
        );
        anyhow::ensure!(
            self.markers.is_none(),
            "world {} markers already prepared",
            self.world
        );
        self.markers = Some(
            super::markers::Markers::prepare(&data.metadata)
                .with_context(|| format!("world {} marker preparation", self.world))?,
        );
        Ok(())
    }

    /// Actors registered as moved and awaiting regional selection, in registration order.
    pub fn pending_map_updates(&self) -> &[usize] {
        self.map_updates.as_slice()
    }

    /// Consume movement registrations before regional selection, in first-registration order.
    /// View coordinates use Q8 units. The caller supplies the original VM map-exclusion state.
    /// Excluded passes consume registrations without changing cell membership.
    pub fn flush_map_updates(&mut self, view: [i32; 3], excluded: bool) -> Result<()> {
        self.consume_map_updates(view, excluded)
    }

    fn consume_map_updates(&mut self, view: [i32; 3], excluded: bool) -> Result<()> {
        if self.map_updates.is_empty() {
            return Ok(());
        }
        if self.actor_lists.is_none() {
            self.actor_lists = Some(super::order::ActorLists::new(&self.actors)?);
        }
        let pending = self.map_updates.take();
        if excluded {
            return Ok(());
        }
        let spatial = self
            .spatial
            .as_ref()
            .context("deferred movement spatial state unavailable")?;
        let lists = self.actor_lists.as_mut().expect("actor lists prepared");
        for index in pending {
            let actor = &self.actors[index];
            if actor
                .placement()
                .is_none_or(|placement| placement.active != 0)
            {
                continue;
            }
            let pose = spatial.actor(index)?;
            lists
                .relocate(index, pose.local.position, pose.linked_position, view)
                .with_context(|| {
                    format!(
                        "world {} instance {index} actor {} deferred relocation",
                        self.world,
                        actor.name()
                    )
                })?;
        }
        Ok(())
    }

    /// Normal fresh-world update-list membership, before runtime actor exclusions.
    /// View coordinates use integer map units. Cell and persistent lists retain
    /// reverse creation order; the 18-cell window omits its corners and excludes
    /// `attr_short_mapping` actors on its outer border. The selection is retained until
    /// the starting cell changes, following preservation's `engine/animation.md`.
    /// Dynamic allocation, removal and cell migration require separate lifecycle support.
    pub fn ordinary_actors(&mut self, view: [i32; 2]) -> Result<&[ScriptActorId]> {
        if self.actor_lists.is_none() {
            self.actor_lists = Some(
                super::order::ActorLists::new(&self.actors)
                    .with_context(|| format!("world {} ordinary actor lists", self.world))?,
            );
        }
        let published_camera = self.camera.state.as_ref().and_then(|camera| {
            self.spatial(camera.camera_actor).ok()?;
            Some(camera.current.position)
        });
        self.actor_lists
            .as_mut()
            .expect("actor lists prepared")
            .select(&self.actors, self.generation, view, published_camera)
            .with_context(|| format!("world {} ordinary actor list", self.world))
    }

    /// Prepare ordinary map poses and unique attachment families transactionally.
    /// Separate map records retain position with cleared temporary orientation;
    /// standalone roles still require their own spatial owners.
    pub fn prepare_spatial(&mut self) -> Result<()> {
        anyhow::ensure!(
            self.spatial.is_none(),
            "world {} spatial state already prepared",
            self.world
        );
        self.spatial = Some(
            super::spatial::SpatialWorld::prepare(&self.actors)
                .with_context(|| format!("world {} spatial preparation", self.world))?,
        );
        Ok(())
    }

    fn query_is_dead(
        &self,
        id: ScriptActorId,
        selected_player: Option<ScriptActorId>,
    ) -> Result<bool> {
        let index = self.resolve(id)?;
        if selected_player == Some(id)
            && self
                .globals
                .player_hit_inhibited()
                .context("IsDead: selected-player hit inhibition unavailable")?
        {
            return Ok(true);
        }
        Ok(self.actors[index]
            .control
            .as_ref()
            .context("IsDead: actor death lifecycle unavailable")?
            .ai_type
            == AiType::DEAD)
    }

    /// `FixSlaveAngle(axis, angle)`: a slave sets one local angle component so that, added to its
    /// master group's angle, the component equals `angle` modulo 2048. The group angle table the
    /// original reads holds, per master group, the master's accumulated angles from the latest
    /// family update, which is the master's effective pose here. Axis 0 is pitch, 1 yaw and any
    /// other value roll; nothing else changes (the other components, the effective pose and the
    /// matrix wait for the next family refresh). A receiver without a slave group is unchanged. A
    /// slave group reads its retained group-angle table even when no current master visits it.
    fn fix_slave_angle(&mut self, id: ScriptActorId, axis: i32, angle: i32) -> Result<()> {
        let index = self.resolve(id)?;
        let group = self.actors[index].attributes[Attribute::Slave];
        if group == 0 {
            return Ok(());
        }
        let spatial = self
            .spatial
            .as_ref()
            .context("FixSlaveAngle: spatial state not prepared")?;
        let master_angles = spatial.family_angles(group);
        let component = match axis {
            0 => 0,
            1 => 1,
            _ => 2,
        };
        let local = angle.wrapping_sub(master_angles[component]) & 2047;
        self.spatial
            .as_mut()
            .context("FixSlaveAngle: spatial state not prepared")?
            .actor_mut(index)?
            .local
            .angles[component] = local;
        Ok(())
    }

    /// The previous-position counterpart of [`Self::query_position`]: the previous attached
    /// position with `attr_slave`, else the link record's previous cached position, else the
    /// previous local position.
    pub(super) fn query_previous_position(&self, id: ScriptActorId) -> Result<[i32; 3]> {
        let index = self.resolve(id)?;
        let actor = self.spatial(id)?;
        if self.actors[index].attributes[Attribute::Slave] != 0 {
            actor
                .previous_effective_position
                .context("attached query previous effective position unavailable")
        } else if actor.linked_position.is_some() {
            Ok(actor.link_previous)
        } else {
            Ok(actor.previous_local_position)
        }
    }

    /// The position the ground and support probes read, as the original's query-position selector
    /// picks it: the composed attached position with `attr_slave`, else the linked record's cached
    /// position, else the local position.
    pub(super) fn query_position(&self, id: ScriptActorId) -> Result<[i32; 3]> {
        let index = self.resolve(id)?;
        let actor = self.spatial(id)?;
        if self.actors[index].attributes[Attribute::Slave] != 0 {
            Ok(actor
                .effective
                .context("query attached position unavailable")?
                .position)
        } else {
            Ok(actor.linked_position.unwrap_or(actor.local.position))
        }
    }

    /// Initialize a standalone player role's authoritative pose once per world generation.
    /// The caller supplies established entry coordinates in Q8 and wrapped angles.
    /// This does not settle ground, initialize animation, or run the controller.
    pub fn initialize_player_spatial(
        &mut self,
        id: ScriptActorId,
        position: [i32; 3],
        angles: [u16; 3],
    ) -> Result<()> {
        let index = self.resolve(id)?;
        let actor = &self.actors[index];
        anyhow::ensure!(
            matches!(
                actor.source,
                ScriptActorSource::Player | ScriptActorSource::AlternatePlayer
            ),
            "world {} instance {index}: spatial player initialization requires a player role",
            self.world
        );
        self.spatial
            .as_mut()
            .context("spatial state not prepared")?
            .initialize_player(index, actor, position, angles)
            .with_context(|| {
                format!(
                    "world {} instance {index}: player spatial initialization",
                    self.world
                )
            })
    }

    /// Select an ordered combat taunt for an already admitted invocation.
    /// Supports begin-combat, hurt, death and opponent-unarmed types, following
    /// preservation config/combat-ini.md. Each matching nonzero label consumes
    /// one shared random draw. Death alone falls back to hurt when none matched.
    /// The caller owns eligibility and prepared presentation dependencies; this
    /// does not enter combat or admit the generic timed selection path.
    pub fn select_ordered_combat_taunt(
        &self,
        id: ScriptActorId,
        trigger: TauntType,
        random: &mut cyrus_game::random::EngineRandom,
    ) -> Result<Option<&CombatTaunt>> {
        let index = self.resolve(id)?;
        anyhow::ensure!(
            matches!(
                trigger,
                TauntType::BEGIN_COMBAT
                    | TauntType::HURT_BY_OPPONENT
                    | TauntType::DEATH
                    | TauntType::UNARMED_MALE_OPPONENT
                    | TauntType::UNARMED_FEMALE_OPPONENT
            ),
            "world {} instance {index}: combat taunt type {trigger} requires timed selection",
            self.world
        );
        Ok(select_combat_taunt(&self.actors[index], trigger, random))
    }

    /// Read stored actor surface state; unsupported object paths have no established value.
    pub fn actor_surface(&self, id: ScriptActorId) -> Result<Surface> {
        let index = self.resolve(id)?;
        self.actors[index].surface.with_context(|| {
            format!(
                "world {} instance {index} actor {} surface state unavailable",
                self.world,
                self.actors[index].name()
            )
        })
    }

    /// Current selected-player item gates from the logical actor, never presentation defaults.
    /// Player switching and prompt lineup scheduling remain separate unsupported services.
    /// Acceptance-run tool for the control port's `set_attribute`: write one attribute byte of the
    /// actor at `index`, for example a health of zero to reach a script's death branch without
    /// playing the fight.
    pub fn set_actor_attribute(&mut self, index: usize, attribute: usize, value: u8) -> Result<()> {
        let actor = self
            .actors
            .get_mut(index)
            .with_context(|| format!("set attribute: no actor {index}"))?;
        *actor
            .attributes
            .bytes_mut()
            .get_mut(attribute)
            .with_context(|| format!("set attribute: no attribute {attribute}"))? = value;
        Ok(())
    }

    /// Acceptance-run tool for the control port's `mark_dead`: set the actor's health to zero and
    /// its lifecycle selector to eight, the state `IsDead` reads, without the death animation or
    /// sounds, so a script's death branch can be reached without playing the fight.
    pub fn mark_actor_dead(&mut self, index: usize) -> Result<()> {
        let actor = self
            .actors
            .get_mut(index)
            .with_context(|| format!("mark dead: no actor {index}"))?;
        actor.attributes[Attribute::Health] = 0;
        anyhow::ensure!(
            actor.control.is_some(),
            "mark dead: actor {index} has no control state"
        );
        self.set_actor_ai_type(index, AiType::DEAD);
        Ok(())
    }

    /// What the island map screen reads when it opens.
    pub fn island_map_world(&self) -> crate::island_map::IslandMapWorld {
        let player = self.selected_player_index();
        crate::island_map::IslandMapWorld {
            world: self.world,
            player: player
                .and_then(|index| self.id(index).ok())
                .and_then(|id| self.spatial(id).ok())
                .map(|spatial| spatial.local.position),
            lockout: self.globals.lockout(),
            player_type: player.map(|index| self.actors[index].attributes[Attribute::PlayerType]),
        }
    }

    pub fn player_activation_state(&self) -> Result<(ScriptActorId, super::ActivationActor)> {
        let index = self
            .selected_player_index()
            .context("selected player absent")?;
        let actor = &self.actors[index];
        let control = actor
            .control
            .as_ref()
            .context("selected player control state unavailable")?;
        let id = self.id(index)?;
        Ok((
            id,
            super::ActivationActor {
                state: control.living_state,
                on_rope: control.rope_attached,
                water_state: self.actor_surface(id)?,
                torch_burning: control.torch_burning,
                weapon_assigned: control.combat_death_default.is_some(),
                weapon_drawn: control.weapon_drawn,
                animation: actor
                    .bound_animation_group()
                    .map(|group| super::ActivationAnimation { group }),
            },
        ))
    }

    /// Commit the actor driver's stored surface, including assignments before a failed transition.
    /// SOUP water predicates consume this value without querying terrain again.
    pub fn set_actor_surface(
        &mut self,
        id: ScriptActorId,
        surface: cyrus_assets::surface::Surface,
    ) -> Result<()> {
        let index = self.resolve(id)?;
        self.actors[index].surface = Some(surface);
        Ok(())
    }

    /// Acceptance-run and test tool: put the actor in or out of the slope response's slide, whose
    /// only writer is the ordinary slope response.
    #[cfg(feature = "test-support")]
    pub fn set_actor_sliding(&mut self, id: ScriptActorId, sliding: bool) -> Result<()> {
        let index = self.resolve(id)?;
        self.actors[index]
            .control
            .as_mut()
            .with_context(|| format!("set sliding: actor {index} has no control state"))?
            .slide_flag = u8::from(sliding);
        Ok(())
    }

    /// Authoritative local and composed pose for this generation's actor.
    pub fn spatial(&self, id: ScriptActorId) -> Result<&super::ActorSpatial> {
        let index = self.resolve(id)?;
        self.spatial
            .as_ref()
            .context("spatial state not prepared")?
            .actor(index)
    }

    /// Snapshot local position and angles at the explicit ordinary actor update boundary.
    pub fn snapshot_spatial(&mut self, id: ScriptActorId) -> Result<()> {
        let index = self.resolve(id)?;
        self.spatial
            .as_mut()
            .context("spatial state not prepared")?
            .actor_mut(index)?
            .snapshot();
        self.refresh_linked_position(index)
    }

    /// Restore the current attribute-controlled axes after this actor's movement/script work.
    /// Matrix and family refresh remain separate later stages.
    pub fn restore_axis_locks(&mut self, id: ScriptActorId) -> Result<()> {
        let index = self.resolve(id)?;
        self.spatial
            .as_mut()
            .context("spatial state not prepared")?
            .actor_mut(index)?
            .restore_axis_locks(&self.actors[index].attributes)
            .with_context(|| format!("world {} instance {index} axis locks", self.world))
    }

    /// Refresh an unattached actor matrix without consuming its angle snapshot.
    pub fn refresh_transform(&mut self, id: ScriptActorId) -> Result<()> {
        let index = self.resolve(id)?;
        let selected = self.selected_player_index() == Some(index);
        let spatial = self
            .spatial
            .as_mut()
            .context("spatial state not prepared")?
            .actor_mut(index)?;
        if selected {
            spatial.refresh_player_transform()
        } else {
            spatial.refresh_transform()
        }
    }

    /// Explicit family pass, publishing attached model transforms even without geometry.
    /// Retains root model snapshots and selected geometry, radius and animation.
    /// Does not infer timing or actor update eligibility.
    pub fn refresh_families(&mut self) -> Result<()> {
        let spatial = self
            .spatial
            .as_mut()
            .context("spatial state not prepared")?;
        spatial
            .refresh_families()
            .with_context(|| format!("world {} attachment refresh", self.world))?;
        for (index, actor) in self.actors.iter_mut().enumerate() {
            if !spatial.is_initialized(index)? {
                continue;
            }
            let state = spatial.actor(index)?;
            if state.parent.is_none() {
                continue;
            }
            let pose = state
                .effective
                .context("refreshed family pose unavailable")?;
            let position = pose.position.map(|value| (value >> 8) as f32);
            actor.model.position = Some(position);
            if let Some(current) = actor.model.current.as_mut() {
                current.pose = pose;
                current.position = position;
            }
        }
        Ok(())
    }

    /// Gameplay-global state shared by native calls and activation presentation.
    pub fn globals(&self) -> &super::GameplayGlobals {
        &self.globals
    }
    /// Borrow the topic-selection owner state without changing actor identity.
    pub fn globals_mut(&mut self) -> &mut super::GameplayGlobals {
        &mut self.globals
    }

    /// Atomically select CYRUS or GREMLIN for host-owned player binding.
    ///
    /// The original swaps two standalone player records, then reloads camera record zero from
    /// the selected role's installed camera defaults.  This method owns only that logical-world
    /// portion of the transaction: a host must rebind its entity, controller and presentation
    /// after the returned identity is published.  Both roles are required even when selecting
    /// the currently active one, so a partial world cannot silently enter a swapped state.
    pub fn select_player(&mut self, swapped: bool) -> Result<ScriptActorId> {
        let player = self
            .actors
            .iter()
            .position(|actor| matches!(actor.source, ScriptActorSource::Player))
            .context("selected-player swap: CYRUS role unavailable")?;
        let alternate = self
            .actors
            .iter()
            .position(|actor| matches!(actor.source, ScriptActorSource::AlternatePlayer))
            .context("selected-player swap: GREMLIN role unavailable")?;
        let selected = if swapped { alternate } else { player };
        let selected_id = self.id(selected)?;

        // Build the camera mutation before changing the selector.  A malformed camera record
        // therefore leaves both the selector and camera state untouched.
        let next_camera = self
            .camera
            .state
            .as_ref()
            .map(|camera| {
                let mut next = camera.clone();
                next.reload_player_defaults(
                    &self.camera.settings,
                    selected_id,
                    self.actors[selected].attributes[Attribute::PlayerType],
                )?;
                Ok::<_, anyhow::Error>(next)
            })
            .transpose()?;

        // Deferred probes belong to the outgoing selection, never its replacement.
        // Re-selecting the same role preserves its pending work.
        if self.selected_player_index() != Some(selected) {
            self.pending_surface_transitions.clear();
        }
        self.globals.player_swapped = swapped;
        if let Some(camera) = next_camera {
            self.camera.state = Some(camera);
        }
        Ok(selected_id)
    }

    /// Shared ownership and pending text; fresh world preparation resets both.
    pub fn activation(&self) -> &super::ActivationState {
        &self.activation
    }

    fn validate_activation(&self, inputs: &super::ActivationInputs) -> Result<()> {
        let player = self.resolve(inputs.player)?;
        anyhow::ensure!(
            self.selected_player_index() == Some(player),
            "activation player is not the selected player"
        );
        for &index in inputs.actors.keys() {
            self.id(index)?;
        }
        Ok(())
    }

    /// Advance one explicit overlay update using the same world-owned prompt as SOUP.
    /// The caller supplies nominal ticks and the selected player's current conditions.
    pub fn activation_overlay(
        &mut self,
        inputs: &super::ActivationInputs,
        ticks: u32,
        cycle_held: bool,
        override_ticks: u32,
    ) -> Result<super::ActivationOverlay> {
        self.validate_activation(inputs)?;
        let overlay = self.activation.overlay(
            inputs,
            &self.actors[inputs.player.index],
            ticks,
            cycle_held,
            override_ticks,
            self.globals.lockout(),
        )?;
        self.activation.record_shown(&overlay);
        Ok(overlay)
    }

    /// Bounded diagnostics carry logical state, never installed bytecode.
    pub fn inspect(&self, offset: usize, limit: usize) -> serde_json::Value {
        serde_json::json!({
            "world": self.world, "generation": self.generation, "content_id": self.content_id, "total": self.actors.len(),
            "activation": self.activation, "globals": self.globals,
            "actors": self.actors.iter().enumerate().skip(offset).take(limit.min(64)).map(|(index, actor)| serde_json::json!({
                "id": ScriptActorId { generation: self.generation, index }, "name": actor.name(),
                "source": actor.source.label(), "runtime_identifier": actor.runtime_identifier, "broadcast_index": actor.broadcast_index,
                "object_id": actor.placement().map(|placement| placement.object_id), "unavailable": actor.unavailable,
                "main": actor.runtime.as_ref().and_then(|runtime| runtime.program_counter(Thread::Main)),
                "interrupt": actor.runtime.as_ref().and_then(|runtime| runtime.program_counter(Thread::Interrupt)),
                "locals": actor.runtime.as_ref().map(|runtime| runtime.variables()),
                "attributes": actor.attributes,
                "control": actor.control, "surface": actor.surface,
                "combat_pacing": self.observed.defence_pacing.get(&index),
                "spatial": self.spatial.as_ref().and_then(|spatial| spatial.actor(index).ok()),
                "animation": actor.animation.as_ref().map(|animation| serde_json::json!({
                    "current_group": animation.playback.current_group(),
                    "default_group": animation.playback.default_group(),
                    "command_frame": animation.playback.record_field(cyrus_world::animation::PlaybackField::Frame).ok(),
                    "speed_count": animation.playback.record_field(cyrus_world::animation::PlaybackField::SpeedCount).ok(),
                    "real_frame": animation.playback.record_field(cyrus_world::animation::PlaybackField::RealFrame).ok(),
                    "pending_group": animation.playback.pending_group(),
                    "frame": animation.frame,
                })),
                "weapon": actor.model.weapon.as_ref().map(|weapon| serde_json::json!({
                    "item": weapon.item, "model": weapon.model, "position": weapon.geometry.position,
                    "retained_point": weapon.geometry.retained_point,
                    "retained_angles": weapon.geometry.retained_angles, "endpoints": weapon.endpoints,
                })),
                "tasks": actor.runtime.as_ref().map(|runtime| runtime.active_tasks()),
                "task_slots": actor.runtime.as_ref().map(|runtime| {
                    runtime
                        .task_slots()
                        .into_iter()
                        .map(|(instruction, object_call, blocking, paused, counter)| {
                            serde_json::json!({
                                "instruction": instruction,
                                "object_call": object_call,
                                "blocking": blocking,
                                "paused": paused,
                                "counter": counter,
                            })
                        })
                        .collect::<Vec<_>>()
                }),
                "failure": actor.failure(),
            })).collect::<Vec<_>>()
        })
    }
    /// Bounded identity, health and position diagnostics without VM/task serialization.
    pub fn inspect_summary(&self, offset: usize, limit: usize) -> serde_json::Value {
        serde_json::json!({
            "world": self.world,
            "generation": self.generation,
            "total": self.actors.len(),
            "actors": self.actors.iter().enumerate().skip(offset).take(limit.min(64)).map(|(index, actor)| {
                let position = self.spatial.as_ref().and_then(|spatial| spatial.actor(index).ok()).map(|pose| pose.local.position);
                serde_json::json!({
                    "id": ScriptActorId { generation: self.generation, index },
                    "name": actor.name(),
                    "object_id": actor.placement().map(|placement| placement.object_id),
                    "health": actor.attributes[Attribute::Health],
                    "position": position,
                })
            }).collect::<Vec<_>>()
        })
    }
    /// What a read-only observer such as a mod may know of each actor, in actor order.
    pub fn actor_facts(&self) -> impl Iterator<Item = ActorFact<'_>> + '_ {
        self.actors
            .iter()
            .enumerate()
            .map(|(index, actor)| ActorFact {
                name: actor.name(),
                position: self
                    .spatial
                    .as_ref()
                    .and_then(|spatial| spatial.actor(index).ok())
                    .map(|pose| pose.local.position),
                health: actor.attributes[Attribute::Health],
                hidden: actor.control.as_ref().is_some_and(|control| control.hidden),
            })
    }
    pub fn flags(&self) -> &[i32] {
        &self.flags
    }
    /// Capture ordered global values and latches without running scripts.
    /// The snapshot includes installed definitions for compatibility validation.
    pub fn snapshot_flags(&self) -> super::GlobalFlagsSnapshot {
        self.flag_state.snapshot(&self.flags)
    }

    /// Validate all flag definitions before replacing values and latches together.
    /// No native operations, initialization or effects run during restoration.
    /// World/actor restoration and cross-world retention remain host-owned.
    pub fn restore_flags(&mut self, snapshot: super::GlobalFlagsSnapshot) -> Result<()> {
        self.flag_state
            .restore(&mut self.flags, snapshot)
            .with_context(|| format!("world {} global flag restoration", self.world))
    }

    /// Read the global flag's latch without applying its native set/reset operation.
    pub fn global_flag_is_set(&self, index: usize) -> Result<bool> {
        anyhow::ensure!(
            index < self.flags.len(),
            "world {}: global flag {index} absent",
            self.world
        );
        Ok(self.flag_state.is_set(index))
    }
    /// Assign a raw value and optionally mark the latch, as the console does.
    /// A false `mark_set` preserves the latch; it does not clear it.
    pub fn assign_global_flag(&mut self, index: usize, value: i32, mark_set: bool) -> Result<()> {
        let slot = self
            .flags
            .get_mut(index)
            .with_context(|| format!("world {}: global flag {index} absent", self.world))?;
        *slot = value;
        if mark_set {
            self.flag_state.mark_set(index);
        }
        Ok(())
    }
    /// Retained game main-loop counter, including its saved continuation.
    /// Unlike diagnostic ordinary updates, restoring a world does not restart it.
    pub fn world_loop_frame(&self) -> u32 {
        self.globals.world_loop_frame
    }

    /// Ordinary updates executed by this world since it was created or restored.
    pub fn ordinary_updates(&self) -> u64 {
        self.ordinary_updates
    }
    /// Last ordinary update with an admitted selected-player primary wall contact.
    /// Observation only; absent in a new/restored world and independent of later actors' queries.
    pub fn selected_wall_contact_update(&self) -> Option<u64> {
        self.selected_wall_contacts.back().copied()
    }
    /// Earliest retained wall contact after the caller's arm update. Rejects lost history.
    pub fn first_selected_wall_contact_after(&self, after: u64) -> Result<Option<u64>> {
        anyhow::ensure!(
            self.selected_wall_contacts.len() < 64
                || self
                    .selected_wall_contacts
                    .front()
                    .is_none_or(|first| after >= *first),
            "world {}: requested wall contact history expired",
            self.world
        );
        Ok(self
            .selected_wall_contacts
            .iter()
            .copied()
            .find(|update| *update > after))
    }
    pub fn invoke(
        &mut self,
        actor: ScriptActorId,
        thread: Thread,
        host: &mut dyn Host,
        budget: usize,
    ) -> Result<()> {
        self.resolve(actor)?;
        let actor = self
            .actors
            .get_mut(actor.index)
            .context("script instance absent")?;
        let runtime = actor.runtime.as_mut().with_context(|| {
            actor
                .unavailable
                .clone()
                .unwrap_or_else(|| "program absent".into())
        })?;
        runtime.invoke(thread, host, &mut self.flags, budget)
    }
}

/// Session owner. Default construction establishes fresh-session globals;
/// replacing its current world preserves them rather than starting a new session.
#[derive(Resource)]
pub struct ScriptActors {
    /// Retained terminal loop result; unavailable dispatch is reported without resuming simulation.
    pub world_loop_outcome: Option<WorldLoopOutcome>,
    pub current: Option<ScriptWorld>,
    visited: BTreeMap<u32, ScriptWorld>,
    discard_current_on_release: bool,
    /// Global SOUP flags survive ordinary world replacement. New Game clears this snapshot
    /// before releasing the prior world, matching the session initializer's fresh definitions.
    retained_flags: Option<super::GlobalFlagsSnapshot>,
    /// The selected player's health (`attr_health`) when the last world was released. The original
    /// retains it outside the world, copies it into both player records at world entry and resets
    /// it to 100 at New Game (preservation engine/menu.md).
    retained_health: Option<u8>,
    pub(crate) restored_generation: Option<u64>,
    generation: u64,
    requested: Option<Handle<Scripts>>,
    globals: super::GameplayGlobals,
    pub(super) error: Option<String>,
}

/// Animation commands capture the receiver's own local Q8 position.
/// Unlike script Sound, they do not substitute linked or attached positions.
fn animation_sound_position(
    spatial: Option<&super::spatial::SpatialWorld>,
    index: usize,
) -> Option<[i32; 3]> {
    Some(spatial?.actor(index).ok()?.local.position)
}

fn apply_player_lockout(
    actors: &mut [ScriptActor],
    activation: &mut super::ActivationState,
    player: Option<usize>,
    lockout: u16,
) {
    if let Some(player) = player {
        actors[player].attributes[Attribute::LockPos] = u8::from(lockout == 1);
    }
    if lockout != 1 {
        for actor in actors
            .iter_mut()
            .filter(|actor| actor.runtime_identifier.is_some())
        {
            actor.attributes[Attribute::LockPos] = 0;
        }
        activation.clear_prompt_override();
    }
}

mod game_host;
use game_host::GameHost;

/// A selected-player surface update: previous, returned and stored surfaces at the update,
/// plus the splash effect placement and sound position. Deferred dispatch retains query-time values.
#[derive(Clone, Copy, Debug)]
pub(super) struct SurfaceTransition {
    pub previous: Surface,
    pub returned: Surface,
    pub stored: Surface,
    /// Queued probes capture their position; immediate handlers sample only if they emit a sound.
    pub sound_position: Option<[i32; 3]>,
    pub effect: SurfaceEffectPlacement,
    pub animation: SurfaceAnimationRequest,
}

/// Deferred transitions retain the request selected by the probe's motion and torch state.
#[derive(Clone, Copy, Debug)]
pub(super) enum SurfaceAnimationRequest {
    Immediate,
    Captured(Option<AnimationGroup>),
}

/// Immediate transitions resolve a support height against live actor/camera poses; deferred
/// queries capture the final Q8 effect point, including the camera-relative offset.
#[derive(Clone, Copy, Debug)]
pub(super) enum SurfaceEffectPlacement {
    Immediate { height: Option<i32> },
    Captured { position: Option<[i32; 3]> },
}

/// A signed RAEX attachment word (`grip0`, `grip1`, `scabbard0`, `scabbard1`) of the actor: the
/// installed value the loader copied, unless a script rewrote the word through its property.
pub(super) fn raex_word(
    control: Option<&ActorControlState>,
    metadata: &serde_json::Value,
    field: &str,
) -> Option<i16> {
    let overridden = |control: &ActorControlState| match field {
        "scabbard0" => control.scabbard_override[0],
        "scabbard1" => control.scabbard_override[1],
        "grip0" => control.grip_override[0],
        "grip1" => control.grip_override[1],
        _ => None,
    };
    control.and_then(overridden).or_else(|| {
        metadata["raex"][field]
            .as_i64()
            .and_then(|value| i16::try_from(value).ok())
    })
}

pub(super) fn clear_unprepared(
    prepared: Option<Res<PreparedWorld>>,
    mut actors: ResMut<ScriptActors>,
    mut status: ResMut<super::ScriptStatus>,
) {
    if prepared.is_some() {
        return;
    }
    actors.error = None;
    actors.release_world();
    actors.requested = None;
    *status = super::ScriptStatus::NotRequested;
}

fn select_combat_taunt<'a>(
    actor: &'a ScriptActor,
    trigger: TauntType,
    random: &mut cyrus_game::random::EngineRandom,
) -> Option<&'a CombatTaunt> {
    let mut requested = trigger;
    loop {
        let mut selected = None;
        for taunt in &actor.combat_taunts {
            if taunt.trigger != requested || taunt.label == [0; 4] {
                continue;
            }
            selected = Some(taunt);
            if 4 * random.draw() / 32767 == 1 {
                break;
            }
        }
        if selected.is_some() || requested != TauntType::DEATH {
            return selected;
        }
        requested = TauntType::HURT_BY_OPPONENT;
    }
}

#[cfg(test)]
mod fighting_tests;

#[cfg(test)]
mod selector_tests;

#[cfg(test)]
#[path = "registry/lunge_tests.rs"]
mod lunge_tests;

#[cfg(feature = "original-save-import")]
mod original_presentation;

#[cfg(feature = "original-save-import")]
mod original_family;
#[cfg(feature = "original-save-import")]
mod original_world;

#[cfg(feature = "original-save-import")]
mod original_combat;
#[cfg(feature = "original-save-import")]
mod original_composition;
#[cfg(feature = "original-save-import")]
pub use original_composition::OriginalWorldAllocations;

#[cfg(feature = "original-save-import")]
mod original_session;
#[cfg(feature = "original-save-import")]
pub use original_session::OriginalSessionImport;
