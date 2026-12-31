//! Script actors: the per-actor record, its control state, AI record and action words.
use super::*;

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
/// fields (`node`, `dnode`, `fdnode`) belong to [`super::super::ActorNavigation`].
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
    pub navigation: super::super::ActorNavigation,
    pub point_command: super::super::PointCommandState,
    /// Runtime script flags, separate from installed attribute bytes.
    pub script_control: ScriptControl,
    /// The DEF `ai_type` lifecycle selector.
    pub ai_type: super::super::AiType,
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
    /// The DEF `move_counter` byte: a two-bit counter per [`StepDirection`](super::super::locomotion::StepDirection).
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
    pub last_collide: super::super::CollisionFlags,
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
    pub combat: Option<super::super::CombatControlState>,
}

pub struct ScriptActor {
    /// Allocator-zero class-message read cursor, independent of combat allocation.
    pub(super) message_read: u8,
    /// Allocator-zero broadcast selection, independent of the class-message cursor.
    pub(super) broadcast_index: u8,
    pub source: ScriptActorSource,
    /// Signed low word used by namespace lookup; absent for separate map object paths.
    pub runtime_identifier: Option<i16>,
    pub namespace: Option<String>,
    pub(super) native_hook: Option<Call>,
    pub(super) combat_taunts: Vec<CombatTaunt>,
    pub(super) runtime: Option<Runtime>,
    pub(super) pool_offsets: Option<cyrus_assets::script::ScriptPoolOffsets>,
    /// Created-record cleanup completed; runtime may also be absent during an active call.
    pub(super) created_retired: bool,
    pub(super) unavailable: Option<String>,
    pub(super) attributes: Attributes,
    pub(super) control: Option<ActorControlState>,
    pub(super) surface: Option<cyrus_assets::surface::Surface>,
    pub(super) model: model::ModelState,
    pub(super) collision: Option<ground::OrdinaryCollisionShape>,
    pub(super) player_movement: Option<player::PlayerMovement>,
    pub(super) light: Option<light::LightState>,
    pub(super) flat: Option<flat::FlatState>,
    pub(in crate::script) location_offsets: Vec<[i32; 3]>,
    pub(super) tasks: super::super::tasks::NativeTasks,
    pub(super) native_commands: [super::super::tasks::NativeTaskCommandState; 6],
    /// Stored actor default while no playback allocation is prepared.
    pub(super) unprepared_animation_default: i16,
    pub(super) animation: Option<ScriptAnimation>,
    pub(super) animation_failure: Option<String>,
    pub(super) update_failure: Option<String>,
}
/// What starting a shell script needs from its installed definition: the shared program, its
/// code origin and a copy of the initial local variables.
pub(super) struct ShellTemplate {
    pub(super) program: Arc<cyrus_soup::program::Program>,
    pub(super) code_origin: u32,
    pub(super) locals: Vec<i32>,
    pub(super) namespace: Option<String>,
    pub(super) native_hook: Option<Call>,
    pub(super) combat_taunts: Vec<CombatTaunt>,
    pub(super) location_offsets: Vec<[i32; 3]>,
    /// Installed attribute defaults, as an ordinary actor of this script starts with.
    pub(super) attributes: Attributes,
}

impl ScriptActor {
    pub(in crate::script) fn restored_cell_owner(&self) -> bool {
        matches!(self.source, ScriptActorSource::RestoredCreated(_)) && !self.created_retired
    }

    /// An object created after preparation: attributes from the installed defaults, control state
    /// and surface allocated as for an ordinary actor, the creator recorded by the caller.
    pub(super) fn created(world: u32, index: usize, name: &str, template: &ShellTemplate) -> Self {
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
    pub(super) fn shell(
        world: u32,
        index: usize,
        name: &str,
        template: Option<&ShellTemplate>,
    ) -> Self {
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
    pub(super) fn sync_falling_motion(&mut self) {
        let active = self
            .control
            .as_ref()
            .is_some_and(|control| control.falling_state != JumpMotion::NONE);
        if let Some(animation) = self.animation.as_mut() {
            animation.playback.set_motion_active(active);
        }
    }
    pub(super) fn ordinary_collision_role(&self) -> bool {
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
    pub(in crate::script) fn bound_animation_group(&self) -> Option<Option<AnimationGroup>> {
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
