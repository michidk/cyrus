//! Automatic ordinary map stages share the installed clock and logical actor state.
use super::{
    EngineSwitches, PlayerInputs, ScriptActorId, ScriptActors, ScriptClock, ScriptInputs,
    ScriptStage, ScriptWorld,
};
use crate::clock::{ClockStep, SimulationClock, bios_tick};
use crate::script::JumpMotion;
use crate::script::ScriptControl;
use bevy::ecs::system::SystemParam;
use bevy::prelude::*;
use cyrus_assets::animation::Animations;
use cyrus_assets::script::PlacementType;
use cyrus_soup::Native;
use cyrus_soup::{AnimationGroup, Attribute};
use cyrus_world::{animation::AnimationRequest, sound::SoundCue};

/// Current presentation view in original Q8 coordinates, tied to its world asset.
/// A missing view suspends automatic traversal; explicit inspection remains available.
#[derive(Resource)]
pub struct ScriptView {
    pub source: Handle<Animations>,
    pub position: [i32; 3],
}

/// Automatic world work must precede pose presentation and follow view preparation.
#[derive(SystemSet, Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct OrdinaryUpdates;

/// Model selection/positioning precedes scene submission and ordinary simulation.
#[derive(SystemSet, Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ModelPreparation;

/// Both phases borrow the same synchronous host services; only simulation advances actors.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OrdinaryPhase {
    ModelPresentation,
    Simulation,
}

/// Timing admitted for this host update, removed while ordinary world work is paused.
/// A restored or otherwise changed SimulationClock alone is not a sampled update.
#[derive(Resource)]
pub struct WorldClockSample {
    generation: u64,
    step: ClockStep,
    models_prepared: bool,
    previous_clock: Option<SimulationClock>,
    previous_running: Option<u64>,
}

/// The generation whose last admitted ordinary update sampled active time.
#[derive(Resource, Default)]
pub(crate) struct ClockAdmission {
    running: Option<u64>,
}

impl WorldClockSample {
    /// Current update timing only when it belongs to the supplied logical generation.
    /// Submission is admitted only after this sample's model services complete.
    pub fn presentation_step(&self, generation: u64) -> Option<ClockStep> {
        self.models_prepared
            .then(|| self.step(generation))
            .flatten()
    }

    pub fn step(&self, generation: u64) -> Option<ClockStep> {
        (self.generation == generation).then_some(self.step)
    }
}

/// Timing/services and matching world geometry for one ordinary traversal.
/// Missing geometry cannot admit an actor's collision stages.
pub struct OrdinaryInputs<'a> {
    pub scripts: ScriptInputs<'a>,
    pub scene: Option<&'a crate::player::data::PlayerScene>,
}

/// Admitted world inputs. Both timing values are required, including explicit zeroes.
struct OrdinaryFrame<'a> {
    data: &'a Animations,
    view: [i32; 2],
    inputs: ScriptInputs<'a>,
    scene: Option<&'a crate::player::data::PlayerScene>,
    ticks: u32,
    scale: u32,
}

impl OrdinaryFrame<'_> {
    fn collision_inputs<'a>(&'a self, selected: &'a [ScriptActorId]) -> ScriptInputs<'a> {
        ScriptInputs {
            player_collision: self.scene.map(|scene| super::PlayerCollisionSource {
                scene,
                animations: self.data,
                view: self.view,
                actors: selected,
            }),
            ..self.inputs
        }
    }
}

impl ScriptWorld {
    /// Literal RTX-family labels from installed scripts, including dormant shells.
    /// Asset readiness must not insert ordinary updates between authored lines.
    /// Dynamic operands retain their existing demand-driven lookup path.
    pub fn dialogue_labels(&self) -> Vec<[u8; 4]> {
        self.task_calls
            .values()
            .filter(|call| {
                [
                    Native::Rtx,
                    Native::RTXp,
                    Native::RtxAnim,
                    Native::RTXpAnim,
                    Native::AmbientRtx,
                ]
                .contains(&call.function)
            })
            .filter_map(|call| match call.arguments.first() {
                Some(cyrus_soup::program::Value::Integer { value }) => Some(value.to_le_bytes()),
                _ => None,
            })
            .collect::<std::collections::BTreeSet<_>>()
            .into_iter()
            .collect()
    }

    pub(super) fn prepare_ordinary_models(
        &mut self,
        data: &Animations,
        ticks: u32,
        sounds: &mut dyn FnMut(ScriptActorId, super::super::ScriptSound) -> anyhow::Result<()>,
    ) -> anyhow::Result<()> {
        if self.spatial.is_none() {
            self.prepare_spatial()?;
        }
        if !self.ordinary_prepared {
            self.ordinary_prepared = true;
            for index in 0..self.actors.len() {
                let actor = &self.actors[index];
                if actor.animation.is_some()
                    || actor.failure().is_some()
                    || !actor
                        .placement()
                        .is_some_and(|placement| placement.object_type == PlacementType::MODEL)
                {
                    continue;
                }
                let result = (|| -> anyhow::Result<()> {
                    if data.actor(self.actors[index].name())?["model_load_path"].as_str()
                        == Some("animation_table")
                    {
                        self.initialize_map_animation(self.id(index)?, data, ticks, sounds)?;
                    }
                    Ok(())
                })();
                if let Err(error) = result {
                    self.actors[index].update_failure = Some(format!(
                        "world {} instance {index} actor {} automatic model preparation: {error:#}",
                        self.world,
                        self.actors[index].name()
                    ));
                }
            }
        }
        Ok(())
    }

    /// Execute the supported ordinary map stages in authored traversal order.
    /// The caller runs `refresh_automatic_models` first for this frame's family/group stage
    /// and retained presentation. Simulation does not refresh those captured transforms.
    /// Unsupported movement/combat and native services stop the affected actor,
    /// retaining its diagnostic instead of treating the missing stage as successful.
    pub fn update_ordinary(
        &mut self,
        data: &Animations,
        view: [i32; 2],
        inputs: OrdinaryInputs<'_>,
        random: &mut cyrus_game::random::EngineRandom,
        sounds: &mut dyn FnMut(ScriptActorId, super::super::ScriptSound) -> anyhow::Result<()>,
        budget: usize,
    ) -> anyhow::Result<()> {
        let OrdinaryInputs {
            scripts: inputs,
            scene,
        } = inputs;
        let inputs = ScriptInputs {
            animations: Some(super::AnimationData(data)),
            ..inputs
        };
        data.require_version()?;
        anyhow::ensure!(
            data.world == self.world
                && data.metadata["script_content_id"].as_str() == Some(&self.content_id),
            "world {} ordinary update asset identity mismatch",
            self.world
        );
        let ticks = inputs
            .clock
            .nominal_ticks
            .ok_or_else(|| anyhow::anyhow!("ordinary update requires nominal_ticks"))?;

        let scale = inputs
            .clock
            .frame_scale
            .ok_or_else(|| anyhow::anyhow!("ordinary update requires frame_scale"))?;
        let frame = OrdinaryFrame {
            data,
            view,
            inputs,
            scene,
            ticks,
            scale,
        };
        let selected = self.begin_ordinary_frame(&frame, random, sounds, budget)?;
        self.update_selected_actors(&frame, &selected, random, sounds, budget)?;
        self.finish_ordinary_frame(&frame, &selected, random, sounds, budget)
    }

    fn begin_ordinary_frame(
        &mut self,
        frame: &OrdinaryFrame<'_>,
        random: &mut cyrus_game::random::EngineRandom,
        sounds: &mut dyn FnMut(ScriptActorId, super::super::ScriptSound) -> anyhow::Result<()>,
        budget: usize,
    ) -> anyhow::Result<Vec<ScriptActorId>> {
        let OrdinaryFrame {
            data,
            view,
            inputs,
            ticks,
            scale,
            ..
        } = *frame;
        self.apply_system_switches(&inputs);
        self.ordinary_updates += 1;
        // The original empties the transient-model pool once per world frame before its updates.
        self.transient.display_attachments.clear();
        self.prepare_ordinary_models(data, ticks, sounds)?;
        if self.model_resources_prepared() {
            self.prepare_actor_prelighting()?;
        }
        self.globals.world_loop_frame = self.globals.world_loop_frame.wrapping_add(1);
        super::reassert_player_update_exclusion(&mut self.actors, &self.globals);
        // Build the retained window before servicing ropes, including direct public callers.
        self.ordinary_actors(view)?;
        // The render lists and the rope system run before the shells and the ordinary actors.
        self.update_ropes(
            i32::try_from(scale).unwrap_or(i32::MAX),
            i32::try_from(ticks).unwrap_or(i32::MAX),
            sounds,
        )?;
        self.update_shells(inputs, random, sounds, budget)?;
        let selected = self.ordinary_actors(view)?.to_vec();
        // Created objects (projectiles) read the world's geometry for their flight.
        self.update_created(frame.collision_inputs(&selected), random, sounds, budget)?;
        if self.globals.camera_reset_request
            && self.camera.state.is_some()
            && let Some(service) = inputs.services.camera_update
        {
            self.globals.camera_reset_request = false;
            // The same reset `XResetCamera` runs: record zero reloaded, pose recomputed at the
            // selected player, so the update window follows the player from the next frame.
            let player = self.selected_player_index().ok_or_else(|| {
                anyhow::anyhow!("camera reset request: selected player unavailable")
            })?;
            self.reset_camera_session(player, service)?;
        }

        Ok(selected)
    }

    fn update_selected_actors(
        &mut self,
        frame: &OrdinaryFrame<'_>,
        selected: &[ScriptActorId],
        random: &mut cyrus_game::random::EngineRandom,
        sounds: &mut dyn FnMut(ScriptActorId, super::super::ScriptSound) -> anyhow::Result<()>,
        budget: usize,
    ) -> anyhow::Result<()> {
        let OrdinaryFrame {
            data,
            view,
            inputs,
            scene,
            ticks,
            scale,
        } = *frame;
        for &id in selected {
            if matches!(
                self.actors[id.index].source,
                super::ScriptActorSource::Camera
            ) {
                // The camera actor has no script body: its `cameraController` native hook runs the
                // camera update at its place in the list, ahead of the selected player's update.
                if let Some(service) = inputs.services.camera_update
                    && let Err(error) = self.run_camera_controller(service, inputs)
                {
                    self.actors[id.index].update_failure = Some(format!(
                        "world {} instance {} actor {} ordinary update: {error:#}",
                        self.world,
                        id.index,
                        self.actors[id.index].name()
                    ));
                }
                continue;
            }
            if self.selected_player_index() == Some(id.index) {
                self.globals.clear_player_contacts();
            }
            // Eligibility follows the retained selected-player role, even when
            // this host update has no controller sample. A missing controller
            // suppresses only player movement input; it must not suppress the
            // selected actor's ordinary hook, combat, or script stages.
            let selected_role = self.selected_player_index() == Some(id.index);
            let selected_player = selected_role && inputs.player.player_controller.is_some();
            if inputs.switches.actor_update_skipped.unwrap_or(false)
                && !selected_role
                && self
                    .camera
                    .state
                    .as_ref()
                    .is_none_or(|camera| camera.camera_actor != id)
            {
                continue;
            }
            let actor = &mut self.actors[id.index];
            actor.sync_falling_motion();
            if actor.placement().is_none() && !selected_player {
                continue;
            }
            if actor.failure().is_some() || actor.unavailable().is_some() {
                continue;
            }
            let Some(control) = actor.control.as_mut() else {
                continue;
            };
            // KillMe leaves map actors allocated, but the ordinary loop no longer updates them.
            // Resurrect clears this flag before the next admission.
            if control.killed {
                continue;
            }
            if actor.attributes[Attribute::Slave] != 0
                && if actor.attributes[Attribute::Master] == 0 {
                    self.updates.disable_slaves
                } else {
                    self.updates.disable_master_slaves
                }
            {
                control.object_update_excluded = true;
            }
            if control.object_update_excluded
                || control
                    .script_control
                    .contains(ScriptControl::OBJECT_DISABLED)
            {
                continue;
            }
            self.globals.locomotion_called = 0;
            self.globals.ground_prevalidation_used = false;
            let result = (|| -> anyhow::Result<()> {
                self.advance_torch_burn(id, inputs, ticks, sounds)?;
                if selected_player {
                    if !self.actors[id.index].model.prepared {
                        self.prepare_player_model_resources(id, data)?;
                    }
                    self.begin_player_movement_update(id, ticks)?;
                }
                self.snapshot_spatial(id)?;
                if let Some(animation) = self.actors[id.index].animation.as_mut() {
                    let frame = animation.frame;
                    animation.playback.set_last_frame(frame);
                }
                if !self.actors[id.index]
                    .control
                    .as_ref()
                    .is_some_and(|control| control.living_state.is_actor_bounce())
                {
                    self.actors[id.index].model.support = Default::default();
                }
                self.actors[id.index]
                    .control
                    .as_mut()
                    .expect("admitted ordinary control")
                    .advance_action_transition_counter(ticks);
                self.finish_ledge_climb(id, ticks, sounds)?;
                let control = self.actors[id.index]
                    .control
                    .as_mut()
                    .expect("admitted ordinary control");
                if control.extra_time != 255 {
                    control.extra_time = u32::from(control.extra_time).saturating_sub(ticks) as u8;
                }
                if !self.actors[id.index]
                    .control
                    .as_ref()
                    .is_some_and(|control| control.hidden)
                {
                    self.actors[id.index].maintain_light(ticks, random)?;
                    self.actors[id.index].maintain_flat(ticks);
                }
                // A selected role admitted for a timer/inspection pass has no input-owned
                // movement sample. Keep its ordinary script stages eligible, but do not advance
                // the authored animation state as though a live player update occurred.
                if self.actors[id.index].animation.is_some()
                    && (!selected_role || inputs.player.player_controller.is_some())
                {
                    if !self.select_selected_death_animation_default(id, ticks, sounds)? {
                        let items_ready = inputs
                            .hud
                            .map(super::super::ScriptHud::inventory_ready)
                            .transpose()?
                            .unwrap_or(false);
                        self.select_map_animation_default(id, items_ready, ticks, sounds)?;
                    }
                    if self.updates.animation_system {
                        self.advance_admitted(
                            id,
                            ScriptStage::Animation,
                            inputs,
                            Some(sounds),
                            Some(random),
                            budget,
                        )?;
                    }
                }
                self.transient.rolled_back = false;
                self.refresh_living_bounds(id)?;
                let rollback = self.capture_ordinary_rollback(id, sounds)?;
                {
                    let backward = self.actors[id.index]
                        .control
                        .as_ref()
                        .is_some_and(|control| {
                            let motion = if control.queued_motion != JumpMotion::NONE {
                                control.queued_motion
                            } else {
                                control.falling_state
                            };
                            motion.kind() == JumpMotion::BACKWARD && !control.rope_attached
                        });
                    let backward_query = if backward {
                        scene
                            .map(|scene| {
                                self.prepare_ordinary_collision_query(
                                    id, scene, data, view, selected,
                                )
                            })
                            .transpose()?
                    } else {
                        None
                    };
                    let query = backward_query.as_ref().zip(scene).map(|(prepared, scene)| {
                        super::obstacle::OrdinaryObstacleQuery {
                            scene,
                            animations: data,
                            prepared,
                            vertical_offset: 0,
                            respond: false,
                        }
                    });
                    self.run_pre_script_displacement(id, scale, inputs, query)?;
                }
                let player_timing = crate::clock::ClockStep {
                    frame_scale: scale,
                    nominal_ticks: ticks,
                    fine_ticks: 0,
                };
                // The input update runs every frame, including while a script task owns the player.
                if selected_player && let Some(controller) = inputs.player.player_controller {
                    let settings = &scene
                        .ok_or_else(|| anyhow::anyhow!("player input scene unavailable"))?
                        .settings;
                    let (increment, limit) = if self.player_turn_uses_fight_values(id, inputs)? {
                        let attributes = &self.actors[id.index].attributes;
                        (
                            u32::from(attributes[Attribute::FightTurnAccel]),
                            u32::from(attributes[Attribute::FightTurnSpeed]),
                        )
                    } else {
                        (settings.turn_speed, settings.turn_max_speed)
                    };
                    if let Some(target) = controller.steer {
                        let heading = self.spatial(id)?.local.wrapped_angles()[1];
                        // Modern steering turns at four times the held-key limit.
                        self.globals.turn.steer(
                            heading,
                            target,
                            limit * 4,
                            player_timing.frame_scale,
                        );
                    } else {
                        self.globals.turn.update(
                            [controller.held.left, controller.held.right],
                            increment,
                            limit,
                        );
                    }
                }
                // The selected player on a rope skips the movement and collision stages below.
                let mut on_rope = selected_player
                    && self.control_player_rope(
                        id,
                        data,
                        inputs
                            .player
                            .player_controller
                            .map(|controller| controller.held),
                        i32::try_from(scale).unwrap_or(i32::MAX),
                        ticks,
                        scene.map(|scene| super::rope_host::RopeProbe {
                            scene,
                            view,
                            actors: selected,
                        }),
                        sounds,
                    )?;
                // Animated ground response uses Collide; static models use the fall attributes.
                // A selected player without a controller sample still owns the
                // ordinary script stages, but has no movement or collision query
                // this update. Require scene data whenever collision work is
                // actually admitted (all nonplayers and controller-driven input).
                let collision = if (self.ordinary_collision_admitted(id, data)?
                    || self.actors[id.index].attributes[Attribute::Collide] != 0)
                    && (!selected_player || inputs.player.player_controller.is_some())
                    && !on_rope
                {
                    let scene = scene
                        .ok_or_else(|| anyhow::anyhow!("ordinary collision scene unavailable"))?;
                    Some(self.prepare_ordinary_collision_query(id, scene, data, view, selected)?)
                } else {
                    None
                };
                let inputs = ScriptInputs {
                    locomotion_geometry: collision
                        .as_ref()
                        .zip(scene)
                        .map(|(prepared, scene)| -> anyhow::Result<_> {
                            Ok(super::LocomotionGeometry {
                                ground: super::ground::OrdinaryGroundQuery {
                                    scene,
                                    animations: data,
                                    prepared,
                                    distance: scene.settings.post_collide_height,
                                    sidedness: false,
                                },
                                environment: super::transition::ObstacleEnvironment {
                                    selected_player: self
                                        .selected_player_index()
                                        .map(|index| self.id(index))
                                        .transpose()?,
                                    auto_grab: false,
                                    item_system_ready: inputs
                                        .hud
                                        .map(super::super::ScriptHud::inventory_ready)
                                        .transpose()?
                                        .unwrap_or(false),
                                    shell_execution: inputs.shell_execution.unwrap_or(false),
                                    ticks,
                                },
                            })
                        })
                        .transpose()?,
                    player_collision: scene.map(|scene| super::PlayerCollisionSource {
                        scene,
                        animations: data,
                        view,
                        actors: selected,
                    }),
                    ..inputs
                };
                let player_query =
                    if selected_player && inputs.player.player_controller.is_some() && !on_rope {
                        let scene = scene
                            .ok_or_else(|| anyhow::anyhow!("player collision scene unavailable"))?;
                        Some(super::ground::OrdinaryGroundQuery {
                            scene,
                            animations: data,
                            prepared: collision.as_ref().ok_or_else(|| {
                                anyhow::anyhow!("player collision candidates unavailable")
                            })?,
                            distance: scene.settings.post_collide_height,
                            sidedness: false,
                        })
                    } else {
                        None
                    };
                let mut claimed_facing = None;
                if let Some(query) = player_query {
                    let controlled = self.advance_player_controller(
                        id,
                        query,
                        player_timing,
                        inputs,
                        random,
                        sounds,
                    )?;
                    let requests = std::mem::take(&mut self.player_state.requests);
                    if controlled {
                        self.apply_player_requests(id, requests, ticks, sounds)?;
                        claimed_facing = inputs
                            .player
                            .player_controller
                            .and_then(|input| input.claim)
                            .map(|mut claim| {
                                // Explicit face requests retain their priority over the claim.
                                claim.heading = requests.heading.unwrap_or(claim.heading);
                                claim
                            });
                    }
                } else if !(selected_role && inputs.player.player_controller.is_none()) && !on_rope
                {
                    // A host update without a player-controller sample is a
                    // preparation/timer pass. Do not drive the selected
                    // player's input-owned native hook from that pass; the
                    // production host always supplies the controller for live
                    // player updates, while inspection callers intentionally
                    // omit it.
                    self.advance_admitted(
                        id,
                        ScriptStage::OrdinaryHook,
                        inputs,
                        Some(sounds),
                        Some(random),
                        budget,
                    )?;
                }
                if selected_player && !on_rope {
                    on_rope = self.admit_player_rope(
                        id,
                        data,
                        inputs
                            .player
                            .player_controller
                            .map(|controller| controller.held),
                        ticks,
                        scene.map(|scene| super::rope_host::RopeProbe {
                            scene,
                            view,
                            actors: selected,
                        }),
                        sounds,
                    )?;
                }
                let actor = &self.actors[id.index];
                if self.updates.task_system
                    && !actor
                        .runtime
                        .as_ref()
                        .is_some_and(cyrus_soup::Runtime::has_unpaused_task)
                {
                    let shell = inputs
                        .shell_execution
                        .or_else(|| inputs.activation.map(|input| input.shell_execution))
                        .unwrap_or(false);
                    let transition = if let Some(input) = inputs.activation {
                        input.item_system_ready
                            && !shell
                            && input.actors.get(&input.player.index).is_some_and(|player| {
                                let animation = self
                                    .actors
                                    .get(input.player.index)
                                    .and_then(super::ScriptActor::bound_animation_group)
                                    .map(|group| super::super::ActivationAnimation { group })
                                    .or(player.animation);
                                let (_, drawing, sheathing) =
                                    super::super::activation::weapon_predicates(
                                        player.state,
                                        animation,
                                        player.weapon_assigned,
                                        player.weapon_drawn,
                                        0,
                                        input.item_system_ready,
                                        shell,
                                    );
                                drawing || sheathing
                            })
                    } else if !shell
                        && inputs
                            .hud
                            .map(super::super::ScriptHud::inventory_ready)
                            .transpose()?
                            .unwrap_or(false)
                    {
                        self.selected_player_index()
                            .map(|index| &self.actors[index])
                            .and_then(|actor| {
                                actor.control.as_ref().map(|control| (actor, control))
                            })
                            .is_some_and(|(actor, control)| {
                                let (_, drawing, sheathing) =
                                    super::super::activation::weapon_predicates(
                                        control.living_state,
                                        actor.bound_animation_group().map(|group| {
                                            super::super::ActivationAnimation { group }
                                        }),
                                        control.combat_death_default.is_some(),
                                        control.weapon_drawn,
                                        actor.attributes[Attribute::HoldingWeapon],
                                        true,
                                        shell,
                                    );
                                drawing || sheathing
                            })
                    } else {
                        false
                    };
                    self.maintain_map_combat(id, ticks, transition, inputs, Some(random), sounds)?;
                }
                self.advance_admitted(
                    id,
                    ScriptStage::OrdinaryMain,
                    inputs,
                    Some(sounds),
                    Some(random),
                    budget,
                )?;
                if let Some(query) = player_query {
                    self.advance_player_walking(id, query, player_timing, true, sounds)?;
                    self.flush_surface_transitions(
                        id,
                        player_timing.nominal_ticks,
                        random,
                        sounds,
                    )?;
                }
                // Forward running, backward walking, sidesteps, armed circling and slide groups retain animation-owned
                // movement: after release, and after the slope response clears the sliding byte
                // while a slide group is still playing (preservation PR #310, player.md "Slide-group
                // movement"). The called flags prevent a second step
                // after controller movement. Backward walking also bridges alignment
                // arrival thresholds (preservation engine/SOUP.md, "Movement continuation").
                let player_continuation = selected_role
                    && self.actors[id.index]
                        .animation
                        .as_ref()
                        .and_then(|animation| animation.playback.current_group())
                        .is_some_and(|group| {
                            matches!(
                                group,
                                AnimationGroup::RUN
                                    | AnimationGroup::WALK_BACKWARD
                                    | AnimationGroup::WALK_BACKWARD_TORCH
                                    | AnimationGroup::STEP_LEFT
                                    | AnimationGroup::STEP_LEFT_TORCH
                                    | AnimationGroup::STEP_RIGHT
                                    | AnimationGroup::STEP_RIGHT_TORCH
                                    | AnimationGroup::FIGHT_CIRCLE_LEFT
                                    | AnimationGroup::FIGHT_CIRCLE_RIGHT
                                    | AnimationGroup::SLIDE
                                    | AnimationGroup::SLIDE_FORWARD_TORCH
                                    | AnimationGroup::SLIDE_BACKWARD
                                    | AnimationGroup::SLIDE_BACKWARD_TORCH
                            )
                        });
                if !selected_role || player_continuation {
                    // The walk continues in its movement group when this update requested no movement.
                    let query = inputs.locomotion_geometry.map(|geometry| {
                        super::obstacle::OrdinaryObstacleQuery {
                            scene: geometry.ground.scene,
                            animations: geometry.ground.animations,
                            prepared: geometry.ground.prepared,
                            vertical_offset: 0,
                            respond: false,
                        }
                    });
                    self.continue_ordinary_motion(id, inputs, query, sounds)?;
                }
                if (self.ordinary_collision_admitted(id, data)?
                    || self.actors[id.index].attributes[Attribute::Collide] != 0)
                    && !on_rope
                {
                    let scene = anyhow::Context::context(
                        scene,
                        "ordinary late collision scene unavailable",
                    )?;
                    // A script that enabled collision this update gets its candidates now.
                    let late_collision;
                    let collision = match collision.as_ref() {
                        Some(collision) => collision,
                        None => {
                            late_collision = self.prepare_ordinary_collision_query(
                                id, scene, data, view, selected,
                            )?;
                            &late_collision
                        }
                    };
                    anyhow::Context::context(
                        self.resolve_ordinary_late_collision(
                            id,
                            super::ground::OrdinaryGroundQuery {
                                scene,
                                animations: data,
                                prepared: collision,
                                distance: scene.settings.post_collide_height,
                                sidedness: false,
                            },
                            super::late::OrdinaryLateInputs {
                                script: inputs,
                                ticks,
                                fine_ticks: inputs.clock.fine_ticks,
                                step_fps: inputs.clock.step_fps,
                                weapon: inputs
                                    .hud
                                    .zip(inputs.shell_execution)
                                    .zip(self.selected_player_index())
                                    .map(|((hud, shell_execution), index)| {
                                        Ok::<_, anyhow::Error>(super::weapon::WeaponInputs {
                                            selected_player: self.id(index)?,
                                            item_system_ready: hud.inventory_ready()?,
                                            shell_execution,
                                        })
                                    })
                                    .transpose()?,
                            },
                            &rollback,
                            super::recovery::OrdinaryStableRecoveryInputs {
                                scene,
                                animations: data,
                                view,
                                actors: selected,
                                random,
                            },
                            sounds,
                        ),
                        "ordinary late collision response",
                    )?;
                    // An armed or combat-stance nonplayer steers away from walls after its
                    // collision passes.
                    if !selected_player {
                        let actor = &self.actors[id.index];
                        let control = actor.control.as_ref().expect("admitted control");
                        let armed = super::super::activation::weapon_predicates(
                            control.living_state,
                            actor.animation.as_ref().map(|animation| {
                                super::super::ActivationAnimation {
                                    group: animation.playback.current_group(),
                                }
                            }),
                            control.combat.is_some(),
                            control.weapon_drawn,
                            actor.attributes[Attribute::HoldingWeapon],
                            inputs
                                .hud
                                .map(super::super::ScriptHud::inventory_ready)
                                .transpose()?
                                .unwrap_or(false),
                            inputs.shell_execution.unwrap_or(false),
                        )
                        .0;
                        let stance = control
                            .combat
                            .as_ref()
                            .is_some_and(super::avoid::in_combat_stance);
                        if armed || stance {
                            self.avoid_walls(
                                id,
                                super::ground::OrdinaryGroundQuery {
                                    scene,
                                    animations: data,
                                    prepared: collision,
                                    distance: scene.settings.post_collide_height,
                                    sidedness: false,
                                },
                                ticks,
                                scale,
                            )?;
                        }
                    }
                }
                super::super::locomotion::finish_step_counters(
                    &mut self.actors[id.index]
                        .control
                        .as_mut()
                        .expect("admitted control")
                        .move_counter,
                    self.globals.locomotion_called,
                );
                // The selected player's carried destination is admitted against geometry.
                if !on_rope {
                    self.follow_ordinary_support(
                        id,
                        selected_role.then_some(id),
                        scene.map(|scene| super::follow::FollowAdmission {
                            scene,
                            animations: data,
                            view,
                            actors: selected,
                        }),
                    )?;
                }
                if let Some(claim) = claimed_facing {
                    self.restore_claimed_facing(id, claim)?;
                }
                self.restore_axis_locks(id)?;
                self.retain_ordinary_water_position(id)?;
                if selected_player {
                    self.finish_player_movement_update(id)?;
                }
                Ok(())
            })();
            // The first failure is the cause; later frames of a failed actor only repeat it.
            if let Err(error) = result
                && self.actors[id.index].update_failure.is_none()
            {
                self.actors[id.index].update_failure = Some(format!(
                    "world {} instance {} actor {} ordinary update: {error:#}",
                    self.world,
                    id.index,
                    self.actors[id.index].name()
                ));
            }
        }

        Ok(())
    }

    fn finish_ordinary_frame(
        &mut self,
        frame: &OrdinaryFrame<'_>,
        selected: &[ScriptActorId],
        random: &mut cyrus_game::random::EngineRandom,
        sounds: &mut dyn FnMut(ScriptActorId, super::super::ScriptSound) -> anyhow::Result<()>,
        budget: usize,
    ) -> anyhow::Result<()> {
        let OrdinaryFrame {
            view,
            inputs,
            ticks,
            ..
        } = *frame;
        for &id in selected {
            if self.actors[id.index].failure().is_none() {
                self.run_held_torch(id, inputs, ticks, sounds);
            }
        }
        // Separate records gather no collision candidates of their own, but their natives (for
        // example `PlayerInSight`) read the world's geometry and the latest gather.
        self.update_separate(
            view,
            frame.collision_inputs(selected),
            random,
            sounds,
            budget,
        )?;
        // The item-use latch clears after the actors ran and before the key handler, so a key
        // press arms it for the next iteration's scripts.
        self.globals.end_item_use_attempt();
        self.run_quick_keys(inputs, random, sounds)?;
        self.advance_environment_effects(ticks);
        self.advance_light_effects(ticks, random)?;
        Ok(())
    }
}

/// A replay driver's request to pause ordinary world work between scheduled boundaries.
///
/// While `true`, no clock sample is admitted, so no ordinary update, random draw or AI
/// decision runs; the clock and its running state are untouched, so work resumes exactly
/// where it stopped. Absent in normal play.
#[derive(Resource, Default, Clone, Copy, Debug)]
pub struct ReplayHold(pub bool);

/// An exact counterpart Q8 clock scale bound to the next ordinary invocation.
/// Retained across preparation retries; a completed update invalidates its binding.
#[derive(Resource, Clone, Debug)]
pub struct ReplayFrameScale {
    pub generation: u64,
    pub previous_update: u64,
    pub frame_scale: u32,
    /// Counterpart BIOS-sample delta, independent of the Q8 movement scale.
    pub elapsed_bios_ticks: Option<u32>,
    /// Optional independently observed calculation/decision refresh timeline.
    pub clock_timeline: Option<super::super::replay_clock::RecordedClockTimeline>,
}

pub(crate) fn sample_clock(
    time: Res<Time<Real>>,
    mut actors: ResMut<ScriptActors>,
    clock: Option<ResMut<SimulationClock>>,
    prepared: OrdinaryAssets,
    mut admission: ResMut<ClockAdmission>,
    (hold, recorded): (Option<Res<ReplayHold>>, Option<Res<ReplayFrameScale>>),
    mut commands: Commands,
) {
    if hold.as_deref().is_some_and(|hold| hold.0) {
        commands.remove_resource::<WorldClockSample>();
        return;
    }
    let mut ready = !prepared
        .logbook
        .as_ref()
        .is_some_and(|screen| screen.suspended())
        && prepared
            .state
            .as_ref()
            .is_some_and(|state| *state.get() == cyrus_game::AppState::InGame)
        && !prepared
            .console
            .as_ref()
            .is_some_and(|console| console.open)
        // Model loading is not a simulation invocation. Advancing the clock while
        // run_ordinary cannot enter makes animation ticks depend on asset load time.
        && actors.current.as_ref().is_some_and(|world| {
            world.model_resources_prepared() && world.model_admission.is_some()
        })
        && actors.error.is_none()
        && actors.world_loop_outcome.is_none()
        && prepared
            .view
            .as_ref()
            .zip(prepared.request.as_ref())
            .is_some_and(|(view, request)| view.source == request.0);
    if ready {
        match prepared.prepare_environment_effects(actors.current.as_mut().expect("ready world")) {
            Ok(prepared) => ready = prepared,
            Err(error) => {
                actors.report_runtime_error(format!(
                    "automatic environmental effect preparation: {error:#}"
                ));
                ready = false;
            }
        }
    }
    commands.remove_resource::<WorldClockSample>();
    if let Some(mut clock) = clock {
        // A replay's BIOS tick follows simulated time: the host's absolute tick carries the load
        // time, which changes where tick boundaries fall against the updates.
        let measured_delta = recorded.as_ref().and_then(|frame| frame.elapsed_bios_ticks);
        let tick = if let Some(timeline) = recorded
            .as_ref()
            .and_then(|frame| frame.clock_timeline.as_ref())
        {
            timeline.stored_sample
        } else if let Some(elapsed) = measured_delta {
            clock.bios_sample().wrapping_add(elapsed)
        } else if hold.is_some() {
            clock.simulated_bios_tick()
        } else {
            bios_tick(time.elapsed())
        };
        if ready {
            let generation = actors.current.as_ref().expect("ready world").generation();
            let previous_clock = clock.clone();
            let elapsed = if admission.running == Some(generation) {
                time.delta()
            } else {
                if measured_delta.is_none() {
                    clock.rebase(tick);
                }
                std::time::Duration::ZERO
            };
            if let Some(recorded) = recorded.as_deref() {
                let world = actors.current.as_ref().expect("ready world");
                let result = (|| -> anyhow::Result<()> {
                    anyhow::ensure!(
                        hold.is_some()
                            && recorded.generation == generation
                            && recorded.previous_update == world.ordinary_updates(),
                        "recorded frame scale does not bind this replay world/update"
                    );
                    if recorded.clock_timeline.is_some() {
                        clock.advance_recorded_measurement(
                            tick,
                            measured_delta.ok_or_else(|| {
                                anyhow::anyhow!(
                                    "recorded timeline requires effective BIOS interval"
                                )
                            })?,
                            recorded.frame_scale,
                        )?;
                    } else {
                        clock.advance_recorded(tick, recorded.frame_scale)?;
                    }
                    Ok(())
                })();
                if let Err(error) = result {
                    *clock = previous_clock;
                    actors.report_runtime_error(format!("recorded clock: {error:#}"));
                    return;
                }
            } else {
                clock.advance_elapsed(tick, elapsed);
            }
            commands.insert_resource(WorldClockSample {
                generation: actors.current.as_ref().expect("ready world").generation(),
                step: clock.step(),
                models_prepared: false,
                previous_clock: Some(previous_clock),
                previous_running: admission.running,
            });
        }
    }
    admission.running = ready.then(|| actors.current.as_ref().expect("ready world").generation());
}

/// Commit time only when the host admitted model presentation. Audio/font/clip loading can
/// still refuse that phase after geometry is ready; those frames are loading, not gameplay.
pub(crate) fn finish_clock_sample(
    clock: Option<ResMut<SimulationClock>>,
    sample: Option<ResMut<WorldClockSample>>,
    mut admission: ResMut<ClockAdmission>,
    mut actors: ResMut<ScriptActors>,
) {
    let (Some(mut clock), Some(mut sample)) = (clock, sample) else {
        return;
    };
    if sample.models_prepared {
        sample.previous_clock = None;
        if let Some(world) = actors.current.as_mut() {
            world
                .globals
                .advance_player_idle_clock(clock.measurement_intervals());
        }
    } else if let Some(previous) = sample.previous_clock.take() {
        *clock = previous;
        admission.running = sample.previous_running;
    }
}

#[derive(SystemParam)]
pub(crate) struct OrdinaryAssets<'w> {
    view: Option<Res<'w, ScriptView>>,
    prepared_world: Option<Res<'w, cyrus_world::lifecycle::PreparedWorld>>,
    server: Option<Res<'w, AssetServer>>,
    environments: Option<Res<'w, Assets<cyrus_assets::environment::Environment>>>,
    request: Option<Res<'w, AnimationRequest>>,
    assets: Res<'w, Assets<Animations>>,
    scripts: Option<Res<'w, Assets<cyrus_assets::script::Scripts>>>,
    scene_request: Option<Res<'w, crate::player::data::PlayerSceneRequest>>,
    scenes: Option<Res<'w, Assets<crate::player::data::PlayerScene>>>,
    sample: Option<ResMut<'w, WorldClockSample>>,
    hold: Option<Res<'w, ReplayHold>>,
    cheats: Option<Res<'w, cyrus_game::cheats::Cheats>>,
    console: Option<Res<'w, cyrus_console::Console>>,
    logbook: Option<Res<'w, crate::logbook::LogbookScreen>>,
    state: Option<Res<'w, State<cyrus_game::AppState>>>,
}

impl OrdinaryAssets<'_> {
    fn prepare_environment_effects(&self, world: &mut ScriptWorld) -> anyhow::Result<bool> {
        let Some(prepared) = self.prepared_world.as_ref() else {
            // Explicit callers without a prepared host world supply their own services.
            return Ok(true);
        };
        if prepared
            .world
            .is_some_and(|identity| identity != world.world)
            || self
                .request
                .as_ref()
                .is_none_or(|request| request.0 != prepared.animations)
        {
            return Ok(false);
        }
        let Some(animations) = self.assets.get(&prepared.animations) else {
            return Ok(false);
        };
        if animations.world != world.world
            || animations.metadata["script_content_id"].as_str() != Some(world.content_id.as_str())
        {
            return Ok(false);
        }
        if world.environmental_effects().is_some() {
            return Ok(true);
        }
        let Some(environment) = self
            .server
            .as_ref()
            .and_then(|server| {
                server.get_handle::<cyrus_assets::environment::Environment>(
                    prepared.environment_path.clone(),
                )
            })
            .and_then(|handle| {
                self.environments
                    .as_ref()
                    .and_then(|assets| assets.get(&handle))
            })
        else {
            return Ok(false);
        };
        let source = environment.effects.as_ref().ok_or_else(|| {
            anyhow::anyhow!(
                "world {} environment {}: environmental effect source absent",
                world.world,
                prepared.environment_path
            )
        })?;
        world.prepare_environment_effects(source)?;
        Ok(true)
    }
}

/// Optional host execution adapter. The game retains ordinary stage ownership;
/// the host lends synchronous services for the duration of this invocation.
#[derive(Resource)]
pub struct OrdinarySoundExecutor(pub fn(&mut World, OrdinaryPhase));

/// Scheduler inputs borrowed for one ordinary invocation. Presentation hosts may
/// lend an audio driver without retaining game state or introducing another VM.
#[derive(SystemParam)]
pub struct OrdinaryContext<'w, 's> {
    prepared: OrdinaryAssets<'w>,
    hud: Option<Res<'w, super::super::ScriptHud>>,
    entry: Option<Res<'w, crate::player::placement::MarkerEntry>>,
    input: Option<Res<'w, crate::player::input::PlayerInput>>,
    look: Option<ResMut<'w, crate::player::input::ModernLook>>,
    claimed: Option<Res<'w, crate::player::input::LocomotionClaimed>>,
    player_requests: Option<ResMut<'w, crate::player::input::PlayerRequests>>,
    probes: Option<Res<'w, crate::player::input::CollisionProbes>>,
    quick: Option<Res<'w, super::super::QuickKeys>>,
    script_keys: Option<Res<'w, super::super::ScriptKeys>>,
    toggles: Option<Res<'w, crate::player::input::PlayerToggles>>,
    // Present only in hosts that run the selected player's controller.
    fidelity: Option<Res<'w, cyrus_game::fidelity::Fidelity>>,
    explicit: Option<Res<'w, crate::player::runtime::PlayerRuntime>>,
    actors: ResMut<'w, ScriptActors>,
    clock: Option<ResMut<'w, SimulationClock>>,
    recorded: Option<Res<'w, ReplayFrameScale>>,
    random: ResMut<'w, cyrus_game::random::EngineRandom>,
    camera_drive: Option<Res<'w, super::CameraDrive>>,
    camera_frame: Option<ResMut<'w, super::CameraFrameState>>,
    bindings: Query<'w, 's, (Entity, &'static super::super::ScriptBinding)>,
    /// Animation sounds whose actor has no scene node yet, in emission order.
    deferred_sounds: Option<ResMut<'w, DeferredSounds>>,
    /// Used when no shared queue resource is installed.
    deferred_fallback: Local<'s, DeferredSounds>,
    players:
        Query<'w, 's, &'static crate::player::placement::PlayerPose, With<crate::player::Player>>,
}

impl OrdinaryContext<'_, '_> {
    // A held fresh world still needs its entry-only checkpoint for session capture.
    // No sampled body, clock advancement or automatic model traversal is admitted here.
    fn prepare_held_entry(
        &mut self,
        emit: &mut dyn FnMut(SoundCue) -> anyhow::Result<()>,
    ) -> anyhow::Result<()> {
        if !self.prepared.hold.as_deref().is_some_and(|hold| hold.0)
            || !self.is_running()
            || self.hud.as_ref().is_some_and(|hud| !hud.ready())
            || self.actors.current_is_restored()
            || self.has_pending_revisit()
        {
            return Ok(());
        }
        let (Some(request), Some(view)) =
            (self.prepared.request.as_ref(), self.prepared.view.as_ref())
        else {
            return Ok(());
        };
        if view.source != request.0 {
            return Ok(());
        }
        let Some(data) = self.prepared.assets.get(&request.0) else {
            return Ok(());
        };
        let world = self.actors.current.as_mut().expect("running world");
        if world.ordinary_updates() != 0
            || world.actor_prelighting.is_some()
            || !world.model_resources_prepared()
            || world.model_admission.is_none()
            || (world.selected_player_index().is_some() && self.players.single().is_err())
        {
            return Ok(());
        }
        if !self.prepared.prepare_environment_effects(world)? {
            return Ok(());
        }
        initialize_entry(
            world,
            data,
            0,
            self.players.single().ok(),
            self.prepared
                .scene_request
                .as_ref()
                .zip(self.prepared.scenes.as_ref())
                .and_then(|(request, scenes)| scenes.get(&request.0)),
            self.entry.as_deref().copied(),
            &mut |actor, sound| {
                send_actor_sound(
                    actor,
                    sound,
                    &request.0,
                    &self.bindings,
                    self.deferred_sounds
                        .as_deref_mut()
                        .unwrap_or(&mut self.deferred_fallback),
                    emit,
                )
            },
        )?;
        world.prepare_actor_prelighting()
    }

    /// Whether this entry requires retained-world restoration before traversal.
    pub fn has_pending_revisit(&self) -> bool {
        self.actors.has_pending_revisit()
    }

    /// Initialize the entry roles before the host clears services and restores
    /// retained records. Pending asset/clock preparation runs no entry effects.
    pub fn prepare_revisit_entry(
        &mut self,
        emit: &mut dyn FnMut(SoundCue) -> anyhow::Result<()>,
    ) -> anyhow::Result<bool> {
        if !self.has_pending_revisit() || !self.is_running() {
            return Ok(false);
        }
        let (Some(request), Some(clock), Some(sample)) = (
            self.prepared.request.as_ref(),
            self.clock.as_ref(),
            self.prepared.sample.as_ref(),
        ) else {
            return Ok(false);
        };
        let Some(data) = self.prepared.assets.get(&request.0) else {
            return Ok(false);
        };
        let world = self.actors.current.as_mut().expect("running world");
        if sample.generation != world.generation()
            || !world.model_resources_prepared()
            || world.model_admission.is_none()
            || (world.selected_player_index().is_some() && self.players.single().is_err())
        {
            return Ok(false);
        }
        if !self.prepared.prepare_environment_effects(world)? {
            return Ok(false);
        }
        initialize_entry(
            world,
            data,
            clock.step().nominal_ticks,
            self.players.single().ok(),
            self.prepared
                .scene_request
                .as_ref()
                .zip(self.prepared.scenes.as_ref())
                .and_then(|(request, scenes)| scenes.get(&request.0)),
            self.entry.as_deref().copied(),
            &mut |actor, sound| {
                send_actor_sound(
                    actor,
                    sound,
                    &request.0,
                    &self.bindings,
                    self.deferred_sounds
                        .as_deref_mut()
                        .unwrap_or(&mut self.deferred_fallback),
                    emit,
                )
            },
        )?;
        Ok(true)
    }

    /// Reconstruct retained actors with fresh identities and clear shared services
    /// before adopting them. The host must first complete `prepare_revisit_entry`.
    pub fn restore_visited(
        &mut self,
        cleanup: &mut dyn FnMut(
            super::super::SoundResetStage,
            &mut super::super::GameplayGlobals,
        ) -> anyhow::Result<()>,
    ) -> anyhow::Result<()> {
        let request = self
            .prepared
            .request
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("revisit animation request absent"))?;
        let data = self
            .prepared
            .assets
            .get(&request.0)
            .ok_or_else(|| anyhow::anyhow!("revisit animations unavailable"))?;
        let scripts = self
            .actors
            .requested
            .as_ref()
            .zip(self.prepared.scripts.as_ref())
            .and_then(|(handle, scripts)| scripts.get(handle))
            .ok_or_else(|| anyhow::anyhow!("revisit scripts unavailable"))?;
        let scene = self
            .prepared
            .scene_request
            .as_ref()
            .zip(self.prepared.scenes.as_ref())
            .and_then(|(request, scenes)| scenes.get(&request.0))
            .ok_or_else(|| anyhow::anyhow!("revisit player/collision source unavailable"))?;
        self.actors.restore_visited(
            &super::WorldSnapshotSources {
                identity_memo: None,
                effects: self
                    .prepared
                    .prepared_world
                    .as_ref()
                    .zip(self.prepared.server.as_ref())
                    .and_then(|(prepared, server)| {
                        server.get_handle::<cyrus_assets::environment::Environment>(
                            prepared.environment_path.clone(),
                        )
                    })
                    .and_then(|handle| {
                        self.prepared
                            .environments
                            .as_ref()
                            .and_then(|assets| assets.get(&handle))
                    })
                    .and_then(|environment| environment.effects.as_ref()),
                scripts,
                animations: data,
                collision: &scene.collision,
                player: Some(scene),
            },
            cleanup,
        )?;
        Ok(())
    }

    /// Whether automatic world execution may request host services this update.
    pub fn is_running(&self) -> bool {
        !self
            .prepared
            .logbook
            .as_ref()
            .is_some_and(|screen| screen.suspended())
            && self
                .prepared
                .state
                .as_ref()
                .is_some_and(|state| *state.get() == cyrus_game::AppState::InGame)
            && !self
                .prepared
                .console
                .as_ref()
                .is_some_and(|console| console.open)
            && self.actors.error.is_none()
            && self.actors.world_loop_outcome.is_none()
            && self.actors.current.is_some()
    }

    /// Lend the admitted world and sampled nominal ticks to its service stages.
    /// The same asset/model/clock gates as ordinary traversal apply. No host work
    /// runs while the console is open or world preparation remains incomplete.
    pub fn with_world_services<R>(
        &mut self,
        update: impl FnOnce(&mut ScriptWorld, u32) -> R,
    ) -> Option<R> {
        if !self.is_running() {
            return None;
        }
        let view = self.prepared.view.as_ref()?;
        let request = self.prepared.request.as_ref()?;
        if view.source != request.0 || self.prepared.assets.get(&request.0).is_none() {
            return None;
        }
        let world = self.actors.current.as_mut()?;
        if self
            .prepared
            .sample
            .as_ref()
            .is_none_or(|sample| sample.generation != world.generation())
            || !world.model_resources_prepared()
            || world.model_admission.is_none()
        {
            return None;
        }
        Some(update(world, self.clock.as_ref()?.step().nominal_ticks))
    }

    /// A simulation invocation cannot bypass this update's completed model phase.
    pub fn models_prepared(&self) -> bool {
        self.generation().is_some_and(|generation| {
            self.prepared
                .sample
                .as_ref()
                .and_then(|sample| sample.presentation_step(generation))
                .is_some()
        })
    }

    /// Retain a contextual host failure and stop automatic world updates.
    pub fn report_error(&mut self, error: String) {
        self.actors.report_runtime_error(error);
    }

    /// Nonzero authored taunt labels needed before synchronous ordinary calls run.
    /// Preparation must not consume random draws or mutate actor/cache ownership.
    pub fn combat_taunt_labels(&self) -> Vec<[u8; 4]> {
        self.actors
            .current
            .as_ref()
            .into_iter()
            .flat_map(|world| world.actors.iter())
            .filter(|actor| actor.control.is_some())
            .flat_map(|actor| &actor.combat_taunts)
            .filter(|taunt| taunt.label != [0; 4])
            .map(|taunt| taunt.label)
            .collect::<std::collections::BTreeSet<_>>()
            .into_iter()
            .collect()
    }

    /// Authored literal dialogue labels to prepare before ordinary simulation.
    /// This does not resolve dynamic operands or change task/cache/sample state.
    pub fn dialogue_labels(&self) -> Vec<[u8; 4]> {
        self.actors
            .current
            .as_ref()
            .map(ScriptWorld::dialogue_labels)
            .unwrap_or_default()
    }

    /// Current logical world identity, used to reject expired audio ownership.
    pub fn generation(&self) -> Option<u64> {
        self.actors.current.as_ref().map(ScriptWorld::generation)
    }
}

pub(crate) fn prepare_models(world: &mut World) {
    // Host sound maintenance needs a sampled body and may decline held updates.
    // Entry-only preparation must precede that host gate for baseline capture.
    if let Err(error) = world.run_system_cached(prepare_held_models) {
        world
            .resource_mut::<ScriptActors>()
            .report_runtime_error(format!("held world entry scheduler: {error}"));
        return;
    }
    execute_phase(world, OrdinaryPhase::ModelPresentation);
}

fn prepare_held_models(
    mut context: OrdinaryContext,
    mut sounds: Option<ResMut<Messages<SoundCue>>>,
) {
    if let Err(error) = context.prepare_held_entry(&mut |cue| {
        sounds
            .as_mut()
            .ok_or_else(|| anyhow::anyhow!("held entry sound consumer unavailable"))?
            .write(cue);
        Ok(())
    }) {
        context
            .actors
            .report_runtime_error(format!("held world entry preparation: {error:#}"));
    }
}

pub(crate) fn step(world: &mut World) {
    execute_phase(world, OrdinaryPhase::Simulation);
}

fn execute_phase(world: &mut World, phase: OrdinaryPhase) {
    if let Some(executor) = world.get_resource::<OrdinarySoundExecutor>() {
        let execute = executor.0;
        execute(world, phase);
    } else if let Err(error) = world.run_system_cached_with(queued_step, phase) {
        world
            .resource_mut::<ScriptActors>()
            .report_runtime_error(format!("ordinary scheduler: {error}"));
    }
}

fn queued_step(
    In(phase): In<OrdinaryPhase>,
    context: OrdinaryContext,
    mut sounds: Option<ResMut<Messages<SoundCue>>>,
) {
    run_ordinary(context, phase, None, None, None, None, &mut |cue| {
        let sounds = sounds
            .as_mut()
            .ok_or_else(|| anyhow::anyhow!("ordinary sound consumer unavailable"))?;
        sounds.write(cue);
        Ok(())
    });
}

/// Animation sounds an actor emitted before its scene node was bound, in emission order. The
/// original plays them at the actor's position at once; here they wait for the node, which the
/// scene binds a few frames after the world's first update.
type DeferredSounds = super::super::sound_dispatch::AnimationSoundQueue;

#[cfg(test)]
const DEFERRED_SOUND_LIMIT: usize = 64;

/// The scene node an actor's animation sounds belong to: none before the scene binds it.
fn animation_node(
    actor: ScriptActorId,
    source: &Handle<Animations>,
    bindings: &Query<(Entity, &super::super::ScriptBinding)>,
) -> anyhow::Result<Option<Entity>> {
    let mut nodes = bindings
        .iter()
        .filter(|(_, binding)| binding.actor == actor && binding.source == *source);
    let Some((entity, _)) = nodes.next() else {
        return Ok(None);
    };
    anyhow::ensure!(
        nodes.next().is_none(),
        "animation sound scene binding ambiguous"
    );
    Ok(Some(entity))
}

/// Emit every deferred sound whose actor has been bound since, keeping each actor's order and
/// dropping sounds of an expired world.
fn release_deferred_sounds(
    deferred: &mut DeferredSounds,
    generation: u64,
    source: &Handle<Animations>,
    bindings: &Query<(Entity, &super::super::ScriptBinding)>,
    emit: &mut dyn FnMut(SoundCue) -> anyhow::Result<()>,
) -> anyhow::Result<()> {
    deferred.release(
        generation,
        &mut |actor| animation_node(actor, source, bindings),
        emit,
    )
}

fn send_actor_sound(
    actor: ScriptActorId,
    sound: super::super::ScriptSound,
    source: &Handle<Animations>,
    bindings: &Query<(Entity, &super::super::ScriptBinding)>,
    deferred: &mut DeferredSounds,
    emit: &mut dyn FnMut(SoundCue) -> anyhow::Result<()>,
) -> anyhow::Result<()> {
    let node = if matches!(sound, super::super::ScriptSound::Animation { .. }) {
        animation_node(actor, source, bindings)?
    } else {
        None
    };
    deferred.send(actor, sound, node, emit)
}

/// The entry position, settled against the live actor models when the host's static pass could
/// not decide (water terrain with a deck among the actors); otherwise the host's position.
fn settled_entry_position(
    world: &ScriptWorld,
    scene: Option<&crate::player::data::PlayerScene>,
    pose: &crate::player::placement::PlayerPose,
) -> anyhow::Result<[i64; 3]> {
    use crate::player::placement::{ActorModelSupportRequired, PlayerPose};
    let Some(scene) = scene.filter(|scene| scene.world == world.world) else {
        return Ok(pose.position);
    };
    let mut settled = PlayerPose {
        position: pose.position,
        heading: pose.heading,
    };
    match crate::player::placement::settle_static(scene, &mut settled) {
        Err(error) if error.downcast_ref::<ActorModelSupportRequired>().is_some() => {
            let contacts = world.startup_actor_contacts(scene, pose.position)?;
            crate::player::placement::settle_with_actors(scene, &mut settled, contacts)?;
            Ok(settled.position)
        }
        _ => Ok(pose.position),
    }
}

fn initialize_entry(
    world: &mut ScriptWorld,
    data: &Animations,
    ticks: u32,
    player_pose: Option<&crate::player::placement::PlayerPose>,
    scene: Option<&crate::player::data::PlayerScene>,
    entry: Option<crate::player::placement::MarkerEntry>,
    send_sound: &mut dyn FnMut(ScriptActorId, super::super::ScriptSound) -> anyhow::Result<()>,
) -> anyhow::Result<()> {
    world.prepare_ordinary_models(data, ticks, send_sound)?;
    if let Some(pose) = player_pose
        && world.selected_player_index().is_some()
    {
        for index in 0..world.actors.len() {
            if !matches!(
                world.actors[index].source,
                super::ScriptActorSource::Player | super::ScriptActorSource::AlternatePlayer
            ) {
                continue;
            }
            let id = world.id(index)?;
            if world.selected_player_index() == Some(index)
                && !world
                    .spatial
                    .as_ref()
                    .ok_or_else(|| anyhow::anyhow!("player spatial registry not prepared"))?
                    .is_initialized(index)?
            {
                let mut position = [0; 3];
                for (axis, value) in settled_entry_position(world, scene, pose)?
                    .into_iter()
                    .enumerate()
                {
                    position[axis] = i32::try_from(value).map_err(|_| {
                        anyhow::anyhow!(
                            "player spatial initialization axis {axis}: Q8 position outside i32"
                        )
                    })?;
                }
                world.initialize_player_spatial(id, position, [0, pose.heading, 0])?;
            }
            if !world.actors[index].animation_initialized() {
                let entry = entry.ok_or_else(|| {
                    anyhow::anyhow!("player role initialization: marker entry unavailable")
                })?;
                let (spawn, _) = crate::player::placement::placement(data, entry)?;
                let mut position = [0; 3];
                for (axis, value) in spawn.position.into_iter().enumerate() {
                    position[axis] = i32::try_from(value).map_err(|_| {
                        anyhow::anyhow!(
                            "player role initialization axis {axis}: Q8 position outside i32"
                        )
                    })?;
                }
                let surface = world.actors[index].surface;
                world.initialize_player_animation(id, data, ticks, &mut |sound| {
                    let position =
                        matches!(sound, cyrus_world::animation::AnimationSound::Play { .. })
                            .then_some(position);
                    send_sound(
                        id,
                        super::super::ScriptSound::Animation {
                            sound,
                            surface,
                            position,
                        },
                    )
                })?;
            }
            if !world.actors[index].model.prepared
                && world.actors[index]
                    .control
                    .as_ref()
                    .is_some_and(|control| !control.hidden && !control.object_update_excluded)
            {
                world.prepare_player_model_resources(id, data)?;
            }
        }
    }
    Ok(())
}

/// Run the game-owned ordinary stages with synchronous audio feedback. Missing
/// reset state remains unsupported; a host must not substitute a guessed flag.
pub fn run_ordinary(
    context: OrdinaryContext,
    phase: OrdinaryPhase,
    ambient_sound: Option<&dyn cyrus_world::sound::AmbientSoundDriver>,
    sound_reset: Option<bool>,
    dialogue_source: Option<&dyn super::super::DialogueSource>,
    combat_taunts: Option<&dyn super::super::CombatTauntSource>,
    emit: &mut dyn FnMut(SoundCue) -> anyhow::Result<()>,
) {
    let OrdinaryContext {
        prepared,
        hud,
        entry,
        input,
        mut look,
        claimed,
        mut player_requests,
        probes,
        quick,
        script_keys,
        toggles,
        fidelity,
        explicit,
        mut actors,
        clock,
        recorded,
        mut random,
        camera_drive,
        camera_frame,
        bindings,
        deferred_sounds: mut shared_sounds,
        deferred_fallback: mut fallback_sounds,
        players,
    } = context;
    let deferred_sounds: &mut DeferredSounds = match shared_sounds.as_deref_mut() {
        Some(queue) => queue,
        None => &mut fallback_sounds,
    };
    if hud.as_ref().is_some_and(|hud| !hud.ready()) {
        return;
    }
    let OrdinaryAssets {
        view,
        request,
        assets,
        scripts: _,
        scene_request,
        scenes,
        mut sample,
        cheats,
        console,
        logbook,
        state,
        ..
    } = prepared;
    if !state.is_some_and(|state| *state.get() == cyrus_game::AppState::InGame)
        || logbook.is_some_and(|screen| screen.suspended())
        || console.is_some_and(|console| console.open)
        || actors.error.is_some()
        || actors.world_loop_outcome.is_some()
    {
        return;
    }
    if actors.has_pending_revisit() {
        actors.report_runtime_error(
            "world revisit requires complete session service restoration".into(),
        );
        return;
    }
    let (Some(view), Some(request), Some(mut clock)) = (view, request, clock) else {
        return;
    };
    if view.source != request.0 {
        return;
    }
    let Some(data) = assets.get(&request.0) else {
        return;
    };
    let Some(world) = actors.current.as_mut() else {
        return;
    };
    if sample
        .as_ref()
        .is_none_or(|sample| sample.generation != world.generation())
    {
        return;
    }
    if !world.model_resources_prepared() || world.model_admission.is_none() {
        return;
    }
    let timing = clock.step();
    if let Err(error) = release_deferred_sounds(
        &mut *deferred_sounds,
        world.generation(),
        &request.0,
        &bindings,
        emit,
    ) {
        actors.report_runtime_error(format!("deferred animation sound: {error:#}"));
        return;
    }
    let mut send_sound = |actor: ScriptActorId, sound: super::super::ScriptSound| {
        // The animation stage decides masks 1, 2, 4 and the selected player's 8 itself; every
        // other trigger is never taken.
        if let super::super::ScriptSound::Animation {
            sound: cyrus_world::animation::AnimationSound::Transition { .. },
            ..
        } = sound
        {
            return Ok(());
        }
        send_actor_sound(
            actor,
            sound,
            &request.0,
            &bindings,
            &mut *deferred_sounds,
            emit,
        )
    };
    if phase == OrdinaryPhase::ModelPresentation {
        // Ordinary world scheduling runs outside the separate shell-script context.
        if let Err(error) = world.flush_map_updates(view.position, false) {
            actors.report_runtime_error(format!("automatic deferred movement: {error:#}"));
            return;
        }
        let preparation = (|| -> anyhow::Result<()> {
            initialize_entry(
                world,
                data,
                timing.nominal_ticks,
                players.single().ok(),
                scene_request
                    .as_ref()
                    .and_then(|request| scenes.as_ref().and_then(|scenes| scenes.get(&request.0))),
                entry.as_deref().copied(),
                &mut send_sound,
            )?;
            world.prepare_actor_prelighting()?;
            if players.single().is_ok()
                && let Some(hud) = hud.as_ref()
                && let Some(index) = world.selected_player_index()
            {
                world.check_player_weapon(
                    world.id(index)?,
                    hud,
                    false,
                    timing.nominal_ticks,
                    &mut send_sound,
                )?;
            }
            world.refresh_automatic_models(
                data,
                view.position,
                scene_request
                    .as_ref()
                    .and_then(|request| scenes.as_ref().and_then(|scenes| scenes.get(&request.0))),
                ScriptInputs {
                    hud: hud.as_deref(),
                    shell_execution: Some(false),
                    switches: EngineSwitches {
                        death_suppressed: cheats
                            .as_ref()
                            .and_then(|cheats| cheats.death_suppressed().ok()),
                        sound_reset,
                        ..Default::default()
                    },
                    clock: ScriptClock {
                        nominal_ticks: Some(timing.nominal_ticks),
                        frame_scale: Some(timing.frame_scale),
                        ..Default::default()
                    },
                    services: super::ScriptServices {
                        dialogue_source,
                        combat_taunts,
                        ..default()
                    },
                    ..Default::default()
                },
                Some(&mut random),
                &mut send_sound,
            )
        })();
        if let Err(error) = preparation {
            actors.report_runtime_error(format!("automatic model presentation: {error:#}"));
            return;
        }
        sample
            .as_deref_mut()
            .expect("admitted clock sample")
            .models_prepared = true;
        return;
    }
    if sample.as_ref().is_none_or(|sample| !sample.models_prepared) {
        return;
    }
    let player_query = (|| -> anyhow::Result<_> {
        let Some(index) = world.selected_player_index() else {
            return Ok(None);
        };
        if players.single().is_err() {
            return Ok(None);
        }
        let pose = world.spatial(world.id(index)?)?.query_pose()?;
        Ok(Some(super::super::QueryInputs {
            player: Some(super::super::PlayerQuery {
                position: pose.position,
                heading: pose.wrapped_angles()[1],
            }),
            distance_override: Some(
                cheats
                    .as_ref()
                    .and_then(|cheats| cheats.distance_override().ok())
                    .unwrap_or(world.player_distance_override),
            ),
            fallback_position: None,
            linked_position: None,
        }))
    })();
    let player_query = match player_query {
        Ok(query) => query,
        Err(error) => {
            actors.report_runtime_error(format!("automatic selected-player query: {error:#}"));
            return;
        }
    };
    // A mod's orbit camera turns the follow camera by the look input.
    let orbit = look.as_deref().is_some_and(|look| look.orbit);
    let follow_turn = orbit.then(|| {
        look.as_deref_mut().map_or(0, |look| {
            let turn = look.turn.trunc();
            look.turn -= turn;
            turn as i32
        })
    });
    world.turn_follow_camera(follow_turn);
    // A steering mod's movement reads relative to the drawn camera's heading.
    let stick = look.as_deref().and_then(|look| look.stick);
    let driven = look.as_deref().is_some_and(|look| look.driven);
    let modern = match (driven, input.as_deref()) {
        // A topic menu reads forward and back as up and down, not as movement.
        (true, Some(held)) if world.globals.menu_state() != 0 => {
            Some((held.menu_directions(stick), None))
        }
        (true, Some(held)) => Some(
            held.camera_relative(
                camera_frame
                    .as_deref()
                    .and_then(|frame| frame.published.as_ref())
                    // View yaw turns opposite to actor headings: the view orientation mirrors
                    // engine X (see the render camera's driven view transform).
                    .map(|camera| cyrus_world::heading::wrap(camera.view_angles[1].wrapping_neg()))
                    .or_else(|| {
                        player_query
                            .as_ref()
                            .and_then(|query| query.player.map(|player| player.heading))
                    })
                    .unwrap_or_default(),
                stick,
            ),
        ),
        _ => None,
    };
    world.set_player_requests(
        player_requests
            .as_deref_mut()
            .map(std::mem::take)
            .unwrap_or_default(),
    );
    let claim = claimed.as_deref().and_then(|claimed| claimed.0);
    world.set_player_tuning(claim.map_or_else(Default::default, |claim| claim.tuning));
    let player_controller = if !explicit
        .as_ref()
        .is_some_and(|runtime| runtime.explicit_updated)
        && fidelity.is_some()
    {
        input
            .as_deref()
            .zip(toggles.as_deref())
            .map(|(held, toggles)| match &modern {
                Some((held, steer)) => super::player::PlayerControllerInput {
                    held,
                    walk_mode: false,
                    auto_defend: toggles.auto_defend,
                    steer: *steer,
                    claim,
                    probes: probes.as_deref(),
                },
                None => super::player::PlayerControllerInput {
                    held,
                    walk_mode: toggles.walk_mode,
                    auto_defend: toggles.auto_defend,
                    steer: None,
                    claim,
                    probes: probes.as_deref(),
                },
            })
    } else {
        None
    };
    let drive_scene = camera_drive
        .as_deref()
        .filter(|drive| drive.enabled)
        .and(scene_request.as_ref())
        .and_then(|request| scenes.as_ref().and_then(|scenes| scenes.get(&request.0)));
    let drive_view = [view.position[0] >> 8, view.position[2] >> 8];
    let mut camera_frame = camera_frame;
    let terrain_arc = camera_frame
        .as_deref()
        .and_then(|frame| frame.terrain.clone());
    let driven = match (drive_scene, camera_frame.as_deref_mut()) {
        (Some(scene), Some(frame)) => {
            match super::camera_drive::begin(
                world,
                scene,
                frame,
                terrain_arc.as_deref(),
                drive_view,
                timing.frame_scale as i32,
            ) {
                Ok(update) => update,
                Err(error) => {
                    actors.report_runtime_error(format!("camera setup: {error:#}"));
                    return;
                }
            }
        }
        _ => None,
    };
    let raw_sample = clock.bios_sample();
    let step_fps = clock.fps();
    let decision_clock = match recorded
        .as_ref()
        .and_then(|frame| frame.clock_timeline.as_ref())
    {
        Some(timeline) => {
            match super::super::replay_clock::RecordedDecisionClock::new(&mut clock, timeline) {
                Ok(session) => Some(session),
                Err(error) => {
                    actors.report_runtime_error(format!("recorded decision clock: {error:#}"));
                    return;
                }
            }
        }
        None => None,
    };
    let result = world.update_ordinary(
        data,
        [view.position[0] >> 8, view.position[2] >> 8],
        OrdinaryInputs {
            scene: scene_request
                .as_ref()
                .and_then(|request| scenes.as_ref().and_then(|scenes| scenes.get(&request.0))),
            scripts: ScriptInputs {
                hud: hud.as_deref(),
                player: PlayerInputs {
                    activation_use_held: input.as_deref().map(|held| held.action),
                    quick_keys: quick.as_deref().copied(),
                    script_keys: script_keys.as_deref().copied(),
                    player_query,
                    player_controller,
                },
                shell_execution: Some(false),
                switches: EngineSwitches {
                    death_suppressed: cheats
                        .as_ref()
                        .and_then(|cheats| cheats.death_suppressed().ok()),
                    torch_retained: cheats
                        .as_ref()
                        .and_then(|cheats| cheats.torch_retained().ok()),
                    actor_update_skipped: cheats
                        .as_ref()
                        .and_then(|cheats| cheats.actor_update_skipped().ok()),
                    task_system: cheats.as_ref().and_then(|cheats| cheats.task_system().ok()),
                    animation_system: cheats
                        .as_ref()
                        .and_then(|cheats| cheats.animation_system().ok()),
                    animation_running: cheats
                        .as_ref()
                        .and_then(|cheats| cheats.animation_running().ok()),
                    ground_bypass: cheats
                        .as_ref()
                        .and_then(|cheats| cheats.ground_bypass().ok()),
                    magic_carpet: cheats
                        .as_ref()
                        .and_then(|cheats| cheats.magic_carpet().ok()),
                    player_collision_skipped: cheats
                        .as_ref()
                        .and_then(|cheats| cheats.player_collision_skipped().ok()),
                    sound_reset,
                },
                clock: ScriptClock {
                    combat_clock_sample: Some(raw_sample),
                    decision_clock: decision_clock
                        .as_ref()
                        .map(|clock| clock as &dyn super::super::replay_clock::DecisionClock),
                    nominal_ticks: Some(timing.nominal_ticks),
                    frame_scale: Some(timing.frame_scale),
                    fine_ticks: Some(timing.fine_ticks),
                    step_fps: Some(step_fps),
                },
                services: super::ScriptServices {
                    ambient_sound,
                    dialogue_source,
                    combat_taunts,
                    camera_update: driven
                        .as_ref()
                        .map(|update| update as &dyn super::super::camera::CameraUpdateService),
                },
                ..default()
            },
        },
        &mut random,
        &mut send_sound,
        100_000,
    );
    let result = result.and_then(|()| match decision_clock {
        Some(clock) => clock.finish().map(|_| ()),
        None => Ok(()),
    });
    if let Err(error) = result {
        actors.report_runtime_error(format!("automatic ordinary update: {error:#}"));
        return;
    }
    if let (Some(update), Some(frame), Some(scene), Some(world)) =
        (driven, camera_frame, drive_scene, actors.current.as_mut())
        && let Err(error) = super::camera_drive::end(
            world,
            scene,
            frame.into_inner(),
            update,
            terrain_arc.as_deref(),
            drive_view,
            timing.frame_scale as i32,
        )
    {
        actors.report_runtime_error(format!("camera frame: {error:#}"));
    }
}

#[cfg(test)]
mod deferred_sound_tests {
    use super::*;
    use bevy::ecs::system::RunSystemOnce;
    use cyrus_world::animation::AnimationSound;

    fn actor(index: usize) -> ScriptActorId {
        ScriptActorId {
            generation: 1,
            index,
        }
    }

    fn play(effect: i16) -> super::super::super::ScriptSound {
        super::super::super::ScriptSound::Animation {
            sound: AnimationSound::Play {
                effect,
                rate_offset_hz: 0,
            },
            surface: None,
            position: Some([1, 2, 3]),
        }
    }

    type PassInput = (
        DeferredSounds,
        u64,
        Vec<(ScriptActorId, super::super::super::ScriptSound)>,
    );

    /// One scheduler pass over the bindings: release what can be released, then emit `sends`.
    fn pass(
        world: &mut World,
        deferred: DeferredSounds,
        generation: u64,
        sends: Vec<(ScriptActorId, super::super::super::ScriptSound)>,
    ) -> (anyhow::Result<()>, DeferredSounds, Vec<SoundCue>) {
        world
            .run_system_once_with(
                |In((mut deferred, generation, sends)): In<PassInput>,
                 bindings: Query<(Entity, &super::super::super::ScriptBinding)>| {
                    let source = Handle::<Animations>::default();
                    let mut cues = Vec::new();
                    let mut emit = |cue| {
                        cues.push(cue);
                        Ok(())
                    };
                    let result = release_deferred_sounds(
                        &mut deferred,
                        generation,
                        &source,
                        &bindings,
                        &mut emit,
                    )
                    .and_then(|()| {
                        for (id, sound) in sends {
                            send_actor_sound(
                                id,
                                sound,
                                &source,
                                &bindings,
                                &mut deferred,
                                &mut emit,
                            )?;
                        }
                        Ok(())
                    });
                    (result, deferred, cues)
                },
                (deferred, generation, sends),
            )
            .unwrap()
    }

    #[test]
    fn a_sound_for_an_unbound_actor_waits_for_its_node_and_keeps_its_order() {
        let mut world = World::new();
        // Two sounds of one actor and one of another arrive before any node exists: nothing is
        // played and nothing fails.
        let (result, deferred, cues) = pass(
            &mut world,
            DeferredSounds::default(),
            1,
            vec![
                (actor(0), play(1)),
                (actor(1), play(2)),
                (actor(0), play(3)),
            ],
        );
        result.unwrap();
        assert!(cues.is_empty());
        assert_eq!(deferred.len(), 3);
        // Only the first actor's node appears: its two sounds are released in order, the
        // other actor's keeps waiting.
        let node = world
            .spawn(super::super::super::ScriptBinding {
                actor: actor(0),
                source: Handle::default(),
            })
            .id();
        let (result, deferred, cues) = pass(&mut world, deferred, 1, vec![]);
        result.unwrap();
        let effects: Vec<_> = cues
            .iter()
            .map(|cue| match cue {
                SoundCue::Animation {
                    actor: entity,
                    sound: AnimationSound::Play { effect, .. },
                    position: Some([1, 2, 3]),
                    ..
                } => {
                    assert_eq!(*entity, node);
                    *effect
                }
                other => panic!("{other:?}"),
            })
            .collect();
        assert_eq!(effects, [1, 3]);
        assert_eq!(deferred.len(), 1);
        // A later sound for the now-bound actor plays at once; the unbound one still waits.
        let (result, deferred, cues) = pass(
            &mut world,
            deferred,
            1,
            vec![(actor(0), play(4)), (actor(1), play(5))],
        );
        result.unwrap();
        assert_eq!(cues.len(), 1);
        assert_eq!(deferred.len(), 2);
        // Sounds of a replaced world are dropped instead of played or kept.
        let (result, deferred, cues) = pass(&mut world, deferred, 2, vec![]);
        result.unwrap();
        assert!(cues.is_empty() && deferred.is_empty());
    }

    #[test]
    fn owned_stop_cancels_animation_starts_waiting_for_a_scene_binding() {
        let mut world = World::new();
        let (result, deferred, _) = pass(
            &mut world,
            DeferredSounds::default(),
            1,
            vec![
                (actor(0), play(1)),
                (actor(1), play(2)),
                (actor(0), super::super::super::ScriptSound::StopOwned),
            ],
        );
        result.unwrap();
        for index in 0..2 {
            world.spawn(super::super::super::ScriptBinding {
                actor: actor(index),
                source: Handle::default(),
            });
        }
        let (result, _, cues) = pass(&mut world, deferred, 1, vec![]);
        result.unwrap();
        assert_eq!(
            cues.len(),
            1,
            "stopped unbound emitter started after recreation"
        );
        assert!(matches!(
            &cues[0],
            SoundCue::Animation {
                sound: AnimationSound::Play { effect: 2, .. },
                ..
            }
        ));
    }

    #[test]
    fn deferral_is_bounded_and_two_nodes_for_one_actor_stay_an_error() {
        let mut world = World::new();
        let (result, deferred, _) = pass(
            &mut world,
            DeferredSounds::default(),
            1,
            (0..DEFERRED_SOUND_LIMIT)
                .map(|n| (actor(0), play(n as i16)))
                .collect(),
        );
        result.unwrap();
        assert_eq!(deferred.len(), DEFERRED_SOUND_LIMIT);
        let (result, _, _) = pass(&mut world, deferred, 1, vec![(actor(0), play(0))]);
        assert!(format!("{:#}", result.unwrap_err()).contains("sounds already wait for a node"));
        for _ in 0..2 {
            world.spawn(super::super::super::ScriptBinding {
                actor: actor(7),
                source: Handle::default(),
            });
        }
        let (result, _, _) = pass(
            &mut world,
            DeferredSounds::default(),
            1,
            vec![(actor(7), play(1))],
        );
        assert!(format!("{:#}", result.unwrap_err()).contains("ambiguous"));
    }
}
