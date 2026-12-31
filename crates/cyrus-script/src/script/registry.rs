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
mod actor;
mod actor_bounce;
mod actor_transforms;
mod advance;
mod ai_progress;
mod animation_binding;
mod attack;
mod attack_input;
mod global_flags;
mod inspection;
mod map_updates;
mod spatial_queries;
pub use actor::*;
mod inputs;
pub use inputs::*;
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
mod update_transients;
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
    WorldSourceIdentity,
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
    /// A created object restored into the ordinary spatial update lists by a full load.
    RestoredCreated(String),
}
impl ScriptActorSource {
    fn is_created(&self) -> bool {
        matches!(self, Self::Created(_) | Self::RestoredCreated(_))
    }

    fn name(&self) -> &str {
        match self {
            Self::Map(placement) => &placement.actor,
            Self::Player => "CYRUS",
            Self::AlternatePlayer => "GREMLIN",
            Self::Camera => "CAMERA",
            Self::Shell(name) | Self::Created(name) | Self::RestoredCreated(name) => name,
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
            Self::RestoredCreated(_) => "restored_created",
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
    transient: update_transients::UpdateTransients,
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
    model_admission: Option<model::AdmissionState>,
    map_updates: super::map_updates::MapUpdates,
    /// Shared surface-query veto; absent until an assigning query establishes it.
    surface_veto: Option<bool>,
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
            self.transient.pending_surface_transitions.clear();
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
