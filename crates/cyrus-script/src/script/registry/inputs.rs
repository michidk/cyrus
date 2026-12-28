//! Borrowed inputs, services and clocks a script update receives from its caller.
use super::*;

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
pub(super) fn menu_input(
    inputs: &ScriptInputs<'_>,
    dialogue: Option<&super::super::DialogueState>,
) -> Option<super::super::menu::MenuInput> {
    let held = inputs.player.player_controller?.held;
    Some(super::super::menu::MenuInput {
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
    pub combat_taunts: Option<&'a dyn super::super::CombatTauntSource>,
    pub dialogue_source: Option<&'a dyn super::super::DialogueSource>,
    /// The camera pose update the location natives run in their first invocation.
    pub camera_update: Option<super::super::camera::CameraUpdateHandle<'a>>,
}

/// Inputs supplied by the owning scheduler; missing values never imply a clock tick.
#[derive(Clone, Copy, Debug, Default)]
pub struct ScriptInputs<'a> {
    pub services: ScriptServices<'a>,
    pub hud: Option<&'a super::super::ScriptHud>,
    /// Caller-established shell context for item operations; absence is unknown.
    pub shell_execution: Option<bool>,
    pub clock: ScriptClock<'a>,
    pub switches: EngineSwitches,
    pub player: PlayerInputs<'a>,
    pub activation: Option<&'a super::super::ActivationInputs>,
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
    pub decision_clock: Option<&'a dyn super::super::replay_clock::DecisionClock>,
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
    pub quick_keys: Option<super::super::QuickKeys>,
    /// Held script keys for `InKey` and `SpacePressed`.
    pub script_keys: Option<super::super::ScriptKeys>,
    pub player_query: Option<super::super::QueryInputs>,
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
